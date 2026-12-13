//! Interactive 3D viewport for ReShiki 3D Studio powered directly by ReShiki's
//! native `models3d` + `resvg` (`ModelImage`) renderer — guaranteeing visual
//! parity with ReShiki's "Show as 3D" mode (radial-gradient shading, crisp
//! CYLview Flat / Glossy looks, depth sorting, periodic crossing bonds via
//! `Model3d::with_cell`, unit cell edges, and translucent supercell repeats).
//!
//! Default ergonomics:
//! - Arrow (`Select`): Left-drag orbits 3D view, Left-click selects atom(s)
//! - `BoxSelect` (`S`/`V`) & `Lasso` (`L`): Square marquee or freehand EvenOdd lasso
//! - Middle-drag (scroll wheel click): Pans the 3D view from any tool
//! - Right-click: Opens native ReShiki context menu at cursor (never mutates atoms)
use super::icons::StudioIcon;
use super::structure::{
    ElementGeometry, FragmentKind, Lattice, RenderSceneOptions, Structure, add3, cross3, dot3,
    len3, scale3, sub3,
};
use iced::mouse;
use iced::time::Instant;
use iced::widget::canvas::{
    self, Action as CanvasAction, Fill, Frame, Geometry, LineCap, LineDash, LineJoin, Path, Stroke,
    Text, fill,
};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, Vector};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d;
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    BoxSelect,
    Lasso,
    Atom,
    AddValence,
    Bond,
    Fragment,
    Move,
    Measure,
    Erase,
}

impl Tool {
    pub(super) const ALL: [Self; 10] = [
        Self::Select,
        Self::BoxSelect,
        Self::Lasso,
        Self::Atom,
        Self::AddValence,
        Self::Bond,
        Self::Fragment,
        Self::Move,
        Self::Measure,
        Self::Erase,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Select => "Rotate / Select",
            Self::BoxSelect => "Box select",
            Self::Lasso => "Lasso select",
            Self::Atom => "Element fragment",
            Self::AddValence => "Add valence (+H)",
            Self::Bond => "Bond",
            Self::Fragment => "Functional group",
            Self::Move => "Move",
            Self::Measure => "Measure & modify",
            Self::Erase => "Erase",
        }
    }

    pub(super) fn icon(self) -> StudioIcon {
        match self {
            Self::Select => StudioIcon::Arrow,
            Self::BoxSelect => StudioIcon::BoxSelect,
            Self::Lasso => StudioIcon::Lasso,
            Self::Atom => StudioIcon::Atom,
            Self::AddValence => StudioIcon::AddValence,
            Self::Bond => StudioIcon::Bond,
            Self::Fragment => StudioIcon::Fragment,
            Self::Move => StudioIcon::Move,
            Self::Measure => StudioIcon::Measure,
            Self::Erase => StudioIcon::Erase,
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::Select => {
                "Drag: rotate 3D · Click atom: select · Middle-drag: move · Right-click: menu"
            }
            Self::BoxSelect => {
                "Drag: box select (Shift adds) · Middle-drag: move · Right-click: menu"
            }
            Self::Lasso => {
                "Drag: freehand lasso select (Shift adds) · Middle-drag: move · Right-click: menu"
            }
            Self::Atom => {
                "Click H: substitute fragment · Click atom: attach (Alt+click: replace) · Click space: depth plane"
            }
            Self::AddValence => {
                "Click any atom to add one valence H along its optimal open VSEPR direction"
            }
            Self::Bond => "Click two atoms to create or cycle bond order (1 → 2 → 3)",
            Self::Fragment => {
                "Pick a functional group in Build, then click H, an atom, or empty space to attach"
            }
            Self::Move => "Drag an atom (or selection) to reposition in the view plane",
            Self::Measure => "Click 2–4 atoms to measure & edit bond length, angle, or dihedral",
            Self::Erase => "Click an atom to delete it",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderStyle {
    BallAndStick,
    Stick,
    SpaceFilling,
    Wireframe,
}

impl RenderStyle {
    pub(super) const ALL: [Self; 4] = [
        Self::BallAndStick,
        Self::Stick,
        Self::SpaceFilling,
        Self::Wireframe,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::BallAndStick => "Ball & stick",
            Self::Stick => "Stick",
            Self::SpaceFilling => "Space-fill",
            Self::Wireframe => "Wire",
        }
    }

    pub(super) fn to_model3d_style(self) -> models3d::Style {
        match self {
            Self::BallAndStick => models3d::Style::BallStick,
            Self::Stick => models3d::Style::Stick,
            Self::SpaceFilling => models3d::Style::SpaceFilling,
            Self::Wireframe => models3d::Style::Wireframe,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelMode {
    None,
    Heteroatoms,
    Elements,
    Indices,
}

impl LabelMode {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::Heteroatoms => "Hetero",
            Self::Elements => "All",
            Self::Indices => "#Idx",
        }
    }

    pub(super) fn to_model3d_labels(self) -> models3d::Labels {
        match self {
            Self::None | Self::Indices => models3d::Labels::None,
            Self::Heteroatoms => models3d::Labels::Heteroatoms,
            Self::Elements => models3d::Labels::All,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Camera3d {
    /// Unit quaternion `[w, x, y, z]`.
    pub rotation: [f32; 4],
    /// Relative zoom multiplier (`1.0` fits cleanly inside the viewport).
    pub zoom: f32,
    /// Pan offset in screen pixels.
    pub pan: [f32; 2],
    /// Perspective strength (`0.0` orthographic .. `0.45` perspective).
    pub perspective: f32,
}

impl Default for Camera3d {
    fn default() -> Self {
        let mut q = [1.0, 0.0, 0.0, 0.0];
        q = models3d::turn(q, -38.0, 24.0, false);
        Self {
            rotation: normalize_quat(q),
            zoom: 1.0,
            pan: [0.0, 0.0],
            perspective: 0.14,
        }
    }
}

impl Camera3d {
    /// Choose the best default camera orientation & projection for a molecule, bulk crystal, or slab.
    pub(super) fn for_structure(structure: &Structure) -> Self {
        if structure.is_slab() {
            Self::slab_default()
        } else if structure.cell.is_some() {
            Self {
                perspective: 0.0,
                ..Self::default()
            }
        } else {
            Self::default()
        }
    }

    /// Oblique crystallographic slab view (~16° above side elevation) framing the terrace layers
    /// and upright adsorbate generously without wasting space on empty vacuum.
    pub(super) fn slab_default() -> Self {
        let yaw = (12.0_f32).to_radians() * 0.5;
        let qz = [yaw.cos(), 0.0, 0.0, yaw.sin()];
        let pitch = (-74.0_f32).to_radians() * 0.5;
        let qx = [pitch.cos(), pitch.sin(), 0.0, 0.0];
        Self {
            rotation: normalize_quat(quat_mul(qx, qz)),
            zoom: 1.24,
            pan: [0.0, 6.0],
            perspective: 0.0,
        }
    }

    pub(super) fn is_ortho(&self) -> bool {
        self.perspective < 0.01
    }

    /// Reset zoom and pan so the structure fits cleanly in the viewport (computing projected
    /// occupied-slab and repeated-cell bounds dynamically so slabs stay generously framed
    /// with full clearance below the top HUD).
    pub(super) fn fit(&mut self, structure: &Structure, repeat: [u8; 3], viewport: Size) {
        if structure.is_slab()
            && let Some(cell) = structure.cell
        {
            let rx_n = f64::from(repeat[0].clamp(1, 4));
            let ry_n = f64::from(repeat[1].clamp(1, 4));
            let rz_n = f64::from(repeat[2].clamp(1, 4));
            let mut corners = Vec::with_capacity(8);
            for ix in [0.0, rx_n] {
                for iy in [0.0, ry_n] {
                    for iz in [0.0, rz_n] {
                        corners.push(cell.cartesian([ix, iy, iz]));
                    }
                }
            }
            let cell_mid = cell.cartesian([rx_n * 0.5, ry_n * 0.5, rz_n * 0.5]);
            let mut reach = 2.0_f64;
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for &c in &corners {
                let rel = sub3(c, cell_mid);
                reach = reach.max(len3(rel));
                let r = self.rotate_vec(rel);
                min_x = min_x.min(r[0]);
                max_x = max_x.max(r[0]);
                min_y = min_y.min(r[1]);
                max_y = max_y.max(r[1]);
            }
            let mut occ_min_y = f64::INFINITY;
            let mut occ_max_y = f64::NEG_INFINITY;
            for atom in &structure.atoms {
                let rel = sub3(atom.xyz, cell_mid);
                reach = reach.max(len3(rel));
                let r = self.rotate_vec(rel);
                occ_min_y = occ_min_y.min(r[1]);
                occ_max_y = occ_max_y.max(r[1]);
            }
            let vw = f64::from(viewport.width.max(480.0));
            let vh = f64::from(viewport.height.max(360.0));
            let avail = (vw - 72.0).min(vh - 96.0).max(160.0);
            // Match `models3d` base fit scale (`0.44 * avail / reach` px per Å).
            let base_px_per_ang = (0.44 * avail / reach).max(1.0);
            let span_x = (max_x - min_x).max(1.0);
            let span_y = (max_y - min_y).max(1.0);
            let zoom_w = (vw - 96.0) / (span_x * base_px_per_ang);
            let zoom_h = (vh - 106.0) / (span_y * base_px_per_ang);
            let zoom = zoom_w.min(zoom_h).clamp(1.0, 1.52);
            let px_per_ang = base_px_per_ang * zoom;
            // Bias toward centering the occupied slab and adsorbate while keeping the top cell edge
            // below the top HUD and the bottom vertex above the footer.
            let desired_cy_ang = if occ_min_y.is_finite() && occ_max_y.is_finite() {
                0.65 * (occ_min_y + occ_max_y) * 0.5 + 0.35 * (min_y + max_y) * 0.5
            } else {
                (min_y + max_y) * 0.5
            };
            let ideal_pan_y = desired_cy_ang * px_per_ang;
            let min_pan_y = 62.0 - vh * 0.5 + max_y * px_per_ang;
            let max_pan_y = (vh - 44.0) - vh * 0.5 + min_y * px_per_ang;
            let pan_y = if min_pan_y <= max_pan_y {
                ideal_pan_y.clamp(min_pan_y, max_pan_y)
            } else {
                0.5 * (min_pan_y + max_pan_y)
            };
            let pan_x = -(min_x + max_x) * 0.5 * px_per_ang;
            self.zoom = zoom as f32;
            self.pan = [pan_x as f32, pan_y as f32];
        } else {
            self.pan = [0.0, 0.0];
            self.zoom = 1.0;
        }
    }

    pub(super) fn look_along_direction(&mut self, dir: [f64; 3]) {
        let l = len3(dir);
        if l < 1e-8 {
            return;
        }
        let target = scale3(dir, 1.0 / l);
        let z_axis = [0.0_f64, 0.0, 1.0];
        let d = dot3(target, z_axis).clamp(-1.0, 1.0);
        if d > 0.9999 {
            self.rotation = [1.0, 0.0, 0.0, 0.0];
            return;
        }
        if d < -0.9999 {
            self.rotation = [0.0, 0.0, 1.0, 0.0];
            return;
        }
        let axis = cross3(target, z_axis);
        let axis_len = len3(axis).max(1e-9);
        let angle = d.acos();
        let half = (angle * 0.5) as f32;
        let s = half.sin() / (axis_len as f32);
        self.rotation = normalize_quat([
            half.cos(),
            (axis[0] as f32) * s,
            (axis[1] as f32) * s,
            (axis[2] as f32) * s,
        ]);
    }

    pub(super) fn rotate_vec(&self, v: [f64; 3]) -> [f64; 3] {
        quat_rotate(self.rotation, v)
    }

    pub(super) fn unrotate_vec(&self, v: [f64; 3]) -> [f64; 3] {
        let [w, x, y, z] = self.rotation;
        quat_rotate([w, -x, -y, -z], v)
    }
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n > 1e-6 {
        [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

fn quat_rotate(q: [f32; 4], v: [f64; 3]) -> [f64; 3] {
    let [w, qx, qy, qz] = q.map(f64::from);
    let u = [qx, qy, qz];
    let t = scale3(cross3(u, v), 2.0);
    add3(v, add3(scale3(t, w), cross3(u, t)))
}

#[derive(Debug, Clone, Copy, Default)]
struct ClickMods {
    additive: bool,
    alt: bool,
}

#[derive(Debug, Clone)]
pub enum ViewportEvent {
    Orbit(f32, f32, bool),
    EndOrbit,
    Pan(f32, f32),
    Zoom(f32),
    ClickAtom {
        index: usize,
        additive: bool,
        alt: bool,
    },
    DoubleClickAtom {
        index: usize,
        additive: bool,
        triple: bool,
    },
    ClickEmpty {
        world: [f64; 3],
        snap_anchor: Option<usize>,
        additive: bool,
    },
    ClickAdsorptionSite(usize),
    ContextMenu {
        pos: Point,
        atom: Option<usize>,
    },
    SelectRegion {
        indices: Vec<usize>,
        additive: bool,
    },
    HoverAtom(Option<usize>),
    BeginAtomDrag {
        index: usize,
    },
    DragAtom {
        index: usize,
        delta_world: [f64; 3],
    },
    EndAtomDrag,
}

#[derive(Debug, Clone)]
enum DragMode {
    Pending { pan: bool, press_mods: ClickMods },
    Orbit,
    Pan,
    MoveAtom(usize),
    BoxSelect { start: Point, current: Point },
    LassoSelect { points: Vec<Point> },
    RightPending,
}

/// Cached native ReShiki 3D scene (`ModelImage` + exact projected atom positions & radii).
#[derive(Clone, Debug)]
struct CachedNativeScene {
    key: u64,
    image: crate::canvas::ModelImage,
    image_1x: crate::canvas::ModelImage,
    lo: reshiki::document::Point,
    hi: reshiki::document::Point,
    image_lo: reshiki::document::Point,
    atom_pos: Vec<reshiki::document::Point>,
    atom_z: Vec<f32>,
    atom_radius: Vec<f32>,
    center: [f64; 3],
    reach: f32,
    units_per_angstrom: f32,
}

impl CachedNativeScene {
    fn screen_transform(&self, bounds: Rectangle, camera: &Camera3d) -> (Point, f32) {
        let span_x = (self.hi.x - self.lo.x).max(1.0);
        let span_y = (self.hi.y - self.lo.y).max(1.0);
        let avail_w = (bounds.width - 72.0).max(80.0);
        let avail_h = (bounds.height - 96.0).max(80.0);
        let mut base_fit = (avail_w / span_x).min(avail_h / span_y);
        // Prevent a tiny 1-atom or diatomic structure from inflating to a 300px sphere that
        // leaves no room around it for building new fragments.
        let max_base_px_per_ang = 68.0_f32;
        if self.units_per_angstrom > 0.01 {
            base_fit = base_fit.min(max_base_px_per_ang / self.units_per_angstrom);
        }
        // Tiled drawing renders only visible <= 512px tiles, so high zoom stays sharp & flicker-free.
        let px_per_unit = (base_fit * camera.zoom).clamp(0.15, 64.0);
        let origin = Point::new(
            bounds.width * 0.5 + camera.pan[0] - span_x * 0.5 * px_per_unit,
            bounds.height * 0.5 + camera.pan[1] - span_y * 0.5 * px_per_unit,
        );
        (origin, px_per_unit)
    }

    fn atom_screen(
        &self,
        idx: usize,
        origin: Point,
        px_per_unit: f32,
    ) -> Option<(Point, f32, f32)> {
        let p = self.atom_pos.get(idx)?;
        let z = self.atom_z.get(idx).copied().unwrap_or(0.0);
        let r = self.atom_radius.get(idx).copied().unwrap_or(5.0);
        Some((
            Point::new(
                origin.x + (p.x - self.lo.x) * px_per_unit,
                origin.y + (p.y - self.lo.y) * px_per_unit,
            ),
            (r * px_per_unit).max(3.5),
            z,
        ))
    }

    fn perspective_factor(&self, camera: &Camera3d, rot_z: f64) -> f64 {
        if camera.perspective > 0.005 {
            let cam_z =
                f64::from(self.reach * (1.2 + 9.0 * (1.0 - camera.perspective.clamp(0.0, 0.45))));
            cam_z / (cam_z - rot_z).max(0.25)
        } else {
            1.0
        }
    }

    /// Project any arbitrary 3D world point (Å) using the exact same camera & scale as native `models3d`.
    fn project_world(
        &self,
        xyz: [f64; 3],
        camera: &Camera3d,
        origin: Point,
        px_per_unit: f32,
    ) -> (Point, f32) {
        let rel = camera.rotate_vec(sub3(xyz, self.center));
        let f = self.perspective_factor(camera, rel[2]) as f32;
        let cx = (self.lo.x + self.hi.x) * 0.5;
        let cy = (self.lo.y + self.hi.y) * 0.5;
        let dx = cx + (rel[0] as f32) * self.units_per_angstrom * f;
        let dy = cy - (rel[1] as f32) * self.units_per_angstrom * f;
        (
            Point::new(
                origin.x + (dx - self.lo.x) * px_per_unit,
                origin.y + (dy - self.lo.y) * px_per_unit,
            ),
            rel[2] as f32,
        )
    }

    /// Exact inverse of `project_world` onto the camera-facing plane at depth `rot_z` (Å).
    fn unproject_to_depth(
        &self,
        screen: Point,
        rot_z: f64,
        camera: &Camera3d,
        origin: Point,
        px_per_unit: f32,
    ) -> [f64; 3] {
        let cx = (self.lo.x + self.hi.x) * 0.5;
        let cy = (self.lo.y + self.hi.y) * 0.5;
        let center_screen = Point::new(
            origin.x + (cx - self.lo.x) * px_per_unit,
            origin.y + (cy - self.lo.y) * px_per_unit,
        );
        let f = self.perspective_factor(camera, rot_z);
        let px_per_ang = (f64::from(self.units_per_angstrom * px_per_unit) * f).max(1e-3);
        let rx = f64::from(screen.x - center_screen.x) / px_per_ang;
        let ry = f64::from(-(screen.y - center_screen.y)) / px_per_ang;
        add3(self.center, camera.unrotate_vec([rx, ry, rot_z]))
    }
}

#[derive(Default)]
pub struct ViewportState {
    drag: Option<DragMode>,
    pressed_button: Option<mouse::Button>,
    last_pos: Option<Point>,
    press_pos: Option<Point>,
    cursor_pos: Option<Point>,
    moved: bool,
    modifiers: iced::keyboard::Modifiers,
    last_click: Option<(Instant, usize, Point, u8)>,
    scene_cache: RefCell<Option<CachedNativeScene>>,
}

pub(super) struct Viewport<'a> {
    pub structure: &'a Structure,
    pub state_id: u64,
    pub image_owner: u64,
    pub compute_result_rev: u64,
    pub preview_frame_id: Option<usize>,
    pub preview_coords: Option<&'a [[f64; 3]]>,
    pub mode_displacement: Option<(&'a [[f64; 3]], f64)>,
    pub preview_cell: Option<Lattice>,
    pub camera: Camera3d,
    pub selection: &'a [usize],
    pub hover: Option<usize>,
    pub bond_anchor: Option<usize>,
    pub tool: Tool,
    pub active_element: &'a str,
    pub active_geometry: ElementGeometry,
    pub active_fragment: FragmentKind,
    pub render_style: RenderStyle,
    pub look: models3d::Look,
    pub label_mode: LabelMode,
    pub repeat: [u8; 3],
    pub copy_opacity: f32,
    pub show_cell: bool,
    pub show_hydrogens: bool,
    pub show_polyhedra: bool,
    pub adsorption_sites: std::sync::Arc<[reshiki::materials3d::SurfaceSite]>,
    pub miller_preview: Option<(i32, i32, i32)>,
    pub adsorbate_preview: Option<([f64; 3], [f64; 3], String)>,
    pub suppress_placement_ghost: bool,
    pub force_vectors: Option<&'a [[f64; 3]]>,
    pub canvas_theme: CanvasTheme,
    pub color_theme: ColorTheme,
}

/// Depth-guided placement result shared identically by ghost preview and click commit.
struct EmptyPlacement {
    world: [f64; 3],
    anchor_world: [f64; 3],
    snap_anchor: Option<usize>,
}

impl Viewport<'_> {
    fn active_cell(&self) -> Option<Lattice> {
        self.preview_cell.or(self.structure.cell)
    }

    fn effective_show_hydrogens(&self) -> bool {
        self.show_hydrogens || self.structure.atoms.iter().all(|a| a.element == "H")
    }

    fn atom_xyz(&self, idx: usize) -> Option<[f64; 3]> {
        let position = self
            .preview_coords
            .and_then(|coords| coords.get(idx).copied())
            .or_else(|| self.structure.atoms.get(idx).map(|atom| atom.xyz))?;
        Some(
            self.mode_displacement
                .and_then(|(vectors, amplitude)| {
                    vectors
                        .get(idx)
                        .map(|&v| add3(position, scale3(v, amplitude)))
                })
                .unwrap_or(position),
        )
    }

    fn draw_pick_order(
        &self,
        frame: &mut Frame,
        scene: &CachedNativeScene,
        origin: Point,
        scale: f32,
        accent: Color,
        labels: [Option<Rectangle>; 2],
    ) {
        const RADIUS: f32 = 8.0;
        let size = frame.size();
        let show_h = self.effective_show_hydrogens();
        let visible = self
            .structure
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, atom)| {
                if !show_h && atom.element == "H" {
                    return None;
                }
                let (point, radius, _) = scene.atom_screen(i, origin, scale)?;
                let label_width = match self.label_mode {
                    LabelMode::Indices => {
                        let symbol_len = atom.isotope.map_or(atom.element.len(), |_| {
                            atom.display_symbol().chars().count()
                        });
                        (symbol_len + (i + 1).ilog10() as usize + 1) as f32 * 5.0
                    }
                    LabelMode::Elements | LabelMode::Heteroatoms => 12.0,
                    LabelMode::None => 0.0,
                };
                Some((point, radius.max(label_width)))
            })
            .collect::<Vec<_>>();
        let mut badges: Vec<Point> = Vec::with_capacity(self.selection.len());
        for (order, &index) in self.selection.iter().enumerate() {
            if !show_h
                && self
                    .structure
                    .atoms
                    .get(index)
                    .is_some_and(|atom| atom.element == "H")
            {
                continue;
            }
            let Some((center, radius, _)) = scene.atom_screen(index, origin, scale) else {
                continue;
            };
            if center.x + radius < 0.0
                || center.x - radius > size.width
                || center.y + radius < 0.0
                || center.y - radius > size.height
            {
                continue;
            }

            let mut best = None;
            for distance in [radius.max(20.0) + 10.0, radius.max(20.0) + 25.0] {
                for (x, y) in [
                    (1., -1.),
                    (-1., -1.),
                    (1., 1.),
                    (-1., 1.),
                    (0., -1.),
                    (0., 1.),
                    (1., 0.),
                    (-1., 0.),
                ] {
                    let diagonal = if x != 0. && y != 0. {
                        std::f32::consts::FRAC_1_SQRT_2
                    } else {
                        1.0
                    };
                    let point = Point::new(
                        center.x + x * diagonal * distance,
                        center.y + y * diagonal * distance,
                    );
                    if point.x < RADIUS
                        || point.x > size.width - RADIUS
                        || point.y < RADIUS
                        || point.y > size.height - RADIUS
                    {
                        continue;
                    }
                    let label_overlap = labels
                        .iter()
                        .flatten()
                        .any(|rect| rect.expand(RADIUS + 2.).contains(point));
                    let overlap = visible
                        .iter()
                        .map(|(atom, r)| (r + RADIUS + 2.0 - point.distance(*atom)).max(0.0))
                        .chain(badges.iter().map(|badge| {
                            4.0 * (2.0 * RADIUS + 3.0 - point.distance(*badge)).max(0.0)
                        }))
                        .sum::<f32>()
                        + if label_overlap { 4.0 * RADIUS } else { 0. };
                    if best.is_none_or(|(_, score)| overlap < score) {
                        best = Some((point, overlap));
                    }
                }
            }
            let Some((point, _)) = best else { continue };
            badges.push(point);
            let ink = if accent.r * 0.21 + accent.g * 0.72 + accent.b * 0.07 > 0.55 {
                Color::BLACK
            } else {
                Color::WHITE
            };
            frame.fill(&Path::circle(point, RADIUS), accent);
            frame.stroke(
                &Path::circle(point, RADIUS),
                Stroke::default()
                    .with_width(1.0)
                    .with_color(Color { a: 0.6, ..ink }),
            );
            frame.fill_text(Text {
                content: (order + 1).to_string(),
                position: point,
                color: ink,
                size: iced::Pixels(11.0),
                font: iced::Font {
                    weight: iced::font::Weight::Bold,
                    ..iced::Font::with_name(reshiki::style::ui_font_family())
                },
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }

    fn scene_key(&self, turning: bool) -> u64 {
        let mut h = DefaultHasher::new();
        // Iced reuses the same canvas state across tabs. Revisions are local to each Studio.
        self.image_owner.hash(&mut h);
        self.state_id.hash(&mut h);
        self.structure.atoms.len().hash(&mut h);
        self.structure.bonds.len().hash(&mut h);
        self.compute_result_rev.hash(&mut h);
        self.preview_frame_id.hash(&mut h);
        self.preview_coords.is_some().hash(&mut h);
        self.mode_displacement.is_some().hash(&mut h);
        self.preview_cell.is_some().hash(&mut h);
        for v in self.camera.rotation {
            v.to_bits().hash(&mut h);
        }
        self.camera.perspective.to_bits().hash(&mut h);
        (self.render_style as u8).hash(&mut h);
        (self.look as u8).hash(&mut h);
        (self.label_mode.to_model3d_labels() as u8).hash(&mut h);
        self.repeat.hash(&mut h);
        self.copy_opacity.to_bits().hash(&mut h);
        self.show_cell.hash(&mut h);
        self.show_hydrogens.hash(&mut h);
        self.canvas_theme.is_dark().hash(&mut h);
        (self.color_theme as u8).hash(&mut h);
        turning.hash(&mut h);
        h.finish()
    }

    // Native labels contain only the element. Use the Studio overlay for
    // nuclide symbols and for space-filling spheres that obscure the centers.
    fn overlay_symbols(&self) -> bool {
        self.render_style == RenderStyle::SpaceFilling
            || self.structure.atoms.iter().any(|a| a.isotope.is_some())
    }

    fn ensure_scene(&self, state: &ViewportState, turning: bool) -> Option<CachedNativeScene> {
        if self.structure.atoms.is_empty() {
            return None;
        }
        let key = self.scene_key(turning);
        if let Some(cached) = state.scene_cache.borrow().as_ref()
            && cached.key == key
        {
            return Some(cached.clone());
        }
        let displaced_coords = self.mode_displacement.map(|_| {
            self.structure
                .atoms
                .iter()
                .enumerate()
                .filter_map(|(i, _)| self.atom_xyz(i))
                .collect::<Vec<_>>()
        });
        let opts = RenderSceneOptions {
            coords_override: displaced_coords.as_deref().or(self.preview_coords),
            cell_override: self.preview_cell,
            rotation: self.camera.rotation,
            repeat: self.repeat,
            copy_opacity: self.copy_opacity,
            show_cell: self.show_cell,
            show_hydrogens: self.show_hydrogens,
            style: self.render_style.to_model3d_style(),
            look: self.look,
            labels: if self.overlay_symbols() {
                models3d::Labels::None
            } else {
                self.label_mode.to_model3d_labels()
            },
            perspective: self.camera.perspective,
            turning,
            canvas_theme: self.canvas_theme,
            color_theme: self.color_theme,
        };
        let doc = self.structure.to_reshiki_document(opts);
        let model = doc.models.first()?;
        let (lo, hi) = models3d::frame(&doc, model)?;
        // Call `models3d::primitives` directly (faster than full document `scene::primitives`).
        let mut prims = models3d::primitives(&doc);
        // Cap Studio crystallographic a/b/c cell axis labels (and their matching `Primitive::Halo`)
        // to refined UI size (~15 px fitted) and nudge them slightly outward from the cell center
        // so `c` never interrupts a cell edge or leaves an orphaned halo cutout.
        let frame_cx = (lo.x + hi.x) * 0.5;
        let frame_cy = (lo.y + hi.y) * 0.5;
        let adjust_axis_label = |p: &mut reshiki::scene::Primitive| -> bool {
            if let reshiki::scene::Primitive::Text {
                position,
                text,
                size,
                ..
            } = p
                && matches!(text.as_str(), "a" | "b" | "c")
            {
                *size = (*size).min(5.6);
                let vx = position.x - frame_cx;
                let vy = position.y - frame_cy;
                let vl = (vx * vx + vy * vy).sqrt();
                if vl > 1.0 {
                    let nudge = if text == "c" { 5.2 } else { 3.2 };
                    position.x += (vx / vl) * nudge;
                    position.y += (vy / vl) * nudge;
                }
                true
            } else {
                false
            }
        };
        for prim in &mut prims {
            if let reshiki::scene::Primitive::Halo { radius, primitives } = prim {
                let mut touched = false;
                for inner in primitives.iter_mut() {
                    if adjust_axis_label(inner) {
                        touched = true;
                    }
                }
                if touched {
                    *radius = (*radius).min(5.6 * 0.15);
                }
            } else {
                adjust_axis_label(prim);
            }
        }
        // Expand image raster bounds slightly if axis labels extend past the rotation-invariant
        // `frame` square, while keeping `lo..hi` fixed so rotation never pumps scale or center.
        let (p_lo, p_hi) = reshiki::scene::bounds(&prims);
        let image_lo =
            reshiki::document::Point::new(lo.x.min(p_lo.x - 4.0), lo.y.min(p_lo.y - 4.0));
        let image_hi =
            reshiki::document::Point::new(hi.x.max(p_hi.x + 4.0), hi.y.max(p_hi.y + 4.0));
        let image =
            crate::canvas::ModelImage::new(prims, image_lo, image_hi).owned(self.image_owner);
        let image_1x = image.clone().turning();

        let xyzs: Vec<[f32; 3]> = (0..self.structure.atoms.len())
            .filter_map(|i| self.atom_xyz(i).map(|p| p.map(|v| v as f32)))
            .collect();
        let atom_pos = models3d::project(&doc, model, &xyzs)?;
        let viewed = models3d::viewed(&doc, model);
        let atom_z: Vec<f32> = viewed.iter().map(|(_, p)| p[2]).collect();
        let reach = models3d::view_reach(&doc, model).unwrap_or(2.0).max(0.05);
        let units_per_angstrom = 0.44 * model.size / reach;

        let center = if let (Some(xyz0), Some((_, rot0))) = (self.atom_xyz(0), viewed.first()) {
            let unrot = self.camera.unrotate_vec([
                f64::from(rot0[0]),
                f64::from(rot0[1]),
                f64::from(rot0[2]),
            ]);
            sub3(xyz0, unrot)
        } else {
            self.structure.center_of_mass()
        };

        // Match native `models3d` projected perspective-scaled ball radii 1:1.
        let mut atom_radius = vec![0.25 * units_per_angstrom; self.structure.atoms.len()];
        if let Some((balls, _)) = models3d::balls_and_sticks(&doc, model) {
            let show_h = self.effective_show_hydrogens();
            let mut ball_iter = balls.into_iter();
            for (i, atom) in self.structure.atoms.iter().enumerate() {
                if !show_h && atom.element == "H" {
                    continue;
                }
                if self.render_style != RenderStyle::Wireframe
                    && let Some((_, r)) = ball_iter.next()
                    && let Some(slot) = atom_radius.get_mut(i)
                {
                    *slot = r;
                }
            }
        }

        let built = CachedNativeScene {
            key,
            image,
            image_1x,
            lo,
            hi,
            image_lo,
            atom_pos,
            atom_z,
            atom_radius,
            center,
            reach,
            units_per_angstrom,
        };
        *state.scene_cache.borrow_mut() = Some(built.clone());
        Some(built)
    }

    fn pick_atom(&self, state: &ViewportState, cursor: Point, bounds: Rectangle) -> Option<usize> {
        let turning = matches!(state.drag, Some(DragMode::Orbit | DragMode::MoveAtom(_)));
        let scene = self.ensure_scene(state, turning)?;
        let (origin, px_per_unit) = scene.screen_transform(bounds, &self.camera);
        let show_h = self.effective_show_hydrogens();

        // Pass 1: exact visible-ball hit (front-most z wins).
        let mut direct_hit: Option<(usize, f32)> = None;
        // Pass 2: soft hit margin fallback if cursor is within 4px of a small atom.
        let mut margin_hit: Option<(usize, f32)> = None;
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !show_h && atom.element == "H" {
                continue;
            }
            let Some((p, r, z)) = scene.atom_screen(i, origin, px_per_unit) else {
                continue;
            };
            let dx = cursor.x - p.x;
            let dy = cursor.y - p.y;
            let d2 = dx * dx + dy * dy;
            if d2 <= r * r {
                if direct_hit.is_none_or(|(_, bz)| z > bz) {
                    direct_hit = Some((i, z));
                }
            } else {
                let pad_r = r.max(8.5) + 4.0;
                if d2 <= pad_r * pad_r && margin_hit.is_none_or(|(_, bz)| z > bz) {
                    margin_hit = Some((i, z));
                }
            }
        }
        direct_hit.or(margin_hit).map(|(idx, _)| idx)
    }

    fn atoms_in_box(
        &self,
        state: &ViewportState,
        a: Point,
        b: Point,
        bounds: Rectangle,
    ) -> Vec<usize> {
        let Some(scene) = self.ensure_scene(state, false) else {
            return Vec::new();
        };
        let (origin, px_per_unit) = scene.screen_transform(bounds, &self.camera);
        let show_h = self.effective_show_hydrogens();
        let min_x = a.x.min(b.x);
        let max_x = a.x.max(b.x);
        let min_y = a.y.min(b.y);
        let max_y = a.y.max(b.y);
        let mut out = Vec::new();
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !show_h && atom.element == "H" {
                continue;
            }
            if let Some((p, _, _)) = scene.atom_screen(i, origin, px_per_unit)
                && p.x >= min_x
                && p.x <= max_x
                && p.y >= min_y
                && p.y <= max_y
            {
                out.push(i);
            }
        }
        out
    }

    fn atoms_in_lasso(
        &self,
        state: &ViewportState,
        polygon: &[Point],
        bounds: Rectangle,
    ) -> Vec<usize> {
        if polygon.len() < 3 {
            return Vec::new();
        }
        let Some(scene) = self.ensure_scene(state, false) else {
            return Vec::new();
        };
        let (origin, px_per_unit) = scene.screen_transform(bounds, &self.camera);
        let show_h = self.effective_show_hydrogens();
        let mut out = Vec::new();
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !show_h && atom.element == "H" {
                continue;
            }
            if let Some((p, _, _)) = scene.atom_screen(i, origin, px_per_unit)
                && point_in_polygon(p, polygon)
            {
                out.push(i);
            }
        }
        out
    }

    /// Thoughtful depth-plane calculation for placing a fragment in empty 3D space using the
    /// exact perspective inverse of `models3d`:
    /// - Empty structure → snaps directly to `[0, 0, 0]` (origin).
    /// - Selection active → camera-facing plane through the selection centroid.
    /// - Otherwise → camera-facing plane through nearest atom (within 85px) or structure centroid.
    /// - Magnetic bond snap (when a single non-saturated atom is selected and cursor is within 2.55 Å):
    ///   Elements follow the cursor. Fragments follow the open valence direction.
    fn compute_empty_placement(
        &self,
        state: &ViewportState,
        cursor: Point,
        bounds: Rectangle,
    ) -> EmptyPlacement {
        if self.structure.atoms.is_empty() {
            return EmptyPlacement {
                world: [0.0, 0.0, 0.0],
                anchor_world: [0.0, 0.0, 0.0],
                snap_anchor: None,
            };
        }
        let Some(scene) = self.ensure_scene(state, false) else {
            return EmptyPlacement {
                world: [0.0, 0.0, 0.0],
                anchor_world: [0.0, 0.0, 0.0],
                snap_anchor: None,
            };
        };
        let (origin, px_per_unit) = scene.screen_transform(bounds, &self.camera);
        let show_h = self.effective_show_hydrogens();

        let mut anchor_world = if !self.selection.is_empty() {
            let mut sum = [0.0; 3];
            let mut cnt = 0usize;
            for &idx in self.selection {
                if let Some(xyz) = self.atom_xyz(idx) {
                    sum = add3(sum, xyz);
                    cnt += 1;
                }
            }
            if cnt > 0 {
                scale3(sum, 1.0 / (cnt as f64))
            } else {
                scene.center
            }
        } else {
            let mut nearest: Option<(usize, f32)> = None;
            for (i, atom) in self.structure.atoms.iter().enumerate() {
                if !show_h && atom.element == "H" {
                    continue;
                }
                if let Some((p, _, _)) = scene.atom_screen(i, origin, px_per_unit) {
                    let dist = p.distance(cursor);
                    if dist < 85.0 && nearest.is_none_or(|(_, d)| dist < d) {
                        nearest = Some((i, dist));
                    }
                }
            }
            nearest
                .and_then(|(idx, _)| self.atom_xyz(idx))
                .unwrap_or(scene.center)
        };

        let anchor_rot = self.camera.rotate_vec(sub3(anchor_world, scene.center));
        let mut world =
            scene.unproject_to_depth(cursor, anchor_rot[2], &self.camera, origin, px_per_unit);

        let mut snap_anchor = None;
        if self.selection.len() == 1
            && let Some(&sel_idx) = self.selection.first()
            && let Some(sel_atom) = self.structure.atoms.get(sel_idx)
            && let Some(sel_xyz) = self.atom_xyz(sel_idx)
        {
            let diff = sub3(world, sel_xyz);
            let dist = len3(diff);
            let order = self.active_geometry.attach_bond_order(self.active_element);
            let can_snap = match self.tool {
                Tool::Fragment => self
                    .structure
                    .fragment_attachment_error(sel_idx, self.active_fragment)
                    .is_none(),
                Tool::Atom => {
                    sel_atom.element == "H"
                        || self
                            .structure
                            .attachment_valence(sel_idx)
                            .is_none_or(|r| r >= i32::from(order))
                }
                _ => false,
            };
            if can_snap && dist > 0.35 && dist <= 2.55 {
                if sel_atom.element == "H" {
                    world = sel_xyz;
                } else if self.tool == Tool::Fragment {
                    let direction = self.structure.best_open_valence_dir(sel_idx);
                    let offset = self.active_fragment.attachment_offset(&sel_atom.element);
                    world = add3(sel_xyz, scale3(direction, offset));
                } else {
                    let ideal = Structure::ideal_attach_distance(
                        &sel_atom.element,
                        self.active_element,
                        order,
                    );
                    world = add3(sel_xyz, scale3(diff, ideal / dist));
                }
                anchor_world = sel_xyz;
                snap_anchor = Some(sel_idx);
            }
        }

        EmptyPlacement {
            world,
            anchor_world,
            snap_anchor,
        }
    }

    fn screen_delta_to_world(
        &self,
        state: &ViewportState,
        bounds: Rectangle,
        atom_idx: usize,
        dx: f32,
        dy: f32,
    ) -> [f64; 3] {
        let px_per_ang = self.ensure_scene(state, true).map_or(45.0, |scene| {
            let (_, px_per_unit) = scene.screen_transform(bounds, &self.camera);
            let rot_z = f64::from(scene.atom_z.get(atom_idx).copied().unwrap_or(0.0));
            let f = scene.perspective_factor(&self.camera, rot_z);
            (f64::from(scene.units_per_angstrom * px_per_unit) * f).max(4.0)
        });
        self.camera
            .unrotate_vec([f64::from(dx) / px_per_ang, f64::from(-dy) / px_per_ang, 0.0])
    }
}

/// Even-odd ray-casting point-in-polygon test matching `FillRule::EvenOdd`.
pub(super) fn point_in_polygon(p: Point, polygon: &[Point]) -> bool {
    let n = polygon.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        if let (Some(pi), Some(pj)) = (polygon.get(i), polygon.get(j)) {
            let crosses = ((pi.y > p.y) != (pj.y > p.y))
                && (p.x < (pj.x - pi.x) * (p.y - pi.y) / ((pj.y - pi.y) + 1e-9) + pi.x);
            if crosses {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

impl canvas::Program<ViewportEvent> for Viewport<'_> {
    type State = ViewportState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<CanvasAction<ViewportEvent>> {
        if let iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) = event {
            let alt_changed = state.modifiers.alt() != m.alt();
            state.modifiers = *m;
            if alt_changed && self.tool == Tool::Atom && state.cursor_pos.is_some() {
                return Some(CanvasAction::request_redraw());
            }
            return None;
        }
        let iced::Event::Mouse(mouse_event) = event else {
            return None;
        };
        match mouse_event {
            mouse::Event::WheelScrolled { delta } => {
                if !cursor.is_over(bounds) {
                    return None;
                }
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y * 0.10,
                    mouse::ScrollDelta::Pixels { y, .. } => *y * 0.004,
                };
                let factor = (1.0 + dy).clamp(0.75, 1.35);
                Some(CanvasAction::publish(ViewportEvent::Zoom(factor)).and_capture())
            }
            mouse::Event::ButtonPressed(mouse::Button::Middle) => {
                let pos = cursor.position_in(bounds)?;
                state.pressed_button = Some(mouse::Button::Middle);
                state.last_pos = Some(pos);
                state.press_pos = Some(pos);
                state.cursor_pos = Some(pos);
                state.moved = false;
                // Middle scroll-wheel click+drag pans (moves) the 3D view universally.
                state.drag = Some(DragMode::Pan);
                Some(CanvasAction::capture())
            }
            mouse::Event::ButtonPressed(mouse::Button::Right) => {
                let pos = cursor.position_in(bounds)?;
                state.pressed_button = Some(mouse::Button::Right);
                state.last_pos = Some(pos);
                state.press_pos = Some(pos);
                state.cursor_pos = Some(pos);
                state.moved = false;
                // Right-click opens context menu on release without mutating atoms.
                state.drag = Some(DragMode::RightPending);
                Some(CanvasAction::capture())
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let pos = cursor.position_in(bounds)?;
                state.pressed_button = Some(mouse::Button::Left);
                state.last_pos = Some(pos);
                state.press_pos = Some(pos);
                state.cursor_pos = Some(pos);
                state.moved = false;
                let shift = state.modifiers.shift();
                let cmd = state.modifiers.command();
                let press_mods = ClickMods {
                    additive: shift || cmd,
                    alt: state.modifiers.alt(),
                };
                // Snapshot modifier intent on press and defer Pan/Orbit latch until 4 px drag,
                // so Shift+click and Cmd+click pick/toggle atoms cleanly while drags still pan.
                if cmd {
                    state.drag = Some(DragMode::Pending {
                        pan: true,
                        press_mods,
                    });
                    return Some(CanvasAction::capture());
                }
                match self.tool {
                    Tool::Select => {
                        state.drag = Some(DragMode::Pending {
                            pan: shift,
                            press_mods,
                        });
                        Some(CanvasAction::capture())
                    }
                    Tool::BoxSelect => {
                        state.drag = Some(DragMode::BoxSelect {
                            start: pos,
                            current: pos,
                        });
                        Some(CanvasAction::capture())
                    }
                    Tool::Lasso => {
                        state.drag = Some(DragMode::LassoSelect { points: vec![pos] });
                        Some(CanvasAction::capture())
                    }
                    Tool::Move => {
                        if let Some(idx) = self.pick_atom(state, pos, bounds) {
                            state.drag = Some(DragMode::MoveAtom(idx));
                            Some(
                                CanvasAction::publish(ViewportEvent::BeginAtomDrag { index: idx })
                                    .and_capture(),
                            )
                        } else {
                            state.drag = Some(DragMode::Pending {
                                pan: shift,
                                press_mods,
                            });
                            Some(CanvasAction::capture())
                        }
                    }
                    Tool::Atom
                    | Tool::AddValence
                    | Tool::Bond
                    | Tool::Fragment
                    | Tool::Measure
                    | Tool::Erase => {
                        state.drag = Some(DragMode::Pending {
                            pan: false,
                            press_mods,
                        });
                        Some(CanvasAction::capture())
                    }
                }
            }
            mouse::Event::CursorMoved { .. } => {
                let clamped_pos = cursor.position().map(|p| {
                    Point::new(
                        (p.x - bounds.x).clamp(0.0, bounds.width),
                        (p.y - bounds.y).clamp(0.0, bounds.height),
                    )
                });
                let in_pos = cursor.position_in(bounds);
                if state.drag.is_some()
                    && let (Some(pos), Some(last)) = (in_pos.or(clamped_pos), state.last_pos)
                {
                    state.cursor_pos = Some(pos);
                    let press_origin = state.press_pos.unwrap_or(last);
                    let dx = pos.x - last.x;
                    let dy = pos.y - last.y;
                    let moved_enough = press_origin.distance(pos) >= 4.0;
                    if moved_enough {
                        state.moved = true;
                        state.last_click = None;
                    }
                    state.last_pos = Some(pos);
                    // Promote Pending to Pan or Orbit once the 4 px drag threshold is crossed.
                    if moved_enough && let Some(DragMode::Pending { pan, .. }) = state.drag {
                        let total_dx = pos.x - press_origin.x;
                        let total_dy = pos.y - press_origin.y;
                        state.drag = Some(if pan { DragMode::Pan } else { DragMode::Orbit });
                        return if pan {
                            Some(
                                CanvasAction::publish(ViewportEvent::Pan(total_dx, total_dy))
                                    .and_capture(),
                            )
                        } else {
                            Some(
                                CanvasAction::publish(ViewportEvent::Orbit(
                                    total_dx,
                                    total_dy,
                                    state.modifiers.alt(),
                                ))
                                .and_capture(),
                            )
                        };
                    }
                    match &mut state.drag {
                        Some(DragMode::Pending { .. }) => {
                            return Some(CanvasAction::capture());
                        }
                        Some(DragMode::BoxSelect { current, .. }) => {
                            *current = pos;
                            return Some(CanvasAction::request_redraw().and_capture());
                        }
                        Some(DragMode::LassoSelect { points }) => {
                            if points.last().is_none_or(|prev| prev.distance(pos) >= 3.0) {
                                points.push(pos);
                            }
                            return Some(CanvasAction::request_redraw().and_capture());
                        }
                        Some(DragMode::Orbit) => {
                            if !state.moved {
                                return Some(CanvasAction::capture());
                            }
                            return Some(
                                CanvasAction::publish(ViewportEvent::Orbit(
                                    dx,
                                    dy,
                                    state.modifiers.alt(),
                                ))
                                .and_capture(),
                            );
                        }
                        Some(DragMode::Pan) => {
                            if !state.moved {
                                return Some(CanvasAction::capture());
                            }
                            return Some(
                                CanvasAction::publish(ViewportEvent::Pan(dx, dy)).and_capture(),
                            );
                        }
                        Some(DragMode::MoveAtom(index)) => {
                            if !state.moved {
                                return Some(CanvasAction::capture());
                            }
                            let idx = *index;
                            let delta_world =
                                self.screen_delta_to_world(state, bounds, idx, dx, dy);
                            return Some(
                                CanvasAction::publish(ViewportEvent::DragAtom {
                                    index: idx,
                                    delta_world,
                                })
                                .and_capture(),
                            );
                        }
                        Some(DragMode::RightPending) => {
                            return Some(CanvasAction::capture());
                        }
                        None => {}
                    }
                }
                let Some(pos) = in_pos else {
                    state.cursor_pos = None;
                    if self.hover.is_some() && state.drag.is_none() {
                        return Some(CanvasAction::publish(ViewportEvent::HoverAtom(None)));
                    }
                    return None;
                };
                state.cursor_pos = Some(pos);
                let picked = self.pick_atom(state, pos, bounds);
                if picked != self.hover {
                    return Some(CanvasAction::publish(ViewportEvent::HoverAtom(picked)));
                }
                if matches!(
                    self.tool,
                    Tool::Atom | Tool::Fragment | Tool::AddValence | Tool::Bond
                ) {
                    return Some(CanvasAction::request_redraw());
                }
                None
            }
            mouse::Event::ButtonReleased(btn) => {
                // Only process releases matching a press that originated in this canvas.
                if state.pressed_button != Some(*btn) {
                    return None;
                }
                state.pressed_button = None;
                let drag = state.drag.take();
                let press_pos = state.press_pos.take();
                let last_clamped = state.last_pos.take();
                let release_pos = cursor.position_in(bounds).or(last_clamped);
                let was_moved = state.moved
                    || press_pos
                        .zip(release_pos)
                        .is_some_and(|(a, b)| a.distance(b) >= 4.0);
                state.moved = false;
                let cur_additive = state.modifiers.shift() || state.modifiers.command();

                match (*btn, drag) {
                    (mouse::Button::Right, Some(DragMode::RightPending)) if !was_moved => {
                        if let Some(pos) = release_pos {
                            let atom = self.pick_atom(state, pos, bounds);
                            Some(
                                CanvasAction::publish(ViewportEvent::ContextMenu { pos, atom })
                                    .and_capture(),
                            )
                        } else {
                            Some(CanvasAction::capture())
                        }
                    }
                    (mouse::Button::Middle, _) => {
                        // Middle button ONLY pans — never fires click edits.
                        Some(CanvasAction::capture())
                    }
                    (mouse::Button::Left, Some(DragMode::MoveAtom(_))) => {
                        Some(CanvasAction::publish(ViewportEvent::EndAtomDrag).and_capture())
                    }
                    (mouse::Button::Left, Some(DragMode::BoxSelect { start, current }))
                        if was_moved =>
                    {
                        let end = release_pos.unwrap_or(current);
                        let indices = self.atoms_in_box(state, start, end, bounds);
                        Some(
                            CanvasAction::publish(ViewportEvent::SelectRegion {
                                indices,
                                additive: cur_additive,
                            })
                            .and_capture(),
                        )
                    }
                    (mouse::Button::Left, Some(DragMode::LassoSelect { mut points }))
                        if was_moved =>
                    {
                        if let Some(end) = release_pos {
                            points.push(end);
                        }
                        let indices = self.atoms_in_lasso(state, &points, bounds);
                        Some(
                            CanvasAction::publish(ViewportEvent::SelectRegion {
                                indices,
                                additive: cur_additive,
                            })
                            .and_capture(),
                        )
                    }
                    (mouse::Button::Left, Some(DragMode::Orbit)) if was_moved => {
                        Some(CanvasAction::publish(ViewportEvent::EndOrbit).and_capture())
                    }
                    (mouse::Button::Left, Some(DragMode::Pan)) => {
                        // Latched pan never falls through to click actions.
                        Some(CanvasAction::capture())
                    }
                    (mouse::Button::Left, ref mode) if !was_moved => {
                        let mods = match mode {
                            Some(DragMode::Pending { press_mods, .. }) => *press_mods,
                            _ => ClickMods {
                                additive: cur_additive,
                                alt: state.modifiers.alt(),
                            },
                        };
                        if let Some(pos) = cursor.position_in(bounds) {
                            let is_construction = matches!(
                                self.tool,
                                Tool::Atom
                                    | Tool::AddValence
                                    | Tool::Bond
                                    | Tool::Fragment
                                    | Tool::Erase
                            );
                            if is_construction && mods.additive {
                                // Modified click in construction/erase tools never mutates geometry.
                                state.last_click = None;
                                return Some(CanvasAction::capture());
                            }
                            // When surface adsorption site markers are displayed, hit-test free
                            // sites BEFORE atoms so Top sites sitting directly above surface atoms
                            // are always clickable even in top-down c-axis views.
                            if self.tool == Tool::Select
                                && !self.adsorption_sites.is_empty()
                                && !mods.additive
                                && let Some(scene) = self.ensure_scene(state, false)
                            {
                                let (origin, px_per_unit) =
                                    scene.screen_transform(bounds, &self.camera);
                                let mut best_site: Option<(usize, f32)> = None;
                                for (si, site) in self.adsorption_sites.iter().enumerate() {
                                    if site.occupied {
                                        continue;
                                    }
                                    let (sp, _) = scene.project_world(
                                        site.position,
                                        &self.camera,
                                        origin,
                                        px_per_unit,
                                    );
                                    let d2 = (sp.x - pos.x).powi(2) + (sp.y - pos.y).powi(2);
                                    if d2 <= 11.0 * 11.0
                                        && best_site.is_none_or(|(_, bd2)| d2 < bd2)
                                    {
                                        best_site = Some((si, d2));
                                    }
                                }
                                if let Some((site_idx, _)) = best_site {
                                    state.last_click = None;
                                    return Some(
                                        CanvasAction::publish(ViewportEvent::ClickAdsorptionSite(
                                            site_idx,
                                        ))
                                        .and_capture(),
                                    );
                                }
                            }
                            if let Some(index) = self.pick_atom(state, pos, bounds) {
                                if self.tool == Tool::Select && !mods.alt {
                                    let now = Instant::now();
                                    let repeat_count = state
                                        .last_click
                                        .filter(|&(t, prev_idx, prev_pos, _)| {
                                            prev_idx == index
                                                && now.duration_since(t).as_millis() <= 380
                                                && prev_pos.distance(pos) < 4.5
                                        })
                                        .map_or(1, |(_, _, _, c)| c.saturating_add(1));
                                    if repeat_count >= 2 {
                                        let triple = repeat_count >= 3;
                                        state.last_click = if triple {
                                            None
                                        } else {
                                            Some((now, index, pos, repeat_count))
                                        };
                                        return Some(
                                            CanvasAction::publish(ViewportEvent::DoubleClickAtom {
                                                index,
                                                additive: mods.additive,
                                                triple,
                                            })
                                            .and_capture(),
                                        );
                                    }
                                    state.last_click = Some((now, index, pos, 1));
                                } else {
                                    state.last_click = None;
                                }
                                Some(
                                    CanvasAction::publish(ViewportEvent::ClickAtom {
                                        index,
                                        additive: mods.additive,
                                        alt: mods.alt,
                                    })
                                    .and_capture(),
                                )
                            } else {
                                state.last_click = None;
                                let placement = self.compute_empty_placement(state, pos, bounds);
                                Some(
                                    CanvasAction::publish(ViewportEvent::ClickEmpty {
                                        world: placement.world,
                                        snap_anchor: placement.snap_anchor,
                                        additive: mods.additive,
                                    })
                                    .and_capture(),
                                )
                            }
                        } else {
                            Some(CanvasAction::capture())
                        }
                    }
                    _ => Some(CanvasAction::capture()),
                }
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
        if !cursor.is_over(bounds) {
            return mouse::Interaction::default();
        }
        match &state.drag {
            Some(DragMode::Orbit | DragMode::Pan | DragMode::MoveAtom(_)) => {
                mouse::Interaction::Grabbing
            }
            Some(DragMode::BoxSelect { .. } | DragMode::LassoSelect { .. }) => {
                mouse::Interaction::Crosshair
            }
            _ => {
                if self.hover.is_some() {
                    match self.tool {
                        Tool::Move => mouse::Interaction::Grab,
                        _ => mouse::Interaction::Pointer,
                    }
                } else {
                    match self.tool {
                        Tool::BoxSelect
                        | Tool::Lasso
                        | Tool::Atom
                        | Tool::AddValence
                        | Tool::Fragment => mouse::Interaction::Crosshair,
                        Tool::Select => mouse::Interaction::default(),
                        _ => mouse::Interaction::default(),
                    }
                }
            }
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let bg_rgb = self.canvas_theme.background();
        let bg = Color::from_rgb8(bg_rgb[0], bg_rgb[1], bg_rgb[2]);
        let dark = self.canvas_theme.is_dark();
        let accent = theme.palette().primary;
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);
        draw_backdrop_dots(&mut frame, bounds.size(), dark);

        let turning =
            matches!(state.drag, Some(DragMode::Orbit | DragMode::MoveAtom(_))) && state.moved;
        if let Some(scene) = self.ensure_scene(state, turning) {
            let (origin, px_per_unit) = scene.screen_transform(bounds, &self.camera);
            let show_h = self.effective_show_hydrogens();

            if self.show_polyhedra {
                draw_polyhedra(&mut frame, self, &scene, origin, px_per_unit);
            }

            // Draw via <= 512×512 (<= 1 MB) tiles so Iced ALWAYS uploads synchronously on the
            // same frame — zero white flash / flicker while rotating, panning, or zooming.
            let draw_origin = Point::new(
                origin.x + (scene.image_lo.x - scene.lo.x) * px_per_unit,
                origin.y + (scene.image_lo.y - scene.lo.y) * px_per_unit,
            );
            if turning {
                scene.image_1x.draw_tiled(
                    &mut frame,
                    draw_origin,
                    px_per_unit,
                    bounds,
                    self.canvas_theme,
                );
            } else {
                scene.image.draw_tiled(
                    &mut frame,
                    draw_origin,
                    px_per_unit,
                    bounds,
                    self.canvas_theme,
                );
            }

            // Live translucent Miller (hkl) cleavage plane preview over the bulk unit cell.
            if let Some(hkl) = self.miller_preview {
                draw_miller_plane_preview(
                    &mut frame,
                    self,
                    &scene,
                    origin,
                    px_per_unit,
                    hkl,
                    accent,
                    dark,
                );
            }

            // Live Surface Adsorbate site preview on Cell page for slabs.
            let mut preview_label = None;
            if let Some((surf_xyz, base_xyz, ref tag)) = self.adsorbate_preview {
                let (p_surf, _) = scene.project_world(surf_xyz, &self.camera, origin, px_per_unit);
                let (p_base, _) = scene.project_world(base_xyz, &self.camera, origin, px_per_unit);
                let dashed_site = Stroke {
                    style: canvas::Style::Solid(Color { a: 0.85, ..accent }),
                    width: 1.8,
                    line_cap: LineCap::Round,
                    line_dash: LineDash {
                        segments: &[4.0, 3.0],
                        offset: 0,
                    },
                    ..Stroke::default()
                };
                frame.stroke(&Path::line(p_surf, p_base), dashed_site);
                frame.fill(&Path::circle(p_surf, 4.0), Color { a: 0.35, ..accent });
                frame.fill(&Path::circle(p_base, 7.0), Color { a: 0.24, ..accent });
                frame.stroke(
                    &Path::circle(p_base, 7.0),
                    Stroke::default().with_color(accent).with_width(1.6),
                );
                preview_label = Some((p_base, tag));
            }

            // Subtle double/triple bond-order indicators so Bond-tool `1 → 2 → 3` edits are visible.
            if self.render_style != RenderStyle::SpaceFilling {
                draw_multiple_bond_accents(
                    &mut frame,
                    self,
                    &scene,
                    origin,
                    px_per_unit,
                    show_h,
                    dark,
                );
            }

            draw_steric_clashes(&mut frame, self, &scene, origin, px_per_unit);

            let frozen_color = if dark {
                Color::from_rgb8(116, 186, 245)
            } else {
                Color::from_rgb8(36, 112, 196)
            };

            let overlay_symbols = self.overlay_symbols();
            // Front-to-back order for overlays; skip occluded labels in SpaceFilling.
            let mut atom_order: Vec<usize> = (0..self.structure.atoms.len()).collect();
            atom_order.sort_by(|&a, &b| {
                let za = scene.atom_z.get(a).copied().unwrap_or(0.0);
                let zb = scene.atom_z.get(b).copied().unwrap_or(0.0);
                za.total_cmp(&zb)
            });

            for i in atom_order {
                let Some(atom) = self.structure.atoms.get(i) else {
                    continue;
                };
                if !show_h && atom.element == "H" {
                    continue;
                }
                let Some((p, r, z)) = scene.atom_screen(i, origin, px_per_unit) else {
                    continue;
                };
                if atom.frozen {
                    frame.stroke(
                        &Path::circle(p, r + 3.0),
                        Stroke::default().with_color(frozen_color).with_width(2.0),
                    );
                }
                if self.selection.contains(&i) {
                    frame.fill(&Path::circle(p, r + 5.0), Color { a: 0.14, ..accent });
                    frame.stroke(
                        &Path::circle(p, r + 2.8),
                        Stroke::default().with_color(accent).with_width(2.2),
                    );
                } else if self.hover == Some(i) {
                    frame.stroke(
                        &Path::circle(p, r + 2.6),
                        Stroke::default()
                            .with_color(Color { a: 0.65, ..accent })
                            .with_width(1.6),
                    );
                }
                if self.bond_anchor == Some(i) {
                    frame.stroke(
                        &Path::circle(p, r + 5.5),
                        Stroke::default()
                            .with_color(Color::from_rgb8(245, 158, 11))
                            .with_width(2.0),
                    );
                }

                let show_overlay_label = match self.label_mode {
                    LabelMode::Indices => Some(format!("{}{}", atom.display_symbol(), i + 1)),
                    LabelMode::Heteroatoms
                        if overlay_symbols && !matches!(atom.element.as_str(), "C" | "H") =>
                    {
                        Some(atom.display_symbol())
                    }
                    LabelMode::Elements if overlay_symbols => Some(atom.display_symbol()),
                    _ => None,
                };
                if let Some(label) = show_overlay_label {
                    let z_scale = scene.units_per_angstrom * px_per_unit;
                    let zi_px = z * z_scale;
                    let occluded = self.render_style == RenderStyle::SpaceFilling
                        && self.structure.atoms.iter().enumerate().any(|(j, other)| {
                            if j == i || (!show_h && other.element == "H") {
                                return false;
                            }
                            if let Some((pj, rj, zj)) = scene.atom_screen(j, origin, px_per_unit) {
                                let d = p.distance(pj);
                                if d >= rj * 0.96 {
                                    return false;
                                }
                                // Compare front sphere surfaces in consistent screen-pixel depth units.
                                let zj_front = zj * z_scale + (rj * rj - d * d).max(0.0).sqrt();
                                zj_front > zi_px + r * 0.92
                            } else {
                                false
                            }
                        });
                    if !occluded {
                        let font_sz = if self.render_style == RenderStyle::SpaceFilling {
                            (r * 0.44).clamp(13.0, 20.0)
                        } else {
                            11.5
                        };
                        draw_halo_label(&mut frame, p, &label, font_sz, dark);
                    }
                }
            }

            // Keep the next site label clear of the current measurement.
            let measurement =
                if self.selection.len() >= 2 && matches!(self.tool, Tool::Measure | Tool::Select) {
                    draw_measurement_overlay(
                        &mut frame,
                        self,
                        &scene,
                        origin,
                        px_per_unit,
                        accent,
                        dark,
                    )
                } else {
                    None
                };
            let preview_bounds = preview_label.map(|(base, tag)| {
                let mut pos = Point::new(base.x - ghost_tag_width(tag) - 12., base.y - 16.);
                if let Some(rect) = measurement
                    && rect.intersects(&ghost_tag_bounds(pos, tag))
                {
                    pos.y = if rect.y >= 24. {
                        rect.y - 14.
                    } else {
                        rect.y + rect.height + 14.
                    };
                }
                draw_ghost_tag(&mut frame, pos, tag, dark)
            });

            if (2..=4).contains(&self.selection.len()) {
                self.draw_pick_order(
                    &mut frame,
                    &scene,
                    origin,
                    px_per_unit,
                    accent,
                    [measurement, preview_bounds],
                );
            }

            if !self.adsorption_sites.is_empty() {
                draw_adsorption_sites(&mut frame, self, &scene, origin, px_per_unit);
            }

            // Bond rubber-band line from bond anchor to cursor.
            if self.tool == Tool::Bond
                && let Some(anchor) = self.bond_anchor
                && let Some((a_pos, _, _)) = scene.atom_screen(anchor, origin, px_per_unit)
                && let Some(cur) = state.cursor_pos
            {
                let end = self
                    .hover
                    .and_then(|h| scene.atom_screen(h, origin, px_per_unit).map(|(p, _, _)| p))
                    .unwrap_or(cur);
                frame.stroke(
                    &Path::line(a_pos, end),
                    Stroke {
                        style: canvas::Style::Solid(Color::from_rgb8(245, 158, 11)),
                        width: 1.8,
                        line_cap: LineCap::Round,
                        line_dash: LineDash {
                            segments: &[5.0, 4.0],
                            offset: 0,
                        },
                        ..Stroke::default()
                    },
                );
            }

            // Trajectory-accurate, max-normalized force vectors on Compute page.
            if let Some(forces) = self.force_vectors {
                draw_force_vectors(&mut frame, self, forces, &scene, origin, px_per_unit, dark);
            }

            // GaussView live placement ghost preview for Atom / AddValence / Fragment tools.
            if !self.suppress_placement_ghost
                && state.drag.is_none()
                && let Some(cur) = state.cursor_pos
                && matches!(self.tool, Tool::Atom | Tool::AddValence | Tool::Fragment)
            {
                draw_placement_ghost(
                    &mut frame,
                    self,
                    state,
                    &scene,
                    origin,
                    px_per_unit,
                    cur,
                    bounds,
                    accent,
                    dark,
                );
            }
        } else {
            // Blank 3D workspace prompt + origin placement hint.
            let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
            let muted = if dark {
                Color::from_rgba8(186, 198, 214, 0.78)
            } else {
                Color::from_rgba8(78, 92, 110, 0.78)
            };
            let msg = match self.tool {
                Tool::Atom => format!(
                    "Click anywhere to place {} at origin (0, 0, 0) Å",
                    self.active_geometry
                        .fragment_preview(self.active_element, false)
                ),
                Tool::Fragment => format!(
                    "Click anywhere to place {} at origin (0, 0, 0) Å",
                    self.active_fragment.label()
                ),
                _ => {
                    "Blank 3D workspace · Pick an element/fragment to build, or load a preset above"
                        .into()
                }
            };
            frame.fill_text(Text {
                content: msg,
                position: center,
                color: muted,
                size: 13.0.into(),
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        }

        // Box (Square) or Lasso selection overlay while dragging.
        match &state.drag {
            Some(DragMode::BoxSelect { start, current }) if state.moved => {
                let min_x = start.x.min(current.x);
                let min_y = start.y.min(current.y);
                let w = (current.x - start.x).abs().max(1.0);
                let h = (current.y - start.y).abs().max(1.0);
                let rect = Path::rectangle(Point::new(min_x, min_y), Size::new(w, h));
                frame.fill(&rect, Color { a: 0.12, ..accent });
                frame.stroke(
                    &rect,
                    Stroke {
                        style: canvas::Style::Solid(accent),
                        width: 1.5,
                        line_dash: LineDash {
                            segments: &[5.0, 3.0],
                            offset: 0,
                        },
                        ..Stroke::default()
                    },
                );
            }
            Some(DragMode::LassoSelect { points }) if state.moved && points.len() >= 2 => {
                let poly = Path::new(|b| {
                    if let Some(&first) = points.first() {
                        b.move_to(first);
                        for &pt in points.iter().skip(1) {
                            b.line_to(pt);
                        }
                        b.close();
                    }
                });
                // Match `point_in_polygon` exactly with `FillRule::EvenOdd`.
                frame.fill(
                    &poly,
                    Fill {
                        style: canvas::Style::Solid(Color { a: 0.12, ..accent }),
                        rule: fill::Rule::EvenOdd,
                    },
                );
                frame.stroke(
                    &poly,
                    Stroke {
                        style: canvas::Style::Solid(accent),
                        width: 1.6,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        line_dash: LineDash {
                            segments: &[5.0, 3.0],
                            offset: 0,
                        },
                    },
                );
            }
            _ => {}
        }

        draw_axes_triad(
            &mut frame,
            &self.camera,
            bounds.size(),
            dark,
            self.active_cell(),
        );
        vec![frame.into_geometry()]
    }
}

fn draw_multiple_bond_accents(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
    show_h: bool,
    dark: bool,
) {
    // Cohesive shaded parallel π-bond cylinders matching native `models3d` stick shading
    // (dark metallic outer casing + neutral cylindrical body + upper-left specular highlight).
    let tube_w = (0.142 * scene.units_per_angstrom * px_per_unit).clamp(3.0, 5.2);
    let base_off = (0.145 * scene.units_per_angstrom * px_per_unit).clamp(4.6, 8.2);
    let outer_stroke = Stroke::default()
        .with_color(if dark {
            Color::from_rgba8(148, 163, 184, 0.86)
        } else {
            Color::from_rgba8(54, 62, 74, 0.88)
        })
        .with_width(tube_w)
        .with_line_cap(LineCap::Round);
    let body_stroke = Stroke::default()
        .with_color(if dark {
            Color::from_rgba8(192, 204, 220, 0.92)
        } else {
            Color::from_rgba8(122, 132, 146, 0.94)
        })
        .with_width((tube_w * 0.68).max(1.8))
        .with_line_cap(LineCap::Round);
    let spec_stroke = Stroke::default()
        .with_color(Color::from_rgba8(248, 250, 252, 0.78))
        .with_width((tube_w * 0.26).max(0.8))
        .with_line_cap(LineCap::Round);
    let spec_shift = tube_w * 0.16;

    let draw_pi_cylinder = |frame: &mut Frame, p1: Point, p2: Point| {
        let seg = Path::line(p1, p2);
        frame.stroke(&seg, outer_stroke);
        frame.stroke(&seg, body_stroke);
        let hi = Path::line(
            Point::new(p1.x - spec_shift, p1.y - spec_shift),
            Point::new(p2.x - spec_shift, p2.y - spec_shift),
        );
        frame.stroke(&hi, spec_stroke);
    };

    for bond in &vp.structure.bonds {
        if !matches!(bond.order, 2 | 3) {
            continue;
        }
        let (Some(a), Some(b)) = (
            vp.structure.atoms.get(bond.a),
            vp.structure.atoms.get(bond.b),
        ) else {
            continue;
        };
        if !show_h && (a.element == "H" || b.element == "H") {
            continue;
        }
        let (Some((pa, ra, _)), Some((pb, rb, _))) = (
            scene.atom_screen(bond.a, origin, px_per_unit),
            scene.atom_screen(bond.b, origin, px_per_unit),
        ) else {
            continue;
        };
        let dx = pb.x - pa.x;
        let dy = pb.y - pa.y;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist < ra + rb + 4.5 {
            continue;
        }
        let ux = dx / dist;
        let uy = dy / dist;
        let nx = -uy;
        let ny = ux;
        let start = Point::new(pa.x + ux * (ra * 0.92), pa.y + uy * (ra * 0.92));
        let end = Point::new(pb.x - ux * (rb * 0.92), pb.y - uy * (rb * 0.92));
        if bond.order == 3 {
            for off in [-base_off, base_off] {
                let p1 = Point::new(start.x + nx * off, start.y + ny * off);
                let p2 = Point::new(end.x + nx * off, end.y + ny * off);
                draw_pi_cylinder(frame, p1, p2);
            }
        } else {
            let p1 = Point::new(start.x + nx * base_off, start.y + ny * base_off);
            let p2 = Point::new(end.x + nx * base_off, end.y + ny * base_off);
            draw_pi_cylinder(frame, p1, p2);
        }
    }
}

fn draw_measurement_overlay(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
    accent: Color,
    dark: bool,
) -> Option<Rectangle> {
    let dashed = Stroke {
        style: canvas::Style::Solid(accent),
        width: 1.6,
        line_cap: LineCap::Round,
        line_dash: LineDash {
            segments: &[4.0, 3.0],
            offset: 0,
        },
        ..Stroke::default()
    };
    match vp.selection {
        [a, b] => {
            if let (Some((pa, _, _)), Some((pb, _, _)), Some(d)) = (
                scene.atom_screen(*a, origin, px_per_unit),
                scene.atom_screen(*b, origin, px_per_unit),
                vp.structure.measure_distance(*a, *b),
            ) {
                frame.stroke(&Path::line(pa, pb), dashed);
                let mid = Point::new((pa.x + pb.x) * 0.5 + 8.0, (pa.y + pb.y) * 0.5 - 12.0);
                return Some(draw_ghost_tag(frame, mid, &format!("{d:.3} Å"), dark));
            }
        }
        [a, b, c] => {
            if let (Some((pa, _, _)), Some((pb, _, _)), Some((pc, _, _)), Some(ang)) = (
                scene.atom_screen(*a, origin, px_per_unit),
                scene.atom_screen(*b, origin, px_per_unit),
                scene.atom_screen(*c, origin, px_per_unit),
                vp.structure.measure_angle_deg(*a, *b, *c),
            ) {
                frame.stroke(&Path::line(pa, pb), dashed);
                frame.stroke(&Path::line(pb, pc), dashed);
                return Some(draw_ghost_tag(
                    frame,
                    Point::new(pb.x + 12.0, pb.y - 16.0),
                    &format!("θ = {ang:.1}°"),
                    dark,
                ));
            }
        }
        [a, b, c, d, ..] => {
            if let (
                Some((pa, _, _)),
                Some((pb, _, _)),
                Some((pc, _, _)),
                Some((pd, _, _)),
                Some(dih),
            ) = (
                scene.atom_screen(*a, origin, px_per_unit),
                scene.atom_screen(*b, origin, px_per_unit),
                scene.atom_screen(*c, origin, px_per_unit),
                scene.atom_screen(*d, origin, px_per_unit),
                vp.structure.measure_dihedral_deg(*a, *b, *c, *d),
            ) {
                frame.stroke(&Path::line(pa, pb), dashed);
                frame.stroke(&Path::line(pb, pc), dashed);
                frame.stroke(&Path::line(pc, pd), dashed);
                // Offset φ readout perpendicular to the central b–c bond so it never covers the bond.
                let bx = pc.x - pb.x;
                let by = pc.y - pb.y;
                let bl = bx.hypot(by).max(1.0);
                let mut nx = -by / bl;
                let mut ny = bx / bl;
                if ny > 0.0 {
                    nx = -nx;
                    ny = -ny;
                }
                let mid = Point::new(
                    (pb.x + pc.x) * 0.5 + nx * 28.0 - 16.0,
                    (pb.y + pc.y) * 0.5 + ny * 28.0,
                );
                return Some(draw_ghost_tag(frame, mid, &format!("φ = {dih:+.1}°"), dark));
            }
        }
        _ => {}
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn draw_placement_ghost(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    state: &ViewportState,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
    cursor: Point,
    bounds: Rectangle,
    accent: Color,
    dark: bool,
) {
    let dashed = Stroke {
        style: canvas::Style::Solid(Color { a: 0.82, ..accent }),
        width: 1.5,
        line_cap: LineCap::Round,
        line_dash: LineDash {
            segments: &[4.0, 3.0],
            offset: 0,
        },
        ..Stroke::default()
    };

    if let Some(hover_idx) = vp.hover
        && let Some(atom) = vp.structure.atoms.get(hover_idx)
        && let Some(atom_xyz) = vp.atom_xyz(hover_idx)
        && let Some((a_scr, a_r, _)) = scene.atom_screen(hover_idx, origin, px_per_unit)
    {
        match vp.tool {
            Tool::AddValence => {
                if vp
                    .structure
                    .remaining_valence(hover_idx)
                    .is_some_and(|r| r < 1)
                {
                    draw_ghost_tag(
                        frame,
                        Point::new(a_scr.x + 12.0, a_scr.y - 12.0),
                        &format!("{} #{} is valence-saturated", atom.element, hover_idx + 1),
                        dark,
                    );
                } else {
                    let dir = vp.structure.best_open_valence_dir(hover_idx);
                    let len = Structure::ideal_attach_distance(&atom.element, "H", 1);
                    let h_xyz = add3(atom_xyz, scale3(dir, len));
                    let (h_scr, _) = scene.project_world(h_xyz, &vp.camera, origin, px_per_unit);
                    frame.stroke(&Path::line(a_scr, h_scr), dashed);
                    frame.fill(&Path::circle(h_scr, 6.0), Color { a: 0.24, ..accent });
                    frame.stroke(
                        &Path::circle(h_scr, 6.0),
                        Stroke::default().with_color(accent).with_width(1.4),
                    );
                    draw_ghost_tag(
                        frame,
                        Point::new(h_scr.x + 10.0, h_scr.y - 10.0),
                        &format!("+H on {} #{}", atom.element, hover_idx + 1),
                        dark,
                    );
                }
            }
            Tool::Atom => {
                if atom.element == "H" {
                    let preview = vp.active_geometry.fragment_preview(vp.active_element, true);
                    frame.fill(&Path::circle(a_scr, a_r + 4.5), Color { a: 0.22, ..accent });
                    draw_ghost_tag(
                        frame,
                        Point::new(a_scr.x + 12.0, a_scr.y - 12.0),
                        &format!("Replace H #{} → {preview}", hover_idx + 1),
                        dark,
                    );
                } else if state.modifiers.alt() {
                    draw_ghost_tag(
                        frame,
                        Point::new(a_scr.x + 12.0, a_scr.y - 12.0),
                        &format!(
                            "Replace {} #{} → {} (adjusts H)",
                            atom.element,
                            hover_idx + 1,
                            vp.active_element
                        ),
                        dark,
                    );
                } else {
                    let order = vp.active_geometry.attach_bond_order(vp.active_element);
                    if vp
                        .structure
                        .attachment_valence(hover_idx)
                        .is_some_and(|r| r < i32::from(order))
                    {
                        draw_ghost_tag(
                            frame,
                            Point::new(a_scr.x + 12.0, a_scr.y - 12.0),
                            &format!(
                                "{} #{} saturated · click H or Alt-click to replace",
                                atom.element,
                                hover_idx + 1
                            ),
                            dark,
                        );
                    } else {
                        let dir = vp.structure.best_open_valence_dir(hover_idx);
                        let len = Structure::ideal_attach_distance(
                            &atom.element,
                            vp.active_element,
                            order,
                        );
                        let target_xyz = add3(atom_xyz, scale3(dir, len));
                        let (t_scr, _) =
                            scene.project_world(target_xyz, &vp.camera, origin, px_per_unit);
                        frame.stroke(&Path::line(a_scr, t_scr), dashed);
                        frame.fill(&Path::circle(t_scr, 7.5), Color { a: 0.22, ..accent });
                        frame.stroke(
                            &Path::circle(t_scr, 7.5),
                            Stroke::default().with_color(accent).with_width(1.5),
                        );
                        let preview = vp.active_geometry.fragment_preview(vp.active_element, true);
                        draw_ghost_tag(
                            frame,
                            Point::new(t_scr.x + 12.0, t_scr.y - 12.0),
                            &format!("Attach {preview} ({len:.2} Å) · Alt-click: replace"),
                            dark,
                        );
                    }
                }
            }
            Tool::Fragment => {
                let tag = if let Some(reason) = vp
                    .structure
                    .fragment_attachment_error(hover_idx, vp.active_fragment)
                {
                    reason.to_owned()
                } else if atom.element == "H" {
                    format!(
                        "Replace H #{} → {}",
                        hover_idx + 1,
                        vp.active_fragment.label()
                    )
                } else {
                    let dir = vp.structure.best_open_valence_dir(hover_idx);
                    let len = vp.active_fragment.attachment_offset(&atom.element);
                    let target_xyz = add3(atom_xyz, scale3(dir, len));
                    let (t_scr, _) =
                        scene.project_world(target_xyz, &vp.camera, origin, px_per_unit);
                    frame.stroke(&Path::line(a_scr, t_scr), dashed);
                    frame.fill(&Path::circle(t_scr, 7.5), Color { a: 0.22, ..accent });
                    format!(
                        "Attach {} to {} #{}",
                        vp.active_fragment.label(),
                        atom.element,
                        hover_idx + 1
                    )
                };
                draw_ghost_tag(
                    frame,
                    Point::new(a_scr.x + 12.0, a_scr.y - 12.0),
                    &tag,
                    dark,
                );
            }
            _ => {}
        }
        return;
    }

    if matches!(vp.tool, Tool::Atom | Tool::Fragment) {
        let placement = vp.compute_empty_placement(state, cursor, bounds);
        let (p_scr, _) = scene.project_world(placement.world, &vp.camera, origin, px_per_unit);
        let (a_scr, _) =
            scene.project_world(placement.anchor_world, &vp.camera, origin, px_per_unit);

        frame.stroke(
            &Path::line(a_scr, p_scr),
            Stroke {
                style: canvas::Style::Solid(if placement.snap_anchor.is_some() {
                    accent
                } else if dark {
                    Color::from_rgba8(148, 163, 184, 0.55)
                } else {
                    Color::from_rgba8(100, 116, 139, 0.55)
                }),
                width: if placement.snap_anchor.is_some() {
                    1.6
                } else {
                    1.1
                },
                line_dash: LineDash {
                    segments: &[4.0, 4.0],
                    offset: 0,
                },
                ..Stroke::default()
            },
        );
        frame.fill(&Path::circle(p_scr, 8.0), Color { a: 0.20, ..accent });
        frame.stroke(
            &Path::circle(p_scr, 8.0),
            Stroke::default().with_color(accent).with_width(1.4),
        );
        frame.stroke(
            &Path::line(
                Point::new(p_scr.x - 13.0, p_scr.y),
                Point::new(p_scr.x + 13.0, p_scr.y),
            ),
            Stroke::default()
                .with_color(Color { a: 0.45, ..accent })
                .with_width(1.0),
        );
        frame.stroke(
            &Path::line(
                Point::new(p_scr.x, p_scr.y - 13.0),
                Point::new(p_scr.x, p_scr.y + 13.0),
            ),
            Stroke::default()
                .with_color(Color { a: 0.45, ..accent })
                .with_width(1.0),
        );

        let frag_label = match vp.tool {
            Tool::Atom => vp
                .active_geometry
                .fragment_preview(vp.active_element, placement.snap_anchor.is_some()),
            Tool::Fragment => vp.active_fragment.label().to_owned(),
            _ => String::new(),
        };
        let dist = len3(sub3(placement.world, placement.anchor_world));
        let tag = if let Some(snap_idx) = placement.snap_anchor
            && let Some(sa) = vp.structure.atoms.get(snap_idx)
        {
            if sa.element == "H" {
                format!("Replace H #{} → {frag_label}", snap_idx + 1)
            } else {
                format!(
                    "Snap {frag_label} to {} #{} ({dist:.2} Å)",
                    sa.element,
                    snap_idx + 1
                )
            }
        } else {
            format!(
                "Place {frag_label} · ({:.1}, {:.1}, {:.1}) Å",
                placement.world[0], placement.world[1], placement.world[2]
            )
        };
        draw_ghost_tag(
            frame,
            Point::new(p_scr.x + 14.0, p_scr.y - 14.0),
            &tag,
            dark,
        );
    }
}

fn ghost_tag_width(label: &str) -> f32 {
    let text_w: f32 = label
        .chars()
        .map(|ch| match ch {
            ' ' | '.' | ',' | '·' | ':' | ';' | '\'' | 'i' | 'l' | 'I' | '1' | '(' | ')' | '°' => {
                3.6
            }
            '-' | '−' | '+' | '=' | '*' | '/' => 5.0,
            c if c.is_ascii_uppercase() || matches!(c, 'Å' | 'φ' | 'θ' | 'Δ') => 6.8,
            _ => 5.7,
        })
        .sum();
    (text_w + 14.0).max(32.0)
}

fn ghost_tag_bounds(pos: Point, label: &str) -> Rectangle {
    Rectangle::new(
        Point::new(pos.x, pos.y - 10.),
        Size::new(ghost_tag_width(label), 20.),
    )
}

fn draw_ghost_tag(frame: &mut Frame, pos: Point, label: &str, dark: bool) -> Rectangle {
    let bounds = ghost_tag_bounds(pos, label);
    let rect = Path::rounded_rectangle(bounds.position(), bounds.size(), 5.0.into());
    let bg = if dark {
        Color::from_rgba8(22, 28, 38, 0.90)
    } else {
        Color::from_rgba8(255, 255, 255, 0.94)
    };
    let border = if dark {
        Color::from_rgba8(148, 163, 184, 0.35)
    } else {
        Color::from_rgba8(15, 23, 42, 0.16)
    };
    let fg = if dark {
        Color::from_rgb8(236, 242, 248)
    } else {
        Color::from_rgb8(24, 32, 46)
    };
    frame.fill(&rect, bg);
    frame.stroke(&rect, Stroke::default().with_color(border).with_width(1.0));
    frame.fill_text(Text {
        content: label.to_owned(),
        position: bounds.center(),
        color: fg,
        size: 11.0.into(),
        align_x: iced::alignment::Horizontal::Center.into(),
        align_y: iced::alignment::Vertical::Center,
        ..Text::default()
    });
    bounds
}

fn draw_halo_label(frame: &mut Frame, p: Point, text: &str, font_size: f32, dark: bool) {
    let halo = if dark {
        Color::from_rgba8(18, 22, 30, 0.90)
    } else {
        Color::from_rgba8(255, 255, 255, 0.92)
    };
    let ink = if dark {
        Color::from_rgb8(240, 245, 252)
    } else {
        Color::from_rgb8(24, 30, 42)
    };
    let bold = iced::Font {
        weight: iced::font::Weight::Semibold,
        ..iced::Font::with_name(reshiki::style::ui_font_family())
    };
    for (ox, oy) in [
        (-1.2, 0.0),
        (1.2, 0.0),
        (0.0, -1.2),
        (0.0, 1.2),
        (-0.9, -0.9),
        (0.9, 0.9),
        (-0.9, 0.9),
        (0.9, -0.9),
    ] {
        frame.fill_text(Text {
            content: text.to_owned(),
            position: Point::new(p.x + ox, p.y + oy),
            color: halo,
            size: font_size.into(),
            font: bold,
            align_x: iced::alignment::Horizontal::Center.into(),
            align_y: iced::alignment::Vertical::Center,
            ..Text::default()
        });
    }
    frame.fill_text(Text {
        content: text.to_owned(),
        position: p,
        color: ink,
        size: font_size.into(),
        font: bold,
        align_x: iced::alignment::Horizontal::Center.into(),
        align_y: iced::alignment::Vertical::Center,
        ..Text::default()
    });
}

fn draw_polyhedra(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
) {
    let polys = if vp.preview_coords.is_some() || vp.preview_cell.is_some() {
        let mut temp = vp.structure.clone();
        if let Some(coords) = vp.preview_coords {
            for (atom, &xyz) in temp.atoms.iter_mut().zip(coords) {
                atom.xyz = xyz;
            }
        }
        if let Some(cell) = vp.preview_cell {
            temp.cell = Some(cell);
        }
        temp.coordination_polyhedra()
    } else {
        vp.structure.coordination_polyhedra()
    };
    if polys.is_empty() {
        return;
    }
    let dark = vp.canvas_theme.is_dark();
    let mut faces: Vec<(f32, [Point; 3], Color, Color)> = Vec::new();
    for poly in &polys {
        let base_rgb = vp
            .color_theme
            .element_color(&poly.center_element, vp.canvas_theme);
        let fill = Color::from_rgba8(base_rgb[0], base_rgb[1], base_rgb[2], 0.19);
        let edge = if dark {
            Color::from_rgba8(base_rgb[0], base_rgb[1], base_rgb[2], 0.42)
        } else {
            Color::from_rgba8(
                base_rgb[0].saturating_sub(25),
                base_rgb[1].saturating_sub(25),
                base_rgb[2].saturating_sub(25),
                0.42,
            )
        };
        for tri in &poly.faces {
            let (p0, z0) = scene.project_world(tri[0], &vp.camera, origin, px_per_unit);
            let (p1, z1) = scene.project_world(tri[1], &vp.camera, origin, px_per_unit);
            let (p2, z2) = scene.project_world(tri[2], &vp.camera, origin, px_per_unit);
            faces.push(((z0 + z1 + z2) / 3.0, [p0, p1, p2], fill, edge));
        }
    }
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, pts, fill, edge) in faces {
        let path = Path::new(|b| {
            b.move_to(pts[0]);
            b.line_to(pts[1]);
            b.line_to(pts[2]);
            b.close();
        });
        frame.fill(&path, fill);
        frame.stroke(&path, Stroke::default().with_color(edge).with_width(0.9));
    }
}

fn draw_force_vectors(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    forces: &[[f64; 3]],
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
    dark: bool,
) {
    let fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
    if fmax < 1e-4 {
        return;
    }
    let arrow_color = if dark {
        Color::from_rgb8(251, 146, 60)
    } else {
        Color::from_rgb8(217, 70, 22)
    };
    let stroke = Stroke::default()
        .with_color(arrow_color)
        .with_width(2.0)
        .with_line_cap(LineCap::Round);
    for (i, &f) in forces.iter().enumerate() {
        let f_len = len3(f);
        if f_len < fmax * 0.04 {
            continue;
        }
        let (Some((p0, r0, _)), Some(xyz0)) =
            (scene.atom_screen(i, origin, px_per_unit), vp.atom_xyz(i))
        else {
            continue;
        };
        // Max-normalized length (up to 1.1 Å) starting from atom's trajectory coordinates.
        let arrow_ang = (f_len / fmax) * 1.10;
        let tip_world = add3(xyz0, scale3(f, arrow_ang / f_len));
        let (p1, _) = scene.project_world(tip_world, &vp.camera, origin, px_per_unit);
        let dir = Vector::new(p1.x - p0.x, p1.y - p0.y);
        let d_len = (dir.x * dir.x + dir.y * dir.y).sqrt();
        if d_len < 4.0 {
            continue;
        }
        let ux = dir.x / d_len;
        let uy = dir.y / d_len;
        let rim = Point::new(p0.x + ux * (r0 + 2.0), p0.y + uy * (r0 + 2.0));
        let tip = if d_len < r0 + 14.0 {
            Point::new(rim.x + ux * 14.0, rim.y + uy * 14.0)
        } else {
            p1
        };
        frame.stroke(&Path::line(rim, tip), stroke);
        let head = 6.5_f32;
        let left = Point::new(
            tip.x - ux * head - uy * head * 0.48,
            tip.y - uy * head + ux * head * 0.48,
        );
        let right = Point::new(
            tip.x - ux * head + uy * head * 0.48,
            tip.y - uy * head - ux * head * 0.48,
        );
        frame.stroke(&Path::line(tip, left), stroke);
        frame.stroke(&Path::line(tip, right), stroke);
    }
}

fn draw_backdrop_dots(frame: &mut Frame, size: Size, dark: bool) {
    let step = 28.0_f32;
    let color = if dark {
        Color::from_rgba8(255, 255, 255, 0.045)
    } else {
        Color::from_rgba8(15, 23, 42, 0.055)
    };
    let mut y = step * 0.5;
    while y < size.height {
        let mut x = step * 0.5;
        while x < size.width {
            frame.fill(&Path::circle(Point::new(x, y), 0.85), color);
            x += step;
        }
        y += step;
    }
}

fn draw_axes_triad(
    frame: &mut Frame,
    camera: &Camera3d,
    size: Size,
    dark: bool,
    cell: Option<Lattice>,
) {
    let origin = Point::new(46.0, size.height - 46.0);
    let len = 24.0_f32;
    let axes: [([f64; 3], &str, Color); 3] = if let Some(lat) = cell {
        let unit = |v: [f64; 3]| {
            let l = len3(v).max(1e-6);
            scale3(v, 1.0 / l)
        };
        [
            (unit(lat.vectors[0]), "a", Color::from_rgb8(220, 68, 68)),
            (unit(lat.vectors[1]), "b", Color::from_rgb8(34, 165, 92)),
            (unit(lat.vectors[2]), "c", Color::from_rgb8(59, 130, 246)),
        ]
    } else {
        [
            ([1.0, 0.0, 0.0], "x", Color::from_rgb8(220, 68, 68)),
            ([0.0, 1.0, 0.0], "y", Color::from_rgb8(34, 165, 92)),
            ([0.0, 0.0, 1.0], "z", Color::from_rgb8(59, 130, 246)),
        ]
    };
    let mut sorted: Vec<([f64; 3], &str, Color)> = axes
        .into_iter()
        .map(|(v, lbl, col)| (camera.rotate_vec(v), lbl, col))
        .collect();
    sorted.sort_by(|a, b| a.0[2].total_cmp(&b.0[2]));

    let bg = if dark {
        Color::from_rgba8(24, 30, 40, 0.65)
    } else {
        Color::from_rgba8(255, 255, 255, 0.72)
    };
    frame.fill(&Path::circle(origin, 32.0), bg);
    for (rot, lbl, col) in sorted {
        let end = Point::new(
            origin.x + (rot[0] as f32) * len,
            origin.y - (rot[1] as f32) * len,
        );
        frame.stroke(
            &Path::line(origin, end),
            Stroke::default()
                .with_color(col)
                .with_width(1.7)
                .with_line_cap(LineCap::Round),
        );
        let dx = end.x - origin.x;
        let dy = end.y - origin.y;
        let d2 = (dx * dx + dy * dy).sqrt();
        let label_pos = if d2 > 4.0 {
            Point::new(
                origin.x + (dx / d2) * (d2 + 8.5),
                origin.y + (dy / d2) * (d2 + 8.5),
            )
        } else {
            Point::new(origin.x + 11.0, origin.y - 11.0)
        };
        frame.fill_text(Text {
            content: lbl.to_owned(),
            position: label_pos,
            color: col,
            size: 10.5.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            align_y: iced::alignment::Vertical::Center,
            ..Text::default()
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_miller_plane_preview(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
    hkl: (i32, i32, i32),
    accent: Color,
    dark: bool,
) {
    let Some(poly3d) = vp.structure.miller_plane_polygon(hkl.0, hkl.1, hkl.2) else {
        return;
    };
    let pts: Vec<Point> = poly3d
        .iter()
        .map(|&p| scene.project_world(p, &vp.camera, origin, px_per_unit).0)
        .collect();
    let Some(&first) = pts.first() else {
        return;
    };
    let path = Path::new(|b| {
        b.move_to(first);
        for &pt in pts.iter().skip(1) {
            b.line_to(pt);
        }
        b.close();
    });
    frame.fill(&path, Color { a: 0.20, ..accent });
    frame.stroke(
        &path,
        Stroke {
            style: canvas::Style::Solid(Color { a: 0.85, ..accent }),
            width: 1.8,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            line_dash: LineDash {
                segments: &[5.0, 4.0],
                offset: 0,
            },
        },
    );
    // Anchor the (hkl) badge cleanly to the uppermost polygon vertex with a crisp leader line
    // and anchor dot so the label never floats detached from the cleavage plane.
    let top_pt = pts
        .iter()
        .copied()
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or(first);
    let badge_pos = Point::new(top_pt.x + 16.0, top_pt.y - 18.0);
    frame.stroke(
        &Path::line(top_pt, Point::new(badge_pos.x, badge_pos.y + 4.0)),
        Stroke::default()
            .with_color(Color { a: 0.85, ..accent })
            .with_width(1.4)
            .with_line_cap(LineCap::Round),
    );
    frame.fill(&Path::circle(top_pt, 3.2), accent);
    let badge = format!("({}{}{})", hkl.0, hkl.1, hkl.2);
    draw_ghost_tag(frame, badge_pos, &badge, dark);
}

fn draw_steric_clashes(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
) {
    let clashes = vp.structure.steric_clashes();
    if clashes.is_empty() {
        return;
    }
    let warn = Color::from_rgba(0.88, 0.22, 0.22, 0.80);
    for (i, j, _) in clashes.into_iter().take(16) {
        if let (Some((pa, ra, _)), Some((pb, rb, _))) = (
            scene.atom_screen(i, origin, px_per_unit),
            scene.atom_screen(j, origin, px_per_unit),
        ) {
            frame.stroke(
                &Path::line(pa, pb),
                Stroke {
                    style: canvas::Style::Solid(warn),
                    width: 2.0,
                    line_cap: LineCap::Round,
                    line_dash: LineDash {
                        segments: &[3.0, 3.0],
                        offset: 0,
                    },
                    ..Stroke::default()
                },
            );
            frame.stroke(
                &Path::circle(pa, ra + 4.5),
                Stroke::default().with_color(warn).with_width(1.6),
            );
            frame.stroke(
                &Path::circle(pb, rb + 4.5),
                Stroke::default().with_color(warn).with_width(1.6),
            );
        }
    }
}

fn draw_adsorption_sites(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    scene: &CachedNativeScene,
    origin: Point,
    px_per_unit: f32,
) {
    use reshiki::materials3d::SurfaceSiteKind;

    for site in vp.adsorption_sites.iter() {
        let (p, _) = scene.project_world(site.position, &vp.camera, origin, px_per_unit);
        let (fill, stroke) = match site.kind {
            SurfaceSiteKind::Top => (
                Color::from_rgba8(13, 148, 136, if site.occupied { 0.14 } else { 0.45 }),
                Color::from_rgba8(13, 148, 136, if site.occupied { 0.40 } else { 0.95 }),
            ),
            SurfaceSiteKind::Bridge => (
                Color::from_rgba8(217, 119, 6, if site.occupied { 0.14 } else { 0.42 }),
                Color::from_rgba8(217, 119, 6, if site.occupied { 0.40 } else { 0.95 }),
            ),
            SurfaceSiteKind::HollowFcc
            | SurfaceSiteKind::HollowHcp
            | SurfaceSiteKind::Hollow4Fold => (
                Color::from_rgba8(79, 70, 229, if site.occupied { 0.14 } else { 0.42 }),
                Color::from_rgba8(79, 70, 229, if site.occupied { 0.40 } else { 0.95 }),
            ),
        };
        let r = if site.occupied { 4.2 } else { 5.8 };
        let path = match site.kind {
            SurfaceSiteKind::Top => Path::circle(p, r),
            SurfaceSiteKind::Bridge => Path::new(|b| {
                b.move_to(Point::new(p.x, p.y - r));
                b.line_to(Point::new(p.x + r, p.y));
                b.line_to(Point::new(p.x, p.y + r));
                b.line_to(Point::new(p.x - r, p.y));
                b.close();
            }),
            SurfaceSiteKind::HollowFcc
            | SurfaceSiteKind::HollowHcp
            | SurfaceSiteKind::Hollow4Fold => Path::new(|b| {
                b.move_to(Point::new(p.x, p.y - r));
                b.line_to(Point::new(p.x + r * 0.92, p.y + r * 0.72));
                b.line_to(Point::new(p.x - r * 0.92, p.y + r * 0.72));
                b.close();
            }),
        };
        frame.fill(&path, fill);
        frame.stroke(&path, Stroke::default().with_color(stroke).with_width(1.5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{Studio, structure::Preset, view};

    #[test]
    fn empty_placement_snaps_only_when_the_active_tool_can_attach() {
        let mut s = Structure::empty();
        let c = s.add_atom("C", [0.; 3], None);
        s.add_atom("H", [-1., 0., 0.], Some(c));
        s.add_atom("H", [0., 1., 0.], Some(c));
        s.add_atom("H", [0., -1., 0.], Some(c));
        let mut studio = Studio::new(None, s, None, None, [1; 3]);
        studio.select_atom(c);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(910., 770.));
        let scene = vp.ensure_scene(&state, false).unwrap();
        let (origin, scale) = scene.screen_transform(bounds, &vp.camera);
        let (point, _, _) = scene.atom_screen(c, origin, scale).unwrap();
        let cursor = Point::new(point.x + 1.5 * scene.units_per_angstrom * scale, point.y);
        let snap = |vp: &Viewport<'_>| {
            vp.compute_empty_placement(&state, cursor, bounds)
                .snap_anchor
        };
        vp.tool = Tool::Fragment;
        vp.active_fragment = FragmentKind::Methyl;
        assert_eq!(snap(&vp), Some(c));
        let predicted = vp.compute_empty_placement(&state, cursor, bounds).world;
        let mut placed = studio.structure.clone();
        let root = placed.attach_fragment(Some(c), FragmentKind::Methyl);
        assert_eq!(predicted, placed.atoms[root].xyz);
        for kind in [FragmentKind::Cp, FragmentKind::Bipy] {
            vp.active_fragment = kind;
            assert_eq!(snap(&vp), None);
        }
        vp.tool = Tool::Atom;
        vp.active_element = "O";
        vp.active_geometry = ElementGeometry::Bent;
        assert_eq!(snap(&vp), Some(c));
        vp.active_geometry = ElementGeometry::Terminal;
        assert_eq!(snap(&vp), None);
    }

    #[test]
    fn clicking_a_projected_bridge_places_the_template_and_undo_frees_the_site() {
        use crate::app::studio3d::{Action, AdsorbateKind, handle_studio_local_action};
        use iced::widget::canvas::Program;
        use reshiki::materials3d::SurfaceSiteKind;

        let slab = Structure::preset(Preset::Pt111Slab);
        let n = slab.atoms.len();
        let mut studio = Studio::new(None, slab, None, None, [1; 3]);
        studio.adsorbate_kind = AdsorbateKind::Co;
        handle_studio_local_action(&mut studio, Action::ToggleAdsorptionSites);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let bounds = Rectangle::new(Point::new(68., 94.), iced::Size::new(910., 770.));
        let scene = vp.ensure_scene(&state, false).unwrap();
        let (origin, scale) = scene.screen_transform(bounds, &vp.camera);
        let (index, site) = vp
            .adsorption_sites
            .iter()
            .enumerate()
            .find(|(_, site)| site.kind == SurfaceSiteKind::Bridge && !site.occupied)
            .unwrap();
        let target = site.position;
        let (p, _) = scene.project_world(target, &vp.camera, origin, scale);
        let cursor = mouse::Cursor::Available(Point::new(bounds.x + p.x, bounds.y + p.y));
        let click = |vp: &Viewport<'_>| {
            let mut state = ViewportState::default();
            let _ = vp.update(
                &mut state,
                &iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                cursor,
            );
            vp.update(
                &mut state,
                &iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor,
            )
            .and_then(|action| action.into_inner().0)
        };
        for tool in [Tool::Erase, Tool::Measure, Tool::Bond, Tool::Atom] {
            vp.tool = tool;
            assert!(!matches!(
                click(&vp),
                Some(ViewportEvent::ClickAdsorptionSite(_))
            ));
        }
        vp.tool = Tool::Select;
        let event = click(&vp).unwrap();
        assert!(matches!(event, ViewportEvent::ClickAdsorptionSite(i) if i == index));
        handle_studio_local_action(&mut studio, Action::Viewport(event));
        assert_eq!(studio.structure.atoms.len(), n + 2);
        assert_eq!(studio.structure.atoms[n].xyz, target);
        assert!(studio.adsorption_markers().unwrap()[index].occupied);
        handle_studio_local_action(&mut studio, Action::Undo);
        assert_eq!(studio.structure.atoms.len(), n);
        assert!(!studio.adsorption_markers().unwrap()[index].occupied);
    }

    #[test]
    fn hiding_cell_keeps_crossing_bonds_and_repeat_copies() {
        use reshiki::scene::Primitive;

        let mut structure = Structure::empty();
        structure.cell = Lattice::from_parameters(6., 6., 6., 90., 90., 90.);
        structure.add_atom("C", [0.75, 3., 3.], None);
        structure.add_atom("C", [5.25, 3., 3.], Some(0));
        let doc = structure.to_reshiki_document(RenderSceneOptions {
            coords_override: None,
            cell_override: None,
            rotation: [1., 0., 0., 0.],
            repeat: [2, 1, 1],
            copy_opacity: 0.34,
            show_cell: false,
            show_hydrogens: true,
            style: models3d::Style::BallStick,
            look: models3d::Look::Flat,
            labels: models3d::Labels::None,
            perspective: 0.,
            turning: false,
            canvas_theme: CanvasTheme::Light,
            color_theme: ColorTheme::default(),
        });
        let model = &doc.models[0];
        assert!(doc.bonds.is_empty(), "no long stick across the cell");
        assert_eq!(model.cell.as_ref().unwrap().crossing[0].image, [-1, 0, 0]);
        assert_eq!(models3d::shown_sites(&doc, model).len(), 4);

        let parts = models3d::primitives(&doc);
        assert!(parts.iter().any(|p| matches!(p, Primitive::Opacity { .. })));
        assert!(
            parts
                .iter()
                .any(|p| matches!(p, Primitive::Wire { dash, .. } if *dash > 0.))
        );
        assert!(!parts.iter().any(|p| matches!(
            p,
            Primitive::Wire { dash: 0., .. } | Primitive::Text { .. } | Primitive::Halo { .. }
        )));
    }

    #[test]
    fn switching_tabs_rebuilds_the_cached_scene_and_pick_positions() {
        let structure = Structure::preset(Preset::Caffeine);
        let first = Studio::new(None, structure.clone(), None, None, [1; 3]);
        let mut second = Studio::new(None, structure, None, None, [1; 3]);
        second.structure.atoms[0].xyz[0] += 2.;
        let state = ViewportState::default();
        let render = |studio: &Studio| {
            view::viewport(studio, CanvasTheme::Light, ColorTheme::default())
                .ensure_scene(&state, false)
                .unwrap()
        };
        let a = render(&first);
        let b = render(&second);
        assert_ne!(a.atom_pos, b.atom_pos);
        assert_eq!(render(&first).atom_pos, a.atom_pos);
    }
}
