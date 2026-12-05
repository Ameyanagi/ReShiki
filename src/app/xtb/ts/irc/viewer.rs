//! The dock's own 3D box: the IRC frame Animate IRC is on, or the phase of
//! the vibration that plays, drawn by the placed path animation's renderer
//! with its own view. The drawing and its 3D models never change while a
//! path or a vibration plays.
use super::super::path_animation::{geometries, opening_view, path_frames};
use crate::app::{App, Message};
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
use std::time::{Duration, Instant};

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
/// The box's shortest displacement arrow, in its pixels.
const ARROW_PX: f32 = 8.;

/// Every frame of the shown path, ready to draw, and the view it opens with.
pub(in crate::app::xtb) struct Frames {
    result: Weak<CalcResult>,
    /// The result's identity: an edit that copies the result keeps it.
    key: String,
    geometries: Arc<[EnergyProfileGeometry]>,
    /// The widest frame's reach: one scale for every frame.
    reach: f32,
    initial: View,
}

/// One period of the playing vibration, ready to draw, and the view it
/// opens with.
pub(in crate::app::xtb) struct Vibration {
    pub(in crate::app::xtb) result: Weak<CalcResult>,
    /// What the phases were made for: the attachment, the mode and its
    /// amplitude. Two copies of a molecule share a result, not a view.
    pub(in crate::app::xtb) made_for: (u64, usize, f32),
    key: String,
    geometries: Arc<[EnergyProfileGeometry]>,
    /// Each phase's positions (Å) and the mode's displacement vector.
    positions: Arc<[Vec<[f64; 3]>]>,
    vector: Arc<[f64]>,
    /// The widest phase's reach (Å), with room for the arrows past it.
    reach: f32,
    initial: View,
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
    /// The key the box's view is kept under.
    pub(in crate::app::xtb) fn camera(&self) -> &str {
        &self.key
    }

    /// The view the box opened with, which Reset returns to.
    pub(in crate::app::xtb) fn initial(&self) -> View {
        self.initial
    }

    /// The phases of `mode` (one displacement vector, frame order) at
    /// `positions`, under the result row's `camera` key. The box opens at
    /// `opened`, else as `model` shows the molecule.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::xtb) fn new(
        result: &Arc<CalcResult>,
        made_for: (u64, usize, f32),
        camera: String,
        geometries: Arc<[EnergyProfileGeometry]>,
        positions: Arc<[Vec<[f64; 3]>]>,
        vector: Arc<[f64]>,
        opened: Option<View>,
        model: Option<&reshiki::models3d::Model3d>,
    ) -> Option<Self> {
        let reach = geometries
            .iter()
            .filter_map(|g| frame_reach(g, Style::default()))
            .fold(0., f32::max);
        let first = geometries.first()?;
        let initial = opened.unwrap_or_else(|| initial_view(model, first));
        // Room for the arrows whether they show or not: turning them on or
        // off never changes the molecule's size in the box.
        let reach = reach
            + positions
                .first()
                .map_or(0., |p| arrow_room(p, &vector, made_for.2));
        (reach > 0.).then(|| Self {
            result: Arc::downgrade(result),
            made_for,
            key: camera,
            geometries,
            positions,
            vector,
            reach,
            initial,
        })
    }
}

/// The box's frames and the view chosen for each result this session, by result key.
pub(in crate::app::xtb) struct State {
    frames: Option<Frames>,
    pub(in crate::app::xtb) vibration: Option<Vibration>,
    views: Vec<(String, View)>,
    /// Whether the box is in the dock's or inspector's view: a vibration
    /// scrolled out of sight holds its phase.
    pub(in crate::app::xtb) shown: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            frames: None,
            vibration: None,
            views: vec![],
            shown: true,
        }
    }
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
    pub(in crate::app) fn xtb_irc_viewer_sync(&mut self) {
        let Some(shown) = self.xtb_shown() else {
            return;
        };
        let result = shown.stored.result.clone();
        let state = &self.tab.xtb.palette.irc_viewer;
        if state
            .frames
            .as_ref()
            .is_some_and(|f| std::ptr::eq(f.result.as_ptr(), Arc::as_ptr(&result)))
        {
            return;
        }
        let Some(path) = super::saved(&result).filter(|p| p.has_frames() && p.steps() > 0) else {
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
        // The view the drawing shows: the model the path used to play in.
        let model = shown.atoms.iter().flatten().next().and_then(|atom| {
            self.tab
                .doc
                .models
                .iter()
                .find(|m| m.linked_atoms.contains(atom))
        });
        let Some(initial) = geometries.get(ts).map(|g| initial_view(model, g)) else {
            return;
        };
        self.tab.xtb.palette.irc_viewer.frames = (reach > 0.).then(|| Frames {
            result: Arc::downgrade(&result),
            key: reshiki::science::result_key(&result),
            geometries,
            reach,
            initial,
        });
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
        Some(self.xtb_box_view(&frames.key, frames.initial))
    }

    /// The view chosen this session for the result `key`, else `initial`.
    fn xtb_box_view(&self, key: &str, initial: View) -> View {
        let views = &self.tab.xtb.palette.irc_viewer.views;
        views
            .iter()
            .find(|(k, _)| k == key)
            .map_or(initial, |(_, view)| *view)
    }

    /// The playing vibration's phases, while they belong to the shown result.
    pub(in crate::app::xtb) fn xtb_vibration_box(&self) -> Option<&Vibration> {
        let vibration = self.tab.xtb.palette.irc_viewer.vibration.as_ref()?;
        let shown = self.xtb_shown()?;
        std::ptr::eq(vibration.result.as_ptr(), Arc::as_ptr(&shown.stored.result))
            .then_some(vibration)
    }

    /// The box the dock shows: the Vibrations tab's, else the Path tab's.
    fn xtb_box_target(&self) -> Option<(String, View)> {
        if self.tab.xtb.palette.view == crate::app::xtb::results::View::Vibrations
            && let Some(vibration) = self.xtb_vibration_box()
        {
            return Some((vibration.key.clone(), vibration.initial));
        }
        let (frames, _) = self.xtb_irc_viewer_frames()?;
        Some((frames.key.clone(), frames.initial))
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
        let geometry = vibration.geometries.get(phase)?.clone();
        Some(Viewer {
            // One scale for the whole period: the equilibrium sets the style's fit.
            fit: (vibration.geometries.first()?.clone(), None),
            arrows: arrows.and_then(|amplitude| {
                Some(Arrows {
                    positions: vibration.positions.get(phase)?.clone(),
                    vector: vibration.vector.clone(),
                    amplitude,
                })
            }),
            geometry,
            view: self.xtb_box_view(&vibration.key, vibration.initial),
            // Room for the longest arrow (Å) past the atoms, so its tip shows.
            reach: vibration.reach,
            surface: None,
            moving: playing,
            frame: phase,
            frames: vibration.geometries.len(),
            caption: Some(caption),
            margin: ARROW_PX,
            doc: self.xtb_box_document(),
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
        let current = self.xtb_box_view(&key, initial);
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
        views.push((key, next));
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
        Some(Viewer {
            geometry: frames.geometries.get(frame)?.clone(),
            view: self.xtb_irc_view()?,
            reach: frames.reach,
            surface,
            fit: (frames.geometries.get(ts)?.clone(), fit),
            moving: model.is_some_and(|m| m.turning) || self.xtb_irc_playing(),
            frame,
            frames: frames.geometries.len(),
            caption: None,
            arrows: None,
            margin: 0.,
            doc: self.xtb_box_document(),
        })
    }
}

/// A vibration's displacement arrows on one phase.
pub(crate) struct Arrows {
    positions: Vec<[f64; 3]>,
    vector: Arc<[f64]>,
    amplitude: f32,
}

/// One frame of the path in the box's view, ready to draw.
pub(crate) struct Viewer {
    pub geometry: EnergyProfileGeometry,
    pub view: View,
    reach: f32,
    surface: Option<Figure>,
    /// The saddle frame and its orbital, which set one scale for every frame.
    fit: (EnergyProfileGeometry, Option<Figure>),
    moving: bool,
    pub frame: usize,
    frames: usize,
    /// What the box shows, when not an IRC frame: the vibration's mode.
    caption: Option<String>,
    arrows: Option<Arrows>,
    /// Room (box pixels) left past the atoms for arrows stretched to the
    /// shortest visible length; kept whether arrows show or not.
    margin: f32,
    doc: Document,
}

impl Viewer {
    /// The text in the box's corner: the IRC frame, or the vibration's mode.
    fn caption(&self) -> String {
        self.caption
            .clone()
            .unwrap_or_else(|| format!("Frame {} / {}", self.frame + 1, self.frames))
    }

    /// What a screen reader says for the box: what it shows and its keys.
    pub(crate) fn name(&self) -> String {
        let shows = self.caption.clone().map_or_else(
            || format!("IRC frame {} of {}", self.frame + 1, self.frames),
            |caption| format!("vibration {caption}"),
        );
        format!("3D view of {shows}. Arrow keys turn, plus and minus zoom, 0 or Esc resets")
    }

    /// The frame's ink in a `width × height` box at the origin. A box being
    /// dragged draws the coarse turning mesh, as the canvas does while turning.
    pub(crate) fn ink(
        &self,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Vec<reshiki::scene::Primitive> {
        let Some((mut ink, arrows)) = self.parts(width, height, dragged) else {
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
    pub(crate) fn parts(
        &self,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Option<(Vec<reshiki::scene::Primitive>, Vec<Graphic>)> {
        let animation = PathAnimation {
            link: OrbitalPathLink {
                result: "viewer".into(),
                attachment: 0,
            },
            path: PathFrames {
                numbers: self.geometry.frame.numbers.clone(),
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
            still_geometry: self.fit.0.clone(),
            rotation: self.view.rotation,
            style: self.view.style,
            orbital: None,
            surface: self.fit.1.clone(),
            card: self.view.card,
            turn: false,
            still_only: false,
            repaired: false,
        };
        let g = Graphic::path_animation(
            0,
            reshiki::document::Point::new(width / 2., height / 2.),
            width,
            height,
            animation,
        );
        let animation = g.path_animation.as_deref()?;
        let (ink, doc) = frame_view(
            &g,
            animation,
            &self.geometry,
            self.view.rotation,
            self.surface.as_ref(),
            self.moving || dragged,
            &self.doc,
        )?;
        // A vibration's arrows, projected by the model as the box draws it,
        // in the box's own pixels so a small amplitude still shows.
        let arrows = self.arrows.as_ref().and_then(|arrows| {
            crate::app::xtb::vibrations::arrows(
                &doc,
                0,
                &arrows.positions,
                &arrows.vector,
                arrows.amplitude,
                crate::app::xtb::vibrations::ArrowFit::Box(ARROW_PX),
            )
        });
        Some((ink, arrows.unwrap_or_default()))
    }
}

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
        text("Drag to turn · scroll to zoom · double-click resets").size(11)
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
        let image = crate::canvas::ModelImage::new(
            self.ink(bounds.width, bounds.height, dragged),
            reshiki::document::Point::new(0., 0.),
            reshiki::document::Point::new(bounds.width, bounds.height),
        );
        let image = if dragged { image.turning() } else { image };
        image.draw(&mut frame, Point::ORIGIN, 1., canvas_theme);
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
