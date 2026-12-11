//! Small orbital pictures for the chosen excited state, and one of them shown
//! large on the molecule's 3D model while the UV-Vis tab stays open.
//!
//! Meshes are built off the UI thread, one at a time, into the path-orbital
//! registry (`surface::draw::register_path`), which the Path tab's pictures
//! share; the pictures are drawn off the UI thread too and kept per orbital.
#[cfg(not(target_arch = "wasm32"))]
use super::Action;
use crate::app::models3d::thumbnail::{Parts, Thumbnail};
use crate::app::xtb::orbitals::compute;
use crate::app::xtb::results::View;
use crate::app::{App, Message};
use iced::Task;
use reshiki::document::Document;
use reshiki::models3d::surface::{Figure, Look, OrbitalRef as Surface, draw};
use reshiki::qcdata::{BasisSet, CalcResult, ExcitedState, Frame, Spin};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Pictures kept per document: a few states' worth.
const KEPT: usize = 24;
/// Sampling threads for one mesh, leaving most cores to the drawing.
#[cfg(not(target_arch = "wasm32"))]
const THREADS: usize = 2;

/// One end of a pair the panel pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// A canonical orbital: its spin and its row in the result's levels.
    Mo(Spin, u32),
    /// The hole (`false`) or electron (`true`) of the state's NTO pair.
    Nto(usize, bool),
}

/// A picture the chosen state needs: its mesh key and AO coefficients.
pub(super) struct Wanted {
    pub end: End,
    pub key: String,
    row: Vec<f64>,
}

/// What the wanted pictures were worked out for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Identity {
    result: usize,
    state: usize,
    iso: u32,
}

/// The drawing state, result and orbital an on-model preview was made for.
#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    revision: (u64, u64),
    result: (usize, usize),
    key: String,
    iso: u32,
    look: Look,
}

/// Picture scenes by mesh key.
type Scenes = Vec<(String, Parts)>;

/// Finished picture scenes in a message; they are made into pictures on
/// the UI thread.
#[derive(Clone)]
pub(crate) struct Drawn(Arc<Mutex<Option<Scenes>>>);

impl std::fmt::Debug for Drawn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Drawn")
    }
}

/// One document's orbital pictures and on-model preview.
#[derive(Default)]
pub(crate) struct Pictures {
    wanted: Option<(Identity, Rc<[Wanted]>)>,
    thumbnails: Vec<(String, Rc<Thumbnail>)>,
    building: Option<String>,
    picturing: bool,
    failed: Vec<String>,
    /// The end shown large on the model. Its mesh key comes from the
    /// current pictures, so a new isovalue or result shows the new mesh.
    pub(super) shown: Option<End>,
    preview: Option<(Stamp, Box<Document>)>,
}

impl Pictures {
    /// The picture of `end` for the result and state the view shows, once drawn.
    pub(super) fn thumbnail(
        &self,
        result: &Arc<CalcResult>,
        state: usize,
        end: End,
    ) -> Option<Rc<Thumbnail>> {
        let key = self.key(result, state, end)?;
        self.thumbnails
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, t)| Rc::clone(t))
    }

    /// The mesh key of `end`, while the wanted pictures are this state's.
    pub(super) fn key(&self, result: &Arc<CalcResult>, state: usize, end: End) -> Option<&str> {
        let (identity, wanted) = self.wanted.as_ref()?;
        (identity.result == Arc::as_ptr(result) as usize && identity.state == state)
            .then_some(())?;
        wanted.iter().find(|w| w.end == end).map(|w| w.key.as_str())
    }

    /// Whether `end`'s mesh could not be built.
    pub(super) fn failed(&self, result: &Arc<CalcResult>, state: usize, end: End) -> bool {
        self.key(result, state, end)
            .is_some_and(|key| self.failed.iter().any(|k| k == key))
    }

    pub(super) fn is_shown(&self, result: &Arc<CalcResult>, state: usize, end: End) -> bool {
        self.shown == Some(end) && self.key(result, state, end).is_some()
    }

    #[cfg(test)]
    pub(super) fn wanted_keys(&self) -> Vec<(End, String)> {
        self.wanted
            .iter()
            .flat_map(|(_, w)| w.iter())
            .map(|w| (w.end, w.key.clone()))
            .collect()
    }

    #[cfg(test)]
    pub(super) fn building(&self) -> Option<&str> {
        self.building.as_deref()
    }

    #[cfg(test)]
    pub(super) fn picture_count(&self) -> usize {
        self.thumbnails.len()
    }
}

/// The AO coefficients of `end` in the result's basis.
pub(super) fn row<'a>(
    result: &'a CalcResult,
    state: &'a ExcitedState,
    end: End,
) -> Option<&'a [f64]> {
    let orbitals = result.orbitals.as_ref()?;
    match end {
        End::Mo(spin, row) => compute::row(orbitals, spin, row as usize).map(|(_, row)| row),
        End::Nto(pair, electron) => {
            let n = orbitals
                .basis
                .as_ref()?
                .shells
                .iter()
                .map(reshiki::qcdata::Shell::n_functions)
                .sum::<usize>();
            let coefficients = &state.ntos.get(pair)?.coefficients;
            let at = usize::from(electron) * n;
            coefficients.get(at..at + n)
        }
    }
}

/// The ends a state's panel pictures: its main pairs, then its NTO pairs.
pub(super) fn ends(state: &ExcitedState) -> Vec<End> {
    let mut ends = Vec::new();
    for (config, _) in super::pairs(state) {
        for orbital in [config.from, config.to] {
            ends.push(End::Mo(
                orbital.spin.unwrap_or(Spin::Alpha),
                orbital.row_index(),
            ));
        }
    }
    for (pair, ..) in super::ntos(state) {
        ends.extend([End::Nto(pair, false), End::Nto(pair, true)]);
    }
    let mut seen = Vec::new();
    ends.retain(|end| {
        let new = !seen.contains(end);
        seen.push(*end);
        new
    });
    ends
}

/// A mesh key from what decides the mesh: the coefficients, the geometry,
/// the basis and the isovalue. The registry is shared with path orbitals.
fn key(row: &[f64], frame: &Frame, basis: &BasisSet, iso: f32) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    iso.to_bits().hash(&mut hash);
    for c in row {
        c.to_bits().hash(&mut hash);
    }
    frame.numbers.hash(&mut hash);
    for xyz in &frame.positions_angstrom {
        xyz.map(f64::to_bits).hash(&mut hash);
    }
    for shell in &basis.shells {
        (shell.atom, shell.l, shell.pure).hash(&mut hash);
        for value in shell.exponents_per_bohr2.iter().chain(&shell.coefficients) {
            value.to_bits().hash(&mut hash);
        }
    }
    format!("{}uv:{:016x}", draw::PATH_ORBITAL, hash.finish())
}

fn figure(key: &str, (iso, look): (f32, Look)) -> Figure {
    Figure {
        orbital: Surface {
            result: key.into(),
            spin: Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso,
        look,
        snapshot: None,
    }
}

impl App {
    /// The UV-Vis tab is on screen.
    pub(super) fn xtb_uv_visible(&self) -> bool {
        self.xtb_view_visible(View::UvVis)
    }

    /// The canvas's drawing with the chosen orbital on the model, while the
    /// UV-Vis tab is in front.
    pub(in crate::app::xtb) fn xtb_uv_preview(&self) -> Option<&Document> {
        let (stamp, doc) = self.tab.xtb.uv_vis.pictures.preview.as_ref()?;
        (stamp.revision == (self.tab.file_epoch, self.tab.revision)).then_some(doc.as_ref())
    }

    /// UV-Vis pictures use the same mesh registry as placed path orbitals.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app::xtb) fn xtb_uv_mesh_count(&self) -> usize {
        if !self.xtb_uv_visible() {
            return 0;
        }
        self.tab
            .xtb
            .uv_vis
            .pictures
            .wanted
            .as_ref()
            .map_or(0, |(_, keys)| keys.len())
    }

    /// The pictures the chosen state needs, worked out again only when the
    /// result, the state or the isovalue changes.
    fn xtb_uv_wanted(&mut self) -> Option<Rc<[Wanted]>> {
        let shown = self.xtb_shown()?;
        let result = Arc::clone(&shown.stored.result);
        let frame = Arc::clone(shown.frame);
        let state = self.tab.xtb.uv_vis.selected?;
        let excited = result.excited_states.get(state)?;
        let iso = self.tab.xtb.orbitals.appearance().0;
        let identity = Identity {
            result: Arc::as_ptr(&result) as usize,
            state,
            iso: iso.to_bits(),
        };
        let pictures = &mut self.tab.xtb.uv_vis.pictures;
        if let Some((id, wanted)) = &pictures.wanted
            && *id == identity
        {
            return Some(Rc::clone(wanted));
        }
        let basis = result.orbitals.as_ref()?.basis.as_ref()?;
        let wanted: Rc<[Wanted]> = ends(excited)
            .into_iter()
            .filter_map(|end| {
                let row = row(&result, excited, end)?;
                Some(Wanted {
                    end,
                    key: key(row, &frame, basis, iso),
                    row: row.to_vec(),
                })
            })
            .collect();
        pictures.wanted = Some((identity, Rc::clone(&wanted)));
        Some(wanted)
    }

    /// After every message: keep the on-model preview in step, build the
    /// next missing mesh and draw the pictures whose meshes exist.
    pub(in crate::app) fn xtb_uv_sync(&mut self) -> Task<Message> {
        let visible = self.xtb_uv_visible();
        // The browser draws no orbital surfaces.
        let wanted = (visible && !cfg!(target_arch = "wasm32"))
            .then(|| self.xtb_uv_wanted())
            .flatten();
        self.xtb_uv_preview_sync(visible);
        let Some(wanted) = wanted else {
            return Task::none();
        };
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut tasks = Vec::new();
        #[cfg(not(target_arch = "wasm32"))]
        {
            tasks.extend(self.xtb_uv_build(&wanted));
            tasks.extend(self.xtb_uv_draw(&wanted));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = wanted;
        Task::batch(tasks)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_uv_build(&mut self, wanted: &[Wanted]) -> Option<Task<Message>> {
        let pictures = &self.tab.xtb.uv_vis.pictures;
        if pictures.building.is_some() {
            return None;
        }
        let next = wanted.iter().find(|w| {
            draw::path_registered(&w.key).is_none() && !pictures.failed.contains(&w.key)
        })?;
        let shown = self.xtb_shown()?;
        let basis = shown.stored.result.orbitals.as_ref()?.basis.clone()?;
        let points: Vec<_> = shown
            .frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect();
        let (key, row) = (next.key.clone(), next.row.clone());
        let iso = self.tab.xtb.orbitals.appearance().0;
        self.tab.xtb.uv_vis.pictures.building = Some(key.clone());
        let tab = self.tab.id;
        Some(Task::perform(
            crate::app::xtb::orbitals::off_thread(move || {
                compute::meshes_on(&basis, &row, &points, iso, THREADS)
            }),
            move |built| Message::Tab(tab, Box::new(Action::Surface(key.clone(), built).into())),
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_uv_draw(&mut self, wanted: &[Wanted]) -> Option<Task<Message>> {
        let pictures = &self.tab.xtb.uv_vis.pictures;
        if pictures.picturing {
            return None;
        }
        let keys: Vec<String> = wanted
            .iter()
            .filter(|w| {
                !pictures.thumbnails.iter().any(|(k, _)| *k == w.key)
                    && draw::path_registered(&w.key).is_some()
            })
            .map(|w| w.key.clone())
            .collect();
        if keys.is_empty() {
            return None;
        }
        let frame = Frame::clone(self.xtb_shown()?.frame);
        let appearance = self.tab.xtb.orbitals.appearance();
        self.tab.xtb.uv_vis.pictures.picturing = true;
        let tab = self.tab.id;
        Some(Task::perform(
            crate::app::xtb::orbitals::off_thread(move || {
                let points: Vec<_> = frame
                    .positions_angstrom
                    .iter()
                    .map(|p| p.map(|x| x as f32))
                    .collect();
                let rotation = reshiki::models3d::initial_rotation(&points);
                let bonds = crate::app::xtb::ts::thumbnails::bonds(&frame).unwrap_or_default();
                let parts = keys
                    .into_iter()
                    .filter_map(|key| {
                        let parts = Thumbnail::prepare(
                            &frame,
                            &bonds,
                            &[],
                            &[],
                            rotation,
                            Some(figure(&key, appearance)),
                        )?;
                        Some((key, parts))
                    })
                    .collect();
                Ok(Drawn(Arc::new(Mutex::new(Some(parts)))))
            }),
            move |drawn| Message::Tab(tab, Box::new(Action::Drawn(drawn).into())),
        ))
    }

    pub(super) fn xtb_uv_surface_built(
        &mut self,
        key: String,
        built: Result<crate::app::xtb::orbitals::Meshes, String>,
    ) {
        let pictures = &mut self.tab.xtb.uv_vis.pictures;
        if pictures.building.as_ref() == Some(&key) {
            pictures.building = None;
        }
        match built {
            Ok(meshes) => draw::register_path(key, meshes.0),
            Err(_) => {
                if pictures.failed.len() == 64 {
                    pictures.failed.remove(0);
                }
                pictures.failed.push(key);
            }
        }
    }

    pub(super) fn xtb_uv_drawn(&mut self, drawn: Result<Drawn, String>) {
        let pictures = &mut self.tab.xtb.uv_vis.pictures;
        pictures.picturing = false;
        let parts = drawn
            .ok()
            .and_then(|Drawn(parts)| parts.lock().ok()?.take())
            .unwrap_or_default();
        for (key, parts) in parts {
            pictures.thumbnails.retain(|(k, _)| *k != key);
            if pictures.thumbnails.len() == KEPT {
                pictures.thumbnails.remove(0);
            }
            pictures.thumbnails.push((key, Rc::new(parts.finish())));
        }
    }

    /// The model the chosen orbital can be shown on, or why not.
    pub(super) fn xtb_uv_model(&self) -> Result<usize, String> {
        let target = self
            .xtb_orbital_target()
            .ok_or("This result has no orbitals to show")?;
        if let Some(problem) = target.problem {
            return Err(problem);
        }
        target
            .model
            .ok_or_else(|| "The molecule has no current 3D model to show orbitals on.".into())
    }

    fn xtb_uv_preview_sync(&mut self, visible: bool) {
        let (iso, look) = self.tab.xtb.orbitals.appearance();
        let stamp = (|| {
            let settings = &self.tab.xtb.uv_vis;
            let end = settings.pictures.shown.filter(|_| visible)?;
            let (index, stored) = self.xtb_shown_entry()?;
            let key = settings
                .pictures
                .key(&stored.result, settings.selected?, end)?
                .to_owned();
            Some(Stamp {
                revision: (self.tab.file_epoch, self.tab.revision),
                result: (index, Arc::as_ptr(&stored.result) as usize),
                key,
                iso: iso.to_bits(),
                look,
            })
        })();
        let pictures = &self.tab.xtb.uv_vis.pictures;
        let Some(stamp) = stamp else {
            if pictures.preview.is_some() {
                self.tab.xtb.uv_vis.pictures.preview = None;
            }
            return;
        };
        if pictures.preview.as_ref().is_some_and(|(s, _)| *s == stamp) {
            return;
        }
        let Ok(model) = self.xtb_uv_model() else {
            self.tab.xtb.uv_vis.pictures.preview = None;
            return;
        };
        let mut doc = self.tab.doc.clone();
        let Some(shown) = doc.models.get_mut(model) else {
            return;
        };
        shown.surface = Some(figure(&stamp.key, (iso, look)));
        if let Some(volume) = &mut shown.volume {
            volume.placed = None;
        }
        // A model shown as 2D only appears beside the drawing.
        if shown.display == reshiki::models3d::Display::TwoD {
            reshiki::models3d::set_display(&mut doc, model, reshiki::models3d::Display::Both);
        }
        self.tab.xtb.uv_vis.pictures.preview = Some((stamp, Box::new(doc)));
    }
}
