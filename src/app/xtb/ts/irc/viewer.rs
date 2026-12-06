//! The dock's own 3D box: the IRC frame Animate IRC is on, or the phase of
//! the vibration that plays, drawn by the placed path animation's renderer
//! with its own view. The drawing and its 3D models never change while a
//! path or a vibration plays.
use super::super::path_animation::{geometries, opening_view, path_frames};
use crate::app::{App, Message};
use iced::time::Instant;
use iced::widget::canvas;
use iced::{Point, Rectangle, mouse};
use reshiki::document::Document;
use reshiki::graphics::path_animation::{PathFrames, frame_reach, frame_view};
use reshiki::graphics::{
    EnergyProfileGeometry, Graphic, OrbitalPathLink, PathAnimation, StillFrame,
};
use reshiki::models3d::{Background, Style, surface::Figure};
use reshiki::qcdata::{CalcResult, IrcEndpoint};
use std::sync::{Arc, Weak};
use std::time::Duration;

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests;

/// Turns, zooms and resets from the box, and whether it is in view.
#[derive(Clone, Debug)]
pub(crate) enum Action {
    Turn(f32, f32),
    Zoom(f32),
    Reset,
    Shown(bool),
}

/// How the box shows a path: the camera and the model's look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub rotation: [f32; 4],
    /// 1 fits the widest frame; larger is closer.
    pub zoom: f32,
    pub style: Style,
    pub card: bool,
}

const ZOOM: std::ops::RangeInclusive<f32> = 0.5..=4.;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// One arrow key turns as far as a 16 px drag.
const KEY_TURN: f32 = 16.;
/// One scroll line, or one + or − key.
const ZOOM_STEP: f32 = 1.1;
/// The canvas's temporary box, in bond lengths.
const CANVAS_BOX: (f32, f32) = (6., 4.5);
/// The box's shortest displacement arrow, in its pixels.
const ARROW_PX: f32 = 8.;

/// Every frame of the shown path, ready to draw, and the view it opens with.
pub(in crate::app::xtb) struct Frames {
    result: Weak<CalcResult>,
    key: Key,
    /// The saddle's frame, whose broadest side a box opens on.
    ts: usize,
    geometries: Arc<[EnergyProfileGeometry]>,
    /// The widest frame's reach: one scale for every frame.
    reach: f32,
    initial: View,
    kept: Arc<std::sync::Mutex<Kept>>,
}

/// One period of the playing vibration, ready to draw, and the view it
/// opens with.
pub(in crate::app::xtb) struct Vibration {
    pub(in crate::app::xtb) result: Weak<CalcResult>,
    /// What the phases were made for: the attachment, the mode and its
    /// amplitude.
    pub(in crate::app::xtb) made_for: (u64, usize, f32),
    key: Key,
    geometries: Arc<[EnergyProfileGeometry]>,
    /// Each phase's positions (Å) and the mode's displacement vector.
    positions: Arc<[Vec<[f64; 3]>]>,
    vector: Arc<[f64]>,
    /// The widest phase's reach (Å), with room for the arrows past it.
    reach: f32,
    initial: View,
    kept: Arc<std::sync::Mutex<Kept>>,
}

/// How far (Å) the displacement arrows reach past the atoms at
/// `positions`: each atom's distance from their centre plus its arrow,
/// beyond the farthest atom. Arrows are `amplitude × ARROW_SCALE` Å long for
/// the atom that moves most.
fn arrow_room(positions: &[[f64; 3]], vector: &[f64], amplitude: f32) -> f32 {
    let (directions, _) = vector.as_chunks::<3>();
    let size = |d: &[f64; 3]| d.iter().map(|x| x * x).sum::<f64>().sqrt();
    let largest = directions.iter().map(size).fold(0., f64::max);
    if largest <= 0. || positions.is_empty() {
        return 0.;
    }
    let length = f64::from(amplitude * crate::app::xtb::vibrations::ARROW_SCALE) / largest;
    let count = positions.len() as f64;
    let center = positions.iter().fold([0.; 3], |[x, y, z], p| {
        [x + p[0] / count, y + p[1] / count, z + p[2] / count]
    });
    let from = |p: &[f64; 3]| size(&[p[0] - center[0], p[1] - center[1], p[2] - center[2]]);
    let atoms = positions.iter().map(from).fold(0., f64::max);
    let tips = positions
        .iter()
        .zip(directions)
        .map(|(p, d)| from(p) + size(d) * length)
        .fold(0., f64::max);
    (tips - atoms).max(0.) as f32
}

impl Vibration {
    /// The phases of `mode` (one displacement vector, frame order) at
    /// `positions`, for the result row `row`. The box opens as the row's
    /// box first did, else as `model` shows the molecule.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::xtb) fn new(
        result: &Arc<CalcResult>,
        made_for: (u64, usize, f32),
        row: u64,
        geometries: Arc<[EnergyProfileGeometry]>,
        positions: Arc<[Vec<[f64; 3]>]>,
        vector: Arc<[f64]>,
        opened: impl Fn(Key) -> Option<View>,
        model: Option<&reshiki::models3d::Model3d>,
    ) -> Option<Self> {
        let reach = geometries
            .iter()
            .filter_map(|g| frame_reach(g, Style::default()))
            .fold(0., f32::max);
        let first = geometries.first()?;
        let key = (row, VIBRATION);
        let initial = opened(key).unwrap_or_else(|| initial_view(model, first));
        // Room for the arrows whether they show or not: turning them on or
        // off never changes the molecule's size in the box.
        let reach = reach
            + positions
                .first()
                .map_or(0., |p| arrow_room(p, &vector, made_for.2));
        (reach > 0.).then(|| Self {
            result: Arc::downgrade(result),
            made_for,
            key,
            geometries,
            positions,
            vector,
            reach,
            initial,
            kept: Arc::default(),
        })
    }
}

/// Whose camera: a stored result row (`Stored::row`) and which box, the
/// path's or the vibration's.
type Key = (u64, u8);
const PATH: u8 = 0;
const VIBRATION: u8 = 1;

/// A box's camera: the view it first opened with, which Reset returns to,
/// and the view now.
#[derive(Clone, Copy)]
struct Camera {
    opening: View,
    now: View,
}

/// The box's frames and each result row's camera this session.
pub(in crate::app::xtb) struct State {
    frames: Option<Frames>,
    vibration: Option<Vibration>,
    views: Vec<(Key, Camera)>,
    /// Whether the box is in the dock's or inspector's view: a vibration
    /// scrolled out of sight holds its phase.
    pub(in crate::app::xtb) shown: bool,
    /// What plays on the canvas instead, in Play in: Canvas.
    canvas: Option<CanvasPreview>,
    /// Play in: Canvas found no room on the canvas, so the dock plays.
    canvas_blocked: bool,
}

/// Where the canvas's box was placed for: the tab and file, revision,
/// attachment and arrow, the camera and the paper's size.
#[derive(Clone, PartialEq)]
pub(in crate::app::xtb) struct CanvasPlace {
    owner: u64,
    revision: u64,
    attachment: u64,
    arrow: Option<u64>,
    camera: [u32; 3],
    paper: [u32; 2],
}

/// The canvas's temporary box: the playing frame beside the reaction
/// arrow or the molecule. Never part of the drawing; no undo step.
pub(in crate::app::xtb) struct CanvasPreview {
    lo: reshiki::document::Point,
    hi: reshiki::document::Point,
    /// Each frame's image and what it was drawn from, made the first time
    /// the frame shows, so a frame change only picks one.
    images: Vec<Option<(u64, iced::widget::image::Handle)>>,
    /// How many frames keep an image. A loop too long for the budget keeps
    /// its first frames and draws each other one as it shows, into `spare`.
    kept: usize,
    spare: Option<(usize, u64, iced::widget::image::Handle)>,
    frame: usize,
    /// Raster pixels per drawing unit, the same for every frame.
    scale: f32,
    /// What it was placed and drawn for: drawn again only when they change.
    place: CanvasPlace,
    drawn: (View, reshiki::canvas_theme::CanvasTheme),
}

impl State {
    /// The view `key`'s box first opened with, if it has opened.
    pub(in crate::app::xtb) fn opening(&self, key: Key) -> Option<View> {
        self.views
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, camera)| camera.opening)
    }

    /// The vibration the box plays; its row's camera opens as it does.
    pub(in crate::app::xtb) fn set_vibration(&mut self, vibration: Option<Vibration>) {
        if let Some(vibration) = &vibration {
            self.open(vibration.key, vibration.initial);
        }
        self.vibration = vibration;
    }

    pub(in crate::app::xtb) fn vibration(&self) -> Option<&Vibration> {
        self.vibration.as_ref()
    }

    /// Leaving the tab: its boxes keep their cameras, not their frames, so
    /// only the shown tab's two boxes hold kept images.
    pub(in crate::app::xtb) fn leave(&mut self) {
        self.frames = None;
        self.vibration = None;
    }

    /// Keep the view `key`'s box opens with, the first time it opens.
    fn open(&mut self, key: Key, opening: View) {
        if self.opening(key).is_none() {
            self.views.push((
                key,
                Camera {
                    opening,
                    now: opening,
                },
            ));
        }
    }
}

impl CanvasPreview {
    /// `frame`'s image and what it was drawn from, kept or spare.
    fn image(&self, frame: usize) -> Option<(u64, &iced::widget::image::Handle)> {
        match self.images.get(frame) {
            Some(Some((made, image))) => Some((*made, image)),
            _ => self
                .spare
                .as_ref()
                .filter(|(k, ..)| *k == frame)
                .map(|(_, made, image)| (*made, image)),
        }
    }
}

/// Bytes of frame images one canvas box keeps, its spare included.
const CANVAS_BUDGET: usize = 32 << 20;
/// Bytes of one frame image: iced uploads an image under 2 MiB in the frame
/// that first draws it, a larger one later, leaving the box empty meanwhile.
const CANVAS_UPLOAD: f32 = 1.9 * 1024. * 1024.;

/// Raster pixels per drawing unit for `frames` images of a `width × height`
/// box at `zoom`: one per screen point when they fit the budget, else less,
/// down to a quarter; never past the single-upload size. Screen points, not
/// device pixels: on a high-DPI screen the box is a little soft.
fn canvas_scale(width: f32, height: f32, zoom: f32, frames: usize) -> f32 {
    let bytes = 4. * width * height;
    let fit = (CANVAS_BUDGET as f32 / (bytes * frames.max(1) as f32)).sqrt();
    let upload = (CANVAS_UPLOAD / bytes).sqrt();
    zoom.min(fit.max(zoom / 4.)).min(upload)
}

impl Default for State {
    fn default() -> Self {
        Self {
            frames: None,
            vibration: None,
            views: vec![],
            shown: true,
            canvas: None,
            canvas_blocked: false,
        }
    }
}

/// Show `model` as the box shows it: turned, styled and on its card or not.
/// Exports draw from this, so they match the box.
pub(in crate::app::xtb) fn apply(view: View, model: &mut reshiki::models3d::Model3d) {
    model.rotation = view.rotation;
    model.style = view.style;
    // The box draws without perspective.
    model.perspective = 0.;
    model.background = if view.card {
        Background::Card
    } else {
        Background::None
    };
}

/// The view the drawing shows: as `model` is turned and styled, else the
/// frame's broadest side.
fn initial_view(
    model: Option<&reshiki::models3d::Model3d>,
    geometry: &EnergyProfileGeometry,
) -> View {
    View {
        rotation: model.map_or_else(|| opening_view(geometry), |m| m.rotation),
        zoom: 1.,
        style: model.map_or(Style::default(), |m| m.style),
        card: model.is_none_or(|m| m.background == Background::Card),
    }
}

impl App {
    /// After every message: read the shown path's frames once per result.
    /// A row's box keeps the view it first showed with; until it shows, it
    /// opens as the drawing's model is now.
    pub(in crate::app) fn xtb_irc_viewer_sync(&mut self) {
        let Some(shown) = self.xtb_shown() else {
            return;
        };
        let result = shown.stored.result.clone();
        let key = (shown.stored.row, PATH);
        let atom = shown.atoms.iter().flatten().next().copied();
        // Shown: the Path view of an IRC, in an open dock or inspector.
        let visible = self.tab.xtb.palette.view == crate::app::xtb::results::View::Path
            && self.xtb_profile(&result) == super::Profile::Irc
            && self.tabs.temporary_depth == 0
            && self.xtb_palette_body_visible();
        let read = self
            .tab
            .xtb
            .palette
            .irc_viewer
            .frames
            .as_ref()
            .is_some_and(|f| std::ptr::eq(f.result.as_ptr(), Arc::as_ptr(&result)));
        if !read {
            let Some(path) = super::saved(&result).filter(|p| p.has_frames() && p.steps() > 0)
            else {
                self.tab.xtb.palette.irc_viewer.frames = None;
                return;
            };
            let Some(geometries) = path_frames(path, None).and_then(|f| geometries(&f)) else {
                self.tab.xtb.palette.irc_viewer.frames = None;
                return;
            };
            let reach = geometries
                .iter()
                .filter_map(|g| frame_reach(g, Style::default()))
                .fold(0., f32::max);
            let ts = path.ts_index.min(geometries.len() - 1);
            // Set below, as the drawing or the row's camera has it.
            let initial = geometries.get(ts).map(|g| initial_view(None, g));
            self.tab.xtb.palette.irc_viewer.frames =
                initial.filter(|_| reach > 0.).map(|initial| Frames {
                    result: Arc::downgrade(&result),
                    key,
                    ts,
                    geometries,
                    reach,
                    initial,
                    kept: Arc::default(),
                });
        }
        // The view the drawing shows: the model the path used to play in.
        let model = atom.and_then(|atom| {
            self.tab
                .doc
                .models
                .iter()
                .find(|m| m.linked_atoms.contains(&atom))
        });
        let state = &mut self.tab.xtb.palette.irc_viewer;
        let opening = state.opening(key);
        let Some(frames) = state.frames.as_mut() else {
            return;
        };
        if let Some(g) = frames.geometries.get(frames.ts) {
            frames.initial = opening.unwrap_or_else(|| initial_view(model, g));
        }
        let initial = frames.initial;
        if visible {
            state.open(key, initial);
        }
    }

    /// The shown path's frames, while they belong to the shown result.
    fn xtb_irc_viewer_frames(&self) -> Option<(&Frames, Arc<CalcResult>)> {
        let frames = self.tab.xtb.palette.irc_viewer.frames.as_ref()?;
        let result = frames.result.upgrade()?;
        let shown = self.xtb_shown()?;
        Arc::ptr_eq(&shown.stored.result, &result).then_some((frames, result))
    }

    /// The box's view of the shown path: the one chosen, else the drawing's.
    pub(in crate::app::xtb) fn xtb_irc_view(&self) -> Option<View> {
        let (frames, _) = self.xtb_irc_viewer_frames()?;
        Some(self.xtb_box_view(frames.key, frames.initial))
    }

    /// The view of `key`'s box now, else `initial`.
    fn xtb_box_view(&self, key: Key, initial: View) -> View {
        let views = &self.tab.xtb.palette.irc_viewer.views;
        views
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(initial, |(_, camera)| camera.now)
    }

    /// The playing vibration's phases, while they belong to the shown result.
    pub(in crate::app::xtb) fn xtb_vibration_box(&self) -> Option<&Vibration> {
        let vibration = self.tab.xtb.palette.irc_viewer.vibration.as_ref()?;
        let shown = self.xtb_shown()?;
        std::ptr::eq(vibration.result.as_ptr(), Arc::as_ptr(&shown.stored.result))
            .then_some(vibration)
    }

    /// The box the dock shows: the Vibrations tab's, else the Path tab's.
    fn xtb_box_target(&self) -> Option<(Key, View)> {
        if self.tab.xtb.palette.view == crate::app::xtb::results::View::Vibrations
            && let Some(vibration) = self.xtb_vibration_box()
        {
            return Some((vibration.key, vibration.initial));
        }
        let (frames, _) = self.xtb_irc_viewer_frames()?;
        Some((frames.key, frames.initial))
    }

    /// The box showing one phase of the playing vibration, with its arrows
    /// when they are on; `phase` is the index of the phase it is at.
    pub(in crate::app::xtb) fn xtb_vibration_viewer(
        &self,
        phase: usize,
        caption: String,
        arrows: Option<f32>,
        playing: bool,
    ) -> Option<Viewer> {
        let vibration = self.xtb_vibration_box()?;
        vibration.geometries.get(phase)?;
        Some(Viewer {
            // One scale for the whole period: the equilibrium sets the style's fit.
            fit: (0, None),
            arrows: arrows.map(|amplitude| Arrows {
                positions: vibration.positions.clone(),
                vector: vibration.vector.clone(),
                amplitude,
            }),
            geometries: vibration.geometries.clone(),
            view: self.xtb_box_view(vibration.key, vibration.initial),
            // Room for the longest arrow (Å) past the atoms, so its tip shows.
            reach: vibration.reach,
            surface: None,
            moving: playing,
            frame: phase,
            caption: Some(caption),
            margin: ARROW_PX,
            doc: self.xtb_box_document(),
            kept: vibration.kept.clone(),
        })
    }

    /// Whose keyboard focus the box holds: this document tab and file, and
    /// which box (`kind`). Iced keeps widget state in the same place across
    /// tabs, so another drawing's box must start unfocused.
    pub(in crate::app::xtb) fn xtb_box_owner(&self, kind: u8) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        (self.tab.id, self.tab.file_epoch, kind).hash(&mut hasher);
        hasher.finish()
    }

    /// What plays on the canvas now, in Play in: Canvas while a path or a
    /// mode plays: which box, its frame and view, what it sits beside and
    /// what its frames are drawn from.
    fn xtb_canvas_target(&self) -> Option<(CanvasPlace, usize, View, u64)> {
        use crate::app::xtb::results::View as Tab;
        if self.appearance.play_in != crate::app::animation::PlayIn::Canvas {
            return None;
        }
        let tab = self.tab.xtb.palette.view;
        let shown = self.xtb_shown()?;
        let (kind, frame, view) = if tab == Tab::Vibrations
            && self.tab.xtb.vibrations.playing
            && self.xtb_vibration_preview().is_some()
        {
            let vibration = self.xtb_vibration_box()?;
            let view = self.xtb_box_view(vibration.key, vibration.initial);
            (1, self.xtb_vibration_phase(), view)
        } else if tab == Tab::Path && self.xtb_irc_playing() {
            (0, self.xtb_irc_shown_frame()?, self.xtb_irc_view()?)
        } else {
            return None;
        };
        let camera = self.tab.camera;
        let paper = self.xtb_canvas_paper();
        let place = CanvasPlace {
            owner: self.xtb_box_owner(kind),
            revision: self.tab.revision,
            attachment: shown.stored.attachment,
            arrow: shown.arrow.filter(|_| kind == 0),
            camera: [camera.center.x, camera.center.y, camera.zoom].map(f32::to_bits),
            paper: [paper.width, paper.height].map(f32::to_bits),
        };
        Some((place, frame, view, self.xtb_canvas_content(kind == 1)))
    }

    /// The canvas's paper: the canvas less its rulers.
    fn xtb_canvas_paper(&self) -> iced::Size {
        self.guides
            .paper(Rectangle::with_size(self.viewport))
            .size()
    }

    /// What a frame's ink is drawn from besides its index and the view: the
    /// vibration's result, mode, amplitude and arrows, or the path's result,
    /// the frame's orbital surface, the orbital that sets the fit and the
    /// meshes built so far. A frame drawn from anything else is drawn again.
    fn xtb_canvas_content(&self, vibration: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        if vibration {
            if let Some(v) = self.xtb_vibration_box() {
                let (attachment, mode, amplitude) = v.made_for;
                (
                    v.result.as_ptr() as usize,
                    attachment,
                    mode,
                    amplitude.to_bits(),
                )
                    .hash(&mut hasher);
            }
            let settings = &self.tab.xtb.vibrations;
            (settings.arrows.then_some(settings.amplitude.to_bits())).hash(&mut hasher);
        } else {
            if let Some((frames, result)) = self.xtb_irc_viewer_frames() {
                (frames.result.as_ptr() as usize).hash(&mut hasher);
                let surface = self.xtb_irc_model().and_then(|m| m.surface.as_ref());
                format!("{surface:?}").hash(&mut hasher);
                if surface.is_some() {
                    let fit = super::saved(&result)
                        .and_then(|path| self.tab.xtb.orbital_diagram.shown_on(path));
                    format!("{fit:?} {:?}", self.tab.xtb.orbitals.appearance()).hash(&mut hasher);
                    // A mesh arriving redraws the frames that showed none.
                    reshiki::models3d::surface::draw::generation().hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }

    /// Where the canvas's box goes: under or over the reaction arrow, else
    /// right of, left of, under or over the molecule; the first spot inside
    /// the visible canvas. `None` when none fits.
    fn xtb_canvas_spot(
        &self,
        place: &CanvasPlace,
    ) -> Option<(reshiki::document::Point, reshiki::document::Point)> {
        use reshiki::document::Point;
        let doc = &self.tab.doc;
        let bond = doc.drawing_style.bond_length_world;
        let (width, height) = (CANVAS_BOX.0 * bond, CANVAS_BOX.1 * bond);
        let gap = bond * 0.75;
        let corners = if let Some(arrow) = place
            .arrow
            .and_then(|id| doc.arrows.iter().find(|a| a.id == id))
        {
            let x = (arrow.start.x + arrow.end.x) / 2. - width / 2.;
            let (top, bottom) = (
                arrow.start.y.min(arrow.end.y),
                arrow.start.y.max(arrow.end.y),
            );
            vec![
                Point::new(x, bottom + gap),
                Point::new(x, top - gap - height),
            ]
        } else {
            let atoms: Vec<u64> = self.xtb_shown()?.atoms.iter().flatten().copied().collect();
            let (lo, hi) = reshiki::scene::selection_bounds(doc, &atoms)?;
            let middle = (lo.x + hi.x) / 2. - width / 2.;
            vec![
                Point::new(hi.x + bond, lo.y),
                Point::new(lo.x - bond - width, lo.y),
                Point::new(middle, hi.y + gap),
                Point::new(middle, lo.y - gap - height),
            ]
        };
        let camera = self.tab.camera;
        let paper = self.xtb_canvas_paper();
        let (half_w, half_h) = (
            paper.width / 2. / camera.zoom,
            paper.height / 2. / camera.zoom,
        );
        let fits = |lo: Point| {
            lo.x >= camera.center.x - half_w
                && lo.y >= camera.center.y - half_h
                && lo.x + width <= camera.center.x + half_w
                && lo.y + height <= camera.center.y + half_h
        };
        let lo = corners.into_iter().find(|&lo| fits(lo))?;
        Some((lo, lo.offset(width, height)))
    }

    /// After every message, last: draw the canvas's temporary box again
    /// only when its spot, frame, view or content changed, or drop it when
    /// nothing plays there. With no room on the canvas, the dock keeps playing.
    pub(in crate::app) fn xtb_canvas_preview_sync(&mut self) {
        let target = self.xtb_canvas_target();
        let previous = self.tab.xtb.palette.irc_viewer.canvas.take();
        self.tab.xtb.palette.irc_viewer.canvas_blocked = false;
        let Some((place, frame, view, content)) = target else {
            return;
        };
        let drawn = (view, self.tab.doc.canvas_theme);
        let mut preview = match previous.filter(|p| p.place == place) {
            Some(previous) if previous.drawn == drawn => previous,
            // Turned or another theme: the same spot, every frame drawn again.
            Some(previous) => CanvasPreview {
                images: vec![],
                kept: 0,
                spare: None,
                drawn,
                ..previous
            },
            None => {
                let Some((lo, hi)) = self.xtb_canvas_spot(&place) else {
                    self.tab.xtb.palette.irc_viewer.canvas_blocked = true;
                    return;
                };
                CanvasPreview {
                    lo,
                    hi,
                    images: vec![],
                    kept: 0,
                    spare: None,
                    frame,
                    scale: 0.,
                    place,
                    drawn,
                }
            }
        };
        preview.frame = frame;
        if preview
            .image(frame)
            .is_some_and(|(made, _)| made == content)
        {
            self.tab.xtb.palette.irc_viewer.canvas = Some(preview);
            return;
        }
        // The target plays a mode only from the Vibrations tab.
        let viewer = if self.tab.xtb.palette.view == crate::app::xtb::results::View::Vibrations {
            self.xtb_vibration_box_viewer()
        } else {
            self.xtb_irc_viewer()
        };
        let Some(viewer) = viewer else {
            return;
        };
        let (lo, hi) = (preview.lo, preview.hi);
        let (width, height) = (hi.x - lo.x, hi.y - lo.y);
        if preview.images.is_empty() {
            preview.images = vec![None; viewer.geometries.len().max(frame + 1)];
            preview.scale = canvas_scale(width, height, self.tab.camera.zoom, preview.images.len());
        }
        let center = reshiki::document::Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        let ink = viewer.ink_at(center, width, height, false);
        let Some((image, bytes)) =
            crate::canvas::raster(&ink, lo, hi, preview.scale, self.tab.doc.canvas_theme)
        else {
            // Zoomed out until the box rounds to no pixels: the dock plays
            // and says why.
            self.tab.xtb.palette.irc_viewer.canvas_blocked = true;
            return;
        };
        // As many images as the budget holds at their real size; a loop
        // longer than that keeps one fewer, for the spare.
        let fit = CANVAS_BUDGET / bytes.max(1);
        let room = if preview.images.len() > fit {
            fit.saturating_sub(1)
        } else {
            fit
        };
        match preview.images.get_mut(frame) {
            Some(slot) if slot.is_some() || preview.kept < room => {
                preview.kept += usize::from(slot.is_none());
                *slot = Some((content, image));
            }
            _ => preview.spare = Some((frame, content, image)),
        }
        self.tab.xtb.palette.irc_viewer.canvas = Some(preview);
    }

    /// Drop the canvas's box and its frames, as when leaving the tab.
    pub(in crate::app::xtb) fn xtb_canvas_preview_leave(&mut self) {
        self.tab.xtb.palette.irc_viewer.canvas = None;
    }

    /// The canvas's temporary box, while a path or a mode plays there.
    pub(in crate::app) fn xtb_canvas_preview(&self) -> Option<crate::canvas::PlayPreview<'_>> {
        let preview = self.tab.xtb.palette.irc_viewer.canvas.as_ref()?;
        Some(crate::canvas::PlayPreview {
            lo: preview.lo,
            hi: preview.hi,
            image: preview.image(preview.frame)?.1,
        })
    }

    /// Bytes of the frame images the canvas box holds, its spare included.
    #[cfg(test)]
    pub(in crate::app) fn xtb_canvas_retained(&self) -> usize {
        let Some(preview) = &self.tab.xtb.palette.irc_viewer.canvas else {
            return 0;
        };
        let bytes = |image: &iced::widget::image::Handle| match image {
            iced::widget::image::Handle::Rgba { pixels, .. } => pixels.len(),
            _ => 0,
        };
        let kept = preview
            .images
            .iter()
            .flatten()
            .map(|(_, image)| bytes(image));
        kept.chain(preview.spare.iter().map(|(.., image)| bytes(image)))
            .sum()
    }

    /// Whether Play in: Canvas found no room on the canvas, so the dock plays.
    pub(in crate::app::xtb) fn xtb_canvas_blocked(&self) -> bool {
        self.tab.xtb.palette.irc_viewer.canvas_blocked
    }

    /// Whether the dock shows "Playing on the canvas" in place of its box.
    pub(in crate::app::xtb) fn xtb_plays_on_canvas(&self) -> bool {
        self.tab.xtb.palette.irc_viewer.canvas.is_some()
    }

    /// Change the shown box's view, as turning it or choosing its style would.
    #[cfg(all(test, feature = "xtb"))]
    pub(in crate::app) fn xtb_set_box_view(&mut self, change: impl FnOnce(&mut View)) {
        let Some((key, initial)) = self.xtb_box_target() else {
            return;
        };
        let mut now = self.xtb_box_view(key, initial);
        change(&mut now);
        let views = &mut self.tab.xtb.palette.irc_viewer.views;
        views.retain(|(k, _)| *k != key);
        views.push((
            key,
            Camera {
                opening: initial,
                now,
            },
        ));
    }

    /// The drawing's look for the box: themes and style, nothing drawn.
    fn xtb_box_document(&self) -> Document {
        let doc = &self.tab.doc;
        Document {
            canvas_theme: doc.canvas_theme,
            color_theme: doc.color_theme,
            custom_theme: doc.custom_theme.clone(),
            drawing_style: doc.drawing_style.clone(),
            ..Document::default()
        }
    }

    /// The box's view for `result`, if the box shows that result.
    pub(in crate::app::xtb) fn xtb_irc_view_of(&self, result: &Arc<CalcResult>) -> Option<View> {
        let (_, shown) = self.xtb_irc_viewer_frames()?;
        Arc::ptr_eq(&shown, result)
            .then(|| self.xtb_irc_view())
            .flatten()
    }

    pub(in crate::app::xtb) fn xtb_irc_viewer_action(&mut self, action: Action) {
        if let Action::Shown(shown) = action {
            self.tab.xtb.palette.irc_viewer.shown = shown;
            return;
        }
        let Some((key, initial)) = self.xtb_box_target() else {
            return;
        };
        let current = self.xtb_box_view(key, initial);
        let next = match action {
            Action::Turn(dx, dy) => View {
                rotation: reshiki::models3d::turn(current.rotation, dx, dy, false),
                ..current
            },
            Action::Zoom(factor) => View {
                zoom: (current.zoom * factor).clamp(*ZOOM.start(), *ZOOM.end()),
                ..current
            },
            Action::Reset | Action::Shown(_) => initial,
        };
        let views = &mut self.tab.xtb.palette.irc_viewer.views;
        views.retain(|(k, _)| *k != key);
        views.push((
            key,
            Camera {
                opening: initial,
                now: next,
            },
        ));
    }

    /// The box, or `None` when the shown result has no traced frames.
    pub(in crate::app::xtb) fn xtb_irc_viewer(&self) -> Option<Viewer> {
        let (frames, result) = self.xtb_irc_viewer_frames()?;
        let frame = self.xtb_irc_shown_frame()?;
        let model = self.xtb_irc_model();
        let surface = model.and_then(|m| m.surface.clone());
        // One fit for the whole path: the selected orbital at the saddle, as
        // a placed animation fits its still frame's orbital.
        let path = super::saved(&result)?;
        let ts = path.ts_index.min(frames.geometries.len() - 1);
        let fit = surface.as_ref().and_then(|_| {
            let orbital = self.tab.xtb.orbital_diagram.shown_on(path)?;
            App::xtb_path_figure(path, orbital, ts, self.tab.xtb.orbitals.appearance(), false)
        });
        frames.geometries.get(frame)?;
        Some(Viewer {
            geometries: frames.geometries.clone(),
            view: self.xtb_irc_view()?,
            reach: frames.reach,
            surface,
            fit: (ts, fit),
            moving: model.is_some_and(|m| m.turning) || self.xtb_irc_playing(),
            frame,
            caption: None,
            arrows: None,
            margin: 0.,
            doc: self.xtb_box_document(),
            kept: frames.kept.clone(),
        })
    }
}

/// A vibration's displacement arrows on one phase.
pub(crate) struct Arrows {
    /// Each phase's positions (Å).
    positions: Arc<[Vec<[f64; 3]>]>,
    vector: Arc<[f64]>,
    amplitude: f32,
}

/// What a box keeps between draws of one path or vibration: the scratch
/// model each frame only moves, and each frame's image at the view it was
/// last drawn in.
#[derive(Default)]
pub(crate) struct Kept {
    /// This box, as the owner of its pixels in the shared image cache.
    owner: Owner,
    scratch: reshiki::graphics::path_animation::Scratch,
    drawn: Option<Drawn>,
    /// The drawing's themes and style the images were drawn in.
    look: Document,
    /// Each frame's image, its bytes and when it last showed. Past
    /// [`KEPT_BUDGET`], the image shown longest ago goes.
    images: Vec<Option<(crate::canvas::ModelImage, usize, u64)>>,
    bytes: usize,
    clock: u64,
}

/// A box's own id, new for every box.
struct Owner(u64);

/// A box's pixels go with it: replaced, left, closed or its tab reset.
impl Drop for Kept {
    fn drop(&mut self) {
        crate::canvas::forget_model_images(self.owner.0);
    }
}

impl Default for Owner {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// Bytes of frame images one box keeps: a long path scrubbed end to end
/// draws again the frames shown longest ago. Only the shown tab's Path and
/// Vibrations boxes keep any, so at most twice this in all.
const KEPT_BUDGET: usize = 16 << 20;

/// What the kept images were drawn for: the view, the box's size, coarse
/// or fine, the theme and the arrows' amplitude.
#[derive(PartialEq)]
struct Drawn {
    view: View,
    size: [u32; 2],
    coarse: bool,
    theme: reshiki::canvas_theme::CanvasTheme,
    arrows: Option<u32>,
}

/// One frame of the path in the box's view, ready to draw.
pub(crate) struct Viewer {
    geometries: Arc<[EnergyProfileGeometry]>,
    pub view: View,
    reach: f32,
    surface: Option<Figure>,
    /// The frame that sets one scale for every frame (the saddle, or the
    /// equilibrium), and its orbital.
    fit: (usize, Option<Figure>),
    moving: bool,
    pub frame: usize,
    /// What the box shows, when not an IRC frame: the vibration's mode.
    caption: Option<String>,
    arrows: Option<Arrows>,
    /// Room (box pixels) left past the atoms for arrows stretched to the
    /// shortest visible length; kept whether arrows show or not.
    margin: f32,
    doc: Document,
    kept: Arc<std::sync::Mutex<Kept>>,
}

impl Viewer {
    /// The frame the box shows.
    pub(crate) fn geometry(&self) -> Option<&EnergyProfileGeometry> {
        self.geometries.get(self.frame)
    }

    /// The text in the box's corner: the IRC frame, or the vibration's mode.
    fn caption(&self) -> String {
        self.caption
            .clone()
            .unwrap_or_else(|| format!("Frame {} / {}", self.frame + 1, self.geometries.len()))
    }

    /// What a screen reader says for the box: what it shows and its keys.
    pub(crate) fn name(&self) -> String {
        let shows = self.caption.clone().map_or_else(
            || format!("IRC frame {} of {}", self.frame + 1, self.geometries.len()),
            |caption| format!("vibration {caption}"),
        );
        format!("3D view of {shows}. Arrow keys turn, plus and minus zoom, 0 or Esc resets")
    }

    /// The frame's ink in a `width × height` box at the origin. A box being
    /// dragged draws the coarse turning mesh, as the canvas does while turning.
    #[cfg(test)]
    pub(crate) fn ink(
        &self,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Vec<reshiki::scene::Primitive> {
        let center = reshiki::document::Point::new(width / 2., height / 2.);
        self.ink_at(center, width, height, dragged)
    }

    /// [`Self::ink`] in a `width × height` box centred at `center`, in
    /// drawing units: the canvas's temporary preview box.
    pub(crate) fn ink_at(
        &self,
        center: reshiki::document::Point,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Vec<reshiki::scene::Primitive> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        self.ink_in(&mut kept.scratch, center, width, height, dragged)
    }

    fn ink_in(
        &self,
        scratch: &mut reshiki::graphics::path_animation::Scratch,
        center: reshiki::document::Point,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Vec<reshiki::scene::Primitive> {
        let Some((mut ink, arrows)) = self.parts_in(scratch, center, width, height, dragged) else {
            return vec![];
        };
        // Only the arrows: the scratch drawing's atoms are its model's.
        if !arrows.is_empty() {
            ink.extend(reshiki::scene::primitives(&Document {
                graphics: arrows,
                ..self.doc.clone()
            }));
        }
        ink
    }

    /// The frame's model ink and, for a vibration, its arrows.
    #[cfg(all(test, feature = "xtb"))]
    pub(crate) fn parts(
        &self,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Option<(Vec<reshiki::scene::Primitive>, Vec<Graphic>)> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let center = reshiki::document::Point::new(width / 2., height / 2.);
        self.parts_in(&mut kept.scratch, center, width, height, dragged)
    }

    fn parts_in(
        &self,
        scratch: &mut reshiki::graphics::path_animation::Scratch,
        center: reshiki::document::Point,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Option<(Vec<reshiki::scene::Primitive>, Vec<Graphic>)> {
        let geometry = self.geometry()?;
        let animation = PathAnimation {
            link: OrbitalPathLink {
                result: "viewer".into(),
                attachment: 0,
            },
            path: PathFrames {
                numbers: geometry.frame.numbers.clone(),
                charge: 0,
                multiplicity: 1,
                positions: Arc::from([]),
                samples: vec![],
            },
            source: String::new(),
            ts: 0,
            ends: [IrcEndpoint::Other; 2],
            // The widest frame fills 92% of the short side; the margin
            // shrinks that so stretched arrows still end inside the box.
            reach: {
                let radius = 0.46 * width.min(height);
                self.reach / self.view.zoom * (radius + self.margin) / radius.max(1.)
            },
            still: StillFrame::Ts,
            still_geometry: self.geometries.get(self.fit.0)?.clone(),
            rotation: self.view.rotation,
            style: self.view.style,
            orbital: None,
            surface: self.fit.1.clone(),
            card: self.view.card,
            turn: false,
            still_only: false,
            repaired: false,
        };
        let g = Graphic::path_animation(0, center, width, height, animation);
        let animation = g.path_animation.as_deref()?;
        let (ink, doc) = frame_view(
            scratch,
            &g,
            animation,
            geometry,
            self.view.rotation,
            self.surface.as_ref(),
            self.moving || dragged,
            &self.doc,
        )?;
        // A vibration's arrows, projected by the model as the box draws it,
        // in the box's own pixels so a small amplitude still shows.
        let arrows = self.arrows.as_ref().and_then(|arrows| {
            crate::app::xtb::vibrations::arrows(
                doc,
                0,
                arrows.positions.get(self.frame)?,
                &arrows.vector,
                arrows.amplitude,
                crate::app::xtb::vibrations::ArrowFit::Box(ARROW_PX),
            )
        });
        Some((ink, arrows.unwrap_or_default()))
    }
}

impl Viewer {
    /// The frame's image in a `width × height` box. Each frame is drawn once
    /// per view, size, theme and look (a frame with an orbital, whose meshes
    /// arrive later, every time); later loops show the kept image.
    fn image(
        &self,
        width: f32,
        height: f32,
        dragged: bool,
        theme: reshiki::canvas_theme::CanvasTheme,
    ) -> crate::canvas::ModelImage {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let kept = &mut *kept;
        let drawn = Drawn {
            view: self.view,
            size: [width.to_bits(), height.to_bits()],
            coarse: self.moving || dragged,
            theme,
            arrows: self.arrows.as_ref().map(|a| a.amplitude.to_bits()),
        };
        let (look, doc) = (&kept.look, &self.doc);
        let same_look = look.canvas_theme == doc.canvas_theme
            && look.color_theme == doc.color_theme
            && look.custom_theme == doc.custom_theme
            && look.drawing_style == doc.drawing_style;
        if !same_look {
            kept.look = doc.clone();
        }
        if !same_look || kept.drawn.as_ref() != Some(&drawn) {
            kept.images.clear();
            kept.bytes = 0;
            kept.drawn = Some(drawn);
        }
        kept.clock += 1;
        let clock = kept.clock;
        // Kept sharp: a drag draws a kept image at the turning resolution,
        // and the release draws the same image sharp again.
        let turning = |image: crate::canvas::ModelImage| {
            if dragged { image.turning() } else { image }
        };
        let keep = self.surface.is_none() && self.fit.1.is_none();
        if keep && let Some(Some((image, _, shown))) = kept.images.get_mut(self.frame) {
            *shown = clock;
            return turning(image.clone());
        }
        let image = crate::canvas::ModelImage::new(
            self.ink_in(
                &mut kept.scratch,
                reshiki::document::Point::new(width / 2., height / 2.),
                width,
                height,
                dragged,
            ),
            reshiki::document::Point::new(0., 0.),
            reshiki::document::Point::new(width, height),
        )
        .owned(kept.owner.0);
        if keep {
            kept.images.resize(self.geometries.len(), None);
            if let Some(slot) = kept.images.get_mut(self.frame) {
                let bytes = image.bytes();
                *slot = Some((image.clone(), bytes, clock));
                kept.bytes += bytes;
            }
            while kept.bytes > KEPT_BUDGET {
                let Some(oldest) = kept
                    .images
                    .iter_mut()
                    .filter(|slot| slot.is_some())
                    .min_by_key(|slot| slot.as_ref().map_or(u64::MAX, |(.., shown)| *shown))
                else {
                    break;
                };
                if let Some((_, bytes, _)) = oldest.take() {
                    kept.bytes -= bytes;
                }
            }
        }
        turning(image)
    }
}

/// What the dock shows in place of its box while the path or the mode
/// plays on the canvas.
pub(crate) fn on_canvas() -> iced::Element<'static, Message> {
    reshiki::accessibility::image(
        "xtb-plays-on-canvas",
        ON_CANVAS,
        iced::widget::text(ON_CANVAS)
            .size(12)
            .style(crate::app::workspace::muted_text),
    )
}

/// The dock's box where the path or the mode plays: "Playing on the canvas"
/// in its place, or the box itself, noting when the canvas had no room.
pub(crate) fn in_dock(
    on_canvas: bool,
    blocked: bool,
    element: impl FnOnce() -> iced::Element<'static, Message>,
) -> iced::Element<'static, Message> {
    if on_canvas {
        return self::on_canvas();
    }
    if blocked {
        return iced::widget::column![
            iced::widget::text(NO_ROOM)
                .size(11)
                .style(crate::app::workspace::muted_text),
            element()
        ]
        .spacing(4)
        .into();
    }
    element()
}

/// What the dock says while the path or the mode plays on the canvas.
pub(crate) const ON_CANVAS: &str = "Playing on the canvas";
/// What the dock says when the canvas has no room in view for the box.
pub(crate) const NO_ROOM: &str = "No room on the canvas in view · playing here";

/// The box as the dock shows it, `width` wide and `height` tall: focusable,
/// named for screen readers, with how to turn it under it.
pub(crate) fn element(
    viewer: Viewer,
    width: iced::Length,
    height: f32,
    owner: u64,
) -> iced::Element<'static, Message> {
    use iced::widget::{column, container, text};
    let name = viewer.name();
    let model = container(
        canvas(viewer)
            .width(width)
            .height(iced::Length::Fixed(height)),
    )
    .style(frame);
    // Focused, the box takes its own keys; screen readers hear what it shows.
    let model = super::focus::keys(
        "xtb-irc-viewer",
        name,
        owner,
        key,
        |shown| send(Action::Shown(shown)),
        model,
    );
    column![
        model,
        text("Export uses this view · double-click resets").size(11)
    ]
    .spacing(4)
    .into()
}

/// The box's thin rounded outline.
pub(crate) fn frame(theme: &iced::Theme) -> iced::widget::container::Style {
    iced::widget::container::Style {
        border: iced::Border {
            color: crate::appearance::muted(theme).scale_alpha(0.35),
            width: 1.,
            radius: 8.0.into(),
        },
        ..Default::default()
    }
}

fn send(action: Action) -> Message {
    Message::Xtb(crate::app::xtb::Action::Ts(super::super::Action::IrcView(
        action,
    )))
}

/// The focused box's keys: arrows turn, + and − zoom, 0 or Escape resets.
pub(crate) fn key(event: &iced::Event) -> Option<Message> {
    use iced::keyboard::{Event, Key, key::Named};
    let iced::Event::Keyboard(Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    // Shift types + on most layouts; other modifiers stay shortcuts.
    if modifiers.command() || modifiers.control() || modifiers.alt() {
        return None;
    }
    let action = match key.as_ref() {
        Key::Named(Named::ArrowLeft) => Action::Turn(-KEY_TURN, 0.),
        Key::Named(Named::ArrowRight) => Action::Turn(KEY_TURN, 0.),
        Key::Named(Named::ArrowUp) => Action::Turn(0., -KEY_TURN),
        Key::Named(Named::ArrowDown) => Action::Turn(0., KEY_TURN),
        Key::Character("+" | "=") => Action::Zoom(ZOOM_STEP),
        Key::Character("-" | "_") => Action::Zoom(ZOOM_STEP.recip()),
        Key::Character("0") | Key::Named(Named::Escape) => Action::Reset,
        _ => return None,
    };
    Some(send(action))
}

// The double-click clock is the browser's on the web, where std's panics:
// the wasm build fails if it is std's again.
#[cfg(target_arch = "wasm32")]
const _: fn(&Pointer) -> Option<web_time::Instant> = |pointer| pointer.clicked;

#[derive(Default)]
pub(crate) struct Pointer {
    /// Where the drag last was; the box is dragged while this is set.
    pub(crate) last: Option<Point>,
    clicked: Option<Instant>,
}

impl canvas::Program<Message> for Viewer {
    type State = Pointer;

    fn update(
        &self,
        state: &mut Pointer,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let iced::Event::Mouse(event) = event else {
            return None;
        };
        match event {
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let at = cursor.position_in(bounds)?;
                let now = Instant::now();
                if state
                    .clicked
                    .is_some_and(|then| now.duration_since(then) < DOUBLE_CLICK)
                {
                    state.clicked = None;
                    return Some(canvas::Action::publish(send(Action::Reset)).and_capture());
                }
                state.clicked = Some(now);
                state.last = Some(at);
                Some(canvas::Action::capture())
            }
            mouse::Event::CursorMoved { .. } => {
                let (last, at) = (state.last?, cursor.position_in(bounds)?);
                state.last = Some(at);
                state.clicked = None;
                Some(
                    canvas::Action::publish(send(Action::Turn(at.x - last.x, at.y - last.y)))
                        .and_capture(),
                )
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                state.last.take()?;
                // Back to the fine mesh once the drag ends.
                Some(canvas::Action::request_redraw().and_capture())
            }
            mouse::Event::WheelScrolled { delta } => {
                cursor.position_in(bounds)?;
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => y / 40.,
                };
                Some(
                    canvas::Action::publish(send(Action::Zoom(ZOOM_STEP.powf(lines))))
                        .and_capture(),
                )
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        pointer: &Pointer,
        renderer: &iced::Renderer,
        theme: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let canvas_theme = if crate::appearance::is_dark(theme) {
            reshiki::canvas_theme::CanvasTheme::Dark
        } else {
            reshiki::canvas_theme::CanvasTheme::Light
        };
        // A dragged box draws the coarse mesh at the turning resolution.
        let dragged = pointer.last.is_some();
        self.image(bounds.width, bounds.height, dragged, canvas_theme)
            .draw(&mut frame, Point::ORIGIN, 1., canvas_theme);
        frame.fill_text(canvas::Text {
            content: self.caption(),
            position: Point::new(8., 6.),
            color: crate::appearance::muted(theme),
            size: 11.into(),
            ..Default::default()
        });
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Pointer,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.last.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}
