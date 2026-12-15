//! Editable reaction and electron-flow arrows. Geometry is shared by the editor,
//! hit testing, selection bounds and every figure export.
use crate::{
    document::{Arrow, Point},
    graphics::{GraphicStyle, LinePattern, PathCommand, flattened},
    style::DEFAULT,
};
use serde::{Deserialize, Serialize};

macro_rules! choices {
    ($name:ident { $first:ident => $label:literal $(, $variant:ident => $text:literal)* $(,)? }) => {
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { #[default] $first, $($variant),* }
        impl $name { pub const ALL: &'static [Self] = &[Self::$first, $(Self::$variant),*]; }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self { Self::$first => $label, $(Self::$variant => $text),* })
            }
        }
    }
}
mod arc;
mod body;
mod exchange;
mod nodes;
pub use arc::{MAX_SWEEP, MIN_SWEEP, circle as arc_circle, sweep_through};
pub use body::Body;
pub(crate) use exchange::shape;
pub use exchange::{Lowered, export_notice, lowered, lowered_count, shapes_notice};
pub use nodes::{FIRST_NODE_HANDLE, NodePart, node_handle};
choices!(Head { Full => "Full", None => "None", Left => "Half left", Right => "Half right" });
choices!(HeadShape { Solid => "Solid", Hollow => "Hollow", Open => "Angled" });
choices!(NoGo { None => "None", Cross => "Cross", Hash => "Hash" });
choices!(Preset { Forward => "Forward", Equilibrium => "Equilibrium", Resonance => "Resonance", Retro => "Retrosynthesis", Curved => "Curved / electron pair", Bent => "Bent / elbow", Fishhook => "Single electron", Dipole => "Dipole", NoGo => "No reaction" });
impl Preset {
    pub fn kind(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::Equilibrium => "equilibrium",
            Self::Resonance => "resonance",
            Self::Retro => "retro",
            Self::Curved => "curved",
            Self::Bent => "bent",
            Self::Fishhook => "fishhook",
            Self::Dipole => "dipole",
            Self::NoGo => "no_go",
        }
    }
    pub fn from_kind(kind: &str) -> Self {
        Self::ALL
            .iter()
            .copied()
            .find(|p| p.kind() == kind)
            .unwrap_or_default()
    }
    pub const fn supports_attachments(self) -> bool {
        matches!(self, Self::Curved | Self::Fishhook)
    }
    /// The chemical meaning shown in the palette and searchable Help.
    pub const fn meaning(self) -> &'static str {
        match self {
            Self::Forward => "A net reaction.",
            Self::Equilibrium => "⇌ A reversible reaction or interconversion of tautomers.",
            Self::Resonance => "↔ Contributing structures of one species, not an equilibrium.",
            Self::Retro => {
                "⇒ The target is made from the indicated precursors (Corey's retrosynthetic arrow convention)."
            }
            Self::Curved => "An electron pair moves.",
            Self::Bent => "A reaction arrow with a corner.",
            Self::Fishhook => "One electron moves, including homolysis and radical steps.",
            Self::Dipole => "A bond dipole.",
            Self::NoGo => "The reaction does not take place (ChemDraw convention).",
        }
    }
    /// Why assigning new reaction participants would misrepresent this notation.
    pub const fn reaction_role_refusal(self) -> Option<&'static str> {
        match self {
            Self::Forward | Self::Equilibrium | Self::Bent => None,
            Self::Resonance => Some(
                "Resonance arrows link contributing structures of one species; use a reaction or equilibrium arrow.",
            ),
            Self::Retro => Some(
                "Retrosynthesis arrows point from the target to its precursors, reversing reactants and products; use a reaction arrow.",
            ),
            Self::Curved => Some(
                "Curved arrows show an electron pair moving in a mechanism; use a reaction arrow for roles.",
            ),
            Self::Fishhook => Some(
                "Single electron arrows show one electron moving in a mechanism; use a reaction arrow for roles.",
            ),
            Self::Dipole => {
                Some("Dipole arrows mark a bond dipole; use a reaction arrow for roles.")
            }
            Self::NoGo => Some(
                "No reaction arrows mark a reaction that does not take place; use a reaction arrow for roles.",
            ),
        }
    }
}

/// Editable arrow handles in their visible and pick order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowHandle {
    Start,
    End,
    Bend,
    Departure,
    Arrival,
}
impl ArrowHandle {
    pub const fn index(self) -> usize {
        match self {
            Self::Start => 0,
            Self::End => 1,
            Self::Bend => 2,
            Self::Departure => 3,
            Self::Arrival => 4,
        }
    }
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Start),
            1 => Some(Self::End),
            2 => Some(Self::Bend),
            3 => Some(Self::Departure),
            4 => Some(Self::Arrival),
            _ => None,
        }
    }
    pub const fn is_endpoint(self) -> bool {
        matches!(self, Self::Start | Self::End)
    }
    pub const fn is_direction(self) -> bool {
        matches!(self, Self::Departure | Self::Arrival)
    }
}

/// Up to five visible handles without a heap allocation.
#[derive(Debug, Clone, Copy)]
pub struct ArrowHandles {
    points: [Point; 5],
    len: usize,
}
impl std::ops::Deref for ArrowHandles {
    type Target = [Point];

    fn deref(&self) -> &Self::Target {
        self.points.get(..self.len).unwrap_or(&self.points)
    }
}
impl ArrowHandles {
    pub fn typed(&self) -> impl ExactSizeIterator<Item = (ArrowHandle, Point)> + '_ {
        [
            ArrowHandle::Start,
            ArrowHandle::End,
            ArrowHandle::Bend,
            ArrowHandle::Departure,
            ArrowHandle::Arrival,
        ]
        .into_iter()
        .zip(self.iter().copied())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArrowStyle {
    pub head: Head,
    pub tail: Head,
    pub shape: HeadShape,
    pub color: crate::palette::Color,
    pub width_pt: f32,
    pub pattern: LinePattern,
    pub head_length_pt: f32,
    /// Half-width of a full arrowhead.
    pub head_width_pt: f32,
    pub equilibrium_ratio: f32,
    pub head_notch: f32,
    pub gap_pt: f32,
    pub no_go: NoGo,
    pub dipole: bool,
    /// Block, hollow, chevron or gradient bodies; `gap_pt` is their width.
    #[serde(skip_serializing_if = "Body::is_line")]
    pub body: Body,
}
impl Default for ArrowStyle {
    fn default() -> Self {
        Self {
            width_pt: DEFAULT.line_width_pt,
            ..Self::DEFAULT
        }
    }
}
impl ArrowStyle {
    pub const DEFAULT: Self = Self {
        head: Head::Full,
        tail: Head::None,
        shape: HeadShape::Solid,
        color: crate::palette::Color::Ink,
        width_pt: 0.6,
        pattern: LinePattern::Solid,
        head_length_pt: 6.0,
        head_width_pt: 1.5,
        equilibrium_ratio: 1.0,
        head_notch: 0.125,
        gap_pt: 2.0,
        no_go: NoGo::None,
        dipole: false,
        body: Body::Line,
    };
}
impl ArrowStyle {
    pub fn preset(preset: Preset) -> Self {
        let mut s = Self::default();
        match preset {
            Preset::Equilibrium => {
                s.head = Head::Left;
                s.tail = Head::Left;
            }
            Preset::Resonance => {
                s.tail = Head::Full;
                s.shape = HeadShape::Open;
            }
            Preset::Retro => {
                s.shape = HeadShape::Open;
                s.head_width_pt = 2.4;
                s.gap_pt = 1.4;
            }
            Preset::Fishhook => {
                s.head = Head::Left;
            }
            Preset::Dipole => {
                s.dipole = true;
            }
            Preset::NoGo => s.no_go = NoGo::Cross,
            _ => {}
        }
        s
    }
    /// Side (1 left, -1 right) and drawn width of the barb of a solid half
    /// head, widened so it stays visible beside a thick shaft.
    pub(crate) fn barb(&self, kind: Head) -> Option<(f32, f32)> {
        let side = match kind {
            Head::Left => 1.,
            Head::Right => -1.,
            _ => return None,
        };
        let width = DEFAULT
            .world(self.head_width_pt)
            .max(DEFAULT.world(self.width_pt) * 0.75);
        (self.shape == HeadShape::Solid).then_some((side, width))
    }
    pub fn validate(&self) -> Result<(), String> {
        for (label, n, lo, hi) in [
            ("Arrow line width", self.width_pt, 0.1, 12.),
            ("Arrowhead notch", self.head_notch, 0., 0.9),
            ("Arrowhead length", self.head_length_pt, 0.5, 24.),
            ("Arrowhead half-width", self.head_width_pt, 0.25, 16.),
            ("Arrow separation", self.gap_pt, 0.5, 16.),
            ("Reverse length", self.equilibrium_ratio, 0.2, 5.),
        ] {
            if !n.is_finite() || !(lo..=hi).contains(&n) {
                return Err(format!("{label} must be {lo}–{hi}"));
            }
        }
        Ok(())
    }
}

pub struct ArrowPath {
    pub commands: Vec<PathCommand>,
    pub style: GraphicStyle,
    pub filled: bool,
}
fn unit(a: Point, b: Point) -> Point {
    let d = a.distance(b).max(0.0001);
    Point::new((b.x - a.x) / d, (b.y - a.y) / d)
}

/// Build one Hermite cubic segment on an offset curve, clamping exploding or
/// reversed tangents near curvature singularities so offset shafts and heads
/// never balloon out of bounds.
pub(super) fn hermite_cubic(p0: Point, p1: Point, v0: Point, v1: Point, dt: f32) -> PathCommand {
    let chord = Point::new(p1.x - p0.x, p1.y - p0.y);
    let chord_len = chord.distance(Point::default());
    let handle = |v: Point| {
        let h = Point::new(v.x * dt / 3., v.y * dt / 3.);
        let len = h.distance(Point::default());
        let forward = h.x * chord.x + h.y * chord.y;
        if !len.is_finite() || chord_len < 1e-4 || forward <= 0. || len > chord_len * 0.6 {
            Point::new(chord.x / 3., chord.y / 3.)
        } else {
            h
        }
    };
    let h0 = handle(v0);
    let h1 = handle(v1);
    PathCommand::Cubic(p0.offset(h0.x, h0.y), p1.offset(-h1.x, -h1.y), p1)
}
/// Even-odd point-in-polygon test over closed flattened outlines.
fn inside(p: Point, polygons: &[Vec<Point>]) -> bool {
    let mut odd = false;
    for polygon in polygons {
        let Some(&last) = polygon.last() else {
            continue;
        };
        let mut previous = last;
        for &q in polygon {
            if (q.y > p.y) != (previous.y > p.y)
                && p.x < (previous.x - q.x) * (p.y - q.y) / (previous.y - q.y) + q.x
            {
                odd = !odd;
            }
            previous = q;
        }
    }
    odd
}
fn segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let d = a.distance(b).powi(2);
    let t = if d > 0.00001 {
        ((p.x - a.x) * (b.x - a.x) + (p.y - a.y) * (b.y - a.y)) / d
    } else {
        0.
    };
    p.distance(a.lerp(b, t.clamp(0., 1.)))
}

/// Endpoint controls in matching chord frames: forward at the start, backward
/// at the end, with the same normal on both sides.
struct Bow {
    direction: (f64, f64),
    length: f64,
    vectors: [(f64, f64); 2],
}
impl Bow {
    fn read(arrow: &Arrow) -> Option<Self> {
        let [a, b] = arrow.bezier_controls()?;
        let dx = f64::from(arrow.end.x) - f64::from(arrow.start.x);
        let dy = f64::from(arrow.end.y) - f64::from(arrow.start.y);
        let length = dx.hypot(dy);
        if length <= 1e-9 {
            return None;
        }
        let direction = (dx / length, dy / length);
        let local = |origin: Point, control: Point, sign: f64| {
            let dx = f64::from(control.x) - f64::from(origin.x);
            let dy = f64::from(control.y) - f64::from(origin.y);
            (
                sign * (dx * direction.0 + dy * direction.1),
                dy * direction.0 - dx * direction.1,
            )
        };
        Some(Self {
            direction,
            length,
            vectors: [local(arrow.start, a, 1.), local(arrow.end, b, -1.)],
        })
    }
    fn mismatch(&self) -> f64 {
        let [a, b] = self.vectors;
        (a.0 - b.0).hypot(a.1 - b.1)
    }
    fn store(&self, arrow: &mut Arrow, (x, y): (f64, f64)) -> bool {
        // Leave symmetric legacy geometry untouched, including its encoding.
        if self.mismatch() <= self.length * 1e-6 {
            return false;
        }
        let (ux, uy) = self.direction;
        let point = |origin: Point, sign: f64| {
            Point::new(
                (f64::from(origin.x) + sign * x * ux - y * uy) as f32,
                (f64::from(origin.y) + sign * x * uy + y * ux) as f32,
            )
        };
        let controls = [point(arrow.start, 1.), point(arrow.end, -1.)];
        if arrow.bezier_controls() == Some(controls) {
            return false;
        }
        arrow.cubic = Some(controls);
        arrow.control = None;
        true
    }
}
impl Arrow {
    pub fn new(id: u64, start: Point, end: Point, preset: Preset, style: ArrowStyle) -> Self {
        Self {
            id,
            start_anchor: None,
            end_anchor: None,
            start,
            end,
            kind: preset.kind().into(),
            control: None,
            cubic: None,
            nodes: Vec::new(),
            style: Some(style),
            purpose: Default::default(),
            arc: None,
        }
    }
    /// Returns whether either endpoint has an attachment anchor.
    pub fn is_attached(&self) -> bool {
        self.start_anchor.is_some() || self.end_anchor.is_some()
    }
    pub fn appearance(&self) -> ArrowStyle {
        self.style
            .clone()
            .unwrap_or_else(|| ArrowStyle::preset(Preset::from_kind(&self.kind)))
    }
    pub fn control_point(&self) -> Option<Point> {
        if self.cubic.is_some() {
            return None;
        }
        self.control.or_else(|| {
            matches!(self.kind.as_str(), "curved" | "fishhook" | "bent").then(|| {
                self.start.lerp(self.end, 0.5).offset(
                    -(self.end.y - self.start.y) * 0.5,
                    (self.end.x - self.start.x) * 0.5,
                )
            })
        })
    }
    /// Exact cubic controls, including the degree-elevated legacy quadratic.
    /// Inspecting a legacy arrow never converts its saved geometry.
    pub fn bezier_controls(&self) -> Option<[Point; 2]> {
        if self.kind == "bent" {
            return None;
        }
        self.cubic.or_else(|| {
            self.control_point()
                .map(|c| [self.start.lerp(c, 2. / 3.), self.end.lerp(c, 2. / 3.)])
        })
    }
    pub fn point(&self, t: f32) -> Point {
        if !self.nodes.is_empty() {
            let (segment, t) = self.node_segment_at(t, false);
            return segment.point(t);
        }
        if let Some([a, b]) = self.cubic {
            let ab = a.lerp(b, t);
            let left = self.start.lerp(a, t).lerp(ab, t);
            let right = ab.lerp(b.lerp(self.end, t), t);
            return left.lerp(right, t);
        }
        match self.control_point() {
            Some(c) if self.kind == "bent" => {
                if t <= 0.5 {
                    self.start.lerp(c, t * 2.)
                } else {
                    c.lerp(self.end, (t - 0.5) * 2.)
                }
            }
            Some(c) => self.start.lerp(c, t).lerp(c.lerp(self.end, t), t),
            None => self.start.lerp(self.end, t),
        }
    }
    fn velocity(&self, t: f32) -> Point {
        if !self.nodes.is_empty() {
            let (segment, t) = self.node_segment_at(t, false);
            let v = segment.velocity(t);
            let n = (self.nodes.len() + 1) as f32;
            return Point::new(v.x * n, v.y * n);
        }
        if let Some([a, b]) = self.cubic {
            let u = 1. - t;
            return Point::new(
                3. * (u * u * (a.x - self.start.x)
                    + 2. * u * t * (b.x - a.x)
                    + t * t * (self.end.x - b.x)),
                3. * (u * u * (a.y - self.start.y)
                    + 2. * u * t * (b.y - a.y)
                    + t * t * (self.end.y - b.y)),
            );
        }
        if let Some(c) = self.control_point() {
            if self.kind == "bent" {
                let (a, b) = if t < 0.5 {
                    (self.start, c)
                } else {
                    (c, self.end)
                };
                return Point::new(2. * (b.x - a.x), 2. * (b.y - a.y));
            }
            Point::new(
                2. * ((1. - t) * (c.x - self.start.x) + t * (self.end.x - c.x)),
                2. * ((1. - t) * (c.y - self.start.y) + t * (self.end.y - c.y)),
            )
        } else {
            Point::new(self.end.x - self.start.x, self.end.y - self.start.y)
        }
    }
    fn offset_point(&self, t: f32, offset: f32) -> Point {
        if !self.nodes.is_empty() {
            let (segment, t) = self.node_segment_at(t, false);
            return segment.offset_point(t, offset);
        }
        let v = self.velocity(t);
        let speed = v.distance(Point::default());
        let direction = if speed > 0.0001 {
            Point::new(v.x / speed, v.y / speed)
        } else if self.cubic.is_some() {
            self.shaft_tangent(t, false)
        } else {
            unit(self.start, self.end)
        };
        self.point(t)
            .offset(-direction.y * offset, direction.x * offset)
    }
    fn offset_velocity(&self, t: f32, offset: f32) -> Point {
        if !self.nodes.is_empty() {
            let (segment, t) = self.node_segment_at(t, false);
            let v = segment.offset_velocity(t, offset);
            let n = (self.nodes.len() + 1) as f32;
            return Point::new(v.x * n, v.y * n);
        }
        let v = self.velocity(t);
        if self.cubic.is_some() && v.distance(Point::default()) < 0.0001 {
            if offset == 0. {
                return v;
            }
            // Use the limiting offset tangent at a collapsed cubic control.
            // Dividing the normal derivative by a vanishing speed produces
            // enormous control points despite the visible curve being smooth.
            let from = (t - 0.0005).max(0.);
            let to = (t + 0.0005).min(1.);
            let a = self.offset_point(from, offset);
            let b = self.offset_point(to, offset);
            return Point::new((b.x - a.x) / (to - from), (b.y - a.y) / (to - from));
        }
        let speed = v.distance(Point::default()).max(0.0001);
        let a = if let Some([a, b]) = self.cubic {
            Point::new(
                6. * ((1. - t) * (b.x - 2. * a.x + self.start.x)
                    + t * (self.end.x - 2. * b.x + a.x)),
                6. * ((1. - t) * (b.y - 2. * a.y + self.start.y)
                    + t * (self.end.y - 2. * b.y + a.y)),
            )
        } else if let Some(c) = self.control_point() {
            Point::new(
                2. * (self.end.x - 2. * c.x + self.start.x),
                2. * (self.end.y - 2. * c.y + self.start.y),
            )
        } else {
            return v;
        };
        let projection = (v.x * a.x + v.y * a.y) / (speed * speed);
        v.offset(
            offset * (-a.y + v.y * projection) / speed,
            offset * (a.x - v.x * projection) / speed,
        )
    }
    pub fn handles(&self) -> ArrowHandles {
        let bend = self.point(0.5);
        let (points, len) = match self.bezier_controls().filter(|_| self.arc.is_none()) {
            Some([departure, arrival]) => ([self.start, self.end, bend, departure, arrival], 5),
            None => (
                [
                    self.start,
                    self.end,
                    bend,
                    Point::default(),
                    Point::default(),
                ],
                3,
            ),
        };
        ArrowHandles { points, len }
    }
    /// Select the nearest visible handle when short tangent stems overlap.
    pub fn handle_at(&self, p: Point, radius: f32) -> Option<usize> {
        self.handles()
            .typed()
            .filter(|(handle, _)| *handle != ArrowHandle::Bend || self.has_bend_handle())
            .map(|(handle, point)| (handle.index(), point.distance(p)))
            .chain(
                self.node_handles()
                    .into_iter()
                    .map(|(index, point, _)| (index, point.distance(p))),
            )
            .filter(|(_, distance)| *distance < radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }
    pub fn edit_handle(&mut self, index: usize, p: Point) {
        if !p.is_finite() {
            return;
        }
        if node_handle(index).is_some() {
            self.edit_node_handle(index, p, false);
            return;
        }
        let control = self.control_point();
        match ArrowHandle::from_index(index) {
            Some(ArrowHandle::Start | ArrowHandle::End) if self.arc.is_some() => {
                let (start, end) = if index == ArrowHandle::Start.index() {
                    (p, self.end)
                } else {
                    (self.start, p)
                };
                // An end dropped on the other end has no circle; stay put.
                if self.arc.and_then(|s| arc::circle(start, end, s)).is_some() {
                    (self.start, self.end) = (start, end);
                    self.fit_arc();
                }
            }
            Some(ArrowHandle::Bend) if self.arc.is_some() => {
                if let Some(sweep) = arc::sweep_through(self.start, p, self.end) {
                    self.arc = Some(sweep);
                    self.fit_arc();
                }
            }
            Some(ArrowHandle::Start) => {
                self.start_anchor = None;
                if let Some([a, _]) = self.cubic.as_mut() {
                    *a = a.offset(p.x - self.start.x, p.y - self.start.y);
                }
                self.start = p;
                self.control = control;
            }
            Some(ArrowHandle::End) => {
                self.end_anchor = None;
                if let Some([_, b]) = self.cubic.as_mut() {
                    *b = b.offset(p.x - self.end.x, p.y - self.end.y);
                }
                self.end = p;
                self.control = control;
            }
            Some(ArrowHandle::Bend) => {
                if !self.has_bend_handle() {
                    return;
                }
                if let Some([a, b]) = self.cubic {
                    let middle = self.point(0.5);
                    let dx = (p.x - middle.x) * 4. / 3.;
                    let dy = (p.y - middle.y) * 4. / 3.;
                    self.cubic = Some([a.offset(dx, dy), b.offset(dx, dy)]);
                    return;
                }
                let mid = self.start.lerp(self.end, 0.5);
                self.control = Some(if self.kind == "bent" {
                    p
                } else {
                    Point::new(2. * p.x - mid.x, 2. * p.y - mid.y)
                });
            }
            Some(handle @ (ArrowHandle::Departure | ArrowHandle::Arrival)) => {
                if let Some([a, b]) = self.bezier_controls() {
                    self.cubic = Some(if handle == ArrowHandle::Departure {
                        [p, b]
                    } else {
                        [a, p]
                    });
                    self.control = None;
                }
            }
            None => {}
        }
    }
    pub fn map_points(&mut self, mut f: impl FnMut(Point) -> Point) {
        // An arc stays circular: refit it through its mapped ends and middle.
        let middle = self.arc.map(|_| f(self.point(0.5)));
        // Materialize the legacy default bend before reflecting or transforming it.
        self.control = self.control_point().map(&mut f);
        self.cubic = self.cubic.map(|[a, b]| [f(a), f(b)]);
        for node in &mut self.nodes {
            node.point = f(node.point);
            node.controls = node.controls.map(&mut f);
        }
        self.start = f(self.start);
        self.end = f(self.end);
        if let Some(middle) = middle {
            self.arc = arc::sweep_through(self.start, middle, self.end).or(self.arc);
            self.fit_arc();
        }
    }
    pub fn reverse(&mut self) {
        self.control = self.control_point();
        self.cubic = self.cubic.map(|[a, b]| [b, a]);
        self.nodes.reverse();
        for node in &mut self.nodes {
            node.controls.swap(0, 1);
        }
        std::mem::swap(&mut self.start, &mut self.end);
        std::mem::swap(&mut self.start_anchor, &mut self.end_anchor);
        self.arc = self.arc.map(|sweep| -sweep);
    }
    /// Apply an arrow tool, or cycle its direction/half-head on another click.
    /// Returns whether the reaction direction was reversed.
    pub fn apply_tool(&mut self, preset: Preset, style: &ArrowStyle) -> bool {
        if self.kind == preset.kind() && self.appearance() == *style {
            if self.kind != "equilibrium" && matches!(style.head, Head::Left | Head::Right) {
                let mut next = style.clone();
                next.head = if style.head == Head::Left {
                    Head::Right
                } else {
                    Head::Left
                };
                self.style = Some(next);
                return false;
            }
            self.reverse();
            return true;
        }
        self.set_preset(preset, style);
        false
    }
    /// Set an arrow preset and style without cycling its direction or half-head.
    pub fn set_preset(&mut self, preset: Preset, style: &ArrowStyle) {
        if self.kind != preset.kind()
            && !(matches!(self.kind.as_str(), "curved" | "fishhook")
                && preset.supports_attachments())
        {
            self.control = None;
            self.cubic = None;
            self.nodes.clear();
        }
        self.kind = preset.kind().into();
        self.style = Some(style.clone());
        // An arc keeps its sweep through a change of meaning; an elbow cannot.
        if self.kind == "bent" {
            self.arc = None;
        }
        self.fit_arc();
    }
    pub fn straighten(&mut self) {
        self.arc = None;
        self.nodes.clear();
        if self.is_attached() {
            self.cubic = Some([
                self.start.lerp(self.end, 1. / 3.),
                self.start.lerp(self.end, 2. / 3.),
            ]);
            self.control = None;
            return;
        }
        self.cubic = None;
        self.control = Some(self.start.lerp(self.end, 0.5));
    }
    pub fn flip_bend(&mut self) {
        if let Some(sweep) = self.arc {
            self.arc = Some(-sweep);
            self.fit_arc();
            return;
        }
        let start = self.start;
        let u = unit(start, self.end);
        let reflect = |c: Point| {
            let d = (c.x - start.x) * u.x + (c.y - start.y) * u.y;
            let projection = start.offset(u.x * d, u.y * d);
            Point::new(2. * projection.x - c.x, 2. * projection.y - c.y)
        };
        if let Some([a, b]) = self.cubic {
            self.cubic = Some([reflect(a), reflect(b)]);
            for node in &mut self.nodes {
                node.point = reflect(node.point);
                node.controls = node.controls.map(reflect);
            }
            return;
        }
        if let Some(c) = self.control_point() {
            self.control = Some(reflect(c));
        }
    }
    /// Even out a bow's tangent angles and lengths when its directions differ
    /// by less than 20 degrees. More deliberate shapes are left untouched.
    pub fn smooth_bow(&mut self) -> Result<bool, String> {
        if self.arc.is_some() {
            return Ok(false);
        }
        if !self.nodes.is_empty() {
            return self.smooth_nodes();
        }
        let Some(bow) = Bow::read(self) else {
            return Ok(false);
        };
        let [a, b] = bow.vectors;
        if a.1 * b.1 < 0. {
            return Ok(false);
        }
        let (a_angle, b_angle) = (a.1.atan2(a.0), b.1.atan2(b.0));
        if (a_angle - b_angle).abs() >= 20_f64.to_radians() {
            return Ok(false);
        }
        let angle = (a_angle + b_angle) * 0.5;
        let length = (a.0.hypot(a.1) + b.0.hypot(b.1)) * 0.5;
        Ok(bow.store(self, (length * angle.cos(), length * angle.sin())))
    }
    /// Mirror a modestly lopsided bow across the endpoints' perpendicular
    /// bisector, preserving both endpoints and their attachments.
    pub fn symmetrise(&mut self) -> Result<bool, String> {
        if self.arc.is_some() {
            return Ok(false);
        }
        if !self.nodes.is_empty() {
            return self.symmetrise_nodes();
        }
        let Some(bow) = Bow::read(self) else {
            return Ok(false);
        };
        let [a, b] = bow.vectors;
        // Ignore opposite-side noise below 1% of the chord. Limit each
        // control's adjustment to 10% of the chord so cleanup keeps the shape.
        let side_tolerance = bow.length * 0.01;
        if (a.1 * b.1 < 0. && a.1.abs().min(b.1.abs()) > side_tolerance)
            || bow.mismatch() > bow.length * 0.2
        {
            return Err("Not symmetric enough: arrow bow is too asymmetric".into());
        }
        Ok(bow.store(self, ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)))
    }
    pub fn validate(&self) -> Result<(), String> {
        if !Preset::ALL.iter().any(|p| p.kind() == self.kind) {
            return Err("Unsupported arrow style".into());
        }
        if self.cubic.is_some() && (self.control.is_some() || self.kind == "bent") {
            return Err(
                "Cubic arrow controls cannot be combined with a quadratic or elbow bend".into(),
            );
        }
        if !self.nodes.is_empty()
            && (self.cubic.is_none() || self.control.is_some() || self.kind == "bent")
        {
            return Err(
                "Arrow nodes require cubic controls without a quadratic or elbow bend".into(),
            );
        }
        if [Some(self.start), Some(self.end), self.control]
            .into_iter()
            .flatten()
            .chain(self.cubic.into_iter().flatten())
            .chain(
                self.nodes
                    .iter()
                    .flat_map(|node| [node.point, node.controls[0], node.controls[1]]),
            )
            .any(|p| !p.is_finite())
        {
            return Err("Non-finite arrow position".into());
        }
        if let Some(sweep) = self.arc
            && (!sweep.is_finite()
                || !(MIN_SWEEP..=MAX_SWEEP).contains(&sweep.abs())
                || self.kind == "bent"
                || self.is_attached()
                || self.cubic.is_none())
        {
            return Err("Arc arrows need a 1–359° sweep, free ends and no elbow".into());
        }
        self.appearance().validate()
    }
    pub fn paths(&self) -> Vec<ArrowPath> {
        let s = self.appearance();
        let mut result = Vec::new();
        let u = unit(self.start, self.end);
        let n = Point::new(-u.y, u.x);
        let gap = DEFAULT.world(s.gap_pt) * 0.5;
        let stroke = GraphicStyle {
            flat_caps: false,
            stroke: s.color,
            fill: None,
            width_pt: s.width_pt,
            pattern: s.pattern,
            effects: Default::default(),
            corner_pt: None,
        };
        let body = self.drawn_body();
        let mut path = |mut commands: Vec<PathCommand>, filled: bool, head: bool| {
            let mut style = stroke.clone();
            if head {
                style.pattern = LinePattern::Solid;
            } else if s.pattern == LinePattern::Wavy && !filled && body.is_line() {
                let radius = crate::graphics::wave_radius(s.width_pt);
                // Run straight under each head and a little beyond it.
                let lead = DEFAULT.world(s.head_length_pt) + radius;
                commands = crate::graphics::wavy(
                    &commands,
                    radius,
                    [s.tail, s.head].map(|h| if h == Head::None { 0. } else { lead }),
                );
            }
            if filled {
                style.fill = Some(s.color);
                style.width_pt = 0.;
                // A gradient body runs from the paper at the tail into the
                // arrow's color at the head, as gradient shapes fill.
                if body == Body::Gradient {
                    style.effects.gradient = Some(crate::graphics::Gradient {
                        from: crate::graphics::Gradient::PAPER,
                        kind: crate::graphics::GradientKind::Linear {
                            angle: along(&commands, u),
                        },
                    });
                }
            }
            result.push(ArrowPath {
                commands,
                style,
                filled,
            });
        };
        match body {
            Body::Line => self.shafts(&s, n, gap, &mut path),
            Body::Chevron => {
                for chevron in self.chevrons(&s) {
                    path(chevron, true, true);
                }
            }
            _ => match self.block_outline(&s) {
                Some(outline) => path(outline, body != Body::Hollow, false),
                None => self.shafts(&s, n, gap, &mut path),
            },
        }
        if s.dipole {
            self.dipole_mark(&s, &mut path);
        }
        if s.no_go != NoGo::None {
            self.no_go_mark(&s, &mut path);
        }
        result
    }
    /// The arriving electron-flow head, using the drawn shaft's geometry.
    /// Attachment clearance must inspect this shape after moving both the end
    /// and its neighboring control, rather than reconstructing a tangent head.
    pub(crate) fn arrival_head_path(&self) -> Option<ArrowPath> {
        let s = self.appearance();
        if s.head == Head::None {
            return None;
        }
        let u = unit(self.start, self.end);
        let n = Point::new(-u.y, u.x);
        let commands = if let Some((commands, _)) = self.filled_head(&s, n, 0., 1., 0., s.head) {
            commands
        } else {
            let mut commands = Vec::new();
            self.head_path(
                &s,
                self.end,
                self.shaft_tangent(1., false),
                s.head,
                &mut |p, _, _| {
                    commands = p;
                },
            );
            commands
        };
        let filled = s.shape == HeadShape::Solid;
        Some(ArrowPath {
            commands,
            style: GraphicStyle {
                flat_caps: false,
                stroke: s.color,
                fill: filled.then_some(s.color),
                width_pt: if filled { 0. } else { s.width_pt },
                pattern: LinePattern::Solid,
                effects: Default::default(),
                corner_pt: None,
            },
            filled,
        })
    }
    fn head_path(
        &self,
        s: &ArrowStyle,
        tip: Point,
        direction: Point,
        kind: Head,
        path: &mut dyn FnMut(Vec<PathCommand>, bool, bool),
    ) {
        use PathCommand::{Close, Line, Move};
        if kind == Head::None {
            return;
        }
        let length = DEFAULT
            .world(s.head_length_pt)
            .min(if self.nodes.is_empty() {
                self.start.distance(self.end) * 0.4
            } else {
                self.node_span() * 0.4
            });
        let width = DEFAULT.world(s.head_width_pt);
        let base = tip.offset(-direction.x * length, -direction.y * length);
        let left = base.offset(direction.y * width, -direction.x * width);
        let right = base.offset(-direction.y * width, direction.x * width);
        let center = tip.offset(
            -direction.x * length * (1. - s.head_notch),
            -direction.y * length * (1. - s.head_notch),
        );
        let mut pts = vec![Move(tip)];
        match kind {
            Head::Full => {
                pts.extend([Line(left), Line(center), Line(right)]);
            }
            Head::Left => {
                pts.extend([Line(left), Line(center)]);
            }
            Head::Right => {
                pts.extend([Line(right), Line(center)]);
            }
            Head::None => {}
        }
        if s.shape == HeadShape::Open {
            pts = match kind {
                Head::Full => vec![Move(left), Line(tip), Line(right)],
                Head::Left => vec![Move(left), Line(tip)],
                _ => vec![Move(right), Line(tip)],
            };
        } else {
            pts.push(Close);
        }
        path(pts, s.shape == HeadShape::Solid, true);
    }
    // A trimmed cubic exactly reproduces either the cubic or legacy quadratic.
    fn shaft_body(&self, n: Point, from: f32, to: f32, offset: f32) -> Vec<PathCommand> {
        if !self.nodes.is_empty() {
            return self.node_shaft_body(from, to, offset);
        }
        use PathCommand::{Cubic, Line, Move};
        let shift = |p: Point| p.offset(n.x * offset, n.y * offset);
        let start = self.point(from);
        let end = self.point(to);
        if self.control_point().is_some() || self.cubic.is_some() {
            if let Some(c) = self.control_point().filter(|_| self.kind == "bent") {
                let mut commands = vec![Move(shift(start))];
                if from.min(to) < 0.5 && from.max(to) > 0.5 {
                    commands.push(Line(shift(c)));
                }
                commands.push(Line(shift(end)));
                return commands;
            }
            if offset != 0. {
                // A curve's parallel follows its local normal. Hermite cubic
                // segments retain smooth tangents and a constant shaft gap.
                let steps = 16;
                let dt = (to - from) / steps as f32;
                let mut commands = vec![Move(self.offset_point(from, offset))];
                for i in 0..steps {
                    let t0 = from + i as f32 * dt;
                    let t1 = from + (i + 1) as f32 * dt;
                    let p0 = self.offset_point(t0, offset);
                    let p1 = self.offset_point(t1, offset);
                    let v0 = self.offset_velocity(t0, offset);
                    let v1 = self.offset_velocity(t1, offset);
                    commands.push(hermite_cubic(p0, p1, v0, v1, dt));
                }
                return commands;
            }
            let a = self.velocity(from);
            let b = self.velocity(to);
            let dt = (to - from) / 3.;
            vec![
                Move(shift(start)),
                Cubic(
                    shift(start.offset(a.x * dt, a.y * dt)),
                    shift(end.offset(-b.x * dt, -b.y * dt)),
                    shift(end),
                ),
            ]
        } else {
            vec![Move(shift(start)), Line(shift(end))]
        }
    }
    fn shaft_tangent(&self, t: f32, reverse: bool) -> Point {
        if !self.nodes.is_empty() {
            let (segment, t) = self.node_segment_at(t, !reverse);
            let direction = segment.tangent(t);
            return if reverse {
                Point::new(-direction.x, -direction.y)
            } else {
                direction
            };
        }
        if let Some([a, b]) = self.cubic {
            let velocity = self.velocity(t);
            let mut direction = unit(Point::default(), velocity);
            if velocity.distance(Point::default()) < 0.0001 {
                direction = if t == 0. {
                    unit(self.start, if b == self.start { self.end } else { b })
                } else if t == 1. {
                    unit(if a == self.end { self.start } else { a }, self.end)
                } else {
                    unit(
                        self.point((t - 0.001).max(0.)),
                        self.point((t + 0.001).min(1.)),
                    )
                };
            }
            return if reverse {
                Point::new(-direction.x, -direction.y)
            } else {
                direction
            };
        }
        let c = self
            .control_point()
            .unwrap_or_else(|| self.start.lerp(self.end, 0.5));
        let d = if self.kind == "bent" {
            if t < 0.5 {
                unit(self.start, c)
            } else {
                unit(c, self.end)
            }
        } else {
            unit(self.start.lerp(c, t), c.lerp(self.end, t))
        };
        if reverse { Point::new(-d.x, -d.y) } else { d }
    }
    /// Walk from a cubic tip by a drawing-space distance. Endpoint derivatives
    /// can vanish when a tangent handle is placed directly on its endpoint.
    fn cubic_inset(&self, at: f32, toward: f32, length: f32, limit: f32, offset: f32) -> f32 {
        if !self.nodes.is_empty() {
            let steps = 64 * (self.nodes.len() + 1);
            let points: Vec<_> = (0..=steps)
                .map(|i| {
                    let t = at + (toward - at) * i as f32 / steps as f32;
                    self.offset_point_side(t, offset, toward < at)
                })
                .collect();
            let steps_between = || points.iter().zip(points.iter().skip(1));
            let total: f32 = steps_between().map(|(a, b)| a.distance(*b)).sum();
            // Equal parameter spans can have very different physical lengths.
            let mut remaining = length.min(limit * total);
            for (i, (a, b)) in steps_between().enumerate() {
                let step = a.distance(*b);
                if step >= remaining && step > 0. {
                    return at + (toward - at) * (i as f32 + remaining / step) / steps as f32;
                }
                remaining -= step;
            }
            return toward;
        }
        let end = at + (toward - at) * limit;
        let steps = 32;
        let mut previous = self.offset_point(at, offset);
        let mut distance = 0.;
        for i in 1..=steps {
            let t = at + (end - at) * i as f32 / steps as f32;
            let point = self.offset_point(t, offset);
            let step = previous.distance(point);
            if distance + step >= length && step > 0. {
                let fraction = (length - distance) / step;
                return t - (end - at) / steps as f32 * (1. - fraction);
            }
            distance += step;
            previous = point;
        }
        end
    }
    /// First crossing of a circle centered on the tip, walking into the curve.
    /// A radial distance puts a straight head's notch on the curved shaft;
    /// walking that distance along the curve would leave the notch beside it.
    fn cubic_radial_inset(&self, at: f32, toward: f32, length: f32, offset: f32) -> f32 {
        let tip = self.offset_point_side(at, offset, toward < at);
        let mut near = at;
        let steps = 64 * (self.nodes.len() + 1);
        for i in 1..=steps {
            let mut far = at + (toward - at) * i as f32 / steps as f32;
            if tip.distance(self.offset_point_side(far, offset, toward < at)) >= length {
                for _ in 0..20 {
                    let mid = (near + far) * 0.5;
                    if tip.distance(self.offset_point_side(mid, offset, toward < at)) < length {
                        near = mid;
                    } else {
                        far = mid;
                    }
                }
                return (near + far) * 0.5;
            }
            near = far;
        }
        toward
    }
    fn filled_head(
        &self,
        s: &ArrowStyle,
        n: Point,
        from: f32,
        to: f32,
        offset: f32,
        kind: Head,
    ) -> Option<(Vec<PathCommand>, f32)> {
        if let Some(head) = self.half_head(s, n, from, to, offset, kind) {
            return Some(head);
        }
        if self.cubic.is_none() || s.shape != HeadShape::Solid || kind != Head::Full {
            return None;
        }
        let length = DEFAULT
            .world(s.head_length_pt)
            .min(if self.nodes.is_empty() {
                self.start.distance(self.end) * 0.4
            } else {
                self.node_span() * 0.4
            });
        let neck = self.cubic_radial_inset(to, from, length * (1. - s.head_notch), offset);
        let tip = self.offset_point_side(to, offset, to > from);
        let direction = unit(self.offset_point_side(neck, offset, to > from), tip);
        let mut commands = Vec::new();
        self.head_path(s, tip, direction, kind, &mut |p, _, _| commands = p);
        let radius = DEFAULT.world(s.width_pt) * 0.5;
        // The notch is concave, so ending the round-capped shaft there would
        // expose its cap. Overlap enough to cover the cap and terminal edges.
        let shaft_end = self.cubic_inset(neck, to, radius * 2.5, 0.5, offset);
        Some((commands, shaft_end))
    }
    fn half_head(
        &self,
        s: &ArrowStyle,
        n: Point,
        from: f32,
        to: f32,
        offset: f32,
        kind: Head,
    ) -> Option<(Vec<PathCommand>, f32)> {
        use PathCommand::{Close, Line, Move};
        let (side, width) = s.barb(kind)?;
        let sign = (to - from).signum();
        let span = (to - from).abs();
        let radius = DEFAULT.world(s.width_pt) * 0.5;
        let length = DEFAULT
            .world(s.head_length_pt)
            .min(if self.nodes.is_empty() {
                self.point(from).distance(self.point(to)) * 0.4
            } else {
                self.node_span() * 0.4
            });
        let curved =
            self.cubic.is_some() || (self.control_point().is_some() && self.kind != "bent");
        let speed = self
            .offset_velocity(to, offset)
            .distance(Point::default())
            .max(0.0001);
        let neck = if curved {
            self.cubic_radial_inset(to, from, length * (1. - s.head_notch), offset)
        } else {
            to - sign * (length * (1. - s.head_notch) / speed).min(span * 0.4)
        };
        let tip_center = self.offset_point_side(to, offset, to > from);
        let neck_center = self.offset_point_side(neck, offset, to > from);
        let chord = neck_center.distance(tip_center);
        let direction = if curved && chord > 0.0001 {
            unit(neck_center, tip_center)
        } else {
            self.shaft_tangent(to, sign < 0.)
        };
        let barbed = Point::new(direction.y * side, -direction.x * side);
        let inner = offset + side * sign * radius;
        let outer = offset - side * sign * radius;
        let follow_curve = curved
            && self.half_head_curve_is_gentle(
                neck,
                to,
                offset,
                inner,
                neck_center,
                chord,
                direction,
                barbed,
                length,
                radius,
            );
        // Continue the shaft's unbarbed edge all the way to the tip. Closing
        // a triangle on the shaft centerline leaves its round cap exposed.
        // On sharply bent or hooked curves, keep the half-head rigid in its
        // chord frame so the unbarbed edge never balloons, folds, or twists.
        let (tip, neck_outer, neck_inner) = if follow_curve || !curved {
            (
                self.offset_point_side(to, inner, to > from),
                self.offset_point_side(neck, outer, to > from),
                self.offset_point_side(neck, inner, to > from),
            )
        } else {
            (
                tip_center.offset(-barbed.x * radius, -barbed.y * radius),
                neck_center.offset(barbed.x * radius, barbed.y * radius),
                neck_center.offset(-barbed.x * radius, -barbed.y * radius),
            )
        };
        let wing = tip.offset(
            -direction.x * length + barbed.x * (width + radius),
            -direction.y * length + barbed.y * (width + radius),
        );
        let mut commands = vec![Move(tip), Line(wing), Line(neck_outer), Line(neck_inner)];
        if follow_curve {
            commands.extend(self.shaft_body(n, neck, to, inner).into_iter().skip(1));
        } else {
            commands.push(Line(tip));
        }
        commands.push(Close);
        // Overlap the shortened shaft's cap inside the filled neck when the
        // head follows the curve cleanly; otherwise stop at the rigid neck
        // center so the round shaft cap forms a clean miterless join.
        let shaft_end = if !curved {
            let overlap = (radius * 1.25 / speed).min((to - neck).abs() * 0.25);
            neck + sign * overlap
        } else if follow_curve {
            self.cubic_inset(neck, to, radius * 1.25, 0.25, offset)
        } else {
            neck
        };
        Some((commands, shaft_end))
    }
    #[allow(clippy::too_many_arguments)]
    fn half_head_curve_is_gentle(
        &self,
        neck: f32,
        to: f32,
        offset: f32,
        inner: f32,
        neck_center: Point,
        chord: f32,
        direction: Point,
        barbed: Point,
        length: f32,
        radius: f32,
    ) -> bool {
        if chord < 0.0001 {
            return false;
        }
        let reverse = to < neck;
        let aligned = |t: f32| {
            let tan = self.shaft_tangent(t, reverse);
            tan.x * direction.x + tan.y * direction.y
        };
        if aligned(neck) < 0.88 || aligned(to) < 0.88 {
            return false;
        }
        let max_perp = (length * 0.12).max(radius);
        let mut prev_u = f32::NEG_INFINITY;
        let mut prev_inner_u = f32::NEG_INFINITY;
        let steps = 16;
        for i in 0..=steps {
            let t = neck + (to - neck) * i as f32 / steps as f32;
            if aligned(t) < 0.85 {
                return false;
            }
            let center = self.offset_point_side(t, offset, !reverse);
            let du =
                (center.x - neck_center.x) * direction.x + (center.y - neck_center.y) * direction.y;
            let dv = (center.x - neck_center.x) * barbed.x + (center.y - neck_center.y) * barbed.y;
            if du < prev_u - 1e-3 || du < -0.05 * chord || du > 1.05 * chord || dv.abs() > max_perp
            {
                return false;
            }
            prev_u = du;
            let edge = self.offset_point_side(t, inner, !reverse);
            let eu =
                (edge.x - neck_center.x) * direction.x + (edge.y - neck_center.y) * direction.y;
            let ev = (edge.x - neck_center.x) * barbed.x + (edge.y - neck_center.y) * barbed.y;
            if eu < prev_inner_u - 1e-3
                || eu < -radius - 0.05 * chord
                || eu > chord + radius + 0.05 * chord
                || (ev + radius).abs() > max_perp
            {
                return false;
            }
            prev_inner_u = eu;
        }
        true
    }
    fn head_trim(&self, s: &ArrowStyle, kind: Head, at: f32, toward: f32) -> f32 {
        if kind == Head::None || s.shape == HeadShape::Open {
            return 0.;
        }
        let length = DEFAULT
            .world(s.head_length_pt)
            .min(if self.nodes.is_empty() {
                self.start.distance(self.end) * 0.4
            } else {
                self.node_span() * 0.4
            });
        let inset = if s.shape == HeadShape::Hollow && kind == Head::Full {
            length * (1. - s.head_notch)
        } else {
            (DEFAULT.world(s.width_pt) * 0.5 * (s.head_length_pt / s.head_width_pt + 1.))
                .min(length * 0.7)
        };
        if self.cubic.is_some() {
            (self.cubic_inset(at, toward, inset, 0.35, 0.) - at).abs()
        } else {
            (inset / self.velocity(at).distance(Point::default()).max(0.0001))
                .min((toward - at).abs() * 0.35)
        }
    }
    fn shafts(
        &self,
        s: &ArrowStyle,
        n: Point,
        gap: f32,
        path: &mut impl FnMut(Vec<PathCommand>, bool, bool),
    ) {
        let mut shaft = |from: f32, to: f32, offset: f32, head_kind: Head, tail_kind: Head| {
            let sign = (to - from).signum();
            let end_head = self.filled_head(s, n, from, to, offset, head_kind);
            let start_head = self.filled_head(s, n, to, from, offset, tail_kind);
            let start = start_head
                .as_ref()
                .map(|(_, at)| *at)
                .unwrap_or_else(|| from + sign * self.head_trim(s, tail_kind, from, to));
            let end = end_head
                .as_ref()
                .map(|(_, at)| *at)
                .unwrap_or_else(|| to - sign * self.head_trim(s, head_kind, to, from));
            path(self.shaft_body(n, start, end, offset), false, false);
            if let Some((commands, _)) = end_head {
                path(commands, true, true);
            } else {
                self.head_path(
                    s,
                    self.offset_point_side(to, offset, to > from),
                    self.shaft_tangent(to, sign < 0.),
                    head_kind,
                    &mut *path,
                );
            }
            if let Some((commands, _)) = start_head {
                path(commands, true, true);
            } else {
                self.head_path(
                    s,
                    self.offset_point_side(from, offset, from > to),
                    self.shaft_tangent(from, sign > 0.),
                    tail_kind,
                    &mut *path,
                );
            }
        };
        if self.kind == "equilibrium" {
            // The longer arrow runs the full length, the shorter one centered.
            let forward = (1. - (1. / s.equilibrium_ratio).min(1.)) / 2.;
            shaft(
                self.length_parameter(forward),
                self.length_parameter(1. - forward),
                -gap,
                s.head,
                Head::None,
            );
            let inset = (1. - s.equilibrium_ratio.min(1.)) / 2.;
            shaft(
                self.length_parameter(1. - inset),
                self.length_parameter(inset),
                gap,
                s.tail,
                Head::None,
            );
        } else if self.kind == "retro" {
            // Keep the double shaft inside the angled arrowhead.
            let length = if self.nodes.is_empty() {
                self.start.distance(self.end)
            } else {
                self.node_span()
            }
            .max(0.001);
            let head_length = DEFAULT.world(s.head_length_pt).min(length * 0.4);
            let head_width = DEFAULT.world(s.head_width_pt).max(0.001);
            if self.nodes.is_empty() {
                let inset = (head_length * gap / head_width / length).min(0.4);
                path(self.shaft_body(n, 0., 1. - inset, -gap), false, false);
                path(self.shaft_body(n, 0., 1. - inset, gap), false, false);
            } else {
                let to = self.cubic_inset(1., 0., head_length * gap / head_width, 0.4, 0.);
                path(self.shaft_body(n, 0., to, -gap), false, false);
                path(self.shaft_body(n, 0., to, gap), false, false);
            }
            self.head_path(
                s,
                self.end,
                self.shaft_tangent(1., false),
                s.head,
                &mut *path,
            );
            self.head_path(
                s,
                self.start,
                self.shaft_tangent(0., true),
                s.tail,
                &mut *path,
            );
        } else {
            shaft(0., 1., 0., s.head, s.tail);
        }
    }
    fn dipole_mark(&self, s: &ArrowStyle, path: &mut impl FnMut(Vec<PathCommand>, bool, bool)) {
        use PathCommand::{Line, Move};
        let p = self.point(0.);
        let d = self.shaft_tangent(0., false);
        let w = DEFAULT.world(s.head_width_pt);
        path(
            vec![
                Move(p.offset(-d.y * w, d.x * w)),
                Line(p.offset(d.y * w, -d.x * w)),
            ],
            false,
            true,
        );
    }
    fn no_go_mark(&self, s: &ArrowStyle, path: &mut impl FnMut(Vec<PathCommand>, bool, bool)) {
        use PathCommand::{Line, Move};
        let middle = self.length_parameter(0.5);
        let p = self.point(middle);
        let d = self.shaft_tangent(middle, false);
        // ChemDraw sizes the mark with the line: each stroke reaches five
        // line widths either side of the shaft.
        let w = DEFAULT.world(5. * s.width_pt);
        let q = |x: f32, y: f32| p.offset((d.x * x - d.y * y) * w, (d.y * x + d.x * y) * w);
        if s.no_go == NoGo::Hash {
            path(
                vec![
                    Move(q(-1., 1.)),
                    Line(q(0., -1.)),
                    Move(q(0., 1.)),
                    Line(q(1., -1.)),
                ],
                false,
                true,
            );
        } else {
            path(vec![Move(q(-1., 1.)), Line(q(1., -1.))], false, true);
        }
        if s.no_go == NoGo::Cross {
            path(vec![Move(q(-1., -1.)), Line(q(1., 1.))], false, true);
        }
    }
    pub fn hit(&self, point: Point, radius: f32) -> bool {
        self.paths().iter().any(|p| {
            let lines = flattened(&p.commands);
            lines.iter().any(|points| {
                points
                    .windows(2)
                    .any(|p| matches!(p,[a,b] if segment_distance(point,*a,*b)<=radius))
            }) || (p.filled || self.drawn_body() == Body::Hollow) && inside(point, &lines)
        })
    }
    pub fn bounds(&self) -> (Point, Point) {
        let mut lo = self.start;
        let mut hi = self.start;
        for path in self.paths() {
            let pad = path.style.width() * 0.5;
            for p in flattened(&path.commands).into_iter().flatten() {
                lo.x = lo.x.min(p.x - pad);
                lo.y = lo.y.min(p.y - pad);
                hi.x = hi.x.max(p.x + pad);
                hi.y = hi.y.max(p.y + pad);
            }
        }
        (lo, hi)
    }
}

#[cfg(test)]
mod cleanup_tests;
#[cfg(test)]
mod curve_tests;
#[cfg(test)]
mod looks_tests;
#[cfg(test)]
mod node_tests;
#[cfg(test)]
mod paths_parity_tests;
#[cfg(test)]
mod preset_tests;

/// The angle, in the unit square of `commands`' bounding box, of the drawing
/// direction `u`: a gradient laid out in that box then runs along `u`.
fn along(commands: &[PathCommand], u: Point) -> f32 {
    let (w, h) = crate::graphics::bounding_frame(commands)
        .map_or((1., 1.), |(_, x, y)| (x.x.max(1e-6), y.y.max(1e-6)));
    (u.y * h).atan2(u.x * w).to_degrees()
}
