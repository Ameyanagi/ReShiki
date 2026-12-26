//! Placed reaction-path animations on the paper: the small play bar shown on
//! hover or selection (never printed), and dragging the model to turn it.
use super::overlay::{ACCENT, ACCENT_STRONG};
use super::pick::DRAG_SLOP_PX;
use super::{
    DOUBLE_CLICK_INTERVAL, Edit, Gesture, MoleculeCanvas, State, World, command_held, layered,
};
use iced::time::Instant;
use iced::widget::canvas::{self, Action, Path, Stroke};
use iced::{Color, Point, Rectangle, Size};
use reshiki::graphics::{Graphic, PathAnimation};
use reshiki::scene::Primitive;
use std::borrow::Cow;
use std::rc::Rc;

type Ink = Rc<[Primitive]>;

/// The scene a split was made from, the object it was cut at, and the parts.
struct Split {
    scene: Ink,
    id: u64,
    below: Ink,
    above: Ink,
}

/// The cached scene cut at a live path animation's slot, so its frame paints
/// in the object's own place: below it, the frame, then what lies above.
#[derive(Default)]
pub(super) struct LiveSlot {
    split: Option<Split>,
    pub no_markers: Rc<super::markers::Markers>,
    pub above: super::paper::SceneGeometryCache,
}

impl LiveSlot {
    /// `scene` before and after `g`'s slot, or `None` without one.
    pub(super) fn split(&mut self, scene: &Ink, g: &Graphic) -> Option<(Ink, Ink)> {
        let fresh = !self
            .split
            .as_ref()
            .is_some_and(|split| Rc::ptr_eq(&split.scene, scene) && split.id == g.id);
        if fresh {
            let slot = scene
                .iter()
                .position(|p| reshiki::graphics::path_animation::is_live_slot(p, g));
            self.split = slot.map(|i| Split {
                scene: scene.clone(),
                id: g.id,
                below: scene.get(..i).unwrap_or_default().into(),
                above: scene.get(i + 1..).unwrap_or_default().into(),
            });
        }
        let split = self.split.as_ref()?;
        Some((split.below.clone(), split.above.clone()))
    }
}

/// What the object's bar and drag ask the app for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PathEdit {
    Toggle(u64),
    Seek(u64, usize),
    CycleSpeed,
    View(u64, [f32; 4]),
    ResetView(u64),
}

/// A drag turning a path animation's own view; the drawing stays still.
#[derive(Debug)]
pub(super) struct PathTurn {
    pub id: u64,
    start: World,
    press: Point,
    last: Point,
    rotation: [f32; 4],
    moved: bool,
}

impl PathTurn {
    pub(super) fn rotation_at(&self, point: Point, roll: bool) -> [f32; 4] {
        if !self.moved && point.distance(self.press) < DRAG_SLOP_PX {
            return self.rotation;
        }
        reshiki::models3d::turn(
            self.rotation,
            point.x - self.last.x,
            point.y - self.last.y,
            roll,
        )
    }

    pub(super) fn track(&mut self, point: Point, roll: bool) {
        self.rotation = self.rotation_at(point, roll);
        self.moved |= point.distance(self.press) >= DRAG_SLOP_PX;
        if self.moved {
            self.last = point;
        }
    }
}

/// The bar's parts in canvas pixels.
struct Bar {
    back: Rectangle,
    play: Rectangle,
    track: (f32, f32, f32),
    speed: Rectangle,
}

/// Where the object's title row ends below its frame's top, in pixels.
pub(in crate::canvas) const TITLE_BOTTOM_PX: f32 = 24.;

/// Screen pixels the object needs before it shows a bar.
const MIN_BAR: Size = Size::new(150., 90.);
const BAR_HEIGHT: f32 = 30.;
const INSET: f32 = 8.;

fn bar(lo: Point, hi: Point) -> Option<Bar> {
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    if width < MIN_BAR.width || height < MIN_BAR.height {
        return None;
    }
    let back = Rectangle::new(
        Point::new(lo.x + INSET, hi.y - INSET - BAR_HEIGHT),
        Size::new(width - 2. * INSET, BAR_HEIGHT),
    );
    let play = Rectangle::new(
        Point::new(back.x + 4., back.y + 4.),
        Size::new(24., BAR_HEIGHT - 8.),
    );
    let speed = Rectangle::new(
        Point::new(back.x + back.width - 34., back.y + 4.),
        Size::new(30., BAR_HEIGHT - 8.),
    );
    let track = (play.x + play.width + 10., speed.x - 10., back.y + 11.);
    Some(Bar {
        back,
        play,
        track,
        speed,
    })
}

/// The frame under `x` on the bar's track.
fn frame_at(bar: &Bar, x: f32, frames: usize) -> usize {
    let (left, right, _) = bar.track;
    let t = ((x - left) / (right - left).max(1.)).clamp(0., 1.);
    (t * frames.saturating_sub(1) as f32).round() as usize
}

impl MoleculeCanvas<'_> {
    /// Path animations in paint order: by layer, then as placed.
    fn path_objects(&self) -> impl Iterator<Item = (&Graphic, &PathAnimation)> {
        let mut objects: Vec<_> = self
            .doc
            .graphics
            .iter()
            .filter_map(|g| Some((g, g.path_animation.as_deref()?)))
            .collect();
        objects.sort_by_key(|(g, _)| g.layer);
        objects.into_iter()
    }

    /// Whether a table cell holds object `id`.
    fn in_table_cell(&self, id: u64) -> bool {
        self.doc
            .graphics
            .iter()
            .filter_map(|g| g.table.as_deref())
            .any(|table| table.cells.iter().any(|cell| cell.members.contains(&id)))
    }

    /// The topmost path animation whose frame holds `p`.
    fn path_object_at(&self, p: World) -> Option<(&Graphic, &PathAnimation)> {
        self.path_objects()
            .filter(|(g, _)| {
                let (lo, hi) = g.frame_box();
                p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y
            })
            .last()
    }

    fn path_screen_box(&self, g: &Graphic, bounds: Rectangle) -> (Point, Point) {
        let (lo, hi) = g.frame_box();
        (
            self.camera.screen(lo, bounds),
            self.camera.screen(hi, bounds),
        )
    }

    /// The frame shown and whether it plays.
    fn path_frame(&self, id: u64, animation: &PathAnimation) -> (usize, bool) {
        self.graphics
            .path_animation
            .filter(|view| view.id == id)
            .map_or((animation.still_index(), false), |view| {
                (view.frame, view.playing)
            })
    }

    /// The ink drawn in place of a path animation's still frame: its turn
    /// drag at the dragged view, else its playing or scrubbed frame; and
    /// whether it moves.
    pub(super) fn path_animation_ink(
        &self,
        state: &State,
        bounds: Rectangle,
    ) -> Option<(u64, Cow<'_, [Primitive]>, bool)> {
        if let Some(Gesture::TurnPath(turn)) = &state.gesture {
            if self.in_table_cell(turn.id) {
                return None;
            }
            let (g, animation) = self.path_objects().find(|(g, _)| g.id == turn.id)?;
            let view = self.graphics.path_animation.filter(|v| v.id == turn.id);
            let point = state
                .cursor
                .map(|p| Point::new(p.x - bounds.x, p.y - bounds.y))?;
            let rotation = turn.rotation_at(point, state.modifiers.shift());
            let geometry = view.map_or(&animation.still_geometry, |v| v.geometry);
            let ink = if animation.is_multi_orbital() {
                let still_surfaces: Vec<_> = if view.is_none() {
                    animation.panels.iter().map(|p| p.surface.clone()).collect()
                } else {
                    vec![]
                };
                let surfaces = view.map_or(still_surfaces.as_slice(), |v| v.panel_surfaces);
                reshiki::graphics::path_animation::frame_primitives_multi(
                    g, animation, geometry, rotation, surfaces, true, self.doc,
                )
            } else {
                reshiki::graphics::path_animation::frame_primitives(
                    g,
                    animation,
                    geometry,
                    rotation,
                    view.map_or(animation.surface.as_ref(), |v| v.surface),
                    true,
                    self.doc,
                )
            };
            return Some((turn.id, Cow::Owned(ink), true));
        }
        // A table cell clips what it holds: there the cached still frame
        // stays in its clip rather than live ink over the cell border.
        // Scrubbing shows each frame as the knob reaches it.
        let view = self
            .graphics
            .path_animation
            .filter(|_| matches!(state.gesture, None | Some(Gesture::ScrubPath { .. })))?;
        if self.in_table_cell(view.id) {
            return None;
        }
        Some((view.id, Cow::Borrowed(view.ink), view.playing))
    }

    /// A press on a shown bar plays, scrubs or changes speed; a press inside
    /// the object turns it. The frame's edge still selects and moves it.
    pub(super) fn press_path_animation(
        &self,
        state: &mut State,
        p: World,
        point: Point,
        bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        if !self.tool.selects() || state.modifiers.alt() || command_held(state.modifiers) {
            return None;
        }
        let (g, animation) = self.path_object_at(p)?;
        // Chemistry or another object drawn over the animation keeps its click.
        let reach = self.camera.world_len(super::pick::PICK_RADIUS_PX);
        if !super::hit::hit_selection(self.doc, p, reach).contains(&g.id) {
            return None;
        }
        let (lo, hi) = self.path_screen_box(g, bounds);
        if let Some(bar) = bar(lo, hi).filter(|_| !animation.still_only)
            && bar.back.contains(point)
        {
            let edit = if bar.play.contains(point) {
                PathEdit::Toggle(g.id)
            } else if bar.speed.contains(point) {
                PathEdit::CycleSpeed
            } else {
                state.gesture = Some(Gesture::ScrubPath { id: g.id });
                PathEdit::Seek(g.id, frame_at(&bar, point.x, animation.frames()))
            };
            return Some(Action::publish(Edit::PathAnimation(edit)).and_capture());
        }
        let edge = super::models3d::EDGE_PX;
        if point.x < lo.x + edge
            || point.x > hi.x - edge
            || point.y < lo.y + edge
            || point.y > hi.y - edge
        {
            return None;
        }
        state.gesture = Some(Gesture::TurnPath(PathTurn {
            id: g.id,
            start: p,
            press: point,
            last: point,
            rotation: animation.rotation,
            moved: false,
        }));
        Some(Action::publish(Edit::Hover(None)).and_capture())
    }

    /// Scrubbing follows the pointer along the bar's track.
    pub(super) fn scrub_path_animation(
        &self,
        id: u64,
        point: Point,
        bounds: Rectangle,
    ) -> Option<Action<Edit>> {
        let (g, animation) = self.path_objects().find(|(g, _)| g.id == id)?;
        let (lo, hi) = self.path_screen_box(g, bounds);
        let bar = bar(lo, hi)?;
        let frame = frame_at(&bar, point.x, animation.frames());
        (self.path_frame(id, animation).0 != frame)
            .then(|| Action::publish(Edit::PathAnimation(PathEdit::Seek(id, frame))).and_capture())
    }

    /// A drag commits the turn as one undo step; a click selects the object,
    /// or its group, and a double-click resets its view.
    pub(super) fn release_path_turn(
        &self,
        state: &mut State,
        turn: PathTurn,
        position: Point,
        bounds: Rectangle,
    ) -> std::ops::ControlFlow<Action<Edit>, Edit> {
        use std::ops::ControlFlow;
        if turn.moved || position.distance(turn.press) >= DRAG_SLOP_PX {
            state.last_click = None;
            let rotation = turn.rotation_at(position, state.modifiers.shift());
            return ControlFlow::Continue(Edit::PathAnimation(PathEdit::View(turn.id, rotation)));
        }
        let now = Instant::now();
        if state.last_click.is_some_and(|(time, id)| {
            id == turn.id && now.duration_since(time) < DOUBLE_CLICK_INTERVAL
        }) {
            state.last_click = None;
            return ControlFlow::Continue(Edit::PathAnimation(PathEdit::ResetView(turn.id)));
        }
        // A click picks as for any object: a grouped animation selects its
        // group first, then itself.
        let clicked = if state.modifiers.shift() || state.modifiers.alt() {
            vec![turn.id]
        } else {
            self.doc
                .click_selection(self.drawing_selected(), &[turn.id])
        };
        let result = self.release_move(
            state,
            turn.start,
            clicked.clone(),
            clicked,
            turn.start,
            bounds,
        );
        state.last_click = Some((now, turn.id));
        result
    }

    /// A press on an orbital picture inside a placed MO diagram turns every
    /// orbital picture in that diagram together; double-click resets them.
    pub(super) fn press_mo_picture(
        &self,
        state: &mut State,
        p: World,
        point: Point,
    ) -> Option<Action<Edit>> {
        if !self.tool.selects() || state.modifiers.alt() || command_held(state.modifiers) {
            return None;
        }
        let (g, mo) = self.mo_picture_at(p)?;
        let rotation = mo.effective_rotation(self.doc)?;
        state.gesture = Some(Gesture::TurnMo(PathTurn {
            id: g.id,
            start: p,
            press: point,
            last: point,
            rotation,
            moved: false,
        }));
        Some(Action::publish(Edit::Hover(None)).and_capture())
    }

    pub(super) fn mo_picture_at(
        &self,
        p: World,
    ) -> Option<(&Graphic, &reshiki::graphics::MoDiagram)> {
        // Hover asks on every move. Only pick the drawing near a diagram,
        // then lay out pictures only if the diagram owns the hit.
        let reach = self.camera.world_len(super::pick::PICK_RADIUS_PX);
        if !self
            .doc
            .graphics
            .iter()
            .any(|g| g.mo.as_ref().is_some_and(|mo| !mo.pictures.is_empty()) && g.hit(p, reach))
        {
            return None;
        }
        let hit = super::hit::hit_selection(self.doc, p, reach);
        let g = self.doc.graphics.iter().find(|g| hit.contains(&g.id))?;
        let mo = g.mo.as_deref()?;
        mo.picture_hit(g, &self.doc.drawing_style, p)?;
        Some((g, mo))
    }

    pub(super) fn release_mo_turn(
        &self,
        state: &mut State,
        turn: PathTurn,
        position: Point,
        bounds: Rectangle,
    ) -> std::ops::ControlFlow<Action<Edit>, Edit> {
        use std::ops::ControlFlow;
        if turn.moved || position.distance(turn.press) >= DRAG_SLOP_PX {
            state.last_click = None;
            let rotation = turn.rotation_at(position, state.modifiers.shift());
            return ControlFlow::Continue(Edit::MoDiagramView(turn.id, Some(rotation)));
        }
        let now = Instant::now();
        if state.last_click.is_some_and(|(time, id)| {
            id == turn.id && now.duration_since(time) < DOUBLE_CLICK_INTERVAL
        }) {
            state.last_click = None;
            return ControlFlow::Continue(Edit::MoDiagramView(turn.id, None));
        }
        let clicked = if state.modifiers.shift() || state.modifiers.alt() {
            vec![turn.id]
        } else {
            self.doc
                .click_selection(self.drawing_selected(), &[turn.id])
        };
        let result = self.release_move(
            state,
            turn.start,
            clicked.clone(),
            clicked,
            turn.start,
            bounds,
        );
        state.last_click = Some((now, turn.id));
        result
    }

    /// The label and bar of each hovered or selected path animation.
    pub(super) fn draw_path_animation_bars(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        let cursor = state
            .cursor
            .map(|p| Point::new(p.x - bounds.x, p.y - bounds.y))
            .map(|p| self.camera.world(p, bounds));
        let font = iced::Font::with_name(reshiki::style::ui_font_family());
        let muted = Color::from_rgb8(107, 112, 119);
        // A still-only object is a picture: it has no bar to play.
        for (g, animation) in self.path_objects().filter(|(_, a)| !a.still_only) {
            let (wlo, whi) = g.frame_box();
            let hovered = cursor
                .is_some_and(|p| p.x >= wlo.x && p.x <= whi.x && p.y >= wlo.y && p.y <= whi.y);
            let turning = matches!(&state.gesture, Some(Gesture::TurnPath(t)) if t.id == g.id);
            if !(hovered || self.selected.contains(&g.id)) || turning {
                continue;
            }
            let (lo, hi) = self.path_screen_box(g, bounds);
            let Some(bar) = bar(lo, hi) else {
                continue;
            };
            let (shown, playing) = self.path_frame(g.id, animation);
            // Above the model's tile images.
            frame.split();
            frame.fill_text(canvas::Text {
                content: format!("Reaction path · IRC · {}", animation.frame_name(shown)),
                position: Point::new(lo.x + 10., lo.y + 7.),
                color: muted,
                size: 11.into(),
                font,
                ..Default::default()
            });
            frame.fill(
                &Path::rounded_rectangle(bar.back.position(), bar.back.size(), 8.into()),
                Color::WHITE.scale_alpha(0.92),
            );
            frame.stroke(
                &Path::rounded_rectangle(bar.back.position(), bar.back.size(), 8.into()),
                Stroke::default()
                    .with_width(1.)
                    .with_color(Color::from_rgb8(223, 225, 228)),
            );
            // Play triangle or pause bars.
            let c = bar.play.center();
            let icon = if playing {
                Path::new(|b| {
                    b.rectangle(Point::new(c.x - 5., c.y - 6.), Size::new(3.5, 12.));
                    b.rectangle(Point::new(c.x + 1.5, c.y - 6.), Size::new(3.5, 12.));
                })
            } else {
                Path::new(|b| {
                    b.move_to(Point::new(c.x - 4., c.y - 6.));
                    b.line_to(Point::new(c.x + 6., c.y));
                    b.line_to(Point::new(c.x - 4., c.y + 6.));
                    b.close();
                })
            };
            frame.fill(&icon, ACCENT_STRONG);
            // The scrubber: R, TS‡ and P marked, the shown frame as a knob.
            let (left, right, y) = bar.track;
            let at = |i: usize| {
                left + (right - left) * i as f32
                    / animation.frames().saturating_sub(1).max(1) as f32
            };
            frame.stroke(
                &Path::line(Point::new(left, y), Point::new(right, y)),
                Stroke::default()
                    .with_width(2.)
                    .with_color(Color::from_rgb8(208, 211, 216)),
            );
            frame.stroke(
                &Path::line(Point::new(left, y), Point::new(at(shown), y)),
                Stroke::default().with_width(2.).with_color(ACCENT),
            );
            let [first, last] = animation
                .end_frames()
                .map(|(frame, reached)| (frame, PathAnimation::end_label(reached)));
            for (index, name) in [first, (animation.ts, "TS‡"), last] {
                let x = at(index);
                frame.stroke(
                    &Path::line(Point::new(x, y - 3.), Point::new(x, y + 3.)),
                    Stroke::default().with_width(1.).with_color(muted),
                );
                let width = crate::app::text_width(name, 9.);
                frame.fill_text(canvas::Text {
                    content: name.into(),
                    position: Point::new(
                        (x - width / 2.).clamp(left - 4., right - width + 4.),
                        y + 4.,
                    ),
                    color: muted,
                    size: 9.into(),
                    font,
                    ..Default::default()
                });
            }
            frame.fill(&Path::circle(Point::new(at(shown), y), 5.), ACCENT);
            let speed = self.graphics.playback_speed.to_string();
            let width = crate::app::text_width(&speed, 12.);
            frame.fill_text(canvas::Text {
                content: speed,
                position: Point::new(bar.speed.center_x() - width / 2., bar.speed.center_y() - 7.),
                color: ACCENT_STRONG,
                size: 12.into(),
                font,
                ..Default::default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::PathAnimationView;
    use reshiki::graphics::{Graphic, GraphicKind};

    fn drawing() -> (reshiki::document::Document, u64) {
        let doc = reshiki::document::Document::default();
        super::super::performance::with_path_animation(&doc, World::new(0., 0.))
    }

    #[test]
    fn the_outdated_badge_sits_under_the_title_row() {
        use super::super::paper::outdated_badge_area;
        let frame = Rectangle::new(Point::new(100., 200.), Size::new(220., 120.));
        let body = outdated_badge_area(frame, frame.y, true).unwrap();
        assert_eq!(body.y, frame.y + TITLE_BOTTOM_PX);
        assert_eq!(body.y + body.height, frame.y + frame.height);
        assert_eq!(outdated_badge_area(frame, frame.y, false), Some(frame));
        // Once the title has scrolled out, the whole visible frame is usable.
        assert_eq!(outdated_badge_area(body, frame.y, true), Some(body));
        let title = Rectangle {
            height: TITLE_BOTTOM_PX,
            ..frame
        };
        assert_eq!(outdated_badge_area(title, frame.y, true), None);
    }

    #[test]
    fn scrubbing_shows_the_live_frame() {
        let (doc, id) = drawing();
        let ink = vec![Primitive::Polygon(vec![World::new(0., 0.)])];
        let frames = super::super::performance::path_animation_frames();
        let mut canvas =
            super::super::tests::chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
        canvas.graphics.path_animation = Some(PathAnimationView {
            id,
            ink: &ink,
            geometry: &frames[3],
            surface: None,
            panel_surfaces: &[],
            frame: 3,
            playing: false,
        });
        let mut state = State {
            gesture: Some(Gesture::ScrubPath { id }),
            ..State::default()
        };
        let bounds = Rectangle::with_size(Size::new(800., 600.));
        assert!(canvas.path_animation_ink(&state, bounds).is_some());
        state.gesture = None;
        assert!(canvas.path_animation_ink(&state, bounds).is_some());
    }

    #[test]
    fn in_a_table_cell_the_still_frame_stays_in_its_clip() {
        use reshiki::graphics::table::{Cell, Table};
        let (mut doc, id) = drawing();
        let mut table = Graphic::dragged(
            doc.next_id(),
            GraphicKind::Table,
            World::new(-200., -200.),
            World::new(0., 0.),
            Default::default(),
            Default::default(),
            false,
        );
        table.table = Some(Box::new(Table {
            cells: vec![Cell {
                id: 0,
                lo: World::new(0., 0.),
                hi: World::new(1., 1.),
                members: vec![id],
                borders: vec![],
            }],
        }));
        doc.graphics.push(table);
        let ink = vec![Primitive::Polygon(vec![World::new(0., 0.)])];
        let frames = super::super::performance::path_animation_frames();
        let mut canvas =
            super::super::tests::chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
        canvas.graphics.path_animation = Some(PathAnimationView {
            id,
            ink: &ink,
            geometry: &frames[3],
            surface: None,
            panel_surfaces: &[],
            frame: 3,
            playing: true,
        });
        let bounds = Rectangle::with_size(Size::new(800., 600.));
        assert!(
            canvas
                .path_animation_ink(&State::default(), bounds)
                .is_none()
        );
    }

    #[test]
    fn the_live_frame_keeps_its_place_and_the_top_object_takes_the_click() {
        let (mut doc, id) = drawing();
        // A rectangle drawn over the animation, and a second animation
        // placed earlier but on a higher layer.
        let over = doc.next_id();
        let mut rectangle = Graphic::dragged(
            over,
            GraphicKind::Rectangle,
            World::new(-20., -20.),
            World::new(20., 20.),
            Default::default(),
            Default::default(),
            false,
        );
        rectangle.layer = 1;
        doc.graphics.push(rectangle);
        let scene: Rc<[Primitive]> =
            reshiki::scene::primitives_without_profile_picture(&doc, id, 0).into();
        let g = doc.graphics.iter().find(|g| g.id == id).unwrap();
        let mut slot = LiveSlot::default();
        let (below, above) = slot.split(&scene, g).expect("live slot");
        assert_eq!(below.len() + above.len() + 1, scene.len());
        assert!(above.iter().any(|p| matches!(p, Primitive::Path { .. })));
        assert!(!below.iter().any(|p| matches!(p, Primitive::Path { .. })));

        let mut top = g.clone();
        top.id = doc.next_id();
        top.layer = 2;
        let top_id = top.id;
        doc.graphics.insert(0, top);
        let canvas = super::super::tests::chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
        let (hit, _) = canvas.path_object_at(World::new(0., 0.)).unwrap();
        assert_eq!(hit.id, top_id);
    }

    #[test]
    fn a_covered_mo_picture_yields_hover_and_drag_to_the_top_graphic() {
        use crate::canvas::tests::{chain_canvas, pointer_gesture};
        use iced::mouse;
        use iced::widget::canvas::Program;

        let mut doc = super::super::performance::placed_figures();
        let scene = reshiki::scene::primitives(&doc);
        let surface = scene
            .iter()
            .find(|p| matches!(p, Primitive::Surface { .. }))
            .unwrap();
        let (lo, hi) = reshiki::scene::bounds(std::slice::from_ref(surface));
        let picture = World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        let drag = |doc: &reshiki::document::Document| {
            let mut canvas = chain_canvas(doc, reshiki::chains::ChainMode::Straight);
            canvas.tool = crate::canvas::Tool::Select;
            canvas.camera.center = picture;
            let bounds = Rectangle::with_size(Size::new(400., 300.));
            let at = bounds.center();
            let hover =
                canvas.mouse_interaction(&State::default(), bounds, mouse::Cursor::Available(at));
            (
                hover,
                pointer_gesture(&canvas, at, at + iced::Vector::new(24., 0.)),
            )
        };
        let (hover, edit) = drag(&doc);
        assert_eq!(hover, mouse::Interaction::Grab);
        assert!(matches!(edit, Edit::MoDiagramView(_, Some(_))), "{edit:?}");

        let over = doc.next_id();
        let mut rectangle = Graphic::dragged(
            over,
            GraphicKind::Rectangle,
            picture.offset(-20., 0.),
            picture.offset(20., 40.),
            Default::default(),
            Default::default(),
            false,
        );
        rectangle.layer = 1;
        doc.graphics.push(rectangle);
        let (hover, edit) = drag(&doc);
        assert_ne!(hover, mouse::Interaction::Grab);
        assert!(
            matches!(&edit, Edit::Move(ids, _, _) if ids == &[over]),
            "{edit:?}"
        );
    }

    /// A click on a grouped animation selects its group, as for any grouped
    /// object; a drag still turns only the animation's model.
    #[test]
    fn a_click_selects_the_group_and_a_drag_turns_only_the_model() {
        use crate::canvas::{Camera, Edit, Tool};
        use iced::mouse;
        use iced::widget::canvas::Program;
        let (mut doc, id) = drawing();
        let other = doc.next_id();
        doc.graphics.push(Graphic::dragged(
            other,
            GraphicKind::Rectangle,
            World::new(600., 600.),
            World::new(640., 640.),
            Default::default(),
            Default::default(),
            false,
        ));
        let group = doc.next_id();
        doc.groups.push(reshiki::grouping::Group {
            id: group,
            members: vec![id, other],
            integral: false,
            layout: None,
        });
        let mut canvas =
            super::super::tests::chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
        canvas.tool = Tool::Select;
        let bounds = Rectangle::with_size(iced::Size::new(1480., 980.));
        canvas.camera = Camera {
            center: World::new(0., 0.),
            zoom: 1.,
        };
        let at = canvas.camera.screen(World::new(0., 0.), bounds);
        let event = |state: &mut State, event: mouse::Event, at: Point| {
            canvas
                .update(
                    state,
                    &iced::Event::Mouse(event),
                    bounds,
                    mouse::Cursor::Available(at),
                )
                .and_then(|action| action.into_inner().0)
        };
        let press = |state: &mut State| {
            event(state, mouse::Event::CursorMoved { position: at }, at);
            event(state, mouse::Event::ButtonPressed(mouse::Button::Left), at);
            assert!(matches!(state.gesture, Some(Gesture::TurnPath(_))));
        };
        // A click without a drag.
        let mut state = State::default();
        press(&mut state);
        let edit = event(
            &mut state,
            mouse::Event::ButtonReleased(mouse::Button::Left),
            at,
        );
        let Some(Edit::Select(ids)) = edit else {
            panic!("a click selects: {edit:?}");
        };
        assert!(
            ids.contains(&id) && ids.contains(&other),
            "the whole group: {ids:?}"
        );
        // A drag turns the model and selects nothing else.
        let mut state = State::default();
        press(&mut state);
        let to = at + iced::Vector::new(40., 10.);
        event(&mut state, mouse::Event::CursorMoved { position: to }, to);
        let edit = event(
            &mut state,
            mouse::Event::ButtonReleased(mouse::Button::Left),
            to,
        );
        assert!(
            matches!(edit, Some(Edit::PathAnimation(PathEdit::View(turned, _))) if turned == id),
            "{edit:?}"
        );
    }
}
