use super::*;
use crate::canvas::{ChainMode, Edit, Tool, tests::chain_canvas};
use iced::keyboard::{self, Event::ModifiersChanged, Modifiers, key};
use iced::mouse::Event::{ButtonPressed, ButtonReleased};
use iced::mouse::{Button::Left, Cursor};
use iced::{Event, touch, widget::canvas::Program};

fn bounds() -> Rectangle {
    Rectangle::new(Point::new(120., 63.), iced::Size::new(900., 520.))
}

fn chain() -> Document {
    let mut doc = Document::default();
    let mut last = None;
    for (i, element) in ["Br", "C", "C", "C", "Cl"].into_iter().enumerate() {
        let at = World::new((i as f32 - 2.) * 36., if i % 2 == 0 { -10. } else { 10. });
        let id = doc.add_atom(element, at);
        if let Some(other) = last {
            doc.add_bond(other, id, 1, "plain");
        }
        last = Some(id);
    }
    doc
}

struct Paper<'a> {
    view: MoleculeCanvas<'a>,
    state: State,
    analysis: Analysis,
    publications: Vec<Vec<FragmentReadout>>,
}

impl<'a> Paper<'a> {
    fn new(doc: &'a Document) -> Self {
        let mut view = chain_canvas(doc, ChainMode::Straight);
        view.tool = Tool::MsScissors;
        Self {
            view,
            state: State::default(),
            analysis: Analysis::new(doc),
            publications: vec![],
        }
    }

    fn screen(&self, at: World) -> Point {
        let paper = self.view.guides.paper(bounds());
        self.view.camera.screen(at, paper) + iced::Vector::new(paper.x, paper.y)
    }

    fn send(&mut self, event: Event) {
        let edit = self
            .view
            .update(&mut self.state, &event, bounds(), Cursor::Unavailable)
            .and_then(|action| action.into_inner().0);
        match edit {
            Some(Edit::MsFragments(fragments)) => self.publications.push(fragments),
            other => assert!(other.is_none_or(|edit| edit.is_hover())),
        }
        self.analysis
            .refresh(self.view.doc, &self.state.scissors.lines, self.view.ms_ion);
    }

    fn move_to(&mut self, at: World) {
        self.send(Event::Mouse(mouse::Event::CursorMoved {
            position: self.screen(at),
        }));
    }

    fn press(&mut self, at: World) {
        self.move_to(at);
        self.send(Event::Mouse(ButtonPressed(Left)));
    }

    fn release(&mut self) {
        self.send(Event::Mouse(ButtonReleased(Left)));
    }

    fn drag(&mut self, from: World, to: World) {
        self.press(from);
        self.move_to(to);
        self.release();
    }
}

#[test]
fn switching_the_ion_replots_the_same_stroke_and_preserves_the_radical_mass() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    paper.drag(World::new(-18., -24.), World::new(-18., 24.));
    let cut = &paper.state.scissors.lines;
    let original = &paper.publications[0];
    assert_eq!(original.len(), 2);
    for ion in [Ion::Ammonium, Ion::Potassium, Ion::AsDrawn] {
        paper.analysis.refresh(&doc, cut, ion);
        for (piece, base) in paper.analysis.pieces.iter().zip(original) {
            let signal = piece.signal.as_ref().unwrap();
            assert_eq!(signal.ion, ion);
            assert_eq!(piece.fragment.ids, base.ids);
            assert_eq!(piece.fragment.exact_mass, base.exact_mass);
            if ion == Ion::AsDrawn {
                assert_eq!(piece.signal, base.signal);
            } else {
                assert!(signal.mass > base.exact_mass);
                assert_ne!(signal.peaks, base.signal.as_ref().unwrap().peaks);
            }
        }
    }
}

#[test]
fn finite_line_grows_and_retracts_without_editing_the_chain() {
    let doc = chain();
    let before = doc.clone();
    let mut paper = Paper::new(&doc);
    paper.press(World::new(-34., 0.));
    for (x, hits) in [(-26., 0), (0., 1), (34., 2), (0., 1), (34., 2)] {
        paper.move_to(World::new(x, 0.));
        assert_eq!(paper.analysis.cuts.len(), hits);
        let pieces = &paper.analysis.pieces;
        assert_eq!(pieces.len(), if hits == 0 { 0 } else { hits + 1 });
        assert!(paper.state.scissors.history.is_empty());
        if hits > 0 {
            let total: f64 = pieces.iter().map(|p| p.fragment.exact_mass).sum();
            assert!((total - 155.934139972).abs() < 1e-8);
        }
    }
    assert!(paper.publications.is_empty());
    paper.release();
    assert_eq!(paper.publications.len(), 1);
    let published = &paper.publications[0];
    assert_eq!(published.len(), 3);
    assert_eq!(paper.state.scissors.history.len(), 1);
    let pieces = &paper.analysis.pieces;
    for ((piece, result), (formula, radicals, mass)) in pieces.iter().zip(published).zip([
        ("CH₂Br", 1, 92.933987164),
        ("CH₂", 2, 14.015650064),
        ("CH₂Cl", 1, 48.984502744),
    ]) {
        assert_eq!(piece.fragment.formula, formula);
        assert_eq!(piece.fragment.radicals, radicals);
        assert!((piece.fragment.exact_mass - mass).abs() < 1e-8);
        assert_eq!(result.ids, piece.fragment.ids);
        assert_eq!(
            result.kind,
            if radicals == 2 {
                "Diradical"
            } else {
                "Radical"
            }
        );
        assert_eq!(result.formula, formula);
        assert_eq!(result.exact_mass, piece.fragment.exact_mass);
        assert_eq!(result.signal, piece.signal);
    }
    let m2 = |i: usize| {
        let peaks = &pieces[i].signal.as_ref().unwrap().peaks;
        peaks.iter().find(|peak| peak.offset == 2).unwrap().relative
    };
    assert!((96.0..99.0).contains(&m2(0)));
    assert!((31.0..33.0).contains(&m2(2)));
    assert_eq!(doc, before);
}

#[test]
fn endpoint_adjustment_survives_zoom_and_rulers_and_undo_stays_local() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    let (left, middle, right) = (-34., 0., 34.);
    let at = |x| World::new(x, 0.);
    paper.drag(at(left), at(middle));
    paper.view.guides.rulers = true;
    paper.view.camera = Camera {
        center: World::new(19., -12.),
        zoom: 2.5,
    };
    paper.drag(at(middle), at(right));
    assert_eq!(paper.state.scissors.lines.len(), 1);
    assert_eq!(paper.state.scissors.lines[0].a, at(left));
    assert_eq!(paper.analysis.cuts.len(), 2);

    paper.drag(at(middle), at(right));
    assert_eq!(paper.analysis.cuts.len(), 1);
    paper.send(Event::Keyboard(ModifiersChanged(Modifiers::SHIFT)));
    paper.drag(at(left), at(-5.));
    assert_eq!(paper.state.scissors.lines.len(), 2);
    assert_eq!(paper.analysis.cuts.len(), 2);
    paper.send(Event::Keyboard(ModifiersChanged(Modifiers::empty())));
    let blank = World::new(110., 50.);
    paper.drag(blank, blank);
    assert!(paper.state.scissors.lines.is_empty());
    assert!(paper.analysis.pieces.is_empty());
    assert!(paper.publications.last().unwrap().is_empty());
    let history = |modifiers| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character("z".into()),
            modified_key: keyboard::Key::Character("z".into()),
            physical_key: key::Physical::Code(key::Code::KeyZ),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    };
    paper.send(history(Modifiers::COMMAND));
    assert_eq!(paper.state.scissors.lines.len(), 2);
    assert_eq!(paper.analysis.pieces.len(), 3);
    paper.send(history(Modifiers::COMMAND | Modifiers::SHIFT));
    assert!(paper.state.scissors.lines.is_empty());
    paper.send(history(Modifiers::COMMAND));
    assert_eq!(
        paper.publications.iter().map(Vec::len).collect::<Vec<_>>(),
        [2, 3, 2, 3, 0, 3, 0, 3]
    );
    assert_eq!(paper.publications[3], paper.publications[7]);
    paper.view.tool = Tool::Select;
    paper.view.sync_pointer(&mut paper.state);
    assert!(paper.state.scissors.lines.is_empty());
    assert!(paper.state.scissors.history.is_empty());
    assert_eq!(paper.publications.last().unwrap().len(), 3);
}

#[test]
fn clicking_one_ring_bond_opens_it_without_splitting_or_capping() {
    let mut doc = Document::default();
    reshiki::editing::ring(&mut doc, World::default(), 6, false, 5.);
    let mut paper = Paper::new(&doc);
    let (pair, bond) = paper.analysis.bonds[0];
    let mid = bond.a.lerp(bond.b, 0.5);
    paper.drag(mid, mid);
    assert_eq!(paper.analysis.cuts, [pair]);
    assert_eq!(paper.analysis.pieces.len(), 1);
    let fragment = &paper.analysis.pieces[0].fragment;
    assert_eq!(fragment.formula, "C₆H₁₂");
    assert_eq!(fragment.radicals, 2);
    assert!((fragment.exact_mass - 84.093900384).abs() < 1e-8);
    assert_eq!(paper.publications.len(), 1);
    assert_eq!(paper.publications[0][0].kind, "Diradical");
}

#[test]
fn lost_touch_and_unfocus_restore_the_previous_cut() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    paper.drag(World::new(-34., 0.), World::new(-7., 0.));
    let saved = paper.analysis.cuts.clone();
    assert_eq!(saved.len(), 1);
    let from = World::new(6., 0.);
    let to = World::new(34., 0.);
    let id = touch::Finger(2);
    let position = paper.screen(to);
    paper.send(Event::Touch(touch::Event::FingerPressed {
        id,
        position: paper.screen(from),
    }));
    paper.send(Event::Touch(touch::Event::FingerMoved { id, position }));
    assert_ne!(paper.analysis.cuts, saved);
    paper.send(Event::Touch(touch::Event::FingerLost { id, position }));
    assert_eq!(paper.analysis.cuts, saved);
    assert!(!paper.state.pressed());
    paper.press(from);
    paper.move_to(to);
    assert_ne!(paper.analysis.cuts, saved);
    paper.send(Event::Window(iced::window::Event::Unfocused));
    assert_eq!(paper.analysis.cuts, saved);
    assert!(!paper.state.pressed());
    assert_eq!(paper.state.scissors.history.len(), 1);
    assert_eq!(paper.publications.len(), 1);
}

#[test]
fn crossing_a_two_sided_label_cuts_the_actual_exit_bond() -> Result<(), String> {
    let mut doc = chain();
    let ids = doc.all_ids();
    doc.contract(&ids[1..4], "Bridge", "")?;
    let mut paper = Paper::new(&doc);
    // The hidden exit starts at x=36. Only the visible bond crosses x=28.
    paper.drag(World::new(28., -22.), World::new(28., 22.));
    assert_eq!(paper.analysis.cuts, [(ids[3], ids[4])]);
    assert_eq!(paper.analysis.pieces[1].fragment.formula, "Cl");
    assert_eq!(paper.publications[0][0].ids, ids[..4]);
    assert_eq!(paper.publications[0][1].ids, ids[4..]);
    Ok(())
}

#[test]
fn release_uses_the_final_cursor_and_keeps_fragments_without_isotope_data() {
    let mut doc = Document::default();
    let tc = doc.add_atom("Tc", World::new(-21., 0.));
    let cl = doc.add_atom("Cl", World::new(21., 0.));
    doc.add_bond(tc, cl, 1, "plain");
    let mut paper = Paper::new(&doc);
    paper.press(World::new(0., -25.));
    let cursor = Cursor::Available(paper.screen(World::new(0., 25.)));
    let action = paper
        .view
        .update(
            &mut paper.state,
            &Event::Mouse(ButtonReleased(Left)),
            bounds(),
            cursor,
        )
        .unwrap();
    let Some(Edit::MsFragments(results)) = action.into_inner().0 else {
        panic!("missing measurement")
    };
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].ids, [tc]);
    assert!(results[0].exact_mass > 0.);
    assert!(results[0].signal.is_err());
    assert_eq!(results[1].ids, [cl]);
    assert!(results[1].signal.is_ok());
}

#[test]
fn a_click_only_cuts_the_chosen_bond_even_near_another_molecule() {
    let mut doc = Document::default();
    let mut pairs = vec![];
    for y in [0., 18.] {
        let a = doc.add_atom("C", World::new(-21., y));
        let b = doc.add_atom("C", World::new(21., y));
        doc.add_bond(a, b, 1, "plain");
        pairs.push((a, b));
    }
    for zoom in [1., 2.] {
        let mut paper = Paper::new(&doc);
        paper.view.camera.zoom = zoom;
        paper.drag(World::default(), World::default());
        assert_eq!(paper.analysis.cuts, [pairs[0]]);
        assert_eq!(paper.analysis.pieces.len(), 2);
        paper.drag(World::new(10., -29.), World::new(10., 28.));
        assert_eq!(paper.analysis.cuts, pairs);
        assert_eq!(paper.analysis.pieces.len(), 4);
    }
}

#[test]
fn slots_below_the_molecule_survive_trial_cuts_even_when_a_middle_fragment_appears() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    let size = bounds().size();
    let screen = |p: World| Point::new(size.width / 2. + p.x, size.height / 2. + p.y);
    paper.press(World::new(-34., 0.));
    let mut ends = None;
    for x in [-5., -1., 15., 22., 34., 12.] {
        paper.move_to(World::new(x, 0.));
        let lines = paper
            .state
            .scissors
            .lines
            .iter()
            .map(|l| (screen(l.a), screen(l.b)))
            .collect::<Vec<_>>();
        let cards = cards::place(&paper.analysis, &lines, screen, size, &[]);
        assert_eq!(cards.len(), if x < 18. { 2 } else { 3 });
        let first = cards[0].rect;
        let last = cards.last().unwrap().rect;
        assert_eq!(first.x, size.width - last.x - last.width);
        assert_eq!(first.y, screen(World::new(0., 10.)).y + 42.);
        assert_eq!(first.y, last.y);
        assert_eq!(*ends.get_or_insert((first, last)), (first, last));
        if cards.len() == 3 {
            assert_eq!(cards[1].rect.center_x(), size.width / 2.);
            assert_eq!(cards[1].rect.y, first.y);
        }
    }
}

#[test]
fn previews_follow_a_high_off_center_molecule_instead_of_the_window_edge() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    paper.drag(World::new(-18., -30.), World::new(-18., 30.));
    let screen = |p: World| Point::new(262. + 2. * p.x, 212. + p.y);
    for height in [676., 1030.] {
        let size = iced::Size::new(856., height);
        let cards = cards::place(&paper.analysis, &[], screen, size, &[]);
        assert_eq!(cards.len(), 2);
        let (left, right) = (cards[0].rect, cards[1].rect);
        assert_eq!(left.y, 222. + 42.);
        assert_eq!(right.y, left.y);
        assert_eq!(right.x - left.x - left.width, 10.);
        assert!(((left.center_x() + right.center_x()) / 2. - 262.).abs() < 10.);
    }
}

#[test]
fn compact_slots_follow_screen_order_and_only_the_obstructed_column_moves() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    paper.drag(World::new(-18., -30.), World::new(-18., 30.));
    let size = iced::Size::new(615., 496.);
    // Mirror the molecule so that the first fragment belongs on the right.
    let screen = |p: World| Point::new(405. - p.x, 248. + p.y);
    let slots = cards::place(&paper.analysis, &[], screen, size, &[]);
    assert_eq!(slots.len(), 2);
    let (right, left) = (slots[0].rect, slots[1].rect);
    assert!(right.x > left.x + left.width);
    assert_eq!(right.y, 258. + 42.);
    assert_eq!(left.y, right.y);
    let obstacle = Rectangle::new(right.center(), iced::Size::new(15., 15.));
    for blocked in [
        cards::place(&paper.analysis, &[], screen, size, &[obstacle]),
        cards::place(
            &paper.analysis,
            &[(screen(World::default()), right.center())],
            screen,
            size,
            &[],
        ),
    ] {
        assert_eq!(blocked.len(), 2);
        assert_eq!(blocked[1].rect, left);
        assert_eq!(blocked[0].rect.x, right.x);
        assert!(blocked[0].rect.y + blocked[0].rect.height < right.y);
        assert!(!blocked[0].rect.intersects(&obstacle));
    }
}

#[test]
fn dense_rows_keep_all_thirteen_fragments_clear_of_the_chain() {
    let mut doc = Document::default();
    let mut previous = None;
    for i in -6..=6 {
        let id = doc.add_atom(
            "C",
            World::new(i as f32 * 36., if i % 2 == 0 { -10. } else { 10. }),
        );
        if let Some(other) = previous {
            doc.add_bond(other, id, 1, "plain");
        }
        previous = Some(id);
    }
    let mut paper = Paper::new(&doc);
    let a = World::new(-216., 0.);
    let b = World::new(216., 0.);
    paper.drag(a, b);
    let size = iced::Size::new(816., 666.);
    let screen = |p: World| Point::new(408. + p.x, 333. + p.y);
    let cards = cards::place(
        &paper.analysis,
        &[(screen(a), screen(b))],
        screen,
        size,
        &[],
    );
    assert_eq!(cards.len(), 13);
    for (i, card) in cards.iter().enumerate() {
        assert!(card.rect.is_within(&Rectangle::with_size(size)));
        assert!(card.rect.y > 343. || card.rect.y + card.rect.height < 323.);
        assert!(
            cards[..i]
                .iter()
                .all(|other| !other.rect.intersects(&card.rect))
        );
    }

    // On a smaller canvas the overflow notice must not mask any card title.
    let compact = iced::Size::new(615., 496.);
    let tiles = cards::place(&paper.analysis, &[], screen, compact, &[]);
    assert_eq!(tiles.len(), 12);
    assert!(tiles.iter().all(|card| card.rect.y >= 40.));
}

#[test]
fn a_cut_tail_crossing_the_row_keeps_its_slots_and_a_full_canvas_keeps_its_cards() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    paper.drag(World::new(-34., 0.), World::new(34., 0.));
    let size = iced::Size::new(615., 496.);
    let screen = |p: World| Point::new(307. + p.x * 3., 248. + p.y * 3.);
    let slots = cards::place(&paper.analysis, &[], screen, size, &[]);
    let long = [(Point::new(20., 220.), Point::new(20., 515.))];
    let tail = cards::place(&paper.analysis, &long, screen, size, &[]);
    assert_eq!(slots.len(), 3);
    assert_eq!(tail.len(), 3);
    for (a, b) in slots.iter().zip(&tail) {
        assert_eq!(a.rect, b.rect);
        assert_eq!(a.rect.y, 278. + 42.);
    }
    let endpoint = slots[1].rect.center();
    let blocked = cards::place(
        &paper.analysis,
        &[(Point::new(320., 248.), endpoint)],
        screen,
        size,
        &[Rectangle::with_size(size)],
    );
    assert_eq!(blocked.len(), 3);
    for card in blocked {
        assert!(!card.rect.contains(endpoint));
    }
}

#[test]
fn a_handle_in_a_wide_outer_slot_only_moves_that_card_into_the_bottom_gap() {
    let doc = chain();
    let mut paper = Paper::new(&doc);
    paper.drag(World::new(-18., -30.), World::new(-18., 30.));
    let size = bounds().size();
    let screen = |p: World| Point::new(450. + p.x, 260. + p.y);
    let base = cards::place(&paper.analysis, &[], screen, size, &[]);
    for i in [0, 1] {
        let cut = [(screen(World::default()), base[i].rect.center())];
        let shifted = cards::place(&paper.analysis, &cut, screen, size, &[]);
        assert_eq!(shifted[1 - i].rect, base[1 - i].rect);
        assert_eq!(shifted[i].rect.center_x(), size.width / 2.);
        assert_eq!(shifted[i].rect.y, base[i].rect.y);
    }
}
