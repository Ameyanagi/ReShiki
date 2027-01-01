//! The native model image and Studio overlays share one screen projection.
pub(super) mod buried;
mod tolman;

use super::{
    Camera3d, DragMode, ElementPlacement, LabelMode, Lattice, ProjectedAtom, Projection,
    RenderStyle, Structure, Tool, Viewport, ViewportState, add3, len3, scale3, sub3,
};
use iced::widget::canvas::{
    self, Fill, Frame, Geometry, LineCap, LineDash, LineJoin, Path, Stroke, Text, fill,
};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme, Vector};

fn dashed_stroke(color: Color, width: f32, segments: &[f32]) -> Stroke<'_> {
    Stroke {
        style: canvas::Style::Solid(color),
        width,
        line_cap: LineCap::Round,
        line_dash: LineDash {
            segments,
            offset: 0,
        },
        ..Stroke::default()
    }
}

impl Viewport<'_> {
    /// Reserve the original atoms' labels first, then fill gaps with the
    /// nearest periodic copies. The same projection still drives picking.
    pub(super) fn atom_labels(
        &self,
        atoms: &[ProjectedAtom<'_>],
        projection: &Projection,
        size: Size,
    ) -> impl Iterator<Item = (Point, String, f32)> {
        let originals = self.structure.atoms.len();
        let repeated = projection.sites.len() > originals
            && matches!(
                self.label_mode,
                LabelMode::Elements | LabelMode::Heteroatoms
            );
        // Only compare labels sharing a horizontal strip of the viewport.
        const ROW: f32 = 24.;
        let mut occupied = if repeated {
            vec![Vec::<Rectangle>::new(); (size.height / ROW) as usize + 1]
        } else {
            Vec::new()
        };
        let copies = atoms.iter().rev().filter(move |a| a.index >= originals);
        atoms
            .iter()
            .filter(move |a| a.index < originals)
            .chain(repeated.then_some(copies).into_iter().flatten())
            .filter_map(move |a| {
                let i = a.index;
                let p = a.center;
                let label = match self.label_mode {
                    LabelMode::Indices => format!("{}{}", a.atom.display_symbol(), i + 1),
                    LabelMode::Heteroatoms if matches!(a.atom.element.as_str(), "C" | "H") => {
                        return None;
                    }
                    LabelMode::Elements | LabelMode::Heteroatoms => a.atom.display_symbol(),
                    LabelMode::None => return None,
                };
                let font = if self.render_style == RenderStyle::SpaceFilling {
                    (a.radius * 0.44).clamp(13.0, 20.0)
                } else {
                    11.5
                };
                if repeated {
                    // Allow for the semibold symbol, isotope digits and white halo.
                    let width = (0.8 + 0.6 * label.chars().skip(1).count() as f32) * font + 4.;
                    let height = font + 4.;
                    let rect = Rectangle::new(
                        Point::new(p.x - width * 0.5, p.y - height * 0.5),
                        Size::new(width, height),
                    )
                    .intersection(&Rectangle::with_size(size))?;
                    let start = (rect.y / ROW) as usize;
                    let end = ((rect.y + rect.height) / ROW) as usize;
                    let rows = occupied.get_mut(start..=end)?;
                    if i >= originals && rows.iter().flatten().any(|other| other.intersects(&rect))
                    {
                        return None;
                    }
                    if projection.label_occluded(i, p, a.radius, a.depth) {
                        return None;
                    }
                    for row in rows {
                        row.push(rect);
                    }
                } else if projection.label_occluded(i, p, a.radius, a.depth) {
                    return None;
                }
                Some((p, label, font))
            })
    }

    pub(super) fn draw_frame(
        &self,
        state: &ViewportState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
    ) -> Vec<Geometry> {
        let mut layers = Vec::new();
        let mut frame = Frame::new(renderer, bounds.size());
        let bg_rgb = self.canvas_theme.background();
        let bg = Color::from_rgb8(bg_rgb[0], bg_rgb[1], bg_rgb[2]);
        let dark = self.canvas_theme.is_dark();
        let accent = theme.palette().primary;
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);
        if self.plain_canvas {
            return vec![frame.into_geometry()];
        }
        draw_backdrop_dots(&mut frame, bounds.size(), dark);

        let turning =
            matches!(state.drag, Some(DragMode::Orbit | DragMode::MoveAtom(_))) && state.moved;
        if let Some(projection) = self.projection(state, bounds, turning) {
            let scene = &projection.scene;
            let light_halo = turning
                && !self.shows_probe()
                && self.tolman_cone.is_none()
                && matches!(state.drag, Some(DragMode::Orbit))
                && scene.geometry.sites.len() >= super::LARGE_SCENE_SITES;
            if !self.polyhedra.is_empty() {
                draw_polyhedra(&mut frame, self, &projection);
            }

            // Live translucent Miller (hkl) cleavage plane preview over the bulk unit cell.
            if let Some(hkl) = self.miller_preview {
                draw_miller_plane_preview(&mut frame, self, &projection, hkl, accent, dark);
            }

            draw_steric_clashes(&mut frame, self, &projection);

            let frozen_color = if dark {
                Color::from_rgb8(116, 186, 245)
            } else {
                Color::from_rgb8(36, 112, 196)
            };

            // Keep text in the foreground so guides do not cross atom labels.
            let mut guides = Frame::new(renderer, bounds.size());
            if let Some(cone) = &self.tolman_cone {
                tolman::draw(&mut frame, &mut guides, &projection, cone, dark);
            }
            // Paint back to front, reusing these positions for sphere occlusion.
            let mut atoms: Vec<_> = self.visible_atoms(&projection).collect();
            atoms.sort_by(|a, b| a.depth.total_cmp(&b.depth));
            for &ProjectedAtom {
                index: i,
                source,
                atom,
                center: p,
                radius: r,
                depth: z,
            } in &atoms
            {
                if atom.frozen && i < self.structure.atoms.len() {
                    frame.stroke(
                        &Path::circle(p, r + 3.0),
                        Stroke::default().with_color(frozen_color).with_width(2.0),
                    );
                }
                if i < self.structure.atoms.len()
                    && atom.layer != super::super::structure::OniomLayer::None
                {
                    let layer_color = match atom.layer {
                        super::super::structure::OniomLayer::High => Color::from_rgb8(13, 148, 136),
                        super::super::structure::OniomLayer::Medium => {
                            Color::from_rgb8(217, 119, 6)
                        }
                        super::super::structure::OniomLayer::Low => Color::from_rgb8(100, 116, 139),
                        super::super::structure::OniomLayer::None => Color::TRANSPARENT,
                    };
                    frame.fill(
                        &Path::circle(p, r + 4.5),
                        Color {
                            a: 0.16,
                            ..layer_color
                        },
                    );
                    frame.stroke(
                        &Path::circle(p, r + 4.5),
                        Stroke::default().with_color(layer_color).with_width(2.0),
                    );
                }
                if i < self.structure.atoms.len()
                    && atom.magmom.abs() > 0.05
                    && !projection.label_occluded(i, p, r, z)
                {
                    draw_halo_label(
                        &mut guides,
                        Point::new(p.x, p.y - r - 9.0),
                        &format!("{:+.1}μB", atom.magmom),
                        10.0,
                        dark,
                        light_halo,
                    );
                }
                if let Some(set) = self
                    .buried_contributors
                    .filter(|set| set.marked(source, &atom.element, self.buried_include_h))
                {
                    let color = if set.exclude {
                        Color::from_rgb8(222, 89, 96)
                    } else {
                        Color::from_rgb8(226, 148, 36)
                    };
                    frame.stroke(
                        &Path::circle(p, r + if self.picking_buried { 4. } else { 2.5 }),
                        Stroke::default()
                            .with_color(color)
                            .with_width(if self.picking_buried { 2.5 } else { 1.35 }),
                    );
                } else if self.selection.contains(&i) {
                    frame.fill(&Path::circle(p, r + 5.0), Color { a: 0.14, ..accent });
                    frame.stroke(
                        &Path::circle(p, r + 2.8),
                        Stroke::default().with_color(accent).with_width(2.2),
                    );
                } else if !turning
                    && self.hover == Some(if self.picking_buried { source } else { i })
                {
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
            }
            // Batch the translucent image after the model tiles, then put
            // the wire arcs with the guides, ahead of element labels.
            if let Some(pose) = self.shaded_pose(state, scene) {
                let draw_model = |frame: &mut Frame| {
                    if self.live_md {
                        return draw_live_md(frame, &projection, pose.image.primitives(), dark);
                    }
                    pose.image.draw_tiled(
                        frame,
                        projection.screen(pose.lo.x, pose.lo.y),
                        projection.px_per_unit,
                        bounds,
                        self.canvas_theme,
                    )
                };
                if let Some(overlay) = self
                    .buried_volume
                    .as_ref()
                    .map(buried::Overlay::Volume)
                    .or_else(|| self.solid_angle.as_ref().map(buried::Overlay::Shadow))
                {
                    state.buried.draw(
                        [&mut frame, &mut guides],
                        overlay,
                        &projection,
                        &pose,
                        dark,
                        draw_model,
                    );
                } else {
                    draw_model(&mut frame);
                }
            }
            if self.label_mode != LabelMode::None {
                for (p, label, font) in self.atom_labels(&atoms, &projection, bounds.size()) {
                    draw_halo_label(&mut guides, p, &label, font, dark, light_halo);
                }
            }
            layers.push(frame.into_geometry());
            frame = guides;

            // Draw the exact pose Apply will commit, including isolated metal
            // sites. Keep markers in the foreground so the user can repick.
            if let Some(pending) = self.pending_cluster
                && let Ok(positions) = &pending.positions
            {
                let mut atoms: Vec<_> = positions
                    .iter()
                    .zip(&pending.cluster.atoms)
                    .map(|(&xyz, atom)| {
                        let (point, depth) = projection.project_world(xyz);
                        (point, depth, atom.element.as_str())
                    })
                    .collect();
                // Bonds refer to the original order. Sort only the overlay
                // atoms, leaving both the copied graph and Apply pose intact.
                draw_group_bonds(
                    &mut frame,
                    |i| atoms.get(i).map(|a| a.0),
                    pending.cluster.bonds.iter().map(|b| (b.a, b.b, b.order)),
                    accent,
                    (projection.pixels_per_angstrom(0.) as f32 * 0.32).clamp(2., 8.),
                );
                atoms.sort_by(|a, b| a.1.total_cmp(&b.1));
                let edge = if dark {
                    Color::WHITE
                } else {
                    Color::from_rgb8(30, 41, 59)
                };
                for (point, depth, symbol) in atoms {
                    let scale = projection.pixels_per_angstrom(f64::from(depth)) as f32;
                    let radius = cluster_radius(self.render_style, symbol, scale);
                    let ball = Path::circle(point, radius);
                    frame.fill(
                        &ball,
                        group_color(self.color_theme, self.canvas_theme, symbol),
                    );
                    frame.stroke(
                        &ball,
                        Stroke::default()
                            .with_color(Color { a: 0.8, ..edge })
                            .with_width(1.2),
                    );
                    if radius >= 6. {
                        let gleam = point - Vector::new(radius * 0.32, radius * 0.32);
                        frame.fill(
                            &Path::circle(gleam, radius * 0.24),
                            Color {
                                a: 0.42,
                                ..Color::WHITE
                            },
                        );
                    }
                }
            }

            // Live Surface Adsorbate site preview on Cell page for slabs.
            let mut preview_label = None;
            if let Some((surf_xyz, base_xyz, ref tag)) = self.adsorbate_preview {
                let (p_surf, _) = projection.project_world(surf_xyz);
                let (p_base, _) = projection.project_world(base_xyz);
                let dashed_site = dashed_stroke(Color { a: 0.85, ..accent }, 1.8, &[4.0, 3.0]);
                frame.stroke(&Path::line(p_surf, p_base), dashed_site);
                frame.fill(&Path::circle(p_surf, 4.0), Color { a: 0.35, ..accent });
                frame.fill(&Path::circle(p_base, 7.0), Color { a: 0.24, ..accent });
                frame.stroke(
                    &Path::circle(p_base, 7.0),
                    Stroke::default().with_color(accent).with_width(1.6),
                );
                preview_label = Some((p_base, tag));
            }

            // Keep the next site label clear of the current measurement.
            let measurement = if !self.picking_buried
                && self.selection.len() >= 2
                && matches!(self.tool, Tool::Measure | Tool::Select)
            {
                draw_measurement_overlay(&mut frame, self, &projection, accent, dark)
            } else {
                None
            };
            let preview_bounds = preview_label.map(|(base, tag)| {
                let pos =
                    site_tag_position(self, base, tag, frame.size(), &projection, measurement);
                draw_ghost_tag(&mut frame, pos, tag, dark)
            });

            if !self.picking_buried && (2..=4).contains(&self.selection.len()) {
                self.draw_pick_order(&mut frame, &atoms, accent, [measurement, preview_bounds]);
            }

            if !self.adsorption_sites.is_empty() {
                draw_adsorption_sites(&mut frame, self, &projection);
            }
            if let Some(pending) = self.pending_cluster
                && let Some(target) = pending.target
            {
                let (p, _) = projection.project_world(target);
                let color = if pending.positions.is_err() {
                    Color::from_rgb8(220, 55, 60)
                } else {
                    accent
                };
                let ring = Path::circle(p, 10.);
                frame.stroke(&ring, Stroke::default().with_color(bg).with_width(5.));
                let stroke = if pending.selected_site.is_some() {
                    Stroke::default().with_color(color).with_width(2.5)
                } else {
                    dashed_stroke(color, 2.5, &[5., 3.])
                };
                frame.stroke(&ring, stroke);
                frame.fill(&Path::circle(p, 4.), bg);
                frame.fill(&Path::circle(p, 2.5), color);
            }

            // Bond rubber-band line from bond anchor to cursor.
            if self.tool == Tool::Bond
                && let Some(anchor) = self.bond_anchor
                && let Some((a_pos, _, _)) = projection.atom_screen(anchor)
                && let Some(cur) = state.cursor_pos
            {
                let end = self
                    .hover
                    .and_then(|h| projection.atom_screen(h).map(|(p, _, _)| p))
                    .unwrap_or(cur);
                frame.stroke(
                    &Path::line(a_pos, end),
                    dashed_stroke(Color::from_rgb8(245, 158, 11), 1.8, &[5.0, 4.0]),
                );
            }

            // Trajectory-accurate, max-normalized force vectors on Compute page.
            if let Some(forces) = self.force_vectors {
                draw_force_vectors(&mut frame, self, forces, &projection, dark);
            }

            if let Some(overlay) = &self.reference_overlay {
                draw_reference_overlay(&mut frame, self, overlay, &projection, dark);
            }

            if let Some(sterimol) = &self.sterimol_overlay {
                draw_sterimol_overlay(&mut frame, sterimol, &projection, accent, dark);
            }

            // The target is selected. Keep the plan in view when orbiting or panning.
            if !self.suppress_placement_ghost
                && let Some((copy, plan)) = &self.copied_group
            {
                let points: Vec<_> = plan
                    .positions
                    .iter()
                    .map(|&world| projection.project_world(world).0)
                    .collect();
                if let Some(&root) = points.first()
                    && let Some((parent, _, _)) = projection.atom_screen(plan.parent)
                {
                    for &index in &plan.removed {
                        if let Some((p, radius, _)) = projection.atom_screen(index) {
                            frame.stroke(
                                &Path::circle(p, radius + 3.),
                                dashed_stroke(accent, 1.4, &[3., 4.]),
                            );
                        }
                    }
                    frame.stroke(
                        &Path::line(parent, root),
                        dashed_stroke(accent, 1.8, &[5., 3.]),
                    );
                    draw_group_atoms(
                        &mut frame,
                        (self.color_theme, self.canvas_theme),
                        &points,
                        copy.structure
                            .atoms
                            .iter()
                            .map(|atom| atom.element.as_str()),
                        copy.structure
                            .bonds
                            .iter()
                            .map(|bond| (bond.a, bond.b, bond.order)),
                        accent,
                        (projection.pixels_per_angstrom(0.) as f32 * 0.32).clamp(2., 8.),
                    );
                    let label = "Group preview";
                    let x = (root.x - ghost_tag_width(label) * 0.5)
                        .clamp(5., (frame.width() - ghost_tag_width(label) - 5.).max(5.));
                    let top = points.iter().map(|point| point.y).fold(root.y, f32::min);
                    let bottom = points.iter().map(|point| point.y).fold(root.y, f32::max);
                    let y = if top > 68. {
                        top - 34.
                    } else {
                        (bottom + 35.).min(frame.height() - 14.)
                    };
                    draw_ghost_tag(&mut frame, Point::new(x, y), label, dark);
                }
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
                    Some(&projection),
                    cur,
                    accent,
                    dark,
                );
            }
        } else if matches!(self.tool, Tool::Fragment | Tool::Atom)
            && !self.suppress_placement_ghost
            && state.drag.is_none()
            && let Some(cur) = state.cursor_pos
        {
            draw_placement_ghost(&mut frame, self, state, None, cur, accent, dark);
        } else if matches!(self.tool, Tool::Atom | Tool::Fragment) {
            // The HUD already offers the starting actions for other tools.
            let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
            let muted = if dark {
                Color::from_rgba8(186, 198, 214, 0.78)
            } else {
                Color::from_rgba8(78, 92, 110, 0.78)
            };
            let target = if self.tool == Tool::Atom {
                self.active_geometry
                    .fragment_preview(self.active_element, false)
            } else {
                self.active_fragment.label().to_owned()
            };
            let msg = format!("Click anywhere to place {target} at origin (0, 0, 0) Å");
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
                    dashed_stroke(accent, 1.5, &[5.0, 3.0]).with_line_cap(LineCap::Butt),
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
                    dashed_stroke(accent, 1.6, &[5.0, 3.0]).with_line_join(LineJoin::Round),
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
        layers.push(frame.into_geometry());
        layers
    }

    fn draw_pick_order(
        &self,
        frame: &mut Frame,
        atoms: &[ProjectedAtom<'_>],
        accent: Color,
        labels: [Option<Rectangle>; 2],
    ) {
        const RADIUS: f32 = 8.0;
        let size = frame.size();
        let visible = atoms
            .iter()
            .map(
                |&ProjectedAtom {
                     index: i,
                     atom,
                     center: point,
                     radius,
                     ..
                 }| {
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
                    (point, radius.max(label_width))
                },
            )
            .collect::<Vec<_>>();
        let mut badges: Vec<Point> = Vec::with_capacity(self.selection.len());
        for (order, &index) in self.selection.iter().enumerate() {
            let Some(&ProjectedAtom { center, radius, .. }) =
                atoms.iter().find(|a| a.index == index)
            else {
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
}

fn draw_measurement_overlay(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    projection: &Projection,
    accent: Color,
    dark: bool,
) -> Option<Rectangle> {
    let dashed = dashed_stroke(accent, 1.6, &[4.0, 3.0]);
    let [a, b, rest @ ..] = vp.selection else {
        return None;
    };
    let mut points = [Point::ORIGIN; 4];
    let count = vp.selection.len().min(points.len());
    for (point, &idx) in points.iter_mut().zip(vp.selection) {
        *point = projection.atom_screen(idx)?.0;
    }
    let [pa, pb, pc, _] = points;
    let measured = vp.minimum_pose().unwrap_or(vp.measurement_structure);
    let (pos, label) = match rest {
        [] => {
            let d = measured.measure_distance(*a, *b)?;
            let mid = Point::new((pa.x + pb.x) * 0.5 + 8.0, (pa.y + pb.y) * 0.5 - 12.0);
            (mid, format!("{d:.3} Å"))
        }
        [c] => {
            let ang = measured.measure_angle_deg(*a, *b, *c)?;
            (
                Point::new(pb.x + 12.0, pb.y - 16.0),
                format!("θ = {ang:.1}°"),
            )
        }
        [c, d, ..] => {
            let dih = measured.measure_dihedral_deg(*a, *b, *c, *d)?;
            // Offset the readout perpendicular to the central bond.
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
            (mid, format!("φ = {dih:+.1}°"))
        }
    };
    // Keep the guide readable over light hydrogen and dark carbon alike.
    let contrast = if dark { Color::BLACK } else { Color::WHITE };
    let halo = dashed_stroke(Color { a: 0.8, ..contrast }, 3.2, &[4.0, 3.0]);
    for &[from, to] in points.array_windows().take(count - 1) {
        let line = Path::line(from, to);
        frame.stroke(&line, halo);
        frame.stroke(&line, dashed);
    }
    Some(draw_ghost_tag(frame, pos, &label, dark))
}

/// Show the open valence on the left. Project the branch onto the plane
/// containing its attachment axis and the furthest heavy atom off that axis.
struct GroupIcon(std::sync::Arc<super::super::structure::CopiedGroup>);

#[derive(Default)]
struct IconState {
    cache: canvas::Cache,
    group: std::cell::RefCell<std::sync::Weak<super::super::structure::CopiedGroup>>,
    colors: std::cell::Cell<Option<(bool, Color)>>,
}

pub(in super::super) fn group_thumbnail(
    group: std::sync::Arc<super::super::structure::CopiedGroup>,
) -> iced::Element<'static, super::super::Action> {
    iced::widget::canvas(GroupIcon(group))
        .width(86.)
        .height(46.)
        .into()
}

impl canvas::Program<super::super::Action> for GroupIcon {
    type State = IconState;
    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        use super::{CanvasTheme, ColorTheme, dot3};
        use std::sync::Arc;
        let accent = theme.palette().primary;
        let dark = crate::appearance::is_dark(theme);
        let key = Some((dark, accent));
        let current = Arc::downgrade(&self.0);
        if state.colors.replace(key) != key || !current.ptr_eq(&state.group.borrow()) {
            state.cache.clear();
            state.group.replace(current);
        }
        vec![state.cache.draw(renderer, bounds.size(), |frame| {
            let group = &self.0;
            let axis = group.direction;
            let atoms = &group.structure.atoms;
            let side = atoms
                .iter()
                .map(|atom| {
                    let p = sub3(atom.xyz, scale3(axis, dot3(atom.xyz, axis)));
                    let rank = if atom.element == "H" { 0.1 } else { 1. };
                    (p, len3(p) * rank)
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map_or([0.; 3], |(p, _)| scale3(p, len3(p).max(1e-6).recip()));
            let mut points = atoms
                .iter()
                .map(|a| Point::new(dot3(a.xyz, axis) as f32, -dot3(a.xyz, side) as f32))
                .collect::<Vec<_>>();
            let marker: Point = Point::new(-1.35, 0.);
            let mut lo = marker;
            let mut hi = marker;
            for p in &points {
                lo.x = lo.x.min(p.x);
                lo.y = lo.y.min(p.y);
                hi.x = hi.x.max(p.x);
                hi.y = hi.y.max(p.y);
            }
            let scale = ((frame.width() - 12.) / (hi.x - lo.x).max(0.1))
                .min((frame.height() - 12.) / (hi.y - lo.y).max(0.1))
                .min(18.);
            let center = frame.center();
            let fit = |p: Point| {
                center + Vector::new(p.x - (lo.x + hi.x) * 0.5, p.y - (lo.y + hi.y) * 0.5) * scale
            };
            for p in &mut points {
                *p = fit(*p);
            }
            let anchor = fit(marker);
            frame.stroke(
                &Path::line(anchor, fit(Point::ORIGIN)),
                dashed_stroke(accent, 1.5, &[3., 3.]),
            );
            frame.stroke(
                &Path::circle(anchor, 2.8),
                Stroke::default().with_color(accent).with_width(1.4),
            );
            let canvas = if dark {
                CanvasTheme::Dark
            } else {
                CanvasTheme::Light
            };
            draw_group_atoms(
                frame,
                (ColorTheme::Presentation, canvas),
                &points,
                atoms.iter().map(|a| a.element.as_str()),
                group.structure.bonds.iter().map(|b| (b.a, b.b, b.order)),
                accent,
                (scale * 0.32).clamp(1.3, 5.),
            );
        })]
    }
}

// Keep the temporary dots legible beside the site markers. Space-fill
// uses a slightly inset van der Waals outline to separate nearby atoms.
fn cluster_radius(style: RenderStyle, symbol: &str, scale: f32) -> f32 {
    let radius = match style {
        RenderStyle::SpaceFilling => super::super::analyze::bondi_vdw_radius(symbol) as f32 * 0.85,
        _ if symbol == "H" => 0.3,
        RenderStyle::BallAndStick => 0.58,
        _ => 0.42,
    };
    (scale * radius).clamp(4., 48.)
}

fn group_color(palette: super::ColorTheme, canvas: super::CanvasTheme, sym: &str) -> Color {
    // As in the shaded model, Publication uses the Presentation swatches.
    // Label ink alone makes the entire preview grey in that theme.
    let [r, g, b] = if sym == "H" {
        [235, 239, 244]
    } else {
        palette
            .element_swatch(sym, canvas)
            .or_else(|| super::ColorTheme::Presentation.element_swatch(sym, canvas))
            .unwrap_or_else(|| palette.element_color(sym, canvas))
    };
    Color::from_rgba8(r, g, b, 0.94)
}

fn draw_group_bonds(
    frame: &mut Frame,
    point: impl Fn(usize) -> Option<Point>,
    bonds: impl Iterator<Item = (usize, usize, u8)>,
    accent: Color,
    radius: f32,
) -> Stroke<'static> {
    let stroke = Stroke::default()
        .with_color(Color { a: 0.84, ..accent })
        .with_width((radius * 0.26).clamp(0.9, 1.8));
    for (i, j, order) in bonds {
        let (Some(a), Some(b)) = (point(i), point(j)) else {
            continue;
        };
        let delta = b - a;
        let normal = Vector::new(-delta.y, delta.x)
            * ((radius * 0.5).clamp(1.3, 3.3) / a.distance(b).max(1.));
        let count = if matches!(order, 2 | 3) { order } else { 1 };
        for n in 0..count {
            let offset = normal * (f32::from(n) - f32::from(count - 1) * 0.5);
            frame.stroke(&Path::line(a + offset, b + offset), stroke);
        }
    }
    stroke
}

fn draw_group_atoms<'a>(
    frame: &mut Frame,
    (palette, canvas): (super::ColorTheme, super::CanvasTheme),
    points: &[Point],
    symbols: impl Iterator<Item = &'a str>,
    bonds: impl Iterator<Item = (usize, usize, u8)>,
    accent: Color,
    radius: f32,
) {
    let stroke = draw_group_bonds(frame, |i| points.get(i).copied(), bonds, accent, radius);
    for (sym, &point) in symbols.zip(points) {
        let circle = Path::circle(point, if sym == "H" { radius * 0.58 } else { radius });
        frame.fill(&circle, group_color(palette, canvas, sym));
        frame.stroke(&circle, stroke);
    }
}

fn draw_placement_ghost(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    state: &ViewportState,
    projection: Option<&Projection>,
    cursor: Point,
    accent: Color,
    dark: bool,
) {
    let dashed = dashed_stroke(Color { a: 0.82, ..accent }, 1.5, &[4.0, 3.0]);
    let alt = state.modifiers.alt();
    if vp.tool == Tool::Fragment {
        // Recheck the hit against the current projection, even if an orbit,
        // zoom or edit moved the atoms without a cursor event.
        let hit = projection
            .filter(|_| !alt)
            .and_then(|p| vp.pick_site(p, cursor));
        let placement = projection
            .filter(|_| hit.is_none())
            .map(|p| vp.compute_empty_placement(state, p, cursor, alt))
            .unwrap_or_default();
        let anchor = hit.map(|(_, site)| site.source).or(placement.snap_anchor);
        let label = vp.active_fragment.label();
        let mut top = cursor.y;
        let mut bottom = cursor.y;
        let tag = match vp.fragment_preview(state, anchor) {
            Err(reason) => format!("{reason} · Alt to place freely"),
            Ok(plan) => {
                let project = |pos| {
                    if let Some(projection) = projection {
                        let xyz = if let Some((_, site)) = hit {
                            add3(pos, site.offset.map(f64::from))
                        } else if anchor.is_some() {
                            pos
                        } else {
                            add3(placement.world, pos)
                        };
                        projection.project_world(xyz).0
                    } else {
                        // The first fragment establishes the origin.
                        let [x, y, _] = vp.camera.rotate_vec(pos);
                        let scale = 68. * vp.camera.zoom;
                        cursor + Vector::new(x as f32 * scale, -y as f32 * scale)
                    }
                };
                let points: Vec<_> = plan.atoms.iter().map(|&(_, xyz)| project(xyz)).collect();
                for &point in plan.contacts.iter().filter_map(|&site| points.get(site)) {
                    frame.stroke(&Path::line(project(plan.parent_pos), point), dashed);
                }
                draw_group_atoms(
                    frame,
                    (vp.color_theme, vp.canvas_theme),
                    &points,
                    plan.atoms.iter().map(|(sym, _)| *sym),
                    plan.bonds.iter().copied(),
                    accent,
                    7.,
                );
                for point in points {
                    top = top.min(point.y);
                    bottom = bottom.max(point.y);
                }
                if let Some(i) = anchor
                    && let Some(atom) = vp.structure.atoms.get(i)
                {
                    let action = vp.active_fragment.target_label_at(
                        i,
                        &atom.element,
                        !plan.removed.is_empty(),
                        vp.fragment_attach_site,
                    );
                    format!("{action} · Alt for free placement")
                } else if projection.is_none() {
                    format!("Place {label} at origin · Drag to rotate")
                } else {
                    let depth = vp.placement_depth();
                    let plane = if vp.selection.is_empty() {
                        "center"
                    } else {
                        "selection"
                    };
                    format!("Free {label} · {plane} {depth:+.2} Å · Alt+scroll for depth")
                }
            }
        };
        let x = (cursor.x - ghost_tag_width(&tag) * 0.5)
            .clamp(5., (frame.width() - ghost_tag_width(&tag) - 5.).max(5.));
        let y = if top >= 45. {
            top - 27.
        } else {
            (bottom + 27.).min(frame.height() - 15.)
        };
        draw_ghost_tag(frame, Point::new(x, y), &tag, dark);
        return;
    }
    if vp.tool == Tool::Atom && projection.is_none() {
        let mut top = cursor.y;
        let mut bottom = cursor.y;
        if let Ok(preview) = vp.structure.element_fragment_preview(
            vp.active_element,
            vp.active_geometry,
            ElementPlacement::EmptySpace([0.; 3]),
        ) {
            let scale = 68. * vp.camera.zoom;
            let points: Vec<Point> = preview
                .atoms
                .iter()
                .map(|(_, pos)| {
                    let [x, y, _] = vp.camera.rotate_vec(*pos);
                    cursor + Vector::new(x as f32 * scale, -y as f32 * scale)
                })
                .collect();
            draw_group_atoms(
                frame,
                (vp.color_theme, vp.canvas_theme),
                &points,
                preview.atoms.iter().map(|(sym, _)| sym.as_str()),
                preview.bonds.iter().copied(),
                accent,
                7.5,
            );
            for pt in points {
                top = top.min(pt.y);
                bottom = bottom.max(pt.y);
            }
        }
        let label = vp
            .active_geometry
            .fragment_preview(vp.active_element, false);
        let tag = format!(
            "Place {label} ({}) at origin · Drag to rotate",
            vp.active_geometry.short_label()
        );
        let x = (cursor.x - ghost_tag_width(&tag) * 0.5)
            .clamp(5., (frame.width() - ghost_tag_width(&tag) - 5.).max(5.));
        let y = if top >= 45. {
            top - 27.
        } else {
            (bottom + 27.).min(frame.height() - 15.)
        };
        draw_ghost_tag(frame, Point::new(x, y), &tag, dark);
        return;
    }

    let Some(projection) = projection else { return };

    let draw_element_preview = |frame: &mut Frame,
                                preview: &super::super::structure::ElementPreview,
                                offset: [f64; 3]|
     -> Option<Point> {
        let points: Vec<Point> = preview
            .atoms
            .iter()
            .map(|(_, xyz)| projection.project_world(add3(*xyz, offset)).0)
            .collect();
        let root = *points.first()?;
        if let Some(parent_xyz) = preview.parent_pos {
            let (p_scr, _) = projection.project_world(add3(parent_xyz, offset));
            if preview.parent_order == 2 {
                let d = root - p_scr;
                let len = d.x.hypot(d.y).max(1.);
                let n = Vector::new(-d.y / len, d.x / len) * 2.2;
                frame.stroke(&Path::line(p_scr + n, root + n), dashed);
                frame.stroke(&Path::line(p_scr - n, root - n), dashed);
            } else {
                frame.stroke(&Path::line(p_scr, root), dashed);
            }
        }
        let radius = (projection.pixels_per_angstrom(0.) as f32 * 0.28).clamp(5.0, 8.5);
        draw_group_atoms(
            frame,
            (vp.color_theme, vp.canvas_theme),
            &points,
            preview.atoms.iter().map(|(sym, _)| sym.as_str()),
            preview.bonds.iter().copied(),
            accent,
            radius,
        );
        Some(root)
    };

    if let Some((index, site)) = vp.pick_site(projection, cursor)
        && let Some(atom) = vp.structure.atoms.get(site.source)
        && let Some(xyz) = vp.atom_xyz(site.source)
        && let Some((a_scr, a_r, _)) = projection.atom_screen(index)
    {
        let hover_idx = site.source;
        let atom_xyz = add3(xyz, site.offset.map(f64::from));
        let mut tag_pos = Point::new(a_scr.x + 12.0, a_scr.y - 12.0);
        let number = hover_idx + 1;
        let element = &atom.element;
        let draw_attachment = |frame: &mut Frame, len: f64, radius: f32, alpha: f32| {
            let dir = vp.structure.best_open_valence_dir(hover_idx);
            let target = add3(atom_xyz, scale3(dir, len));
            let (point, _) = projection.project_world(target);
            frame.stroke(&Path::line(a_scr, point), dashed);
            frame.fill(&Path::circle(point, radius), Color { a: alpha, ..accent });
            point
        };
        let tag = match vp.tool {
            Tool::AddValence => {
                if vp
                    .structure
                    .remaining_valence(hover_idx)
                    .is_some_and(|r| r < 1)
                {
                    format!("{element} #{number} is valence-saturated")
                } else {
                    let len = Structure::ideal_attach_distance(element, "H", 1);
                    let point = draw_attachment(frame, len, 6.0, 0.24);
                    frame.stroke(
                        &Path::circle(point, 6.0),
                        Stroke::default().with_color(accent).with_width(1.4),
                    );
                    tag_pos = Point::new(point.x + 10.0, point.y - 10.0);
                    format!("+H on {element} #{number}")
                }
            }
            Tool::Atom if element == "H" && !alt => {
                let preview_label = vp.active_geometry.fragment_preview(vp.active_element, true);
                frame.fill(&Path::circle(a_scr, a_r + 4.5), Color { a: 0.22, ..accent });
                if let Ok(preview) = vp.structure.element_fragment_preview(
                    vp.active_element,
                    vp.active_geometry,
                    ElementPlacement::ReplaceHydrogen(hover_idx),
                ) && let Some(root) =
                    draw_element_preview(frame, &preview, site.offset.map(f64::from))
                {
                    tag_pos = Point::new(root.x + 12.0, root.y - 12.0);
                }
                format!("Replace H #{number} → {preview_label}")
            }
            Tool::Atom if alt => {
                if let Ok(preview) = vp.structure.element_fragment_preview(
                    vp.active_element,
                    vp.active_geometry,
                    ElementPlacement::ReplaceAtomInPlace(hover_idx),
                ) {
                    let _ = draw_element_preview(frame, &preview, site.offset.map(f64::from));
                }
                format!(
                    "Replace {element} #{number} → {} (adjusts H)",
                    vp.active_element
                )
            }
            Tool::Atom => {
                let order = vp.active_geometry.attach_bond_order(vp.active_element);
                match vp.structure.element_fragment_preview(
                    vp.active_element,
                    vp.active_geometry,
                    ElementPlacement::AttachToAtom(hover_idx),
                ) {
                    Err(reason) => reason,
                    Ok(preview) => {
                        let len =
                            Structure::ideal_attach_distance(element, vp.active_element, order);
                        if let Some(root) =
                            draw_element_preview(frame, &preview, site.offset.map(f64::from))
                        {
                            tag_pos = Point::new(root.x + 12.0, root.y - 12.0);
                        }
                        let label = vp.active_geometry.fragment_preview(vp.active_element, true);
                        format!("Attach {label} ({len:.2} Å) · Alt-click: replace")
                    }
                }
            }
            _ => return,
        };
        draw_ghost_tag(frame, tag_pos, &tag, dark);
        return;
    }

    if vp.tool == Tool::Atom {
        let placement = vp.compute_empty_placement(state, projection, cursor, alt);
        let (p_scr, _) = projection.project_world(placement.world);
        let (a_scr, _) = projection.project_world(placement.anchor_world);

        if placement.snap_anchor.is_none() {
            frame.stroke(
                &Path::line(a_scr, p_scr),
                Stroke {
                    style: canvas::Style::Solid(if dark {
                        Color::from_rgba8(148, 163, 184, 0.45)
                    } else {
                        Color::from_rgba8(100, 116, 139, 0.45)
                    }),
                    width: 1.1,
                    line_dash: LineDash {
                        segments: &[4.0, 4.0],
                        offset: 0,
                    },
                    ..Stroke::default()
                },
            );
        }

        let elem_placement = if let Some(snap_idx) = placement.snap_anchor {
            if vp
                .structure
                .atoms
                .get(snap_idx)
                .is_some_and(|a| a.element == "H")
            {
                ElementPlacement::ReplaceHydrogen(snap_idx)
            } else {
                ElementPlacement::AttachAtPos {
                    parent: snap_idx,
                    pos: placement.world,
                }
            }
        } else {
            ElementPlacement::EmptySpace(placement.world)
        };
        let ghost_anchor = if let Ok(preview) = vp.structure.element_fragment_preview(
            vp.active_element,
            vp.active_geometry,
            elem_placement,
        ) {
            draw_element_preview(frame, &preview, [0.; 3]).unwrap_or(p_scr)
        } else {
            frame.fill(&Path::circle(p_scr, 8.0), Color { a: 0.20, ..accent });
            frame.stroke(
                &Path::circle(p_scr, 8.0),
                Stroke::default().with_color(accent).with_width(1.4),
            );
            p_scr
        };

        let frag_label = vp
            .active_geometry
            .fragment_preview(vp.active_element, placement.snap_anchor.is_some());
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
                "Free {frag_label} · Depth {:+.2} Å · Alt+scroll to adjust",
                vp.placement_depth()
            )
        };
        draw_ghost_tag(
            frame,
            Point::new(ghost_anchor.x + 14.0, ghost_anchor.y - 14.0),
            &tag,
            dark,
        );
    }
}

/// A side view can put the next site directly beside an existing adsorbate.
/// Try the other side or the next line before covering a site or a measurement.
pub(super) fn site_tag_position(
    vp: &Viewport,
    base: Point,
    tag: &str,
    size: Size,
    projection: &Projection,
    measurement: Option<Rectangle>,
) -> Point {
    let width = ghost_tag_width(tag);
    let left = base.x - width - 12.;
    let mut candidates = Vec::with_capacity(12);
    for offset in [-16., -40., 16., 40., -64., -88.] {
        for x in [left, base.x + 12.] {
            let pos = Point::new(x, base.y + offset);
            let area = Rectangle::new(Point::new(x, pos.y - 10.), Size::new(width, 20.));
            if x >= 0.
                && area.y >= 0.
                && x + width <= size.width
                && area.y + area.height <= size.height
                && !measurement.is_some_and(|rect| rect.intersects(&area))
            {
                candidates.push(area);
            }
        }
    }
    // Picking usually projects only originals. Check the actual visible
    // images from the renderer, projecting each missing copy at most once.
    for (index, site) in projection.scene.geometry.sites.iter().enumerate() {
        if candidates.is_empty() {
            break;
        }
        if site.visible
            && let Some((center, radius, _)) = projection
                .atom_screen(index)
                .or_else(|| vp.project_site(projection, site))
        {
            candidates.retain(|area| !area.expand(radius + 2.).contains(center));
        }
    }
    if let Some(area) = candidates.first() {
        return Point::new(area.x, area.center_y());
    }
    // A crowded model may leave no clear rectangle. Keep measurements readable.
    let mut pos = Point::new(left, base.y - 16.);
    if let Some(rect) = measurement
        && rect.intersects(&ghost_tag_bounds(pos, tag))
    {
        pos.y = if rect.y >= 24. {
            rect.y - 14.
        } else {
            rect.y + rect.height + 14.
        };
    }
    pos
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

pub(super) fn ghost_tag_bounds(pos: Point, label: &str) -> Rectangle {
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

// Live poses are single-use. Draw the projected shapes directly in depth order
// instead of rasterizing a Retina image and uploading a new tile set each step.
fn draw_live_md(
    frame: &mut Frame,
    projection: &Projection,
    shapes: &[reshiki::scene::Primitive],
    dark: bool,
) {
    use iced::widget::canvas::gradient::Linear;
    use reshiki::document::Point as World;
    use reshiki::scene::Primitive;

    let screen = |p: &World| projection.screen(p.x, p.y);
    let scale = projection.px_per_unit;
    for shape in shapes {
        let (shape, alpha) = match shape {
            Primitive::Opacity { alpha, primitive } => (primitive.as_ref(), *alpha),
            _ => (shape, 1.),
        };
        let color = |[r, g, b]: [u8; 3]| Color::from_rgba8(r, g, b, alpha);
        let gradient = |from, to, stops: &[(f32, [u8; 3])]| {
            stops
                .iter()
                .fold(Linear::new(from, to), |g, &(offset, rgb)| {
                    g.add_stop(offset, color(rgb))
                })
        };
        match shape {
            Primitive::Sphere {
                center,
                radius,
                stops,
                outline,
                ..
            } => {
                let p = screen(center);
                let r = radius * scale;
                let light = Vector::new(r * 0.6, r * 0.8);
                let ball = Path::circle(p, r);
                frame.fill(&ball, gradient(p - light, p + light, stops));
                if let Some(edge) = outline {
                    let ink = Color {
                        a: alpha * edge.alpha,
                        ..color(edge.color)
                    };
                    frame.stroke(
                        &ball,
                        Stroke::default()
                            .with_color(ink)
                            .with_width(edge.width * scale),
                    );
                }
            }
            Primitive::ShadedQuad {
                corners,
                cap,
                from,
                to,
                stops,
                ..
            } => {
                let path = Path::new(|b| {
                    b.move_to(screen(&corners[0]));
                    for p in corners[1..].iter().chain(cap) {
                        b.line_to(screen(p));
                    }
                    b.close();
                });
                frame.fill(&path, gradient(screen(from), screen(to), stops));
            }
            Primitive::ShadedPolygon {
                points,
                from,
                to,
                stops,
                ..
            } => {
                let Some((first, rest)) = points.split_first() else {
                    continue;
                };
                let path = Path::new(|b| {
                    b.move_to(screen(first));
                    for p in rest {
                        b.line_to(screen(p));
                    }
                    b.close();
                });
                frame.fill(&path, gradient(screen(from), screen(to), stops));
            }
            Primitive::Wire {
                from,
                to,
                width,
                color: rgb,
                dash,
            } => {
                let line = Path::line(screen(from), screen(to));
                let pattern = [dash * scale, dash * scale];
                frame.stroke(
                    &line,
                    dashed_stroke(
                        color(*rgb),
                        width * scale,
                        if *dash > 0. { &pattern } else { &[] },
                    ),
                );
            }
            Primitive::Text {
                position,
                text,
                size,
                ..
            } => {
                draw_halo_label(frame, screen(position), text, size * scale, dark, true);
            }
            // The static renderer supplies the extra contour and halo passes.
            _ => {}
        }
    }
}

fn draw_halo_label(
    frame: &mut Frame,
    p: Point,
    text: &str,
    font_size: f32,
    dark: bool,
    light_halo: bool,
) {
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
    ]
    .into_iter()
    // Four cardinal strokes keep moving text readable. Add the diagonals
    // back on release without changing label positions or occlusion.
    .take(if light_halo { 4 } else { 8 })
    {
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

fn draw_polyhedra(frame: &mut Frame, vp: &Viewport<'_>, projection: &Projection) {
    let dark = vp.canvas_theme.is_dark();
    let mut faces: Vec<(f32, [Point; 3], Color, Color)> = Vec::new();
    for poly in vp.polyhedra.iter() {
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
            let (p0, z0) = projection.project_world(tri[0]);
            let (p1, z1) = projection.project_world(tri[1]);
            let (p2, z2) = projection.project_world(tri[2]);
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
    projection: &Projection,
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
        let (Some((p0, r0, _)), Some(xyz0)) = (projection.atom_screen(i), vp.atom_xyz(i)) else {
            continue;
        };
        // Max-normalized length (up to 1.1 Å) starting from atom's trajectory coordinates.
        let arrow_ang = (f_len / fmax) * 1.10;
        let tip_world = add3(xyz0, scale3(f, arrow_ang / f_len));
        let (p1, _) = projection.project_world(tip_world);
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
    let dots = Path::new(|builder| {
        let mut y = step * 0.5;
        while y < size.height {
            let mut x = step * 0.5;
            while x < size.width {
                builder.rectangle(Point::new(x - 0.75, y - 0.75), Size::new(1.5, 1.5));
                x += step;
            }
            y += step;
        }
    });
    frame.fill(&dots, color);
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

fn draw_miller_plane_preview(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    projection: &Projection,
    hkl: (i32, i32, i32),
    accent: Color,
    dark: bool,
) {
    let Some(poly3d) = vp.structure.miller_plane_polygon(hkl.0, hkl.1, hkl.2) else {
        return;
    };
    let pts: Vec<Point> = poly3d
        .iter()
        .map(|&p| projection.project_world(p).0)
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
        dashed_stroke(Color { a: 0.85, ..accent }, 1.8, &[5.0, 4.0])
            .with_line_join(LineJoin::Round),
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

fn draw_steric_clashes(frame: &mut Frame, vp: &Viewport<'_>, projection: &Projection) {
    let clashes = &vp.clashes;
    if clashes.is_empty() {
        return;
    }
    let warn = Color::from_rgba(0.88, 0.22, 0.22, 0.80);
    for (i, j, _) in clashes.iter().copied().take(16) {
        if let (Some((pa, ra, _)), Some((pb, rb, _))) =
            (projection.atom_screen(i), projection.atom_screen(j))
        {
            frame.stroke(&Path::line(pa, pb), dashed_stroke(warn, 2.0, &[3.0, 3.0]));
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

fn draw_adsorption_sites(frame: &mut Frame, vp: &Viewport<'_>, projection: &Projection) {
    use reshiki::materials3d::SurfaceSiteKind;

    for (_, site) in vp.visible_sites() {
        let (p, _) = projection.project_world(site.position);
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
        let r = if vp.pending_cluster.is_some() {
            if site.occupied { 2.5 } else { 3.5 }
        } else if site.occupied {
            4.2
        } else {
            5.8
        };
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

fn draw_reference_overlay(
    frame: &mut Frame,
    vp: &Viewport<'_>,
    overlay: &super::super::analyze::OverlayAlignment,
    projection: &Projection,
    dark: bool,
) {
    let bond_color = if dark {
        Color::from_rgba8(244, 114, 182, 0.72)
    } else {
        Color::from_rgba8(190, 24, 93, 0.68)
    };
    let node_fill = if dark {
        Color::from_rgba8(244, 114, 182, 0.28)
    } else {
        Color::from_rgba8(190, 24, 93, 0.22)
    };
    let dev_color = if dark {
        Color::from_rgba8(251, 191, 36, 0.75)
    } else {
        Color::from_rgba8(217, 119, 6, 0.75)
    };

    let show_h = vp.effective_show_hydrogens();
    let pts: Vec<_> = overlay
        .reference_in_current_frame
        .iter()
        .zip(&vp.structure.atoms)
        .map(|(&xyz, atom)| {
            (show_h || atom.element != "H").then(|| projection.project_world(xyz).0)
        })
        .collect();

    for b in &overlay.reference_bonds {
        if let (Some(&Some(pa)), Some(&Some(pb))) = (pts.get(b.a), pts.get(b.b)) {
            frame.stroke(
                &Path::line(pa, pb),
                Stroke::default()
                    .with_color(bond_color)
                    .with_width(2.2)
                    .with_line_cap(LineCap::Round),
            );
        }
    }

    for (i, (point, atom)) in pts.into_iter().zip(&vp.structure.atoms).enumerate() {
        let Some(p) = point else { continue };
        let r = if atom.element == "H" { 3.2 } else { 5.0 };
        frame.fill(&Path::circle(p, r), node_fill);
        frame.stroke(
            &Path::circle(p, r),
            Stroke::default().with_color(bond_color).with_width(1.4),
        );
        // Subtle dashed deviation connector when an atom shifted > 0.25 Å.
        if let (Some(&ref_xyz), Some(cur_xyz)) =
            (overlay.reference_in_current_frame.get(i), vp.atom_xyz(i))
            && len3(sub3(cur_xyz, ref_xyz)) > 0.25
            && let Some((cur_p, _, _)) = projection.atom_screen(i)
        {
            frame.stroke(
                &Path::line(cur_p, p),
                dashed_stroke(dev_color, 1.3, &[3.0, 2.5]),
            );
        }
    }
}

fn draw_sterimol_overlay(
    frame: &mut Frame,
    sterimol: &super::super::analyze::SterimolResult,
    projection: &Projection,
    accent: Color,
    dark: bool,
) {
    let draw_vec = |frame: &mut Frame, from: [f64; 3], to: [f64; 3], color: Color, label: &str| {
        let (p0, _) = projection.project_world(from);
        let (p1, _) = projection.project_world(to);
        let dx = p1.x - p0.x;
        let dy = p1.y - p0.y;
        let d = (dx * dx + dy * dy).sqrt();
        if d < 2.0 {
            return;
        }
        frame.stroke(
            &Path::line(p0, p1),
            Stroke::default()
                .with_color(color)
                .with_width(2.4)
                .with_line_cap(LineCap::Round),
        );
        let ux = dx / d;
        let uy = dy / d;
        let head = 8.0_f32;
        let side = 4.0_f32;
        let arrow = Path::new(|b| {
            b.move_to(p1);
            b.line_to(Point::new(
                p1.x - ux * head - uy * side,
                p1.y - uy * head + ux * side,
            ));
            b.line_to(Point::new(
                p1.x - ux * head + uy * side,
                p1.y - uy * head - ux * side,
            ));
            b.close();
        });
        frame.fill(&arrow, color);
        let label_pos = Point::new(p1.x + ux * 12.0, p1.y + uy * 12.0);
        draw_halo_label(frame, label_pos, label, 11.0, dark, false);
    };

    let b5_color = if dark {
        Color::from_rgb8(251, 191, 36)
    } else {
        Color::from_rgb8(217, 119, 6)
    };
    let b1_color = if dark {
        Color::from_rgb8(52, 211, 153)
    } else {
        Color::from_rgb8(5, 150, 105)
    };

    draw_vec(
        frame,
        sterimol.origin_xyz,
        sterimol.l_tip_xyz,
        accent,
        &format!("L {:.2} Å", sterimol.l_ang),
    );
    draw_vec(
        frame,
        sterimol.b5_base_xyz,
        sterimol.b5_tip_xyz,
        b5_color,
        &format!("B5 {:.2} Å", sterimol.b5_ang),
    );
    draw_vec(
        frame,
        sterimol.b1_base_xyz,
        sterimol.b1_tip_xyz,
        b1_color,
        &format!("B1 {:.2} Å", sterimol.b1_ang),
    );
}

pub(in super::super) fn neb_preview<'a>(
    reactant: Option<&'a Structure>,
    product: Option<&'a Structure>,
    image_owner: u64,
    neb_revision: u64,
) -> iced::Element<'a, super::super::Action> {
    iced::widget::canvas(NebPreview {
        reactant,
        product,
        image_owner,
        neb_revision,
    })
    .width(iced::Length::Fill)
    .height(82.)
    .into()
}

struct NebPreview<'a> {
    reactant: Option<&'a Structure>,
    product: Option<&'a Structure>,
    image_owner: u64,
    neb_revision: u64,
}

#[derive(Default)]
struct NebPreviewState {
    cache: canvas::Cache,
    key: std::cell::Cell<Option<(u64, u64, bool, Color)>>,
}

impl canvas::Program<super::super::Action> for NebPreview<'_> {
    type State = NebPreviewState;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        use super::{CanvasTheme, ColorTheme};
        let dark = crate::appearance::is_dark(theme);
        let accent = theme.palette().primary;
        let key = Some((self.image_owner, self.neb_revision, dark, accent));
        if state.key.replace(key) != key {
            state.cache.clear();
        }
        vec![state.cache.draw(renderer, bounds.size(), |frame| {
            let camera = self
                .reactant
                .or(self.product)
                .map(Camera3d::for_structure)
                .unwrap_or_default();
            let aligned = self
                .reactant
                .zip(self.product)
                .and_then(|(r, p)| super::super::ensemble::validate_and_align_endpoints(r, p).ok());
            let mut panes = [
                (self.reactant, None),
                (self.product, aligned.as_ref().map(|(_, p)| p)),
            ]
            .map(|(model, coords)| {
                let model = model?;
                let points: Vec<_> = model
                    .atoms
                    .iter()
                    .enumerate()
                    .map(|(i, atom)| {
                        let xyz = coords.and_then(|p| p.get(i)).copied().unwrap_or(atom.xyz);
                        let [x, y, _] = camera.rotate_vec(xyz);
                        Point::new(x as f32, -y as f32)
                    })
                    .collect();
                let extent = points
                    .iter()
                    .map(|&p| Rectangle::new(p, Size::ZERO))
                    .reduce(|a, b| a.union(&b))?;
                Some((model, points, extent))
            });

            // A common origin keeps stationary sites in place across the pair.
            // Incompatible files may have unrelated origins, so center them separately.
            if aligned.is_some()
                && let [Some((_, _, r)), Some((_, _, p))] = &mut panes
            {
                *r = r.union(p);
                *p = *r;
            }
            let width = (frame.width() - 8.) * 0.5;
            let size = Size::new(width - 1., frame.height() - 1.);
            let scale = panes
                .iter()
                .flatten()
                .fold(30_f32, |scale, (_, _, extent)| {
                    scale
                        .min((width - 20.) / extent.width.max(0.1))
                        .min((size.height - 20.) / extent.height.max(0.1))
                });
            let canvas = if dark {
                CanvasTheme::Dark
            } else {
                CanvasTheme::Light
            };
            let ink = theme.palette().text;
            for (pane, x) in panes.into_iter().zip([0.5, width + 8.5]) {
                let rect = Rectangle::new(Point::new(x, 0.5), size);
                let tile = Path::rounded_rectangle(rect.position(), size, 6.0.into());
                let border = Color { a: 0.20, ..ink };
                let Some((model, mut points, extent)) = pane else {
                    frame.stroke(&tile, dashed_stroke(border, 1., &[4., 3.]));
                    frame.fill_text(Text {
                        content: "Not set".into(),
                        position: rect.center(),
                        color: Color { a: 0.65, ..ink },
                        size: 11.0.into(),
                        align_x: iced::alignment::Horizontal::Center.into(),
                        align_y: iced::alignment::Vertical::Center,
                        ..Text::default()
                    });
                    continue;
                };
                frame.fill(&tile, Color { a: 0.055, ..accent });
                frame.stroke(&tile, Stroke::default().with_color(border).with_width(1.));
                for point in &mut points {
                    *point = rect.center() + (*point - extent.center()) * scale;
                }
                draw_group_atoms(
                    frame,
                    (ColorTheme::Presentation, canvas),
                    &points,
                    model.atoms.iter().map(|a| a.element.as_str()),
                    model.bonds.iter().map(|b| (b.a, b.b, b.order)),
                    accent,
                    (scale * 0.32).clamp(1.3, 6.),
                );
            }
        })]
    }
}
