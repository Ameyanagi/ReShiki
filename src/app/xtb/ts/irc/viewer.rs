//! The Path tab's own 3D box: the IRC frame Animate IRC is on, drawn by the
//! placed path animation's renderer with its own view. The drawing and its
//! 3D models never change while the path plays.
use super::super::path_animation::{geometries, opening_view, path_frames};
use crate::app::{App, Message};
use iced::widget::canvas;
use iced::{Point, Rectangle, mouse};
use reshiki::document::Document;
use reshiki::graphics::path_animation::{PathFrames, frame_primitives, frame_reach};
use reshiki::graphics::{
    EnergyProfileGeometry, Graphic, OrbitalPathLink, PathAnimation, StillFrame,
};
use reshiki::models3d::{Background, Style, surface::Figure};
use reshiki::qcdata::{CalcResult, IrcEndpoint};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests;

/// Turns, zooms and resets from the box.
#[derive(Clone, Debug)]
pub(crate) enum Action {
    Turn(f32, f32),
    Zoom(f32),
    Reset,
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

/// The box's frames and the view chosen for each result this session, by result key.
#[derive(Default)]
pub(in crate::app::xtb) struct State {
    frames: Option<Frames>,
    views: Vec<(String, View)>,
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
        let initial = View {
            rotation: model.map_or_else(
                || geometries.get(ts).map_or([1., 0., 0., 0.], opening_view),
                |m| m.rotation,
            ),
            zoom: 1.,
            style: model.map_or(Style::default(), |m| m.style),
            card: model.is_none_or(|m| m.background == Background::Card),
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
        let views = &self.tab.xtb.palette.irc_viewer.views;
        Some(
            views
                .iter()
                .find(|(key, _)| *key == frames.key)
                .map_or(frames.initial, |(_, view)| *view),
        )
    }

    /// The box's view for `result`, if the box shows that result.
    pub(in crate::app::xtb) fn xtb_irc_view_of(&self, result: &Arc<CalcResult>) -> Option<View> {
        let (_, shown) = self.xtb_irc_viewer_frames()?;
        Arc::ptr_eq(&shown, result)
            .then(|| self.xtb_irc_view())
            .flatten()
    }

    pub(in crate::app::xtb) fn xtb_irc_viewer_action(&mut self, action: Action) {
        let Some((frames, _)) = self.xtb_irc_viewer_frames() else {
            return;
        };
        let (initial, key) = (frames.initial, frames.key.clone());
        let current = self.xtb_irc_view().unwrap_or(initial);
        let next = match action {
            Action::Turn(dx, dy) => View {
                rotation: reshiki::models3d::turn(current.rotation, dx, dy, false),
                ..current
            },
            Action::Zoom(factor) => View {
                zoom: (current.zoom * factor).clamp(*ZOOM.start(), *ZOOM.end()),
                ..current
            },
            Action::Reset => initial,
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
        let doc = &self.tab.doc;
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
            doc: Document {
                canvas_theme: doc.canvas_theme,
                color_theme: doc.color_theme,
                custom_theme: doc.custom_theme.clone(),
                drawing_style: doc.drawing_style.clone(),
                ..Document::default()
            },
        })
    }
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
    doc: Document,
}

impl Viewer {
    /// What a screen reader says for the box: the frame it shows and its keys.
    pub(crate) fn name(&self) -> String {
        format!(
            "3D view of IRC frame {} of {}. Arrow keys turn, plus and minus zoom, 0 or Esc resets",
            self.frame + 1,
            self.frames
        )
    }

    /// The frame's ink in a `width × height` box at the origin. A box being
    /// dragged draws the coarse turning mesh, as the canvas does while turning.
    pub(crate) fn ink(
        &self,
        width: f32,
        height: f32,
        dragged: bool,
    ) -> Vec<reshiki::scene::Primitive> {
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
            reach: self.reach / self.view.zoom,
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
        let Some(animation) = g.path_animation.as_deref() else {
            return vec![];
        };
        frame_primitives(
            &g,
            animation,
            &self.geometry,
            self.view.rotation,
            self.surface.as_ref(),
            self.moving || dragged,
            &self.doc,
        )
    }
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
            content: format!("Frame {} / {}", self.frame + 1, self.frames),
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
