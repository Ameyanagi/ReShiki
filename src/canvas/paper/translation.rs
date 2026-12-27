//! Reuse a move candidate when only the selected objects' coordinates can change.
use super::Draft;
use crate::canvas::{Gesture, MoleculeCanvas, State, World, pick};
use iced::{Point, Rectangle};
use reshiki::document::Document;
use std::{borrow::Cow, collections::HashSet, rc::Rc};

/// Indices in the source drawing, valid until the canvas invalidates its snapshot.
/// The painter separately checks whether the resulting ink can translate as a layer.
pub(in crate::canvas) struct Translation {
    atoms: Vec<usize>,
    graphics: Vec<usize>,
    arrows: Vec<usize>,
    annotations: Vec<usize>,
    whole: bool,
}

impl Translation {
    pub(in crate::canvas) fn new(doc: &Document, ids: &[u64]) -> Option<Self> {
        let selected: HashSet<_> = ids.iter().copied().collect();
        let includes = |id: u64| selected.contains(&id);
        let whole = doc.object_ids().next().is_some() && doc.object_ids().all(includes);
        // These operations can change records other than the requested positions.
        // Use their normal solver for the whole gesture, including first contact.
        if ids.is_empty()
            || doc.page_layout.is_some()
            || !doc.compound_numbers.is_empty()
            || !doc.arrow_labels.is_empty()
            || doc.arrows.iter().any(|a| a.is_attached())
            || doc.atoms.iter().any(|a| !a.centroid.is_empty())
            || doc
                .abbreviations
                .iter()
                .any(|a| a.members.iter().copied().any(includes))
            || doc.graphics.iter().any(|g| {
                g.cycle.is_some()
                    || g.leader.is_some()
                    || g.text.is_some_and(|text| includes(g.id) || includes(text))
                    || includes(g.id) && (g.table.is_some() || g.piece.is_some())
                    || g.table.as_ref().is_some_and(|table| {
                        table
                            .cells
                            .iter()
                            .flat_map(|c| &c.members)
                            .copied()
                            .any(includes)
                    })
            })
            || !whole
                && doc.groups.iter().any(|g| {
                    g.members.iter().copied().any(includes)
                        && !g.members.iter().copied().all(includes)
                })
        {
            return None;
        }
        fn indices<T>(items: &[T], selected: &HashSet<u64>, id: impl Fn(&T) -> u64) -> Vec<usize> {
            items
                .iter()
                .enumerate()
                .filter_map(|(i, object)| selected.contains(&id(object)).then_some(i))
                .collect()
        }
        let atoms = indices(&doc.atoms, &selected, |a| a.id);
        let annotations = indices(&doc.annotations, &selected, |a| a.id);
        // An isolated ring can fuse on contact. Moving free text into a chemical
        // arrow's slot can create a new attachment without hitting its stroke.
        if (!whole && reshiki::editing::can_snap_ring(doc, ids))
            || (!annotations.is_empty()
                && doc
                    .arrows
                    .iter()
                    .any(|a| a.purpose.is_chemical() && !includes(a.id)))
        {
            return None;
        }
        let plan = Self {
            atoms,
            annotations,
            graphics: indices(&doc.graphics, &selected, |g| g.id),
            arrows: indices(&doc.arrows, &selected, |a| a.id),
            whole,
        };
        let found =
            plan.atoms.len() + plan.annotations.len() + plan.graphics.len() + plan.arrows.len();
        (found == selected.len()).then_some(plan)
    }

    fn place(&self, base: &Document, doc: &mut Document, delta: World) -> Option<()> {
        let at = |p: World| p.offset(delta.x, delta.y);
        for &i in &self.atoms {
            doc.atoms.get_mut(i)?.position = at(base.atoms.get(i)?.position);
        }
        for &i in &self.graphics {
            doc.graphics.get_mut(i)?.origin = at(base.graphics.get(i)?.origin);
        }
        for &i in &self.annotations {
            doc.annotations.get_mut(i)?.position = at(base.annotations.get(i)?.position);
        }
        for &i in &self.arrows {
            let arrow = doc.arrows.get_mut(i)?;
            arrow.clone_from(base.arrows.get(i)?);
            arrow.map_points(at);
        }
        Some(())
    }
}

impl MoleculeCanvas<'_> {
    pub(super) fn translation_preview<'a>(
        &self,
        base: &'a Document,
        state: &State,
        bounds: Rectangle,
    ) -> Option<Draft<'a>> {
        if let Some(Gesture::MoveModelView { id, .. }) = &state.gesture {
            // A standalone frame changes only its offset and manual placement.
            // Moving the view cannot change a text box or its contents.
            // Keep the full solver for molecule captions and attachments.
            if !base.compound_numbers.is_empty()
                || !base.molecule_names.is_empty()
                || !base.arrow_labels.is_empty()
                || base.arrows.iter().any(|a| a.is_attached())
                || self.graphics.profile_animation.is_some()
            {
                return None;
            }
            let mut draft = Draft::new(base);
            if let Some(mut doc) = state
                .scene
                .borrow_mut()
                .preview
                .take()
                .and_then(|previous| Rc::try_unwrap(previous).ok()?.into_model_move(*id))
            {
                // Apply the absolute pointer delta to the source, never the last frame.
                for (model, source) in doc.models.iter_mut().zip(&base.models) {
                    model.offset = source.offset;
                    model.manual_frame = source.manual_frame;
                }
                draft.preview = Cow::Owned(doc);
            }
            #[cfg(test)]
            let borrowed = matches!(draft.preview, Cow::Borrowed(_));
            self.preview_model(&mut draft, state, bounds);
            if draft.move_delta.is_none() {
                return Some(Draft::new(base));
            }
            #[cfg(test)]
            if borrowed {
                super::TRANSLATION_COPIES.update(|n| n + 1);
            }
            draft.direct_translation = true;
            return Some(draft);
        }
        let Some(Gesture::Move { ids, start, .. }) = &state.gesture else {
            return None;
        };
        if self.copies(state.modifiers) || self.graphics.profile_animation.is_some() {
            return None;
        }
        let p = state.cursor?;
        let p = self
            .camera
            .world(Point::new(p.x - bounds.x, p.y - bounds.y), bounds);
        if start.distance(p) < self.camera.world_len(pick::CLICK_SLOP_PX) {
            return None;
        }
        let plan = state.scene.borrow_mut().translation(base, ids)?;
        let (delta, guides) =
            self.move_delta(state, ids, World::new(p.x - start.x, p.y - start.y), bounds);
        let mut doc = state
            .scene
            .borrow_mut()
            .preview
            .take()
            .and_then(|previous| Rc::try_unwrap(previous).ok()?.into_translation(ids))
            .unwrap_or_else(|| {
                #[cfg(test)]
                super::TRANSLATION_COPIES.update(|n| n + 1);
                base.clone()
            });
        plan.place(base, &mut doc, delta)?;
        Some(Draft {
            preview: Cow::Owned(doc),
            smart: if plan.whole { Vec::new() } else { guides },
            translation: plan.whole.then_some(delta),
            move_delta: Some(delta),
            ring_selection: Some(ids.clone()),
            direct_translation: true,
            ..Draft::new(base)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn changing_modifiers_or_source_drawing_matches_the_move_solver() {
        use crate::canvas::{Tool, layered, performance::DRAG_ROUTES, tests::chain_canvas};
        use iced::widget::canvas::Program;
        use iced::{Renderer, Theme, advanced::renderer::Headless, keyboard::Modifiers, mouse};
        use reshiki::{
            arrows::Preset,
            chains::ChainMode,
            document::{Annotation, Arrow},
            graphics::{Graphic, GraphicKind},
        };

        let mut original = Document::default();
        let start = World::new(0.25, -0.5);
        let id = original.add_atom("O", start);
        original.add_atom("N", World::new(50., 50.));
        let arrow = original.next_id();
        original.arrows.push(Arrow::new(
            arrow,
            World::new(-170., 70.),
            World::new(-95., 70.),
            Preset::Curved,
            Default::default(),
        ));
        let shape = original.next_id();
        original.graphics.push(Graphic::dragged(
            shape,
            GraphicKind::Rectangle,
            World::new(-50., -95.),
            World::new(-10., -65.),
            Default::default(),
            Default::default(),
            false,
        ));
        let text = original.next_id();
        original.annotations.push(Annotation {
            background: None,
            id: text,
            position: World::new(100., -90.),
            text: "sample".into(),
            angle: 0.,
            format: Default::default(),
        });
        let mut edited = original.clone();
        edited.atoms.reverse();
        edited.add_atom("Cl", World::new(-40., 10.));
        let renderer = <Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            Some("tiny-skia"),
        )
        .await
        .unwrap();
        let bounds = Rectangle::with_size(iced::Size::new(600., 450.));
        let copy = Modifiers::CTRL | Modifiers::LOGO;
        for ids in [vec![id], vec![id, arrow, shape, text], original.all_ids()] {
            let move_state = || State {
                gesture: Some(Gesture::Move {
                    start,
                    ids: ids.to_vec(),
                    clicked: ids.to_vec(),
                }),
                ..Default::default()
            };
            let mut state = move_state();
            for (doc, offset, modifiers) in [
                (&original, 20., Modifiers::empty()),
                (&original, 30., Modifiers::SHIFT),
                (&original, 33., Modifiers::ALT),
                (&original, 35., copy),
                (&original, 40., Modifiers::empty()),
                (&edited, 40., Modifiers::empty()),
            ] {
                let mut canvas = chain_canvas(doc, ChainMode::Straight);
                canvas.tool = Tool::Select;
                canvas.selected = &ids;
                let paper = canvas.guides.paper(bounds);
                let at = canvas.camera.screen(start.offset(offset, -5.), paper);
                state.cursor = Some(at);
                state.modifiers = modifiers;
                let mut frame = layered::Frame::new(&renderer, paper.size());
                let reference = State {
                    cursor: Some(at),
                    modifiers,
                    ..move_state()
                };
                let expected = canvas.build_preview(doc, &mut frame, &reference, paper);
                DRAG_ROUTES.set([0; 5]);
                canvas.draw(
                    &state,
                    &renderer,
                    &Theme::Light,
                    bounds,
                    mouse::Cursor::Available(at),
                );
                let cache = state.scene.borrow();
                let actual = &cache.preview.as_ref().unwrap().draft;
                assert_eq!(actual.direct_translation, modifiers != copy);
                assert_eq!(actual.preview, expected.preview);
                assert_eq!(actual.move_delta, expected.move_delta);
                assert_eq!(actual.ring_selection, expected.ring_selection);
                assert_eq!(actual.smart, expected.smart);
                assert_eq!(actual.translation, expected.translation);
                let translates_all = ids.len() == doc.object_ids().count() && modifiers != copy;
                assert_eq!(actual.translation.is_some(), translates_all);
                if translates_all {
                    assert_eq!(
                        DRAG_ROUTES.get(),
                        [1, 0, 0, 0, 0],
                        "whole drawing uses the cached camera"
                    );
                }
            }
        }
    }

    #[test]
    fn changing_offsets_recompute_from_source_without_drift() {
        let mut base = Document::default();
        let first = base.add_atom("C", World::new(250.25, -20.875));
        base.add_atom("N", World::new(310.625, -89.375));
        let plan = Translation::new(&base, &[first]).unwrap();
        let mut shown = base.clone();
        for shift in [
            World::new(0.13, 4.27),
            World::new(75020.5, -0.021),
            World::new(-3.1, 0.5),
            World::default(),
        ] {
            plan.place(&base, &mut shown, shift).unwrap();
            let mut expected = base.clone();
            expected.translate(&[first], shift.x, shift.y);
            super::super::reconcile_preview(&mut expected, &base);
            assert_eq!(shown, expected);
        }
    }

    fn add_note(doc: &mut Document) -> (u64, u64) {
        use reshiki::{
            document::Annotation,
            graphics::{Graphic, GraphicKind, GraphicStyle},
        };
        let id = doc.next_id();
        let mut shape = Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            World::new(-530., -200.),
            World::new(-430., -140.),
            GraphicStyle::default(),
            Default::default(),
            false,
        );
        let text = id + 1;
        shape.text = Some(text);
        doc.graphics.push(shape);
        doc.annotations.push(Annotation {
            id: text,
            text: "Catalyst".into(),
            position: World::new(-520., -180.),
            angle: 0.,
            background: None,
            format: Default::default(),
        });
        reshiki::shape_text::reconcile(doc);
        (id, text)
    }

    #[test]
    fn only_moving_a_shape_or_its_text_needs_caption_layout() {
        let mut doc = Document::default();
        let atom = doc.add_atom("C", World::default());
        let (holder, text) = add_note(&mut doc);
        assert!(Translation::new(&doc, &[holder]).is_none());
        assert!(Translation::new(&doc, &[text]).is_none());
        assert!(Translation::new(&doc, &[holder, text]).is_none());
        let plan = Translation::new(&doc, &[atom]).expect("unrelated note");
        let mut shown = doc.clone();
        plan.place(&doc, &mut shown, World::new(10., 15.)).unwrap();
        let mut expected = doc.clone();
        expected.translate(&[atom], 10., 15.);
        super::super::reconcile_preview(&mut expected, &doc);
        assert_eq!(shown, expected);
    }

    #[tokio::test]
    async fn model_frame_moves_reuse_one_copy_and_match_the_full_preview() {
        use crate::canvas::{
            Tool,
            performance::{drag_audit::in_one_canvas_generation, placed_cube_figure},
            tests::chain_canvas,
        };
        use iced::{
            Renderer, Theme, advanced::renderer::Headless, keyboard::Modifiers, mouse,
            widget::canvas::Program,
        };
        let renderer =
            <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
                .await
                .unwrap();
        let mut doc = placed_cube_figure();
        add_note(&mut doc);
        let id = doc.models[0].linked_ids(&doc)[0];
        let start = reshiki::models3d::frame_origin(&doc, &doc.models[0]).unwrap();
        let mut canvas = chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.camera.center = start;
        let bounds = Rectangle::with_size(iced::Size::new(600., 400.));
        let copies = in_one_canvas_generation(|| {
            let mut state = State {
                gesture: Some(Gesture::MoveModelView { id, start }),
                ..Default::default()
            };
            super::super::TRANSLATION_COPIES.set(0);
            for (dx, modifiers) in [
                (21., Modifiers::empty()),
                (39., Modifiers::SHIFT),
                (-17., Modifiers::empty()),
            ] {
                let point = canvas.camera.screen(start.offset(dx, 11.), bounds);
                state.cursor = Some(point);
                state.modifiers = modifiers;
                let _ = canvas.draw(
                    &state,
                    &renderer,
                    &Theme::Light,
                    bounds,
                    mouse::Cursor::Available(point),
                );
                let expected = canvas.model_preview_document(&state, bounds);
                let cache = state.scene.borrow();
                let draft = &cache.preview.as_ref().unwrap().draft;
                assert_eq!(draft.preview.as_ref(), &expected);
            }
            super::super::TRANSLATION_COPIES.get()
        });
        assert_eq!(copies, 1);
    }

    #[test]
    fn a_group_member_or_a_ring_that_can_fuse_keeps_the_move_solver() {
        let mut doc = Document::default();
        let ring: Vec<_> = (0..6)
            .map(|n| {
                let a = std::f32::consts::TAU * n as f32 / 6.;
                doc.add_atom("C", World::new(a.cos() * 42., a.sin() * 42.))
            })
            .collect();
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            doc.add_bond(a, b, 1, "plain");
        }
        doc.add_atom("N", World::new(200., 0.));
        assert!(Translation::new(&doc, &ring).is_none());
        doc.group_selection(&ring).unwrap();
        assert!(Translation::new(&doc, &[ring[0]]).is_none());
    }
}
