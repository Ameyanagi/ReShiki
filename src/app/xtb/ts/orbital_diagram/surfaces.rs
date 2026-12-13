//! The selected orbital on the 3D path animation and in reactant, TS and product thumbnails.
//! Each frame shows the nearest computed sample's phase-aligned orbital; meshes are
//! built lazily, one at a time, off the UI thread.
#[cfg(not(target_arch = "wasm32"))]
use super::Action;
use super::Plot;
use crate::app::models3d::thumbnail::{Parts, Thumbnail};
use crate::app::{App, Message};
use iced::Task;
use iced::time::Instant;
use reshiki::graphics::path_animation;
use reshiki::models3d::surface::{Figure, Look, OrbitalRef, draw, mesh::Mesh};
use reshiki::qcdata::{Frame, Spin, walsh::WalshDiagram};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// A frame that stays this long counts as resting and gets the full-detail surface.
pub(crate) const SETTLE: Duration = Duration::from_millis(150);
/// Sampling threads for one background mesh.
const BACKGROUND_THREADS: usize = 2;

/// Finished meshes, compared by identity.
#[derive(Clone)]
pub(crate) struct Built(pub Arc<[Mesh; 2]>);

impl PartialEq for Built {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Reactant, TS and product thumbnail scenes, drawn off the UI thread.
#[derive(Clone, Debug)]
pub(crate) struct Pictures {
    identity: Identity,
    ends: [String; 3],
    parts: Arc<std::sync::Mutex<Option<[Parts; 3]>>>,
}

impl PartialEq for Pictures {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.parts, &other.parts)
    }
}

impl std::fmt::Debug for Built {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [drawing, _] = &*self.0;
        write!(f, "Built({} triangles)", drawing.triangles.len())
    }
}

/// A placed mesh with its cache key and the geometry used to compute it.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app::xtb::ts) struct MeshRequest<'a> {
    pub key: String,
    pub frame: Frame,
    pub plot: &'a Plot,
    pub orbital: Orbital,
    pub iso: f32,
    pub sample: usize,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(PartialEq)]
pub(in crate::app::xtb) struct Placed {
    pub revision: u64,
    pub generation: u64,
    pub session: Option<(u64, usize)>,
    pub capacity: usize,
}

/// Mesh keys of every sample for one track, and the work in flight.
#[derive(Default)]
pub(in crate::app::xtb) struct Surfaces {
    keys: Option<(Identity, Arc<[String]>)>,
    building: Option<String>,
    /// The playback frame at the last sync, to tell a moving preview from a resting one.
    frame: Option<usize>,
    /// When that frame last changed.
    pub(super) moved_at: Option<Instant>,
    /// The playback model draws the coarse mesh until the path rests.
    coarse: bool,
    /// Whether the path was playing at the last sync, to settle when it stops.
    was_playing: bool,
    failed: Vec<String>,
    thumbnails: Option<(Identity, [String; 3], Rc<[Thumbnail; 3]>)>,
    /// The thumbnail scenes being drawn, by their end keys.
    picturing: Option<[String; 3]>,
    /// Last settled window of placed orbital meshes.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app::xtb) placed: Option<Placed>,
    /// Fingerprints of results' IRC frames, for placed path animations.
    pub(in crate::app::xtb) fingerprints:
        std::cell::RefCell<Vec<(std::sync::Weak<reshiki::qcdata::CalcResult>, String)>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Identity {
    diagram: usize,
    orbital: Orbital,
    iso: u32,
}

/// The orbital shown on the path: a canonical character track or a ranked localized one.
pub(crate) use reshiki::graphics::PathOrbital as Orbital;

/// A sample's phase-aligned AO row and basis. Light saves have neither.
pub(in crate::app::xtb) fn row(
    diagram: &WalshDiagram,
    orbital: Orbital,
    sample: usize,
) -> Option<(&[f32], &reshiki::qcdata::BasisSet)> {
    let (row, basis) = match orbital {
        Orbital::Canonical(track) => {
            let point = diagram.point(diagram.tracks.get(track)?, sample)?;
            (point.coefficients, point.basis)
        }
        Orbital::Localized(rank) => {
            let point = diagram.ibo_point(rank, sample)?;
            (point.coefficients, point.basis)
        }
    };
    Some((row?, basis?))
}

/// One sample's mesh key: its phase-aligned row, geometry, basis and isovalue.
/// The registry is shared by every path, so two paths only share a mesh when
/// they would build the same one.
pub(in crate::app::xtb::ts) fn key(
    diagram: &WalshDiagram,
    orbital: Orbital,
    sample: usize,
    iso: f32,
    frame: &Frame,
) -> Option<String> {
    let (row, basis) = row(diagram, orbital, sample)?;
    let mut hash = std::hash::DefaultHasher::new();
    iso.to_bits().hash(&mut hash);
    for c in row {
        c.to_bits().hash(&mut hash);
    }
    // Saved paths keep coordinates as f32: hash what a reopened file has,
    // so a full save and reopen asks for the same mesh.
    let saved = |v: f64| (v as f32).to_bits();
    frame.numbers.hash(&mut hash);
    for xyz in &frame.positions_angstrom {
        xyz.map(saved).hash(&mut hash);
    }
    for shell in &basis.shells {
        (shell.atom, shell.l, shell.pure).hash(&mut hash);
        for value in shell.exponents_per_bohr2.iter().chain(&shell.coefficients) {
            saved(*value).hash(&mut hash);
        }
    }
    Some(format!("{}{:016x}", draw::PATH_ORBITAL, hash.finish()))
}

fn figure(key: &str, (iso, look): (f32, Look)) -> Figure {
    Figure {
        orbital: OrbitalRef {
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

impl Surfaces {
    /// A paused path still shows the coarse surface until its settle tick.
    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn settling(&self) -> bool {
        self.coarse
    }

    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn failed_keys(&self) -> &[String] {
        &self.failed
    }

    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(in crate::app::xtb) fn path_surfaces_building(&self) -> Option<&String> {
        self.building.as_ref()
    }

    /// Reactant, TS and product pictures of this track, once all three are built.
    pub(super) fn thumbnails(
        &self,
        diagram: &Arc<WalshDiagram>,
        orbital: Orbital,
        iso: f32,
    ) -> Option<Rc<[Thumbnail; 3]>> {
        let wanted = Identity {
            diagram: Arc::as_ptr(diagram) as usize,
            orbital,
            iso: iso.to_bits(),
        };
        let (id, _, thumbnails) = self.thumbnails.as_ref()?;
        (*id == wanted).then(|| thumbnails.clone())
    }
}

/// Small orbital pictures at the reactant, saddle and product.
pub(super) struct Strip {
    pub thumbnails: Rc<[Thumbnail; 3]>,
    pub labels: [&'static str; 3],
}

impl iced::widget::canvas::Program<Message> for Strip {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &iced::Renderer,
        theme: &iced::Theme,
        bounds: iced::Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        let mut frame = iced::widget::canvas::Frame::new(renderer, bounds.size());
        let cell = bounds.width / 3.;
        let size = iced::Size::new((cell - 8.).max(1.), (bounds.height - 14.).max(1.));
        for (i, (thumbnail, label)) in self.thumbnails.iter().zip(self.labels).enumerate() {
            let x = cell * (i as f32 + 0.5);
            thumbnail.draw(
                &mut frame,
                iced::Point::new(x, size.height / 2.),
                size,
                theme,
            );
            frame.fill_text(iced::widget::canvas::Text {
                content: label.into(),
                position: iced::Point::new(x, bounds.height - 6.),
                color: crate::appearance::muted(theme),
                size: 10.into(),
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            });
        }
        vec![frame.into_geometry()]
    }
}

impl App {
    /// A sampled geometry of the shown path, cloned only when work needs it.
    fn xtb_path_sample_frame(&self, plot: &Plot, sample: usize) -> Option<Frame> {
        let (_, _, path) = self.xtb_orbital_path()?;
        path.orbital_frame(plot.diagram.frames.get(sample)?.path_index)
    }

    /// After every message: put the selected orbital on the playback model, start
    /// the next missing mesh and prepare the thumbnails once their meshes exist.
    pub(in crate::app) fn xtb_path_orbitals_sync(&mut self) -> Task<Message> {
        self.xtb_orbital_export_sync();
        let appearance = self.tab.xtb.orbitals.appearance();
        let wanted = self.xtb_orbital_path().and_then(|(_, _, path)| {
            let plot = Plot::new(path)?;
            let orbital = self.tab.xtb.orbital_diagram.of(path).shown()?;
            plot.diagram.has_coefficients().then_some(())?;
            let cursor = self
                .xtb_irc_frame()
                .and_then(|f| path.orbital_coordinates().get(f).copied())
                .unwrap_or(0.);
            Some((plot, orbital, cursor))
        });
        let Some((plot, orbital, cursor)) = wanted else {
            if let Some(model) = self.xtb_irc_model_mut()
                && model
                    .surface
                    .as_ref()
                    .is_some_and(|f| f.orbital.result.starts_with(draw::PATH_ORBITAL))
            {
                model.surface = None;
                model.turning = false;
            }
            self.tab.xtb.path_surfaces.keys = None;
            self.tab.xtb.path_surfaces.coarse = false;
            return Task::none();
        };
        let identity = Identity {
            diagram: Arc::as_ptr(&plot.diagram) as usize,
            orbital,
            iso: appearance.0.to_bits(),
        };
        let keys = match &self.tab.xtb.path_surfaces.keys {
            Some((id, keys)) if *id == identity => keys.clone(),
            _ => {
                let Some(keys) = (0..plot.samples())
                    .map(|k| {
                        key(
                            &plot.diagram,
                            orbital,
                            k,
                            appearance.0,
                            &self.xtb_path_sample_frame(&plot, k)?,
                        )
                    })
                    .collect::<Option<Arc<[String]>>>()
                else {
                    return Task::none();
                };
                // A new orbital, path or isovalue. A build in flight finishes (its mesh
                // stays registered); the next build is the new selection's.
                self.tab.xtb.path_surfaces.keys = Some((identity, keys.clone()));
                keys
            }
        };
        let current = path_animation::nearest_sample(&plot.diagram, cursor, |_| true).unwrap_or(0);
        // Until the nearest sample is built, keep the nearest built one: no blank frames.
        let built = path_animation::nearest_sample(&plot.diagram, cursor, |k| {
            keys.get(k)
                .is_some_and(|key| draw::path_registered(key).is_some())
        });
        // A moving preview draws the coarse turning mesh (about 3.5 ms a frame for
        // the Claisen HOMO, against about 96 ms for the fine one). After SETTLE at
        // one frame, the settle timer's message brings in the fine mesh.
        let frame = self.xtb_irc_frame();
        let playing = self.xtb_irc_playing();
        let surfaces = &mut self.tab.xtb.path_surfaces;
        let frame_changed = std::mem::replace(&mut surfaces.frame, frame) != frame;
        if frame_changed {
            surfaces.moved_at = Some(Instant::now());
        }
        let stopped = std::mem::replace(&mut surfaces.was_playing, playing) && !playing;
        let moving = playing || surfaces.moved_at.is_some_and(|t| t.elapsed() < SETTLE);
        let mut coarse = false;
        if let Some(key) = keys.get(built.unwrap_or(current)) {
            let shown = figure(key, appearance);
            if let Some(model) = self.xtb_irc_model_mut() {
                if model.surface.as_ref() != Some(&shown) {
                    model.surface = Some(shown);
                }
                model.turning = moving;
                coarse = moving;
            }
        }
        self.tab.xtb.path_surfaces.coarse = coarse;
        let samples = [0, plot.ts, plot.samples() - 1];
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut tasks = vec![];
        #[cfg(not(target_arch = "wasm32"))]
        if (frame_changed && !playing) || stopped {
            // One tick SETTLE after this step or pause: the path rests unless it moves again.
            let tab = self.tab.id;
            tasks.push(Task::perform(
                async { tokio::time::sleep(SETTLE).await },
                move |()| Message::Tab(tab, Box::new(Action::Settle.into())),
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(ends) = samples
            .iter()
            .map(|&k| keys.get(k).cloned())
            .collect::<Option<Vec<_>>>()
            .and_then(|ends| <[String; 3]>::try_from(ends).ok())
            && self
                .tab
                .xtb
                .path_surfaces
                .thumbnails
                .as_ref()
                .is_none_or(|(id, k, _)| (*id, k) != (identity, &ends))
            && self.tab.xtb.path_surfaces.picturing.as_ref() != Some(&ends)
            && ends.iter().all(|k| draw::path_registered(k).is_some())
            && let Some(frames) = samples
                .iter()
                .map(|&k| self.xtb_path_sample_frame(&plot, k))
                .collect::<Option<Vec<_>>>()
        {
            self.tab.xtb.path_surfaces.picturing = Some(ends.clone());
            let tab = self.tab.id;
            let keys = ends.clone();
            tasks.push(Task::perform(
                crate::app::xtb::orbitals::off_thread(move || {
                    let points: Vec<_> = frames
                        .get(1)
                        .into_iter()
                        .flat_map(|ts| &ts.positions_angstrom)
                        .map(|p| p.map(|x| x as f32))
                        .collect();
                    let rotation = reshiki::models3d::initial_rotation(&points);
                    let parts: Option<Vec<_>> = frames
                        .iter()
                        .zip(&keys)
                        .map(|(frame, key)| {
                            Thumbnail::prepare(
                                frame,
                                &super::super::thumbnails::bonds(frame).unwrap_or_default(),
                                &[],
                                &[],
                                rotation,
                                Some(figure(key, appearance)),
                            )
                        })
                        .collect();
                    let parts = parts
                        .and_then(|parts| <[Parts; 3]>::try_from(parts).ok())
                        .ok_or("The thumbnail models could not be drawn")?;
                    Ok(Pictures {
                        identity,
                        ends: keys,
                        parts: Arc::new(std::sync::Mutex::new(Some(parts))),
                    })
                }),
                move |pictures| Message::Tab(tab, Box::new(Action::Pictures(pictures).into())),
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.xtb_path_build_free()
            && let Some((sample, key)) =
                path_animation::build_order(plot.samples(), plot.ts, current)
                    .into_iter()
                    .find_map(|k| {
                        let key = keys.get(k)?;
                        (draw::path_registered(key).is_none()
                            && !self.tab.xtb.path_surfaces.failed.contains(key))
                        .then(|| (k, key.clone()))
                    })
            && let Some((row, basis)) = row(&plot.diagram, orbital, sample).map(|(row, basis)| {
                (
                    row.iter().copied().map(f64::from).collect::<Vec<_>>(),
                    basis.clone(),
                )
            })
            && let Some(frame) = self.xtb_path_sample_frame(&plot, sample)
        {
            self.tab.xtb.path_surfaces.building = Some(key.clone());
            self.xtb.path_build = Some(self.tab.id);
            let points: Vec<_> = frame
                .positions_angstrom
                .iter()
                .map(|p| p.map(|x| x as f32))
                .collect();
            let tab = self.tab.id;
            // Background meshing leaves most cores to the drawing and the barrier.
            tasks.push(Task::perform(
                crate::app::xtb::orbitals::off_thread(move || {
                    crate::app::xtb::orbitals::compute::meshes_on(
                        &basis,
                        &row,
                        &points,
                        appearance.0,
                        BACKGROUND_THREADS,
                    )
                    .map(|m| Built(m.0))
                }),
                move |built| {
                    Message::Tab(tab, Box::new(Action::Surface(key.clone(), built).into()))
                },
            ));
        }
        Task::batch(tasks)
    }

    /// The same ordering for playback, stills and prefetch, including scans
    /// where the horizontal coordinate is a forming distance.
    pub(in crate::app::xtb) fn nearby_samples(plot: &Plot, cursor: f64) -> Vec<usize> {
        let mut samples: Vec<_> = (0..plot.samples()).collect();
        samples.sort_by(|&a, &b| {
            (plot.coordinate(a) - cursor)
                .abs()
                .total_cmp(&(plot.coordinate(b) - cursor).abs())
        });
        samples
    }

    /// `orbital` on frame `frame` of a placed path animation's `path`, drawn
    /// with `look`. A still frame names its nearest sample's mesh whether or
    /// not it is built yet; a playing frame takes the nearest built one.
    pub(in crate::app::xtb) fn xtb_path_figure(
        path: &reshiki::qcdata::IrcPath,
        orbital: Orbital,
        frame: usize,
        look: (f32, Look),
        built_only: bool,
    ) -> Option<Figure> {
        let plot = Plot::new(path)?;
        let cursor = *path.orbital_coordinates().get(frame)?;
        Self::nearby_samples(&plot, cursor)
            .into_iter()
            .filter_map(|k| {
                let sample = path.orbital_frame(plot.diagram.frames.get(k)?.path_index)?;
                key(&plot.diagram, orbital, k, look.0, &sample)
            })
            .take(4)
            .find(|key| !built_only || draw::path_registered(key).is_some())
            .map(|key| figure(&key, look))
    }

    /// Leave room for the Inspector's orbital preview in the shared registry.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app::xtb) fn placed_mesh_capacity(&self) -> usize {
        let preview = self
            .tab
            .xtb
            .path_surfaces
            .keys
            .as_ref()
            .map_or(0, |(_, keys)| keys.len());
        draw::PATH_LIMIT.saturating_sub(preview + self.xtb_uv_mesh_count())
    }

    /// Start one missing mesh from the bounded playback window.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app::xtb::ts) fn xtb_build_path_mesh(
        &mut self,
        request: MeshRequest<'_>,
    ) -> Option<Task<Message>> {
        let MeshRequest {
            key,
            frame,
            plot,
            orbital,
            iso,
            sample,
        } = request;
        if draw::path_registered(&key).is_some() || self.tab.xtb.path_surfaces.failed.contains(&key)
        {
            return None;
        }
        let (row, basis) = row(&plot.diagram, orbital, sample)?;
        let row: Vec<f64> = row.iter().copied().map(f64::from).collect();
        let basis = basis.clone();
        let points: Vec<_> = frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect();
        self.tab.xtb.path_surfaces.building = Some(key.clone());
        self.xtb.path_build = Some(self.tab.id);
        let tab = self.tab.id;
        Some(Task::perform(
            crate::app::xtb::orbitals::off_thread(move || {
                crate::app::xtb::orbitals::compute::meshes_on(
                    &basis,
                    &row,
                    &points,
                    iso,
                    BACKGROUND_THREADS,
                )
                .map(|m| Built(m.0))
            }),
            move |built| Message::Tab(tab, Box::new(Action::Surface(key.clone(), built).into())),
        ))
    }

    pub(super) fn xtb_path_pictures(&mut self, pictures: Result<Pictures, String>) {
        let surfaces = &mut self.tab.xtb.path_surfaces;
        let Ok(Pictures {
            identity,
            ends,
            parts,
        }) = pictures
        else {
            surfaces.picturing = None;
            return;
        };
        if surfaces.picturing.as_ref() == Some(&ends) {
            surfaces.picturing = None;
        }
        let parts = parts.lock().ok().and_then(|mut parts| parts.take());
        if let Some(parts) = parts {
            surfaces.thumbnails = Some((identity, ends, Rc::new(parts.map(Parts::finish))));
        }
    }

    /// One path-surface build runs at a time in the whole app. A closed tab's
    /// build no longer counts once its answer has nowhere to go.
    pub(in crate::app::xtb) fn xtb_path_build_free(&self) -> bool {
        self.xtb.path_build.is_none_or(|tab| {
            tab != self.tab.id && !self.tabs.background.iter().any(|t| t.id == tab)
        })
    }

    pub(super) fn xtb_path_surface_built(&mut self, key: String, built: Result<Built, String>) {
        if self.xtb.path_build == Some(self.tab.id) {
            self.xtb.path_build = None;
        }
        let surfaces = &mut self.tab.xtb.path_surfaces;
        if surfaces.building.as_ref() == Some(&key) {
            surfaces.building = None;
        }
        match built {
            Ok(Built(meshes)) => draw::register_path(key, meshes),
            Err(_) => {
                if surfaces.failed.len() == 64 {
                    surfaces.failed.remove(0);
                }
                surfaces.failed.push(key);
            }
        }
    }
}

/// Resolve the exact nearest sample on the export worker, including cold meshes.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app::xtb) fn export_figure(
    path: &reshiki::qcdata::IrcPath,
    plot: &Plot,
    orbital: Orbital,
    frame: usize,
    appearance: (f32, Look),
    cache: &mut std::collections::HashMap<usize, Arc<[Mesh; 2]>>,
) -> Result<(Figure, Arc<[Mesh; 2]>), String> {
    let coordinate = *path
        .orbital_coordinates()
        .get(frame)
        .ok_or("Missing orbital frame.")?;
    let i = path_animation::nearest_sample(&plot.diagram, coordinate, |_| true).unwrap_or(0);
    if let Some(meshes) = cache.get(&i) {
        return Ok((figure(draw::EXPORT_ORBITAL, appearance), meshes.clone()));
    }
    let sample = plot
        .diagram
        .frames
        .get(i)
        .and_then(|s| path.orbital_frame(s.path_index))
        .ok_or("Missing orbital sample.")?;
    let key = key(&plot.diagram, orbital, i, appearance.0, &sample)
        .ok_or("Missing orbital coefficients.")?;
    let meshes = if let Some(meshes) = draw::path_registered(&key) {
        meshes
    } else {
        let (coefficients, basis) =
            row(&plot.diagram, orbital, i).ok_or("Missing orbital coefficients.")?;
        let coefficients = coefficients
            .iter()
            .copied()
            .map(f64::from)
            .collect::<Vec<_>>();
        let points = sample
            .positions_angstrom
            .iter()
            .map(|p| p.map(|v| v as f32))
            .collect::<Vec<_>>();
        crate::app::xtb::orbitals::compute::export_mesh(
            basis,
            &coefficients,
            &points,
            appearance.0,
            BACKGROUND_THREADS,
        )?
    };
    cache.insert(i, meshes.clone());
    Ok((figure(draw::EXPORT_ORBITAL, appearance), meshes))
}

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests {
    use super::super::irc;
    use super::super::tests::{HOMO, app_with_diagram, diagram, sample_key, with_coefficients};
    use super::*;

    #[test]
    fn placed_and_exported_orbitals_use_the_paths_sample_coordinates() {
        let (app, result) = app_with_diagram();
        let orbital = Orbital::Canonical(HOMO);
        let appearance = app.tab.xtb.orbitals.appearance();
        let mut path = irc::saved(&result).unwrap().clone();
        let frame = path.ts_index;
        assert_eq!(path.arc_lengths_sqrt_amu_bohr[frame], 0.);
        for forming_distances in [vec![3.6, 2.4, 1.5], vec![]] {
            path.forming_distances_angstrom = forming_distances;
            let mut spectrum = diagram(path.orbital_coordinates());
            with_coefficients(&mut spectrum);
            path.orbitals.publish(Arc::new(spectrum));
            let plot = Plot::new(&path).unwrap();
            let expected = sample_key(&plot.diagram, &path, HOMO, frame, appearance.0);

            let placed = App::xtb_path_figure(&path, orbital, frame, appearance, false).unwrap();
            let mut exported = std::collections::HashMap::new();
            export_figure(&path, &plot, orbital, frame, appearance, &mut exported).unwrap();
            assert_eq!(
                (
                    placed.orbital.result,
                    exported.into_keys().collect::<Vec<_>>()
                ),
                (expected, vec![frame]),
                "forming distances: {:?}",
                path.forming_distances_angstrom
            );
        }
    }
}
