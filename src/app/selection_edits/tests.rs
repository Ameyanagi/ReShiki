use crate::app::{App, Message};
use reshiki::{document::Point, palette::Color};

/// Invert selection refreshes the same controls as any other selection
/// change, the bond color included.
#[test]
fn invert_selection_shows_the_newly_selected_bonds_color() {
    let (mut app, _) = App::new();
    app.tab.doc = Default::default();
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.bonds[0].color = Color::Custom([18, 52, 86]);
    app.set_selection(Vec::new());
    assert_ne!(app.tab.bond_color_input, "#123456");

    let _ = app.update(Message::InvertSelection);

    assert_eq!(app.tab.selected, vec![a, b]);
    assert_eq!(app.tab.bond_color_input, "#123456");
}

#[test]
fn transform_selection_preserves_expanded_cp_selection_only_on_real_tilt() {
    use reshiki::{document::Document, editing::Transform};

    let mut doc = Document::default();
    let (fe, ring) = crate::canvas::add_cp_ring(&mut doc, Point::default());
    let line = vec![ring[0], fe];
    let expanded = reshiki::scene::ring_line_atoms(&doc, &line).unwrap();

    // Noop tilt and non-tilt transforms leave the centre-line selection alone.
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc.clone();
    app.tab.selected = line.clone();
    let _ = app.update(Message::Transform(Transform::TiltX(0.)));
    assert_eq!(app.tab.selected, line);
    let _ = app.update(Message::Transform(Transform::Rotate(30.)));
    assert_eq!(app.tab.selected, line);

    // Sequential direct tilts expand and preserve selection across axes.
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = doc.clone();
    app.tab.selected = line;
    let _ = app.update(Message::Transform(Transform::TiltX(25.)));
    assert_eq!(app.tab.selected, expanded);
    let _ = app.update(Message::Transform(Transform::TiltY(40.)));
    assert_eq!(app.tab.selected, expanded);

    let mut expected = doc;
    reshiki::editing::transform(&mut expected, &expanded, Transform::TiltX(25.));
    reshiki::editing::transform(&mut expected, &expanded, Transform::TiltY(40.));
    assert_eq!(app.tab.doc, expected);
}
