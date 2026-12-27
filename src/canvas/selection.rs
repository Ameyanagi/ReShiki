use super::{Camera, World};
use crate::canvas::overlay::ACCENT;
use iced::widget::canvas::{Path, Stroke};
use iced::{Color, Point, Rectangle, Size, mouse};
use reshiki::{document::Document, editing, scene};

/// Room between selection bounds and the outline, in screen pixels.
pub(crate) const FRAME_PADDING_PX: f32 = 12.;
pub(crate) const ROTATION_STEM_PX: f32 = 28.;
pub(crate) const ROTATION_KNOB_RADIUS_PX: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Handle {
    Resize(usize),
    Edge(usize),
    Rotate,
}

impl Handle {
    pub fn field(self) -> super::TransformField {
        match self {
            Self::Rotate => super::TransformField::Rotation,
            Self::Resize(_) => super::TransformField::Scale,
            Self::Edge(0 | 2) => super::TransformField::Height,
            Self::Edge(_) => super::TransformField::Width,
        }
    }

    pub fn cursor(self) -> mouse::Interaction {
        match self {
            Self::Rotate => mouse::Interaction::Grab,
            Self::Resize(0 | 2) => mouse::Interaction::ResizingDiagonallyDown,
            Self::Resize(_) => mouse::Interaction::ResizingDiagonallyUp,
            Self::Edge(0 | 2) => mouse::Interaction::ResizingVertically,
            Self::Edge(_) => mouse::Interaction::ResizingHorizontally,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct SelectionBox {
    corners: [World; 4],
    pub pivot: World,
    camera: Camera,
    bounds: Rectangle,
    /// Corner handles resize the drawing, or the frames of `models`.
    resizable: bool,
    /// The selection is only molecules shown as 3D models: corners resize
    /// their frames and there are no edge handles. A drawing mixed with shown
    /// models does not resize at all.
    models: bool,
    /// Equipment pieces and icons scale only uniformly, so a selection
    /// holding one has no edge handles.
    pieces: bool,
    /// The independently selected frame of a model shown alongside its drawing.
    model_view: bool,
}

#[cfg(test)]
thread_local! {
    pub(super) static LAYOUT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SelectionBox {
    pub fn new(doc: &Document, ids: &[u64], camera: Camera, bounds: Rectangle) -> Option<Self> {
        if ids.is_empty() {
            return None;
        }
        // A click on a whole model also selects its attached name. Keep the
        // caption selected for move/copy, while its model's own frame supplies
        // the resize handles and pivot. Other selected objects still disable
        // model resizing.
        if let [id] = ids
            && !reshiki::models3d::hides(doc, *id)
            && doc.atom(*id).is_some()
        {
            return None;
        }
        let line = scene::ring_line_atoms(doc, ids);
        let ids = line.as_deref().unwrap_or(ids);
        let hidden = reshiki::models3d::hidden_atom_ids(doc);
        let drawn: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| !hidden.contains(id))
            .collect();
        let any_hidden = drawn.len() != ids.len();
        let only_models = drawn.is_empty();
        let molecule = (!only_models && any_hidden)
            .then(|| reshiki::models3d::whole_molecule(doc, ids))
            .flatten()
            .filter(|atoms| atoms.iter().all(|id| hidden.contains(id)));
        let framed = molecule.as_deref().unwrap_or(ids);
        let models = only_models || molecule.is_some();
        #[cfg(test)]
        LAYOUT_BUILDS.update(|n| n + 1);
        let (lo, hi) = scene::drawing_selection_bounds(doc, framed, None)?;
        // Rotation turns what is drawn about its own centre, and rolls the
        // models of molecules shown only in 3D in place.
        let turning = if models { framed } else { &drawn };
        Some(Self {
            corners: [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)],
            // Derived centroid markers still have a box even without a rotation site.
            pivot: editing::rotation_center(doc, turning)
                .unwrap_or_else(|| editing::center(doc, turning)),
            camera,
            bounds,
            resizable: models || !any_hidden,
            models,
            pieces: doc
                .graphics
                .iter()
                .any(|g| (g.piece.is_some() || g.is_icon()) && ids.contains(&g.id)),
            model_view: false,
        })
    }

    pub(super) fn model_view(
        doc: &Document,
        id: u64,
        camera: Camera,
        bounds: Rectangle,
    ) -> Option<Self> {
        let model = reshiki::models3d::model_of(doc, id)?;
        if model.display != reshiki::models3d::Display::Both {
            return None;
        }
        #[cfg(test)]
        LAYOUT_BUILDS.update(|n| n + 1);
        let (lo, hi) = reshiki::models3d::frame_with_panels(doc, model)?;
        Some(Self {
            corners: [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)],
            pivot: lo.lerp(hi, 0.5),
            camera,
            bounds,
            resizable: true,
            models: true,
            pieces: false,
            model_view: true,
        })
    }

    pub(super) fn with_view(mut self, camera: Camera, bounds: Rectangle) -> Self {
        self.camera = camera;
        self.bounds = bounds;
        self
    }

    pub(super) fn translated(mut self, delta: World) -> Self {
        for point in &mut self.corners {
            *point = point.offset(delta.x, delta.y);
        }
        self.pivot = self.pivot.offset(delta.x, delta.y);
        self
    }

    /// A display-only frame enclosing the current preview's upright labels.
    pub(super) fn rotating_preview(
        mut self,
        preview: &Document,
        ids: &[u64],
        degrees: f32,
    ) -> Self {
        let line = scene::ring_line_atoms(preview, ids);
        let ids = line.as_deref().unwrap_or(ids);
        if let Some((lo, hi)) =
            scene::drawing_selection_bounds(preview, ids, Some((self.pivot, degrees)))
        {
            self.corners = [lo, World::new(hi.x, lo.y), hi, World::new(lo.x, hi.y)];
        }
        self
    }

    fn grips(self) -> [Point; 4] {
        let pad = FRAME_PADDING_PX;
        let offsets = [(-pad, -pad), (pad, -pad), (pad, pad), (-pad, pad)];
        let mut pairs = self.corners.into_iter().zip(offsets);
        std::array::from_fn(|_| {
            let (corner, (x, y)) = pairs.next().unwrap_or((self.pivot, (0., 0.)));
            let p = self.camera.screen(corner, self.bounds);
            Point::new(p.x + x, p.y + y)
        })
    }

    pub(super) fn contains(self, p: Point) -> bool {
        let [lo, _, hi, _] = self.grips();
        p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y
    }

    /// A screen-space band on either side of the same outline that is drawn.
    pub(super) fn edge_hit(self, p: Point, tolerance: f32) -> bool {
        let [lo, _, hi, _] = self.grips();
        let inside = |pad: f32| {
            p.x >= lo.x - pad && p.x <= hi.x + pad && p.y >= lo.y - pad && p.y <= hi.y + pad
        };
        inside(tolerance)
            && (p.x <= lo.x + tolerance
                || p.x >= hi.x - tolerance
                || p.y <= lo.y + tolerance
                || p.y >= hi.y - tolerance)
    }

    fn rotation_grip(self) -> Point {
        let p = self.grips();
        Point::new((p[0].x + p[1].x) / 2.0, p[0].y - ROTATION_STEM_PX)
    }

    fn edge_points(self) -> [World; 4] {
        let [a, b, c, d] = self.corners;
        [
            World::new((a.x + b.x) / 2., a.y),
            World::new(b.x, (b.y + c.y) / 2.),
            World::new((c.x + d.x) / 2., c.y),
            World::new(a.x, (a.y + d.y) / 2.),
        ]
    }

    fn edge_grips(self) -> [Point; 4] {
        let [a, b, c, d] = self.grips();
        [
            Point::new((a.x + b.x) / 2., a.y),
            Point::new(b.x, (b.y + c.y) / 2.),
            Point::new((c.x + d.x) / 2., c.y),
            Point::new(a.x, (a.y + d.y) / 2.),
        ]
    }

    pub(super) fn drawn_edge_centers(self) -> [Point; 4] {
        self.edge_grips()
    }

    fn edge_enabled(self, edge: usize) -> bool {
        if !self.resizable || self.models || self.pieces {
            return false;
        }
        let [a, _, c, _] = self.corners;
        let width = (c.x - a.x).abs();
        let height = (c.y - a.y).abs();
        if edge.is_multiple_of(2) {
            height > 0.001
        } else {
            width > 0.001
        }
    }

    pub fn hit(self, p: Point) -> Option<Handle> {
        if !self.model_view && p.distance(self.rotation_grip()) < 10.0 {
            return Some(Handle::Rotate);
        }
        self.grips()
            .iter()
            .position(|q| self.resizable && (p.x - q.x).abs() < 8.0 && (p.y - q.y).abs() < 8.0)
            .map(Handle::Resize)
            .or_else(|| {
                self.edge_grips()
                    .iter()
                    .enumerate()
                    .find(|(i, q)| {
                        self.edge_enabled(*i) && (p.x - q.x).abs() < 8. && (p.y - q.y).abs() < 8.
                    })
                    .map(|(i, _)| Handle::Edge(i))
            })
    }

    /// During rotation the box and its handle rotate with the preview.
    pub fn draw(self, frame: &mut super::layered::Frame<'_>, rotation: f32) {
        let pivot = self.camera.screen(self.pivot, self.bounds);
        let (s, c) = rotation.to_radians().sin_cos();
        let rotate = |p: Point| {
            Point::new(
                pivot.x + (p.x - pivot.x) * c - (p.y - pivot.y) * s,
                pivot.y + (p.x - pivot.x) * s + (p.y - pivot.y) * c,
            )
        };
        let corners = self.grips().map(rotate);
        let outline = Path::new(|p| {
            p.move_to(corners[0]);
            for corner in &corners[1..] {
                p.line_to(*corner);
            }
            p.close();
        });
        let stroke = Stroke::default().with_width(1.2).with_color(ACCENT);
        frame.stroke(&outline, stroke);
        for p in corners.into_iter().filter(|_| self.resizable) {
            let handle = Path::rectangle(Point::new(p.x - 4.0, p.y - 4.0), Size::new(8.0, 8.0));
            frame.fill(&handle, Color::WHITE);
            frame.stroke(&handle, stroke);
        }
        for (i, p) in self.edge_grips().into_iter().enumerate() {
            if self.edge_enabled(i) {
                let p = rotate(p);
                let handle = Path::rectangle(Point::new(p.x - 3., p.y - 3.), Size::new(6., 6.));
                frame.fill(&handle, Color::WHITE);
                frame.stroke(&handle, stroke);
            }
        }
        if self.model_view {
            return;
        }
        let top = Point::new(
            (corners[0].x + corners[1].x) / 2.0,
            (corners[0].y + corners[1].y) / 2.0,
        );
        let grip = rotate(self.rotation_grip());
        frame.stroke(&Path::line(top, grip), stroke);
        let handle = Path::circle(grip, ROTATION_KNOB_RADIUS_PX);
        frame.fill(&handle, Color::WHITE);
        frame.stroke(&handle, stroke.with_width(1.8));
        frame.fill(&Path::circle(grip, 2.0), ACCENT);
    }
}

/// The live readout beside a rotation-handle drag: the angle being applied
/// (positive is clockwise, as in the numeric Rotate field) and how to change
/// its step. Shift snaps to 15°; the Alt/Option arrow keys turn the selection
/// by 1° or 15° without the mouse.
pub fn rotation_readout(angle: f32) -> [String; 2] {
    let alt = |arrows| crate::app::shortcut_keys(iced::keyboard::Modifiers::ALT, arrows);
    // Adding zero turns a rounded −0 into 0.
    [
        format!("Rotate {}°", angle.round() + 0.),
        format!("Shift: 15° steps · {} 1° · {} 15°", alt("←/→"), alt("↑/↓")),
    ]
}

/// Keep the usual pointer offset when clear, then try its other sides and
/// wider offsets. Every candidate remains inside the canvas.
pub(super) fn rotation_readout_bounds(
    pointer: Point,
    canvas: Size,
    ink: &[Rectangle],
) -> Rectangle {
    let candidate = |x: f32, y: f32| {
        Rectangle::new(
            Point::new(
                x.clamp(4., (canvas.width - 260.).max(4.)) - 4.,
                y.clamp(4., (canvas.height - 42.).max(4.)) - 3.,
            ),
            Size::new(256., 39.),
        )
    };
    let original = candidate(pointer.x + 16., pointer.y + 18.);
    for extra in [0., 32., 64., 112.] {
        for (x, y) in [
            (pointer.x + 16. + extra, pointer.y + 18. + extra),
            (pointer.x + 16. + extra, pointer.y - 42. - extra),
            (pointer.x - 260. - extra, pointer.y + 18. + extra),
            (pointer.x - 260. - extra, pointer.y - 42. - extra),
        ] {
            let rect = candidate(x, y);
            if ink.iter().all(|label| !rect.expand(2.).intersects(label)) {
                return rect;
            }
        }
    }
    original
}

/// The rotation handle's transform, in its preview and commit alike: what is
/// drawn turns about `pivot`, and a molecule shown only in 3D rolls its model
/// instead of turning its hidden drawing.
pub(crate) fn rotate(doc: &mut Document, ids: &[u64], pivot: World, scale: f32, degrees: f32) {
    reshiki::models3d::roll(doc, ids, degrees);
    let drawn = reshiki::models3d::without_hidden(doc, ids);
    // Equipment stops at its scale limits as one, so seats hold.
    let scale = reshiki::equipment::placed::scale_limit(doc, &drawn, scale);
    editing::transform_about(doc, &drawn, pivot, scale, degrees);
}

#[derive(Debug)]
pub(super) struct TransformDrag {
    pub ids: Vec<u64>,
    pub pivot: World,
    pub handle: Handle,
    pub selection: SelectionBox,
    start: World,
    corner: World,
    offset: World,
    moved: bool,
}

impl TransformDrag {
    pub fn new(selection: SelectionBox, handle: Handle, start: World, ids: &[u64]) -> Self {
        let (pivot, corner) = match handle {
            Handle::Rotate => (selection.pivot, start),
            Handle::Resize(i) => (
                selection
                    .corners
                    .get((i % 4 + 2) % 4)
                    .copied()
                    .unwrap_or(selection.pivot),
                selection.corners.get(i).copied().unwrap_or(start),
            ),
            Handle::Edge(i) => (
                selection
                    .edge_points()
                    .get((i % 4 + 2) % 4)
                    .copied()
                    .unwrap_or(selection.pivot),
                selection.edge_points().get(i).copied().unwrap_or(start),
            ),
        };
        Self {
            ids: ids.to_vec(),
            pivot,
            handle,
            selection,
            start,
            corner,
            offset: World::new(start.x - corner.x, start.y - corner.y),
            moved: false,
        }
    }

    pub fn resizes_models(&self) -> bool {
        self.selection.models && matches!(self.handle, Handle::Resize(_))
    }

    pub fn track_pointer(&mut self, end: World, zoom: f32) {
        self.moved |= self.start.distance(end) * zoom >= 1.;
    }

    pub fn is_click(&self, end: World, zoom: f32) -> bool {
        !self.moved && self.start.distance(end) * zoom < 1.
    }

    pub fn values(&self, end: World, snap_angle: bool) -> (f32, f32) {
        match self.handle {
            Handle::Rotate => {
                if end.distance(self.pivot) < 0.001 {
                    return (1.0, 0.0);
                }
                let a = (self.start.y - self.pivot.y).atan2(self.start.x - self.pivot.x);
                let b = (end.y - self.pivot.y).atan2(end.x - self.pivot.x);
                let angle = ((b - a).to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
                (
                    1.0,
                    if snap_angle {
                        (angle / 15.0).round() * 15.0
                    } else {
                        angle
                    },
                )
            }
            Handle::Resize(_) => {
                let x = self.corner.x - self.pivot.x;
                let y = self.corner.y - self.pivot.y;
                let length = x * x + y * y;
                if length < 0.001 {
                    return (1.0, 0.0);
                }
                let factor = ((end.x - self.offset.x - self.pivot.x) * x
                    + (end.y - self.offset.y - self.pivot.y) * y)
                    / length;
                (factor.clamp(0.05, 20.0), 0.0)
            }
            Handle::Edge(i) => {
                let (span, moved) = if i.is_multiple_of(2) {
                    (
                        self.corner.y - self.pivot.y,
                        end.y - self.offset.y - self.pivot.y,
                    )
                } else {
                    (
                        self.corner.x - self.pivot.x,
                        end.x - self.offset.x - self.pivot.x,
                    )
                };
                let factor = if span.abs() < 0.001 { 1. } else { moved / span };
                (factor.clamp(0.05, 20.), 0.)
            }
        }
    }

    pub fn apply(&self, doc: &mut Document, end: World, snap_angle: bool) {
        let (scale, rotation) = self.values(end, snap_angle);
        if let Handle::Edge(i) = self.handle {
            let (x, y) = if i.is_multiple_of(2) {
                (1., scale)
            } else {
                (scale, 1.)
            };
            editing::scale_axes_about(doc, &self.ids, self.pivot, x, y);
        } else if self.resizes_models() {
            reshiki::models3d::resize(doc, &self.ids, self.pivot, scale);
        } else {
            rotate(doc, &self.ids, self.pivot, scale, rotation);
        }
    }

    pub fn into_edit(self, end: World, snap_angle: bool) -> super::Edit {
        let (scale, rotation) = self.values(end, snap_angle);
        if let Handle::Edge(i) = self.handle {
            let (x, y) = if i.is_multiple_of(2) {
                (1., scale)
            } else {
                (scale, 1.)
            };
            super::Edit::ScaleAxes {
                ids: self.ids,
                pivot: self.pivot,
                x,
                y,
            }
        } else if self.resizes_models() {
            super::Edit::ResizeModels {
                ids: self.ids,
                pivot: self.pivot,
                scale,
            }
        } else {
            super::Edit::Transform {
                ids: self.ids,
                pivot: self.pivot,
                scale,
                rotation,
            }
        }
    }
}

#[cfg(test)]
mod tests;
