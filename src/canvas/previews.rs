//! Thumbnail, inspector, palette and proposal canvas programs; they render through the same scene path as the paper.

#[cfg(test)]
use super::BondChangeKind;
use super::render::{draw_document, draw_document_with_minimum_stroke, draw_primitives};
use super::{BondChangeMark, Camera, Document, World, draw_bond_changes, layered};
use iced::widget::canvas::{self, Action, Geometry, Path, Stroke};
use iced::{Color, Event, Point, Rectangle, Renderer, Theme, mouse};

/// Noninteractive thumbnail rendered from the same molecule and scene as placement.
/// With a focus, it frames that part of the document, such as the reaction
/// under review, and clips the rest.
pub struct TemplateThumbnail<'a>(pub &'a Document, pub Option<(World, World)>);

fn thumbnail_camera(
    document: &Document,
    focus: Option<(World, World)>,
    bounds: Rectangle,
    margin: f32,
) -> Camera {
    fit_camera(document, focus, bounds, margin, 0.85)
}

fn fit_camera(
    document: &Document,
    focus: Option<(World, World)>,
    bounds: Rectangle,
    margin: f32,
    max_zoom: f32,
) -> Camera {
    let (lo, hi) = focus.unwrap_or_else(|| {
        reshiki::scene::selection_bounds(document, &document.all_ids())
            .unwrap_or_else(|| document.bounds())
    });
    let width = bounds.width - (bounds.width * 0.16).min(24.0).max(2. * margin);
    let height = bounds.height - (bounds.height * 0.14).min(20.0).max(2. * margin);
    Camera {
        center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
        zoom: (width.max(1.) / (hi.x - lo.x).max(60.0))
            .min(height.max(1.) / (hi.y - lo.y).max(50.0))
            .min(max_zoom),
    }
}

impl TemplateThumbnail<'_> {
    fn draw_with_margin(
        &self,
        state: &PreviewState,
        renderer: &Renderer,
        bounds: Rectangle,
        margin: f32,
    ) -> Vec<Geometry> {
        state.draw(self.0, self.1, bounds.size(), margin, || {
            let mut frame =
                layered::Frame::new(renderer, bounds.size()).with_canvas(self.0.canvas_theme);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
            let camera = thumbnail_camera(self.0, self.1, bounds, margin);
            draw_document(&mut frame, self.0, camera, bounds);
            frame.finish()
        })
    }
}

impl<Message> canvas::Program<Message> for TemplateThumbnail<'_> {
    type State = PreviewState;
    fn draw(
        &self,
        state: &PreviewState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        self.draw_with_margin(state, renderer, bounds, 0.)
    }
}

/// Portrait browser-card thumbnail for a lab equipment piece: flat unhatched
/// joints, card-level interior detail, comfortable zoom on small fittings,
/// and diagonal framing for needle-thin tubes and pipettes.
pub struct EquipmentThumbnail<'a>(pub &'a Document);

/// Tight world bounds of equipment card primitives without `scene::bounds`'s
/// 4 pt document halo, so needle-thin tubes keep their true aspect ratio.
fn tight_card_bounds(prims: &[reshiki::scene::Primitive]) -> (World, World) {
    fn visit(p: &reshiki::scene::Primitive, lo: &mut World, hi: &mut World, any: &mut bool) {
        match p {
            reshiki::scene::Primitive::Path {
                commands, style, ..
            } => {
                let r = style.width() * 0.5;
                let mut include = |pt: World| {
                    if *any {
                        lo.x = lo.x.min(pt.x - r);
                        lo.y = lo.y.min(pt.y - r);
                        hi.x = hi.x.max(pt.x + r);
                        hi.y = hi.y.max(pt.y + r);
                    } else {
                        *lo = World::new(pt.x - r, pt.y - r);
                        *hi = World::new(pt.x + r, pt.y + r);
                        *any = true;
                    }
                };
                for cmd in commands {
                    match *cmd {
                        reshiki::graphics::PathCommand::Move(p)
                        | reshiki::graphics::PathCommand::Line(p) => include(p),
                        reshiki::graphics::PathCommand::Cubic(a, b, c) => {
                            include(a);
                            include(b);
                            include(c);
                        }
                        reshiki::graphics::PathCommand::Close => {}
                    }
                }
            }
            reshiki::scene::Primitive::Opacity { alpha, primitive } if *alpha > 0. => {
                visit(primitive, lo, hi, any);
            }
            _ => {}
        }
    }
    let (mut lo, mut hi, mut any) = (World::default(), World::default(), false);
    for p in prims {
        visit(p, &mut lo, &mut hi, &mut any);
    }
    if any {
        (lo, hi)
    } else {
        reshiki::scene::bounds(prims)
    }
}

pub(crate) fn equipment_card_primitives(doc: &Document) -> Vec<reshiki::scene::Primitive> {
    let mut prims: Vec<reshiki::scene::Primitive> = doc
        .graphics
        .iter()
        .filter(|g| g.piece.is_some())
        .flat_map(|g| reshiki::equipment::placed::card_primitives(g, doc.canvas_theme))
        .collect();
    if prims.is_empty() {
        return reshiki::scene::primitives(doc);
    }
    let (lo, hi) = tight_card_bounds(&prims);
    let (w, h) = ((hi.x - lo.x).max(0.01), (hi.y - lo.y).max(0.01));
    let angle_deg = if h > w * 8.0 {
        Some(35.0_f32)
    } else if w > h * 5.0 {
        Some(-50.0_f32)
    } else {
        None
    };
    if let Some(deg) = angle_deg
        && let [only] = doc.graphics.as_slice()
        && only.piece.is_some()
    {
        let mut rotated = only.clone();
        let (sin, cos) = deg.to_radians().sin_cos();
        let rot = |v: World| World::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
        rotated.axis_x = rot(rotated.axis_x);
        rotated.axis_y = rot(rotated.axis_y);
        prims = reshiki::equipment::placed::card_primitives(&rotated, doc.canvas_theme);
    }
    prims
}

pub(crate) fn equipment_thumbnail_camera(
    prims: &[reshiki::scene::Primitive],
    bounds: Rectangle,
) -> Camera {
    let (lo, hi) = tight_card_bounds(prims);
    let pad = 5.0_f32;
    let avail_w = (bounds.width - 2. * pad).max(1.);
    let avail_h = (bounds.height - 2. * pad).max(1.);
    Camera {
        center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
        zoom: (avail_w / (hi.x - lo.x).max(18.0))
            .min(avail_h / (hi.y - lo.y).max(18.0))
            .min(2.2),
    }
}

/// Use the same screen weight on a tiny fitting and a tall condenser.
/// Scale all pens together so a glass outline (half covered by its fill)
/// still matches a solid outline, and fine graduations stay lighter.
fn equipment_card_strokes(prims: &mut [reshiki::scene::Primitive], zoom: f32) {
    use reshiki::scene::Primitive;
    // 0.6 pt outlines become 1.5 logical pixels.
    let scale = 2.5 * reshiki::style::DEFAULT.points_per_world() / zoom;
    for p in prims {
        let mut path = p;
        while let Primitive::Opacity { primitive, .. } = path {
            path = primitive;
        }
        if let Primitive::Path { style, .. } = path {
            style.width_pt *= scale;
        }
    }
}

impl<Message> canvas::Program<Message> for EquipmentThumbnail<'_> {
    type State = PreviewState;
    fn draw(
        &self,
        state: &PreviewState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        state.draw(self.0, None, bounds.size(), 0., || {
            let mut frame =
                layered::Frame::new(renderer, bounds.size()).with_canvas(self.0.canvas_theme);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
            let mut prims = equipment_card_primitives(self.0);
            let camera = equipment_thumbnail_camera(&prims, bounds);
            equipment_card_strokes(&mut prims, camera.zoom);
            draw_primitives(&mut frame, &prims, camera, bounds, 0.);
            frame.finish()
        })
    }
}

/// A numbered map chip beside an atom: accent when pinned, muted when automatic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MapChip {
    pub atom: u64,
    pub number: u32,
    pub pinned: bool,
}

const CHIP_OFFSET: iced::Vector = iced::Vector::new(9., -9.);

/// Where a chip is drawn, which is also where it is clicked.
fn chip_rect(atom: Point, number: u32) -> Rectangle {
    let digits = number.checked_ilog10().unwrap_or(0) + 1;
    let width = (digits as f32 * 5.6 + 7.).max(14.);
    let center = atom + CHIP_OFFSET;
    Rectangle::new(
        Point::new(center.x - width * 0.5, center.y - 7.),
        iced::Size::new(width, 14.),
    )
}

/// How a moving-hydrogen chip and its arrows are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HydrogenTone {
    /// Chosen by least motion.
    Automatic,
    Pinned,
    /// Another, different choice fits about as well; the user picks.
    Ambiguous,
}

/// Hydrogens that move, as one chip by the atoms they leave and a curved
/// arrow to each atom that gets one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HydrogenChip {
    /// The atoms the hydrogens leave; none when they come from H₂ not drawn here.
    pub from: Vec<u64>,
    /// Each atom that gets a hydrogen, and how its arrow is drawn.
    pub to: Vec<(u64, HydrogenTone)>,
    pub label: String,
    pub tone: HydrogenTone,
    /// The donor atom a click picks; `None` for H₂, whose two H are alike.
    pub pick: Option<u64>,
}

/// Spots tried around a hydrogen chip's atoms, the preferred first: below
/// left, away from the map chip at the upper right.
const HYDROGEN_SPOTS: [iced::Vector; 8] = [
    iced::Vector::new(-10., 12.),
    iced::Vector::new(10., 12.),
    iced::Vector::new(-15., 0.),
    iced::Vector::new(15., 0.),
    iced::Vector::new(0., 16.),
    iced::Vector::new(-10., -12.),
    iced::Vector::new(0., -16.),
    iced::Vector::new(10., -12.),
];
/// How far a chip without atoms of its own sits from the drawing.
const HYDROGEN_CLEARANCE: f32 = 30.;
/// Spots along the row above or below the drawing.
const HYDROGEN_ROW: [iced::Vector; 3] = [
    iced::Vector::new(0., 0.),
    iced::Vector::new(-18., 0.),
    iced::Vector::new(18., 0.),
];
const AMBER: Color = Color::from_rgb8(184, 116, 0);

fn hydrogen_rect(center: Point, label: &str) -> Rectangle {
    let width = (label.chars().count() as f32 * 5.8 + 8.).max(14.);
    Rectangle::new(
        Point::new(center.x - width * 0.5, center.y - 7.),
        iced::Size::new(width, 14.),
    )
}

/// What a click in a pin picture lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Atom(u64),
    Hydrogen(Option<u64>),
}

/// One reaction side whose atoms can be clicked to pin map pairs. The drawing
/// carries no map numbers, so its cached geometry survives every pin change.
/// Marks, chips and rings are cached separately and rebuilt only when they,
/// the size or the drawing change.
pub(crate) struct PinPicker<'a> {
    pub document: &'a Document,
    pub focus: Option<(World, World)>,
    pub marks: &'a [BondChangeMark],
    pub chips: &'a [MapChip],
    pub hydrogens: &'a [HydrogenChip],
    /// Atoms ringed in the accent (a pending pick) or red (a refused pin).
    pub rings: &'a [(u64, bool)],
    /// Messages for a clicked atom and a clicked hydrogen chip.
    pub on_pick: Option<Picks>,
}

pub(crate) type Picks = (
    fn(u64) -> crate::app::Message,
    fn(Option<u64>) -> crate::app::Message,
);

type OverlayKey = (
    Vec<BondChangeMark>,
    Vec<MapChip>,
    Vec<HydrogenChip>,
    Vec<(u64, bool)>,
    iced::Size,
);

#[derive(Default)]
pub(crate) struct PinState {
    drawing: PreviewState,
    /// The overlay, and where its hydrogen chips sit for hit tests.
    overlay: std::cell::RefCell<Option<CachedOverlay>>,
}

type CachedGeometry = <Geometry as iced::advanced::graphics::cache::Cached>::Cache;
type CachedOverlay = (OverlayKey, Vec<CachedGeometry>, Vec<Option<Point>>);

#[cfg(test)]
thread_local! {
    /// Pin overlays built rather than served from their cache.
    static OVERLAYS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl PinPicker<'_> {
    fn camera(&self, bounds: Rectangle) -> Camera {
        fit_camera(
            self.document,
            self.focus,
            bounds,
            BondChangeMark::FORMING_ARC_MARGIN,
            2.4,
        )
    }

    /// Where a hydrogen chip sits: beside the atoms it leaves, or above
    /// the atoms that get it when it comes from elsewhere.
    fn fresh(
        &self,
        (marks, chips, hydrogens, rings, size): &OverlayKey,
        bounds: Rectangle,
    ) -> bool {
        *size == bounds.size()
            && marks == self.marks
            && chips == self.chips
            && hydrogens == self.hydrogens
            && rings == self.rings
    }

    /// Where each hydrogen chip sits: beside the atoms it leaves, or above
    /// the atoms that get it when it comes from elsewhere, at the first
    /// spot that keeps clear of atom centres, map chips and earlier chips.
    fn hydrogen_layout(&self, bounds: Rectangle) -> Vec<Option<Point>> {
        let camera = self.camera(bounds);
        let screen = |id| Some(camera.screen(self.document.atom(id)?.position, bounds));
        let atoms: Vec<Point> = self
            .document
            .atoms
            .iter()
            .map(|atom| camera.screen(atom.position, bounds))
            .collect();
        let mut taken: Vec<Rectangle> = self
            .chips
            .iter()
            .filter_map(|chip| Some(chip_rect(screen(chip.atom)?, chip.number)))
            .collect();
        let centroid = |ids: &mut dyn Iterator<Item = u64>| {
            let (x, y, n) = ids
                .filter_map(screen)
                .fold((0., 0., 0.), |(x, y, n), p| (x + p.x, y + p.y, n + 1.));
            (n > 0.).then(|| Point::new(x / n, y / n))
        };
        self.hydrogens
            .iter()
            .map(|chip| {
                let (base, spots): (Point, &[iced::Vector]) =
                    match centroid(&mut chip.from.iter().copied()) {
                        Some(base) => (base, &HYDROGEN_SPOTS),
                        // H₂ from the conditions: above the drawing, or below
                        // it when the top has no room, so its arrows read.
                        None => {
                            let targets = centroid(&mut chip.to.iter().map(|&(id, _)| id))?;
                            let (top, bottom) = atoms
                                .iter()
                                .fold((f32::INFINITY, f32::NEG_INFINITY), |(top, bottom), at| {
                                    (top.min(at.y), bottom.max(at.y))
                                });
                            let above = top - HYDROGEN_CLEARANCE;
                            let y = if above - 7. >= 0. {
                                above
                            } else {
                                bottom + HYDROGEN_CLEARANCE
                            };
                            (Point::new(targets.x, y), &HYDROGEN_ROW)
                        }
                    };
                // Clearance counts up to 16 px, so any clear spot beats a
                // later one only by being earlier.
                let clearance = |centre: Point| {
                    let rect = hydrogen_rect(centre, &chip.label);
                    let atom = atoms
                        .iter()
                        .map(|at| at.distance(centre))
                        .fold(16_f32, f32::min);
                    let overlaps = taken.iter().filter(|other| other.intersects(&rect)).count();
                    atom - 100. * overlaps as f32
                };
                let mut best = (f32::NEG_INFINITY, base);
                for &offset in spots {
                    let centre = base + offset;
                    let score = clearance(centre);
                    if score > best.0 {
                        best = (score, centre);
                    }
                }
                taken.push(hydrogen_rect(best.1, &chip.label));
                Some(best.1)
            })
            .collect()
    }

    /// The hydrogen chip layout cached with the overlay, or worked out now.
    fn with_layout<R>(
        &self,
        state: &PinState,
        bounds: Rectangle,
        use_layout: impl FnOnce(&[Option<Point>]) -> R,
    ) -> R {
        if let Some((_, _, layout)) = state
            .overlay
            .borrow()
            .as_ref()
            // The layout reads only the size, the map chips and the H chips.
            .filter(|((_, chips, hydrogens, _, size), ..)| {
                *size == bounds.size() && chips == self.chips && hydrogens == self.hydrogens
            })
        {
            return use_layout(layout);
        }
        use_layout(&self.hydrogen_layout(bounds))
    }

    /// The pointer inside a hydrogen chip picks it, the last drawn first;
    /// inside a map chip, that chip's atom; otherwise the nearest atom
    /// centre within reach. Ties go to the lower atom ID.
    fn hit(&self, p: Point, bounds: Rectangle, layout: &[Option<Point>]) -> Option<Hit> {
        if let Some((chip, _)) = self
            .hydrogens
            .iter()
            .zip(layout)
            .rev()
            .find(|(chip, at)| at.is_some_and(|at| hydrogen_rect(at, &chip.label).contains(p)))
        {
            return Some(Hit::Hydrogen(chip.pick));
        }
        let camera = self.camera(bounds);
        let screen = |id| Some(camera.screen(self.document.atom(id)?.position, bounds));
        let nearest = |hits: &mut dyn Iterator<Item = (u64, f32)>| {
            hits.min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
                .map(|(id, _)| id)
        };
        nearest(&mut self.chips.iter().filter_map(|chip| {
            let rect = chip_rect(screen(chip.atom)?, chip.number);
            rect.contains(p)
                .then(|| (chip.atom, rect.center().distance(p)))
        }))
        .or_else(|| {
            nearest(&mut self.document.atoms.iter().filter_map(|atom| {
                let distance = camera.screen(atom.position, bounds).distance(p);
                (distance < 13.).then_some((atom.id, distance))
            }))
        })
        .map(Hit::Atom)
    }

    fn overlay(
        &self,
        renderer: &Renderer,
        bounds: Rectangle,
        camera: Camera,
        layout: &[Option<Point>],
    ) -> Vec<Geometry> {
        let mut frame =
            layered::Frame::new(renderer, bounds.size()).with_canvas(self.document.canvas_theme);
        draw_bond_changes(&mut frame, self.document, self.marks, camera, bounds);
        let screen = |id| Some(camera.screen(self.document.atom(id)?.position, bounds));
        for &(atom, refused) in self.rings {
            if let Some(at) = screen(atom) {
                let color = if refused {
                    super::overlay::PROBLEM
                } else {
                    super::overlay::ACCENT
                };
                frame.stroke(
                    &Path::circle(at, 11.),
                    Stroke::default().with_color(color).with_width(2.5),
                );
            }
        }
        let muted = Color::from_rgb8(160, 166, 170);
        for chip in self.chips {
            let Some(at) = screen(chip.atom) else {
                continue;
            };
            let rect = chip_rect(at, chip.number);
            let body = Path::rounded_rectangle(rect.position(), rect.size(), 7.0.into());
            let (fill, edge, ink) = if chip.pinned {
                (super::overlay::ACCENT, super::overlay::ACCENT, Color::WHITE)
            } else {
                (Color::WHITE, muted, Color::from_rgb8(104, 110, 114))
            };
            frame.fill(&body, fill);
            frame.stroke(&body, Stroke::default().with_color(edge).with_width(1.));
            frame.fill_text(canvas::Text {
                content: chip.number.to_string(),
                position: rect.center(),
                size: 9.5.into(),
                color: ink,
                align_x: iced::advanced::text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            });
        }
        // Hydrogen arrows bend around the map number chips.
        let numbers: Vec<Rectangle> = self
            .chips
            .iter()
            .filter_map(|chip| Some(chip_rect(screen(chip.atom)?, chip.number)))
            .collect();
        for (chip, &center) in self.hydrogens.iter().zip(layout) {
            let Some(center) = center else {
                continue;
            };
            for &(atom, tone) in &chip.to {
                if let Some(target) = screen(atom)
                    && let Some(curve) = hydrogen_arrow(center, target, &numbers)
                {
                    draw_hydrogen_arrow(&mut frame, curve, hydrogen_ink(tone, muted));
                }
            }
            let rect = hydrogen_rect(center, &chip.label);
            let body = Path::rounded_rectangle(rect.position(), rect.size(), 7.0.into());
            let (fill, edge, ink) = match chip.tone {
                HydrogenTone::Pinned => {
                    (super::overlay::ACCENT, super::overlay::ACCENT, Color::WHITE)
                }
                HydrogenTone::Ambiguous => (
                    Color::from_rgb8(252, 233, 196),
                    AMBER,
                    Color::from_rgb8(112, 70, 0),
                ),
                HydrogenTone::Automatic => (Color::WHITE, muted, Color::from_rgb8(104, 110, 114)),
            };
            frame.fill(&body, fill);
            frame.stroke(&body, Stroke::default().with_color(edge).with_width(1.));
            frame.fill_text(canvas::Text {
                content: chip.label.clone(),
                position: rect.center(),
                size: 9.5.into(),
                color: ink,
                align_x: iced::advanced::text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            });
        }
        frame.finish()
    }
}

fn hydrogen_ink(tone: HydrogenTone, muted: Color) -> Color {
    match tone {
        HydrogenTone::Automatic => muted,
        HydrogenTone::Pinned => super::overlay::ACCENT,
        HydrogenTone::Ambiguous => AMBER,
    }
}

/// The curve of an arrow from a hydrogen chip to the atom that gets the
/// hydrogen, as (start, control, end), stopping short of both. It bends to
/// the side, and as far, that keeps clear of `avoid`, the map number chips.
/// `None` when too short to draw.
fn hydrogen_arrow(from: Point, to: Point, avoid: &[Rectangle]) -> Option<[Point; 3]> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = (dx * dx + dy * dy).sqrt();
    // Too short to leave the chip and stop before the atom.
    if length < 18. {
        return None;
    }
    let (ux, uy) = (dx / length, dy / length);
    let start = Point::new(from.x + ux * 8., from.y + uy * 8.);
    let end = Point::new(to.x - ux * 9., to.y - uy * 9.);
    let curve = |bend: f32| {
        let control = Point::new(
            (start.x + end.x) * 0.5 + uy * bend * length,
            (start.y + end.y) * 0.5 - ux * bend * length,
        );
        [start, control, end]
    };
    // Short arrows stay straight so their head is not lost in the curve.
    if length < 30. {
        return Some(curve(0.));
    }
    let crossings = |curve: [Point; 3]| {
        curve_points(curve, 16)
            .filter(|p| avoid.iter().any(|chip| chip.contains(*p)))
            .count()
    };
    let mut best = (usize::MAX, curve(0.25));
    for bend in [0.25, -0.25, 0.45, -0.45, 0.65, -0.65] {
        let candidate = curve(bend);
        let hits = crossings(candidate);
        if hits < best.0 {
            best = (hits, candidate);
        }
        if hits == 0 {
            break;
        }
    }
    Some(best.1)
}

/// Points along a quadratic curve, ends included.
fn curve_points([start, control, end]: [Point; 3], count: usize) -> impl Iterator<Item = Point> {
    (0..=count).map(move |i| {
        let t = i as f32 / count as f32;
        let (a, b, c) = ((1. - t) * (1. - t), 2. * (1. - t) * t, t * t);
        Point::new(
            a * start.x + b * control.x + c * end.x,
            a * start.y + b * control.y + c * end.y,
        )
    })
}

fn draw_hydrogen_arrow(frame: &mut layered::Frame, curve: [Point; 3], color: Color) {
    let [start, control, end] = curve;
    let stroke = Stroke::default().with_color(color).with_width(1.4);
    frame.stroke(
        &Path::new(|path| {
            path.move_to(start);
            path.quadratic_curve_to(control, end);
        }),
        stroke,
    );
    let (hx, hy) = (end.x - control.x, end.y - control.y);
    let h = (hx * hx + hy * hy).sqrt().max(1e-3);
    let (hx, hy) = (hx / h, hy / h);
    let head = Path::new(|path| {
        path.move_to(end);
        path.line_to(Point::new(
            end.x - hx * 6. + hy * 3.,
            end.y - hy * 6. - hx * 3.,
        ));
        path.line_to(Point::new(
            end.x - hx * 6. - hy * 3.,
            end.y - hy * 6. + hx * 3.,
        ));
        path.close();
    });
    frame.fill(&head, color);
}

impl canvas::Program<crate::app::Message> for PinPicker<'_> {
    type State = PinState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<crate::app::Message>> {
        let (atom, hydrogen) = self.on_pick?;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                let message =
                    match self.with_layout(state, bounds, |layout| self.hit(p, bounds, layout))? {
                        Hit::Atom(id) => atom(id),
                        Hit::Hydrogen(donor) => hydrogen(donor),
                    };
                Some(Action::publish(message).and_capture())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.on_pick.is_some()
            && cursor.position_in(bounds).is_some_and(|p| {
                self.with_layout(state, bounds, |layout| self.hit(p, bounds, layout))
                    .is_some()
            })
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        use iced::advanced::graphics::cache::{Cached, Group};
        let camera = self.camera(bounds);
        let margin = BondChangeMark::FORMING_ARC_MARGIN;
        let (mut geometry, redrawn) =
            state
                .drawing
                .draw_tracked(self.document, self.focus, bounds.size(), margin, || {
                    let mut frame = layered::Frame::new(renderer, bounds.size())
                        .with_canvas(self.document.canvas_theme);
                    frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
                    draw_document(&mut frame, self.document, camera, bounds);
                    frame.finish()
                });
        let mut overlay = state.overlay.borrow_mut();
        if redrawn
            || overlay
                .as_ref()
                .is_none_or(|(cached, ..)| !self.fresh(cached, bounds))
        {
            #[cfg(test)]
            OVERLAYS_BUILT.with(|built| built.set(built.get() + 1));
            let layout = self.hydrogen_layout(bounds);
            let built = self
                .overlay(renderer, bounds, camera, &layout)
                .into_iter()
                .map(|g| g.cache(Group::unique(), None))
                .collect();
            let key = (
                self.marks.to_vec(),
                self.chips.to_vec(),
                self.hydrogens.to_vec(),
                self.rings.to_vec(),
                bounds.size(),
            );
            *overlay = Some((key, built, layout));
        }
        if let Some((_, cached, _)) = overlay.as_ref() {
            geometry.extend(cached.iter().map(Cached::load));
        }
        geometry
    }
}

#[cfg(test)]
#[test]
fn tall_u_shaped_pin_picture_keeps_the_forming_arc_inside() {
    let mut doc = Document::default();
    doc.atom_labels.maps = true;
    let positions = [
        (-210., 0.),
        (-200., 140.),
        (-180., 330.),
        (180., 330.),
        (200., 140.),
        (210., 0.),
    ];
    let atoms = positions.map(|(x, y)| doc.add_atom("C", World::new(x, y)));
    for (index, (&id, (x, _))) in atoms.iter().zip(positions).enumerate() {
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = index as u32 + 1;
        atom.display.mapping.offset = Some(World::new(if x < 0. { 12. } else { -12. }, 20.));
    }
    for (pair, order) in atoms.windows(2).zip([2, 1, 2, 1, 2]) {
        doc.add_bond(pair[0], pair[1], order, "plain");
    }
    let [a, b] = [atoms[0], atoms[5]];
    let picker = PinPicker {
        document: &doc,
        focus: None,
        marks: &[BondChangeMark {
            kind: BondChangeKind::Form,
            atoms: [a, b],
            highlighted: false,
        }],
        chips: &[],
        hydrogens: &[],
        rings: &[],
        on_pick: None,
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(300., 160.));
    let arc_top = |camera: Camera| {
        let [from, to] = [a, b].map(|id| camera.screen(doc.atom(id).unwrap().position, bounds));
        from.y - BondChangeMark::forming_arc_height(from.distance(to))
    };
    assert!(arc_top(fit_camera(&doc, None, bounds, 0., 1.6)) < 0.);
    assert!(arc_top(picker.camera(bounds)) >= 1.);
}

/// One side of a Claisen review: six atoms, chips on each, a pending pick and
/// both kinds of bond mark.
#[cfg(test)]
fn claisen_pin_side() -> (Document, Vec<MapChip>, Vec<BondChangeMark>) {
    let mut doc = Document::default();
    let atoms: Vec<_> = (0..6)
        .map(|i| {
            let y = if i % 2 == 0 { 0. } else { 15. };
            doc.add_atom(
                if i == 2 { "O" } else { "C" },
                World::new(i as f32 * 26., y),
            )
        })
        .collect();
    for (pair, order) in atoms.windows(2).zip([2, 1, 1, 1, 2]) {
        doc.add_bond(pair[0], pair[1], order, "plain");
    }
    let chips = atoms
        .iter()
        .enumerate()
        .map(|(i, &atom)| MapChip {
            atom,
            number: i as u32 + 1,
            pinned: i == 0,
        })
        .collect();
    let marks = vec![
        BondChangeMark {
            kind: BondChangeKind::Form,
            atoms: [atoms[0], atoms[5]],
            highlighted: false,
        },
        BondChangeMark {
            kind: BondChangeKind::Break,
            atoms: [atoms[2], atoms[3]],
            highlighted: false,
        },
    ];
    (doc, chips, marks)
}

#[cfg(test)]
#[test]
fn a_click_inside_a_chip_picks_its_atom_and_elsewhere_the_nearest_atom() {
    let (mut doc, chips, _) = claisen_pin_side();
    let focus = reshiki::scene::selection_bounds(&doc, &doc.all_ids());
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(300., 230.));
    let (a, b) = (chips[0].atom, chips[1].atom);
    let camera = fit_camera(&doc, focus, bounds, BondChangeMark::FORMING_ARC_MARGIN, 2.4);
    let chip = chip_rect(camera.screen(doc.atom(a).unwrap().position, bounds), 1);
    // Atom B sits just inside A's chip, nearer the pointer than A's chip centre.
    let pointer = Point::new(chip.x + chip.width - 2., chip.center_y());
    doc.atom_mut(b).unwrap().position = camera.world(Point::new(pointer.x + 1., pointer.y), bounds);
    let picker = PinPicker {
        document: &doc,
        focus,
        marks: &[],
        chips: &chips[..1],
        hydrogens: &[],
        rings: &[],
        on_pick: None,
    };
    assert_eq!(
        picker.hit(pointer, bounds, &[]),
        Some(Hit::Atom(a)),
        "inside the drawn chip"
    );
    let outside = Point::new(chip.x + chip.width + 3., chip.center_y());
    assert_eq!(
        picker.hit(outside, bounds, &[]),
        Some(Hit::Atom(b)),
        "the nearest atom"
    );

    // Two hydrogen chips on one donor, an H and a mapped D: they keep clear
    // of each other and of the map chip, and each click finds its own.
    let hydrogens = [
        HydrogenChip {
            from: vec![b],
            to: vec![(a, HydrogenTone::Automatic)],
            label: "H".into(),
            tone: HydrogenTone::Automatic,
            pick: Some(b),
        },
        HydrogenChip {
            from: vec![b],
            to: vec![(a, HydrogenTone::Automatic)],
            label: "D".into(),
            tone: HydrogenTone::Automatic,
            pick: None,
        },
    ];
    let picker = PinPicker {
        hydrogens: &hydrogens,
        ..picker
    };
    let layout = picker.hydrogen_layout(bounds);
    let [Some(h), Some(d)] = layout[..] else {
        panic!("both chips are placed: {layout:?}");
    };
    let [h_rect, d_rect] = [(h, "H"), (d, "D")].map(|(at, label)| hydrogen_rect(at, label));
    assert!(!h_rect.intersects(&d_rect));
    assert!(!h_rect.intersects(&chip) && !d_rect.intersects(&chip));
    assert_eq!(picker.hit(h, bounds, &layout), Some(Hit::Hydrogen(Some(b))));
    assert_eq!(picker.hit(d, bounds, &layout), Some(Hit::Hydrogen(None)));
}

/// H₂ from the arrow's conditions has no atoms in the picture: its chip
/// goes above (or below) the molecule, and its arrows are long enough to
/// read.
#[cfg(test)]
#[test]
fn a_condition_h2_chip_sits_clear_of_the_molecule() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(0., 0.));
    let b = doc.add_atom("C", World::new(28., 0.));
    doc.add_bond(a, b, 1, "plain");
    let hydrogens = [HydrogenChip {
        from: vec![],
        to: vec![(a, HydrogenTone::Automatic), (b, HydrogenTone::Automatic)],
        label: "H₂".into(),
        tone: HydrogenTone::Automatic,
        pick: None,
    }];
    let picker = PinPicker {
        document: &doc,
        focus: reshiki::scene::selection_bounds(&doc, &doc.all_ids()),
        marks: &[],
        chips: &[],
        hydrogens: &hydrogens,
        rings: &[],
        on_pick: None,
    };
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(300., 230.));
    let camera = picker.camera(bounds);
    let [Some(centre)] = picker.hydrogen_layout(bounds)[..] else {
        panic!("the chip is placed");
    };
    let rect = hydrogen_rect(centre, "H₂");
    for id in [a, b] {
        let at = camera.screen(doc.atom(id).unwrap().position, bounds);
        assert!(
            rect.y > at.y + 12. || rect.y + rect.height < at.y - 12.,
            "clear of the bond: {rect:?} against {at:?}"
        );
        assert!(at.distance(centre) >= 30., "a readable arrow to {at:?}");
    }
    assert!(bounds.contains(rect.position()) && bounds.contains(rect.center()));
}

#[cfg(test)]
#[test]
fn a_hydrogen_arrow_bends_around_a_number_chip_in_its_way() {
    let (from, to) = (Point::new(100., 100.), Point::new(160., 100.));
    let [_, control, _] = hydrogen_arrow(from, to, &[]).unwrap();
    // A map number chip right on the plain curve.
    let chip = chip_rect(Point::new(control.x - 9., (100. + control.y) / 2. + 9.), 2);
    let crossing = |curve| {
        curve_points(curve, 24)
            .filter(|p| chip.contains(*p))
            .count()
    };
    assert!(
        crossing(hydrogen_arrow(from, to, &[]).unwrap()) > 0,
        "the test chip is in the way"
    );
    let routed = hydrogen_arrow(from, to, &[chip]).unwrap();
    assert_eq!(crossing(routed), 0, "{routed:?} misses {chip:?}");
}

/// Prints the cost of a steady frame and of a pointer move over the sheet.
#[cfg(test)]
#[tokio::test]
#[ignore = "Opt-in renderer timing of the review pin picture"]
async fn pin_picture_frame_and_pointer_timing() {
    use iced::advanced::renderer::Headless;
    use std::time::Instant;
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let (doc, chips, marks) = claisen_pin_side();
    let rings = [(doc.atoms[1].id, false)];
    // A keto–enol style transfer: one chip and its arrow.
    let hydrogens = [HydrogenChip {
        from: vec![doc.atoms[1].id],
        to: vec![(doc.atoms[2].id, HydrogenTone::Ambiguous)],
        label: "H".into(),
        tone: HydrogenTone::Ambiguous,
        pick: Some(doc.atoms[1].id),
    }];
    let picker = PinPicker {
        document: &doc,
        focus: reshiki::scene::selection_bounds(&doc, &doc.all_ids()),
        marks: &marks,
        chips: &chips,
        hydrogens: &hydrogens,
        rings: &rings,
        on_pick: Some((|_| crate::app::Message::Undo, |_| crate::app::Message::Undo)),
    };
    use canvas::Program;
    type Picker<'a> = PinPicker<'a>;
    let program = &picker;
    let mut state = <Picker<'_> as Program<crate::app::Message>>::State::default();
    let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(300., 230.));
    let theme = Theme::Light;
    let still = mouse::Cursor::Unavailable;
    let _ = Program::<crate::app::Message>::draw(program, &state, &renderer, &theme, bounds, still);
    let rounds = 2000u32;
    OVERLAYS_BUILT.set(0);
    PREVIEWS_BUILT.set(0);
    let start = Instant::now();
    for _ in 0..rounds {
        let _ =
            Program::<crate::app::Message>::draw(program, &state, &renderer, &theme, bounds, still);
    }
    let frame = start.elapsed() / rounds;
    let start = Instant::now();
    for i in 0..rounds {
        let position = Point::new((i % 300) as f32, 60. + (i % 110) as f32);
        let cursor = mouse::Cursor::Available(position);
        let _ = Program::<crate::app::Message>::update(
            program,
            &mut state,
            &Event::Mouse(mouse::Event::CursorMoved { position }),
            bounds,
            cursor,
        );
        let _ = Program::<crate::app::Message>::mouse_interaction(program, &state, bounds, cursor);
    }
    let pointer = start.elapsed() / rounds;
    eprintln!("pin picture: steady frame {frame:?}, pointer move {pointer:?}");
    assert_eq!(
        (OVERLAYS_BUILT.get(), PREVIEWS_BUILT.get()),
        (0, 0),
        "steady frames and pointer moves rebuild nothing"
    );
    let mut moved = chips.clone();
    moved[1].pinned = true;
    let pinned = PinPicker {
        chips: &moved,
        ..picker
    };
    let _ = Program::<crate::app::Message>::draw(&pinned, &state, &renderer, &theme, bounds, still);
    assert_eq!(
        (OVERLAYS_BUILT.get(), PREVIEWS_BUILT.get()),
        (1, 0),
        "a pin change redraws only the overlay"
    );
    let mut pinned_hydrogen = hydrogens.to_vec();
    pinned_hydrogen[0].tone = HydrogenTone::Pinned;
    let hydrogen = PinPicker {
        hydrogens: &pinned_hydrogen,
        ..pinned
    };
    let _ =
        Program::<crate::app::Message>::draw(&hydrogen, &state, &renderer, &theme, bounds, still);
    let _ =
        Program::<crate::app::Message>::draw(&hydrogen, &state, &renderer, &theme, bounds, still);
    assert_eq!(
        (OVERLAYS_BUILT.get(), PREVIEWS_BUILT.get()),
        (2, 0),
        "a hydrogen pin redraws only the overlay, once"
    );
}

/// Owns a temporary diagram for a tool inspector preview.
pub struct DrawingThumbnail(pub Document);
impl<Message> canvas::Program<Message> for DrawingThumbnail {
    type State = PreviewState;
    fn draw(
        &self,
        state: &PreviewState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        <TemplateThumbnail<'_> as canvas::Program<Message>>::draw(
            &TemplateThumbnail(&self.0, None),
            state,
            renderer,
            theme,
            bounds,
            cursor,
        )
    }
}

/// The source diagram is a real hit-tested canvas, so anchors identify the
/// exact atom/bond the user picked rather than a nearest compatible substitute.
pub struct TemplateAnchorPreview<'a> {
    pub document: &'a Document,
    pub anchor: reshiki::templates::Anchor,
    /// Only the template's detail view supplies parent-ring numbering.
    pub locants: Option<&'a std::collections::HashMap<u64, String>>,
}
impl TemplateAnchorPreview<'_> {
    pub(super) fn camera(&self, bounds: Rectangle) -> Camera {
        let (lo, hi) = reshiki::scene::selection_bounds(self.document, &self.document.all_ids())
            .unwrap_or_else(|| self.document.bounds());
        let margin = if self.locants.is_some_and(|locants| !locants.is_empty()) {
            52.
        } else {
            30.
        };
        Camera {
            center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
            zoom: ((bounds.width - margin) / (hi.x - lo.x).max(60.))
                .min((bounds.height - margin) / (hi.y - lo.y).max(50.))
                .min(1.2),
        }
    }
    pub(super) fn locant_labels(&self, camera: Camera, bounds: Rectangle) -> Vec<(&str, Point)> {
        let Some(locants) = self.locants else {
            return vec![];
        };
        let drawn = self.document.abbreviation_render_copy();
        self.document
            .atoms
            .iter()
            .filter_map(|atom| {
                let locant = locants.get(&atom.id)?;
                // The widest bond gap; equal gaps (fusion atoms) prefer the one facing outward.
                let (ox, oy) = (
                    atom.position.x - camera.center.x,
                    atom.position.y - camera.center.y,
                );
                let angle = reshiki::templates::connection_directions(self.document, atom)
                    .into_iter()
                    .max_by(|a, b| {
                        (a.cos() * ox + a.sin() * oy).total_cmp(&(b.cos() * ox + b.sin() * oy))
                    })?;
                let p = camera.screen(atom.position, bounds);
                let base = if atom.element == "C" { 14. } else { 19. };
                // A cramped gap (e.g. the inner bridge of a drawn cage) can put the
                // locant nearer another numbered atom; read it from the other side.
                let near = Point::new(p.x + angle.cos() * base, p.y + angle.sin() * base);
                let angle = if self.document.atoms.iter().any(|other| {
                    other.id != atom.id
                        && locants.contains_key(&other.id)
                        && near.distance(camera.screen(other.position, bounds)) < base
                }) {
                    angle + std::f32::consts::PI
                } else {
                    angle
                };
                let (dx, dy) = (angle.cos(), angle.sin());
                // Step past the atom's whole label (e.g. the H of N-H), padded by
                // the 9 px locant's half extents, where the ray leaves that box.
                let half = (locant.chars().count() as f32 * 2.75 + 2., 6.5);
                let offset = reshiki::scene::atom_label_ink_bounds(atom, &drawn)
                    .map(|(lo, hi)| {
                        let (lo, hi) = (camera.screen(lo, bounds), camera.screen(hi, bounds));
                        [
                            (dx, p.x, lo.x - half.0, hi.x + half.0),
                            (dy, p.y, lo.y - half.1, hi.y + half.1),
                        ]
                        .into_iter()
                        .filter(|(d, ..)| d.abs() > 1e-3)
                        .map(|(d, p, lo, hi)| (if d > 0. { hi } else { lo } - p) / d)
                        .fold(f32::INFINITY, f32::min)
                    })
                    .unwrap_or(0.)
                    .max(base);
                Some((
                    locant.as_str(),
                    Point::new(p.x + dx * offset, p.y + dy * offset),
                ))
            })
            .collect()
    }
    fn hit(&self, p: Point, bounds: Rectangle) -> Option<reshiki::templates::Anchor> {
        let camera = self.camera(bounds);
        let p = camera.world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
        self.document
            .nearest(p, 8. / camera.zoom)
            .map(reshiki::templates::Anchor::Atom)
            .or_else(|| {
                reshiki::editing::nearest_bond(self.document, p, 6. / camera.zoom)
                    .and_then(|i| self.document.bonds.get(i))
                    .map(|b| reshiki::templates::Anchor::Bond(b.a, b.b))
            })
    }
}
impl canvas::Program<reshiki::templates::Anchor> for TemplateAnchorPreview<'_> {
    type State = Option<reshiki::templates::Anchor>;
    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<reshiki::templates::Anchor>> {
        let p = match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => Some(*position),
            _ => cursor.position(),
        };
        let hit = p
            .filter(|p| bounds.contains(*p))
            .and_then(|p| self.hit(p, bounds));
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                hit.map(|anchor| Action::publish(anchor).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                if *state != hit {
                    *state = hit;
                    Some(Action::request_redraw())
                } else {
                    None
                }
            }
            _ => None,
        }
    }
    fn mouse_interaction(
        &self,
        _: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor
            .position()
            .filter(|p| bounds.contains(*p))
            .and_then(|p| self.hit(p, bounds))
            .is_some()
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame =
            layered::Frame::new(renderer, bounds.size()).with_canvas(self.document.canvas_theme);
        let camera = self.camera(bounds);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
        draw_document(&mut frame, self.document, camera, bounds);
        for (locant, position) in self.locant_labels(camera, bounds) {
            frame.fill_text(canvas::Text {
                content: locant.into(),
                position,
                size: 9.into(),
                color: Color::from_rgba8(110, 116, 120, 0.8),
                align_x: iced::advanced::text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            });
        }
        for (anchor, color) in [
            (Some(self.anchor), Color::from_rgb8(17, 126, 108)),
            (*state, Color::from_rgba8(17, 126, 108, 0.45)),
        ] {
            match anchor {
                Some(reshiki::templates::Anchor::Atom(id)) => {
                    if let Some(a) = self.document.atom(id) {
                        frame.stroke(
                            &Path::circle(camera.screen(a.position, bounds), 9.),
                            Stroke::default().with_color(color).with_width(2.),
                        );
                    }
                }
                Some(reshiki::templates::Anchor::Bond(a, b)) => {
                    if let (Some(a), Some(b)) = (self.document.atom(a), self.document.atom(b)) {
                        frame.stroke(
                            &Path::line(
                                camera.screen(a.position, bounds),
                                camera.screen(b.position, bounds),
                            ),
                            Stroke::default().with_color(color).with_width(5.),
                        );
                    }
                }
                _ => {}
            }
        }
        frame.finish()
    }
}

pub struct ArrowPreview {
    pub arrow: reshiki::document::Arrow,
}
impl canvas::Program<crate::app::Message> for ArrowPreview {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = layered::Frame::new(renderer, bounds.size()).with_theme(theme);
        let mut doc = Document::default();
        doc.arrows.push(self.arrow.clone());
        let (lo, hi) = self.arrow.bounds();
        let camera = Camera {
            center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
            zoom: ((bounds.width - 22.) / (hi.x - lo.x).max(1.))
                .min((bounds.height - 18.) / (hi.y - lo.y).max(1.))
                .min(1.4),
        };
        draw_document(&mut frame, &doc, camera, bounds);
        frame.finish()
    }
}

/// The inspector uses the same geometry and phase fills as the drawing/export.
pub struct ScientificPreview(pub reshiki::graphics::Graphic);
impl canvas::Program<crate::app::Message> for ScientificPreview {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        // The preview's canvas follows the interface, so a shaded phase keeps
        // its light highlight there as on the drawing.
        let canvas_theme = if crate::appearance::is_dark(theme) {
            reshiki::canvas_theme::CanvasTheme::Dark
        } else {
            reshiki::canvas_theme::CanvasTheme::Light
        };
        let mut frame = layered::Frame::new(renderer, bounds.size()).with_canvas(canvas_theme);
        let (lo, hi) = self.0.bounds();
        let camera = Camera {
            center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
            zoom: ((bounds.width - 24.) / (hi.x - lo.x).max(1.))
                .min((bounds.height - 20.) / (hi.y - lo.y).max(1.))
                .min(1.4),
        };
        let doc = Document {
            graphics: vec![self.0.clone()],
            canvas_theme,
            ..Document::default()
        };
        draw_document(&mut frame, &doc, camera, bounds);
        frame.finish()
    }
}

/// The geometry of a read-only preview, kept until its drawing, its size or
/// the loaded fonts change. Without it every frame builds the preview again.
#[derive(Default)]
pub struct PreviewState(std::cell::RefCell<Option<PreviewCache>>);
struct PreviewCache {
    document: Document,
    focus: Option<(World, World)>,
    size: iced::Size,
    margin: f32,
    fonts: usize,
    geometry: Vec<<Geometry as iced::advanced::graphics::cache::Cached>::Cache>,
}
impl PreviewState {
    fn draw(
        &self,
        document: &Document,
        focus: Option<(World, World)>,
        size: iced::Size,
        margin: f32,
        build: impl FnOnce() -> Vec<Geometry>,
    ) -> Vec<Geometry> {
        self.draw_tracked(document, focus, size, margin, build).0
    }

    /// The geometry, and whether it was built again for this frame.
    fn draw_tracked(
        &self,
        document: &Document,
        focus: Option<(World, World)>,
        size: iced::Size,
        margin: f32,
        build: impl FnOnce() -> Vec<Geometry>,
    ) -> (Vec<Geometry>, bool) {
        use iced::advanced::graphics::cache::Cached;
        let fonts = reshiki::style::font_generation();
        let mut cache = self.0.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.size == size
            && cached.margin == margin
            && cached.fonts == fonts
            && cached.focus == focus
            && &cached.document == document
        {
            return (cached.geometry.iter().map(Cached::load).collect(), false);
        }
        #[cfg(test)]
        PREVIEWS_BUILT.with(|built| built.set(built.get() + 1));
        let geometry: Vec<_> = build()
            .into_iter()
            .map(|g| g.cache(iced::advanced::graphics::cache::Group::unique(), None))
            .collect();
        let result = geometry.iter().map(Cached::load).collect();
        *cache = Some(PreviewCache {
            document: document.clone(),
            focus,
            size,
            margin,
            fonts,
            geometry,
        });
        (result, true)
    }
}
#[cfg(test)]
thread_local! {
    /// Previews built rather than served from their cache.
    pub(crate) static PREVIEWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Shared, read-only preview for palettes and reviewed drawing proposals.
pub struct DrawingPreview<'a>(pub &'a Document);
impl canvas::Program<crate::app::Message> for DrawingPreview<'_> {
    type State = PreviewState;
    fn draw(
        &self,
        state: &PreviewState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        state.draw(self.0, None, bounds.size(), 0., || {
            let mut frame =
                layered::Frame::new(renderer, bounds.size()).with_canvas(self.0.canvas_theme);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
            let (lo, hi) =
                reshiki::scene::selection_bounds(self.0, &self.0.all_ids()).unwrap_or_default();
            let camera = Camera {
                center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
                zoom: ((bounds.width - 24.) / (hi.x - lo.x).max(1.))
                    .min((bounds.height - 24.) / (hi.y - lo.y).max(1.))
                    .clamp(0.001, 1.4),
            };
            draw_document_with_minimum_stroke(&mut frame, self.0, camera, bounds, 0.6);
            frame.finish()
        })
    }
}

/// How a compare marks one kind of change, readable by its pattern as well
/// as its colour: chemistry is painted under the atoms and bonds, a move is a
/// dashed blue outline, style a dotted purple one, text a soft ochre fill.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparePaint {
    Chemical,
    Moved,
    Style,
    Text,
    Reaction,
    Added,
    Unverified,
}

#[cfg(not(target_arch = "wasm32"))]
impl ComparePaint {
    /// The stroke colour; fills use it lighter.
    pub fn color(self) -> Color {
        let [r, g, b] = match self {
            Self::Chemical => [224, 123, 58],
            Self::Moved => [59, 111, 208],
            Self::Style => [125, 79, 196],
            Self::Text => [198, 154, 26],
            Self::Reaction => [184, 64, 143],
            Self::Added => [47, 140, 82],
            Self::Unverified => [128, 132, 130],
        };
        Color::from_rgb8(r, g, b)
    }
    fn fill(self) -> Option<Color> {
        match self {
            Self::Chemical => Some(Color::from_rgba8(240, 140, 70, 0.4)),
            Self::Text => Some(Color::from_rgba8(240, 200, 80, 0.3)),
            _ => None,
        }
    }
    fn dash(self) -> &'static [f32] {
        match self {
            Self::Moved => &[6., 4.],
            Self::Style => &[2., 3.],
            Self::Unverified => &[3., 3.],
            _ => &[],
        }
    }
}

/// Where a compare mark goes, in drawing coordinates.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ComparePlace {
    /// Around objects, padded.
    Box(World, World),
    Atom(World),
    Bond(World, World),
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompareMark {
    pub paint: ComparePaint,
    /// A chemistry change, for the Chemistry and Layout filters.
    pub chemistry: bool,
    pub place: ComparePlace,
}

/// How large a compare pane of `size` draws `frame`.
#[cfg(not(target_arch = "wasm32"))]
pub fn compare_zoom(size: iced::Size, (lo, hi): (World, World)) -> f32 {
    ((size.width - 24.) / (hi.x - lo.x).max(1.))
        .min((size.height - 24.) / (hi.y - lo.y).max(1.))
        .clamp(0.001, 1.4)
}

/// One side of a compare: `doc` fitted into `frame`, which both sides share
/// so they line up, with the marks of the changes shown drawn over and under
/// it. The marks are a layer of their own: the drawing, and its own
/// highlights, are drawn as they are.
#[cfg(not(target_arch = "wasm32"))]
pub struct ComparePreview<'a> {
    pub doc: &'a Document,
    pub marks: &'a [CompareMark],
    /// Which marks show: chemistry, and layout.
    pub show: (bool, bool),
    /// The change pointed at, outlined wherever its objects are.
    pub selected: Option<(World, World)>,
    pub frame: (World, World),
}
#[cfg(not(target_arch = "wasm32"))]
impl canvas::Program<crate::app::Message> for ComparePreview<'_> {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame =
            layered::Frame::new(renderer, bounds.size()).with_canvas(self.doc.canvas_theme);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
        let (lo, hi) = self.frame;
        let camera = Camera {
            center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
            zoom: compare_zoom(bounds.size(), self.frame),
        };
        let shown = |mark: &&CompareMark| {
            if mark.chemistry {
                self.show.0
            } else {
                self.show.1
            }
        };
        let rectangle = |a: World, b: World, pad: f32| {
            let (a, b) = (camera.screen(a, bounds), camera.screen(b, bounds));
            let corner = Point::new(a.x.min(b.x) - pad, a.y.min(b.y) - pad);
            let size = iced::Size::new((b.x - a.x).abs() + 2. * pad, (b.y - a.y).abs() + 2. * pad);
            Path::rounded_rectangle(corner, size, 6.0.into())
        };
        // Paint under the drawing: changed atoms and bonds, and text.
        let radius = (camera.zoom * 9.).clamp(4., 14.);
        for mark in self.marks.iter().filter(shown) {
            let Some(fill) = mark.paint.fill() else {
                continue;
            };
            match mark.place {
                ComparePlace::Atom(at) => {
                    frame.fill(&Path::circle(camera.screen(at, bounds), radius), fill);
                }
                ComparePlace::Bond(a, b) => frame.stroke(
                    &Path::line(camera.screen(a, bounds), camera.screen(b, bounds)),
                    Stroke::default()
                        .with_color(fill)
                        .with_width(radius * 1.2)
                        .with_line_cap(canvas::LineCap::Round),
                ),
                ComparePlace::Box(a, b) => frame.fill(&rectangle(a, b, 4.), fill),
            }
        }
        draw_document_with_minimum_stroke(&mut frame, self.doc, camera, bounds, 0.6);
        // Outlines over it.
        for mark in self.marks.iter().filter(shown) {
            let ComparePlace::Box(a, b) = mark.place else {
                continue;
            };
            frame.stroke(
                &rectangle(a, b, 4.),
                Stroke {
                    line_dash: canvas::LineDash {
                        segments: mark.paint.dash(),
                        offset: 0,
                    },
                    ..Stroke::default()
                        .with_color(mark.paint.color())
                        .with_width(1.6)
                },
            );
        }
        if let Some((a, b)) = self.selected {
            frame.stroke(
                &rectangle(a, b, 9.),
                Stroke::default()
                    .with_color(Color::from_rgb8(31, 107, 75))
                    .with_width(2.5),
            );
        }
        frame.finish()
    }
}

/// A compare pane's frame, drawn over it: its colour on light and dark
/// themes, dashed or solid.
#[cfg(not(target_arch = "wasm32"))]
pub struct CompareFrame {
    pub colors: [Color; 2],
    pub dashed: bool,
}
#[cfg(not(target_arch = "wasm32"))]
impl canvas::Program<crate::app::Message> for CompareFrame {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = layered::Frame::new(renderer, bounds.size());
        let [light, dark] = self.colors;
        let color = if crate::appearance::is_dark(theme) {
            dark
        } else {
            light
        };
        let (width, dash): (f32, &[f32]) = if self.dashed {
            (1.5, &[5., 4.])
        } else {
            (2.5, &[])
        };
        let inset = width / 2.;
        let path = Path::rounded_rectangle(
            Point::new(inset, inset),
            iced::Size::new(bounds.width - width, bounds.height - width),
            9.0.into(),
        );
        frame.stroke(
            &path,
            Stroke {
                line_dash: canvas::LineDash {
                    segments: dash,
                    offset: 0,
                },
                ..Stroke::default().with_color(color).with_width(width)
            },
        );
        frame.finish()
    }
}

/// A legend swatch: the mark of `0` on a small patch.
#[cfg(not(target_arch = "wasm32"))]
pub struct CompareSwatch(pub ComparePaint);
#[cfg(not(target_arch = "wasm32"))]
impl canvas::Program<crate::app::Message> for CompareSwatch {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = layered::Frame::new(renderer, bounds.size());
        let path = Path::rounded_rectangle(
            Point::new(1., 1.),
            iced::Size::new(bounds.width - 2., bounds.height - 2.),
            3.0.into(),
        );
        if let Some(fill) = self.0.fill() {
            frame.fill(&path, fill);
        }
        frame.stroke(
            &path,
            Stroke {
                line_dash: canvas::LineDash {
                    segments: self.0.dash(),
                    offset: 0,
                },
                ..Stroke::default().with_color(self.0.color()).with_width(1.5)
            },
        );
        frame.finish()
    }
}

/// Palette strokes remain legible even when a large structure is fitted into a tile.
pub struct PalettePreview(pub Document);
impl canvas::Program<crate::app::Message> for PalettePreview {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = layered::Frame::new(renderer, bounds.size()).with_theme(theme);
        let (lo, hi) =
            reshiki::scene::selection_bounds(&self.0, &self.0.all_ids()).unwrap_or_default();
        let camera = Camera {
            center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
            zoom: ((bounds.width - 14.) / (hi.x - lo.x).max(1.))
                .min((bounds.height - 14.) / (hi.y - lo.y).max(1.))
                .clamp(0.001, 1.4),
        };
        draw_document_with_minimum_stroke(&mut frame, &self.0, camera, bounds, 1.5);
        frame.finish()
    }
}

pub struct OwnedDrawingPreview(pub Document);
impl canvas::Program<crate::app::Message> for OwnedDrawingPreview {
    type State = PreviewState;
    fn draw(
        &self,
        state: &PreviewState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        DrawingPreview(&self.0).draw(state, renderer, theme, bounds, cursor)
    }
}

#[cfg(test)]
mod equipment_thumbnail_tests {
    use super::{Document, World, equipment_card_primitives, equipment_thumbnail_camera};
    use iced::{Rectangle, Size};
    use reshiki::equipment::{builtin, placed};

    fn piece_doc(id: &str) -> Document {
        let mut doc = Document::default();
        let def = builtin::find(id).unwrap();
        let mm = placed::world_per_mm(&doc, placed::DEFAULT_PT_PER_MM);
        let g = placed::graphic(1, def, World::default(), mm);
        doc.graphics.push(g);
        doc
    }

    fn aspect(prims: &[reshiki::scene::Primitive]) -> (f32, f32) {
        let (lo, hi) = super::tight_card_bounds(prims);
        ((hi.x - lo.x).max(0.01), (hi.y - lo.y).max(0.01))
    }

    #[test]
    fn card_pens_match_across_scales_without_changing_the_placed_drawing() {
        use reshiki::scene::Primitive;

        let bounds = Rectangle::new(iced::Point::ORIGIN, Size::new(76., 92.));
        for id in [
            "reshiki/keck-clip-10",
            "reshiki/beaker",
            "reshiki/liebig-29",
        ] {
            let doc = piece_doc(id);
            let before = reshiki::scene::svg(&doc);
            let mut card = equipment_card_primitives(&doc);
            let camera = equipment_thumbnail_camera(&card, bounds);
            super::equipment_card_strokes(&mut card, camera.zoom);
            let mut outlines = 0;
            for p in card {
                if let Primitive::Path { style, .. } = p {
                    let width = style.width() * camera.zoom;
                    // Glass fills cover the inner half of their outline.
                    if width > 1.1 {
                        outlines += 1;
                        assert!(
                            (width - 1.5).abs() < 0.01 || (width - 3.).abs() < 0.01,
                            "{id}"
                        );
                    }
                }
            }
            assert!(outlines > 0, "{id}");
            assert_eq!(reshiki::scene::svg(&doc), before);
        }
    }

    #[test]
    fn needle_thin_vertical_and_horizontal_pieces_rotate_diagonally_in_cards() {
        let tall = piece_doc("reshiki/nmr-tube");
        let raw_tall = placed::card_primitives(tall.graphics.first().unwrap(), tall.canvas_theme);
        let (rw, rh) = aspect(&raw_tall);
        assert!(
            rh > rw * 8.0,
            "expected needle-thin vertical piece ({rw} x {rh})"
        );
        let (cw, ch) = aspect(&equipment_card_primitives(&tall));
        assert!(
            cw > rw * 2.0,
            "diagonal framing should widen tall piece ({cw} vs {rw})"
        );
        assert!(
            ch < rh,
            "diagonal framing should shorten tall piece ({ch} vs {rh})"
        );

        let wide = piece_doc("reshiki/compression-tube-120-1-4");
        let raw_wide = placed::card_primitives(wide.graphics.first().unwrap(), wide.canvas_theme);
        let (ww, wh) = aspect(&raw_wide);
        assert!(
            ww > wh * 5.0,
            "expected needle-thin horizontal piece ({ww} x {wh})"
        );
        let (_, ch) = aspect(&equipment_card_primitives(&wide));
        assert!(
            ch > wh * 2.0,
            "diagonal framing should heighten wide piece ({ch} vs {wh})"
        );
    }

    #[test]
    fn ordinary_piece_stays_upright_camera_clamps_small_parts_and_non_equipment_falls_back() {
        let flask = piece_doc("reshiki/rbf-100-15");
        let raw = placed::card_primitives(flask.graphics.first().unwrap(), flask.canvas_theme);
        let card = equipment_card_primitives(&flask);
        assert_eq!(aspect(&raw), aspect(&card));

        let tiny = piece_doc("reshiki/keck-clip-10");
        let tiny_prims = equipment_card_primitives(&tiny);
        let card_bounds = Rectangle::new(iced::Point::ORIGIN, Size::new(76.0, 92.0));
        let tiny_cam = equipment_thumbnail_camera(&tiny_prims, card_bounds);
        assert!(
            tiny_cam.zoom <= 2.2 + 1e-6 && tiny_cam.zoom > 1.0,
            "small fittings zoom in while respecting 2.2 clamp (got {})",
            tiny_cam.zoom
        );

        let mut plain = Document::default();
        plain.add_atom("C", World::new(0., 0.));
        assert!(!equipment_card_primitives(&plain).is_empty());
    }
}
