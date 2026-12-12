//! A placed reaction-path animation: its own object on the canvas that plays
//! its saved IRC frames, turns by dragging and keeps a still frame for print.
//! Playback replaces only the object's own ink; the scene stays cached.
#[cfg(not(target_arch = "wasm32"))]
use super::orbital_diagram::surfaces::{self, MeshRequest};
use super::{irc, thumbnails};
use crate::app::animation::{
    PATH_FRAME_SECONDS, PathSample, Playback, PlaybackMode, PlaybackSpeed,
};
use crate::app::document_tab::TabId;
use crate::app::{App, Message};
use iced::{Subscription, Task};
use reshiki::document::Point;
use reshiki::graphics::path_animation::{
    PathFrames, frame_primitives, frame_primitives_multi, panel_grid,
};
use reshiki::graphics::{
    EnergyProfileGeometry, Graphic, OrbitalPathLink, PathAnimation, PathOrbital, PathOrbitalPanel,
    StillFrame,
};
use reshiki::models3d::Style;
use reshiki::models3d::surface::{Figure, Look};
use reshiki::qcdata::{CalcResult, Frame, IrcPath};
use reshiki::scene::Primitive;
use std::sync::Arc;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app) mod export;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests;
pub(in crate::app) mod view;

/// What the Path tab, the object's bar, its menu and Properties ask for.
#[derive(Clone, Debug)]
pub(crate) enum Action {
    Place,
    PlaceOrbitals,
    Toggle(u64),
    Export(u64),
    Seek(u64, usize),
    /// Arrow keys on the Properties timeline step the selected object.
    Step(i32),
    /// The bar's speed button: each speed in turn, ¼× after 2×.
    CycleSpeed,
    Speed(PlaybackSpeed),
    Repeat(PlaybackMode),
    Edit(u64, Edit),
    Tick,
    /// The window lost focus: ask whether it was minimized.
    Unfocused,
    /// The window was minimized (`true`) or is shown again (`false`).
    Hidden(bool),
}

/// Display mode of a placed path animation on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewMode {
    Structure,
    Single,
    Multi,
}

/// Saved changes to one object; each is one undo step.
#[derive(Clone, Debug)]
pub(crate) enum Edit {
    Still(StillFrame),
    Style(Style),
    Card(bool),
    Turn(bool),
    ViewMode(ViewMode),
    Orbital(Option<PathOrbital>),
    TogglePanel(PathOrbital),
    IncludeStructure(bool),
    ShowLabels(bool),
    View([f32; 4]),
    ResetView,
}

message_from!(Action, |action| Message::Xtb(crate::app::xtb::Action::Ts(
    super::Action::Animation(action)
)));

/// The object's width and height in bond lengths, as in the approved mock (36:28).
const SIZE: (f32, f32) = (9., 7.);

/// Default canvas frame size in drawing units for `cells` synced views.
fn placed_size(cells: usize, bond: f32) -> (f32, f32) {
    if cells <= 1 {
        return (SIZE.0 * bond, SIZE.1 * bond);
    }
    let (cols, rows) = panel_grid(cells);
    let cell_w = 6.5 * bond;
    let cell_h = 6.8 * bond;
    (
        (cols as f32 * cell_w + 1.2 * bond).max(SIZE.0 * bond),
        (rows as f32 * cell_h + 1.0 * bond).max(SIZE.1 * bond),
    )
}
/// Degrees turned per frame while "Turn while playing" is on: one turn in 120 frames.
const SPIN_DEGREES: f32 = 3.;
pub(in crate::app) const OUTDATED: &str = "Outdated · recalculate the path to play it";
/// A still-only object: its kept frames were damaged when the file was read.
pub(in crate::app) const NOT_LINKED: &str = "Not linked · frames didn't match, place it again";
/// Path orbital meshes are built by the desktop app only; the web keeps no
/// orbital choice it could not draw.
pub(in crate::app) const ORBITALS: bool = cfg!(not(target_arch = "wasm32"));

/// The playing or scrubbed object: its frames, position and the ink drawn in
/// place of its still frame.
pub(in crate::app) struct Session {
    tab: TabId,
    pub(in crate::app) id: u64,
    link: OrbitalPathLink,
    geometries: Arc<[EnergyProfileGeometry]>,
    pub(in crate::app) position: Playback,
    /// Extra turn about the vertical axis while playing.
    spin: f32,
    /// The window is minimized: the timer waits.
    hidden: bool,
    /// The object and mesh registry as last drawn, so a moved or restyled
    /// object, or a newly built orbital, is drawn again.
    drawn: Option<(Graphic, u64)>,
    pub(in crate::app) ink: Vec<Primitive>,
    figure: Option<Figure>,
    panel_figures: Vec<Option<Figure>>,
}

/// One frame with the bonds its geometry makes, as IRC playback perceives them.
pub(in crate::app::xtb) fn geometry(mut frame: Frame) -> Option<EnergyProfileGeometry> {
    frame.drawing_atoms.clear();
    let bonds = thumbnails::bonds(&frame)?;
    Some(EnergyProfileGeometry {
        frame,
        bonds,
        forming: vec![],
        breaking: vec![],
    })
}

/// Every frame the object keeps, ready to draw.
pub(in crate::app) fn geometries(path: &PathFrames) -> Option<Arc<[EnergyProfileGeometry]>> {
    (0..path.len()).map(|i| geometry(path.frame(i)?)).collect()
}

/// The frames an object keeps of `path`, with the energy readout when the
/// path has a reactant reference.
pub(in crate::app::xtb) fn path_frames(
    path: &IrcPath,
    reference: Option<f64>,
) -> Option<PathFrames> {
    let t = &path.trajectory;
    let samples = reference
        .and_then(|reference| {
            (0..path.steps())
                .map(|i| {
                    let sample = PathSample::from_irc(path, reference, i)?;
                    Some([sample.s as f32, sample.energy_kcal as f32])
                })
                .collect::<Option<Vec<_>>>()
        })
        .unwrap_or_default();
    let frames = PathFrames {
        numbers: t.numbers.clone(),
        charge: t.charge,
        multiplicity: t.multiplicity,
        positions: t.positions_angstrom.iter().map(|&v| v as f32).collect(),
        samples,
    };
    (frames.len() == path.steps() && !frames.is_empty()).then_some(frames)
}

/// The view a new object opens with: the TS's broadest side.
pub(in crate::app::xtb) fn opening_view(geometry: &EnergyProfileGeometry) -> [f32; 4] {
    let points: Vec<_> = geometry
        .frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|v| v as f32))
        .collect();
    reshiki::models3d::initial_rotation(&points)
}

/// Turn `rotation` by `degrees` about the screen's vertical axis.
fn spun(rotation: [f32; 4], degrees: f32) -> [f32; 4] {
    // `turn` takes screen pixels of 0.01 radian.
    reshiki::models3d::turn(rotation, degrees.to_radians() * 100., 0., false)
}

#[cfg(not(target_arch = "wasm32"))]
struct MeshSource {
    result: Arc<CalcResult>,
    plot: super::orbital_diagram::Plot,
    orbitals: Vec<PathOrbital>,
    iso: f32,
    still: usize,
    /// Nearest first. Empty for objects without a playback session.
    nearby: Vec<usize>,
}

/// Count each distinct mesh once, including cache hits so a full cache
/// doesn't keep evicting earlier requests while playback is paused.
#[cfg(not(target_arch = "wasm32"))]
fn mesh_window(sources: &[MeshSource], capacity: usize) -> impl Iterator<Item = MeshRequest<'_>> {
    let mut seen = std::collections::HashSet::new();
    let active = sources.iter().find(|source| !source.nearby.is_empty());
    let current = active.and_then(|s| Some((s, *s.nearby.first()?)));
    let stills = sources
        .iter()
        .filter(|s| s.nearby.first() != Some(&s.still))
        .map(|s| (s, s.still));
    let neighbors = active.into_iter().flat_map(|s| {
        s.nearby
            .iter()
            .skip(1)
            .copied()
            .filter(|&k| k != s.still)
            .map(move |k| (s, k))
    });
    current
        .into_iter()
        .chain(stills)
        .chain(neighbors)
        .flat_map(|(source, sample)| source.orbitals.iter().map(move |&o| (source, sample, o)))
        .filter_map(move |(source, sample, orbital)| {
            let diagram = &source.plot.diagram;
            let path = irc::saved(&source.result)?;
            let frame = path.orbital_frame(diagram.frames.get(sample)?.path_index)?;
            let key = surfaces::key(diagram, orbital, sample, source.iso, &frame)?;
            seen.insert(key.clone()).then_some(MeshRequest {
                plot: &source.plot,
                iso: source.iso,
                sample,
                orbital,
                frame,
                key,
            })
        })
        .take(capacity)
}

impl App {
    fn path_animation_of(&self, id: u64) -> Option<(&Graphic, &PathAnimation)> {
        let g = self.tab.doc.graphics.iter().find(|g| g.id == id)?;
        Some((g, g.path_animation.as_deref()?))
    }

    /// The selected path animation, when it is the whole selection.
    pub(in crate::app) fn selected_path_animation(&self) -> Option<(&Graphic, &PathAnimation)> {
        let [id] = self.tab.selected.as_slice() else {
            return None;
        };
        self.path_animation_of(*id)
    }

    /// The linked path result, light or full, for its orbitals.
    fn path_animation_result(&self, link: &OrbitalPathLink) -> Option<Arc<CalcResult>> {
        self.tab
            .doc
            .science
            .results
            .iter()
            .rev()
            .find(|s| {
                s.attachment == link.attachment
                    && reshiki::science::result_key(&s.result) == link.result
                    && irc::saved(&s.result).is_some()
            })
            .map(|s| s.result.clone())
    }

    pub(in crate::app) fn path_animation_unavailable(
        &self,
        animation: &PathAnimation,
    ) -> Option<&'static str> {
        if animation.still_only || animation.path.is_empty() {
            Some(NOT_LINKED)
        } else {
            (!self.path_animation_current(animation)).then_some(OUTDATED)
        }
    }

    /// The object's path result is in this file, still matches the drawing,
    /// and still has the frames the object keeps. A light save keeps the
    /// result without its frames, so it stays current.
    pub(in crate::app) fn path_animation_current(&self, animation: &PathAnimation) -> bool {
        let link = &animation.link;
        self.tab
            .doc
            .science
            .results
            .iter()
            .enumerate()
            .any(|(i, s)| {
                s.attachment == link.attachment
                    && irc::saved(&s.result).is_some()
                    && reshiki::science::result_key(&s.result) == link.result
                    && self.xtb_stored_current((i, s))
                    && self
                        .path_frames_fingerprint(&s.result)
                        .is_none_or(|fingerprint| fingerprint == animation.source)
            })
    }

    /// [`PathFrames::fingerprint`] of a result's IRC frames, remembered per
    /// result; `None` when a light save left no frames to compare.
    fn path_frames_fingerprint(&self, result: &Arc<CalcResult>) -> Option<String> {
        let path = irc::saved(result).filter(|p| p.has_frames())?;
        let mut known = self.tab.xtb.path_surfaces.fingerprints.borrow_mut();
        known.retain(|(weak, _)| weak.strong_count() > 0);
        if let Some((_, fingerprint)) = known
            .iter()
            .find(|(weak, _)| std::ptr::eq(weak.as_ptr(), Arc::as_ptr(result)))
        {
            return Some(fingerprint.clone());
        }
        let fingerprint = path_frames(path, None).map_or_else(String::new, |f| f.fingerprint());
        known.push((Arc::downgrade(result), fingerprint.clone()));
        Some(fingerprint)
    }

    /// The isovalue and look the object draws its orbital with: its own once
    /// chosen, else the Orbitals tab's.
    fn path_animation_look(&self, animation: &PathAnimation) -> (f32, Look) {
        animation
            .surface
            .as_ref()
            .map_or_else(|| self.tab.xtb.orbitals.appearance(), |f| (f.iso, f.look))
    }

    /// The still frame's orbital surface for a specific `orbital`.
    fn path_animation_still_figure_for(
        &self,
        animation: &PathAnimation,
        orbital: PathOrbital,
    ) -> Option<Figure> {
        if animation.still_only {
            return None;
        }
        let result = self.path_animation_result(&animation.link)?;
        App::xtb_path_figure(
            irc::saved(&result)?,
            orbital,
            animation.still_index(),
            self.path_animation_look(animation),
            false,
        )
    }

    /// The still frame's orbital surface, named even before its mesh is
    /// built; `None` when the path has no orbital coefficients (a light save).
    fn path_animation_still_figure(&self, animation: &PathAnimation) -> Option<Figure> {
        let orbital = animation.orbital?;
        self.path_animation_still_figure_for(animation, orbital)
    }

    /// Clean caption for `orbital` on `animation`'s linked path result.
    pub(super) fn path_animation_orbital_label(
        &self,
        animation: &PathAnimation,
        orbital: PathOrbital,
    ) -> String {
        let Some(result) = self.path_animation_result(&animation.link) else {
            return match orbital {
                PathOrbital::Canonical(track) => format!("Track {}", track + 1),
                PathOrbital::Localized(rank) => format!("Localized {}", rank + 1),
            };
        };
        let Some(path) = irc::saved(&result) else {
            return String::new();
        };
        let Some(plot) = super::orbital_diagram::Plot::new(path) else {
            return String::new();
        };
        match orbital {
            PathOrbital::Canonical(track) => {
                if let Some((_, t)) = plot.tracks().find(|&(id, _)| id == track) {
                    let level = plot.level(t, plot.ts);
                    plot.spin_label(plot.frontier_name(plot.ts, level))
                } else {
                    plot.spin_label(plot.track_name(track))
                }
            }
            PathOrbital::Localized(rank) => {
                let names = self.xtb_ibo_names(&result);
                plot.diagram
                    .ibos
                    .get(rank)
                    .map(|t| reshiki::path_orbitals::localized::label(t, &names))
                    .unwrap_or_else(|| format!("Localized {}", rank + 1))
            }
        }
    }

    /// Default HOMO / LUMO tracks for seeding a multi-orbital view when
    /// switching from Structure-only.
    fn path_animation_default_orbitals(&self, animation: &PathAnimation) -> Vec<PathOrbital> {
        let Some(result) = self.path_animation_result(&animation.link) else {
            return vec![];
        };
        let Some(path) = irc::saved(&result) else {
            return vec![];
        };
        let Some(plot) = super::orbital_diagram::Plot::new(path) else {
            return vec![];
        };
        let Some(homo) = plot.homo(plot.ts) else {
            return plot
                .tracks()
                .take(2)
                .map(|(id, _)| PathOrbital::Canonical(id))
                .collect();
        };
        let mut tracks: Vec<_> = plot
            .tracks()
            .map(|(id, track)| (plot.level(track, plot.ts), id))
            .filter(|&(level, _)| level == homo || level == homo + 1)
            .collect();
        tracks.sort_unstable();
        tracks
            .into_iter()
            .map(|(_, id)| PathOrbital::Canonical(id))
            .collect()
    }

    /// Why an object's chosen orbital cannot show, if it cannot.
    pub(in crate::app) fn path_animation_orbital_note(
        &self,
        animation: &PathAnimation,
    ) -> Option<&'static str> {
        if animation.is_multi_orbital() {
            return animation
                .panels
                .iter()
                .any(|p| {
                    self.path_animation_still_figure_for(animation, p.orbital)
                        .is_none()
                })
                .then_some("Orbitals need full results");
        }
        (animation.orbital.is_some() && self.path_animation_still_figure(animation).is_none())
            .then_some("Orbital needs full results")
    }

    /// "Place animation" in the Path tab: one object linked to the shown path.
    pub(super) fn xtb_place_path_animation(&mut self) {
        self.xtb_place_path_animation_with(None);
    }

    /// "Place on canvas" in the Path tab's Orbitals section: place the checked
    /// orbital tracks as a synced multi-orbital (or single-orbital) animation.
    pub(super) fn xtb_place_orbital_animation(&mut self) {
        let Some(shown) = self.xtb_shown().filter(|s| !s.stale) else {
            return;
        };
        let result = shown.stored.result.clone();
        let Some(path) = irc::saved(&result) else {
            return;
        };
        let Some(plot) = super::orbital_diagram::Plot::new(path) else {
            return;
        };
        let selected = self.xtb_orbital_export_selection(&result, path, &plot);
        if selected.is_empty() {
            self.status = "Select one or more orbitals to place on the canvas".into();
            return;
        }
        self.xtb_place_path_animation_with(Some(selected));
    }

    fn xtb_place_path_animation_with(
        &mut self,
        checked_orbitals: Option<Vec<(PathOrbital, String)>>,
    ) {
        let Some(shown) = self.xtb_shown() else {
            return;
        };
        let result = shown.stored.result.clone();
        let attachment = shown.stored.attachment;
        let (ready, stale) = (irc::animatable(&shown).is_some(), shown.stale);
        let Some(path) = irc::saved(&result).filter(|_| ready) else {
            self.status = if stale {
                "The drawing changed after this path was calculated".into()
            } else {
                "This path has no saved frames to animate".into()
            };
            return;
        };
        let reference = super::optimized_reactant_energy(&result);
        let values = path.trajectory.positions_angstrom.len();
        if values > PathFrames::MAX_VALUES {
            self.status = format!(
                "{} · {} frames of {} atoms",
                reshiki::graphics::path_animation::TOO_LARGE,
                path.steps(),
                path.trajectory.numbers.len()
            );
            return;
        }
        let Some((frames, all)) =
            path_frames(path, reference).and_then(|f| Some((geometries(&f)?, f)))
        else {
            self.status = "The path frames could not be read".into();
            return;
        };
        let ts = path.ts_index.min(path.steps() - 1);
        let Some(still) = frames.get(ts).cloned() else {
            return;
        };
        let reach = frames
            .iter()
            .filter_map(|g| reshiki::graphics::path_animation::frame_reach(g, Style::default()))
            .fold(0., f32::max);
        if reach <= 0. {
            return;
        }
        let mut animation = PathAnimation {
            link: OrbitalPathLink {
                result: reshiki::science::result_key(&result),
                attachment,
            },
            source: all.fingerprint(),
            path: all,
            ts,
            ends: path.reached,
            reach,
            still: StillFrame::Ts,
            rotation: opening_view(&still),
            still_geometry: still,
            style: Style::default(),
            orbital: None,
            orbital_label: String::new(),
            surface: None,
            panels: vec![],
            include_structure: false,
            show_labels: true,
            card: true,
            turn: false,
            still_only: false,
            repaired: false,
        };
        // The object starts as the Path tab's box shows the path.
        if let Some(view) = self.xtb_irc_view_of(&result) {
            animation.rotation = view.rotation;
            animation.style = view.style;
            animation.card = view.card;
            // Zoomed in, the box shows less than the frame holds: the object
            // keeps its fit, so nothing paints past its frame.
            animation.reach /= view.zoom.min(1.);
        }
        match checked_orbitals {
            Some(selected) if ORBITALS && selected.len() == 1 => {
                if let Some((orbital, label)) = selected.into_iter().next() {
                    animation.orbital = Some(orbital);
                    animation.orbital_label = label;
                    animation.surface = self.path_animation_still_figure(&animation);
                }
            }
            Some(selected) if ORBITALS && selected.len() > 1 => {
                animation.panels = selected
                    .into_iter()
                    .take(PathAnimation::MAX_PANELS)
                    .map(|(orbital, label)| PathOrbitalPanel {
                        orbital,
                        label,
                        surface: self.path_animation_still_figure_for(&animation, orbital),
                    })
                    .collect();
            }
            _ => {
                animation.orbital = self
                    .tab
                    .xtb
                    .orbital_diagram
                    .shown_on(path)
                    .filter(|_| ORBITALS);
                if let Some(orbital) = animation.orbital {
                    animation.orbital_label =
                        self.path_animation_orbital_label(&animation, orbital);
                }
                animation.surface = self.path_animation_still_figure(&animation);
            }
        }
        let doc = &self.tab.doc;
        let bond = doc.drawing_style.bond_length_world;
        let (width, height) = placed_size(animation.cell_count(), bond);
        // Below everything already drawn, aligned with its left edge.
        let center = reshiki::scene::selection_bounds(doc, &doc.all_ids())
            .map_or(Point::new(width / 2., height / 2.), |(lo, hi)| {
                Point::new(lo.x + width / 2., hi.y + bond + height / 2.)
            });
        let count = animation.panels.len();
        let id = doc.next_id();
        let before = doc.clone();
        self.tab.doc.graphics.push(Graphic::path_animation(
            id, center, width, height, animation,
        ));
        self.error = false;
        self.changed(before);
        if self.error {
            return;
        }
        self.select_placed_figure(vec![id]);
        self.status = if count > 1 {
            format!(
                "Placed {count} synced orbitals on the canvas · {} undoes",
                crate::app::shortcuts::undo_key()
            )
        } else {
            format!(
                "Placed the path animation · {} undoes",
                crate::app::shortcuts::undo_key()
            )
        };
    }

    /// The object's bar and turn drag on the canvas.
    pub(in crate::app) fn path_animation_canvas(&mut self, edit: crate::canvas::PathEdit) {
        use crate::canvas::PathEdit;
        let action = match edit {
            PathEdit::Toggle(id) => Action::Toggle(id),
            PathEdit::Seek(id, frame) => Action::Seek(id, frame),
            PathEdit::CycleSpeed => Action::CycleSpeed,
            PathEdit::View(id, rotation) => Action::Edit(id, Edit::View(rotation)),
            PathEdit::ResetView(id) => Action::Edit(id, Edit::ResetView),
        };
        let _ = self.path_animation_action(action);
    }

    pub(super) fn path_animation_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Place => {
                self.xtb_place_path_animation();
                return crate::app::focus_drawing();
            }
            Action::PlaceOrbitals => {
                self.xtb_place_orbital_animation();
                return crate::app::focus_drawing();
            }
            Action::Export(id) => {
                #[cfg(not(target_arch = "wasm32"))]
                return self.gif_export_action(crate::app::gif_export::Action::OpenPath(id));
                #[cfg(target_arch = "wasm32")]
                let _ = id;
            }
            Action::Toggle(id) => {
                let mode = self.appearance.playback_mode;
                if let Some(session) = self.path_animation_session(id) {
                    let len = session.geometries.len();
                    session.position.toggle(mode, len);
                    if !session.position.playing {
                        session.spin = 0.;
                    }
                    self.path_animation_show();
                }
            }
            Action::Seek(id, frame) => self.path_animation_seek(id, |_| frame),
            Action::Step(direction) => {
                if let Some((g, _)) = self.selected_path_animation()
                    && self
                        .path_animation_frame(g.id)
                        .is_some_and(|(_, playing)| !playing)
                {
                    let id = g.id;
                    self.path_animation_seek(id, |frame| {
                        frame.saturating_add_signed(direction as isize)
                    });
                }
            }
            Action::CycleSpeed => {
                self.xtb_irc_speed(self.appearance.playback_speed.next());
            }
            Action::Speed(speed) => self.xtb_irc_speed(speed),
            Action::Repeat(mode) => self.xtb_irc_mode(mode),
            Action::Edit(id, edit) => self.path_animation_edit(id, edit),
            Action::Tick => self.path_animation_tick(),
            Action::Unfocused => {
                return iced::window::latest()
                    .then(|window| match window {
                        Some(window) => iced::window::is_minimized(window),
                        None => Task::done(None),
                    })
                    .map(|minimized| Action::Hidden(minimized == Some(true)).into());
            }
            Action::Hidden(hidden) => {
                if let Some(session) = &mut self.path_animation {
                    session.hidden = hidden;
                }
            }
        }
        Task::none()
    }

    fn path_animation_seek(&mut self, id: u64, frame: impl FnOnce(usize) -> usize) {
        if let Some(session) = self.path_animation_session(id) {
            let len = session.geometries.len();
            session.position.seek(frame(session.position.frame), len);
            self.path_animation_show();
        }
    }

    /// The session for `id`, started at its still frame when it is new. An
    /// Outdated object does not play.
    fn path_animation_session(&mut self, id: u64) -> Option<&mut Session> {
        let tab = self.tab.id;
        let (_, animation) = self.path_animation_of(id)?;
        if animation.still_only {
            self.status = NOT_LINKED.into();
            return None;
        }
        if !self.path_animation_current(animation) {
            self.status = OUTDATED.into();
            return None;
        }
        let reusable = self
            .path_animation
            .as_ref()
            .is_some_and(|s| s.tab == tab && s.id == id && s.link == animation.link);
        if !reusable {
            let link = animation.link.clone();
            let still = animation.still_index();
            let geometries = geometries(&animation.path)?;
            let mut position = Playback::default();
            position.seek(still, geometries.len());
            self.path_animation = Some(Session {
                tab,
                id,
                link,
                geometries,
                position,
                spin: 0.,
                hidden: false,
                drawn: None,
                ink: vec![],
                figure: None,
                panel_figures: vec![],
            });
        }
        // The canvas has one live slot: a path that plays or scrubs ends a
        // playing energy-profile animation.
        self.profile_animation = None;
        self.path_animation.as_mut()
    }

    fn path_animation_tick(&mut self) {
        let mode = self.appearance.playback_mode;
        let Some(session) = self.path_animation.as_mut() else {
            return;
        };
        let len = session.geometries.len();
        let turning = self
            .tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == session.id)
            .and_then(|g| g.path_animation.as_deref())
            .is_some_and(|a| a.turn);
        let advanced = session.position.advance(mode, len);
        if turning && session.position.playing {
            session.spin = (session.spin + SPIN_DEGREES) % 360.;
        }
        if advanced || turning {
            self.path_animation_show();
        }
    }

    /// Draw the session's frame again: only the object's own ink changes.
    fn path_animation_show(&mut self) {
        let Some(session) = self.path_animation.as_ref() else {
            return;
        };
        let Some((g, animation)) = self.path_animation_of(session.id) else {
            self.path_animation = None;
            return;
        };
        let frame = session.position.frame;
        let look = self.path_animation_look(animation);
        let result = self.path_animation_result(&animation.link);
        let path = result.as_deref().and_then(irc::saved);
        let figure = if animation.is_multi_orbital() {
            None
        } else {
            animation
                .orbital
                .and_then(|orbital| App::xtb_path_figure(path?, orbital, frame, look, true))
        };
        let panel_figures: Vec<Option<Figure>> = if animation.is_multi_orbital() {
            animation
                .panels
                .iter()
                .map(|p| App::xtb_path_figure(path?, p.orbital, frame, look, true))
                .collect()
        } else {
            vec![]
        };
        let Some(geometry) = session.geometries.get(frame) else {
            return;
        };
        let rotation = spun(animation.rotation, session.spin);
        let ink = if animation.is_multi_orbital() {
            frame_primitives_multi(
                g,
                animation,
                geometry,
                rotation,
                &panel_figures,
                session.position.playing,
                &self.tab.doc,
            )
        } else {
            frame_primitives(
                g,
                animation,
                geometry,
                rotation,
                figure.as_ref(),
                session.position.playing,
                &self.tab.doc,
            )
        };
        let drawn = (g.clone(), reshiki::models3d::surface::draw::generation());
        if let Some(session) = self.path_animation.as_mut() {
            session.ink = ink;
            session.figure = figure;
            session.panel_figures = panel_figures;
            session.drawn = Some(drawn);
        }
    }

    /// After every message: end a session whose object, tab or current path
    /// is gone, and draw again an object that moved, was restyled or turned.
    pub(in crate::app) fn sync_path_animation(&mut self) {
        let Some(session) = &self.path_animation else {
            return;
        };
        if session.tab != self.tab.id || self.tabs.temporary_depth != 0 {
            self.path_animation = None;
            return;
        }
        let current = self
            .path_animation_of(session.id)
            .filter(|(_, a)| a.link == session.link && self.path_animation_current(a))
            .map(|(g, _)| g);
        let meshes = reshiki::models3d::surface::draw::generation();
        match current {
            None => self.path_animation = None,
            Some(g)
                if !session
                    .drawn
                    .as_ref()
                    .is_some_and(|(drawn, built)| drawn == g && *built == meshes) =>
            {
                self.path_animation_show();
            }
            Some(_) => {}
        }
    }

    /// Ticks while the object plays and the window is shown; window focus and
    /// size tell when it is minimized and restored.
    pub(in crate::app) fn path_animation_subscription(&self) -> Subscription<Message> {
        let Some(session) = self
            .path_animation
            .as_ref()
            .filter(|s| s.position.playing && s.tab == self.tab.id)
        else {
            return Subscription::none();
        };
        let window = iced::event::listen_with(|event, _, _| {
            use iced::{Event, window};
            match event {
                Event::Window(window::Event::Unfocused) => Some(Action::Unfocused.into()),
                Event::Window(window::Event::Focused) => Some(Action::Hidden(false).into()),
                Event::Window(window::Event::Resized(size)) => {
                    Some(Action::Hidden(size.width < 1. || size.height < 1.).into())
                }
                _ => None,
            }
        });
        if session.hidden {
            return window;
        }
        let seconds = PATH_FRAME_SECONDS / self.appearance.playback_speed.factor();
        Subscription::batch([
            window,
            iced::time::every(Duration::from_secs_f32(seconds)).map(|_| Action::Tick.into()),
        ])
    }

    /// The ink drawn in place of the object's still frame, while one plays or
    /// shows another frame, also over the Path tab's IRC preview.
    pub(in crate::app) fn path_animation_overlay(
        &self,
    ) -> Option<crate::canvas::PathAnimationView<'_>> {
        let session = self
            .path_animation
            .as_ref()
            .filter(|s| s.tab == self.tab.id && !s.ink.is_empty())?;
        let shown = self
            .display_document()
            .graphics
            .iter()
            .find(|g| g.id == session.id);
        if shown != session.drawn.as_ref().map(|(g, _)| g) {
            return None;
        }
        Some(crate::canvas::PathAnimationView {
            id: session.id,
            ink: &session.ink,
            geometry: session.geometries.get(session.position.frame)?,
            surface: session.figure.as_ref(),
            panel_surfaces: &session.panel_figures,
            frame: session.position.frame,
            playing: session.position.playing,
        })
    }

    /// The frame an object shows now: its session's, or its still frame.
    pub(in crate::app) fn path_animation_frame(&self, id: u64) -> Option<(usize, bool)> {
        if let Some(session) = self.path_animation.as_ref().filter(|s| s.id == id) {
            return Some((session.position.frame, session.position.playing));
        }
        Some((self.path_animation_of(id)?.1.still_index(), false))
    }

    /// The readout for the object's current frame.
    pub(in crate::app) fn path_animation_readout(&self, id: u64) -> (String, Option<String>) {
        let Some((_, animation)) = self.path_animation_of(id).filter(|(_, a)| !a.still_only) else {
            return (String::new(), None);
        };
        let (frame, _) = self.path_animation_frame(id).unwrap_or_default();
        match animation.path.samples.get(frame) {
            Some(&sample) => {
                let sample = PathSample::saved(sample, frame, animation.ts, animation.ends);
                (
                    sample.frame_label(frame, animation.frames()),
                    Some(sample.readout(self.appearance.energy_unit, frame, animation.frames())),
                )
            }
            None => (
                format!(
                    "{} · frame {} of {}",
                    animation.frame_name(frame),
                    frame + 1,
                    animation.frames()
                ),
                None,
            ),
        }
    }

    fn path_animation_edit(&mut self, id: u64, edit: Edit) {
        let Some((_, animation)) = self.path_animation_of(id) else {
            return;
        };
        let mut next = animation.clone();
        let old_cells = animation.cell_count();
        match edit {
            Edit::Still(still) => {
                let still = match still {
                    StillFrame::Frame(_) => {
                        StillFrame::Frame(self.path_animation_frame(id).map_or(next.ts, |(f, _)| f))
                    }
                    named => named,
                };
                let Some(geometry) = next
                    .index(still)
                    .and_then(|index| next.path.frame(index))
                    .and_then(geometry)
                else {
                    return;
                };
                next.still = still;
                next.still_geometry = geometry;
                next.surface = self.path_animation_still_figure(&next);
                let panel_surfaces: Vec<_> = next
                    .panels
                    .iter()
                    .map(|p| self.path_animation_still_figure_for(&next, p.orbital))
                    .collect();
                for (panel, surface) in next.panels.iter_mut().zip(panel_surfaces) {
                    panel.surface = surface;
                }
            }
            Edit::Style(style) => next.style = style,
            Edit::Card(card) => next.card = card,
            Edit::Turn(turn) => next.turn = turn,
            Edit::ViewMode(mode) => match mode {
                ViewMode::Structure => {
                    next.orbital = None;
                    next.orbital_label.clear();
                    next.surface = None;
                    next.panels.clear();
                    next.include_structure = false;
                }
                ViewMode::Single => {
                    if !ORBITALS || next.still_only {
                        return;
                    }
                    let chosen = next
                        .orbital
                        .or_else(|| next.panels.first().map(|p| p.orbital))
                        .or_else(|| {
                            self.path_animation_default_orbitals(&next)
                                .into_iter()
                                .next()
                        });
                    next.panels.clear();
                    next.include_structure = false;
                    next.orbital = chosen;
                    next.orbital_label = chosen
                        .map(|o| self.path_animation_orbital_label(&next, o))
                        .unwrap_or_default();
                    next.surface = self.path_animation_still_figure(&next);
                }
                ViewMode::Multi => {
                    if !ORBITALS || next.still_only {
                        return;
                    }
                    if next.panels.is_empty() {
                        let mut seed = Vec::new();
                        if let Some(o) = next.orbital {
                            seed.push(o);
                        }
                        for o in self.path_animation_default_orbitals(&next) {
                            if !seed.contains(&o) {
                                seed.push(o);
                            }
                        }
                        if seed.is_empty() {
                            return;
                        }
                        next.panels = seed
                            .into_iter()
                            .take(PathAnimation::MAX_PANELS)
                            .map(|orbital| PathOrbitalPanel {
                                orbital,
                                label: self.path_animation_orbital_label(&next, orbital),
                                surface: self.path_animation_still_figure_for(&next, orbital),
                            })
                            .collect();
                    }
                    next.orbital = None;
                    next.orbital_label.clear();
                    next.surface = None;
                }
            },
            Edit::Orbital(orbital) => {
                next.panels.clear();
                next.include_structure = false;
                next.orbital = orbital.filter(|_| ORBITALS && !next.still_only);
                next.orbital_label = next
                    .orbital
                    .map(|o| self.path_animation_orbital_label(&next, o))
                    .unwrap_or_default();
                next.surface = None;
                next.surface = self.path_animation_still_figure(&next);
            }
            Edit::TogglePanel(orbital) => {
                if !ORBITALS || next.still_only {
                    return;
                }
                if let Some(pos) = next.panels.iter().position(|p| p.orbital == orbital) {
                    if next.panels.len() > 1 {
                        next.panels.remove(pos);
                    }
                } else if next.panels.len() < PathAnimation::MAX_PANELS {
                    next.orbital = None;
                    next.orbital_label.clear();
                    next.surface = None;
                    next.panels.push(PathOrbitalPanel {
                        orbital,
                        label: self.path_animation_orbital_label(&next, orbital),
                        surface: self.path_animation_still_figure_for(&next, orbital),
                    });
                }
            }
            Edit::IncludeStructure(on) => {
                if next.is_multi_orbital() {
                    next.include_structure = on;
                }
            }
            Edit::ShowLabels(on) => next.show_labels = on,
            Edit::View(rotation) => next.rotation = rotation,
            Edit::ResetView => next.rotation = opening_view(&next.still_geometry),
        }
        if *animation == next {
            return;
        }
        let new_cells = next.cell_count();
        let bond = self.tab.doc.drawing_style.bond_length_world;
        let before = self.tab.doc.clone();
        if let Some(g) = self.tab.doc.graphics.iter_mut().find(|g| g.id == id) {
            if old_cells != new_cells {
                let (old_w, old_h) = placed_size(old_cells, bond);
                let (new_w, new_h) = placed_size(new_cells, bond);
                if (g.axis_x.x - old_w).abs() < 1. && (g.axis_y.y - old_h).abs() < 1. {
                    g.axis_x = Point::new(new_w, 0.);
                    g.axis_y = Point::new(0., new_h);
                }
            }
            g.path_animation = Some(Box::new(next));
        }
        self.error = false;
        self.changed(before);
        if let Some(session) = self.path_animation.as_mut().filter(|s| s.id == id) {
            session.spin = 0.;
        }
        self.sync_path_animation();
    }

    /// Clicking a line in the orbital diagram shows it on the selected path
    /// animations of that path, or on all of them when none is selected.
    pub(super) fn xtb_path_animations_follow(
        &mut self,
        link: &OrbitalPathLink,
        orbital: Option<PathOrbital>,
    ) {
        let linked: Vec<u64> = self
            .tab
            .doc
            .graphics
            .iter()
            .filter(|g| {
                g.path_animation
                    .as_deref()
                    .is_some_and(|a| a.link == *link && !a.is_multi_orbital())
            })
            .map(|g| g.id)
            .collect();
        let selected: Vec<u64> = linked
            .iter()
            .copied()
            .filter(|id| self.tab.selected.contains(id))
            .collect();
        let targets = if selected.is_empty() {
            linked
        } else {
            selected
        };
        for id in targets {
            self.path_animation_edit(id, Edit::Orbital(orbital));
        }
    }

    /// Fill the displayed frame across all panels first, then the drawing's
    /// stills, then nearby samples. Stop at the shared registry's capacity.
    pub(in crate::app) fn path_animation_meshes(&mut self) -> Task<Message> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use super::orbital_diagram::{Plot, surfaces::Placed};
            use reshiki::graphics::path_animation::nearest_sample;

            if !self.xtb_path_build_free() {
                return Task::none();
            }
            let session = self
                .path_animation
                .as_ref()
                .map(|s| (s.id, s.position.frame));
            let check = Placed {
                revision: self.tab.revision,
                generation: reshiki::models3d::surface::draw::generation(),
                session,
                capacity: self.placed_mesh_capacity(),
            };
            if self.tab.xtb.path_surfaces.placed.as_ref() == Some(&check) {
                return Task::none();
            }
            let mut wanted = Vec::new();
            for g in &self.tab.doc.graphics {
                let Some(a) = g.path_animation.as_deref().filter(|a| !a.still_only) else {
                    continue;
                };
                let orbitals = a.all_orbitals();
                if orbitals.is_empty() {
                    continue;
                }
                let Some(result) = self.path_animation_result(&a.link) else {
                    continue;
                };
                let Some(path) = irc::saved(&result) else {
                    continue;
                };
                let Some(plot) = Plot::new(path) else {
                    continue;
                };
                let coordinates = path.orbital_coordinates();
                let Some(&still) = coordinates.get(a.still_index()) else {
                    continue;
                };
                let current = session
                    .filter(|(id, _)| *id == g.id)
                    .and_then(|(_, frame)| coordinates.get(frame).copied());
                let iso = self.path_animation_look(a).0;
                let Some(still) = nearest_sample(&plot.diagram, still, |_| true) else {
                    continue;
                };
                let nearby = current
                    .map(|cursor| Self::nearby_samples(&plot, cursor))
                    .unwrap_or_default();
                wanted.push(MeshSource {
                    result,
                    plot,
                    orbitals,
                    iso,
                    still,
                    nearby,
                });
            }
            for request in mesh_window(&wanted, check.capacity) {
                if let Some(task) = self.xtb_build_path_mesh(request) {
                    return task;
                }
            }
            self.tab.xtb.path_surfaces.placed = Some(check);
        }
        Task::none()
    }

    /// Close any session when the tab changes.
    pub(in crate::app) fn end_path_animation(&mut self) {
        self.path_animation = None;
    }
}
