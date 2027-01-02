//! Camera, scene cache and pointer interaction for the Studio 3D viewport.
//!
//! Default ergonomics:
//! - `Select` (`V`): Left-drag orbits 3D view, Left-click selects atom(s)
//! - `BoxSelect` (`S`) & `Lasso` (`L`): Square marquee or freehand EvenOdd lasso
//! - Middle-drag (scroll wheel click): Pans the 3D view from any tool
//! - Right-click: Opens native ReShiki context menu at cursor (never mutates atoms)
mod draw;
#[cfg(test)]
mod navigation_tests;

use super::icons::StudioIcon;
use super::structure::{
    Atom3, ElementGeometry, ElementPlacement, FragmentKind, FragmentPlan, Lattice,
    RenderSceneOptions, Structure, add3, cross3, dot3, len3, scale3, sub3,
};
pub(super) use draw::{group_thumbnail, neb_preview};
use iced::mouse;
use iced::time::Instant;
use iced::widget::canvas::{self, Action as CanvasAction, Geometry};
use iced::{Point, Rectangle, Renderer, Size, Theme};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d;
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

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

    pub(super) fn edits_structure(self) -> bool {
        matches!(
            self,
            Self::Atom | Self::AddValence | Self::Bond | Self::Fragment | Self::Move | Self::Erase
        )
    }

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
                "Click H to substitute · Click atom to attach · Alt+click to replace · Alt+scroll for depth"
            }
            Self::AddValence => {
                "Click any atom to add one valence H along its optimal open VSEPR direction"
            }
            Self::Bond => "Click two atoms to create or cycle bond order (1 → 2 → 3)",
            Self::Fragment => {
                "Click atom to attach · Alt for free placement · Alt+scroll for depth · Drag to rotate"
            }
            Self::Move => "Drag an atom (or selection) to reposition in the view plane",
            Self::Measure => "Click 2–4 atoms to measure & edit bond length, angle, or dihedral",
            Self::Erase => "Click an atom to delete it",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderStyle {
    #[default]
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
}

const LARGE_SCENE_SITES: usize = 128;
pub(super) const STACK_HUD_BELOW: f32 = 760.;

/// Local canvas space clear of the display and camera controls. Reserve a
/// second card on compact canvases and a wrapped row on narrow ones. Ease
/// the insets out as the inspector shrinks. They never depend on the pose,
/// selection or tool, so dragging and rotating cannot change the framing.
pub(super) fn fit_area(size: Size) -> Rectangle {
    let stacked = (STACK_HUD_BELOW + 40. - size.width).clamp(0., 40.);
    let wrapped = (520. - size.width).clamp(0., 24.);
    let top = 48. + stacked + wrapped;
    Rectangle {
        x: 36.,
        y: top,
        width: (size.width - 72.).max(1.),
        height: (size.height - top - 48.).max(1.),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Camera3d {
    /// Unit quaternion `[w, x, y, z]`.
    pub rotation: [f32; 4],
    /// Relative zoom multiplier (`1.0` fits cleanly inside the viewport).
    pub zoom: f32,
    /// Projected bounds at the last explicit group Fit, relative to the model
    /// center in drawing units. Window size and wheel zoom remain independent.
    pub preview_fit: Option<Rectangle>,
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
            preview_fit: None,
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
            preview_fit: None,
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
        self.preview_fit = None;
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
            let area = fit_area(viewport);
            let vw = f64::from(area.width);
            let vh = f64::from(area.height);
            let avail = vw.min(vh);
            // Estimate `models3d` base fit scale (`0.44 * avail / reach` px per Å).
            let base_px_per_ang = (0.44 * avail / reach).max(1.0);
            let span_x = (max_x - min_x).max(1.0);
            let span_y = (max_y - min_y).max(1.0);
            let zoom_w = (vw - 24.0) / (span_x * base_px_per_ang);
            let zoom_h = (vh - 10.0) / (span_y * base_px_per_ang);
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
            let min_pan_y = 5.0 - vh * 0.5 + max_y * px_per_ang;
            let max_pan_y = vh * 0.5 - 5.0 + min_y * px_per_ang;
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

    /// Look down a, then roll in camera space until the reciprocal c axis
    /// points up. The direct c vector may have an in-plane component.
    pub(super) fn slab_side(&mut self, cell: Lattice) -> Result<(), String> {
        self.look_with_up(cell.vectors[0], cell.surface_normal()?);
        Ok(())
    }

    pub(super) fn look_with_up(&mut self, direction: [f64; 3], up: [f64; 3]) {
        self.look_along_direction(direction);
        let [x, y, _] = self.rotate_vec(up);
        let half_roll = (0.5 * x.atan2(y)) as f32;
        let roll = [half_roll.cos(), 0., 0., half_roll.sin()];
        self.rotation = normalize_quat(quat_mul(roll, self.rotation));
        self.perspective = 0.;
    }

    pub(super) fn look_along_direction(&mut self, dir: [f64; 3]) {
        let l = len3(dir);
        if l < 1e-8 {
            return;
        }
        let target = scale3(dir, 1.0 / l);
        let z_axis = [0.0_f64, 0.0, 1.0];
        let d = dot3(target, z_axis).clamp(-1.0, 1.0);
        if d >= 1. {
            self.rotation = [1.0, 0.0, 0.0, 0.0];
            return;
        }
        if d <= -1. {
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

pub(super) fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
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
    Zoom {
        factor: f32,
        /// Pointer relative to the center of the viewport in logical pixels.
        offset: [f32; 2],
    },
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
        frame: Option<models3d::InteractionFrame>,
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

/// Shaded model and the geometry shared by hit testing and live motion.
struct CachedNativeScene {
    key: u64,
    doc: reshiki::document::Document,
    owner: u64,
    geometry: models3d::InteractionGeometry,
    lo: reshiki::document::Point,
    hi: reshiki::document::Point,
    center: [f64; 3],
    reach: f32,
    units_per_angstrom: f32,
}

#[derive(Clone)]
struct ShadedPose {
    key: u64,
    // Only the %Vbur overlay needs the opaque geometry of this exact pose.
    occluders: Option<Arc<[models3d::surface::visible::Occluder]>>,
    image: crate::canvas::ModelImage,
    lo: reshiki::document::Point,
}

/// Combine the cached model with the current pan, zoom and canvas size.
struct Projection {
    scene: Arc<CachedNativeScene>,
    camera: Camera3d,
    origin: Point,
    px_per_unit: f32,
    sites: Vec<(Point, f32, f32)>,
}

impl Projection {
    fn new(scene: Arc<CachedNativeScene>, bounds: Rectangle, camera: Camera3d) -> Self {
        let span_x = (scene.hi.x - scene.lo.x).max(1.0);
        let span_y = (scene.hi.y - scene.lo.y).max(1.0);
        let area = fit_area(bounds.size());
        let mut base_fit = (area.width / span_x).min(area.height / span_y);
        let mut focus = Point::new(span_x * 0.5, span_y * 0.5);
        if scene.units_per_angstrom > 0.01 {
            // Leave space to build around small molecules.
            base_fit = base_fit.min(68. / scene.units_per_angstrom);
            // Measure against the canvas being drawn. This also covers Fit
            // before the first redraw after a tab switch or window resize.
            if let Some(frame) = camera.preview_fit {
                let w = (bounds.width - 40.).max(2.);
                let h = (area.height - 32.).max(2.);
                base_fit = base_fit.min(w / frame.width).min(h / frame.height);
                // Pan only as far as needed. Crossing the fit threshold
                // during a resize should not snap the model to a new center.
                let shift = |center: f32, span: f32, available: f32| {
                    let room = (available / base_fit - span).max(0.) * 0.5;
                    center - center.clamp(-room, room)
                };
                focus.x += shift(frame.center_x(), frame.width, w);
                focus.y += shift(frame.center_y(), frame.height, h);
            }
        }
        // Camera zoom is already bounded. A second clamp here would pan
        // the scene after the image stopped scaling at the pointer. Visible
        // tiles bound raster work independently of the projection.
        let px_per_unit = base_fit * camera.zoom;
        let origin = Point::new(
            area.center_x() + camera.pan[0] - focus.x * px_per_unit,
            area.center_y() + camera.pan[1] - focus.y * px_per_unit,
        );
        Self {
            scene,
            camera,
            origin,
            px_per_unit,
            sites: Vec::new(),
        }
    }

    fn screen(&self, x: f32, y: f32) -> Point {
        Point::new(
            self.origin.x + (x - self.scene.lo.x) * self.px_per_unit,
            self.origin.y + (y - self.scene.lo.y) * self.px_per_unit,
        )
    }

    fn atom_screen(&self, idx: usize) -> Option<(Point, f32, f32)> {
        self.sites.get(idx).copied()
    }

    /// Match the front surface of a ball, including a nearer periodic copy.
    fn label_occluded(&self, index: usize, p: Point, radius: f32, depth: f32) -> bool {
        let scale = self.scene.units_per_angstrom * self.px_per_unit;
        self.sites
            .iter()
            .zip(&self.scene.geometry.sites)
            .enumerate()
            .any(|(i, (&(center, r, z), site))| {
                if i == index || !site.visible || (z - depth) * scale + r <= radius * 0.92 {
                    return false;
                }
                let delta = p - center;
                let d2 = delta.x * delta.x + delta.y * delta.y;
                d2 < (r * 0.96).powi(2) && (z - depth) * scale + (r * r - d2).sqrt() > radius * 0.92
            })
    }

    fn camera_distance(&self) -> Option<f64> {
        let perspective = self.camera.perspective;
        (perspective > 0.005).then(|| {
            f64::from(self.scene.reach * (1.2 + 9.0 * (1.0 - perspective.clamp(0.0, 0.45))))
        })
    }

    fn perspective_factor(&self, rot_z: f64) -> f64 {
        self.camera_distance()
            .map_or(1., |cam_z| cam_z / (cam_z - rot_z).max(0.25))
    }

    fn pixels_per_angstrom(&self, rot_z: f64) -> f64 {
        f64::from(self.scene.units_per_angstrom * self.px_per_unit) * self.perspective_factor(rot_z)
    }

    fn midpoint(&self) -> (f32, f32) {
        let scene = &self.scene;
        (
            (scene.lo.x + scene.hi.x) * 0.5,
            (scene.lo.y + scene.hi.y) * 0.5,
        )
    }

    fn project_world(&self, xyz: [f64; 3]) -> (Point, f32) {
        let rel = self.camera.rotate_vec(sub3(xyz, self.scene.center));
        let f = self.perspective_factor(rel[2]) as f32;
        let (cx, cy) = self.midpoint();
        let x = cx + (rel[0] as f32) * self.scene.units_per_angstrom * f;
        let y = cy - (rel[1] as f32) * self.scene.units_per_angstrom * f;
        (self.screen(x, y), rel[2] as f32)
    }

    /// Invert the projection on a camera-facing plane at depth `rot_z` (Å).
    fn unproject_to_depth(&self, screen: Point, rot_z: f64) -> [f64; 3] {
        let (cx, cy) = self.midpoint();
        let center_screen = self.screen(cx, cy);
        let px_per_ang = self.pixels_per_angstrom(rot_z).max(1e-3);
        let rx = f64::from(screen.x - center_screen.x) / px_per_ang;
        let ry = f64::from(-(screen.y - center_screen.y)) / px_per_ang;
        add3(self.scene.center, self.camera.unrotate_vec([rx, ry, rot_z]))
    }
}

#[derive(Default)]
pub struct ViewportState {
    scope: Option<(u64, u64)>,
    drag: Option<DragMode>,
    pressed_button: Option<mouse::Button>,
    last_pos: Option<Point>,
    press_pos: Option<Point>,
    cursor_pos: Option<Point>,
    moved: bool,
    modifiers: iced::keyboard::Modifiers,
    last_click: Option<(Instant, usize, Point, u8)>,
    free_fragment: RefCell<Option<CachedFragment>>,
    attached_fragment: RefCell<Option<CachedFragment>>,
    pose: RefCell<Option<ShadedPose>>,
    scene_cache: RefCell<Option<Arc<CachedNativeScene>>>,
    buried: draw::buried::State,
}

pub(super) type GroupPreview = (
    Arc<super::structure::CopiedGroup>,
    Arc<super::structure::CopiedGroupPlan>,
);

pub(super) struct Viewport<'a> {
    pub plain_canvas: bool,
    pub structure: &'a Structure,
    pub measurement_structure: &'a Structure,
    pub state_id: u64,
    pub image_owner: u64,
    pub scope: (u64, u64),
    pub placement_depth: &'a std::cell::Cell<Option<(u64, f64)>>,
    pub compute_result_rev: u64,
    #[cfg(not(target_arch = "wasm32"))]
    pub orbital: Option<&'a super::orbital::OrbitalSurface>,
    pub preview_frame_id: Option<usize>,
    pub live_md: bool,
    pub preview_coords: Option<&'a [[f64; 3]]>,
    pub animating: bool,
    pub mode_index: usize,
    pub mode_displacement: Option<(&'a [[f64; 3]], f64)>,
    pub preview_cell: Option<Lattice>,
    pub camera: Camera3d,
    pub interaction_frame: Option<models3d::InteractionFrame>,
    pub selection: &'a [usize],
    pub hover: Option<usize>,
    pub bond_anchor: Option<usize>,
    pub tool: Tool,
    pub active_element: &'a str,
    pub active_geometry: ElementGeometry,
    pub active_fragment: FragmentKind,
    pub fragment_attach_site: Option<usize>,
    pub render_style: RenderStyle,
    pub look: models3d::Look,
    pub label_mode: LabelMode,
    pub repeat: [u8; 3],
    pub copy_opacity: f32,
    pub show_cell: bool,
    pub show_hydrogens: bool,
    pub show_bond_orders: bool,
    pub polyhedra: Arc<[super::structure::Polyhedron]>,
    pub clashes: Arc<[(usize, usize, f64)]>,
    pub adsorption_sites: Arc<[reshiki::materials3d::SurfaceSite]>,
    pub pending_cluster: Option<&'a super::PendingCluster>,
    pub miller_preview: Option<(i32, i32, i32)>,
    pub adsorbate_preview: Option<([f64; 3], [f64; 3], String)>,
    pub copied_group: Option<GroupPreview>,
    pub suppress_placement_ghost: bool,
    pub force_vectors: Option<&'a [[f64; 3]]>,
    pub reference_overlay: Option<Arc<super::analyze::OverlayAlignment>>,
    pub buried_volume: Option<Arc<super::analyze::BuriedVolumeResult>>,
    pub solid_angle: Option<Arc<super::solid::SolidAngle>>,
    pub tolman_cone: Option<Arc<super::tolman::Cone>>,
    pub buried_contributors: Option<&'a super::Contributors>,
    pub picking_buried: bool,
    pub buried_include_h: bool,
    pub sterimol_overlay: Option<Arc<super::analyze::SterimolResult>>,
    pub canvas_theme: CanvasTheme,
    pub color_theme: ColorTheme,
}

struct CachedFragment {
    key: (u64, u64, FragmentKind, Option<usize>, Option<usize>),
    plan: Result<Arc<FragmentPlan>, &'static str>,
}

/// Depth-guided placement result shared identically by ghost preview and click commit.
#[derive(Default)]
struct EmptyPlacement {
    world: [f64; 3],
    anchor_world: [f64; 3],
    snap_anchor: Option<usize>,
}

struct ProjectedAtom<'a> {
    index: usize,
    source: usize,
    atom: &'a Atom3,
    center: Point,
    radius: f32,
    depth: f32,
}

impl Viewport<'_> {
    fn shows_probe(&self) -> bool {
        self.buried_volume.is_some() || self.solid_angle.is_some()
    }

    fn active_cell(&self) -> Option<Lattice> {
        self.preview_cell.or(self.structure.cell)
    }

    fn effective_show_hydrogens(&self) -> bool {
        self.show_hydrogens || self.structure.atoms.iter().all(|a| a.element == "H")
    }

    fn minimum_pose(&self) -> Option<&Structure> {
        self.tolman_cone.as_ref()?.pose().map(Arc::as_ref)
    }

    fn atom_xyz(&self, idx: usize) -> Option<[f64; 3]> {
        let position = self
            .preview_coords
            .and_then(|coords| coords.get(idx).copied())
            .or_else(|| {
                self.minimum_pose()
                    .unwrap_or(self.structure)
                    .atoms
                    .get(idx)
                    .map(|atom| atom.xyz)
            })?;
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

    #[cfg(not(target_arch = "wasm32"))]
    fn displayed_orbital(&self) -> Option<&super::orbital::OrbitalSurface> {
        self.orbital.filter(|_| {
            self.render_style != RenderStyle::Wireframe
                && self.active_cell().is_none()
                && !self.animating
                && self.mode_displacement.is_none()
        })
    }

    // Mode and amplitude change the pose, never the underlying calculation.
    fn displacement_key(&self) -> Option<(usize, u64)> {
        self.mode_displacement
            .map(|(_, a)| (self.mode_index, a.to_bits()))
    }

    fn scene_key(&self) -> u64 {
        let mut h = DefaultHasher::new();
        // Iced reuses the same canvas state across tabs. Revisions are local to each Studio.
        self.image_owner.hash(&mut h);
        self.state_id.hash(&mut h);
        // Fit releases a drag's framing without changing the document revision.
        self.interaction_frame.is_some().hash(&mut h);
        self.structure.atoms.len().hash(&mut h);
        self.structure.bonds.len().hash(&mut h);
        self.compute_result_rev.hash(&mut h);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(surface) = self.displayed_orbital() {
            // Changing the look can reuse the same world-space mesh.
            let look = surface.figure.look;
            surface.id.hash(&mut h);
            (look.fill as u8, look.mesh, look.opacity, look.phase_colors).hash(&mut h);
        }
        // The torsion search is deterministic for one geometry, site and
        // apex. Orbiting and zooming reuse the resulting molecular scene.
        if let Some(cone) = &self.tolman_cone
            && cone.pose().is_some()
        {
            (cone.donor, cone.metal, cone.apex.map(f64::to_bits)).hash(&mut h);
        }
        self.preview_frame_id.hash(&mut h);
        self.preview_coords.is_some().hash(&mut h);
        // During playback project displacement vectors against a fixed equilibrium
        // frame. Pausing lets the camera fit the displaced coordinates.
        self.displacement_key()
            .filter(|_| !self.animating)
            .hash(&mut h);
        self.preview_cell.is_some().hash(&mut h);
        self.camera.perspective.to_bits().hash(&mut h);
        (self.render_style as u8).hash(&mut h);
        (self.look as u8).hash(&mut h);
        self.repeat.hash(&mut h);
        self.copy_opacity.to_bits().hash(&mut h);
        self.show_cell.hash(&mut h);
        self.show_hydrogens.hash(&mut h);
        self.show_bond_orders.hash(&mut h);
        self.canvas_theme.is_dark().hash(&mut h);
        (self.color_theme as u8).hash(&mut h);

        h.finish()
    }

    fn ensure_scene(&self, state: &ViewportState, turning: bool) -> Option<Arc<CachedNativeScene>> {
        if self.structure.atoms.is_empty() {
            return None;
        }
        let key = self.scene_key();
        if let Some(cached) = state.scene_cache.borrow().as_ref()
            // Rotation leaves the key unchanged. During atom edits keep
            // the press-time topology only after dropping any stale orbital.
            && (cached.key == key
                || (turning
                    && matches!(state.drag, Some(DragMode::MoveAtom(_)))
                    && cached.owner == self.image_owner
                    && cached.doc.models.first()?.surface.is_none()))
        {
            return Some(cached.clone());
        }
        let displaced_coords = self.mode_displacement.filter(|_| !self.animating).map(|_| {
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
            show_hydrogens: self.effective_show_hydrogens(),
            show_bond_orders: self.show_bond_orders,
            style: self.render_style.to_model3d_style(),
            look: self.look,
            labels: models3d::Labels::None,
            perspective: self.camera.perspective,
            canvas_theme: self.canvas_theme,
            color_theme: self.color_theme,
        };
        let doc = self
            .minimum_pose()
            .unwrap_or(self.structure)
            .to_reshiki_document(opts);
        // The transient model already has all atoms in calculation order,
        // including generated H. Hiding them only changes site visibility.
        #[cfg(not(target_arch = "wasm32"))]
        let (doc, meshes) = if let Some(surface) = self.displayed_orbital() {
            let mut doc = doc;
            doc.models.first_mut()?.surface = Some(surface.figure.clone());
            (doc, Some(surface.meshes.0.clone()))
        } else {
            (doc, None)
        };
        #[cfg(target_arch = "wasm32")]
        let meshes = None;
        let model = doc.models.first()?;
        let geometry = if let Some(meshes) = meshes {
            // A frame retained from an earlier atom edit may clip a lobe.
            models3d::interaction_geometry_with_surface(&doc, model, meshes)?
        } else {
            let mut geometry = models3d::interaction_geometry(&doc, model)?;
            if let Some(frame) = self.interaction_frame {
                geometry.set_frame(frame);
            }
            geometry
        };
        let (lo, hi) = geometry.bounds;
        let built = Arc::new(CachedNativeScene {
            key,
            doc,
            owner: self.image_owner,
            lo,
            hi,
            center: geometry.center.map(f64::from),
            reach: geometry.reach,
            units_per_angstrom: geometry.scale,
            geometry,
        });
        *state.scene_cache.borrow_mut() = Some(built.clone());
        Some(built)
    }

    // Hit tests use the cheap projection alone. Only paint a new pose on a
    // redraw and reuse it across pointer hover, pan and zoom. The probe
    // occludes the exact rendered model, so keep both at full detail
    // throughout an orbit, including on repeated crystals.
    fn shaded_pose(&self, state: &ViewportState, scene: &CachedNativeScene) -> Option<ShadedPose> {
        let model = scene.doc.models.first()?;
        let orbiting = state.moved && matches!(state.drag, Some(DragMode::Orbit));
        let turning = orbiting
            && !self.shows_probe()
            && self.tolman_cone.is_none()
            && (model.surface.is_some() || scene.geometry.sites.len() >= LARGE_SCENE_SITES);
        let mut h = DefaultHasher::new();
        scene.key.hash(&mut h);
        turning.hash(&mut h);
        self.animating.hash(&mut h);
        self.state_id.hash(&mut h);
        self.camera.rotation.map(f32::to_bits).hash(&mut h);
        self.displacement_key().hash(&mut h);
        let key = h.finish();
        if let Some(pose) = state
            .pose
            .borrow()
            .as_ref()
            .filter(|p| p.key == key && (!self.shows_probe() || p.occluders.is_some()))
        {
            return Some(pose.clone());
        }
        let mut model = model.clone();
        model.rotation = self.camera.rotation;
        model.turning = turning;
        for (i, atom) in model.atoms.iter_mut().enumerate() {
            atom.xyz = self.atom_xyz(i)?.map(|v| v as f32);
        }
        let mut occluders = self.shows_probe().then(Vec::new);
        let mut prims =
            scene
                .geometry
                .primitives_with_occluders(&scene.doc, &model, occluders.as_mut())?;
        let (lo, hi) = (scene.lo, scene.hi);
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
            crate::canvas::ModelImage::studio(prims, image_lo, image_hi, key, self.image_owner);
        // Continuous motion rarely revisits a pose. Drop only this tab's
        // previous tiles on a cache miss, leaving other tabs intact.
        if self.live_md || self.animating || orbiting {
            crate::canvas::forget_model_images(self.image_owner);
        }
        let pose = ShadedPose {
            key,
            occluders: occluders.map(Arc::from),
            image: if turning || self.animating {
                image.turning()
            } else {
                image
            },
            lo: image_lo,
        };
        *state.pose.borrow_mut() = Some(pose.clone());
        Some(pose)
    }

    /// When returning from the drawing, keep the current camera unless
    /// the picked atoms are outside the part of the canvas clear of controls.
    pub(super) fn drawing_pick_pan(&self, size: Size) -> Option<[f32; 2]> {
        if self.camera.zoom <= 1. && self.camera.pan == [0.; 2] {
            return None;
        }
        let scene = self.ensure_scene(&ViewportState::default(), false)?;
        let projection = Projection::new(scene, Rectangle::with_size(size), self.camera);
        let area = fit_area(size);
        let mut points = self
            .selection
            .iter()
            .filter_map(|&i| Some(projection.project_world(self.atom_xyz(i)?).0));
        let first = points.next()?;
        let (mut lo, mut hi) = (first, first);
        for p in points {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
        if area.contains(lo) && area.contains(hi) {
            return None;
        }
        // At high zoom a whole bond may not fit. Keep its first pick in view.
        let target = if hi.x - lo.x <= area.width && hi.y - lo.y <= area.height {
            Point::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5)
        } else if area.contains(first) {
            return None;
        } else {
            first
        };
        let delta = area.center() - target;
        Some([self.camera.pan[0] + delta.x, self.camera.pan[1] + delta.y])
    }

    // Fit is explicit. Selecting another site or rotating the molecule
    // must never move the camera to follow a changing group preview.
    pub(super) fn fit_preview(&self, size: Size, positions: &[[f64; 3]]) -> Camera3d {
        let bounds = Rectangle::with_size(size);
        let Some(projection) = self.projection(&ViewportState::default(), bounds, false) else {
            return self.camera;
        };
        let center = fit_area(size).center();
        let mut lo = center;
        let mut hi = center;
        let preview = positions
            .iter()
            .map(|&xyz| (projection.project_world(xyz).0, 0.));
        let target = projection.sites.iter().map(|&(p, r, _)| (p, r));
        for (p, r) in target.chain(preview) {
            lo.x = lo.x.min(p.x - r);
            lo.y = lo.y.min(p.y - r);
            hi.x = hi.x.max(p.x + r);
            hi.y = hi.y.max(p.y + r);
        }
        let scale = projection.px_per_unit;
        Camera3d {
            preview_fit: Some(Rectangle {
                x: (lo.x - center.x) / scale,
                y: (lo.y - center.y) / scale,
                width: (hi.x - lo.x) / scale,
                height: (hi.y - lo.y) / scale,
            }),
            ..self.camera
        }
    }

    fn projection(
        &self,
        state: &ViewportState,
        bounds: Rectangle,
        turning: bool,
    ) -> Option<Projection> {
        let mut projection =
            Projection::new(self.ensure_scene(state, turning)?, bounds, self.camera);
        let sites = &projection.scene.geometry.sites;
        let count = if self.picks_copies()
            || self.buried_contributors.is_some()
            || self.label_mode != LabelMode::None
        {
            sites.len()
        } else {
            self.structure.atoms.len()
        };
        for site in sites.iter().take(count) {
            let point = self.project_site(&projection, site)?;
            projection.sites.push(point);
        }
        Some(projection)
    }

    fn project_site(
        &self,
        projection: &Projection,
        site: &models3d::InteractionSite,
    ) -> Option<(Point, f32, f32)> {
        let xyz = add3(self.atom_xyz(site.source)?, site.offset.map(f64::from));
        let (p, z) = projection.project_world(xyz);
        let radius = if self.render_style == RenderStyle::Wireframe {
            0.25
        } else {
            site.radius
        };
        let r = radius * projection.pixels_per_angstrom(f64::from(z)) as f32;
        Some((p, r.max(3.5), z))
    }

    fn visible_atoms(&self, projection: &Projection) -> impl Iterator<Item = ProjectedAtom<'_>> {
        let label_copies = matches!(
            self.label_mode,
            LabelMode::Elements | LabelMode::Heteroatoms
        );
        projection
            .scene
            .geometry
            .sites
            .iter()
            .enumerate()
            .take(
                if label_copies || self.picking_buried || self.buried_contributors.is_some() {
                    projection.sites.len()
                } else {
                    self.structure.atoms.len()
                },
            )
            .filter(|(_, site)| site.visible)
            .filter_map(move |(index, site)| {
                let atom = self.structure.atoms.get(site.source)?;
                let (center, radius, depth) = projection.atom_screen(index)?;
                Some(ProjectedAtom {
                    index,
                    source: site.source,
                    atom,
                    center,
                    radius,
                    depth,
                })
            })
    }

    fn pick_atom(&self, state: &ViewportState, cursor: Point, bounds: Rectangle) -> Option<usize> {
        let turning = matches!(state.drag, Some(DragMode::Orbit | DragMode::MoveAtom(_)));
        let projection = self.projection(state, bounds, turning)?;
        self.pick_site(&projection, cursor)
            .map(|(_, site)| site.source)
    }

    // Keep the original marker indices so a pin survives pose edits.
    fn visible_sites(&self) -> impl Iterator<Item = (usize, &reshiki::materials3d::SurfaceSite)> {
        self.adsorption_sites
            .iter()
            .enumerate()
            .filter(|(_, site)| {
                self.pending_cluster
                    .is_none_or(|pending| pending.shows(site.kind))
            })
    }

    fn picks_copies(&self) -> bool {
        self.picking_buried || matches!(self.tool, Tool::Atom | Tool::Fragment | Tool::AddValence)
    }

    // Use the displayed image for placement guides, but edit its source just once.
    fn pick_site<'a>(
        &self,
        projection: &'a Projection,
        cursor: Point,
    ) -> Option<(usize, &'a models3d::InteractionSite)> {
        let sites = &projection.scene.geometry.sites;
        let mut direct_hit: Option<(usize, f32)> = None;
        let mut margin_hit: Option<(usize, f32)> = None;
        for (i, (&(p, r, z), site)) in projection.sites.iter().zip(sites).enumerate() {
            if !site.visible || (i >= self.structure.atoms.len() && !self.picks_copies()) {
                continue;
            }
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
        let (index, _) = direct_hit.or(margin_hit)?;
        Some((index, sites.get(index)?))
    }

    fn atoms_in_region(
        &self,
        state: &ViewportState,
        bounds: Rectangle,
        contains: impl Fn(Point) -> bool,
    ) -> Vec<usize> {
        let Some(projection) = self.projection(state, bounds, false) else {
            return Vec::new();
        };
        self.visible_atoms(&projection)
            .filter(|a| a.index < self.structure.atoms.len())
            .filter_map(|a| contains(a.center).then_some(a.index))
            .collect()
    }

    fn fragment_preview(
        &self,
        state: &ViewportState,
        anchor: Option<usize>,
    ) -> Result<Arc<FragmentPlan>, &'static str> {
        // Retain both templates while crossing the snap boundary. Neither
        // pointer motion nor camera motion changes their world geometry.
        let mut cache = if anchor.is_some() {
            state.attached_fragment.borrow_mut()
        } else {
            state.free_fragment.borrow_mut()
        };
        let key = (
            self.image_owner,
            self.state_id,
            self.active_fragment,
            self.fragment_attach_site,
            anchor,
        );
        if let Some(cached) = cache.as_ref()
            && cached.key == key
        {
            return cached.plan.clone();
        }
        let plan = match anchor.and_then(|i| {
            self.structure.fragment_attachment_error_at(
                i,
                self.active_fragment,
                self.fragment_attach_site,
            )
        }) {
            Some(reason) => Err(reason),
            None => Ok(Arc::new(self.structure.fragment_plan_with_site(
                anchor,
                self.active_fragment,
                self.fragment_attach_site,
            ))),
        };
        *cache = Some(CachedFragment {
            key,
            plan: plan.clone(),
        });
        plan
    }

    fn placement_depth(&self) -> f64 {
        match self.placement_depth.get() {
            Some((revision, depth)) if revision == self.state_id => depth,
            _ => 0.,
        }
    }

    /// Keep depth stable across the entire canvas, including near other atoms.
    fn compute_empty_placement(
        &self,
        state: &ViewportState,
        projection: &Projection,
        cursor: Point,
        alt: bool,
    ) -> EmptyPlacement {
        let mut sum = [0.; 3];
        let mut count = 0;
        for &idx in self.selection {
            if let Some(xyz) = self.atom_xyz(idx) {
                sum = add3(sum, xyz);
                count += 1;
            }
        }
        let center = projection.scene.center;
        let anchor_world = if count > 0 {
            scale3(sum, 1. / f64::from(count))
        } else {
            center
        };
        let depth = self.placement_depth();
        let plane = self.camera.rotate_vec(sub3(anchor_world, center))[2] + depth;
        let mut placement = EmptyPlacement {
            world: projection.unproject_to_depth(cursor, plane),
            anchor_world,
            snap_anchor: None,
        };
        if alt || depth != 0. {
            return placement;
        }
        if let &[index] = self.selection
            && let Some(atom) = self.structure.atoms.get(index)
        {
            if self.tool == Tool::Fragment {
                // Snap only near the actual attachment site. Hovering on
                // the opposite side of a selected atom should stay free.
                if let Ok(plan) = self.fragment_preview(state, Some(index))
                    && projection.project_world(plan.center).0.distance(cursor) <= 24.
                {
                    placement.world = plan.center;
                    placement.snap_anchor = Some(index);
                }
            } else if self.tool == Tool::Atom {
                let diff = sub3(placement.world, anchor_world);
                let dist = len3(diff);
                let order = self.active_geometry.attach_bond_order(self.active_element);
                if dist > 0.35
                    && dist <= 2.55
                    && (atom.element == "H"
                        || self
                            .structure
                            .attachment_valence(index)
                            .is_none_or(|r| r >= i32::from(order)))
                {
                    placement.world = if atom.element == "H" {
                        anchor_world
                    } else {
                        let ideal = Structure::ideal_attach_distance(
                            &atom.element,
                            self.active_element,
                            order,
                        );
                        add3(anchor_world, scale3(diff, ideal / dist))
                    };
                    placement.snap_anchor = Some(index);
                }
            }
        }
        placement
    }

    fn screen_delta_to_world(
        &self,
        state: &ViewportState,
        bounds: Rectangle,
        atom_idx: usize,
        dx: f32,
        dy: f32,
    ) -> [f64; 3] {
        // Pointer events can arrive faster than frames. Only the dragged
        // site's depth matters, even for a view with many periodic copies.
        let (Some(scene), Some(xyz)) = (self.ensure_scene(state, true), self.atom_xyz(atom_idx))
        else {
            return [0.; 3];
        };
        let depth = self.camera.rotate_vec(sub3(xyz, scene.center))[2];
        let px_per_ang = Projection::new(scene, bounds, self.camera)
            .pixels_per_angstrom(depth)
            .max(1e-3);
        self.camera
            .unrotate_vec([f64::from(dx) / px_per_ang, f64::from(-dy) / px_per_ang, 0.0])
    }
}

/// Even-odd ray-casting point-in-polygon test matching `FillRule::EvenOdd`.
pub(super) fn point_in_polygon(p: Point, polygon: &[Point]) -> bool {
    let [_, _, .., last] = polygon else {
        return false;
    };
    let mut inside = false;
    let mut prev = *last;
    for &point in polygon {
        if (point.y > p.y) != (prev.y > p.y)
            && p.x < (prev.x - point.x) * (p.y - point.y) / (prev.y - point.y + 1e-9) + point.x
        {
            inside = !inside;
        }
        prev = point;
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
        // Iced reuses the canvas across tabs. A press, hover, or click
        // sequence ends with the visit, even when we return to the same tab.
        if state
            .scope
            .replace(self.scope)
            .is_some_and(|old| old != self.scope)
        {
            *state = ViewportState {
                scope: Some(self.scope),
                modifiers: state.modifiers,
                ..ViewportState::default()
            };
        }
        if let iced::Event::Window(iced::window::Event::Unfocused) = event {
            // The pointer can be released in another window. Commit a moved
            // selection once and discard any pending click or marquee.
            let drag = state.drag.take();
            state.modifiers = iced::keyboard::Modifiers::default();
            state.pressed_button = None;
            state.last_pos = None;
            state.press_pos = None;
            state.cursor_pos = None;
            state.last_click = None;
            state.moved = false;
            return match drag {
                Some(DragMode::MoveAtom(_)) => {
                    Some(CanvasAction::publish(ViewportEvent::EndAtomDrag))
                }
                _ if self.hover.is_some() => {
                    Some(CanvasAction::publish(ViewportEvent::HoverAtom(None)))
                }
                _ => Some(CanvasAction::request_redraw()),
            };
        }
        if let iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) = event {
            let alt_changed = state.modifiers.alt() != m.alt();
            state.modifiers = *m;
            if alt_changed
                && matches!(self.tool, Tool::Atom | Tool::Fragment)
                && state.cursor_pos.is_some()
            {
                return Some(CanvasAction::request_redraw());
            }
            return None;
        }
        let iced::Event::Mouse(mouse_event) = event else {
            return None;
        };
        match mouse_event {
            mouse::Event::CursorLeft => {
                state.cursor_pos = None;
                if self.hover.is_some() {
                    return Some(CanvasAction::publish(ViewportEvent::HoverAtom(None)));
                }
                Some(CanvasAction::request_redraw())
            }
            mouse::Event::WheelScrolled { delta } => {
                let pos = cursor.position_in(bounds)?;
                state.cursor_pos = Some(pos);
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y * 0.10,
                    mouse::ScrollDelta::Pixels { y, .. } => *y * 0.004,
                };
                if state.modifiers.alt()
                    && matches!(self.tool, Tool::Atom | Tool::Fragment)
                    && !self.suppress_placement_ghost
                    && !self.structure.atoms.is_empty()
                    && state.drag.is_none()
                {
                    // One wheel notch moves the free plane a quarter Å.
                    let depth = (self.placement_depth() + f64::from(dy) * 2.5).clamp(-10., 10.);
                    self.placement_depth.set(Some((self.state_id, depth)));
                    return Some(CanvasAction::request_redraw().and_capture());
                }
                let factor = (1.0 + dy).clamp(0.75, 1.35);
                let center = fit_area(bounds.size()).center();
                let offset = [pos.x - center.x, pos.y - center.y];
                Some(CanvasAction::publish(ViewportEvent::Zoom { factor, offset }).and_capture())
            }
            mouse::Event::ButtonPressed(
                button @ (mouse::Button::Middle | mouse::Button::Right | mouse::Button::Left),
            ) => {
                let pos = cursor.position_in(bounds)?;
                if state.pressed_button.is_some() {
                    return Some(CanvasAction::capture());
                }
                state.pressed_button = Some(*button);
                state.last_pos = Some(pos);
                state.press_pos = Some(pos);
                state.cursor_pos = Some(pos);
                state.moved = false;

                // Snapshot modifiers before the drag threshold so modified clicks still toggle.
                let cmd = state.modifiers.command();
                let shift = state.modifiers.shift();
                let press_mods = ClickMods {
                    additive: shift || cmd,
                    alt: state.modifiers.alt(),
                };
                let drag = match (*button, self.tool) {
                    (mouse::Button::Middle, _) => DragMode::Pan,
                    (mouse::Button::Right, _) => DragMode::RightPending,
                    _ if cmd => DragMode::Pending {
                        pan: true,
                        press_mods,
                    },
                    (_, Tool::BoxSelect) => DragMode::BoxSelect {
                        start: pos,
                        current: pos,
                    },
                    (_, Tool::Lasso) => DragMode::LassoSelect { points: vec![pos] },
                    (_, Tool::Move)
                        if self.preview_coords.is_none()
                            && self.minimum_pose().is_none()
                            && self.mode_displacement.is_none()
                            && !self.animating =>
                    {
                        self.pick_atom(state, pos, bounds)
                            .map(DragMode::MoveAtom)
                            .unwrap_or(DragMode::Pending {
                                pan: shift,
                                press_mods,
                            })
                    }
                    _ => DragMode::Pending {
                        pan: shift && self.tool == Tool::Select,
                        press_mods,
                    },
                };
                let action = match drag {
                    DragMode::MoveAtom(index) => {
                        let frame = state
                            .scene_cache
                            .borrow()
                            .as_ref()
                            .map(|scene| scene.geometry.frame());
                        CanvasAction::publish(ViewportEvent::BeginAtomDrag { index, frame })
                            .and_capture()
                    }
                    _ => CanvasAction::capture(),
                };
                state.drag = Some(drag);
                Some(action)
            }
            mouse::Event::CursorMoved { position } => {
                let in_pos = cursor.position_in(bounds);
                if state.drag.is_some()
                    && let Some(last) = state.last_pos
                {
                    // A captured drag keeps following the pointer past the
                    // panel edge. Only placement guides are clipped to it.
                    let pos = Point::new(position.x - bounds.x, position.y - bounds.y);
                    state.cursor_pos = in_pos;
                    let press_origin = state.press_pos.unwrap_or(last);

                    let first_move = !state.moved;
                    let moved_enough = press_origin.distance(pos) >= 4.0;
                    if moved_enough {
                        state.moved = true;
                        state.last_click = None;
                    }
                    state.last_pos = Some(pos);
                    // Include motion below the threshold on the first drag event.
                    let from = if first_move { press_origin } else { last };
                    if moved_enough && let Some(DragMode::Pending { pan, .. }) = state.drag {
                        state.drag = Some(if pan { DragMode::Pan } else { DragMode::Orbit });
                    }
                    let dx = pos.x - from.x;
                    let dy = pos.y - from.y;
                    let event = match &mut state.drag {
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
                        Some(DragMode::Orbit) if state.moved => {
                            ViewportEvent::Orbit(dx, dy, state.modifiers.alt())
                        }
                        Some(DragMode::Pan) if state.moved => ViewportEvent::Pan(dx, dy),
                        Some(DragMode::MoveAtom(index)) if state.moved => {
                            let index = *index;
                            ViewportEvent::DragAtom {
                                index,
                                delta_world: self
                                    .screen_delta_to_world(state, bounds, index, dx, dy),
                            }
                        }
                        _ => return Some(CanvasAction::capture()),
                    };
                    return Some(CanvasAction::publish(event).and_capture());
                }
                let Some(pos) = in_pos else {
                    let left = state.cursor_pos.take().is_some();
                    if self.hover.is_some() && state.drag.is_none() {
                        return Some(CanvasAction::publish(ViewportEvent::HoverAtom(None)));
                    }
                    if left && matches!(self.tool, Tool::Atom | Tool::Fragment) {
                        return Some(CanvasAction::request_redraw());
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
                state.cursor_pos = cursor.position_in(bounds);
                let release_pos = state.cursor_pos.or(state.last_pos.take());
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
                        let xs = start.x.min(end.x)..=start.x.max(end.x);
                        let ys = start.y.min(end.y)..=start.y.max(end.y);
                        let indices = self.atoms_in_region(state, bounds, |p| {
                            xs.contains(&p.x) && ys.contains(&p.y)
                        });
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
                        let indices =
                            self.atoms_in_region(state, bounds, |p| point_in_polygon(p, &points));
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
                                && let Some(projection) = self.projection(state, bounds, false)
                            {
                                let mut best_site: Option<(usize, f32)> = None;
                                for (si, site) in self.visible_sites() {
                                    if site.occupied {
                                        continue;
                                    }
                                    let (sp, _) = projection.project_world(site.position);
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
                            let pos = if matches!(self.tool, Tool::Fragment | Tool::Atom) {
                                press_pos.unwrap_or(pos)
                            } else {
                                pos
                            };
                            if !(self.tool == Tool::Fragment && mods.alt)
                                && let Some(index) = self.pick_atom(state, pos, bounds)
                            {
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
                                let placement = self
                                    .projection(state, bounds, false)
                                    .map(|projection| {
                                        self.compute_empty_placement(
                                            state,
                                            &projection,
                                            pos,
                                            mods.alt,
                                        )
                                    })
                                    .unwrap_or_default();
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
        if !cursor.is_over(bounds) || state.scope.is_some_and(|scope| scope != self.scope) {
            return mouse::Interaction::default();
        }
        match &state.drag {
            Some(DragMode::Orbit | DragMode::Pan | DragMode::MoveAtom(_)) => {
                mouse::Interaction::Grabbing
            }
            Some(DragMode::BoxSelect { .. } | DragMode::LassoSelect { .. }) => {
                mouse::Interaction::Crosshair
            }
            _ if self.tool == Tool::Fragment && state.modifiers.alt() => {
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
        // A redraw can precede this visit's first input event.
        if state.scope.is_some_and(|scope| scope != self.scope) {
            return self.draw_frame(&ViewportState::default(), renderer, theme, bounds);
        }
        self.draw_frame(state, renderer, theme, bounds)
    }
}

#[cfg(test)]
mod performance;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{Studio, structure::Preset, view};

    #[test]
    fn slab_side_leaves_the_existing_co_clear_of_the_next_site_label() {
        use crate::app::studio3d::{
            Action, InspectorPage, SlabPosition, ViewDirection, handle_studio_local_action,
        };
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [2, 2, 1],
        );
        studio.page = InspectorPage::Cell;
        studio.copy_opacity = 0.14;
        for size in [
            Size::new(596., 510.),
            Size::new(848., 690.),
            Size::new(1012., 770.),
        ] {
            studio.viewport_size = size;
            handle_studio_local_action(&mut studio, Action::LookAlong(ViewDirection::SlabSide));
            for position in [SlabPosition::Center, SlabPosition::Bottom] {
                handle_studio_local_action(&mut studio, Action::PositionSlab(position));
                let state = ViewportState::default();
                let bounds = Rectangle::with_size(size);
                let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
                let projection = vp.projection(&state, bounds, false).unwrap();
                // With atom labels off, Select only needs the original atoms.
                // Independently project all the displayed copies as a check.
                assert_eq!(projection.sites.len(), studio.structure.atoms.len());
                let mut labelled =
                    view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
                labelled.label_mode = LabelMode::Elements;
                let full = labelled.projection(&state, bounds, false).unwrap();
                let shown: Vec<_> = labelled.visible_atoms(&full).collect();
                assert!(
                    shown
                        .iter()
                        .any(|a| a.index >= projection.sites.len() && a.atom.element == "O")
                );
                let (_, base, tag) = vp.adsorbate_preview.as_ref().unwrap();
                let base = projection.project_world(*base).0;
                let mut measurement = None;
                for _ in 0..2 {
                    let pos =
                        draw::site_tag_position(&vp, base, tag, size, &projection, measurement);
                    let area = draw::ghost_tag_bounds(pos, tag);
                    assert!(!measurement.is_some_and(|m| area.intersects(&m)));
                    assert!(
                        area.x >= 0.
                            && area.y >= 0.
                            && area.x + area.width <= size.width
                            && area.y + area.height <= size.height
                    );
                    for atom in &shown {
                        assert!(
                            !area.expand(atom.radius).contains(atom.center),
                            "covered {} site {} at {size:?} in {area:?}",
                            atom.atom.element,
                            atom.index
                        );
                    }
                    measurement = Some(area);
                }
            }
        }
    }

    #[test]
    fn site_tag_only_moves_for_drawn_periodic_images() {
        let mut structure = Structure::empty();
        structure.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        structure.add_atom("O", [5.; 3], None);
        let studio = Studio::new(None, structure, None, None, [2, 1, 1]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        vp.camera.rotation = [1., 0., 0., 0.];
        let state = ViewportState::default();
        let size = Size::new(800., 640.);
        for (repeat, opacity, visible) in [(2, 0.14, true), (1, 0.14, false), (2, 0., false)] {
            vp.repeat = [repeat, 1, 1];
            vp.copy_opacity = opacity;
            let projection = vp
                .projection(&state, Rectangle::with_size(size), false)
                .unwrap();
            // Put the preferred tag rectangle over the +a oxygen position.
            let copy = projection.project_world([15., 5., 5.]).0;
            let base = Point::new(copy.x + 30., copy.y + 16.);
            let pos = draw::site_tag_position(&vp, base, "Top", size, &projection, None);
            assert_eq!(draw::ghost_tag_bounds(pos, "Top").contains(copy), !visible);
        }
    }

    #[test]
    fn slab_side_projects_the_normal_up_and_fits_all_repeated_cell_corners() {
        use crate::app::studio3d::{Action, ViewDirection, handle_studio_local_action};
        // A nearly vertical a exercises the near-pole view direction. The
        // normal is close to +x, while c has substantial tangential shear.
        let cell = Lattice {
            vectors: [[0.03, 0., 6.], [0., -7., 1.], [18., 3., -2.]],
        };
        let mut slab = Structure::empty();
        slab.cell = Some(cell);
        slab.add_atom("Pt", cell.cartesian([0.3, 0.4, 0.1]), None);
        slab.add_atom("Pt", cell.cartesian([0.6, 0.5, 0.2]), None);
        let mut studio = Studio::new(None, slab.clone(), None, None, [3, 2, 1]);
        let bounds = Rectangle::with_size(Size::new(380., 320.));
        studio.viewport_size = bounds.size();
        studio.camera.pan = [1200., -950.];
        studio.camera.zoom = 5.;
        studio.camera.perspective = 0.14;
        let rev = studio.compute_result_rev;
        handle_studio_local_action(&mut studio, Action::LookAlong(ViewDirection::SlabSide));
        assert!(studio.camera.is_ortho());
        let normal = cell.surface_normal().unwrap();
        assert!(len3(sub3(studio.camera.rotate_vec(normal), [0., 1., 0.])) < 1e-6);
        assert!(
            len3(sub3(
                studio.camera.rotate_vec(cell.vectors[0]),
                [0., 0., len3(cell.vectors[0])]
            )) < 1e-5
        );
        let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let projection = vp
            .projection(&ViewportState::default(), bounds, false)
            .unwrap();
        let base = projection.project_world([0.; 3]).0;
        let up = projection.project_world(normal).0;
        assert!(up.y < base.y && (up.x - base.x).abs() < 1e-4);
        for a in [0., 3.] {
            for b in [0., 2.] {
                for c in [0., 1.] {
                    let p = projection.project_world(cell.cartesian([a, b, c])).0;
                    assert!(bounds.contains(p), "{p:?}");
                }
            }
        }
        handle_studio_local_action(&mut studio, Action::TogglePerspective);
        assert!(!studio.camera.is_ortho());
        assert_eq!(studio.structure, slab);
        assert_eq!(studio.compute_result_rev, rev);
        assert!(!studio.is_dirty() && !studio.can_undo());
    }

    #[tokio::test]
    #[ignore = "Opt-in Studio Fit across retained tabs and a window resize"]
    async fn fit_uses_the_returning_tabs_visible_viewport() {
        use crate::app::studio3d::{Action, InspectorPage, ViewDirection};
        use crate::app::{App, Message, tabs};
        use iced::advanced::renderer::Headless;
        use iced_runtime::{UserInterface, user_interface::Cache};
        use reshiki::document::Point as DrawingPoint;

        let mut renderer =
            <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
                .await
                .expect("headless renderer");
        for length in [9, 25] {
            let mut cache = Cache::new();
            let mut redraw = |app: &mut App, size| {
                let mut ui = UserInterface::build(
                    app.view(),
                    size,
                    std::mem::take(&mut cache),
                    &mut renderer,
                );
                let mut messages = Vec::new();
                let _ = ui.update(
                    &[iced::Event::Window(iced::window::Event::RedrawRequested(
                        Instant::now(),
                    ))],
                    mouse::Cursor::Unavailable,
                    &mut renderer,
                    &mut iced::advanced::clipboard::Null,
                    &mut messages,
                );
                cache = ui.into_cache();
                for message in messages {
                    let _ = app.update(message);
                }
                app.tab.studio3d.as_ref().unwrap().viewport_size
            };

            let (mut app, _) = App::new();
            app.recovered.clear();
            app.tab.busy = false;
            let wide = Size::new(1560., 920.);
            let compact = Size::new(1024., 640.);
            let _ = app.update(Message::WindowSize(wide));
            let doc = &mut app.tab.doc;
            let ring: Vec<_> = (0..6)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / 6.;
                    doc.add_atom("C", DrawingPoint::new(30. * a.cos(), 30. * a.sin()))
                })
                .collect();
            for i in 0..6 {
                doc.add_bond(
                    ring[i],
                    ring[(i + 1) % 6],
                    if i % 2 == 0 { 2 } else { 1 },
                    "plain",
                );
            }
            let methyl = doc.add_atom("C", DrawingPoint::new(60., 0.));
            doc.add_bond(ring[0], methyl, 1, "plain");
            app.set_selection(vec![methyl]);
            let _ = app.studio3d_action(Action::OpenLinkedFromSelection);
            let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Build));
            let _ = app.studio3d_action(Action::LookAlong(ViewDirection::C));
            let destination = app.tab.id;
            let original = redraw(&mut app, wide);
            app.tab.studio3d.as_mut().unwrap().camera.zoom = 1.75;

            // The donor and the target occupy the same slot in the retained widget tree.
            let _ = app.studio3d_action(Action::OpenNewTab);
            let donor = app.tab.studio3d.as_mut().unwrap();
            for i in 0_usize..length {
                donor.structure.add_atom(
                    "C",
                    [i as f64 * 1.33, (i % 2) as f64 * 0.77, 0.],
                    i.checked_sub(1),
                );
            }
            donor.structure.add_hydrogens();
            donor.selection = vec![0, 1];
            let _ = app.studio3d_action(Action::CopyGroup);
            let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Build));
            redraw(&mut app, wide);
            let _ = app.update(Message::WindowSize(compact));
            if !app.inspector_open {
                let _ = app.update(Message::ToggleInspector);
            }
            let actual = redraw(&mut app, compact);
            assert!(actual.width < original.width && actual.height < original.height);

            let _ = app.update(Message::Tabs(tabs::Action::Select(destination)));
            assert_eq!(app.tab.id, destination);
            assert_eq!(app.tab.studio3d.as_ref().unwrap().camera.zoom, 1.75);
            // Fit can arrive before the first redraw has reported this tab's size.
            let _ = app.update(Message::Fit);
            let measured = redraw(&mut app, compact);
            let studio = app.tab.studio3d.as_ref().unwrap();
            let (_, plan) = view::group_preview(
                studio,
                app.studio_inspector_width(),
                app.studio_group.as_ref(),
            )
            .expect("visible copied group at the selected methyl");
            assert_eq!(plan.positions.len(), 3 * (length - 1) + 1);
            let viewport =
                view::viewport(studio, app.tab.doc.canvas_theme, app.tab.doc.color_theme);
            let bounds = Rectangle::with_size(actual);
            let projection = viewport
                .projection(&ViewportState::default(), bounds, false)
                .unwrap();
            let clipped = plan
                .positions
                .iter()
                .filter(|&&xyz| !bounds.contains(projection.project_world(xyz).0))
                .count();
            assert_eq!(
                (measured, clipped),
                (actual, 0),
                "wide viewport was {original:?}, donor had {length} carbons"
            );
        }
    }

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
        let projection = vp.projection(&state, bounds, false).unwrap();
        let (point, _, _) = projection.atom_screen(c).unwrap();
        let cursor = Point::new(
            point.x + 1.5 * projection.scene.units_per_angstrom * projection.px_per_unit,
            point.y,
        );
        let snap = |vp: &Viewport<'_>| {
            vp.compute_empty_placement(&state, &projection, cursor, false)
                .snap_anchor
        };
        vp.tool = Tool::Fragment;
        vp.active_fragment = FragmentKind::Methyl;
        assert_eq!(snap(&vp), Some(c));
        let predicted = vp
            .compute_empty_placement(&state, &projection, cursor, false)
            .world;
        let mut placed = studio.structure.clone();
        let root = placed.attach_fragment(Some(c), FragmentKind::Methyl);
        assert_eq!(predicted, placed.atoms[root].xyz);
        let opposite = Point::new(2. * point.x - cursor.x, point.y);
        for (pos, alt) in [(opposite, false), (cursor, true)] {
            let free = vp.compute_empty_placement(&state, &projection, pos, alt);
            assert_eq!(free.snap_anchor, None);
            assert!(projection.project_world(free.world).0.distance(pos) < 0.001);
        }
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
    fn alt_scroll_and_click_place_the_free_preview_even_over_an_atom() {
        use crate::app::studio3d::{Action, handle_studio_local_action};
        use iced::widget::canvas::Program;

        let mut s = Structure::empty();
        let c = s.add_atom("C", [2., 1., -3.], None);
        let mut studio = Studio::new(None, s, None, None, [1; 3]);
        studio.tool = Tool::Fragment;
        studio.active_fragment = FragmentKind::Phenyl;
        studio.select_atom(c);
        let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let mut state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(810., 620.));
        let projection = vp.projection(&state, bounds, false).unwrap();
        let point = projection.atom_screen(c).unwrap().0;
        let cursor = mouse::Cursor::Available(point);
        let alt = iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
            iced::keyboard::Modifiers::ALT,
        ));
        let _ = vp.update(&mut state, &alt, bounds, cursor);
        let scroll = iced::Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0., y: 4. },
        });
        let action = vp.update(&mut state, &scroll, bounds, cursor).unwrap();
        assert!(action.into_inner().0.is_none(), "depth must not zoom");
        let free = vp.compute_empty_placement(&state, &projection, point, true);
        let (projected, z) = projection.project_world(free.world);
        assert!(projected.distance(point) < 0.001);
        assert!((z - 1.).abs() < 0.001);
        let plan = vp.fragment_preview(&state, None).unwrap();
        assert_eq!(plan.atoms.len(), 12, "free phenyl is capped");
        let _ = vp.update(
            &mut state,
            &iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        );
        let click = vp
            .update(
                &mut state,
                &iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                cursor,
            )
            .unwrap()
            .into_inner()
            .0
            .unwrap();
        handle_studio_local_action(&mut studio, Action::Viewport(click));
        assert_eq!(studio.structure.atoms.len(), plan.atoms.len() + 1);
        assert_eq!(studio.structure.bonds.len(), plan.bonds.len());
        for (atom, &(element, xyz)) in studio.structure.atoms[1..].iter().zip(&plan.atoms) {
            assert_eq!(atom.element, element);
            assert_eq!(atom.xyz, add3(free.world, xyz));
        }
        let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        assert_eq!(vp.placement_depth(), 0.);
    }

    #[test]
    fn attached_preview_tracks_hydrogen_replacement_and_ligand_contacts() {
        let mut s = Structure::empty();
        let fe = s.add_atom("Fe", [0.; 3], None);
        let h = s.add_atom("H", [0., 1., 0.], Some(fe));
        let studio = Studio::new(None, s, None, None, [1; 3]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        for (kind, contacts) in [
            (FragmentKind::Methyl, 1),
            (FragmentKind::Cp, 5),
            (FragmentKind::Bipy, 2),
        ] {
            vp.active_fragment = kind;
            let plan = vp.fragment_preview(&state, Some(h)).unwrap();
            assert_eq!(plan.removed, [h]);
            assert_eq!(plan.contacts.len(), contacts);
            let _ = vp.fragment_preview(&state, None).unwrap();
            assert!(Arc::ptr_eq(
                &plan,
                &vp.fragment_preview(&state, Some(h)).unwrap()
            ));
            let mut placed = studio.structure.clone();
            let root = placed.attach_fragment(Some(h), kind);
            assert_eq!(placed.bonds.len(), plan.bonds.len() + contacts);
            for (atom, &(_, xyz)) in placed.atoms[root..].iter().zip(&plan.atoms) {
                assert_eq!(atom.xyz, xyz);
            }
        }
    }

    #[test]
    fn cluster_site_choice_limits_visible_and_clickable_markers_on_pt111() {
        use crate::app::studio3d::{Action, AdsorbateSite, handle_studio_local_action};
        use iced::widget::canvas::Program;
        use reshiki::materials3d::SurfaceSiteKind;

        let mut slab = Structure::preset(Preset::Pt111Slab);
        slab.delete_atoms(&[12, 13]);
        slab.bake_supercell([2, 2, 1]).unwrap();
        assert_eq!(slab.atoms.len(), 48);
        let mut source = Structure::empty();
        source.add_atom("Au", [-1.44, 0., 0.], None);
        source.add_atom("Au", [1.44, 0., 0.], None);
        let mut studio = Studio::new(None, slab.clone(), None, None, [1; 3]);
        studio.paste_cluster(Arc::new(source.copy_surface_cluster(&[]).unwrap()));
        // Look down c to separate a hidden marker from every visible hit area.
        studio.camera.rotation = [1., 0., 0., 0.];
        studio.camera.perspective = 0.;
        studio.camera.zoom = 1.6;
        let bounds = Rectangle::with_size(Size::new(596., 510.));
        let state = ViewportState::default();
        for (kind, count) in [
            (AdsorbateSite::Top, 16),
            (AdsorbateSite::Bridge, 48),
            (AdsorbateSite::Hollow, 32),
        ] {
            handle_studio_local_action(&mut studio, Action::SetClusterSite(kind));
            let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
            let pending = vp.pending_cluster.unwrap();
            assert_eq!(pending.selected_site, None);
            let positions = pending.positions.as_ref().unwrap();
            let center = scale3(add3(positions[0], positions[1]), 0.5);
            assert!(len3(sub3(pending.target.unwrap(), center)) < 1e-8);
            assert_eq!(vp.visible_sites().count(), count);
            let projection = vp.projection(&state, bounds, false).unwrap();
            let click = |xyz| {
                let mut state = ViewportState::default();
                let cursor = mouse::Cursor::Available(projection.project_world(xyz).0);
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
                .and_then(|a| a.into_inner().0)
            };
            let hidden = if kind == AdsorbateSite::Top {
                SurfaceSiteKind::Bridge
            } else {
                SurfaceSiteKind::Top
            };
            let hidden = pending
                .sites
                .iter()
                .find(|site| site.kind == hidden && !site.occupied)
                .unwrap();
            assert!(!matches!(
                click(hidden.position),
                Some(ViewportEvent::ClickAdsorptionSite(_))
            ));
            let (i, site) = vp.visible_sites().find(|(_, site)| !site.occupied).unwrap();
            let pin = site.position;
            let event = click(pin).unwrap();
            assert!(matches!(event, ViewportEvent::ClickAdsorptionSite(index) if index == i));
            handle_studio_local_action(&mut studio, Action::Viewport(event));
            let pinned = studio.pending_cluster.as_ref().unwrap();
            assert_eq!(pinned.selected_site, Some(i));
            assert_eq!(pinned.target, Some(pin));
            assert_eq!(studio.structure, slab);
        }
    }

    #[test]
    fn cluster_marker_pins_the_preview_until_apply_or_cancel() {
        use crate::app::studio3d::{Action, InspectorPage, handle_studio_local_action};
        use iced::widget::canvas::Program;

        let mut source = Structure::empty();
        source.add_atom("C", [-0.55, 0., 0.], None);
        source.add_atom("O", [0.55, 0., 0.], Some(0));
        let cluster = Arc::new(source.copy_surface_cluster(&[]).unwrap());
        let mut slab = Structure::empty();
        slab.add_atom("Pt", [6., 6., 3.], None);
        slab.cell = Lattice::from_parameters(12., 12., 20., 90., 90., 90.);
        let n = slab.atoms.len();
        let mut studio = Studio::new(None, slab.clone(), None, None, [1; 3]);
        studio.show_adsorption_sites = true;
        studio.paste_cluster(cluster.clone());
        assert_eq!(studio.page, InspectorPage::Cell);
        assert!(!studio.is_dirty());
        let (index, event) = {
            let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
            assert!(vp.adsorbate_preview.is_none());
            let pending = vp.pending_cluster.unwrap();
            assert!(Arc::ptr_eq(&pending.sites, &vp.adsorption_sites));
            assert_eq!(pending.positions.as_ref().unwrap().len(), 2);
            let (index, site) = vp
                .adsorption_sites
                .iter()
                .enumerate()
                .find(|(_, s)| !s.occupied)
                .unwrap();
            let mut state = ViewportState::default();
            let bounds = Rectangle::new(Point::new(60., 85.), Size::new(900., 660.));
            let p = vp
                .projection(&state, bounds, false)
                .unwrap()
                .project_world(site.position)
                .0;
            let cursor = mouse::Cursor::Available(Point::new(bounds.x + p.x, bounds.y + p.y));
            let _ = vp.update(
                &mut state,
                &iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                cursor,
            );
            let event = vp
                .update(
                    &mut state,
                    &iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                    bounds,
                    cursor,
                )
                .and_then(|a| a.into_inner().0)
                .unwrap();
            assert!(matches!(event,ViewportEvent::ClickAdsorptionSite(i) if i == index));
            (index, event)
        };
        handle_studio_local_action(&mut studio, Action::Viewport(event));
        for action in [
            Action::SetClusterHeight("3.0".into()),
            Action::SetClusterTilt("15".into()),
            Action::SetClusterAzimuth("90".into()),
        ] {
            handle_studio_local_action(&mut studio, action);
        }
        let pending = studio.pending_cluster.as_ref().unwrap();
        assert_eq!(pending.selected_site, Some(index));
        let pose = pending.positions.clone().unwrap();
        assert!((len3(sub3(pose[0], pose[1])) - 1.10).abs() < 1e-9);
        assert_eq!(studio.structure, slab);
        handle_studio_local_action(&mut studio, Action::ApplyCluster);
        assert!(studio.pending_cluster.is_none());
        assert_eq!(studio.selection, [n, n + 1]);
        assert_eq!(studio.structure.atoms[n].xyz, pose[0]);
        assert_eq!(studio.structure.atoms[n + 1].xyz, pose[1]);
        handle_studio_local_action(&mut studio, Action::Undo);
        studio.paste_cluster(cluster);
        handle_studio_local_action(&mut studio, Action::SetClusterHeight("bad".into()));
        assert!(studio.pending_cluster.as_ref().unwrap().positions.is_err());
        handle_studio_local_action(&mut studio, Action::CancelCluster);
        assert!(studio.pending_cluster.is_none() && studio.can_redo());
        assert_eq!(studio.structure, slab);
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
        let projection = vp.projection(&state, bounds, false).unwrap();
        let (index, site) = vp
            .adsorption_sites
            .iter()
            .enumerate()
            .find(|(_, site)| site.kind == SurfaceSiteKind::Bridge && !site.occupied)
            .unwrap();
        let target = site.position;
        let (p, _) = projection.project_world(target);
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
            show_bond_orders: true,
            style: models3d::Style::BallStick,
            look: models3d::Look::Flat,
            labels: models3d::Labels::None,
            perspective: 0.,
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
    fn orbit_reuses_topology_and_settles_at_the_same_projection() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [2, 1, 1],
        );
        let state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(900., 700.));
        let project = |studio: &Studio, turning| {
            view::viewport(studio, CanvasTheme::Light, ColorTheme::default())
                .projection(&state, bounds, turning)
                .unwrap()
        };
        let start = project(&studio, false);
        studio.camera.rotation = models3d::turn(studio.camera.rotation, 30., -25., false);
        let moving = project(&studio, true);
        assert!(Arc::ptr_eq(&moving.scene, &start.scene));
        let render = |p: &Projection| {
            view::viewport(&studio, CanvasTheme::Light, ColorTheme::default())
                .shaded_pose(&state, &p.scene)
                .unwrap()
                .image
        };
        let held = render(&moving);
        assert_ne!(moving.sites[0], start.sites[0]);
        let settled = project(&studio, false);
        assert!(Arc::ptr_eq(&moving.scene, &settled.scene));
        assert!(held.same(&render(&settled)));
        assert_eq!(&moving.sites[..settled.sites.len()], &settled.sites);
    }

    #[test]
    fn repeated_crystal_restores_full_detail_after_orbit() {
        let studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [4; 3]);
        let vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let mut state = ViewportState::default();
        let scene = vp.ensure_scene(&state, false).unwrap();
        assert!(scene.geometry.sites.len() >= LARGE_SCENE_SITES);
        state.drag = Some(DragMode::Orbit);
        assert_eq!(
            vp.shaded_pose(&state, &scene).unwrap().image.oversample(),
            2.
        );
        state.moved = true;
        assert_eq!(
            vp.shaded_pose(&state, &scene).unwrap().image.oversample(),
            1.
        );
        state.drag = None;
        assert_eq!(
            vp.shaded_pose(&state, &scene).unwrap().image.oversample(),
            2.
        );
    }

    #[tokio::test]
    async fn orbit_release_keeps_the_same_pixels() {
        use iced::advanced::{
            Renderer as _, graphics::geometry::Renderer as _, renderer::Headless,
        };
        let mut renderer = <Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            Some("tiny-skia"),
        )
        .await
        .unwrap();
        let bounds = Rectangle::with_size(Size::new(360., 300.));
        let studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        vp.label_mode = LabelMode::Elements;
        let mut state = ViewportState::default();
        let mut capture = |vp: &Viewport<'_>, state: &ViewportState| {
            renderer.reset(bounds);
            for layer in vp.draw_frame(state, &renderer, &Theme::Light, bounds) {
                renderer.draw_geometry(layer);
            }
            Headless::screenshot(&mut renderer, Size::new(360, 300), 1., iced::Color::WHITE)
        };
        let before = capture(&vp, &state);
        state.drag = Some(DragMode::Orbit);
        state.moved = true;
        vp.camera.rotation = models3d::turn(vp.camera.rotation, 30., -25., false);
        let held = capture(&vp, &state);
        assert!(before != held);
        state.drag = None;
        assert!(held == capture(&vp, &state));
    }

    #[test]
    fn dense_silicon_reserves_original_labels_and_spaces_periodic_copies() {
        let studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [4; 3]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(588., 470.));
        for mode in [LabelMode::Elements, LabelMode::Heteroatoms] {
            vp.label_mode = mode;
            let projection = vp.projection(&state, bounds, false).unwrap();
            let mut atoms: Vec<_> = vp.visible_atoms(&projection).collect();
            atoms.sort_by(|a, b| a.depth.total_cmp(&b.depth));
            let labels: Vec<_> = vp.atom_labels(&atoms, &projection, bounds.size()).collect();
            let mut copies = 0;
            let mut hidden = 0;
            for a in &atoms {
                if projection.label_occluded(a.index, a.center, a.radius, a.depth) {
                    continue;
                }
                let visible = labels.iter().any(|(p, _, _)| *p == a.center);
                if a.index < studio.structure.atoms.len() {
                    assert!(visible);
                } else if visible {
                    copies += 1;
                    for (p, _, _) in &labels {
                        let delta = a.center - *p;
                        assert!(*p == a.center || delta.x.abs() >= 18. || delta.y.abs() >= 15.);
                    }
                } else {
                    hidden += 1;
                }
            }
            assert!(copies > 0 && hidden > 0);
        }
    }

    #[test]
    fn crystal_copy_labels_use_the_source_symbol_and_the_displayed_site() {
        let mut s = Structure::empty();
        s.add_atom("O", [2., 2., 2.], None);
        s.cell = Lattice::from_parameters(6., 6., 6., 90., 90., 90.);
        let studio = Studio::new(None, s, None, None, [2, 1, 1]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(900., 700.));
        for mode in [LabelMode::Elements, LabelMode::Heteroatoms] {
            vp.label_mode = mode;
            let p = vp.projection(&state, bounds, false).unwrap();
            let copy = vp.visible_atoms(&p).find(|a| a.index == 1).unwrap();
            assert_eq!(copy.atom.display_symbol(), "O");
            assert_eq!(copy.center, p.atom_screen(1).unwrap().0);
            assert_ne!(copy.center, p.atom_screen(0).unwrap().0);
            assert!(!p.label_occluded(copy.index, copy.center, copy.radius, copy.depth));
            let mut atoms: Vec<_> = vp.visible_atoms(&p).collect();
            atoms.sort_by(|a, b| a.depth.total_cmp(&b.depth));
            assert!(
                vp.atom_labels(&atoms, &p, bounds.size())
                    .any(|(point, symbol, _)| point == copy.center && symbol == "O")
            );
            assert_eq!(vp.atoms_in_region(&state, bounds, |_| true), [0]);
        }
    }

    #[test]
    fn placement_on_a_crystal_copy_targets_the_original_atom() {
        let mut s = Structure::empty();
        let i = s.add_atom("Pt", [2., 2., 2.], None);
        s.cell = Lattice::from_parameters(6., 6., 6., 90., 90., 90.);
        let studio = Studio::new(None, s, None, None, [2, 1, 1]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(900., 700.));
        for tool in [Tool::Atom, Tool::Fragment, Tool::AddValence] {
            vp.tool = tool;
            let p = vp.projection(&state, bounds, false).unwrap();
            let target = p.atom_screen(1).unwrap().0;
            assert_eq!(vp.pick_atom(&state, target, bounds), Some(i));
            let (site_index, site) = vp.pick_site(&p, target).unwrap();
            assert_eq!(site_index, 1);
            assert_ne!(site.offset, [0.; 3]);
            let xyz = add3(vp.atom_xyz(i).unwrap(), site.offset.map(f64::from));
            assert_eq!(p.project_world(xyz).0, target);
        }
    }

    #[test]
    fn overlay_labels_follow_the_front_ball_through_a_half_turn() {
        let mut s = Structure::empty();
        s.add_atom("N", [0., 0., -1.], None);
        s.add_atom("O", [0., 0., 1.], None);
        let studio = Studio::new(None, s, None, None, [1; 3]);
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        vp.label_mode = LabelMode::Elements;
        let state = ViewportState::default();
        for (rotation, back) in [([1., 0., 0., 0.], 0), ([0., 0., 1., 0.], 1)] {
            vp.camera.rotation = rotation;
            let p = vp
                .projection(&state, Rectangle::with_size(Size::new(900., 700.)), true)
                .unwrap();
            for (index, &(pos, r, z)) in p.sites.iter().enumerate() {
                assert_eq!(p.label_occluded(index, pos, r, z), index == back);
            }
        }
    }

    #[test]
    fn vibration_playback_reuses_the_frame_but_moves_the_pick_targets() {
        let studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(900., 700.));
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let mut vectors = vec![[0.; 3]; studio.structure.atoms.len()];
        vectors[0][0] = 0.4;
        let before = vp.projection(&state, bounds, false).unwrap();
        vp.animating = true;
        vp.mode_displacement = Some((&vectors, 1.));
        let during = vp.projection(&state, bounds, false).unwrap();
        assert!(Arc::ptr_eq(&before.scene, &during.scene));
        assert_ne!(before.sites[0], during.sites[0]);
        assert_eq!(before.sites[1], during.sites[1]);
        let playback = vp.shaded_pose(&state, &during.scene).unwrap();
        assert_eq!(playback.image.oversample(), 1.);
        vp.animating = false;
        let paused = vp.projection(&state, bounds, false).unwrap();
        assert!(!Arc::ptr_eq(&during.scene, &paused.scene));
        assert_eq!(
            vp.shaded_pose(&state, &paused.scene)
                .unwrap()
                .image
                .oversample(),
            2.
        );
        vp.mode_displacement = Some((&vectors, 0.5));
        let quieter = vp.projection(&state, bounds, false).unwrap();
        assert!(!Arc::ptr_eq(&paused.scene, &quieter.scene));
        assert_ne!(paused.sites[0], quieter.sites[0]);
        let mut other = vectors.clone();
        other[0] = [0., 0.4, 0.];
        vp.mode_index = 1;
        vp.mode_displacement = Some((&other, 0.5));
        let switched = vp.projection(&state, bounds, false).unwrap();
        assert!(!Arc::ptr_eq(&quieter.scene, &switched.scene));
        assert_ne!(quieter.sites[0], switched.sites[0]);
    }

    #[test]
    fn zoom_reuses_the_pose_and_scrubbing_repaints_the_latest_periodic_frame() {
        let studio = Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [2, 1, 1],
        );
        let mut vp = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        let state = ViewportState::default();
        let render = |vp: &Viewport<'_>| {
            let scene = vp.ensure_scene(&state, false).unwrap();
            vp.shaded_pose(&state, &scene).unwrap().image
        };
        vp.preview_frame_id = Some(0);
        let first = render(&vp);
        vp.camera.zoom *= 1.2;
        assert!(first.same(&render(&vp)));
        vp.preview_frame_id = Some(1);
        assert!(!first.same(&render(&vp)));
    }

    #[test]
    fn minimum_cone_uses_the_same_pose_for_rendering_contacts_and_picking() {
        use crate::app::studio3d::{
            Action, InspectorPage, TolmanMode, handle_studio_local_action as act,
            tolman::tests::twisted_methyls,
        };
        let mut s = Studio::new(None, twisted_methyls(60.), None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        s.show_tolman_cone = true;
        let state = ViewportState::default();
        let bounds = Rectangle::with_size(Size::new(860., 720.));
        let draw = |studio: &Studio| {
            let vp = view::viewport(studio, CanvasTheme::Light, ColorTheme::default());
            let projection = vp.projection(&state, bounds, false).unwrap();
            let cone = vp.tolman_cone.as_ref().unwrap();
            for contact in cone.contacts {
                let i = contact.atom;
                let site = projection.atom_screen(i).unwrap().0;
                assert_eq!(vp.atom_xyz(i), Some(contact.center));
                assert!(site.distance(projection.project_world(contact.center).0) < 0.01);
            }
            assert!(cone.contacts.iter().any(|c| {
                vp.pick_atom(&state, projection.project_world(c.center).0, bounds) == Some(c.atom)
            }));
            (vp.scene_key(), projection.sites)
        };
        let input = draw(&s);
        act(&mut s, Action::SetTolmanMode(TolmanMode::Minimum));
        let pose = draw(&s);
        assert_ne!(pose.0, input.0);
        assert_ne!(pose.1, input.1);
        act(&mut s, Action::SetTolmanObserved(true));
        assert_ne!(draw(&s).0, pose.0);
        act(&mut s, Action::SetTolmanMode(TolmanMode::Current));
        assert_eq!(draw(&s), input);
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
                .projection(&state, Rectangle::with_size(Size::new(800., 600.)), false)
                .unwrap()
        };
        let a = render(&first);
        let b = render(&second);
        assert_ne!(a.sites, b.sites);
        assert_eq!(render(&first).sites, a.sites);
    }
}
