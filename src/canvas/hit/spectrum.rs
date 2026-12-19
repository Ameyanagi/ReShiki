//! Pick the transparent interiors of placed spectrum frames.
use super::{CellClips, Document, World};
use reshiki::graphics::{Frame as IrFrame, Graphic, GraphicKind, table::Frame};

/// A placed spectrum stores its axes as the first four line members after
/// its curve. Reconstruct the frame from those lines so old files and turned
/// or resized figures all use the ink actually on the paper.
pub(in crate::canvas) struct SpectrumFrame {
    pub(super) curve: u64,
    pub(super) group: u64,
    edges: [u64; 4],
    frame: Frame,
    pub(super) order: (i32, usize),
}

pub(super) fn spectrum_at<'a>(
    frames: &'a [SpectrumFrame],
    point: World,
    clips: &CellClips<'_>,
) -> Option<&'a SpectrumFrame> {
    frames
        .iter()
        .filter(|plot| {
            plot.frame.contains(point)
                && clips.allows(plot.curve, point)
                && plot.edges.iter().all(|&edge| clips.allows(edge, point))
        })
        .max_by_key(|plot| plot.order)
}

pub(in crate::canvas) fn spectrum_frames(doc: &Document) -> Vec<SpectrumFrame> {
    let mut curves = doc
        .graphics
        .iter()
        .enumerate()
        .filter(|(_, g)| g.uv.is_some() || g.ir.as_ref().is_some_and(|ir| ir.frame == IrFrame::Box))
        .peekable();
    if curves.peek().is_none() {
        return Vec::new();
    }
    let artwork: std::collections::HashMap<_, _> = doc.graphics.iter().map(|g| (g.id, g)).collect();
    curves
        .filter_map(|(index, curve)| {
            let members = doc
                .groups
                .iter()
                .filter(|group| {
                    group.members.contains(&curve.id)
                        && curve.uv.as_ref().is_none_or(|uv| {
                            group.members.len() == uv.members.len()
                                && uv.members.iter().all(|id| group.members.contains(id))
                        })
                })
                .min_by_key(|group| group.members.len())?;
            let mut lines = members
                .members
                .iter()
                .filter_map(|id| artwork.get(id).copied())
                .filter(|g| g.kind == GraphicKind::Line)
                .collect::<Vec<_>>();
            lines.sort_unstable_by_key(|g| g.id);
            let lines: [&Graphic; 4] = lines.get(..4)?.try_into().ok()?;
            Some(SpectrumFrame {
                curve: curve.id,
                group: members.id,
                edges: lines.map(|g| g.id),
                frame: closed_frame(lines)?,
                order: (curve.layer, index),
            })
        })
        .collect()
}

fn closed_frame(lines: [&Graphic; 4]) -> Option<Frame> {
    let ends = lines.map(|g| [g.origin, g.origin.offset(g.axis_x.x, g.axis_x.y)]);
    let tolerance = lines[0].axis_x.distance(World::default()).max(1.) * 0.0001;
    let near = |p: World, q: World| p.distance(q) <= tolerance;
    let [origin, right] = ends[0];
    let side = ends[1..].iter().find_map(|&[a, b]| {
        if near(a, origin) {
            Some(b)
        } else if near(b, origin) {
            Some(a)
        } else {
            None
        }
    })?;
    let frame = Frame {
        origin,
        axis_x: World::new(right.x - origin.x, right.y - origin.y),
        axis_y: World::new(side.x - origin.x, side.y - origin.y),
    };
    // A missing or edited edge must not leave an invisible pick surface.
    let [a, b, c, d] = frame.corners();
    let closed = [[a, b], [b, c], [c, d], [d, a]].into_iter().all(|[a, b]| {
        ends.iter()
            .any(|&[p, q]| (near(p, a) && near(q, b)) || (near(q, a) && near(p, b)))
    });
    (closed && frame.local(frame.origin).is_some()).then_some(frame)
}

#[cfg(test)]
mod spectrum_tests {
    use super::*;
    use crate::canvas::cache::SceneCache;
    use crate::canvas::hit::{hit_selection, hit_selection_cached};

    #[test]
    fn boxed_spectra_pick_the_interior_and_keep_overlapping_ink_hittable() {
        let original = crate::canvas::placed_figures();
        let frames = spectrum_frames(&original);
        assert_eq!(frames.len(), 2, "the fixture contains boxed IR and UV-Vis");
        for plot in frames {
            let mut doc = original.clone();
            let members = doc.expand_groups(&[plot.curve]);
            let mut cache = SceneCache::default();
            let blank = (2..8)
                .flat_map(|x| (2..8).map(move |y| World::new(x as f32 / 10., y as f32 / 10.)))
                .map(|p| plot.frame.point(p))
                .find(|&p| hit_selection(&doc, p, 2.) == [plot.curve])
                .expect("the figure has a blank interior");
            assert!(members.len() > 4);
            assert_eq!(
                hit_selection_cached(&doc, blank, 2., &mut cache),
                [plot.curve]
            );
            let turn = |p: World| p.turned(blank, 27.);
            for g in doc.graphics.iter_mut().filter(|g| members.contains(&g.id)) {
                g.map_positions(turn);
            }
            for caption in doc
                .annotations
                .iter_mut()
                .filter(|a| members.contains(&a.id))
            {
                caption.position = turn(caption.position);
                caption.angle += 27.;
            }
            assert_eq!(
                hit_selection_cached(&doc, blank, 2., &mut cache),
                [plot.curve]
            );

            let a = doc.add_atom("C", blank.offset(-13., 0.));
            let b = doc.add_atom("C", blank.offset(13., 0.));
            doc.add_bond(a, b, 1, "plain");
            assert_eq!(hit_selection(&doc, blank, 2.), [a, b]);
            assert_eq!(hit_selection_cached(&doc, blank, 2., &mut cache), [a, b]);

            doc.atoms.retain(|atom| atom.id != a && atom.id != b);
            doc.bonds.retain(|bond| bond.a != a && bond.b != b);
            doc.graphics.retain(|g| g.id != plot.edges[1]);
            assert!(hit_selection_cached(&doc, blank, 2., &mut cache).is_empty());
        }
    }

    #[test]
    fn placed_mo_diagrams_already_pick_the_frame_interior() {
        let doc = crate::canvas::placed_figures();
        for g in doc.graphics.iter().filter(|g| g.mo.is_some()) {
            let center = Frame::of(g).unwrap().point(World::new(0.5, 0.5));
            assert_eq!(hit_selection(&doc, center, 1.), [g.id]);
        }
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;
    use crate::canvas::{Camera, ChainMode, Edit, Gesture, State, Tool, hit, tests};
    use iced::{Event, Point, Rectangle, Size, mouse, widget::canvas::Program};

    fn ir_blank() -> (Document, u64, World) {
        let doc = crate::canvas::placed_figures();
        let frames = spectrum_frames(&doc);
        let plot = &frames[0];
        let curve = doc.graphics.iter().find(|g| g.id == plot.curve).unwrap();
        let blank = (2..8)
            .flat_map(|x| (2..8).map(move |y| World::new(x as f32 / 10., y as f32 / 10.)))
            .map(|p| plot.frame.point(p))
            .find(|&p| !curve.hit(p, 10.) && hit::hit_selection(&doc, p, 10.) == [plot.curve])
            .unwrap();
        (doc, plot.curve, blank)
    }

    #[test]
    fn review_spectrum_interior_uses_graphic_and_table_paint_order() {
        let (mut doc, curve, blank) = ir_blank();
        let layer = doc.graphics.iter().find(|g| g.id == curve).unwrap().layer;
        let id = doc.next_id();
        let mut shape = Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            blank.offset(-40., -40.),
            blank.offset(40., 40.),
            Default::default(),
            Default::default(),
            false,
        );
        shape.style.fill = Some(Default::default());
        shape.layer = layer - 1;
        doc.graphics.push(shape);
        assert_eq!(hit::hit_selection(&doc, blank, 2.), [curve]);
        doc.graphics.last_mut().unwrap().layer = layer + 1;
        assert_eq!(hit::hit_selection(&doc, blank, 2.), [id]);
        doc.graphics.pop();

        let mut table = reshiki::graphics::table::editor::dragged(
            id,
            blank.offset(-40., -40.),
            blank.offset(85., 85.),
            [2, 2],
            1.2,
        )
        .unwrap();
        table.layer = layer + 1;
        doc.graphics.push(table);
        assert_eq!(hit::hit_selection(&doc, blank, 2.), [id]);
        doc.graphics.last_mut().unwrap().layer = layer - 1;
        assert_eq!(hit::hit_selection(&doc, blank, 2.), [curve]);
    }

    #[test]
    fn shift_double_click_on_a_blank_spectrum_toggles_its_group_once() {
        let (doc, curve, blank) = ir_blank();
        let group = doc.expand_groups(&[curve]);
        let bounds = Rectangle::with_size(Size::new(800., 600.));
        for tool in [Tool::Select, Tool::Lasso] {
            for (before, expected) in [(&[][..], group.as_slice()), (group.as_slice(), &[][..])] {
                let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
                canvas.tool = tool;
                canvas.camera = Camera {
                    center: blank,
                    zoom: 1.,
                };
                let cursor = mouse::Cursor::Available(canvas.camera.screen(blank, bounds));
                let mut state = State {
                    modifiers: iced::keyboard::Modifiers::SHIFT,
                    ..State::default()
                };
                for selected in [before, expected] {
                    canvas.selected = selected;
                    let _ = canvas.update(
                        &mut state,
                        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                        bounds,
                        cursor,
                    );
                    let edit = canvas
                        .update(
                            &mut state,
                            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                            bounds,
                            cursor,
                        )
                        .and_then(|action| action.into_inner().0);
                    let Some(Edit::Select(ids)) = edit else {
                        panic!("Expected a selection, got {edit:?}")
                    };
                    assert_eq!(ids, expected);
                }
            }
        }
    }

    #[test]
    fn review_blank_spectrum_click_selects_and_only_selected_interiors_drag() {
        let (doc, curve, blank) = ir_blank();
        let ids = doc.expand_groups(&[curve]);
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.camera = Camera {
            center: blank,
            zoom: 1.,
        };
        let bounds = Rectangle::with_size(Size::new(800., 600.));
        let position = canvas.camera.screen(blank, bounds);
        let end = position + iced::Vector::new(35., 35.);
        let send =
            |canvas: &crate::canvas::MoleculeCanvas<'_>, state: &mut State, event, at: Point| {
                canvas
                    .update(
                        state,
                        &Event::Mouse(event),
                        bounds,
                        mouse::Cursor::Available(at),
                    )
                    .and_then(|action| action.into_inner().0)
            };
        let press = mouse::Event::ButtonPressed(mouse::Button::Left);
        let release = mouse::Event::ButtonReleased(mouse::Button::Left);
        for tool in [Tool::Select, Tool::Lasso] {
            canvas.tool = tool;
            let mut state = State::default();
            send(&canvas, &mut state, press, position);
            assert!(matches!(
                state.gesture,
                Some(Gesture::Select { .. } | Gesture::Lasso { .. })
            ));
            assert!(
                matches!(send(&canvas, &mut state, release, position), Some(Edit::Select(picked)) if picked == ids)
            );
            send(&canvas, &mut state, press, position);
            send(
                &canvas,
                &mut state,
                mouse::Event::CursorMoved { position: end },
                end,
            );
            assert!(matches!(
                send(&canvas, &mut state, release, end),
                Some(Edit::Select(_))
            ));
        }
        canvas.selected = &ids;
        let mut state = State::default();
        send(&canvas, &mut state, press, position);
        assert!(
            matches!(&state.gesture, Some(Gesture::Move { ids: moving, .. }) if moving == &ids)
        );
        assert!(matches!(
            send(&canvas, &mut state, release, end),
            Some(Edit::Move(..))
        ));
    }
}
