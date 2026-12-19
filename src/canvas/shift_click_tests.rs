use super::*;
use iced::widget::canvas::Program;
use iced::{Size, keyboard, keyboard::Modifiers, touch};
use reshiki::document::{Annotation, Arrow};

fn drawing() -> (Document, [u64; 3], u64) {
    let mut doc = Document::default();
    let atoms = [-42., 0., 42.].map(|x| doc.add_atom("C", World::new(x, 0.)));
    doc.add_bond(atoms[0], atoms[1], 1, "plain");
    doc.add_bond(atoms[1], atoms[2], 1, "plain");
    let other = doc.add_atom("O", World::new(100., -70.));
    (doc, atoms, other)
}

fn bounds() -> Rectangle {
    Rectangle::with_size(Size::new(400., 300.))
}

fn send(canvas: &MoleculeCanvas<'_>, state: &mut State, event: Event) -> Option<Edit> {
    canvas
        .update(state, &event, bounds(), mouse::Cursor::Unavailable)
        .and_then(|action| action.into_inner().0)
}

fn pointer(canvas: &MoleculeCanvas<'_>, state: &mut State, event: mouse::Event) -> Option<Edit> {
    send(canvas, state, Event::Mouse(event))
}

fn press(canvas: &MoleculeCanvas<'_>, state: &mut State, at: World) {
    pointer(
        canvas,
        state,
        mouse::Event::CursorMoved {
            position: canvas.camera.screen(at, bounds()),
        },
    );
    pointer(
        canvas,
        state,
        mouse::Event::ButtonPressed(mouse::Button::Left),
    );
}

fn release(canvas: &MoleculeCanvas<'_>, state: &mut State) -> Edit {
    pointer(
        canvas,
        state,
        mouse::Event::ButtonReleased(mouse::Button::Left),
    )
    .unwrap()
}

fn click(canvas: &MoleculeCanvas<'_>, state: &mut State, at: World) -> Edit {
    press(canvas, state, at);
    release(canvas, state)
}

fn selected(edit: Edit, keyboard: Option<World>) -> Vec<u64> {
    match (edit, keyboard) {
        (Edit::Select(ids), None) => ids,
        (Edit::SelectAt(ids, point), Some(at)) if point == at => ids,
        (edit, keyboard) => panic!("Expected an ordinary selection at {keyboard:?}, got {edit:?}"),
    }
}

fn shift() -> State {
    State {
        modifiers: Modifiers::SHIFT,
        ..Default::default()
    }
}

#[test]
fn shift_double_click_toggles_fragment_from_atom_or_bond() {
    let (doc, [a, b, c], other) = drawing();
    for tool in [Tool::Select, Tool::Lasso] {
        for (at, target) in [
            (World::new(-42., 0.), &[a][..]),
            (World::new(-21., 0.), &[a, b][..]),
        ] {
            for baseline in [
                vec![],
                vec![other],
                vec![other, a],
                vec![a, b, c],
                vec![other, a, b, c],
            ] {
                for keyboard in [None, Some(at)] {
                    let mut canvas = MoleculeCanvas {
                        tool,
                        selected: &baseline,
                        keyboard_target: keyboard,
                        ..tests::chain_canvas(&doc, ChainMode::Straight)
                    };
                    let mut state = shift();
                    let first = selected(click(&canvas, &mut state, at), keyboard);
                    let mut expected = baseline.clone();
                    if target.iter().all(|id| baseline.contains(id)) {
                        expected.retain(|id| !target.contains(id));
                    } else {
                        expected.extend(target.iter().filter(|id| !baseline.contains(id)));
                    }
                    assert_eq!(
                        first, expected,
                        "first click on {target:?} from {baseline:?}"
                    );

                    canvas.selected = &first;
                    let mut second = selected(click(&canvas, &mut state, at), keyboard);
                    let whole_selected = [a, b, c].iter().all(|id| baseline.contains(id));
                    let mut expected = if whole_selected {
                        vec![]
                    } else {
                        vec![a, b, c]
                    };
                    expected.extend(baseline.contains(&other).then_some(other));
                    second.sort_unstable();
                    expected.sort_unstable();
                    assert_eq!(second, expected, "pair on {target:?} from {baseline:?}");
                }
            }
        }
    }
}

#[test]
fn shift_double_click_keeps_property_captions_added_after_grouping() {
    let (mut doc, atoms, other) = drawing();
    doc.group_selection(&atoms).unwrap();
    reshiki::linked_properties::toggle(
        &mut doc,
        &atoms,
        reshiki::linked_properties::Property::Formula,
        Default::default(),
        false,
    )
    .unwrap();
    let caption = doc.property_captions[0].annotation.unwrap();
    assert!(!doc.groups[0].members.contains(&caption));

    let [a, b, c] = atoms;
    let at = doc.atom(a).unwrap().position;
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, at), None);
    assert_eq!(first, [other, a, b, c, caption]);
    canvas.selected = &first;
    assert_eq!(selected(click(&canvas, &mut state, at), None), first);

    // When the grouped molecule and its caption are already selected, Shift-double-click deselects all of them.
    let mut state = shift();
    canvas.selected = &first;
    let deselected = selected(click(&canvas, &mut state, at), None);
    assert_eq!(deselected, [other]);
    canvas.selected = &deselected;
    assert_eq!(selected(click(&canvas, &mut state, at), None), [other]);
}

#[test]
fn shift_double_click_toggles_text_and_arrow_without_editing_them() {
    let mut doc = Document::default();
    let [a, c, other] = [-42., 42., 100.].map(|x| doc.add_atom("C", World::new(x, 0.)));
    let text_at = World::new(-85., -60.);
    let text = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        id: text,
        position: text_at.offset(-5., -5.),
        text: "Conditions".into(),
        angle: 0.,
        format: Default::default(),
    });
    doc.group_selection(&[text, a]).unwrap();
    let arrow_at = World::new(0., 75.);
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        arrow_at.offset(-45., 0.),
        arrow_at.offset(45., 0.),
        Default::default(),
        reshiki::arrows::ArrowStyle::DEFAULT,
    ));
    doc.group_selection(&[arrow, c]).unwrap();
    for tool in [Tool::Select, Tool::Lasso] {
        for (at, group) in [(text_at, [a, text]), (arrow_at, [c, arrow])] {
            let unrelated = [other];
            let partial = [other, group[0]];
            let complete = [other, group[0], group[1]];
            for (baseline, expected_first, expected_second) in [
                (&unrelated[..], &complete[..], &complete[..]),
                (&partial[..], &complete[..], &complete[..]),
                (&complete[..], &unrelated[..], &unrelated[..]),
            ] {
                let mut canvas = MoleculeCanvas {
                    tool,
                    selected: baseline,
                    ..tests::chain_canvas(&doc, ChainMode::Straight)
                };
                let mut state = shift();
                let first = selected(click(&canvas, &mut state, at), None);
                assert_eq!(first, expected_first);
                canvas.selected = &first;
                assert_eq!(
                    selected(click(&canvas, &mut state, at), None),
                    expected_second
                );
            }
        }
    }
}

#[test]
fn shift_click_pair_requires_same_fragment_modifiers_and_interval() {
    let (doc, [a, b, _], other) = drawing();
    let atom = World::new(-42., 0.);
    let other_atom = doc.atom(other).unwrap().position;
    let unrelated_edit = [b];
    for interruption in ["target", "modifiers", "interval", "drag", "selection"] {
        let mut canvas = MoleculeCanvas {
            tool: Tool::Select,
            selected: &[other],
            ..tests::chain_canvas(&doc, ChainMode::Straight)
        };
        let mut state = shift();
        let first = selected(click(&canvas, &mut state, atom), None);
        assert_eq!(first, [other, a]);
        canvas.selected = &first;

        let (point, expected) = match interruption {
            "target" => (other_atom, vec![a]),
            "modifiers" => {
                // Changing another modifier also breaks the pair, even with Shift held.
                for modifiers in [Modifiers::SHIFT | Modifiers::ALT, Modifiers::SHIFT] {
                    send(
                        &canvas,
                        &mut state,
                        Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)),
                    );
                }
                (atom, vec![other])
            }
            "interval" => {
                state.shift_click.as_mut().unwrap().at -= DOUBLE_CLICK_INTERVAL;
                (atom, vec![other])
            }
            "drag" => {
                press(&canvas, &mut state, atom);
                pointer(
                    &canvas,
                    &mut state,
                    mouse::Event::CursorMoved {
                        position: canvas.camera.screen(atom.offset(0., 30.), bounds()),
                    },
                );
                assert!(matches!(release(&canvas, &mut state), Edit::Move(..)));
                (atom, vec![other])
            }
            "selection" => {
                canvas.selected = &unrelated_edit;
                (atom, vec![b, a])
            }
            _ => unreachable!(),
        };
        assert_eq!(
            selected(click(&canvas, &mut state, point), None),
            expected,
            "{interruption}"
        );
    }
}

#[test]
fn shift_repeat_preserves_the_click_pair() {
    let (doc, [a, b, c], other) = drawing();
    let at = doc.atom(a).unwrap().position;
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, at), None);
    assert_eq!(first, [other, a]);
    canvas.selected = &first;
    for repeat in [false, true] {
        send(
            &canvas,
            &mut state,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Shift),
                modified_key: keyboard::Key::Named(keyboard::key::Named::Shift),
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::ShiftLeft),
                location: keyboard::Location::Left,
                modifiers: Modifiers::SHIFT,
                text: None,
                repeat,
            }),
        );
    }
    assert_eq!(
        selected(click(&canvas, &mut state, at), None),
        [other, a, b, c]
    );
}

#[test]
fn a_repeating_non_modifier_key_cancels_the_click_pair() {
    let (doc, [a, ..], other) = drawing();
    let at = doc.atom(a).unwrap().position;
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, at), None);
    assert_eq!(first, [other, a]);
    canvas.selected = &first;
    send(
        &canvas,
        &mut state,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::ArrowRight),
            modified_key: keyboard::Key::Named(keyboard::key::Named::ArrowRight),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::ArrowRight),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::SHIFT,
            text: None,
            repeat: true,
        }),
    );
    // The pair is gone, so the second Shift-click toggles the atom back out.
    assert_eq!(selected(click(&canvas, &mut state, at), None), [other]);
}

#[test]
fn shift_double_click_in_a_ring_interior_toggles_the_fragment() {
    let mut doc = reshiki::rings::Preset::Benzene.document(42., false);
    let first_atom = doc.atoms[0].id;
    let substituent = doc.add_atom("C", doc.atoms[0].position.offset(0., -42.));
    doc.add_bond(first_atom, substituent, 1, "plain");
    let other = doc.add_atom("O", World::new(100., -70.));
    let at = World::default();
    assert!(hit::hit_selection(&doc, at, pick::PICK_RADIUS_PX).is_empty());
    let ring = hit::ring_at(&doc, at).unwrap();
    let mut ring_and_other = ring.clone();
    ring_and_other.push(other);
    let all = doc.all_ids();

    for tool in [Tool::Select, Tool::Lasso] {
        // Unselected molecule -> adds whole molecule, keeps other.
        {
            let mut canvas = MoleculeCanvas {
                tool,
                selected: &[other],
                ..tests::chain_canvas(&doc, ChainMode::Straight)
            };
            let mut state = shift();
            let first = selected(click(&canvas, &mut state, at), None);
            assert_eq!(first.len(), ring.len() + 1);
            assert!(ring.iter().all(|id| first.contains(id)));
            assert!(first.contains(&other));
            canvas.selected = &first;
            let mut second = selected(click(&canvas, &mut state, at), None);
            second.sort_unstable();
            assert_eq!(second, all);
        }

        // Partially selected molecule (only ring selected, missing substituent) -> adds whole molecule.
        {
            let mut canvas = MoleculeCanvas {
                tool,
                selected: &ring_and_other,
                ..tests::chain_canvas(&doc, ChainMode::Straight)
            };
            let mut state = shift();
            let first = selected(click(&canvas, &mut state, at), None);
            assert_eq!(first, [other]);
            canvas.selected = &first;
            let mut second = selected(click(&canvas, &mut state, at), None);
            second.sort_unstable();
            assert_eq!(second, all);
        }

        // Already fully selected molecule -> deselects whole molecule, keeps other intact.
        {
            let mut canvas = MoleculeCanvas {
                tool,
                selected: &all,
                ..tests::chain_canvas(&doc, ChainMode::Straight)
            };
            let mut state = shift();
            let first = selected(click(&canvas, &mut state, at), None);
            assert_eq!(first, [substituent, other]);
            canvas.selected = &first;
            let second = selected(click(&canvas, &mut state, at), None);
            assert_eq!(second, [other]);
        }
    }
}

#[test]
fn shift_double_click_pairs_across_a_one_pixel_atom_bond_boundary() {
    let (doc, [a, b, c], other) = drawing();
    let baseline = [other];
    for zoom in [0.5, 1., 2.] {
        let atom_at = World::new(-9.5 / zoom, 0.);
        let bond_at = World::new(-10.5 / zoom, 0.);
        let camera = Camera {
            zoom,
            center: World::default(),
        };
        let reach = camera.world_len(pick::PICK_RADIUS_PX);
        assert_eq!(hit::hit_selection(&doc, atom_at, reach), [b]);
        assert_eq!(hit::hit_selection(&doc, bond_at, reach), [a, b]);
        for (from, to) in [(atom_at, bond_at), (bond_at, atom_at)] {
            let mut canvas = MoleculeCanvas {
                tool: Tool::Select,
                selected: &baseline,
                camera,
                ..tests::chain_canvas(&doc, ChainMode::Straight)
            };
            let mut state = shift();
            let first = selected(click(&canvas, &mut state, from), None);
            canvas.selected = &first;
            assert_eq!(
                selected(click(&canvas, &mut state, to), None),
                [other, a, b, c]
            );
        }
    }
}

#[test]
fn quick_shift_clicks_on_different_atoms_within_four_pixels_stay_individual() {
    let (doc, [a, b, _], other) = drawing();
    let a_at = World::new(-23.5, 0.);
    let b_at = World::new(-18.5, 0.);
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        camera: Camera {
            zoom: 0.5,
            center: World::default(),
        },
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let reach = canvas.camera.world_len(pick::PICK_RADIUS_PX);
    assert_eq!(hit::hit_selection(&doc, a_at, reach), [a]);
    assert_eq!(hit::hit_selection(&doc, b_at, reach), [b]);
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, a_at), None);
    assert_eq!(first, [other, a]);
    canvas.selected = &first;
    assert_eq!(
        selected(click(&canvas, &mut state, b_at), None),
        [other, a, b]
    );
}

#[test]
fn quick_shift_clicks_on_crossing_bonds_stay_individual() {
    let mut doc = Document::default();
    let [a, b, c, d, tail] = [(-42., 0.), (42., 0.), (0., -42.), (0., 42.), (84., 0.)]
        .map(|(x, y)| doc.add_atom("C", World::new(x, y)));
    for (a, b) in [(a, b), (c, d), (b, c), (b, tail)] {
        doc.add_bond(a, b, 1, "plain");
    }
    for zoom in [0.5, 1., 2.] {
        let horizontal = World::new(1. / zoom, 0.);
        let vertical = World::new(0., 1. / zoom);
        let camera = Camera {
            zoom,
            center: World::default(),
        };
        let reach = camera.world_len(pick::PICK_RADIUS_PX);
        assert_eq!(hit::hit_selection(&doc, horizontal, reach), [a, b]);
        assert_eq!(hit::hit_selection(&doc, vertical, reach), [c, d]);
        let mut canvas = MoleculeCanvas {
            tool: Tool::Select,
            camera,
            ..tests::chain_canvas(&doc, ChainMode::Straight)
        };
        let mut state = shift();
        let first = selected(click(&canvas, &mut state, horizontal), None);
        assert_eq!(first, [a, b]);
        canvas.selected = &first;
        assert_eq!(
            selected(click(&canvas, &mut state, vertical), None),
            [a, b, c, d]
        );
    }
}

#[test]
fn quick_shift_clicks_on_distant_atoms_toggle_them_individually() {
    let (doc, [a, _, c], other) = drawing();
    let a_at = doc.atom(a).unwrap().position;
    let c_at = doc.atom(c).unwrap().position;
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, a_at), None);
    assert_eq!(first, [other, a]);
    canvas.selected = &first;
    assert_eq!(
        selected(click(&canvas, &mut state, c_at), None),
        [other, a, c]
    );
}

#[test]
fn quick_shift_click_on_a_distant_atom_after_a_pair_still_toggles_it() {
    let (doc, [a, b, c], other) = drawing();
    let a_at = doc.atom(a).unwrap().position;
    let c_at = doc.atom(c).unwrap().position;
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, a_at), None);
    canvas.selected = &first;
    let second = selected(click(&canvas, &mut state, a_at), None);
    assert_eq!(second, [other, a, b, c]);
    canvas.selected = &second;
    assert_eq!(
        selected(click(&canvas, &mut state, c_at), None),
        [other, a, b]
    );
}

#[test]
fn shift_triple_click_keeps_the_fragment_selected_until_the_pair_expires() {
    let (doc, [a, b, c], other) = drawing();
    let atom_at = World::new(-9.5, 0.);
    let bond_at = World::new(-10.5, 0.);
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, atom_at), None);
    canvas.selected = &first;
    let second = selected(click(&canvas, &mut state, atom_at), None);
    assert_eq!(second, [other, a, b, c]);
    canvas.selected = &second;
    press(&canvas, &mut state, bond_at);
    assert!(
        pointer(
            &canvas,
            &mut state,
            mouse::Event::ButtonReleased(mouse::Button::Left)
        )
        .is_none()
    );

    state.shift_click.as_mut().unwrap().at -= DOUBLE_CLICK_INTERVAL;
    assert_eq!(
        selected(click(&canvas, &mut state, atom_at), None),
        [other, a, c]
    );

    // Triple-click after deselecting a fully selected molecule also stays a no-op until expiry.
    let all = [other, a, b, c];
    let mut canvas = MoleculeCanvas {
        tool: Tool::Select,
        selected: &all,
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let first = selected(click(&canvas, &mut state, atom_at), None);
    assert_eq!(first, [other, a, c]);
    canvas.selected = &first;
    let second = selected(click(&canvas, &mut state, atom_at), None);
    assert_eq!(second, [other]);
    canvas.selected = &second;
    press(&canvas, &mut state, bond_at);
    assert!(
        pointer(
            &canvas,
            &mut state,
            mouse::Event::ButtonReleased(mouse::Button::Left)
        )
        .is_none()
    );
    state.shift_click.as_mut().unwrap().at -= DOUBLE_CLICK_INTERVAL;
    assert_eq!(
        selected(click(&canvas, &mut state, atom_at), None),
        [other, b]
    );
}

#[test]
fn shift_double_tap_uses_the_same_selection_pair() {
    let (doc, [a, b, c], other) = drawing();
    let mut canvas = MoleculeCanvas {
        tool: Tool::Lasso,
        selected: &[other],
        ..tests::chain_canvas(&doc, ChainMode::Straight)
    };
    let mut state = shift();
    let tap = |canvas: &MoleculeCanvas<'_>, state: &mut State| {
        let position = canvas.camera.screen(World::new(-42., 0.), bounds());
        let id = touch::Finger(0);
        send(
            canvas,
            state,
            Event::Touch(touch::Event::FingerPressed { id, position }),
        );
        let Some(Edit::Touch(edits)) = send(
            canvas,
            state,
            Event::Touch(touch::Event::FingerLifted { id, position }),
        ) else {
            panic!("A tap should forward the selection edit");
        };
        selected(edits.into_iter().last().unwrap(), None)
    };
    let first = tap(&canvas, &mut state);
    assert_eq!(first, [other, a]);
    canvas.selected = &first;
    let mut second = tap(&canvas, &mut state);
    second.sort_unstable();
    assert_eq!(second, [a, b, c, other]);
}

#[test]
fn plain_double_click_still_replaces_the_selection_with_the_fragment() {
    let (doc, [a, b, c], other) = drawing();
    for (at, picked) in [
        (World::new(-42., 0.), vec![a]),
        (World::new(-21., 0.), vec![a, b]),
    ] {
        let mut canvas = MoleculeCanvas {
            tool: Tool::Select,
            selected: &[other],
            ..tests::chain_canvas(&doc, ChainMode::Straight)
        };
        let mut state = State::default();
        match click(&canvas, &mut state, at) {
            Edit::Select(ids) => assert_eq!(ids, picked),
            Edit::SelectBond(x, y, _) => assert_eq!([x, y], picked.as_slice()),
            edit => panic!("{edit:?}"),
        }
        canvas.selected = &picked;
        let mut second = selected(click(&canvas, &mut state, at), None);
        second.sort_unstable();
        assert_eq!(second, [a, b, c]);
    }
}
