//! Interactive 3D canvas viewport for ReShiki 3D Studio, plus optional
//! ReShiki Figure Look preview via the paper's `ModelImage` pipeline.
use super::structure::{Structure, add3, element_info, len3, scale3, sub3};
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
    Move,
    Measure,
    Erase,
}

impl Tool {
    pub(super) const ALL: [Self; 6] = [
        Self::Select,
        Self::Atom,
        Self::Bond,
        Self::Move,
        Self::Measure,
        Self::Erase,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Atom => "Atom",
            Self::Bond => "Bond",
            Self::Move => "Move",
            Self::Measure => "Measure",
            Self::Erase => "Erase",
        }
    }

    pub(super) fn badge(self) -> &'static str {
        match self {
            Self::Select => "Sel",
            Self::Atom => "+El",
            Self::Bond => "Bnd",
            Self::Move => "Mov",
            Self::Measure => "Msr",
            Self::Erase => "Del",
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::Select => {
                "Click atoms to select (Shift+click for multi) · Drag background to orbit"
            }
            Self::Atom => "Click an atom to attach a new atom, or click space to place",
            Self::Bond => "Click two atoms to create or cycle a bond (1 → 2 → 3)",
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
            Self::Wireframe => "Wireframe",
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
    pub(super) const ALL: [Self; 4] =
        [Self::None, Self::Heteroatoms, Self::Elements, Self::Indices];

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
        // Slight pleasing isometric tilt.
        let mut q = [1.0, 0.0, 0.0, 0.0];
        q = models3d::turn(q, -42.0, 28.0, false);
        Self {
            rotation: normalize_quat(q),
            scale: 46.0,
            pan: [0.0, 0.0],
            perspective: 0.16,
        }
    }
}

impl Camera3d {
    pub(super) fn fit(&mut self, structure: &Structure, repeat: [u8; 3]) {
        self.pan = [0.0, 0.0];
        let center = structure.center_of_mass();
        let mut max_r = 2.0_f64;
        for atom in &structure.atoms {
            max_r = max_r.max(len3(sub3(atom.xyz, center)) + 1.0);
        }
        if let Some(cell) = &structure.cell {
            let scaled = cell.scaled(repeat);
            for corner in scaled.corners() {
                max_r = max_r.max(len3(sub3(corner, center)));
            }
        }
        self.scale = (210.0 / max_r as f32).clamp(8.0, 95.0);
    }

    pub(super) fn look_along_direction(&mut self, dir: [f64; 3]) {
        let l = len3(dir);
        if l < 1e-8 {
            return;
        }
        let target = scale3(dir, 1.0 / l);
        // Rotate `target` to +Z (camera looks along -Z toward origin).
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
        let persp_dist = 24.0_f64;
        let depth_factor = if self.perspective > 0.001 {
            let denom = (persp_dist - rot[2] * f64::from(self.perspective) * 1.4).max(4.0);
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
    pub figure_preview: Option<&'a crate::canvas::ModelImage>,
    pub canvas_theme: CanvasTheme,
    pub color_theme: ColorTheme,
}

impl Viewport<'_> {
    fn pick_atom(&self, cursor: Point, bounds: Rectangle) -> Option<usize> {
        let center = self.structure.center_of_mass();
        let mut best: Option<(usize, f32)> = None;
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !self.show_hydrogens && atom.element == "H" {
                continue;
            }
            let (p, df) = self.camera.project(atom.xyz, center, bounds);
            let r = self.atom_screen_radius(&atom.element, df).max(10.0);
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

    fn atom_rgb(&self, symbol: &str) -> [u8; 3] {
        let theme_3d = if self.color_theme.is_publication() {
            ColorTheme::Vesta
        } else {
            self.color_theme
        };
        if self.color_theme.is_publication() {
            match symbol {
                "C" => {
                    return if self.canvas_theme.is_dark() {
                        [116, 124, 134]
                    } else {
                        [74, 80, 90]
                    };
                }
                "H" => {
                    return if self.canvas_theme.is_dark() {
                        [226, 232, 240]
                    } else {
                        [238, 242, 247]
                    };
                }
                _ => {}
            }
        }
        theme_3d.element_color(symbol, self.canvas_theme)
    }

    fn atom_screen_radius(&self, symbol: &str, depth_factor: f32) -> f32 {
        let (_, cov, vdw) = element_info(symbol);
        let r_ang = match self.render_style {
            RenderStyle::BallAndStick => (cov * 0.42).clamp(0.20, 0.62),
            RenderStyle::Stick => 0.14,
            RenderStyle::SpaceFilling => vdw * 0.78,
            RenderStyle::Wireframe => 0.08,
        };
        (r_ang * self.camera.scale * depth_factor).clamp(2.5, 84.0)
    }

    fn screen_to_world_plane(&self, cursor: Point, bounds: Rectangle) -> [f64; 3] {
        let center = self.structure.center_of_mass();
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
                        Tool::Atom => mouse::Interaction::Crosshair,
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
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);

        // Subtle scientific viewport dot grid.
        draw_backdrop_dots(&mut frame, bounds.size(), self.canvas_theme.is_dark());

        // If ReShiki Figure Look preview is active, render the real resvg publication tile!
        if let Some(image) = self.figure_preview {
            let pad = 36.0_f32;
            let avail_w = (bounds.width - 2.0 * pad).max(40.0);
            let avail_h = (bounds.height - 2.0 * pad).max(40.0);
            let scale = (avail_w.min(avail_h) / 210.0).clamp(0.4, 3.0);
            let origin = Point::new(
                bounds.width * 0.5 - 95.0 * scale,
                bounds.height * 0.5 - 95.0 * scale,
            );
            image.draw(&mut frame, origin, scale, self.canvas_theme);
            draw_axes_triad(
                &mut frame,
                &self.camera,
                bounds.size(),
                self.canvas_theme.is_dark(),
                self.structure.cell.is_some(),
            );
            return vec![frame.into_geometry()];
        }

        let center = self.structure.center_of_mass();
        let dark = self.canvas_theme.is_dark();

        // Draw periodic unit cell wireframe (primary + supercell envelope).
        if self.show_cell
            && let Some(cell) = &self.structure.cell
        {
            draw_cell_wireframe(&mut frame, cell, center, &self.camera, bounds, dark, false);
            if self.repeat != [1, 1, 1] {
                let supercell = cell.scaled(self.repeat);
                draw_cell_wireframe(
                    &mut frame,
                    &supercell,
                    center,
                    &self.camera,
                    bounds,
                    dark,
                    true,
                );
            }
        }

        // Build depth-sorted draw items (atoms + bonds + ghost repeats).
        enum DrawItem {
            Atom {
                pos: [f32; 3],
                radius: f32,
                color: Color,
                symbol: String,
                index: Option<usize>,
                selected: bool,
                hovered: bool,
                anchor: bool,
                alpha: f32,
            },
            Bond {
                z: f32,
                p1: [f32; 2],
                p2: [f32; 2],
                c1: Color,
                c2: Color,
                width: f32,
                order: u8,
                alpha: f32,
            },
        }

        let mut items: Vec<DrawItem> =
            Vec::with_capacity(self.structure.atoms.len() * 2 + self.structure.bonds.len());
        let projected: Vec<([f32; 3], f32)> = self
            .structure
            .atoms
            .iter()
            .map(|a| self.camera.project(a.xyz, center, bounds))
            .collect();

        // Primary atoms
        for (i, atom) in self.structure.atoms.iter().enumerate() {
            if !self.show_hydrogens && atom.element == "H" {
                continue;
            }
            let Some(&(pos, df)) = projected.get(i) else {
                continue;
            };
            let radius = self.atom_screen_radius(&atom.element, df);
            let rgb = self.atom_rgb(&atom.element);
            let color = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
            items.push(DrawItem::Atom {
                pos,
                radius,
                color,
                symbol: atom.element.clone(),
                index: Some(i),
                selected: self.selection.contains(&i),
                hovered: self.hover == Some(i),
                anchor: self.bond_anchor == Some(i),
                alpha: 1.0,
            });
        }

        // Primary bonds
        if self.render_style != RenderStyle::SpaceFilling {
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
                // Skip bonds that wrap across periodic boundaries so long lines aren't drawn across the cell.
                if self.structure.cell.is_some() && len3(sub3(b.xyz, a.xyz)) > 4.2 {
                    continue;
                }
                let (Some(&(p1, df1)), Some(&(p2, df2))) =
                    (projected.get(bond.a), projected.get(bond.b))
                else {
                    continue;
                };
                let rgb1 = self.atom_rgb(&a.element);
                let rgb2 = self.atom_rgb(&b.element);
                let base_w = match self.render_style {
                    RenderStyle::BallAndStick => 0.11,
                    RenderStyle::Stick => 0.16,
                    RenderStyle::Wireframe => 0.045,
                    RenderStyle::SpaceFilling => 0.0,
                };
                let width = (base_w * self.camera.scale * (df1 + df2) * 0.5).clamp(1.3, 18.0);
                items.push(DrawItem::Bond {
                    z: (p1[2] + p2[2]) * 0.5 - 0.01,
                    p1: [p1[0], p1[1]],
                    p2: [p2[0], p2[1]],
                    c1: Color::from_rgb8(rgb1[0], rgb1[1], rgb1[2]),
                    c2: Color::from_rgb8(rgb2[0], rgb2[1], rgb2[2]),
                    width,
                    order: bond.order,
                    alpha: 1.0,
                });
            }
        }

        // Ghosted supercell repeat copies (when periodic and repeat > 1×1×1).
        if let Some(cell) = &self.structure.cell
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
            let alpha = self.copy_opacity.clamp(0.12, 0.85);
            for ix in 0..r[0] {
                for iy in 0..r[1] {
                    for iz in 0..r[2] {
                        if ix == 0 && iy == 0 && iz == 0 {
                            continue;
                        }
                        let shift = cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                        let mut shifted_proj: Vec<([f32; 3], f32)> =
                            Vec::with_capacity(self.structure.atoms.len());
                        for atom in &self.structure.atoms {
                            let p = self.camera.project(add3(atom.xyz, shift), center, bounds);
                            shifted_proj.push(p);
                            if !self.show_hydrogens && atom.element == "H" {
                                continue;
                            }
                            let rgb = self.atom_rgb(&atom.element);
                            let radius = self.atom_screen_radius(&atom.element, p.1) * 0.92;
                            items.push(DrawItem::Atom {
                                pos: p.0,
                                radius,
                                color: Color::from_rgb8(rgb[0], rgb[1], rgb[2]),
                                symbol: atom.element.clone(),
                                index: None,
                                selected: false,
                                hovered: false,
                                anchor: false,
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
                                let width =
                                    (0.09 * self.camera.scale * (df1 + df2) * 0.5).clamp(1.0, 12.0);
                                items.push(DrawItem::Bond {
                                    z: (p1[2] + p2[2]) * 0.5 - 0.01,
                                    p1: [p1[0], p1[1]],
                                    p2: [p2[0], p2[1]],
                                    c1: Color::from_rgb8(rgb1[0], rgb1[1], rgb1[2]),
                                    c2: Color::from_rgb8(rgb2[0], rgb2[1], rgb2[2]),
                                    width,
                                    order: 1,
                                    alpha: alpha * 0.85,
                                });
                            }
                        }
                    }
                }
            }
        }

        // Depth sort back-to-front using total_cmp (lint-safe, NaN-safe).
        items.sort_by(|a, b| {
            let za = match a {
                DrawItem::Atom { pos, .. } => pos[2],
                DrawItem::Bond { z, .. } => *z,
            };
            let zb = match b {
                DrawItem::Atom { pos, .. } => pos[2],
                DrawItem::Bond { z, .. } => *z,
            };
            za.total_cmp(&zb)
        });

        let accent = if dark {
            Color::from_rgb8(82, 193, 163)
        } else {
            Color::from_rgb8(17, 126, 108)
        };
        let rim = if dark {
            Color::from_rgba(0.05, 0.06, 0.08, 0.72)
        } else {
            Color::from_rgba(0.12, 0.15, 0.19, 0.58)
        };

        for item in &items {
            match item {
                DrawItem::Bond {
                    p1,
                    p2,
                    c1,
                    c2,
                    width,
                    order,
                    alpha,
                    ..
                } => {
                    draw_bond_segment(
                        &mut frame,
                        Point::new(p1[0], p1[1]),
                        Point::new(p2[0], p2[1]),
                        with_alpha(*c1, *alpha),
                        with_alpha(*c2, *alpha),
                        *width,
                        *order,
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
                            &Path::circle(pt, *radius + 4.0),
                            Stroke::default().with_width(2.4).with_color(ring_color),
                        );
                    } else if *hovered {
                        frame.stroke(
                            &Path::circle(pt, *radius + 3.0),
                            Stroke::default()
                                .with_width(1.6)
                                .with_color(with_alpha(accent, 0.65)),
                        );
                    }
                    // Base sphere
                    frame.fill(&Path::circle(pt, *radius), with_alpha(*color, *alpha));
                    // Specular highlight disc (upper-left key light)
                    if *radius >= 5.0 {
                        let hl = Point::new(pt.x - *radius * 0.30, pt.y - *radius * 0.30);
                        frame.fill(
                            &Path::circle(hl, *radius * 0.36),
                            Color::from_rgba(1.0, 1.0, 1.0, 0.34 * *alpha),
                        );
                    }
                    // Subtle crisp CYLview-style rim
                    if *radius >= 4.0 {
                        frame.stroke(
                            &Path::circle(pt, *radius),
                            Stroke::default()
                                .with_width(1.0)
                                .with_color(with_alpha(rim, *alpha)),
                        );
                    }
                    // Optional atom label
                    if let Some(idx) = index {
                        let label_text = match self.label_mode {
                            LabelMode::None => None,
                            LabelMode::Heteroatoms => {
                                (symbol != "C" && symbol != "H").then(|| symbol.clone())
                            }
                            LabelMode::Elements => Some(symbol.clone()),
                            LabelMode::Indices => Some(format!("{symbol}{}", idx + 1)),
                        };
                        if let Some(lbl) = label_text {
                            let lum = 0.299 * color.r + 0.587 * color.g + 0.114 * color.b;
                            let fg = if lum > 0.58 {
                                Color::from_rgb8(24, 28, 34)
                            } else {
                                Color::from_rgb8(245, 248, 251)
                            };
                            frame.fill_text(Text {
                                content: lbl,
                                position: Point::new(pt.x, pt.y - 5.5),
                                color: fg,
                                size: iced::Pixels(if *radius > 13.0 { 11.0 } else { 9.5 }),
                                align_x: iced::widget::text::Alignment::Center,
                                ..Text::default()
                            });
                        }
                    }
                }
            }
        }

        // Live measurement overlay for 2, 3, or 4 selected atoms.
        draw_measurement_overlay(
            &mut frame,
            self.structure,
            self.selection,
            &projected,
            accent,
            dark,
        );

        // Orientation axes triad in bottom-left.
        draw_axes_triad(
            &mut frame,
            &self.camera,
            bounds.size(),
            dark,
            self.structure.cell.is_some(),
        );

        vec![frame.into_geometry()]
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
        Color::from_rgba(1.0, 1.0, 1.0, 0.045)
    } else {
        Color::from_rgba(0.10, 0.14, 0.20, 0.06)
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

fn draw_bond_segment(
    frame: &mut Frame,
    p1: Point,
    p2: Point,
    c1: Color,
    c2: Color,
    width: f32,
    order: u8,
) {
    let dx = p2.x - p1.x;
    let dy = p2.y - p1.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return;
    }
    let nx = -dy / len;
    let ny = dx / len;
    let offsets: &[f32] = match order {
        2 => &[-0.65, 0.65],
        3 => &[-1.15, 0.0, 1.15],
        _ => &[0.0],
    };
    let line_w = match order {
        2 => (width * 0.55).max(1.2),
        3 => (width * 0.44).max(1.1),
        _ => width,
    };
    for &off in offsets {
        let shift = Vector::new(nx * off * width, ny * off * width);
        let a = p1 + shift;
        let b = p2 + shift;
        let mid = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        frame.stroke(
            &Path::line(a, mid),
            Stroke::default()
                .with_width(line_w)
                .with_color(c1)
                .with_line_cap(canvas::LineCap::Round),
        );
        frame.stroke(
            &Path::line(mid, b),
            Stroke::default()
                .with_width(line_w)
                .with_color(c2)
                .with_line_cap(canvas::LineCap::Round),
        );
    }
}

fn draw_cell_wireframe(
    frame: &mut Frame,
    cell: &super::structure::Lattice,
    center: [f64; 3],
    camera: &Camera3d,
    bounds: Rectangle,
    dark: bool,
    outer_supercell: bool,
) {
    let corners = cell.corners();
    let proj: [Point; 8] = corners.map(|corner| {
        let (p, _) = camera.project(corner, center, bounds);
        Point::new(p[0], p[1])
    });
    let neutral = if dark {
        Color::from_rgba(0.68, 0.75, 0.83, if outer_supercell { 0.36 } else { 0.62 })
    } else {
        Color::from_rgba(0.24, 0.30, 0.38, if outer_supercell { 0.32 } else { 0.60 })
    };
    // 12 edges of the parallelepiped.
    let edges: [(usize, usize, Option<(&str, Color)>); 12] = [
        (0, 1, Some(("a", Color::from_rgb8(215, 74, 74)))),
        (0, 2, Some(("b", Color::from_rgb8(54, 168, 102)))),
        (0, 4, Some(("c", Color::from_rgb8(66, 128, 224)))),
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
        let (Some(&pi), Some(&pj)) = (proj.get(i), proj.get(j)) else {
            continue;
        };
        let (color, width) = match axis {
            Some((_, c)) if !outer_supercell => (c, 2.0),
            _ => (neutral, if outer_supercell { 1.0 } else { 1.25 }),
        };
        frame.stroke(
            &Path::line(pi, pj),
            Stroke::default().with_width(width).with_color(color),
        );
        if let Some((lbl, c)) = axis
            && !outer_supercell
        {
            let mid = Point::new(pi.x * 0.2 + pj.x * 0.8, pi.y * 0.2 + pj.y * 0.8 - 10.0);
            frame.fill_text(Text {
                content: lbl.into(),
                position: mid,
                color: c,
                size: iced::Pixels(12.0),
                ..Text::default()
            });
        }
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
        Color::from_rgba(0.09, 0.11, 0.14, 0.88)
    } else {
        Color::from_rgba(0.98, 0.99, 1.0, 0.92)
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
        frame.stroke(
            &Path::line(a, b),
            Stroke::default().with_width(2.0).with_color(accent),
        );
        let mid = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        let text_str = format!("{dist:.3} Å");
        let box_rect = Rectangle::new(
            Point::new(mid.x - 32.0, mid.y - 11.0),
            Size::new(64.0, 20.0),
        );
        frame.fill_rectangle(box_rect.position(), box_rect.size(), pill_bg);
        frame.stroke(
            &Path::rectangle(box_rect.position(), box_rect.size()),
            Stroke::default().with_width(1.0).with_color(accent),
        );
        frame.fill_text(Text {
            content: text_str,
            position: Point::new(mid.x, mid.y - 7.0),
            color: pill_fg,
            size: iced::Pixels(11.0),
            align_x: iced::widget::text::Alignment::Center,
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
        frame.stroke(
            &Path::line(b, c),
            Stroke::default().with_width(2.0).with_color(accent),
        );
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

fn draw_axes_triad(frame: &mut Frame, camera: &Camera3d, size: Size, dark: bool, periodic: bool) {
    let origin = Point::new(42.0, size.height - 42.0);
    let len = 26.0_f32;
    let labels = if periodic {
        [
            ("a", Color::from_rgb8(220, 82, 82)),
            ("b", Color::from_rgb8(62, 178, 110)),
            ("c", Color::from_rgb8(76, 138, 232)),
        ]
    } else {
        [
            ("x", Color::from_rgb8(220, 82, 82)),
            ("y", Color::from_rgb8(62, 178, 110)),
            ("z", Color::from_rgb8(76, 138, 232)),
        ]
    };
    let basis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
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
        Color::from_rgba(0.10, 0.12, 0.15, 0.72)
    } else {
        Color::from_rgba(1.0, 1.0, 1.0, 0.72)
    };
    frame.fill(&Path::circle(origin, 34.0), bg);
    for (_, tip, lbl, col) in axes {
        frame.stroke(
            &Path::line(origin, tip),
            Stroke::default().with_width(2.0).with_color(col),
        );
        frame.fill_text(Text {
            content: lbl.into(),
            position: Point::new(tip.x + 3.0, tip.y - 6.0),
            color: col,
            size: iced::Pixels(10.5),
            ..Text::default()
        });
    }
}
