//! Editing aids drawn over the document: handles, notices and badges, gesture outlines and hover, the erase cursor, the selection box and tilt bounds.

use crate::canvas::hit::{bond_target_with, bond_text_at, selection_hit_cached};
use crate::canvas::overlay::{ACCENT, ACCENT_STRONG, ACCENT_TINT};
use crate::canvas::{
    Camera, Gesture, Handle, MoleculeCanvas, SelectionBox, State, Tool, World, layered, markers,
    pick, rgb, selection,
};
use iced::widget::canvas::{self, Path, Stroke};
use iced::{Color, Point, Rectangle, Vector, keyboard, mouse};
use reshiki::arrows::{ArrowHandle, NodePart};
use reshiki::document::{Atom, Bond, Document};
use reshiki::graphics::{Graphic, GraphicKind, PathCommand, PathHandle, PathNodeType};
use reshiki::palette::{self, Hue, Palette, Row};
use reshiki::scientific::{AtomMark, MarkKind};
use reshiki::style::DrawingStyle;
use std::cell::RefCell;
use std::ops::ControlFlow;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BondChangeKind {
    Form,
    Break,
}

impl BondChangeKind {
    /// Shared document swatches for scheme overlays and reaction-path models.
    pub(crate) fn color(self) -> palette::Color {
        palette::Color::Palette(
            match self {
                Self::Form => Hue::Green,
                Self::Break => Hue::Red,
            },
            Row::Strong,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BondChangeMark {
    pub kind: BondChangeKind,
    pub atoms: [u64; 2],
    pub highlighted: bool,
}

const MAX_FORMING_ARC_HEIGHT: f32 = 24.;
const HIGHLIGHTED_MARK_WIDTH: f32 = 3.5;

impl BondChangeMark {
    pub(in crate::canvas) const FORMING_ARC_MARGIN: f32 =
        MAX_FORMING_ARC_HEIGHT + HIGHLIGHTED_MARK_WIDTH * 0.5;

    pub(in crate::canvas) fn forming_arc_height(distance: f32) -> f32 {
        (distance * 0.18).clamp(6., MAX_FORMING_ARC_HEIGHT)
    }
}

pub(crate) fn draw_bond_changes(
    frame: &mut layered::Frame<'_>,
    doc: &Document,
    marks: &[BondChangeMark],
    camera: Camera,
    bounds: Rectangle,
) {
    if marks.is_empty() {
        return;
    }
    let palette = Palette::in_mode(doc, frame.canvas_theme());
    for mark in marks {
        let [a, b] = mark.atoms;
        let (Some(from), Some(to)) = (doc.atom(a), doc.atom(b)) else {
            continue;
        };
        let from = camera.screen(from.position, bounds);
        let to = camera.screen(to.position, bounds);
        let delta = to - from;
        let mid = from + delta * 0.5;
        let mut stroke = Stroke::default()
            .with_color(rgb(palette.canonical(mark.kind.color())))
            .with_width(if mark.highlighted {
                HIGHLIGHTED_MARK_WIDTH
            } else {
                2.
            })
            .with_line_cap(canvas::LineCap::Round);
        let path = match mark.kind {
            BondChangeKind::Form => {
                let distance = delta.x.hypot(delta.y);
                if distance < 1. {
                    continue;
                }
                let normal = Vector::new(-delta.y, delta.x) / distance;
                // Bulge away from the bonds attached to these two atoms.
                let toward_drawing: f32 = doc
                    .bonds
                    .iter()
                    .filter(|bond| bond.order != 0)
                    .filter_map(|bond| {
                        match (mark.atoms.contains(&bond.a), mark.atoms.contains(&bond.b)) {
                            (true, false) => doc.atom(bond.b),
                            (false, true) => doc.atom(bond.a),
                            _ => None,
                        }
                    })
                    .map(|atom| {
                        let offset = camera.screen(atom.position, bounds) - mid;
                        offset.x * normal.x + offset.y * normal.y
                    })
                    .sum();
                let flip = toward_drawing > 0.01
                    || (toward_drawing.abs() <= 0.01
                        && (normal.y > 0. || (normal.y == 0. && normal.x > 0.)));
                // A quadratic arc peaks halfway from its chord to the control point.
                let bend = BondChangeMark::forming_arc_height(distance) * 2.;
                let control = mid + normal * if flip { -bend } else { bend };
                stroke.line_dash.segments = &[4., 4.];
                Path::new(|path| {
                    path.move_to(from);
                    path.quadratic_curve_to(control, to);
                })
            }
            BondChangeKind::Break => {
                let down = Vector::new(4.5, 4.5);
                let up = Vector::new(4.5, -4.5);
                Path::new(|path| {
                    path.move_to(mid - down);
                    path.line_to(mid + down);
                    path.move_to(mid - up);
                    path.line_to(mid + up);
                })
            }
        };
        frame.stroke(&path, stroke);
    }
}

enum HandleShape {
    Circle(f32),
    Ring(f32),
    Square,
    Diamond,
}

fn draw_handle(frame: &mut layered::Frame<'_>, point: Point, shape: HandleShape, chosen: bool) {
    let path = match shape {
        HandleShape::Circle(radius) | HandleShape::Ring(radius) => Path::circle(point, radius),
        HandleShape::Square => {
            Path::rectangle(point - Vector::new(4., 4.), iced::Size::new(8., 8.))
        }
        HandleShape::Diamond => Path::new(|builder| {
            builder.move_to(point - Vector::new(0., 5.));
            builder.line_to(point + Vector::new(5., 0.));
            builder.line_to(point + Vector::new(0., 5.));
            builder.line_to(point - Vector::new(5., 0.));
            builder.close();
        }),
    };
    if !matches!(shape, HandleShape::Ring(_)) {
        frame.fill(
            &path,
            if chosen {
                ACCENT
            } else if matches!(shape, HandleShape::Square) {
                ACCENT_TINT
            } else {
                Color::WHITE
            },
        );
    }
    frame.stroke(
        &path,
        Stroke::default()
            .with_width(if chosen { 2. } else { 1.5 })
            .with_color(ACCENT),
    );
}

fn draw_direction_line(frame: &mut layered::Frame<'_>, from: Point, to: Point) {
    frame.stroke(
        &Path::line(from, to),
        Stroke::default().with_width(1.).with_color(ACCENT),
    );
}

impl MoleculeCanvas<'_> {
    /// Reuse the scene being painted, including other molecules' captions and
    /// atom labels, instead of rebuilding the drawing for badge placement.
    pub(super) fn reserve_result_label_ink(
        &self,
        frame: &mut layered::Frame<'_>,
        scene: &[reshiki::scene::Primitive],
        camera: Camera,
        bounds: Rectangle,
    ) {
        if self
            .result_label
            .as_ref()
            .is_some_and(|label| !label.text.is_empty())
        {
            for obstacle in result_scene_label_bounds(scene, camera, bounds) {
                frame.reserve_overlay(obstacle);
            }
        }
    }

    pub(super) fn outdated_frames<'a>(
        &'a self,
        preview: &'a Document,
        state: &State,
    ) -> impl Iterator<Item = (World, World)> + 'a {
        let frames = (!self.outdated_models.is_empty() && std::ptr::eq(preview, self.doc))
            .then(|| state.scene.borrow_mut().model_frames(self.doc));
        self.outdated_models.iter().filter_map(move |atoms| {
            let (index, model) = preview.models.iter().enumerate().find(|(_, model)| {
                model.display != reshiki::models3d::Display::TwoD
                    && model.linked_atoms.as_slice() == *atoms
            })?;
            frames.as_ref().map_or_else(
                || reshiki::models3d::frame(preview, model),
                |frames| frames.main(index),
            )
        })
    }

    pub(super) fn draw_outdated_models(
        &self,
        state: &State,
        frame: &mut layered::Frame<'_>,
        preview: &Document,
        bounds: Rectangle,
    ) {
        let figures = self.outdated_figures.iter().filter_map(|id| {
            let g = preview.graphics.iter().find(|g| g.id == *id)?;
            let (lo, hi) = g.bounds();
            Some((lo, hi, g.path_animation.is_some()))
        });
        let models = self
            .outdated_frames(preview, state)
            .map(|(lo, hi)| (lo, hi, false));
        let viewport = Rectangle::with_size(bounds.size());
        let widths = std::cell::LazyCell::new(|| {
            ["Outdated · drawing changed", "Outdated", "!"]
                .map(|label| (label, crate::app::text_width(label, 12.) + 10.))
        });
        for (lo, hi, titled) in models.chain(figures) {
            let lo = self.camera.screen(lo, bounds);
            let hi = self.camera.screen(hi, bounds);
            let size = iced::Size::new(hi.x - lo.x, hi.y - lo.y);
            let Some(visible) = Rectangle::new(lo, size).intersection(&viewport) else {
                continue;
            };
            // White follows the canvas theme in the layered frame, so the
            // veil always has the paper's color, including on dark paper.
            frame.fill_rectangle(lo, size, Color::WHITE.scale_alpha(0.55));
            let Some(area) = outdated_badge_area(visible, lo.y, titled) else {
                continue;
            };
            if let Some((badge, label)) = outdated_badge(area, &*widths) {
                draw_badge(frame, badge, label.into(), false);
            } else {
                // A thumbnail or clipped sliver can be smaller than one glyph.
                let size = iced::Size::new(area.width.min(6.), area.height.min(6.));
                frame.reserve_overlay(Rectangle::new(area.position(), size));
                frame.fill_rectangle(area.position(), size, rgb([160, 50, 45]));
            }
        }
    }

    pub(super) fn draw_tube_bend_handle(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        let Some(bend) = self.tube_bend else {
            return;
        };
        let pivot = self.camera.screen(bend.pivot, bounds);
        let cross = Path::new(|path| {
            path.move_to(pivot - Vector::new(6., 0.));
            path.line_to(pivot + Vector::new(6., 0.));
            path.move_to(pivot - Vector::new(0., 6.));
            path.line_to(pivot + Vector::new(0., 6.));
        });
        frame.stroke(
            &cross,
            Stroke::default().with_width(1.).with_color(ACCENT_STRONG),
        );
        frame.fill(&Path::circle(pivot, 3.5), Color::WHITE);
        frame.fill(&Path::circle(pivot, 2.3), ACCENT_STRONG);
        let Some(grip) = bend.handle().filter(|_| bend.can_rotate) else {
            return;
        };
        let at = self.camera.screen(grip, bounds);
        if at.distance(pivot) < 0.01 {
            return;
        }
        let chosen = state
            .tube_bend_capture
            .is_some_and(|capture| capture.token == bend.token);
        let hovered = state
            .cursor
            .filter(|point| bounds.contains(*point))
            .is_some_and(|point| {
                let local = Point::new(point.x - bounds.x, point.y - bounds.y);
                bend.hit(self.camera.world(local, bounds), self.camera.world_len(10.))
            });
        // A light guide connects the fixed point to a separate hollow grip.
        // The marker remains on the last visible leg during invalid input.
        let offset = at - pivot;
        let length = offset.x.hypot(offset.y);
        let unit = offset / length;
        if length > 12. {
            frame.stroke(
                &Path::line(pivot + unit * 7., at - unit * 7.),
                Stroke::default()
                    .with_width(1.)
                    .with_color(if chosen || hovered {
                        ACCENT
                    } else {
                        ACCENT.scale_alpha(0.45)
                    }),
            );
        }
        if chosen || hovered {
            frame.fill(&Path::circle(at, 9.), ACCENT.scale_alpha(0.12));
        }
        draw_handle(frame, at, HandleShape::Ring(6.), chosen || hovered);
    }
    pub(super) fn draw_model_generation(
        &self,
        frame: &mut layered::Frame<'_>,
        bounds: Rectangle,
        now: iced::time::Instant,
    ) {
        let Some(generation) = self.model_generation else {
            return;
        };
        let Some(elapsed) = generation.elapsed(now) else {
            return;
        };
        let Some((lo, hi)) = reshiki::scene::selection_bounds(self.doc, generation.atoms) else {
            return;
        };
        let lo = self.camera.screen(lo, bounds) - Vector::new(8., 8.);
        let hi = self.camera.screen(hi, bounds) + Vector::new(8., 8.);
        frame.stroke(
            &Path::rectangle(lo, iced::Size::new(hi.x - lo.x, hi.y - lo.y)),
            Stroke::default().with_width(1.).with_color(ACCENT),
        );
        badge(
            frame,
            bounds,
            lo - Vector::new(14., 48.),
            format!(
                "{}… {} s · Esc cancels",
                generation.label,
                elapsed.as_secs()
            ),
            true,
        );
    }

    pub(super) fn draw_result_label(&self, frame: &mut layered::Frame<'_>, bounds: Rectangle) {
        let Some(label) = &self.result_label else {
            return;
        };
        let drawn = self.doc.abbreviation_render_copy();
        let mut charge_bounds = Vec::with_capacity(label.atom_labels.len());
        for (id, text) in &label.atom_labels {
            let Some(atom) = drawn.atom(*id).filter(|_| drawn.atom_visible(*id)) else {
                continue;
            };
            let width = crate::app::text_width(text, 11.) + 6.;
            let badge = result_charge_bounds(&drawn, atom, self.camera, bounds, width);
            charge_bounds.push(badge);
            frame.fill_rectangle(Point::new(badge.x, badge.y), badge.size(), ACCENT_TINT);
            frame.fill_text(canvas::Text {
                content: text.clone(),
                position: badge.center(),
                color: rgb([30, 100, 85]),
                size: 11.into(),
                font: iced::Font::with_name(reshiki::style::ui_font_family()),
                align_x: iced::widget::text::Alignment::Center,
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            });
        }
        if !label.text.is_empty()
            && let Some((lo, hi)) = reshiki::scene::selection_bounds(self.doc, &label.atoms)
        {
            let badge = result_energy_bounds(
                bounds,
                self.camera.screen(lo, bounds),
                self.camera.screen(hi, bounds),
                crate::app::text_width(&label.text, 12.) + 10.,
                &charge_bounds,
                frame.overlay_obstacles(),
            );
            draw_badge(frame, badge, label.text.clone(), true);
        }
    }

    pub(super) fn scientific_drawing(
        &self,
        kind: GraphicKind,
        modifiers: keyboard::Modifiers,
    ) -> reshiki::scientific::Drawing {
        reshiki::scientific::Drawing {
            kind,
            style: self.graphics.style.clone(),
            phase: self.graphics.phase,
            flipped: self.graphics.flipped,
            attach: self.graphics.attach,
            snap_orbitals: self.graphics.snap && !modifiers.alt(),
        }
    }

    /// Shift constrains a graphic; Option/Alt also frees an attached mark's orbit.
    pub(in crate::canvas) fn graphic_constrain(
        &self,
        kind: GraphicKind,
        modifiers: keyboard::Modifiers,
    ) -> bool {
        modifiers.shift()
            || self.graphics.constrain
            || (matches!(kind, GraphicKind::Symbol(_)) && modifiers.alt())
    }

    pub(super) fn draw_arrow_targets(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) {
        if !self.attaching_arrows(state.modifiers) {
            return;
        }
        let pointer = state
            .cursor
            .or(cursor.position())
            .map(|p| Point::new(p.x - bounds.x, p.y - bounds.y));
        let hovered = pointer.and_then(|p| {
            let paint = state.scene.borrow_mut().opacity(self.doc);
            reshiki::arrow_anchors::pick_with_paint(
                self.doc,
                self.camera.world(p, bounds),
                self.camera.world_len(pick::ARROW_TARGET_PICK_PX),
                paint,
            )
        });
        let drawn = self.doc.abbreviation_render_copy();
        for (target, color, radius, width) in [
            (self.arrows.source, ACCENT_STRONG, 10., 2.),
            (hovered.as_ref(), ACCENT, 8., 1.5),
        ] {
            if let Some((target, center)) =
                target.and_then(|t| t.center(self.doc).map(|center| (t, center)))
            {
                // Surround the actual label/dot group instead of painting a
                // small ring through the lone-pair dots at high zoom.
                let extent = match target {
                    reshiki::arrow_anchors::Pick::LonePair { atom, mark } => {
                        self.doc.atom(*atom).map(|a| {
                            let size = mark.size_pt.unwrap_or_else(|| {
                                a.text_style
                                    .as_ref()
                                    .map_or(self.doc.drawing_style.font_size_pt, |s| s.size_pt)
                                    * 0.75
                            });
                            reshiki::style::DEFAULT.world(size) * 0.35
                                + self.doc.drawing_style.line_width() * 0.5
                        })
                    }
                    reshiki::arrow_anchors::Pick::Atom(id) => self
                        .doc
                        .atom(*id)
                        .and_then(|a| reshiki::scene::atom_label_bounds(a, &drawn))
                        .map(|(lo, hi)| {
                            [lo, hi, World::new(lo.x, hi.y), World::new(hi.x, lo.y)]
                                .into_iter()
                                .map(|p| p.distance(center))
                                .fold(0., f32::max)
                        }),
                    _ => None,
                };
                let radius = extent.map_or(radius, |extent| {
                    (extent * self.camera.zoom + if radius > 8. { 6. } else { 3. }).max(radius)
                });
                frame.stroke(
                    &Path::circle(self.camera.screen(center, bounds), radius),
                    Stroke::default().with_width(width).with_color(color),
                );
            }
        }
    }

    pub(super) fn draw_orbital_target(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        let Tool::Graphic(kind @ reshiki::graphics::GraphicKind::Orbital(_)) = self.tool else {
            return;
        };
        let start = match state.gesture {
            Some(Gesture::Graphic { start, .. }) => start,
            None => {
                let Some(cursor) = state.cursor.filter(|cursor| bounds.contains(*cursor)) else {
                    return;
                };
                self.camera
                    .world(Point::new(cursor.x - bounds.x, cursor.y - bounds.y), bounds)
            }
            _ => return,
        };
        let drawing = self.scientific_drawing(kind, state.modifiers);
        if let Some(id) =
            drawing.orbital_target(self.doc, start, self.camera.world_len(pick::PICK_RADIUS_PX))
            && let Some(atom) = self.doc.atom(id)
        {
            let center = self.camera.screen(atom.position, bounds);
            frame.stroke(
                &Path::circle(center, 8.),
                Stroke::default().with_width(1.5).with_color(ACCENT),
            );
        }
    }

    /// The orbit and snap positions of an attached mark being dragged.
    pub(super) fn draw_mark_orbit(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        preview: &Document,
        bounds: Rectangle,
    ) {
        let (id, index) = match (&state.gesture, self.tool) {
            (Some(Gesture::AtomMark { id, index, .. }), _) => (*id, Some(*index)),
            // A new mark dragged out with the symbol tool is the one the
            // committed atom lacks.
            (Some(Gesture::Graphic { start, .. }), Tool::Graphic(GraphicKind::Symbol(_)))
                if self.graphics.attach =>
            {
                let Some(id) = self
                    .doc
                    .nearest(*start, self.camera.world_len(pick::PICK_RADIUS_PX))
                else {
                    return;
                };
                let old = self.doc.atom(id).map(|a| &a.marks);
                let index = preview.atom(id).and_then(|a| {
                    a.marks
                        .iter()
                        .position(|m| old.is_none_or(|old| !old.iter().any(|o| o.id == m.id)))
                });
                (id, index)
            }
            _ => return,
        };
        let Some((atom, mark)) = preview
            .atom(id)
            .and_then(|a| Some((a, a.marks.get(index?)?)))
        else {
            return;
        };
        // The guide and its dots are the committed placements, so the dragged
        // mark always sits on them; steps blocked by a bond are left out.
        let guide = orbit_guide(&state.orbit_guide, preview, atom, mark);
        let (runs, snaps) = &*guide;
        let path = Path::new(|b| {
            for run in runs {
                for (i, p) in run.iter().enumerate() {
                    let p = self.camera.screen(*p, bounds);
                    if i == 0 { b.move_to(p) } else { b.line_to(p) }
                }
            }
        });
        frame.stroke(
            &path,
            Stroke {
                line_dash: canvas::LineDash {
                    segments: &[3., 4.],
                    offset: 0,
                },
                ..Stroke::default()
                    .with_width(1.)
                    .with_color(Color { a: 0.5, ..ACCENT })
            },
        );
        for p in snaps {
            let p = self.camera.screen(*p, bounds);
            frame.fill(&Path::circle(p, 1.6), Color { a: 0.7, ..ACCENT });
        }
    }

    /// Where a drop would add a part to a cycle: the arc it joins lit up and
    /// a dashed accent box round the part; the badge names what it does.
    pub(super) fn draw_cycle_drop(
        &self,
        frame: &mut layered::Frame<'_>,
        target: Option<&reshiki::cycles::Target>,
        bounds: Rectangle,
    ) {
        let Some(target) = target else {
            return;
        };
        for arc in &target.arc {
            if let [first, rest @ ..] = arc.as_slice() {
                let path = Path::new(|b| {
                    b.move_to(self.camera.screen(*first, bounds));
                    for p in rest {
                        b.line_to(self.camera.screen(*p, bounds));
                    }
                });
                frame.stroke(
                    &path,
                    Stroke::default()
                        .with_width(6.)
                        .with_color(Color { a: 0.35, ..ACCENT })
                        .with_line_cap(canvas::LineCap::Round),
                );
            }
        }
        let (lo, hi) = target.ink;
        let a = self.camera.screen(lo, bounds);
        let b = self.camera.screen(hi, bounds);
        let path = Path::rounded_rectangle(
            Point::new(a.x - 6., a.y - 6.),
            iced::Size::new(b.x - a.x + 12., b.y - a.y + 12.),
            6.0.into(),
        );
        frame.fill(&path, Color { a: 0.12, ..ACCENT });
        frame.stroke(
            &path,
            Stroke {
                line_dash: canvas::LineDash {
                    segments: &[5., 3.],
                    offset: 0,
                },
                ..Stroke::default().with_width(1.4).with_color(ACCENT)
            },
        );
    }

    /// A ring round the joint a moving piece snaps to, and what releasing
    /// does: green where it seats, dashed amber where it needs an adapter or
    /// nothing fits.
    pub(super) fn draw_seat_hint(
        &self,
        frame: &mut layered::Frame<'_>,
        hint: Option<&super::SeatHint>,
        bounds: Rectangle,
    ) {
        let Some(hint) = hint else {
            return;
        };
        let (ring, tint, ink) = if hint.fits {
            ([34, 139, 84], [226, 244, 233], [22, 96, 56])
        } else {
            ([214, 140, 20], [253, 241, 214], [122, 76, 0])
        };
        let center = self.camera.screen(hint.at, bounds);
        let radius = (hint.radius * self.camera.zoom).max(8.) + 5.;
        let dash = [5., 3.];
        frame.stroke(
            &Path::circle(center, radius),
            Stroke {
                line_dash: canvas::LineDash {
                    segments: if hint.fits { &[] } else { &dash },
                    offset: 0,
                },
                ..Stroke::default().with_width(2.).with_color(rgb(ring))
            },
        );
        let width = crate::app::text_width(&hint.text, 12.) + 12.;
        let position = Point::new(
            (center.x + radius + 8.).clamp(4., (bounds.width - width - 4.).max(4.)),
            (center.y - 10.).clamp(4., (bounds.height - 30.).max(4.)),
        );
        let pill = Path::rounded_rectangle(position, iced::Size::new(width, 22.), 11.0.into());
        frame.reserve_overlay(Rectangle::new(position, iced::Size::new(width, 22.)));
        frame.fill(&pill, rgb(tint));
        frame.stroke(
            &pill,
            Stroke::default().with_width(1.).with_color(rgb(ring)),
        );
        frame.fill_text(canvas::Text {
            content: hint.text.clone(),
            position: position + Vector::new(6., 4.),
            color: rgb(ink),
            size: 12.into(),
            font: iced::Font::with_name(reshiki::style::ui_font_family()),
            ..Default::default()
        });
    }

    /// With Option held over a seated piece, outline what an Option-drag
    /// would pull out of its assembly, before the button goes down.
    pub(super) fn draw_pull_out(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
    ) {
        if self.doc.seats.is_empty()
            || !self.tool.selects()
            || state.gesture.is_some()
            || !state.modifiers.alt()
        {
            return;
        }
        let Some(p) = state.cursor.filter(|p| bounds.contains(*p)) else {
            return;
        };
        let at = self
            .camera
            .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
        let seated =
            |id: &u64| (self.doc.seats.iter()).any(|s| s.a.piece == *id || s.b.piece == *id);
        let hit: Vec<u64> = crate::canvas::hit::hit_selection(
            self.doc,
            at,
            self.camera.world_len(pick::PICK_RADIUS_PX),
        )
        .into_iter()
        .filter(seated)
        .collect();
        if hit.is_empty() {
            return;
        }
        // As the press resolves it: integral groups first, then the pull-out.
        let hit = self.doc.expand_integral_groups(&hit);
        let out = reshiki::equipment::solve::detached(self.doc, &hit);
        let Some((lo, hi)) = reshiki::scene::selection_bounds(self.doc, &out) else {
            return;
        };
        let (a, b) = (
            self.camera.screen(lo, bounds),
            self.camera.screen(hi, bounds),
        );
        let path = Path::rounded_rectangle(
            Point::new(a.x - 6., a.y - 6.),
            iced::Size::new(b.x - a.x + 12., b.y - a.y + 12.),
            6.0.into(),
        );
        frame.fill(&path, Color { a: 0.08, ..ACCENT });
        frame.stroke(
            &path,
            Stroke {
                line_dash: canvas::LineDash {
                    segments: &[5., 3.],
                    offset: 0,
                },
                ..Stroke::default().with_width(1.6).with_color(ACCENT)
            },
        );
    }

    pub(super) fn draw_editor_markers(
        &self,
        frame: &mut layered::Frame<'_>,
        preview: &Document,
        bounds: Rectangle,
    ) {
        // Editing aids stay out of the shared scene used by figure/Office export.
        for atom in reshiki::attachments::editor_markers(preview) {
            let center = self.camera.screen(atom.position, bounds);
            let stroke = Stroke::default().with_width(1.2).with_color(ACCENT);
            frame.stroke(&Path::circle(center, 4.), stroke);
            for delta in [Vector::new(6., 0.), Vector::new(0., 6.)] {
                frame.stroke(&Path::line(center - delta, center + delta), stroke);
            }
        }
        if let Tool::StretchBond { fixed, moving } = self.tool
            && let Some((a, b)) = preview.atom(fixed).zip(preview.atom(moving))
        {
            let a = self.camera.screen(a.position, bounds);
            let b = self.camera.screen(b.position, bounds);
            let stroke = Stroke::default().with_width(1.5).with_color(ACCENT);
            frame.stroke(&Path::line(a, b), stroke);
            frame.stroke(
                &Path::rectangle(a - Vector::new(4., 4.), iced::Size::new(8., 8.)),
                stroke,
            );
            frame.stroke(&Path::circle(b, 5.), stroke);
        }
    }

    pub(super) fn draw_arrow_handles(
        &self,
        frame: &mut layered::Frame<'_>,
        preview: &Document,
        selected: &[u64],
        bounds: Rectangle,
    ) {
        if selected.len() == 1
            && (self.tool.selects() || matches!(self.tool, Tool::Arrow | Tool::EditPoints))
        {
            for a in preview.arrows.iter().filter(|a| selected.contains(&a.id)) {
                // An arc's controls follow its sweep; only its diamond moves it.
                if let Some([departure, arrival]) = a.bezier_controls().filter(|_| !a.is_arc()) {
                    for (endpoint, control) in [(a.start, departure), (a.end, arrival)] {
                        draw_direction_line(
                            frame,
                            self.camera.screen(endpoint, bounds),
                            self.camera.screen(control, bounds),
                        );
                    }
                }
                for node in a.nodes.iter().filter(|_| !a.is_arc()) {
                    let anchor = self.camera.screen(node.point, bounds);
                    for control in node.controls {
                        draw_direction_line(frame, anchor, self.camera.screen(control, bounds));
                    }
                }
                for (handle, p) in a.handles().typed() {
                    if handle == ArrowHandle::Bend && !a.has_bend_handle() {
                        continue;
                    }
                    let p = self.camera.screen(p, bounds);
                    let shape = match handle {
                        ArrowHandle::Departure | ArrowHandle::Arrival => HandleShape::Square,
                        ArrowHandle::Bend => HandleShape::Diamond,
                        ArrowHandle::Start | ArrowHandle::End => HandleShape::Circle(4.),
                    };
                    draw_handle(frame, p, shape, false);
                }
                // Interior nodes look like pen-path nodes of the same type.
                for (index, p, part) in a.node_handles() {
                    let point = self.camera.screen(p, bounds);
                    let kind = (part == NodePart::Node)
                        .then(|| a.node_type(index))
                        .flatten();
                    let shape = match (part, kind) {
                        (NodePart::Node, Some(PathNodeType::Corner)) => HandleShape::Diamond,
                        (NodePart::Node, _) => HandleShape::Circle(4.5),
                        _ => HandleShape::Square,
                    };
                    let chosen = self.graphics.point == Some((a.id, index));
                    draw_handle(frame, point, shape, chosen);
                    if kind == Some(PathNodeType::Symmetric) {
                        frame.fill(
                            &Path::circle(point, 1.5),
                            if chosen { Color::WHITE } else { ACCENT },
                        );
                    }
                }
            }
        }
    }

    /// A selected piece's handles: diamonds to drag a part or a liquid's
    /// surface, circles to click through a part's states. Hovering one names
    /// its parameter and value.
    pub(super) fn draw_piece_handles(
        &self,
        frame: &mut layered::Frame<'_>,
        doc: &Document,
        selected: &[u64],
        state: &State,
        bounds: Rectangle,
    ) {
        use reshiki::equipment::solve::adjust;
        let dragged = match &state.gesture {
            Some(Gesture::PieceHandle { id, handle, .. }) => Some((*id, handle)),
            Some(_) => return,
            None => None,
        };
        if !self.tool.selects() {
            return;
        }
        for g in (doc.graphics.iter()).filter(|g| g.piece.is_some() && selected.contains(&g.id)) {
            for h in adjust::handles(g) {
                let at = self
                    .camera
                    .screen(World::new(h.at[0] as f32, h.at[1] as f32), bounds);
                let shape = if h.toggle {
                    // Leave flow marks visible beneath the toggle.
                    HandleShape::Ring(4.5)
                } else {
                    HandleShape::Diamond
                };
                let chosen = dragged.is_some_and(|(id, d)| {
                    id == g.id
                        && d.param == h.param
                        && d.part == h.part
                        && d.grip == h.grip
                        && d.tube_end == h.tube_end
                });
                draw_handle(frame, at, shape, chosen);
            }
        }
        let Some(c) = state
            .cursor
            .filter(|c| dragged.is_none() && !state.modifiers.alt() && bounds.contains(*c))
        else {
            return;
        };
        let local = Point::new(c.x - bounds.x, c.y - bounds.y);
        let p = self.camera.world(local, bounds);
        if let Some((id, h)) = self.piece_handle_at(p)
            && let Some(g) = self.doc.graphics.iter().find(|g| g.id == id)
        {
            let text = match h.grip {
                Some(reshiki::equipment::solve::hose::Grip::Middle) => "Hose · drag to bend".into(),
                Some(_) => "Hose end · drag onto a hose barb".into(),
                None => {
                    let how = if h.toggle { "click to switch" } else { "drag" };
                    let text = crate::app::equipment::value_text(g, &h.param, None);
                    format!("{text} · {how}")
                }
            };
            badge(frame, bounds, local, text, true);
        }
    }

    pub(super) fn draw_notices(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
        template_notice: &Option<(String, bool)>,
        chain_badge: &Option<(World, String, bool)>,
        rejection: &Option<reshiki::editing::RingRejection>,
    ) {
        if let Some((content, valid)) = template_notice {
            let position = Point::new(
                14.,
                (bounds.height - super::HINT_STRIP_HEIGHT_PX).max(0.) + 4.,
            );
            frame.reserve_overlay(Rectangle::new(
                position - Vector::new(5., 4.),
                iced::Size::new((bounds.width - 18.).max(1.), 25.),
            ));
            frame.fill_rectangle(
                position - Vector::new(5., 4.),
                iced::Size::new((bounds.width - 18.).max(1.), 25.),
                if *valid {
                    ACCENT_TINT
                } else {
                    rgb([253, 235, 233])
                },
            );
            frame.fill_text(canvas::Text {
                content: content.clone(),
                position,
                color: rgb(if *valid { [30, 100, 85] } else { [160, 50, 45] }),
                size: 12.into(),
                ..Default::default()
            });
        }
        if let Some((point, content, valid)) = chain_badge {
            badge(
                frame,
                bounds,
                self.camera.screen(*point, bounds),
                content.clone(),
                *valid,
            );
        }
        // A rejected ring shows where it would go, and why, at the pointer;
        // the status bar gets the full message if the user clicks anyway.
        if let (Some(rejection), Some(p)) = (rejection, state.cursor) {
            let error = rgb([182, 66, 61]);
            let pointer = Point::new(p.x - bounds.x, p.y - bounds.y);
            if let [first, rest @ ..] = rejection.outline.as_slice() {
                let path = Path::new(|b| {
                    b.move_to(self.camera.screen(*first, bounds));
                    for point in rest {
                        b.line_to(self.camera.screen(*point, bounds));
                    }
                    b.close();
                });
                frame.fill(&path, Color::from_rgba8(182, 66, 61, 0.08));
                frame.stroke(&path, Stroke::default().with_width(2.).with_color(error));
            }
            let marker = rejection
                .atom
                .and_then(|id| self.doc.atom(id))
                .map(|a| self.camera.screen(a.position, bounds))
                .or(rejection.outline.is_empty().then_some(pointer));
            if let Some(center) = marker {
                frame.stroke(
                    &Path::circle(center, 10.),
                    Stroke::default().with_width(2.).with_color(error),
                );
            }
            badge(frame, bounds, pointer, rejection.label.clone(), false);
        }
    }

    pub(super) fn draw_edit_points(
        &self,
        frame: &mut layered::Frame<'_>,
        preview: &Document,
        selected: &[u64],
        bounds: Rectangle,
    ) {
        let edit_points = self.tool == Tool::EditPoints;
        if !edit_points && self.tool != Tool::Graphic(GraphicKind::Path) {
            return;
        }
        if edit_points {
            for indicator in reshiki::atom_labels::indicators(preview)
                .into_iter()
                .filter(|i| i.owner.selected(selected) && i.owner.drawn(preview))
            {
                if let Some(anchor) = indicator.owner.anchor(preview) {
                    let center = self.camera.screen(indicator.center, bounds);
                    frame.stroke(
                        &Path::line(self.camera.screen(anchor, bounds), center),
                        Stroke::default().with_color(rgb([120, 170, 155])),
                    );
                    draw_handle(frame, center, HandleShape::Circle(4.), false);
                }
            }
            for a in preview
                .atoms
                .iter()
                .filter(|a| selected.contains(&a.id) && preview.atom_drawn(a.id))
            {
                // A hidden charge has no handle, so it keeps its place.
                for m in a
                    .marks
                    .iter()
                    .filter(|m| reshiki::scientific::mark_drawn(preview, a, m))
                {
                    let center = self
                        .camera
                        .screen(a.position.offset(m.offset.x, m.offset.y), bounds);
                    frame.stroke(
                        &Path::line(self.camera.screen(a.position, bounds), center),
                        Stroke::default().with_color(rgb([120, 170, 155])),
                    );
                    draw_handle(frame, center, HandleShape::Circle(4.), false);
                }
            }
            for unit in preview
                .generic
                .repeats
                .iter()
                .filter(|u| selected.iter().any(|id| u.drawn_with(*id)))
            {
                if let Some((lo, hi)) = unit.label_box(preview) {
                    // The leader runs from the bracket corner the label follows.
                    let moved = unit.label_offset.unwrap_or_default();
                    let corner = lo.offset(-4. - moved.x, -4. - moved.y);
                    let center = self
                        .camera
                        .screen(World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.), bounds);
                    frame.stroke(
                        &Path::line(self.camera.screen(corner, bounds), center),
                        Stroke::default().with_color(rgb([120, 170, 155])),
                    );
                    draw_handle(frame, center, HandleShape::Circle(4.), false);
                }
            }
        }
        for graphic in preview.graphics.iter().filter(|g| {
            selected.contains(&g.id)
                && g.panel.is_none()
                && g.cycle.is_none()
                && g.kind != reshiki::graphics::GraphicKind::Piece
                && !g.is_icon()
        }) {
            if let Some(handles) = graphic.path_handles() {
                self.draw_path_handles(frame, graphic, handles, bounds, edit_points);
            } else if edit_points {
                self.draw_graphic_points(frame, graphic, bounds);
            }
        }
    }

    fn draw_path_handles(
        &self,
        frame: &mut layered::Frame<'_>,
        graphic: &Graphic,
        handles: Vec<PathHandle>,
        bounds: Rectangle,
        controls: bool,
    ) {
        if controls {
            let mut anchor = World::default();
            for command in graphic.commands() {
                if let PathCommand::Cubic(a, b, end) = command {
                    for (from, to) in [(anchor, a), (end, b)] {
                        draw_direction_line(
                            frame,
                            self.camera.screen(from, bounds),
                            self.camera.screen(to, bounds),
                        );
                    }
                    anchor = end;
                } else if let Some(point) = command.points().last() {
                    anchor = *point;
                }
            }
        }
        let mut node_types = graphic.path_node_types().unwrap_or_default().into_iter();
        for handle in handles.into_iter().filter(|h| controls || h.node) {
            let point = self.camera.screen(handle.point, bounds);
            let node_type = handle
                .node
                .then(|| node_types.next().unwrap_or(PathNodeType::Corner));
            let shape = match node_type {
                Some(PathNodeType::Corner) => HandleShape::Diamond,
                Some(_) => HandleShape::Circle(4.5),
                None => HandleShape::Square,
            };
            let chosen = self.graphics.point == Some((graphic.id, handle.index));
            draw_handle(frame, point, shape, chosen);
            if node_type == Some(PathNodeType::Symmetric) {
                frame.fill(
                    &Path::circle(point, 1.5),
                    if chosen { Color::WHITE } else { ACCENT },
                );
            }
        }
    }

    fn draw_graphic_points(
        &self,
        frame: &mut layered::Frame<'_>,
        graphic: &Graphic,
        bounds: Rectangle,
    ) {
        if graphic.kind == GraphicKind::Arc {
            for p in graphic.edit_points() {
                draw_handle(
                    frame,
                    self.camera.screen(p, bounds),
                    HandleShape::Circle(5.0),
                    false,
                );
            }
            return;
        }
        let mut anchor = World::default();
        for c in graphic.commands() {
            let points = c.points();
            if let PathCommand::Cubic(a, b, end) = c {
                for (from, to) in [(anchor, a), (b, end)] {
                    draw_direction_line(
                        frame,
                        self.camera.screen(from, bounds),
                        self.camera.screen(to, bounds),
                    );
                }
                anchor = end;
            } else if let Some(p) = points.last() {
                anchor = *p;
            }
            for p in points {
                draw_handle(
                    frame,
                    self.camera.screen(p, bounds),
                    HandleShape::Circle(4.0),
                    false,
                );
            }
        }
    }

    pub(super) fn draw_gesture_overlay(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> ControlFlow<()> {
        if let Some(p) = state.cursor {
            let p = Point::new(p.x - bounds.x, p.y - bounds.y);
            if let Some(Gesture::Draw {
                start, id, text, ..
            }) = &state.gesture
            {
                let origin = id
                    .and_then(|id| self.doc.atom(id).map(|a| a.position))
                    .unwrap_or(*start);
                let target = state.scene.borrow_mut().bond_target(
                    self.doc,
                    (origin, self.camera.world(p, bounds)),
                    (*id, *text),
                    12. / self.camera.zoom,
                    self.bond_drawing.unconstrained(state.modifiers.alt()),
                    self.tool,
                );
                let Ok(target) = target else {
                    // A refused caption owns the drop: do not draw a fallback
                    // snapped bond through it or toward a different atom.
                    return ControlFlow::Break(());
                };
                if let Some(text) = target.text {
                    markers::Markers::text_hover(self.doc, text, frame, self.camera, bounds);
                }
            }
            match &state.gesture {
                Some(Gesture::Draw { start, id, .. })
                    if self.tool.bond_preset().is_none()
                        && self.tool != Tool::Arrow
                        && self.tool != Tool::Atom =>
                {
                    let origin = id
                        .and_then(|id| self.doc.atom(id).map(|a| a.position))
                        .unwrap_or(*start);
                    let end = self.camera.world(p, bounds);
                    // A preview exists only during an actual drag, never while idle.
                    if start.distance(end) < self.camera.world_len(pick::DRAG_SLOP_PX) {
                        return ControlFlow::Break(());
                    }
                    let end = if self.tool == Tool::Arrow {
                        end
                    } else {
                        bond_target_with(
                            self.doc,
                            origin,
                            end,
                            *id,
                            12.0 / self.camera.zoom,
                            self.bond_drawing.unconstrained(state.modifiers.alt()),
                        )
                        .0
                    };
                    frame.stroke(
                        &Path::line(
                            self.camera.screen(origin, bounds),
                            self.camera.screen(end, bounds),
                        ),
                        Stroke::default().with_width(2.0).with_color(ACCENT),
                    );
                }
                Some(Gesture::Lasso { points }) => {
                    if let Some(first) = points.first() {
                        let path = Path::new(|b| {
                            b.move_to(self.camera.screen(*first, bounds));
                            for point in points.iter().skip(1) {
                                b.line_to(self.camera.screen(*point, bounds));
                            }
                            b.line_to(p);
                            b.close();
                        });
                        frame.fill(&path, Color { a: 0.08, ..ACCENT });
                        frame.stroke(&path, Stroke::default().with_color(ACCENT));
                    }
                }
                Some(Gesture::Select { start }) => {
                    let a = self.camera.screen(*start, bounds);
                    let lo = Point::new(a.x.min(p.x), a.y.min(p.y));
                    let size = iced::Size::new((a.x - p.x).abs(), (a.y - p.y).abs());
                    frame.fill_rectangle(lo, size, Color { a: 0.08, ..ACCENT });
                    frame.stroke(
                        &Path::rectangle(lo, size),
                        Stroke::default().with_color(ACCENT),
                    );
                }
                None if cursor.is_over(bounds) && self.tool != Tool::Erase => {
                    let point = self.camera.world(p, bounds);
                    if self.tool.bonds_from_text()
                        && let Some(text) = bond_text_at(
                            self.doc,
                            point,
                            self.camera.world_len(pick::PICK_RADIUS_PX),
                        )
                    {
                        if reshiki::atom_text::text_atom_refusal(self.doc, text).is_none() {
                            markers::Markers::text_hover(
                                self.doc,
                                text,
                                frame,
                                self.camera,
                                bounds,
                            );
                        }
                        return ControlFlow::Continue(());
                    }
                    let picked = selection_hit_cached(
                        self.doc,
                        point,
                        self.camera.world_len(pick::PICK_RADIUS_PX),
                        &mut state.scene.borrow_mut(),
                    );
                    if self.tool.selects()
                        && picked.model().is_some_and(|id| {
                            reshiki::models3d::model_of(self.doc, id).is_some_and(|model| {
                                model.display == reshiki::models3d::Display::Both
                            })
                        })
                    {
                        return ControlFlow::Continue(());
                    }
                    let mut hit = picked.ids;
                    if self.tool.selects() && hit.is_empty() {
                        hit = state
                            .scene
                            .borrow_mut()
                            .ring_at(self.doc, point)
                            .unwrap_or_default();
                    }
                    // The hover shows what a click selects: the whole object,
                    // or inside a selected one the piece under the pointer.
                    if self.tool.selects() && !state.modifiers.alt() {
                        hit = if state.modifiers.shift() {
                            self.doc.expand_groups(&hit)
                        } else {
                            self.doc.click_selection(self.drawing_selected(), &hit)
                        };
                    }
                    if !hit.is_empty() {
                        let markers = state.scene.borrow_mut().hover_markers(self.doc, hit);
                        markers.draw(frame, self.camera, bounds, false);
                    }
                }
                _ => {}
            }
        }
        ControlFlow::Continue(())
    }

    pub(super) fn draw_erase_cursor(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) {
        if self.tool == Tool::Erase
            && cursor.is_over(bounds)
            && let Some(p) = state.cursor
        {
            frame.stroke(
                &Path::circle(Point::new(p.x - bounds.x, p.y - bounds.y), 7.),
                Stroke::default()
                    .with_width(1.)
                    .with_color(rgb([180, 66, 66])),
            );
        }
    }

    pub(super) fn draw_selection(
        &self,
        frame: &mut layered::Frame<'_>,
        state: &State,
        bounds: Rectangle,
        selection: super::SelectionPreview<'_>,
    ) {
        let super::SelectionPreview {
            document: preview,
            ids: selected,
            translation: cached,
            figure_camera,
            artwork_offset,
            memo,
            ink: rotation_ink,
        } = selection;
        if let Some(target) = self.graphics.table_cell
            && let Some(graphic) = preview.graphics.iter().find(|g| g.id == target.table)
            && let Some(cell) = graphic
                .table
                .as_ref()
                .and_then(|table| table.cell(target.cell))
            && let Some(cell_frame) = cell.frame(graphic)
        {
            let offset = cached
                .filter(|_| selected.contains(&target.table))
                .unwrap_or_default();
            let corners = cell_frame
                .corners()
                .map(|p| self.camera.screen(p.offset(offset.x, offset.y), bounds));
            let path = Path::new(|p| {
                p.move_to(corners[0]);
                for corner in &corners[1..] {
                    p.line_to(*corner);
                }
                p.close();
            });
            frame.stroke(
                &path,
                Stroke {
                    line_dash: canvas::LineDash {
                        segments: &[4., 3.],
                        offset: 0,
                    },
                    ..Stroke::default().with_width(1.5).with_color(ACCENT)
                },
            );
        }
        if self.reviewing_pair {
            let drawn = preview.abbreviation_render_copy();
            for atom in selected.iter().filter_map(|id| preview.atom(*id)) {
                let (lo, hi) = reshiki::scene::atom_label_ink_bounds(atom, &drawn)
                    .unwrap_or((atom.position, atom.position));
                let lo = self.camera.screen(lo, bounds);
                let hi = self.camera.screen(hi, bounds);
                let size =
                    iced::Size::new((hi.x - lo.x + 8.).max(16.), (hi.y - lo.y + 8.).max(16.));
                let center = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
                frame.stroke(
                    &Path::rounded_rectangle(
                        center - Vector::new(size.width / 2., size.height / 2.),
                        size,
                        5.into(),
                    ),
                    Stroke::default().with_width(2.5).with_color(ACCENT),
                );
            }
            return;
        }
        if self.tool.selects() && self.optimizer.is_none() {
            if !selected.is_empty()
                && (!preview.graphics.is_empty()
                    || !preview.arrows.is_empty()
                    || !preview.groups.is_empty())
            {
                let outlines = if artwork_offset.is_some() {
                    state
                        .scene
                        .borrow_mut()
                        .object_outlines(self.doc, selected, self.key_object)
                } else if let Some(memo) = memo {
                    memo.object_outlines(selected, self.key_object)
                } else {
                    markers::Markers::object_outlines_with_key(preview, selected, self.key_object)
                        .into()
                };
                if outlines.has_object_outlines() {
                    let offset = artwork_offset.unwrap_or_default();
                    let camera = Camera {
                        center: self.camera.center.offset(-offset.x, -offset.y),
                        ..self.camera
                    };
                    state
                        .object_outlines
                        .borrow_mut()
                        .draw_markers(frame, outlines, camera, bounds);
                }
            }
            if let Some(camera) = figure_camera
                && let Some(geometry) = &state.scene.borrow().moved_geometry
            {
                geometry.draw_outline(frame, camera);
                return;
            }
            if let Some(id) = self.active_model_view(state) {
                let outline = if std::ptr::eq(preview, self.doc) {
                    state
                        .scene
                        .borrow_mut()
                        .model_outline(self.doc, id, self.camera, bounds)
                } else {
                    SelectionBox::model_view(preview, id, self.camera, bounds)
                };
                if let Some(selection) = outline {
                    selection.draw(frame, 0.);
                }
                return;
            }
            if let (Some(Gesture::Transform(drag)), Some(p)) = (&state.gesture, state.cursor)
                && matches!(drag.handle, Handle::Rotate)
            {
                let end = self
                    .camera
                    .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
                let angle = drag.values(end, state.modifiers.shift()).1;
                drag.selection
                    .rotating_preview(preview, selected, angle)
                    .draw(frame, angle);
                let [readout, hint] = selection::rotation_readout(angle);
                let ink: Vec<_> = rotation_ink
                    .iter()
                    .map(|(lo, hi)| {
                        let lo = self.camera.screen(*lo, bounds);
                        let hi = self.camera.screen(*hi, bounds);
                        Rectangle::new(lo, iced::Size::new(hi.x - lo.x, hi.y - lo.y))
                    })
                    .collect();
                let plate = selection::rotation_readout_bounds(
                    Point::new(p.x - bounds.x, p.y - bounds.y),
                    bounds.size(),
                    &ink,
                );
                let position = plate.position() + Vector::new(4., 3.);
                frame.reserve_overlay(plate);
                frame.fill_rectangle(plate.position(), plate.size(), Color::WHITE);
                frame.fill_text(canvas::Text {
                    content: readout,
                    position,
                    color: rgb([30, 100, 85]),
                    size: 12.into(),
                    ..Default::default()
                });
                frame.fill_text(canvas::Text {
                    content: hint,
                    position: position + Vector::new(0., 17.),
                    color: rgb([92, 102, 112]),
                    size: 11.into(),
                    ..Default::default()
                });
            } else {
                let selection = if let Some(translation) = cached {
                    state
                        .scene
                        .borrow_mut()
                        .selection(self.doc, selected, self.camera, bounds)
                        .map(|selection| selection.translated(translation))
                } else {
                    SelectionBox::new(preview, selected, self.camera, bounds)
                };
                if let Some(selection) = selection {
                    selection.draw(frame, 0.0);
                    if self.reaction_preview.is_some() {
                        // Role captions sit below the dashed previews, near the
                        // horizontal selection edges and their resize handles.
                        let [top, right, bottom, left] = selection.drawn_edge_centers();
                        for y in [top.y, bottom.y] {
                            frame.reserve_overlay(Rectangle::new(
                                Point::new(left.x - 4., y - 4.),
                                iced::Size::new(right.x - left.x + 8., 8.),
                            ));
                        }
                    }
                }
            }
            if let (Some(Gesture::Transform(drag)), Some(p)) = (&state.gesture, state.cursor)
                && let Handle::Edge(i) = drag.handle
            {
                let end = self
                    .camera
                    .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
                let (scale, _) = drag.values(end, false);
                let position = Point::new(
                    (p.x - bounds.x + 16.).clamp(4., (bounds.width - 120.).max(4.)),
                    (p.y - bounds.y + 18.).clamp(4., (bounds.height - 28.).max(4.)),
                );
                frame.reserve_overlay(Rectangle::new(
                    position - Vector::new(4., 3.),
                    iced::Size::new(116., 23.),
                ));
                frame.fill_rectangle(
                    position - Vector::new(4., 3.),
                    iced::Size::new(116., 23.),
                    Color::WHITE,
                );
                frame.fill_text(canvas::Text {
                    content: format!(
                        "{} {:.0}%",
                        if i.is_multiple_of(2) {
                            "Height"
                        } else {
                            "Width"
                        },
                        scale * 100.
                    ),
                    position,
                    color: rgb([30, 100, 85]),
                    size: 12.into(),
                    ..Default::default()
                });
            }
        }
    }

    pub(super) fn draw_tilt_bounds(
        &self,
        frame: &mut layered::Frame<'_>,
        preview: &Document,
        selected: &[u64],
        bounds: Rectangle,
    ) {
        if self.tool != Tool::Tilt {
            return;
        }
        let line = reshiki::scene::ring_line_atoms(preview, selected);
        let ids = line.as_deref().unwrap_or(selected);
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(preview, ids) {
            let lo = self.camera.screen(lo, bounds);
            let hi = self.camera.screen(hi, bounds);
            frame.stroke(
                &Path::rectangle(
                    Point::new(lo.x - 7., lo.y - 7.),
                    iced::Size::new(hi.x - lo.x + 14., hi.y - lo.y + 14.),
                ),
                Stroke::default()
                    .with_width(1.)
                    .with_color(rgb([65, 136, 119])),
            );
        }
    }
}

fn result_charge_bounds(
    doc: &Document,
    atom: &Atom,
    camera: Camera,
    bounds: Rectangle,
    width: f32,
) -> Rectangle {
    let direction = result_label_direction(doc, atom);
    let half = Vector::new(width / 2., 7.5);
    let center = camera.screen(atom.position, bounds);
    let mut offset = 0.55 * doc.drawing_style.bond_length_world * camera.zoom;
    // Give the badge enough room to clear the element symbol at any zoom.
    if let Some((lo, hi)) = reshiki::scene::atom_label_ink_bounds(atom, doc) {
        let corner = World::new(
            if direction.x < 0. { lo.x } else { hi.x },
            if direction.y < 0. { lo.y } else { hi.y },
        );
        let edge = camera.screen(corner, bounds) - center;
        let clearance = edge.x * direction.x
            + edge.y * direction.y
            + half.x * direction.x.abs()
            + half.y * direction.y.abs()
            + 2.;
        offset = offset.max(clearance);
    }
    Rectangle::new(
        center + direction * offset - half,
        iced::Size::new(width, 15.),
    )
}

/// Label runs are individual obstacles: an empty gap between captions or
/// badges must stay available. Group the glyphs of each text run so the search
/// scales with labels rather than with every character in the drawing.
fn result_scene_label_bounds(
    scene: &[reshiki::scene::Primitive],
    camera: Camera,
    bounds: Rectangle,
) -> Vec<Rectangle> {
    let mut labels = Vec::new();
    for primitive in scene {
        if let reshiki::scene::Primitive::Clip {
            corners,
            primitives,
        } = primitive
        {
            let corners = corners.map(|p| camera.screen(p, bounds));
            let clip = corners.iter().fold(
                Rectangle::new(corners[0], iced::Size::ZERO),
                |bounds, point| bounds.union(&Rectangle::new(*point, iced::Size::ZERO)),
            );
            labels.extend(
                result_scene_label_bounds(primitives, camera, bounds)
                    .into_iter()
                    .filter_map(|label| label.intersection(&clip)),
            );
            continue;
        }
        if let Some((lo, hi)) = reshiki::scene::label_ink_boxes(std::slice::from_ref(primitive))
            .into_iter()
            .reduce(|(lo, hi), (a, b)| {
                (
                    World::new(lo.x.min(a.x), lo.y.min(a.y)),
                    World::new(hi.x.max(b.x), hi.y.max(b.y)),
                )
            })
        {
            let lo = camera.screen(lo, bounds);
            let hi = camera.screen(hi, bounds);
            labels.push(Rectangle::new(
                lo,
                iced::Size::new(hi.x - lo.x, hi.y - lo.y),
            ));
        }
    }
    labels
}

/// Prefer below the charges, then search the free horizontal intervals at each
/// visible obstacle edge. Off-canvas portions do not close otherwise free gaps,
/// and even a fully occupied canvas gets an on-canvas fallback.
fn result_energy_bounds(
    bounds: Rectangle,
    lo: Point,
    hi: Point,
    width: f32,
    charges: &[Rectangle],
    labels: &[Rectangle],
) -> Rectangle {
    const GAP: f32 = 4.;
    let viewport = Rectangle::with_size(bounds.size());
    let margin_x = GAP.min(bounds.width / 2.);
    let margin_y = GAP.min(bounds.height / 2.);
    let size = iced::Size::new(
        width.min((bounds.width - 2. * margin_x).max(0.)),
        24_f32.min((bounds.height - 2. * margin_y).max(0.)),
    );
    let max_x = (bounds.width - size.width - margin_x).max(margin_x);
    let max_y = (bounds.height - size.height - margin_y).max(margin_y);
    let visible_charges: Vec<_> = charges
        .iter()
        .filter_map(|charge| charge.intersection(&viewport))
        .collect();
    let preferred = Point::new(
        lo.x - 5.,
        visible_charges
            .iter()
            .map(|badge| badge.y + badge.height + GAP)
            .fold(hi.y + 14., f32::max),
    );
    let initial = Rectangle::new(
        Point::new(
            preferred.x.clamp(margin_x, max_x),
            preferred.y.clamp(margin_y, max_y),
        ),
        size,
    );
    let molecule = Rectangle::new(lo, iced::Size::new(hi.x - lo.x, hi.y - lo.y));
    let mut obstacles: Vec<_> = std::iter::once(molecule)
        .chain(visible_charges)
        .chain(labels.iter().copied())
        .filter_map(|obstacle| obstacle.intersection(&viewport))
        .collect();
    let vertical_collision = |y: f32, obstacle: &Rectangle| {
        y < obstacle.y + obstacle.height + GAP && y + size.height + GAP > obstacle.y
    };
    let collides = |candidate: Rectangle| {
        obstacles.iter().any(|obstacle| {
            candidate.x < obstacle.x + obstacle.width + GAP
                && candidate.x + candidate.width + GAP > obstacle.x
                && vertical_collision(candidate.y, obstacle)
        })
    };
    if !collides(initial) {
        return initial;
    }
    let mut rows = vec![initial.y, margin_y, max_y];
    rows.extend(obstacles.iter().flat_map(|obstacle| {
        [
            (obstacle.y - size.height - GAP).clamp(margin_y, max_y),
            (obstacle.y + obstacle.height + GAP).clamp(margin_y, max_y),
        ]
    }));
    rows.sort_by(f32::total_cmp);
    rows.dedup();
    obstacles.sort_by(|a, b| a.x.total_cmp(&b.x));
    let distance = |candidate: Rectangle| {
        let delta = candidate.position() - preferred;
        delta.x * delta.x + delta.y * delta.y
    };
    let mut best = None;
    for y in rows {
        // Each obstacle excludes an interval of possible badge left edges.
        let blocked = obstacles
            .iter()
            .filter(|obstacle| vertical_collision(y, obstacle))
            .map(|obstacle| {
                (
                    obstacle.x - size.width - GAP,
                    obstacle.x + obstacle.width + GAP,
                )
            });
        let mut left = margin_x;
        let mut consider = |left: f32, right: f32| {
            if left <= right {
                let candidate = Rectangle::new(Point::new(initial.x.clamp(left, right), y), size);
                if best.is_none_or(|previous| distance(candidate) < distance(previous)) {
                    best = Some(candidate);
                }
            }
        };
        for (start, end) in blocked {
            if end < left {
                continue;
            }
            if start > max_x {
                break;
            }
            if start >= left {
                consider(left, start.min(max_x));
            }
            left = left.max(end);
            if left > max_x {
                break;
            }
        }
        if left <= max_x {
            consider(left, max_x);
        }
    }
    best.unwrap_or(initial)
}

/// Put badges in the middle of the largest angular gap between visible
/// bonds. Bond lengths and cancelling directions do not shrink that gap.
fn result_label_direction(doc: &Document, atom: &Atom) -> Vector {
    let mut angles = Vec::new();
    for bond in doc
        .bonds
        .iter()
        .filter(|bond| doc.bond_visible(bond.a, bond.b))
    {
        let neighbor = if bond.a == atom.id {
            bond.b
        } else if bond.b == atom.id {
            bond.a
        } else {
            continue;
        };
        if let Some(neighbor) = doc.atom(neighbor) {
            let vector = Vector::new(
                neighbor.position.x - atom.position.x,
                neighbor.position.y - atom.position.y,
            );
            let length = vector.x.hypot(vector.y);
            if length > 1e-4 {
                angles.push(vector.y.atan2(vector.x).rem_euclid(std::f32::consts::TAU));
            }
        }
    }
    angles.sort_by(f32::total_cmp);
    let (Some(&first), Some(&last)) = (angles.first(), angles.last()) else {
        return Vector::new(0., -1.);
    };
    let mut start = last;
    let mut widest = first + std::f32::consts::TAU - last;
    for (&before, &after) in angles.iter().zip(angles.iter().skip(1)) {
        if after - before > widest {
            start = before;
            widest = after - before;
        }
    }
    let (sin, cos) = (start + widest / 2.).sin_cos();
    Vector::new(cos, sin)
}

#[cfg(test)]
mod result_label_tests {
    use super::*;

    #[test]
    fn outdated_warnings_stay_inside_the_visible_frame_at_overview_zoom() {
        let labels = [
            ("Outdated · drawing changed", 163.),
            ("Outdated", 63.),
            ("!", 14.),
        ];
        for (width, expected) in [
            (210., labels[0].0),
            (113., "Outdated"),
            (71., "Outdated"),
            (42., "!"),
        ] {
            let area = Rectangle::new(Point::new(160., 30.), iced::Size::new(width, 75.));
            let (badge, text) = outdated_badge(area, &labels).unwrap();
            assert_eq!(text, expected);
            assert_eq!(badge.intersection(&area), Some(badge));
        }
        for size in [iced::Size::new(12., 65.), iced::Size::new(150., 19.)] {
            assert!(outdated_badge(Rectangle::with_size(size), &labels).is_none());
        }
    }

    #[test]
    fn cancelling_bonds_put_charge_badges_perpendicular_to_the_bond() {
        for axis in [
            World::new(0., 42.),
            World::new(42., 0.),
            World::new(30., 40.),
        ] {
            let mut doc = Document::default();
            let c = doc.add_atom("C", World::default());
            for position in [axis, World::new(-axis.x, -axis.y)] {
                let o = doc.add_atom("O", position);
                doc.add_bond(c, o, 2, "plain");
            }
            let direction = result_label_direction(&doc, doc.atom(c).unwrap());
            assert!((direction.x * axis.x + direction.y * axis.y).abs() < 1e-4);
            assert!((direction.x.hypot(direction.y) - 1.).abs() < 1e-4);
        }
    }

    #[test]
    fn cross_bonds_put_charge_badges_between_bonds() {
        let mut doc = Document::default();
        let c = doc.add_atom("C", World::default());
        for position in [
            World::new(42., 0.),
            World::new(0., 42.),
            World::new(-42., 0.),
            World::new(0., -42.),
        ] {
            let neighbor = doc.add_atom("F", position);
            doc.add_bond(c, neighbor, 1, "plain");
        }
        let direction = result_label_direction(&doc, doc.atom(c).unwrap());
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        assert!((direction.x.abs() - diagonal).abs() < 1e-4);
        assert!((direction.y.abs() - diagonal).abs() < 1e-4);
    }

    #[test]
    fn charge_badges_use_the_middle_of_the_largest_angular_gap() {
        let mut doc = Document::default();
        let c = doc.add_atom("C", World::default());
        // Unequal bond lengths must not move the lower-left midpoint of
        // the 270-degree empty arc between the right and upward bonds.
        for position in [World::new(84., 0.), World::new(0., -21.)] {
            let neighbor = doc.add_atom("O", position);
            doc.add_bond(c, neighbor, 1, "plain");
        }
        let direction = result_label_direction(&doc, doc.atom(c).unwrap());
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        assert!((direction.x + diagonal).abs() < 1e-4);
        assert!((direction.y - diagonal).abs() < 1e-4);
    }

    #[test]
    fn unbonded_atoms_put_charge_badges_straight_up() {
        let mut doc = Document::default();
        let c = doc.add_atom("C", World::default());
        assert_eq!(
            result_label_direction(&doc, doc.atom(c).unwrap()),
            Vector::new(0., -1.)
        );
    }

    #[test]
    fn energy_clears_the_bottom_atoms_downward_charge_badge() {
        let mut doc = Document::default();
        let top = doc.add_atom("C", World::new(0., -42.));
        let bottom = doc.add_atom("O", World::new(0., 42.));
        doc.add_bond(top, bottom, 1, "plain");
        let bounds = Rectangle::with_size(iced::Size::new(500., 400.));
        for camera in [
            Camera::default(),
            Camera {
                center: World::new(0., -100.),
                ..Camera::default()
            },
        ] {
            let charges = [top, bottom]
                .map(|id| result_charge_bounds(&doc, doc.atom(id).unwrap(), camera, bounds, 44.));
            let charge = charges[1];
            let atom = doc.atom(bottom).unwrap();
            assert!(charge.y > camera.screen(atom.position, bounds).y);
            let (lo, hi) = reshiki::scene::selection_bounds(&doc, &[top, bottom]).unwrap();
            let lo = camera.screen(lo, bounds);
            let hi = camera.screen(hi, bounds);
            let energy = result_energy_bounds(bounds, lo, hi, 120., &charges, &[]);
            assert!(charges.iter().all(|charge| !energy.intersects(charge)));
            assert!(!energy.intersects(&Rectangle::new(
                lo,
                iced::Size::new(hi.x - lo.x, hi.y - lo.y),
            )));
            assert!(energy.y + energy.height <= bounds.height - 4.);
            if camera.center.y == 0. {
                assert!(energy.y >= charge.y + charge.height + 4.);
            }
        }
    }

    fn on_canvas(badge: Rectangle, bounds: Rectangle) {
        assert!(badge.x >= 0. && badge.y >= 0., "{badge:?}");
        assert!(badge.x + badge.width <= bounds.width, "{badge:?}");
        assert!(badge.y + badge.height <= bounds.height, "{badge:?}");
    }

    #[test]
    fn energy_finds_a_gap_between_individual_badges_at_the_canvas_edge() {
        let bounds = Rectangle::with_size(iced::Size::new(500., 400.));
        let lo = Point::new(10., 300.);
        let hi = Point::new(490., 367.);
        let charges = [
            Rectangle::new(Point::new(0., -10.), iced::Size::new(44., 15.)),
            Rectangle::new(Point::new(0., 390.), iced::Size::new(44., 15.)),
            Rectangle::new(Point::new(456., 390.), iced::Size::new(44., 15.)),
        ];
        // The charge union spans every canvas edge. Its left, right, and top
        // candidates are blocked, but the gap between bottom badges is free.
        let energy = result_energy_bounds(bounds, lo, hi, 120., &charges, &[]);
        on_canvas(energy, bounds);
        assert_eq!(energy.y, 372.);
        assert!(energy.x >= 48. && energy.x + energy.width <= 452.);
        assert!(charges.iter().all(|charge| !energy.intersects(charge)));
        assert!(!energy.intersects(&Rectangle::new(lo, iced::Size::new(480., 67.))));
    }

    #[test]
    fn energy_avoids_other_drawing_labels_and_overlay_badges() {
        let bounds = Rectangle::with_size(iced::Size::new(500., 400.));
        let camera = Camera::default();
        let mut doc = Document::default();
        doc.add_atom("O", camera.world(Point::new(100., 174.), bounds));
        doc.annotations.push(reshiki::document::Annotation {
            background: None,
            id: 100,
            position: camera.world(Point::new(120., 164.), bounds),
            text: "Another molecule".into(),
            format: Default::default(),
            angle: 0.,
        });
        let mut obstacles =
            result_scene_label_bounds(&reshiki::scene::primitives(&doc), camera, bounds);
        let preferred = Rectangle::new(Point::new(95., 164.), iced::Size::new(120., 24.));
        assert!(obstacles.iter().any(|label| label.intersects(&preferred)));
        let overlay = Rectangle::new(Point::new(95., 200.), iced::Size::new(180., 24.));
        obstacles.push(overlay);
        let lo = Point::new(100., 100.);
        let hi = Point::new(300., 150.);
        let energy = result_energy_bounds(bounds, lo, hi, 120., &[], &obstacles);
        on_canvas(energy, bounds);
        assert_ne!(energy, preferred);
        assert!(
            obstacles
                .iter()
                .all(|obstacle| !energy.intersects(obstacle))
        );
        assert!(!energy.intersects(&Rectangle::new(lo, iced::Size::new(200., 50.))));
    }

    #[test]
    fn off_canvas_obstacles_leave_the_preferred_energy_position_available() {
        let bounds = Rectangle::with_size(iced::Size::new(500., 400.));
        let charges = [Rectangle::new(
            Point::new(0., 410.),
            iced::Size::new(500., 15.),
        )];
        let labels = [Rectangle::new(
            Point::new(0., -40.),
            iced::Size::new(500., 24.),
        )];
        let energy = result_energy_bounds(
            bounds,
            Point::new(100., 100.),
            Point::new(300., 150.),
            120.,
            &charges,
            &labels,
        );
        assert_eq!(energy.position(), Point::new(95., 164.));
    }

    #[test]
    fn energy_fallback_stays_inside_even_when_every_position_is_occupied() {
        let bounds = Rectangle::with_size(iced::Size::new(500., 400.));
        let charges = [Rectangle::new(
            Point::new(0., 390.),
            iced::Size::new(500., 30.),
        )];
        for width in [120., 800.] {
            let energy = result_energy_bounds(
                bounds,
                Point::new(-20., -20.),
                Point::new(520., 420.),
                width,
                &charges,
                &[],
            );
            on_canvas(energy, bounds);
            assert_eq!(energy.y + energy.height, bounds.height - 4.);
        }
    }

    #[test]
    fn hidden_abbreviation_bonds_do_not_steer_charge_badges() {
        let mut doc = Document::default();
        let anchor = doc.add_atom("C", World::default());
        let hidden = doc.add_atom("C", World::new(0., -42.));
        let outside = doc.add_atom("O", World::new(42., 0.));
        doc.add_bond(anchor, hidden, 1, "plain");
        doc.add_bond(anchor, outside, 1, "plain");
        doc.contract(&[anchor, hidden], "Et", "Et").unwrap();
        let drawn = doc.abbreviation_render_copy();
        let direction = result_label_direction(&drawn, drawn.atom(anchor).unwrap());
        assert!((direction.x + 1.).abs() < 1e-4);
        assert!(direction.y.abs() < 1e-4);
    }
}

/// Keep the warning on its own model or figure. A path title scrolls
/// with the figure, so reserve only the part of its row still in view.
pub(in crate::canvas) fn outdated_badge_area(
    mut visible: Rectangle,
    top: f32,
    titled: bool,
) -> Option<Rectangle> {
    if titled {
        let title = (top + crate::canvas::path_animation::TITLE_BOTTOM_PX - visible.y).max(0.);
        visible.y += title;
        visible.height -= title;
    }
    (visible.height > 0.).then_some(visible)
}

fn outdated_badge(
    area: Rectangle,
    labels: &[(&'static str, f32)],
) -> Option<(Rectangle, &'static str)> {
    if area.height < 24. {
        return None;
    }
    let &(label, width) = labels.iter().find(|(_, width)| *width <= area.width)?;
    let position = Point::new(
        area.x + ((area.width - width) / 2.).min(5.),
        area.y + ((area.height - 24.) / 2.).min(5.),
    );
    Some((Rectangle::new(position, iced::Size::new(width, 24.)), label))
}

/// A one-line label beside the pointer at p, kept inside the canvas.
fn badge(
    frame: &mut layered::Frame<'_>,
    bounds: Rectangle,
    p: Point,
    content: String,
    valid: bool,
) {
    let width = crate::app::text_width(&content, 12.) + 10.;
    let position = Point::new(
        (p.x + 14.).clamp(4., (bounds.width - width - 4.).max(4.)),
        (p.y + 18.).clamp(20., (bounds.height - 30.).max(20.)),
    );
    draw_badge(
        frame,
        Rectangle::new(position - Vector::new(5., 4.), iced::Size::new(width, 24.)),
        content,
        valid,
    );
}

fn draw_badge(frame: &mut layered::Frame<'_>, bounds: Rectangle, content: String, valid: bool) {
    frame.reserve_overlay(bounds);
    frame.fill_rectangle(
        Point::new(bounds.x, bounds.y),
        bounds.size(),
        if valid {
            ACCENT_TINT
        } else {
            rgb([253, 235, 233])
        },
    );
    frame.fill_text(canvas::Text {
        content,
        position: Point::new(bounds.x + 5., bounds.y + 4.),
        color: rgb(if valid { [30, 100, 85] } else { [160, 50, 45] }),
        size: 12.into(),
        font: iced::Font::with_name(reshiki::style::ui_font_family()),
        ..Default::default()
    });
}

/// An attached mark's orbit guide: its runs and snap dots in world space.
pub(in crate::canvas) type OrbitGuide = (Vec<Vec<World>>, Vec<World>);

/// The guide last drawn, kept while a drag only moves the mark round it.
#[derive(Default)]
pub(in crate::canvas) struct OrbitGuideCache(Option<(OrbitInputs, Rc<OrbitGuide>)>);

/// Everything the guide depends on: the atom and its label (an abbreviation's
/// too), its bonds and their far atoms, the mark's kind and size, and the
/// style. Where the
/// pointer puts the mark (its offset, and a lone pair's turn) is left out.
#[derive(PartialEq)]
struct OrbitInputs {
    atom: Atom,
    mark: AtomMark,
    bonds: Vec<Bond>,
    neighbors: Vec<Atom>,
    abbreviations: Vec<reshiki::abbreviations::Abbreviation>,
    style: DrawingStyle,
}

pub(in crate::canvas) fn orbit_guide(
    cache: &RefCell<OrbitGuideCache>,
    doc: &Document,
    atom: &Atom,
    mark: &AtomMark,
) -> Rc<OrbitGuide> {
    let mut owner = atom.clone();
    owner.marks.retain(|m| m != mark);
    let mut placed = mark.clone();
    placed.offset = World::default();
    if matches!(placed.kind, MarkKind::LonePair | MarkKind::LonePairBar) {
        placed.angle = 0.;
    }
    let bonds: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| b.a == atom.id || b.b == atom.id)
        .cloned()
        .collect();
    let inputs = OrbitInputs {
        atom: owner,
        mark: placed,
        neighbors: bonds
            .iter()
            .filter_map(|b| doc.atom(if b.a == atom.id { b.b } else { b.a }).cloned())
            .collect(),
        bonds,
        abbreviations: doc
            .abbreviations
            .iter()
            .filter(|a| a.anchor == atom.id || a.members.contains(&atom.id))
            .cloned()
            .collect(),
        style: doc.drawing_style.clone(),
    };
    let mut cache = cache.borrow_mut();
    if let Some((cached, guide)) = &cache.0
        && *cached == inputs
    {
        return Rc::clone(guide);
    }
    let guide = Rc::new(reshiki::scientific::mark_orbit_guide(doc, atom, mark));
    cache.0 = Some((inputs, Rc::clone(&guide)));
    guide
}
