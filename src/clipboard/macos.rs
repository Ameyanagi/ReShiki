//! A pasteboard can hold several independent items. Each still uses the normal
//! lazy format selection. A change of owner invalidates the entire operation.
use super::{
    CommandRequest, LIMIT, Packet, PasteOutcome, PasteSource, Representation, import_candidate,
    priority, read_candidates,
};
use crate::{
    chemistry::document::DrawingOptions, compatibility, document::Point, editing,
    engine::LocalEngine, formats, payload, scene, task,
};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Item {
    item_count: usize,
    generation: String,
    representations: Vec<Representation>,
}

pub(super) async fn paste<Reply: Future<Output = Result<Item, String>>>(
    engine: LocalEngine,
    image_only: bool,
    options: DrawingOptions,
    mut request: impl FnMut(Vec<u8>) -> Reply,
) -> Result<Option<PasteOutcome>, String> {
    // The first reply pins the generation and item count across every
    // format retry. Each read then owns its request across the await.
    let owner = std::sync::OnceLock::<(String, usize)>::new();
    let mut count = 1;
    let mut index = 0;
    let mut accepted = Vec::new();
    let mut error = None;
    let mut remaining = LIMIT;
    while index < count {
        let result = read_candidates(
            image_only,
            |formats, skip_sources, skip_embedded, generation| {
                let owner = &owner;
                let reply = CommandRequest {
                    operation: if image_only { "read_picture" } else { "read" },
                    item: Some(index),
                    representations: &[],
                    formats: &formats,
                    skip_sources: &skip_sources,
                    skip_embedded,
                    generation: generation
                        .as_deref()
                        .or_else(|| owner.get().map(|(g, _)| g.as_str())),
                }
                .encode()
                .map(&mut request);
                async move {
                    let item = reply?.await?;
                    let (expected, total) =
                        owner.get_or_init(|| (item.generation.clone(), item.item_count));
                    if *expected != item.generation || *total != item.item_count {
                        return Err(priority::CLIPBOARD_CHANGED.into());
                    }
                    Ok(Packet {
                        representations: item.representations,
                        generation: Some(item.generation),
                    })
                }
            },
            |item, failed| import_candidate(engine.clone(), item, image_only, failed, options),
        )
        .await;
        if let Some((_, total)) = owner.get() {
            count = *total;
        }
        if count <= 1 {
            return result;
        }
        match result {
            Err(reason) if reason == priority::CLIPBOARD_CHANGED => return Err(reason),
            Err(reason) => {
                error.get_or_insert(reason);
            }
            Ok(None) => {
                error.get_or_insert_with(|| "Unsupported clipboard item".to_owned());
            }
            Ok(Some(item)) => {
                // A small file URL or compressed image can expand to a large drawing.
                let size = serde_json::to_vec(&item.document)
                    .map_err(|e| e.to_string())?
                    .len();
                if size <= remaining {
                    remaining -= size;
                    accepted.push(item);
                } else {
                    error.get_or_insert_with(|| "Clipboard drawings exceed 64 MB".to_owned());
                }
            }
        }
        index += 1;
    }
    if accepted.is_empty() {
        return error.map_or(Ok(None), Err);
    }
    task::spawn_blocking(move || join(accepted, count, error))
        .await
        .map_err(|e| e.to_string())?
        .map(Some)
}

/// Return one composite so the app places, selects and undoes it in one edit.
fn join(
    items: Vec<PasteOutcome>,
    count: usize,
    mut error: Option<String>,
) -> Result<PasteOutcome, String> {
    let mut drawings = 0;
    let mut photos = 0;
    let mut result = PasteOutcome::native(Default::default());
    let doc = &mut result.document;
    let mut right = 0.;
    for item in items {
        let part = match item.source {
            PasteSource::ChemDraw => {
                crate::canvas_theme::for_paste(item.document, doc.canvas_theme)
            }
            PasteSource::Native => {
                crate::canvas_theme::for_native_paste(item.document, doc.canvas_theme)
            }
            PasteSource::Unstyled => item.document,
        };
        let Some((lo, hi)) = scene::selection_bounds(&part, &part.all_ids()) else {
            error.get_or_insert_with(|| "Empty drawing".to_owned());
            continue;
        };
        let offset = Point::new(right - lo.x, -(lo.y + hi.y) / 2.);
        // Several individually valid files can exceed the combined picture
        // or text budget. Keep the previous placements and try the next item.
        let mut combined = doc.clone();
        if editing::append_preserving_layout(&mut combined, &part, offset).is_empty() {
            error.get_or_insert_with(|| "Drawing could not be inserted".to_owned());
            continue;
        }
        if let Err(message) = combined.validate() {
            error.get_or_insert(message);
            continue;
        }
        *doc = combined;
        right = hi.x + offset.x + doc.drawing_style.bond_length_world;
        if part.atoms.is_empty()
            && part.annotations.is_empty()
            && part.arrows.is_empty()
            && !part.graphics.is_empty()
            && part.graphics.iter().all(|g| g.picture.is_some())
        {
            photos += 1;
        } else {
            drawings += 1;
        }
        for notice in item.warnings {
            if !result.warnings.contains(&notice) {
                result.warnings.push(notice);
            }
        }
    }
    if drawings + photos == 0 {
        return Err(error.unwrap_or_else(|| "No supported drawing on the clipboard".into()));
    }
    let mut summary = format!("{drawings} editable · {photos} picture-only");
    if let Some(error) = error {
        summary.push_str(&format!(
            " · {} skipped · {error}",
            count - drawings - photos
        ));
    }
    result.warnings.insert(0, summary);
    Ok(result)
}

/// Finder supplies a local URL. Do not follow network URLs or read other file kinds.
pub(super) async fn file(
    engine: LocalEngine,
    data: Vec<u8>,
    options: DrawingOptions,
) -> Result<PasteOutcome, String> {
    let path = std::str::from_utf8(&data)
        .ok()
        .and_then(|s| url::Url::parse(s).ok())
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok())
        .ok_or("Paste a local drawing or picture file")?;
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let format = match extension.as_str() {
        "smi" | "smiles" => Some("smiles"),
        "png" | "svg" | "pdf" | "emf" | "tif" | "tiff" | "jpg" | "jpeg" | "webp" => None,
        _ => Some(
            compatibility::structure_format(&extension).ok_or("Unsupported clipboard file type")?,
        ),
    };
    let contents = task::spawn_blocking(move || {
        use std::io::Read;
        if !path.is_file() {
            return Err("Paste a regular drawing or picture file".into());
        }
        if format.is_none() {
            return crate::pictures::read_bounded(&path, "Clipboard picture exceeds 16 MB");
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|file| file.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
            .map_err(|error| error.to_string())?;
        if bytes.len() > LIMIT {
            return Err("Clipboard drawing exceeds 64 MB".into());
        }
        Ok(bytes)
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(format) = format {
        let (document, warnings) =
            formats::read_with_options(contents, format, &engine, options).await?;
        let source = match format {
            "reshiki" => PasteSource::Native,
            "cdx" | "cdxml" => PasteSource::ChemDraw,
            _ => PasteSource::Unstyled,
        };
        return Ok(PasteOutcome {
            document,
            source,
            warnings,
        });
    }
    task::spawn_blocking(move || match payload::read(&contents) {
        Some(Ok(document)) => Ok(PasteOutcome::native(document)),
        Some(Err(error)) => {
            let Ok(image) = crate::pictures::clipboard_document(&contents) else {
                return Err(error);
            };
            let mut outcome = PasteOutcome::from(image);
            outcome.warnings.push(format!(
                "Pasted as a picture: its editable drawing could not be read ({error})"
            ));
            Ok(outcome)
        }
        None => crate::pictures::clipboard_document(&contents).map(PasteOutcome::from),
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use serde_json::Value;

    #[test]
    fn one_over_budget_picture_does_not_discard_earlier_or_later_items() {
        let photo = super::super::tests::one_megapixel_photo();
        let mut items: Vec<_> = (0..65)
            .map(|_| PasteOutcome::native(photo.clone()))
            .collect();
        let mut molecule = crate::document::Document::default();
        molecule.add_atom("O", Point::default());
        items.push(PasteOutcome::native(molecule));
        let result = join(items, 66, None).unwrap();
        result.document.validate().unwrap();
        assert_eq!(result.document.atoms.len(), 1);
        assert_eq!(result.document.graphics.len(), 64);
        assert!(result.warnings[0].contains("1 skipped"));
    }

    fn atom(symbol: &str) -> Representation {
        let mut doc = Document::default();
        doc.add_atom(symbol, Point::default());
        Representation::new(super::super::NATIVE, &doc.file_json().unwrap())
    }

    #[tokio::test]
    async fn a_pasteboard_retries_each_item_separately_and_pastes_the_rest_together() {
        let png = super::super::tests::paste_test_picture("public.png", image::ImageFormat::Png);
        let source = [
            vec![atom("N"), png.clone()],
            vec![],
            vec![Representation::new(super::super::NATIVE, b"invalid"), png],
            vec![atom("O")],
        ];
        let mut requested = Vec::new();
        let result = paste(
            LocalEngine::in_process(),
            false,
            Default::default(),
            |input: Vec<u8>| {
                let request: Value = serde_json::from_slice(&input).unwrap();
                let index = request["item"].as_u64().unwrap() as usize;
                if !requested.is_empty() {
                    assert_eq!(request["generation"], "42");
                }
                requested.push(index);
                let formats = request["formats"].as_array().unwrap();
                let found = source[index]
                    .iter()
                    .find(|r| formats.iter().any(|f| f == &r.kind));
                std::future::ready(Ok(Item {
                    representations: found.cloned().into_iter().collect(),
                    generation: "42".to_owned(),
                    item_count: source.len(),
                }))
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(requested, [0, 1, 2, 2, 3]);
        let doc = &result.document;
        doc.validate().unwrap();
        assert_eq!(doc.atoms.len(), 2);
        assert_eq!(doc.graphics.len(), 1);
        assert_eq!(doc.atoms[0].element, "N");
        assert_eq!(doc.atoms[1].element, "O");
        let (lo, hi) = scene::selection_bounds(doc, &[doc.graphics[0].id]).unwrap();
        assert!(doc.atoms[0].position.x < lo.x && hi.x < doc.atoms[1].position.x);
        assert!(result.warnings[0].starts_with("2 editable · 1 picture-only · 1 skipped"));
    }

    #[tokio::test]
    async fn two_editable_pictures_a_plain_photo_and_cdxml_make_one_selection() {
        let picture = |symbol| {
            let mut doc = Document::default();
            doc.add_atom(symbol, Point::default());
            let png =
                super::super::tests::paste_test_picture("public.png", image::ImageFormat::Png);
            let bytes =
                payload::embed("png", png.bytes().unwrap(), &payload::encode(&doc).unwrap())
                    .unwrap();
            Representation::new("public.png", &bytes)
        };
        let items = [
            picture("N"),
            picture("O"),
            super::super::tests::paste_test_picture("public.jpeg", image::ImageFormat::Jpeg),
            Representation::new(
                "com.revvity.cdxml",
                br#"<CDXML><page id="1"><fragment id="2">
                <n id="3" p="10 10"/><n id="4" p="40 10" Element="9"/>
                <b id="5" B="3" E="4"/></fragment></page></CDXML>"#,
            ),
        ];
        let result = paste(
            LocalEngine::in_process(),
            false,
            Default::default(),
            |input: Vec<u8>| {
                let request: Value = serde_json::from_slice(&input).unwrap();
                let item = &items[request["item"].as_u64().unwrap() as usize];
                let formats = request["formats"].as_array().unwrap();
                std::future::ready(Ok(Item {
                    representations: formats
                        .iter()
                        .any(|f| *f == item.kind)
                        .then(|| item.clone())
                        .into_iter()
                        .collect(),
                    item_count: items.len(),
                    generation: "42".to_owned(),
                }))
            },
        )
        .await
        .unwrap()
        .unwrap();
        let doc = result.document;
        doc.validate().unwrap();
        assert_eq!(result.warnings[0], "3 editable · 1 picture-only");
        assert_eq!(
            doc.atoms
                .iter()
                .map(|a| a.element.as_str())
                .collect::<Vec<_>>(),
            ["N", "O", "C", "F"]
        );
        assert_eq!(doc.bonds.len(), 1);
        assert_eq!(doc.graphics.len(), 1);
        assert!(doc.graphics[0].picture.is_some());
        let (lo, hi) = scene::selection_bounds(&doc, &[doc.graphics[0].id]).unwrap();
        assert!(doc.atoms[0].position.x < doc.atoms[1].position.x);
        assert!(doc.atoms[1].position.x < lo.x && hi.x < doc.atoms[2].position.x);
    }

    #[tokio::test]
    async fn changed_ownership_discards_the_entire_paste() {
        let result = paste(
            LocalEngine::in_process(),
            false,
            Default::default(),
            |input: Vec<u8>| {
                let request: Value = serde_json::from_slice(&input).unwrap();
                std::future::ready(Ok(Item {
                    item_count: 2,
                    generation: request["item"].to_string(),
                    representations: vec![atom("F")],
                }))
            },
        )
        .await;
        assert_eq!(result.unwrap_err(), priority::CLIPBOARD_CHANGED);
    }

    #[tokio::test]
    async fn finder_skips_the_filename_and_icon_after_an_unreadable_file() {
        let mut requested = Vec::new();
        let outcome = paste(
            LocalEngine::in_process(),
            false,
            Default::default(),
            |input: Vec<u8>| {
                let request: Value = serde_json::from_slice(&input).unwrap();
                let index = request["item"].as_u64().unwrap();
                requested.push(index);
                let item = match index {
                    0 if request["formats"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|f| f == "public.file-url") =>
                    {
                        Representation::new("public.file-url", b"file:///tmp/CCO")
                    }
                    0 => Representation::new("public.utf8-plain-text", b"CCO"),
                    _ => atom("O"),
                };
                std::future::ready(Ok(Item {
                    item_count: 2,
                    generation: "42".into(),
                    representations: vec![item],
                }))
            },
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(requested, [0, 1]);
        assert_eq!(outcome.document.atoms.len(), 1);
        assert_eq!(outcome.document.atoms[0].element, "O");
        assert!(outcome.warnings[0].contains("1 skipped"));
    }

    #[tokio::test]
    async fn finder_pastes_a_local_file_without_fetching_urls() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/editable-drawing/python-ethanol.png");
        let url = url::Url::from_file_path(path).unwrap();
        let pasted = file(
            LocalEngine::in_process(),
            url.as_str().as_bytes().to_vec(),
            Default::default(),
        )
        .await
        .unwrap();
        assert_eq!(pasted.document.atoms.len(), 3);
        assert_eq!(pasted.source, PasteSource::Native);
        for url in [
            "https://example.com/image.png",
            "file://example.com/image.png",
            "file:///tmp/clipboard.unsupported",
        ] {
            assert!(
                file(
                    LocalEngine::in_process(),
                    url.as_bytes().to_vec(),
                    Default::default()
                )
                .await
                .is_err()
            );
        }
    }
}
