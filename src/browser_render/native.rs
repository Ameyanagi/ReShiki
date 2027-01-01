//! Native file jobs. Send the source bytes directly for Open. The worker
//! checks, validates and migrates the file, then sends normalized binary fields
//! and JSON metadata back without another compression and inflation cycle.
//! Save defers array compression and picture encoding to the worker.
use crate::document::{Document, View};
use crate::qcdata::compact::worker;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const OPEN: u8 = 0;
const SAVE: u8 = 1;
const MEASURE: u8 = 2;

fn open(bytes: &[u8]) -> Result<(Document, Option<View>), String> {
    Ok((Document::from_native_file(bytes)?, View::read(bytes)))
}

// Repairs are reported once, on opening the file. Normal document JSON
// deliberately omits these flags. Keep them on the worker hop only.
#[derive(Serialize, Deserialize)]
struct Opened {
    doc: Document,
    view: Option<View>,
    repaired: Vec<usize>,
    discarded: Vec<(usize, String)>,
}

impl Opened {
    fn new(doc: Document, view: Option<View>) -> Self {
        let repaired = doc
            .graphics
            .iter()
            .enumerate()
            .filter_map(|(i, g)| g.path_animation.as_ref()?.repaired.then_some(i))
            .collect();
        let discarded = doc
            .science
            .results
            .iter()
            .enumerate()
            .filter_map(|(i, stored)| {
                let path = stored
                    .result
                    .run
                    .as_ref()?
                    .transition_state
                    .as_ref()?
                    .irc
                    .as_ref()?;
                Some((i, path.orbitals.warning()?))
            })
            .collect();
        Self {
            doc,
            view,
            repaired,
            discarded,
        }
    }

    fn restore(mut self) -> (Document, Option<View>) {
        for i in self.repaired {
            if let Some(animation) = self
                .doc
                .graphics
                .get_mut(i)
                .and_then(|g| g.path_animation.as_mut())
            {
                animation.repaired = true;
            }
        }
        for (i, warning) in self.discarded {
            if let Some(irc) = self.doc.science.results.get_mut(i).and_then(|stored| {
                Arc::make_mut(&mut stored.result)
                    .run
                    .as_mut()?
                    .transition_state
                    .as_mut()?
                    .irc
                    .as_mut()
            }) {
                irc.orbitals = crate::qcdata::walsh::OrbitalCache::discarded(warning);
            }
        }
        (self.doc, self.view)
    }
}

fn run(request: &[u8]) -> Result<Vec<u8>, String> {
    // The operation byte goes last so the editor can append it to the file.
    match request.split_last() {
        Some((&OPEN, data)) => {
            let (doc, view) = open(data)?;
            worker::opened(&Opened::new(doc, view))
        }
        Some((&SAVE, data)) => worker::finish(data),
        Some((&MEASURE, data)) => {
            serde_json::to_vec(&worker::finish(data)?.len()).map_err(|e| e.to_string())
        }
        _ => Err("Unknown native file operation".into()),
    }
}

pub fn respond(request: &[u8]) -> Result<Vec<u8>, String> {
    super::reply(run(request).map(|bytes| crate::export::Publication {
        bytes,
        details: Vec::new(),
    }))
}

#[cfg(target_arch = "wasm32")]
use crate::browser_worker::{self, Cancel, Failure};

#[cfg(target_arch = "wasm32")]
async fn dispatch(bytes: &[u8], cancel: &Cancel) -> Result<Option<Vec<u8>>, String> {
    match browser_worker::exchange("drawing", bytes, cancel, web_time::Duration::from_secs(60))
        .await
    {
        Ok(reply) => super::decode(reply).map(|output| Some(output.bytes)),
        Err(Failure::Unavailable(_)) => Ok(None),
        Err(Failure::Cancelled) => Err("The drawing operation was canceled".into()),
        Err(Failure::Failed(error)) => Err(error),
    }
}

// Small drawings should open without waiting for the worker module to download.
#[cfg(target_arch = "wasm32")]
const LOCAL_BYTES: usize = 64 * 1024;

#[cfg(target_arch = "wasm32")]
pub async fn read(mut data: Vec<u8>, cancel: &Cancel) -> Result<(Document, Option<View>), String> {
    if super::available() && data.len() > LOCAL_BYTES {
        data.push(OPEN);
        if let Some(reply) = dispatch(&data, cancel).await? {
            return worker::restore::<Opened>(reply).map(Opened::restore);
        }
        data.pop();
    }
    open(&data)
}

#[cfg(target_arch = "wasm32")]
pub async fn save(doc: &Document, view: Option<View>, cancel: &Cancel) -> Result<Vec<u8>, String> {
    let mut worker = super::available().then_some(cancel);
    let file = current(doc, &mut worker).await?.into_file(view);
    match worker {
        Some(cancel) => finish(worker::prepare(&file)?, cancel).await,
        None => serde_json::to_vec_pretty(&file).map_err(|e| e.to_string()),
    }
}

/// Preserve the existing compact recovery format while moving compression
/// and Base64 encoding off the page, just as for an explicit save.
#[cfg(target_arch = "wasm32")]
pub async fn draft(
    doc: Document,
    source: Option<std::path::PathBuf>,
    studio3d_json: Option<String>,
    cancel: &Cancel,
) -> Result<Vec<u8>, String> {
    let mut worker = super::available().then_some(cancel);
    doc.validate()?;
    let document = if doc.version == doc.file_version() && doc.science.is_empty() {
        doc
    } else {
        current(&doc, &mut worker).await?
    };
    let snapshot = crate::recovery::Snapshot {
        document,
        source,
        saved_at: web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        studio3d_json,
    };
    match worker {
        Some(cancel) => finish(worker::prepare_draft(&snapshot)?, cancel).await,
        None => serde_json::to_vec(&snapshot).map_err(|e| e.to_string()),
    }
}

#[cfg(target_arch = "wasm32")]
async fn current(doc: &Document, worker: &mut Option<&Cancel>) -> Result<Document, String> {
    if worker.is_none() {
        return Ok(doc.current());
    }
    doc.current_with_measurements(async |result| {
        let Some(cancel) = *worker else {
            return serde_json::to_vec_pretty(result)
                .map(|bytes| bytes.len())
                .map_err(|e| e.to_string());
        };
        match worker::prepare(result)? {
            worker::Save::Ready(bytes) => Ok(bytes.len()),
            worker::Save::Pending(mut request) => {
                if request.len() > LOCAL_BYTES {
                    request.push(MEASURE);
                    if let Some(reply) = dispatch(&request, cancel).await? {
                        return serde_json::from_slice(&reply).map_err(|e| e.to_string());
                    }
                    // A blocked worker should cost at most one startup per save.
                    *worker = None;
                    request.pop();
                }
                Ok(worker::finish(&request)?.len())
            }
        }
    })
    .await
}

#[cfg(target_arch = "wasm32")]
async fn finish(prepared: worker::Save, cancel: &Cancel) -> Result<Vec<u8>, String> {
    match prepared {
        worker::Save::Ready(bytes) => Ok(bytes),
        worker::Save::Pending(mut request) => {
            if request.len() > LOCAL_BYTES {
                request.push(SAVE);
                if let Some(reply) = dispatch(&request, cancel).await? {
                    return Ok(reply);
                }
                request.pop();
            }
            worker::finish(&request)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Point;

    #[test]
    fn open_and_save_preserve_native_bytes_and_the_saved_view() {
        let mut doc = Document::default();
        for i in 0..1200 {
            doc.add_atom("Cl", Point::new(i as f32 * 20., 0.));
        }
        doc.annotations.push(crate::document::Annotation {
            id: (1 << 53) + 1,
            position: Point::new(0.25, -2.75),
            text: "Isomers\n{\t[α, \"β\"]\n}".into(),
            format: Default::default(),
            angle: 0.,
            background: None,
        });
        for view in [
            None,
            Some(View {
                center: Point::new(9., -7.),
                zoom: 1.25,
            }),
        ] {
            let mut saved = doc.file_json_with_view(view).unwrap();
            let worker::Save::Ready(bytes) = worker::prepare(&doc.file_with_view(view)).unwrap()
            else {
                panic!("Plain drawings should save without starting a worker");
            };
            assert!(bytes.len() > 64 * 1024);
            assert_eq!(bytes, saved);
            let expected = open(&saved).unwrap();
            saved.push(OPEN);
            let result = super::super::decode(respond(&saved).unwrap()).unwrap();
            let received = worker::restore::<Opened>(result.bytes).unwrap().restore();
            assert_eq!(received, expected);
            assert_eq!(received.1, view);
        }
    }

    #[test]
    fn deferred_save_keeps_the_metafile_and_both_png_previews() {
        let (mut doc, view) = open(include_bytes!(
            "../../tests/fixtures/drawing-tools-integration/native-combined-v1/origins/emf-original.rsk"
        ))
        .unwrap();
        let picture = doc
            .graphics
            .iter()
            .find_map(|g| g.picture.as_ref())
            .unwrap();
        assert!(picture.emf().is_some());
        let png = crate::pictures::Picture::import(picture.png()).unwrap();
        doc.graphics
            .push(png.graphic(doc.next_id(), Point::default()));
        let worker::Save::Pending(mut request) =
            worker::prepare(&doc.file_with_view(view)).unwrap()
        else {
            panic!("Picture bytes should be encoded in the worker");
        };
        assert!(request.len() > 64 * 1024);
        request.push(SAVE);
        let saved = super::super::decode(respond(&request).unwrap()).unwrap();
        assert!(saved.bytes == doc.file_json_with_view(view).unwrap());
        let mut data = saved.bytes;
        let (direct, _) = open(&data).unwrap();
        data.push(OPEN);
        let reply = run(&data).unwrap();
        assert!(reply.starts_with(b"b64:"));
        let (received, saved_view) = worker::restore::<Opened>(reply).unwrap().restore();
        assert_eq!(saved_view, view);
        assert_eq!(received, direct);
    }

    #[test]
    fn a_worker_draft_matches_the_compact_recovery_snapshot() {
        let (doc, _) = open(include_bytes!(
            "../../tests/fixtures/drawing-tools-integration/native-combined-v1/origins/emf-original.rsk"
        ))
        .unwrap();
        let draft = crate::recovery::Snapshot {
            document: doc.current(),
            source: Some("A\t[α].rsk".into()),
            saved_at: 123456,
            studio3d_json: Some("{\"text\":\"[\\t]\"}".into()),
        };
        let worker::Save::Pending(mut request) = worker::prepare_draft(&draft).unwrap() else {
            panic!("The draft contains an embedded metafile");
        };
        request.push(SAVE);
        let saved = run(&request).unwrap();
        assert!(saved == serde_json::to_vec(&draft).unwrap());
        let restored: crate::recovery::Snapshot = serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.document, draft.document);
        assert_eq!(restored.source, draft.source);
        assert_eq!(restored.studio3d_json, draft.studio3d_json);
        assert_eq!(restored.saved_at, draft.saved_at);
    }

    #[test]
    fn measuring_an_import_returns_only_its_standalone_pretty_length() {
        let (doc, _) = open(include_bytes!(
            "../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk"
        ))
        .unwrap();
        let result = &doc.science.results[0].result;
        let worker::Save::Pending(mut request) = worker::prepare(result).unwrap() else {
            panic!("Expected deferred arrays");
        };
        assert!(request.len() > 64 * 1024);
        request.push(MEASURE);
        let reply = super::super::decode(respond(&request).unwrap()).unwrap();
        assert_eq!(
            reply.bytes,
            serde_json::to_vec_pretty(result)
                .unwrap()
                .len()
                .to_string()
                .as_bytes()
        );
        assert!(run(&[MEASURE]).is_err());
    }

    #[test]
    fn saving_a_reaction_path_preserves_session_precision_and_the_file_policy() {
        let (mut doc, view) = open(include_bytes!(
            "../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk"
        ))
        .unwrap();
        let stored = &mut doc.science.results[0];
        let run = Arc::make_mut(&mut stored.result).run.as_mut().unwrap();
        let path = run.transition_state.as_mut().unwrap().irc.as_mut().unwrap();
        // A freshly computed path can be more precise than the compact coordinates.
        let length = &mut path.arc_lengths_sqrt_amu_bohr[1];
        *length = length.next_up();
        assert!(stored.keep_full);
        for full in [true, false] {
            doc.science.results[0].keep_full = full;
            let expected = doc.file_json_with_view(view).unwrap();
            let bytes = match worker::prepare(&doc.file_with_view(view)).unwrap() {
                worker::Save::Ready(bytes) => {
                    assert!(!full, "Full paths must defer their compact arrays");
                    bytes
                }
                worker::Save::Pending(mut request) => {
                    request.push(SAVE);
                    super::super::decode(respond(&request).unwrap())
                        .unwrap()
                        .bytes
                }
            };
            assert!(bytes == expected, "save differs with keep_full = {full}");
            let (direct, _) = open(&bytes).unwrap();
            let mut request = bytes;
            request.push(OPEN);
            let reply = super::super::decode(respond(&request).unwrap()).unwrap();
            let (restored, _) = worker::restore::<Opened>(reply.bytes).unwrap().restore();
            assert!(restored.file_json().unwrap() == direct.file_json().unwrap());
        }
    }

    #[test]
    fn worker_open_preserves_one_time_warnings_for_a_still_and_discarded_orbitals() {
        use crate::graphics::{EnergyProfileGeometry, Graphic, PathAnimation, path_animation};
        use crate::qcdata::{Frame, IrcEndpoint};
        let mut file: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../tests/fixtures/transition-state-endpoints/claisen-desktop-save.rsk"
        ))
        .unwrap();
        let mut animation = PathAnimation::for_rendering(
            EnergyProfileGeometry {
                frame: Frame {
                    numbers: vec![1, 1],
                    positions_angstrom: vec![[0., 0., 0.], [0.74, 0., 0.]],
                    isotopes: vec![],
                    masses_amu: vec![],
                    charge: 0,
                    multiplicity: 1,
                    drawing_atoms: vec![],
                },
                bonds: vec![[0, 1]],
                forming: vec![],
                breaking: vec![],
            },
            0,
            [IrcEndpoint::Reactant, IrcEndpoint::Product],
            1.,
            None,
        );
        animation.link.result = "key".to_owned();
        let graphic = Graphic::path_animation(7000, Point::default(), 270., 210., animation);
        file["graphics"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(graphic).unwrap());
        file["science"]["results"][0]["result"]["run"]["transition_state"]["irc"]["orbitals"]["frames"]
            [0] = "bad data".into();
        let mut bytes = serde_json::to_vec_pretty(&file).unwrap();
        assert!(bytes.len() > 64 * 1024);
        let (direct, _) = open(&bytes).unwrap();
        bytes.push(OPEN);
        let result = super::super::decode(respond(&bytes).unwrap()).unwrap();
        let (worker, _) = worker::restore::<Opened>(result.bytes).unwrap().restore();
        let path_warning = |doc: &Document| {
            doc.science.results[0]
                .result
                .run
                .as_ref()
                .unwrap()
                .transition_state
                .as_ref()
                .unwrap()
                .irc
                .as_ref()
                .unwrap()
                .orbitals
                .warning()
        };
        assert!(path_animation::repaired_warning(&direct).is_some());
        assert!(path_warning(&direct).is_some());
        assert_eq!(
            path_animation::repaired_warning(&worker),
            path_animation::repaired_warning(&direct)
        );
        assert_eq!(path_warning(&worker), path_warning(&direct));
        assert_eq!(worker.file_json().unwrap(), direct.file_json().unwrap());
        let reopened = Document::from_native_file(&worker.file_json().unwrap()).unwrap();
        assert!(path_animation::repaired_warning(&reopened).is_none());
        assert!(path_warning(&reopened).is_none());
    }

    #[test]
    fn damaged_and_newer_documents_keep_the_reader_diagnostic() {
        for source in [b"{".as_slice(), br#"{"version":99999999}"#] {
            let expected = open(source).unwrap_err();
            let mut request = source.to_vec();
            request.push(OPEN);
            let result = super::super::decode(respond(&request).unwrap());
            assert_eq!(result.err(), Some(expected));
        }
        assert!(run(&[]).is_err());
        assert!(run(&[SAVE]).is_err());
    }
}
