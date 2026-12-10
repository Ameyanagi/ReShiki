//! Publication-grade interactive 3D viewport for ReShiki 3D Studio:
//! - Multi-ring smooth radial sphere shading + depth fog + crisp silhouette rim
//! - Shaded 3D cylindrical bonds (single / double / triple) + PBC image bonds
//! - Translucent shaded coordination polyhedra (PbI6, TiO6, etc.)
//! - Depth-sorted periodic unit cell wireframe (back edges dimmed, front edges crisp)
//! - Properly centered haloed atom labels + frozen badges + force vector arrows
//! - Viewport-aware `Fit` + optional ReShiki Figure Look (resvg) preview
use super::icons::StudioIcon;
use super::structure::{Lattice, Structure, add3, cross3, dot3, element_info, len3, scale3, sub3};
use iced::mouse;
use iced::widget::canvas::{self, Action as CanvasAction, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, Vector};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use reshiki::models3d;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Atom,
    Bond,
    Fragment,
    Move,
    Measure,
    Erase,
}

impl Tool {
    pub(super) const ALL: [Self; 7] = [
        Self::Select,
        Self::Atom,
        Self::Bond,
        Self::Fragment,
        Self::Move,
        Self::Measure,
        Self::Erase,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Atom => "Add atom",
            Self::Bond => "Bond",
            Self::Fragment => "Fragment",
            Self::Move => "Move",
            Self::Measure => "Measure",
            Self::Erase => "Erase",
        }
    }

    pub(super) fn icon(self) -> StudioIcon {
        match self {
            Self::Select => StudioIcon::Select,
            Self::Atom => StudioIcon::Atom,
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
                "Click atoms to select (Shift+click for distance/angle/dihedral) · Drag background to orbit"
            }
            Self::Atom => "Click an atom to attach a new atom, or click space to place",
            Self::Bond => "Click two atoms to create or cycle bond order (1 → 2 → 3)",
            Self::Fragment => {
                "Click an atom (or H to replace) to attach the active functional group"
            }
            Self::Move => "Drag an atom to reposition it in the view plane",
            Self::Measure => "Click 2 atoms for distance, 3 for angle, 4 for dihedral",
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
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Camera3d {
    /// Unit quaternion `[w, x, y, z]`.
    pub rotation: [f32; 4],
    /// Pixels per Ångström at the reference plane.
    pub scale: f32,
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
            scale: 56.0,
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
            let mut cam = Self::default();
            cam.perspective = 0.0; // Orthographic by default for crystals (zero perspective distortion)
            cam
        } else {
            Self::default()
        }
    }

    /// Oblique crystallographic slab view (~16° above side elevation) showing all terrace
    /// layers, upright adsorbates, hexagonal cell box, and widely separated a / b / c axes.
    pub(super) fn slab_default() -> Self {
        let yaw = (12.0_f32).to_radians() * 0.5;
        let qz = [yaw.cos(), 0.0, 0.0, yaw.sin()];
        let pitch = (-74.0_f32).to_radians() * 0.5;
        let qx = [pitch.cos(), pitch.sin(), 0.0, 0.0];
        Self {
            rotation: normalize_quat(quat_mul(qx, qz)),
            scale: 52.0,
            pan: [0.0, 0.0],
            perspective: 0.0,
        }
    }

    pub(super) fn is_ortho(&self) -> bool {
        self.perspective < 0.01
    }

    /// Fit the structure (including periodic cell & supercell repeats) generously to the
    /// usable viewport area, framing occupied slab layers prominently without wasting space on empty vacuum.
    pub(super) fn fit(&mut self, structure: &Structure, repeat: [u8; 3], viewport: Size) {
        self.pan = [0.0, 0.0];
        let center = fit_center(structure, None, repeat);
        let mut max_rx = 1.4_f64;
        let mut max_ry = 1.4_f64;
        for atom in &structure.atoms {
            let rel = self.rotate_vec(sub3(atom.xyz, center));
            let (_, _, vdw) = element_info(&atom.element);
            let pad = f64::from(vdw) * 0.55;
            max_rx = max_rx.max(rel[0].abs() + pad);
            max_ry = max_ry.max(rel[1].abs() + pad);
        }
        if let Some(cell) = &structure.cell {
            let scaled = cell.scaled(repeat);
            // For slabs with tall vacuum, fit around the occupied slab + adsorbate + lower vacuum
            // so the catalytic surface & adsorbate fill ~45% of the viewport cleanly.
            let corner_weight = if structure.is_slab() { 0.58 } else { 1.0 };
            for corner in scaled.corners() {
                let rel = self.rotate_vec(sub3(corner, center));
                max_rx = max_rx.max(rel[0].abs() * corner_weight + 0.45);
                max_ry = max_ry.max(rel[1].abs() * corner_weight + 0.45);
            }
        }
        let avail_w = (viewport.width - 84.0).max(240.0);
        let avail_h = (viewport.height - 116.0).max(220.0);
        let fill = if structure.is_slab() { 0.48 } else { 0.42 };
        let sx = (avail_w * fill) / (max_rx as f32).max(0.5);
        let sy = (avail_h * fill) / (max_ry as f32).max(0.5);
        self.scale = sx.min(sy).clamp(12.0, 150.0);
    }

    pub(super) fn look_along_direction(&mut self, dir: [f64; 3]) {
        let l = len3(dir);
        if l < 1e-8 {
            return;
        }
        let target = scale3(dir, 1.0 / l);
        let z = [0.0, 0.0, 1.0];
        let dot = (target[0] * z[0] + target[1] * z[1] + target[2] * z[2]).clamp(-1.0, 1.0);
        let q = if dot > 0.9999 {
            [1.0_f32, 0.0, 0.0, 0.0]
        } else if dot < -0.9999 {
            [0.0_f32, 0.0, 1.0, 0.0]
        } else {
            let axis = [
                target[1] * z[2] - target[2] * z[1],
                target[2] * z[0] - target[0] * z[2],
                target[0] * z[1] - target[1] * z[0],
            ];
            let al = len3(axis);
            let half = dot.acos() * 0.5;
            let s = half.sin() / al.max(1e-9);
            [
                half.cos() as f32,
                (axis[0] * s) as f32,
                (axis[1] * s) as f32,
                (axis[2] * s) as f32,
            ]
        };
        self.rotation = normalize_quat(q);
        self.pan = [0.0, 0.0];
    }

    pub(super) fn rotate_vec(&self, v: [f64; 3]) -> [f64; 3] {
        let [w, x, y, z] = self.rotation.map(f64::from);
        let [vx, vy, vz] = v;
        let tx = 2.0 * (y * vz - z * vy);
        let ty = 2.0 * (z * vx - x * vz);
        let tz = 2.0 * (x * vy - y * vx);
        [
            vx + w * tx + (y * tz - z * ty),
            vy + w * ty + (z * tx - x * tz),
            vz + w * tz + (x * ty - y * tx),
        ]
    }

    pub(super) fn unrotate_vec(&self, v: [f64; 3]) -> [f64; 3] {
        let [w, x, y, z] = self.rotation.map(f64::from);
        let inv = [w, -x, -y, -z];
        let [vx, vy, vz] = v;
        let tx = 2.0 * (inv[2] * vz - inv[3] * vy);
        let ty = 2.0 * (inv[3] * vx - inv[1] * vz);
        let tz = 2.0 * (inv[1] * vy - inv[2] * vx);
        [
            vx + inv[0] * tx + (inv[2] * tz - inv[3] * ty),
            vy + inv[0] * ty + (inv[3] * tx - inv[1] * tz),
            vz + inv[0] * tz + (inv[1] * ty - inv[2] * tx),
        ]
    }

    pub(super) fn project(
        &self,
        world: [f64; 3],
        center: [f64; 3],
        bounds: Rectangle,
    ) -> ([f32; 3], f32) {
        let rel = sub3(world, center);
        let rot = self.rotate_vec(rel);
        let persp_dist = 28.0_f64;
        let depth_factor = if self.perspective > 0.001 {
            let denom = (persp_dist - rot[2] * f64::from(self.perspective) * 1.35).max(5.0);
            (persp_dist / denom) as f32
        } else {
            1.0
        };
        let eff_scale = self.scale * depth_factor;
        let sx = bounds.width * 0.5 + self.pan[0] + (rot[0] as f32) * eff_scale;
        let sy = bounds.height * 0.5 + self.pan[1] - (rot[1] as f32) * eff_scale;
        ([sx, sy, rot[2] as f32], depth_factor)
    }
}

fn fit_center(structure: &Structure, cell_override: Option<Lattice>, repeat: [u8; 3]) -> [f64; 3] {
    let active_cell = cell_override.or(structure.cell);
    if let Some(cell) = active_cell {
        let cell_c = cell.scaled(repeat).center();
        if structure.is_slab() && !structure.atoms.is_empty() {
            // Center prominently on the occupied slab & adsorbate so empty top vacuum doesn't shrink the terrace.
            let com = structure.center_of_mass();
            return [cell_c[0], cell_c[1], com[2] * 0.80 + cell_c[2] * 0.20];
        }
        return cell_c;
    }
    structure.center_of_mass()
}

fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n > 1e-6 && n.is_finite() {
        [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

#[derive(Debug, Clone)]
pub enum ViewportEvent {
    Orbit(f32, f32, bool),
    Pan(f32, f32),
    Zoom(f32),
    ClickAtom { index: usize, shift: bool },
    ClickEmpty { world: [f64; 3] },
    BeginAtomDrag { index: usize },
    DragAtom { index: usize, delta_world: [f64; 3] },
    EndAtomDrag,
    HoverAtom(Option<usize>),
}

#[derive(Debug, Default)]
pub(super) struct ViewportState {
    drag: Option<DragMode>,
    last_pos: Option<Point>,
    press_pos: Option<Point>,
    moved: bool,
    modifiers: iced::keyboard::Modifiers,
}

#[derive(Debug, Clone, Copy)]
enum DragMode {
    Orbit,
    Pan,
    MoveAtom(usize),
}

pub(super) struct Viewport<'a> {
    pub structure: &'a Structure,
    /// Optional read-only trajectory frame coordinate preview (used while scrubbing Compute frames).
    pub preview_coords: Option<&'a [[f64; 3]]>,
    /// Optional read-only trajectory frame cell preview.
    pub preview_cell: Option<Lattice>,
    pub camera: Camera3d,
    pub selection: &'a [usize],
    pub hover: Option<usize>,
    pub bond_anchor: Option<usize>,
    pub tool: Tool,
    pub render_style: RenderStyle,
    pub label_mode: LabelMode,
    pub repeat: [u8; 3],
    pub copy_opacity: f32,
    pub show_cell: bool,
    pub show_hydrogens: bool,
    pub show_polyhedra: bool,
    pub force_vectors: Option<&'a [[f64; 3]]>,
    pub figure_preview: Option<&'a crate::canvas::ModelImage>,
    pub canvas_theme: CanvasTheme,
    pub color_theme: ColorTheme,
}

impl Viewport<'_> {
    fn atom_xyz(&self, idx: usize) -> Option<[f64; 3]> {
        if let Some(coords) = self.preview_coords
            && let Some(&xyz) = coords.get(idx)
        {
            return Some(xyz);
        }
        self.structure.atoms.get(idx).map(|a| a.xyz)
    }

    fn active_cell(&self) -> Option<Lattice> {
        self.preview_cell.or(self.structure.cell)
    }

    fn pick_atom(&self, cursor: Point, bounds: Rectangle) -> Option<usize> {
        let center = fit_center(self.structure, self.preview_cell, self.repeat);
        let mut best: Option<(usize, f32)> = None;
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !self.show_hydrogens && atom.element == "H" {
                continue;
            }
            let xyz = self.atom_xyz(i).unwrap_or(atom.xyz);
            let (p, df) = self.camera.project(xyz, center, bounds);
            let r = self.atom_screen_radius(&atom.element, df).max(11.0);
            let dx = cursor.x - p[0];
            let dy = cursor.y - p[1];
            if dx * dx + dy * dy <= r * r {
                let closer = best.is_none_or(|(_, z)| p[2] > z);
                if closer {
                    best = Some((i, p[2]));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    /// High-contrast VESTA/Jmol-inspired 3D palette where every key organic & inorganic
    /// element is immediately distinguishable (distinct N blue, Cs cyan-teal, I plum-magenta).
    fn atom_rgb(&self, symbol: &str) -> [u8; 3] {
        let dark = self.canvas_theme.is_dark();
        if self.color_theme.is_publication() {
            match symbol {
                "C" => return if dark { [122, 130, 142] } else { [80, 88, 100] },
                "H" => {
                    return if dark {
                        [224, 232, 240]
                    } else {
                        [238, 242, 248]
                    };
                }
                "N" => return [52, 116, 224],
                "O" => return [222, 54, 54],
                "S" => return [218, 174, 42],
                "P" => return [232, 126, 36],
                "F" => return [92, 198, 126],
                "Cl" => return [48, 176, 84],
                "Br" => return [166, 48, 48],
                "I" => return [156, 54, 168],
                "Cs" => return [34, 158, 168],
                "Pb" => return [92, 106, 124],
                "Pt" => return [118, 138, 162],
                "Ti" => return [96, 150, 186],
                "Na" => return [122, 92, 214],
                "Fe" => return [208, 104, 46],
                "Si" => return [204, 162, 118],
                _ => {}
            }
        }
        let theme_3d = if self.color_theme.is_publication() {
            ColorTheme::Vesta
        } else {
            self.color_theme
        };
        theme_3d.element_color(symbol, self.canvas_theme)
    }

    fn atom_world_radius(&self, symbol: &str) -> f64 {
        let (_, cov, vdw) = element_info(symbol);
        let is_slab_metal =
            self.structure.is_slab() && matches!(symbol, "Pt" | "Au" | "Ag" | "Cu" | "Pd" | "Ni");
        let r_ang = match self.render_style {
            RenderStyle::BallAndStick => {
                if is_slab_metal {
                    (cov * 0.46).clamp(0.36, 0.70)
                } else {
                    (cov * 0.44).clamp(0.22, 0.78)
                }
            }
            RenderStyle::Stick => 0.145,
            RenderStyle::SpaceFilling => vdw * 0.78,
            RenderStyle::Wireframe => 0.09,
        };
        f64::from(r_ang)
    }

    fn atom_screen_radius(&self, symbol: &str, depth_factor: f32) -> f32 {
        (self.atom_world_radius(symbol) as f32 * self.camera.scale * depth_factor).clamp(3.0, 96.0)
    }

    fn screen_to_world_plane(&self, cursor: Point, bounds: Rectangle) -> [f64; 3] {
        let center = fit_center(self.structure, self.preview_cell, self.repeat);
        let inv = 1.0 / self.camera.scale.max(1.0);
        let rx = f64::from((cursor.x - bounds.width * 0.5 - self.camera.pan[0]) * inv);
        let ry = f64::from(-(cursor.y - bounds.height * 0.5 - self.camera.pan[1]) * inv);
        add3(center, self.camera.unrotate_vec([rx, ry, 0.0]))
    }

    fn screen_delta_to_world(&self, dx: f32, dy: f32) -> [f64; 3] {
        let inv = 1.0 / self.camera.scale.max(1.0);
        self.camera
            .unrotate_vec([f64::from(dx * inv), f64::from(-dy * inv), 0.0])
    }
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
            state.modifiers = *m;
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
            mouse::Event::ButtonPressed(mouse::Button::Right | mouse::Button::Middle) => {
                let pos = cursor.position_in(bounds)?;
                state.drag = Some(DragMode::Pan);
                state.last_pos = Some(pos);
                state.press_pos = Some(pos);
                state.moved = false;
                Some(CanvasAction::capture())
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let pos = cursor.position_in(bounds)?;
                state.last_pos = Some(pos);
                state.press_pos = Some(pos);
                state.moved = false;
                if state.modifiers.shift() && self.pick_atom(pos, bounds).is_none() {
                    state.drag = Some(DragMode::Pan);
                    return Some(CanvasAction::capture());
                }
                if self.tool == Tool::Move
                    && let Some(idx) = self.pick_atom(pos, bounds)
                {
                    state.drag = Some(DragMode::MoveAtom(idx));
                    return Some(
                        CanvasAction::publish(ViewportEvent::BeginAtomDrag { index: idx })
                            .and_capture(),
                    );
                }
                state.drag = Some(DragMode::Orbit);
                Some(CanvasAction::capture())
            }
            mouse::Event::CursorMoved { .. } => {
                let Some(pos) = cursor.position_in(bounds) else {
                    if self.hover.is_some() && state.drag.is_none() {
                        return Some(CanvasAction::publish(ViewportEvent::HoverAtom(None)));
                    }
                    return None;
                };
                if let (Some(mode), Some(last)) = (state.drag, state.last_pos) {
                    let dx = pos.x - last.x;
                    let dy = pos.y - last.y;
                    let moved_enough = state.press_pos.is_some_and(|p| p.distance(pos) >= 3.5);
                    if moved_enough {
                        state.moved = true;
                    }
                    state.last_pos = Some(pos);
                    if !state.moved {
                        return Some(CanvasAction::capture());
                    }
                    return match mode {
                        DragMode::Orbit => Some(
                            CanvasAction::publish(ViewportEvent::Orbit(
                                dx,
                                dy,
                                state.modifiers.alt(),
                            ))
                            .and_capture(),
                        ),
                        DragMode::Pan => {
                            Some(CanvasAction::publish(ViewportEvent::Pan(dx, dy)).and_capture())
                        }
                        DragMode::MoveAtom(index) => {
                            let delta_world = self.screen_delta_to_world(dx, dy);
                            Some(
                                CanvasAction::publish(ViewportEvent::DragAtom {
                                    index,
                                    delta_world,
                                })
                                .and_capture(),
                            )
                        }
                    };
                }
                let picked = self.pick_atom(pos, bounds);
                if picked != self.hover {
                    return Some(CanvasAction::publish(ViewportEvent::HoverAtom(picked)));
                }
                None
            }
            mouse::Event::ButtonReleased(
                mouse::Button::Left | mouse::Button::Right | mouse::Button::Middle,
            ) => {
                let drag = state.drag.take();
                let was_moved = state.moved;
                state.last_pos = None;
                state.press_pos = None;
                state.moved = false;
                if let Some(DragMode::MoveAtom(_)) = drag {
                    return Some(CanvasAction::publish(ViewportEvent::EndAtomDrag).and_capture());
                }
                if !was_moved && let Some(pos) = cursor.position_in(bounds) {
                    if let Some(index) = self.pick_atom(pos, bounds) {
                        return Some(
                            CanvasAction::publish(ViewportEvent::ClickAtom {
                                index,
                                shift: state.modifiers.shift(),
                            })
                            .and_capture(),
                        );
                    }
                    let world = self.screen_to_world_plane(pos, bounds);
                    return Some(
                        CanvasAction::publish(ViewportEvent::ClickEmpty { world }).and_capture(),
                    );
                }
                drag.map(|_| CanvasAction::capture())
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
        match state.drag {
            Some(DragMode::Orbit | DragMode::Pan | DragMode::MoveAtom(_)) => {
                mouse::Interaction::Grabbing
            }
            None => {
                if self.hover.is_some() {
                    match self.tool {
                        Tool::Move => mouse::Interaction::Grab,
                        _ => mouse::Interaction::Pointer,
                    }
                } else {
                    match self.tool {
                        Tool::Atom | Tool::Fragment => mouse::Interaction::Crosshair,
                        _ => mouse::Interaction::Grab,
                    }
                }
            }
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let bg_rgb = self.canvas_theme.background();
        let bg = Color::from_rgb8(bg_rgb[0], bg_rgb[1], bg_rgb[2]);
        let dark = self.canvas_theme.is_dark();
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);
        draw_backdrop_dots(&mut frame, bounds.size(), dark);

        // Optional ReShiki Figure Look (resvg publication tile preview)
        if let Some(image) = self.figure_preview {
            let pad = 42.0_f32;
            let avail_w = (bounds.width - 2.0 * pad).max(40.0);
            let avail_h = (bounds.height - 2.0 * pad).max(40.0);
            let scale = (avail_w.min(avail_h) / 210.0).clamp(0.45, 3.2);
            let origin = Point::new(
                bounds.width * 0.5 - 95.0 * scale,
                bounds.height * 0.5 - 95.0 * scale,
            );
            image.draw(&mut frame, origin, scale, self.canvas_theme);
            draw_axes_triad(
                &mut frame,
                &self.camera,
                bounds.size(),
                dark,
                self.structure.cell,
            );
            return vec![frame.into_geometry()];
        }

        let active_cell = self.active_cell();
        let center = fit_center(self.structure, self.preview_cell, self.repeat);

        // Depth-sorted scene list: cell edges, polyhedron faces, shaded cylinders, and spheres.
        enum DrawItem {
            CellEdge {
                z: f32,
                p1: Point,
                p2: Point,
                color: Color,
                width: f32,
                dashed: bool,
                label: Option<(&'static str, Color)>,
            },
            PolyFace {
                z: f32,
                pts: [Point; 3],
                fill: Color,
                edge: Color,
            },
            Bond {
                z: f32,
                p1: Point,
                p2: Point,
                c1: Color,
                c2: Color,
                width: f32,
                order: u8,
                alpha: f32,
                pbc_half: bool,
            },
            Atom {
                pos: [f32; 3],
                radius: f32,
                color: Color,
                symbol: String,
                index: Option<usize>,
                selected: bool,
                hovered: bool,
                anchor: bool,
                frozen: bool,
                alpha: f32,
            },
        }

        let mut items: Vec<DrawItem> =
            Vec::with_capacity(self.structure.atoms.len() * 3 + self.structure.bonds.len() + 32);
        let projected: Vec<([f32; 3], f32)> = self
            .structure
            .atoms
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let xyz = self.atom_xyz(i).unwrap_or(a.xyz);
                self.camera.project(xyz, center, bounds)
            })
            .collect();

        // Depth range for subtle atmospheric depth cueing
        let mut z_min = f32::INFINITY;
        let mut z_max = f32::NEG_INFINITY;
        for (p, _) in &projected {
            z_min = z_min.min(p[2]);
            z_max = z_max.max(p[2]);
        }
        if !z_min.is_finite() {
            z_min = 0.0;
            z_max = 0.0;
        }
        let z_span = (z_max - z_min).max(3.5);
        let depth_fog = |z: f32| -> f32 {
            // Subtle atmospheric depth cueing (front crisp, far-back gently receded)
            let norm = ((z_max - z) / z_span).clamp(0.0, 1.0);
            norm * 0.26
        };

        // 1. Unit cell wireframe edges (depth-sorted with atoms and polyhedra)
        if self.show_cell
            && let Some(cell) = &active_cell
        {
            let mut push_cell = |lat: &Lattice, outer_supercell: bool| {
                let corners = lat.corners();
                let proj_c: [([f32; 3], f32); 8] =
                    corners.map(|c| self.camera.project(c, center, bounds));
                let z_mid_cell: f32 = proj_c.iter().map(|(p, _)| p[2]).sum::<f32>() / 8.0;
                let neutral = if dark {
                    Color::from_rgba(0.68, 0.76, 0.85, if outer_supercell { 0.30 } else { 0.56 })
                } else {
                    Color::from_rgba(0.24, 0.30, 0.38, if outer_supercell { 0.26 } else { 0.52 })
                };
                let edges: [(usize, usize, Option<(&'static str, Color)>); 12] = [
                    (0, 1, Some(("a", Color::from_rgb8(212, 72, 72)))),
                    (0, 2, Some(("b", Color::from_rgb8(46, 158, 96)))),
                    (0, 4, Some(("c", Color::from_rgb8(58, 120, 218)))),
                    (1, 3, None),
                    (1, 5, None),
                    (2, 3, None),
                    (2, 6, None),
                    (3, 7, None),
                    (4, 5, None),
                    (4, 6, None),
                    (5, 7, None),
                    (6, 7, None),
                ];
                for (i, j, axis) in edges {
                    let (Some(&c1), Some(&c2)) = (corners.get(i), corners.get(j)) else {
                        continue;
                    };
                    let (Some(&(ep1, _)), Some(&(ep2, _))) = (proj_c.get(i), proj_c.get(j)) else {
                        continue;
                    };
                    let edge_z = (ep1[2] + ep2[2]) * 0.5;
                    let is_back = edge_z < z_mid_cell - 0.05;
                    let (color, width, axis_label) = match axis {
                        Some((lbl, c)) if !outer_supercell => (c, 1.9, Some((lbl, c))),
                        _ => (
                            if is_back {
                                with_alpha(neutral, 0.58)
                            } else {
                                neutral
                            },
                            if outer_supercell { 1.0 } else { 1.25 },
                            None,
                        ),
                    };
                    // Subdivide cell edges into depth-sorted segments and clip segments
                    // inside the 3D sphere of any atom sitting on that edge.
                    let segs: usize = if outer_supercell { 4 } else { 12 };
                    let mid_seg = segs / 2;
                    for s in 0..segs {
                        let t0 = s as f64 / segs as f64;
                        let t1 = (s + 1) as f64 / segs as f64;
                        let w0 = add3(c1, scale3(sub3(c2, c1), t0));
                        let w1 = add3(c1, scale3(sub3(c2, c1), t1));
                        let wmid = scale3(add3(w0, w1), 0.5);
                        let inside_atom = !outer_supercell
                            && self.structure.atoms.iter().enumerate().any(|(ai, atom)| {
                                let xyz = self.atom_xyz(ai).unwrap_or(atom.xyz);
                                let r = self.atom_world_radius(&atom.element) * 1.04;
                                len3(sub3(wmid, xyz)) < r
                            });
                        if inside_atom {
                            continue;
                        }
                        let (sp1, _) = self.camera.project(w0, center, bounds);
                        let (sp2, _) = self.camera.project(w1, center, bounds);
                        let z = (sp1[2] + sp2[2]) * 0.5 - 0.18;
                        items.push(DrawItem::CellEdge {
                            z,
                            p1: Point::new(sp1[0], sp1[1]),
                            p2: Point::new(sp2[0], sp2[1]),
                            color,
                            width,
                            dashed: is_back && axis_label.is_none(),
                            label: (s == mid_seg).then_some(axis_label).flatten(),
                        });
                    }
                }
            };
            push_cell(cell, false);
            if self.repeat != [1, 1, 1] {
                let supercell = cell.scaled(self.repeat);
                push_cell(&supercell, true);
            }
        }

        // 2. Translucent coordination polyhedra (home cell and ghost supercell repeats).
        if self.show_polyhedra
            && let Some(cell) = &active_cell
        {
            let polys = self.structure.coordination_polyhedra();
            let light_dir = normalize3([-0.45, 0.55, 0.70]);
            let r = self.repeat.map(|v| v.clamp(1, 5));
            let total_cells = usize::from(r[0]) * usize::from(r[1]) * usize::from(r[2]);
            let ghost_poly_alpha = self.copy_opacity.clamp(0.14, 0.78) * 0.54;
            for ix in 0..r[0] {
                for iy in 0..r[1] {
                    for iz in 0..r[2] {
                        let is_home = ix == 0 && iy == 0 && iz == 0;
                        if !is_home && total_cells > 36 {
                            continue;
                        }
                        let shift = if is_home {
                            [0.0, 0.0, 0.0]
                        } else {
                            cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)])
                        };
                        for poly in &polys {
                            let rgb = self.atom_rgb(&poly.center_element);
                            // Give polyhedra a crisp cool slate-teal mineral tint with strong directional Lambert contrast
                            // Directional Lambert shading separates adjacent octahedron facets.
                            let raw_c = blend_color(
                                Color::from_rgb8(rgb[0], rgb[1], rgb[2]),
                                Color::from_rgb8(74, 128, 152),
                                0.38,
                            );
                            let base_c = if is_home {
                                raw_c
                            } else {
                                desaturate(raw_c, 0.35)
                            };
                            for &[v0, v1, v2] in &poly.faces {
                                let w0 = add3(v0, shift);
                                let w1 = add3(v1, shift);
                                let w2 = add3(v2, shift);
                                let r0 = self.camera.rotate_vec(sub3(w0, center));
                                let r1 = self.camera.rotate_vec(sub3(w1, center));
                                let r2 = self.camera.rotate_vec(sub3(w2, center));
                                let n = normalize3(cross3(sub3(r1, r0), sub3(r2, r0)));
                                let shade = (dot3(n, light_dir).abs() * 0.76 + 0.22) as f32;
                                let (p0, _) = self.camera.project(w0, center, bounds);
                                let (p1, _) = self.camera.project(w1, center, bounds);
                                let (p2, _) = self.camera.project(w2, center, bounds);
                                let z = (p0[2] + p1[2] + p2[2]) / 3.0;
                                let face_a = if is_home {
                                    if dark { 0.34 } else { 0.28 }
                                } else {
                                    ghost_poly_alpha
                                };
                                let fill = Color {
                                    r: (base_c.r * shade + 0.05).clamp(0.0, 1.0),
                                    g: (base_c.g * shade + 0.07).clamp(0.0, 1.0),
                                    b: (base_c.b * shade + 0.10).clamp(0.0, 1.0),
                                    a: face_a,
                                };
                                let edge = with_alpha(
                                    darken(base_c, 0.36),
                                    if is_home {
                                        0.72
                                    } else {
                                        ghost_poly_alpha * 1.55
                                    },
                                );
                                items.push(DrawItem::PolyFace {
                                    z,
                                    pts: [
                                        Point::new(p0[0], p0[1]),
                                        Point::new(p1[0], p1[1]),
                                        Point::new(p2[0], p2[1]),
                                    ],
                                    fill,
                                    edge,
                                });
                            }
                        }
                    }
                }
            }
        }

        // 3. Primary atoms
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !self.show_hydrogens && atom.element == "H" {
                continue;
            }
            let Some(&(pos, df)) = projected.get(i) else {
                continue;
            };
            let radius = self.atom_screen_radius(&atom.element, df);
            let rgb = self.atom_rgb(&atom.element);
            let raw_color = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
            let color = blend_color(raw_color, bg, depth_fog(pos[2]));
            items.push(DrawItem::Atom {
                pos,
                radius,
                color,
                symbol: atom.element.clone(),
                index: Some(i),
                selected: self.selection.contains(&i),
                hovered: self.hover == Some(i),
                anchor: self.bond_anchor == Some(i),
                frozen: atom.frozen,
                alpha: 1.0,
            });
        }

        // 4. Primary bonds (split into 3D surface-trimmed halves so struts never protrude over foreground spheres)
        if self.render_style != RenderStyle::SpaceFilling {
            let base_w = match self.render_style {
                RenderStyle::BallAndStick => 0.115,
                RenderStyle::Stick => 0.165,
                RenderStyle::Wireframe => 0.048,
                RenderStyle::SpaceFilling => 0.0,
            };
            for bond in &self.structure.bonds {
                let (Some(a), Some(b)) = (
                    self.structure.atoms.get(bond.a),
                    self.structure.atoms.get(bond.b),
                ) else {
                    continue;
                };
                if !self.show_hydrogens && (a.element == "H" || b.element == "H") {
                    continue;
                }
                let xyz_a = self.atom_xyz(bond.a).unwrap_or(a.xyz);
                let xyz_b = self.atom_xyz(bond.b).unwrap_or(b.xyz);
                let d_vec = sub3(xyz_b, xyz_a);
                let d_len = len3(d_vec);
                if d_len < 1e-4 || (active_cell.is_some() && d_len > 4.2) {
                    continue;
                }
                let u3 = scale3(d_vec, 1.0 / d_len);
                let ra_w = self.atom_world_radius(&a.element) * 0.86;
                let rb_w = self.atom_world_radius(&b.element) * 0.86;
                if d_len <= ra_w + rb_w {
                    continue;
                }
                let surf_a = add3(xyz_a, scale3(u3, ra_w));
                let surf_b = sub3(xyz_b, scale3(u3, rb_w));
                let mid_3d = scale3(add3(surf_a, surf_b), 0.5);
                let (pa, dfa) = self.camera.project(surf_a, center, bounds);
                let (pm, dfm) = self.camera.project(mid_3d, center, bounds);
                let (pb, dfb) = self.camera.project(surf_b, center, bounds);

                let rgb1 = self.atom_rgb(&a.element);
                let rgb2 = self.atom_rgb(&b.element);
                let is_metal_strut = self.structure.is_slab()
                    && a.element == b.element
                    && matches!(a.element.as_str(), "Pt" | "Au" | "Ag" | "Cu" | "Pd" | "Ni");
                let w_mult = if is_metal_strut { 0.48 } else { 1.0 };
                let alpha = if is_metal_strut { 0.68 } else { 1.0 };

                let z1 = (pa[2] + pm[2]) * 0.5;
                let c1 = blend_color(
                    Color::from_rgb8(rgb1[0], rgb1[1], rgb1[2]),
                    bg,
                    depth_fog(z1),
                );
                let w1 = (base_w * w_mult * self.camera.scale * (dfa + dfm) * 0.5).clamp(1.4, 18.0);
                items.push(DrawItem::Bond {
                    z: z1,
                    p1: Point::new(pa[0], pa[1]),
                    p2: Point::new(pm[0], pm[1]),
                    c1,
                    c2: c1,
                    width: w1,
                    order: bond.order,
                    alpha,
                    pbc_half: false,
                });

                let z2 = (pm[2] + pb[2]) * 0.5;
                let c2 = blend_color(
                    Color::from_rgb8(rgb2[0], rgb2[1], rgb2[2]),
                    bg,
                    depth_fog(z2),
                );
                let w2 = (base_w * w_mult * self.camera.scale * (dfm + dfb) * 0.5).clamp(1.4, 18.0);
                items.push(DrawItem::Bond {
                    z: z2,
                    p1: Point::new(pm[0], pm[1]),
                    p2: Point::new(pb[0], pb[1]),
                    c1: c2,
                    c2,
                    width: w2,
                    order: bond.order,
                    alpha,
                    pbc_half: false,
                });
            }

            // Shortened PBC-crossing stubs (suppressed when coordination polyhedra already show periodic cages)
            if active_cell.is_some() && !(self.show_polyhedra && self.structure.has_polyhedra()) {
                let is_slab = self.structure.is_slab();
                for pb in self.structure.periodic_image_bonds() {
                    if !self.show_hydrogens && (pb.el1 == "H" || pb.el2 == "H") {
                        continue;
                    }
                    // Suppress dense M-M periodic fringe stubs on metallic slabs.
                    if is_slab
                        && pb.el1 == pb.el2
                        && matches!(pb.el1.as_str(), "Pt" | "Au" | "Cu" | "Pd" | "Ag" | "Ni")
                    {
                        continue;
                    }
                    let stub_end = add3(pb.p1, scale3(sub3(pb.p2, pb.p1), 0.36));
                    let (p1, df1) = self.camera.project(pb.p1, center, bounds);
                    let (p2, df2) = self.camera.project(stub_end, center, bounds);
                    let z = (p1[2] + p2[2]) * 0.5 - 0.02;
                    let rgb1 = self.atom_rgb(&pb.el1);
                    let rgb2 = self.atom_rgb(&pb.el2);
                    let width =
                        (base_w * 0.72 * self.camera.scale * (df1 + df2) * 0.5).clamp(1.2, 11.0);
                    items.push(DrawItem::Bond {
                        z,
                        p1: Point::new(p1[0], p1[1]),
                        p2: Point::new(p2[0], p2[1]),
                        c1: Color::from_rgb8(rgb1[0], rgb1[1], rgb1[2]),
                        c2: Color::from_rgb8(rgb2[0], rgb2[1], rgb2[2]),
                        width,
                        order: 1,
                        alpha: 0.48,
                        pbc_half: true,
                    });
                }
            }
        }

        // 5. Ghosted supercell repeat copies (desaturated, clean translucent spheres)
        if let Some(cell) = &active_cell
            && self.repeat != [1, 1, 1]
        {
            let r = self.repeat.map(|v| v.clamp(1, 5));
            let total_ghosts = self
                .structure
                .atoms
                .len()
                .saturating_mul(usize::from(r[0]) * usize::from(r[1]) * usize::from(r[2]));
            let draw_ghost_bonds =
                total_ghosts <= 400 && self.render_style != RenderStyle::SpaceFilling;
            let alpha = self.copy_opacity.clamp(0.14, 0.78);
            for ix in 0..r[0] {
                for iy in 0..r[1] {
                    for iz in 0..r[2] {
                        if ix == 0 && iy == 0 && iz == 0 {
                            continue;
                        }
                        let shift = cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                        let mut shifted_proj: Vec<([f32; 3], f32)> =
                            Vec::with_capacity(self.structure.atoms.len());
                        for (i, atom) in self.structure.atoms.iter().enumerate() {
                            let xyz = self.atom_xyz(i).unwrap_or(atom.xyz);
                            let p = self.camera.project(add3(xyz, shift), center, bounds);
                            shifted_proj.push(p);
                            if !self.show_hydrogens && atom.element == "H" {
                                continue;
                            }
                            let rgb = self.atom_rgb(&atom.element);
                            // Desaturate ghost copies toward background so the primary cell stands out.
                            let ghost_c = blend_color(
                                desaturate(Color::from_rgb8(rgb[0], rgb[1], rgb[2]), 0.38),
                                bg,
                                0.18,
                            );
                            let radius = self.atom_screen_radius(&atom.element, p.1) * 0.88;
                            items.push(DrawItem::Atom {
                                pos: p.0,
                                radius,
                                color: ghost_c,
                                symbol: atom.element.clone(),
                                index: None,
                                selected: false,
                                hovered: false,
                                anchor: false,
                                frozen: false,
                                alpha,
                            });
                        }
                        if draw_ghost_bonds {
                            for bond in &self.structure.bonds {
                                let (Some(a), Some(b)) = (
                                    self.structure.atoms.get(bond.a),
                                    self.structure.atoms.get(bond.b),
                                ) else {
                                    continue;
                                };
                                if len3(sub3(b.xyz, a.xyz)) > 4.2 {
                                    continue;
                                }
                                let (Some(&(p1, df1)), Some(&(p2, df2))) =
                                    (shifted_proj.get(bond.a), shifted_proj.get(bond.b))
                                else {
                                    continue;
                                };
                                let rgb1 = self.atom_rgb(&a.element);
                                let rgb2 = self.atom_rgb(&b.element);
                                let width = (0.095 * self.camera.scale * (df1 + df2) * 0.5)
                                    .clamp(1.2, 12.0);
                                items.push(DrawItem::Bond {
                                    z: (p1[2] + p2[2]) * 0.5 - 0.015,
                                    p1: Point::new(p1[0], p1[1]),
                                    p2: Point::new(p2[0], p2[1]),
                                    c1: Color::from_rgb8(rgb1[0], rgb1[1], rgb1[2]),
                                    c2: Color::from_rgb8(rgb2[0], rgb2[1], rgb2[2]),
                                    width,
                                    order: 1,
                                    alpha: alpha * 0.85,
                                    pbc_half: false,
                                });
                            }
                        }
                    }
                }
            }
        }

        // Back-to-front depth sort (NaN-safe, zero unwrap)
        items.sort_by(|a, b| {
            let za = match a {
                DrawItem::CellEdge { z, .. }
                | DrawItem::PolyFace { z, .. }
                | DrawItem::Bond { z, .. } => *z,
                DrawItem::Atom { pos, .. } => pos[2],
            };
            let zb = match b {
                DrawItem::CellEdge { z, .. }
                | DrawItem::PolyFace { z, .. }
                | DrawItem::Bond { z, .. } => *z,
                DrawItem::Atom { pos, .. } => pos[2],
            };
            za.total_cmp(&zb)
        });

        let accent = if dark {
            Color::from_rgb8(82, 193, 163)
        } else {
            Color::from_rgb8(17, 126, 108)
        };
        let frozen_color = if dark {
            Color::from_rgb8(116, 186, 245)
        } else {
            Color::from_rgb8(36, 112, 196)
        };
        let rim = if dark {
            Color::from_rgba(0.04, 0.05, 0.07, 0.82)
        } else {
            Color::from_rgba(0.14, 0.18, 0.24, 0.68)
        };

        struct PendingLabel {
            z: f32,
            pos: Point,
            text: String,
            fg: Color,
            halo: Color,
            font_px: f32,
            priority: bool,
        }
        let mut pending_labels: Vec<PendingLabel> = Vec::new();
        let mut axis_labels: Vec<(Point, &'static str, Color)> = Vec::new();

        let home_cell_center = active_cell.map(|c| {
            let (pc, _) = self.camera.project(c.center(), center, bounds);
            Point::new(pc[0], pc[1])
        });
        let is_slab_scene = self.structure.is_slab();

        for item in &items {
            match item {
                DrawItem::CellEdge {
                    p1,
                    p2,
                    color,
                    width,
                    dashed,
                    label,
                    ..
                } => {
                    if *dashed {
                        draw_dashed_line(&mut frame, *p1, *p2, *color, *width);
                    } else {
                        frame.stroke(
                            &Path::line(*p1, *p2),
                            Stroke::default().with_width(*width).with_color(*color),
                        );
                    }
                    if let Some((lbl, c)) = label {
                        // Offset axis label away from home cell center to avoid overlapping atoms.
                        let mid = Point::new(p1.x * 0.48 + p2.x * 0.52, p1.y * 0.48 + p2.y * 0.52);
                        let (ox, oy) = if let Some(hc) = home_cell_center {
                            let vx = mid.x - hc.x;
                            let vy = mid.y - hc.y;
                            let vl = (vx * vx + vy * vy).sqrt().max(1.0);
                            (vx / vl * 15.0, vy / vl * 15.0)
                        } else {
                            (10.0, -10.0)
                        };
                        axis_labels.push((Point::new(mid.x + ox, mid.y + oy), *lbl, *c));
                    }
                }
                DrawItem::PolyFace {
                    pts, fill, edge, ..
                } => {
                    let tri = Path::new(|b| {
                        b.move_to(pts[0]);
                        b.line_to(pts[1]);
                        b.line_to(pts[2]);
                        b.close();
                    });
                    frame.fill(&tri, *fill);
                    frame.stroke(&tri, Stroke::default().with_width(1.0).with_color(*edge));
                }
                DrawItem::Bond {
                    p1,
                    p2,
                    c1,
                    c2,
                    width,
                    order,
                    alpha,
                    pbc_half,
                    ..
                } => {
                    draw_shaded_cylinder_bond(
                        &mut frame,
                        *p1,
                        *p2,
                        with_alpha(*c1, *alpha),
                        with_alpha(*c2, *alpha),
                        *width,
                        *order,
                        *pbc_half,
                        dark,
                    );
                }
                DrawItem::Atom {
                    pos,
                    radius,
                    color,
                    symbol,
                    index,
                    selected,
                    hovered,
                    anchor,
                    frozen,
                    alpha,
                } => {
                    let pt = Point::new(pos[0], pos[1]);
                    if *selected || *anchor {
                        let ring_color = if *anchor {
                            Color::from_rgb8(225, 160, 52)
                        } else {
                            accent
                        };
                        frame.stroke(
                            &Path::circle(pt, *radius + 4.5),
                            Stroke::default().with_width(2.5).with_color(ring_color),
                        );
                    } else if *hovered {
                        frame.stroke(
                            &Path::circle(pt, *radius + 3.2),
                            Stroke::default()
                                .with_width(1.6)
                                .with_color(with_alpha(accent, 0.7)),
                        );
                    }
                    if *frozen {
                        frame.stroke(
                            &Path::circle(pt, *radius + 2.4),
                            Stroke::default()
                                .with_width(2.1)
                                .with_color(with_alpha(frozen_color, *alpha)),
                        );
                    }

                    draw_shaded_sphere(&mut frame, pt, *radius, *color, rim, *alpha, dark);

                    // Collect atom label for front-to-back decluttered rendering
                    if let Some(idx) = index {
                        let label_text = match self.label_mode {
                            LabelMode::None => None,
                            LabelMode::Heteroatoms => {
                                let is_slab_metal = is_slab_scene
                                    && !*selected
                                    && !*hovered
                                    && matches!(
                                        symbol.as_str(),
                                        "Pt" | "Au" | "Ag" | "Cu" | "Pd" | "Ni"
                                    );
                                (symbol != "C" && symbol != "H" && !is_slab_metal)
                                    .then(|| symbol.clone())
                            }
                            LabelMode::Elements => Some(symbol.clone()),
                            LabelMode::Indices => Some(format!("{symbol}{}", idx + 1)),
                        };
                        if let Some(lbl) = label_text {
                            let lum = 0.299 * color.r + 0.587 * color.g + 0.114 * color.b;
                            let fg = if lum > 0.57 {
                                Color::from_rgb8(18, 24, 32)
                            } else {
                                Color::from_rgb8(250, 252, 255)
                            };
                            let halo = if lum > 0.57 {
                                Color::from_rgba(1.0, 1.0, 1.0, 0.85)
                            } else {
                                Color::from_rgba(0.03, 0.05, 0.08, 0.80)
                            };
                            let font_px = if *radius > 16.0 { 11.5 } else { 9.5 };
                            let label_pos =
                                Point::new(pt.x + *radius * 0.03, pt.y + *radius * 0.06);
                            pending_labels.push(PendingLabel {
                                z: pos[2],
                                pos: label_pos,
                                text: lbl,
                                fg,
                                halo,
                                font_px,
                                priority: *selected || *hovered,
                            });
                        }
                    }
                }
            }
        }

        // Front-to-back decluttered atom labels (front/selected atoms always win, dense slabs stay clean)
        pending_labels.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| b.z.total_cmp(&a.z))
        });
        let mut drawn_label_pts: Vec<Point> = Vec::with_capacity(pending_labels.len());
        for lbl in &pending_labels {
            let collides =
                !lbl.priority && drawn_label_pts.iter().any(|p| p.distance(lbl.pos) < 17.5);
            if collides {
                continue;
            }
            drawn_label_pts.push(lbl.pos);
            for (ox, oy) in [(-0.9, 0.0), (0.9, 0.0), (0.0, -0.9), (0.0, 0.9)] {
                frame.fill_text(Text {
                    content: lbl.text.clone(),
                    position: Point::new(lbl.pos.x + ox, lbl.pos.y + oy),
                    color: lbl.halo,
                    size: iced::Pixels(lbl.font_px),
                    align_x: iced::widget::text::Alignment::Center,
                    align_y: iced::alignment::Vertical::Center,
                    ..Text::default()
                });
            }
            frame.fill_text(Text {
                content: lbl.text.clone(),
                position: lbl.pos,
                color: lbl.fg,
                size: iced::Pixels(lbl.font_px),
                align_x: iced::widget::text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        }

        // Crisp pill-haloed crystallographic a / b / c labels (never collide with lines or ghost atoms)
        let lbl_pill_bg = if dark {
            Color::from_rgba(0.10, 0.12, 0.16, 0.88)
        } else {
            Color::from_rgba(1.0, 1.0, 1.0, 0.90)
        };
        for (pos, lbl, col) in axis_labels {
            frame.fill(&Path::circle(pos, 8.5), lbl_pill_bg);
            frame.stroke(
                &Path::circle(pos, 8.5),
                Stroke::default()
                    .with_width(1.0)
                    .with_color(with_alpha(col, 0.55)),
            );
            frame.fill_text(Text {
                content: lbl.into(),
                position: pos,
                color: col,
                size: iced::Pixels(11.0),
                align_x: iced::widget::text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        }

        // Screen-space rim-anchored atomic force arrows (proportional length, laterally de-overlapped).
        if let Some(forces) = self.force_vectors {
            let f_color = Color::from_rgb8(230, 114, 24);
            let f_halo = if dark {
                Color::from_rgba(0.05, 0.06, 0.08, 0.78)
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, 0.85)
            };
            let max_mag = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
            let mut drew_any = false;
            if max_mag >= 0.005 {
                // Draw largest force vectors first so smaller collinear vectors nudge out of the way.
                let mut ordered: Vec<(usize, [f64; 3], f64)> = forces
                    .iter()
                    .enumerate()
                    .map(|(i, &f)| (i, f, len3(f)))
                    .filter(|(_, _, m)| *m >= max_mag * 0.10)
                    .collect();
                ordered.sort_by(|a, b| b.2.total_cmp(&a.2));
                let mut drawn_segs: Vec<(Point, Point)> = Vec::with_capacity(ordered.len());

                for (i, fvec, mag) in ordered {
                    let Some(xyz) = self.atom_xyz(i) else {
                        continue;
                    };
                    let sym = self
                        .structure
                        .atoms
                        .get(i)
                        .map_or("C", |a| a.element.as_str());
                    let dir = scale3(fvec, 1.0 / mag);
                    let (p0, df0) = self.camera.project(xyz, center, bounds);
                    let (p_dir, _) = self.camera.project(add3(xyz, dir), center, bounds);
                    let sdx = p_dir[0] - p0[0];
                    let sdy = p_dir[1] - p0[1];
                    let slen = (sdx * sdx + sdy * sdy).sqrt();
                    if slen < 1.5 {
                        continue;
                    }
                    let ux = sdx / slen;
                    let uy = sdy / slen;
                    let rim_px = self.atom_screen_radius(sym, df0) + 2.5;
                    let shaft_px = (54.0 * (mag / max_mag) as f32).clamp(12.0, 54.0);
                    let mut a = Point::new(p0[0] + ux * rim_px, p0[1] + uy * rim_px);
                    let mut b = Point::new(a.x + ux * shaft_px, a.y + uy * shaft_px);

                    // Nudge secondary arrows laterally if their start or tip overlaps an existing arrow.
                    let overlaps = drawn_segs.iter().any(|&(sa, sb)| {
                        point_seg_dist(a, sa, sb) < 10.0 || point_seg_dist(b, sa, sb) < 10.0
                    });
                    if overlaps {
                        let nx = -uy;
                        let ny = ux;
                        a = Point::new(a.x + nx * 9.0, a.y + ny * 9.0);
                        b = Point::new(b.x + nx * 9.0, b.y + ny * 9.0);
                    }
                    drawn_segs.push((a, b));

                    frame.stroke(
                        &Path::line(a, b),
                        Stroke::default()
                            .with_width(5.0)
                            .with_color(f_halo)
                            .with_line_cap(canvas::LineCap::Round),
                    );
                    frame.stroke(
                        &Path::line(a, b),
                        Stroke::default()
                            .with_width(2.6)
                            .with_color(f_color)
                            .with_line_cap(canvas::LineCap::Round),
                    );
                    let tip_path = Path::new(|pb| {
                        pb.move_to(Point::new(b.x + ux * 2.0, b.y + uy * 2.0));
                        pb.line_to(Point::new(
                            b.x - ux * 8.0 - uy * 4.6,
                            b.y - uy * 8.0 + ux * 4.6,
                        ));
                        pb.line_to(Point::new(
                            b.x - ux * 8.0 + uy * 4.6,
                            b.y - uy * 8.0 - ux * 4.6,
                        ));
                        pb.close();
                    });
                    frame.stroke(
                        &tip_path,
                        Stroke::default().with_width(2.0).with_color(f_halo),
                    );
                    frame.fill(&tip_path, f_color);
                    drew_any = true;
                }
            }
            if drew_any {
                draw_force_legend(&mut frame, bounds.size(), max_mag, f_color, dark);
            }
        }

        draw_measurement_overlay(
            &mut frame,
            self.structure,
            self.selection,
            &projected,
            accent,
            dark,
        );

        draw_axes_triad(&mut frame, &self.camera, bounds.size(), dark, active_cell);

        vec![frame.into_geometry()]
    }
}

/// Cosine-eased radial sphere shading; ghost copies omit interior rings for clarity.
fn draw_shaded_sphere(
    frame: &mut Frame,
    center: Point,
    radius: f32,
    base: Color,
    rim: Color,
    alpha: f32,
    dark: bool,
) {
    let is_ghost = alpha < 0.98;
    // Layer 0: shadowed silhouette base
    let deep = darken(base, if dark { 0.34 } else { 0.28 });
    frame.fill(&Path::circle(center, radius), with_alpha(deep, alpha));

    if radius >= 4.0 && !is_ghost {
        let steps = if radius > 14.0 { 28usize } else { 14usize };
        for step in 0..steps {
            let t = (step as f32 + 1.0) / (steps as f32);
            let ease = 1.0 - (t * std::f32::consts::FRAC_PI_2).cos();
            let rf = 0.97 - ease * 0.82;
            let off = -0.02 - ease * 0.33;
            let col = if t < 0.65 {
                let k = t / 0.65;
                blend_color(deep, lighten(base, 0.26), k)
            } else {
                let k = (t - 0.65) / 0.35;
                lighten(base, 0.26 + k * k * 0.56)
            };
            let pos = Point::new(center.x + radius * off, center.y + radius * off);
            frame.fill(&Path::circle(pos, radius * rf), with_alpha(col, alpha));
        }
    } else if radius >= 4.0 {
        // Clean 2-tone translucent ghost sphere (zero double-ring artifacts)
        let pos = Point::new(center.x - radius * 0.16, center.y - radius * 0.16);
        frame.fill(
            &Path::circle(pos, radius * 0.72),
            with_alpha(lighten(base, 0.24), alpha * 0.72),
        );
    }

    // Crisp CYLview-style outer rim on primary atoms (light ghost outline on repeats)
    if radius >= 3.5 {
        let rim_c = if is_ghost {
            with_alpha(rim, alpha * 0.45)
        } else {
            with_alpha(rim, alpha)
        };
        frame.stroke(
            &Path::circle(center, radius),
            Stroke::default()
                .with_width(if radius > 12.0 { 1.1 } else { 0.9 })
                .with_color(rim_c),
        );
    }
}

/// Draw a smoothly shaded 3D cylindrical bond (soft silhouette + diffuse body + gentle specular sheen).
#[allow(clippy::too_many_arguments)]
fn draw_shaded_cylinder_bond(
    frame: &mut Frame,
    p1: Point,
    p2: Point,
    c1: Color,
    c2: Color,
    width: f32,
    order: u8,
    pbc_half: bool,
    dark: bool,
) {
    let dx = p2.x - p1.x;
    let dy = p2.y - p1.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.8 {
        return;
    }
    let nx = -dy / len;
    let ny = dx / len;
    let offsets: &[f32] = match order {
        2 => &[-0.62, 0.62],
        3 => &[-1.10, 0.0, 1.10],
        _ => &[0.0],
    };
    let cyl_w = match order {
        2 => (width * 0.50).max(1.8),
        3 => (width * 0.40).max(1.5),
        _ => width,
    };
    let rim_c = if dark {
        Color::from_rgba(0.04, 0.05, 0.08, 0.60)
    } else {
        Color::from_rgba(0.16, 0.20, 0.26, 0.42)
    };

    for &off in offsets {
        let shift = Vector::new(nx * off * width, ny * off * width);
        let a = p1 + shift;
        let b = p2 + shift;
        let mid = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        let sc1 = readable_bond_color(c1, dark);
        let sc2 = readable_bond_color(c2, dark);

        if pbc_half {
            draw_dashed_line(frame, a, b, sc1, cyl_w * 0.78);
            continue;
        }

        // 1. Subtle silhouette rim
        if cyl_w >= 2.2 {
            frame.stroke(
                &Path::line(a, b),
                Stroke::default()
                    .with_width(cyl_w + 1.3)
                    .with_color(with_alpha(rim_c, c1.a))
                    .with_line_cap(canvas::LineCap::Round),
            );
        }
        // 2. Shadowed base cylinder halves
        frame.stroke(
            &Path::line(a, mid),
            Stroke::default()
                .with_width(cyl_w)
                .with_color(darken(sc1, 0.20))
                .with_line_cap(canvas::LineCap::Round),
        );
        frame.stroke(
            &Path::line(mid, b),
            Stroke::default()
                .with_width(cyl_w)
                .with_color(darken(sc2, 0.20))
                .with_line_cap(canvas::LineCap::Round),
        );
        // 3. Mid-body diffuse transition and subtle upper-left specular highlight.
        if cyl_w >= 2.4 {
            let mid_shift = Vector::new(nx * cyl_w * -0.09, ny * cyl_w * -0.09);
            frame.stroke(
                &Path::line(a + mid_shift, mid + mid_shift),
                Stroke::default()
                    .with_width(cyl_w * 0.68)
                    .with_color(lighten(sc1, 0.10))
                    .with_line_cap(canvas::LineCap::Round),
            );
            frame.stroke(
                &Path::line(mid + mid_shift, b + mid_shift),
                Stroke::default()
                    .with_width(cyl_w * 0.68)
                    .with_color(lighten(sc2, 0.10))
                    .with_line_cap(canvas::LineCap::Round),
            );
            let hl_shift = Vector::new(nx * cyl_w * -0.20, ny * cyl_w * -0.20);
            frame.stroke(
                &Path::line(a + hl_shift, mid + hl_shift),
                Stroke::default()
                    .with_width(cyl_w * 0.26)
                    .with_color(lighten(sc1, 0.28))
                    .with_line_cap(canvas::LineCap::Round),
            );
            frame.stroke(
                &Path::line(mid + hl_shift, b + hl_shift),
                Stroke::default()
                    .with_width(cyl_w * 0.26)
                    .with_color(lighten(sc2, 0.28))
                    .with_line_cap(canvas::LineCap::Round),
            );
        }
    }
}

fn desaturate(c: Color, amount: f32) -> Color {
    let gray = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
    let t = amount.clamp(0.0, 1.0);
    Color {
        r: c.r * (1.0 - t) + gray * t,
        g: c.g * (1.0 - t) + gray * t,
        b: c.b * (1.0 - t) + gray * t,
        a: c.a,
    }
}

fn rounded_rect_path(rect: Rectangle, r: f32) -> Path {
    let r = r.min(rect.width * 0.5).min(rect.height * 0.5);
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.width;
    let y1 = rect.y + rect.height;
    Path::new(|b| {
        b.move_to(Point::new(x0 + r, y0));
        b.line_to(Point::new(x1 - r, y0));
        b.quadratic_curve_to(Point::new(x1, y0), Point::new(x1, y0 + r));
        b.line_to(Point::new(x1, y1 - r));
        b.quadratic_curve_to(Point::new(x1, y1), Point::new(x1 - r, y1));
        b.line_to(Point::new(x0 + r, y1));
        b.quadratic_curve_to(Point::new(x0, y1), Point::new(x0, y1 - r));
        b.line_to(Point::new(x0, y0 + r));
        b.quadratic_curve_to(Point::new(x0, y0), Point::new(x0 + r, y0));
        b.close();
    })
}

fn point_seg_dist(p: Point, a: Point, b: Point) -> f32 {
    let vx = b.x - a.x;
    let vy = b.y - a.y;
    let len2 = vx * vx + vy * vy;
    if len2 < 1e-4 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * vx + (p.y - a.y) * vy) / len2).clamp(0.0, 1.0);
    let proj = Point::new(a.x + vx * t, a.y + vy * t);
    p.distance(proj)
}

fn draw_force_legend(frame: &mut Frame, size: Size, max_mag: f64, f_color: Color, dark: bool) {
    let label = format!("max |F| {max_mag:.2} eV/Å");
    let width = (32.0 + label.chars().count() as f32 * 4.85 + 8.0).clamp(104.0, 144.0);
    let rect = Rectangle::new(Point::new(86.0, size.height - 56.0), Size::new(width, 28.0));
    let bg = if dark {
        Color::from_rgba(0.10, 0.12, 0.15, 0.92)
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.94)
    };
    let border = if dark {
        Color::from_rgba(0.32, 0.38, 0.44, 0.7)
    } else {
        Color::from_rgba(0.84, 0.87, 0.90, 0.9)
    };
    let fg = if dark {
        Color::from_rgb8(226, 232, 240)
    } else {
        Color::from_rgb8(42, 50, 60)
    };
    let pill = rounded_rect_path(rect, 8.0);
    frame.fill(&pill, bg);
    frame.stroke(&pill, Stroke::default().with_width(1.0).with_color(border));
    let cy = rect.y + rect.height * 0.5;
    let a = Point::new(rect.x + 10.0, cy);
    let b = Point::new(rect.x + 24.0, cy);
    frame.stroke(
        &Path::line(a, b),
        Stroke::default()
            .with_width(2.2)
            .with_color(f_color)
            .with_line_cap(canvas::LineCap::Round),
    );
    let head = Path::new(|pb| {
        pb.move_to(Point::new(b.x + 2.0, cy));
        pb.line_to(Point::new(b.x - 4.5, cy - 3.5));
        pb.line_to(Point::new(b.x - 4.5, cy + 3.5));
        pb.close();
    });
    frame.fill(&head, f_color);
    frame.fill_text(Text {
        content: label,
        position: Point::new(rect.x + 32.0, cy),
        color: fg,
        size: iced::Pixels(10.8),
        align_y: iced::alignment::Vertical::Center,
        ..Text::default()
    });
}

fn readable_bond_color(c: Color, dark: bool) -> Color {
    let lum = 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
    if !dark && lum > 0.84 {
        // Give white hydrogen bond halves a cool pearl-slate body so they never vanish on white.
        Color {
            r: 0.72,
            g: 0.76,
            b: 0.82,
            a: c.a,
        }
    } else {
        c
    }
}

fn draw_dashed_line(frame: &mut Frame, a: Point, b: Point, color: Color, width: f32) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let dash = 5.0_f32;
    let gap = 4.0_f32;
    let mut t = 0.0_f32;
    while t < len {
        let t2 = (t + dash).min(len);
        let p1 = Point::new(a.x + dx * (t / len), a.y + dy * (t / len));
        let p2 = Point::new(a.x + dx * (t2 / len), a.y + dy * (t2 / len));
        frame.stroke(
            &Path::line(p1, p2),
            Stroke::default().with_width(width).with_color(color),
        );
        t += dash + gap;
    }
}

fn lighten(c: Color, amount: f32) -> Color {
    Color {
        r: (c.r + (1.0 - c.r) * amount).clamp(0.0, 1.0),
        g: (c.g + (1.0 - c.g) * amount).clamp(0.0, 1.0),
        b: (c.b + (1.0 - c.b) * amount).clamp(0.0, 1.0),
        a: c.a,
    }
}

fn darken(c: Color, amount: f32) -> Color {
    let f = (1.0 - amount).clamp(0.0, 1.0);
    Color {
        r: c.r * f,
        g: c.g * f,
        b: c.b * f,
        a: c.a,
    }
}

fn blend_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r * (1.0 - t) + b.r * t,
        g: a.g * (1.0 - t) + b.g * t,
        b: a.b * (1.0 - t) + b.b * t,
        a: a.a,
    }
}

fn normalize3(v: [f64; 3]) -> [f64; 3] {
    let l = len3(v);
    if l > 1e-8 {
        scale3(v, 1.0 / l)
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn with_alpha(c: Color, alpha: f32) -> Color {
    Color {
        a: (c.a * alpha).clamp(0.0, 1.0),
        ..c
    }
}

fn draw_backdrop_dots(frame: &mut Frame, size: Size, dark: bool) {
    let spacing = 28.0_f32;
    let dot_color = if dark {
        Color::from_rgba(1.0, 1.0, 1.0, 0.04)
    } else {
        Color::from_rgba(0.10, 0.14, 0.20, 0.05)
    };
    let mut y = spacing;
    while y < size.height {
        let mut x = spacing;
        while x < size.width {
            frame.fill_rectangle(Point::new(x, y), Size::new(1.5, 1.5), dot_color);
            x += spacing;
        }
        y += spacing;
    }
}

fn draw_measurement_overlay(
    frame: &mut Frame,
    structure: &Structure,
    selection: &[usize],
    projected: &[([f32; 3], f32)],
    accent: Color,
    dark: bool,
) {
    let pill_bg = if dark {
        Color::from_rgba(0.09, 0.11, 0.14, 0.92)
    } else {
        Color::from_rgba(0.99, 0.995, 1.0, 0.94)
    };
    let pill_fg = if dark {
        Color::from_rgb8(232, 240, 246)
    } else {
        Color::from_rgb8(24, 32, 42)
    };

    if selection.len() >= 2
        && let (Some(&i), Some(&j)) = (selection.first(), selection.get(1))
        && let (Some(&(p1, _)), Some(&(p2, _))) = (projected.get(i), projected.get(j))
        && let Some(dist) = structure.measure_distance(i, j)
    {
        let a = Point::new(p1[0], p1[1]);
        let b = Point::new(p2[0], p2[1]);
        draw_dashed_line(frame, a, b, accent, 2.0);
        let mid = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        let text_str = format!("{dist:.3} Å");
        let box_rect = Rectangle::new(
            Point::new(mid.x - 34.0, mid.y - 11.0),
            Size::new(68.0, 22.0),
        );
        let pill = rounded_rect_path(box_rect, 7.0);
        frame.fill(&pill, pill_bg);
        frame.stroke(&pill, Stroke::default().with_width(1.0).with_color(accent));
        frame.fill_text(Text {
            content: text_str,
            position: Point::new(mid.x, mid.y),
            color: pill_fg,
            size: iced::Pixels(11.0),
            align_x: iced::widget::text::Alignment::Center,
            align_y: iced::alignment::Vertical::Center,
            ..Text::default()
        });
    }

    if selection.len() >= 3
        && let (Some(&i), Some(&j), Some(&k)) =
            (selection.first(), selection.get(1), selection.get(2))
        && let (Some(&(p2, _)), Some(&(p3, _))) = (projected.get(j), projected.get(k))
        && let Some(angle) = structure.measure_angle_deg(i, j, k)
    {
        let b = Point::new(p2[0], p2[1]);
        let c = Point::new(p3[0], p3[1]);
        draw_dashed_line(frame, b, c, accent, 2.0);
        let pos = Point::new(b.x + 14.0, b.y - 18.0);
        frame.fill_text(Text {
            content: format!("∠ {angle:.1}°"),
            position: pos,
            color: accent,
            size: iced::Pixels(11.5),
            ..Text::default()
        });
    }
}

fn draw_axes_triad(
    frame: &mut Frame,
    camera: &Camera3d,
    size: Size,
    dark: bool,
    cell: Option<Lattice>,
) {
    let origin = Point::new(42.0, size.height - 42.0);
    let len = 24.0_f32;
    let (labels, basis) = if let Some(lat) = cell {
        (
            [
                ("a", Color::from_rgb8(214, 74, 74)),
                ("b", Color::from_rgb8(48, 162, 98)),
                ("c", Color::from_rgb8(62, 124, 222)),
            ],
            [
                normalize3(lat.vectors[0]),
                normalize3(lat.vectors[1]),
                normalize3(lat.vectors[2]),
            ],
        )
    } else {
        (
            [
                ("x", Color::from_rgb8(214, 74, 74)),
                ("y", Color::from_rgb8(48, 162, 98)),
                ("z", Color::from_rgb8(62, 124, 222)),
            ],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        )
    };
    let mut axes: Vec<(f64, Point, &str, Color)> = Vec::with_capacity(3);
    for (i, vec) in basis.into_iter().enumerate() {
        let r = camera.rotate_vec(vec);
        let tip = Point::new(
            origin.x + (r[0] as f32) * len,
            origin.y - (r[1] as f32) * len,
        );
        if let Some((lbl, col)) = labels.get(i) {
            axes.push((r[2], tip, *lbl, *col));
        }
    }
    axes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let bg = if dark {
        Color::from_rgba(0.10, 0.12, 0.15, 0.80)
    } else {
        Color::from_rgba(0.99, 0.995, 1.0, 0.86)
    };
    let border = if dark {
        Color::from_rgba(0.32, 0.38, 0.44, 0.5)
    } else {
        Color::from_rgba(0.75, 0.80, 0.86, 0.7)
    };
    frame.fill(&Path::circle(origin, 32.0), bg);
    frame.stroke(
        &Path::circle(origin, 32.0),
        Stroke::default().with_width(1.0).with_color(border),
    );
    for (_, tip, lbl, col) in axes {
        frame.stroke(
            &Path::line(origin, tip),
            Stroke::default().with_width(2.0).with_color(col),
        );
        let dx = tip.x - origin.x;
        let dy = tip.y - origin.y;
        let dlen = (dx * dx + dy * dy).sqrt();
        let lpos = if dlen > 2.0 {
            Point::new(tip.x + (dx / dlen) * 6.5, tip.y + (dy / dlen) * 6.5)
        } else {
            Point::new(origin.x - 9.0, origin.y + 8.0)
        };
        frame.fill_text(Text {
            content: lbl.into(),
            position: lpos,
            color: col,
            size: iced::Pixels(10.0),
            align_x: iced::widget::text::Alignment::Center,
            align_y: iced::alignment::Vertical::Center,
            ..Text::default()
        });
    }
}
