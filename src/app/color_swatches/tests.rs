use super::*;
use crate::app::{BracketSides, Graphic, Message, Point, typography::ColorScope};
use reshiki::{
    document::History,
    graphics::{GraphicKind, GraphicStyle},
    palette::{Hue, Palette, Row},
    typography::StyleChange,
};

fn app() -> App {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.tab.busy = false;
    app.tab.history = History::default();
    app
}

#[test]
fn document_replacement_distinguishes_a_linked_swatch_from_its_current_rgb() {
    let mut app = app();
    let linked = Paint::Palette(Hue::Blue, Row::Strong);
    let literal = Paint::Custom(Palette::of(&app.tab.doc).rgb(linked));
    app.tab.doc.bonds[0].color = linked;
    app.tab.doc.bonds[1].color = literal;
    app.tab.doc.bonds[2].color = linked;
    app.tab.doc.bonds[3].color = Paint::Paper;
    let before = app.tab.doc.clone();
    app.replace_document_paint(Paint::Ink, Paint::Custom([1, 2, 3]));
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.document_colors(), vec![(linked, 2), (literal, 1)]);
    let rgb = [34, 57, 89];
    app.replace_document_paint(linked, Paint::Custom(rgb));
    let after = app.tab.doc.clone();
    assert_eq!(after.recent_colors, vec![rgb]);
    assert_eq!(after.bonds[0].color, Paint::Custom(rgb));
    assert_eq!(after.bonds[1].color, literal);
    assert_eq!(after.bonds[2].color, Paint::Custom(rgb));
    assert_eq!(after.bonds[3].color, Paint::Paper);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn replacing_with_a_preset_keeps_links_and_does_not_add_an_exact_recent_color() {
    let mut app = app();
    let exact = Paint::Custom([39, 65, 94]);
    let linked = Paint::Palette(Hue::Teal, Row::Strong);
    for bond in app.tab.doc.bonds.iter_mut().take(3) {
        bond.color = exact;
    }
    let before = app.tab.doc.clone();
    app.replace_document_paint(exact, linked);
    assert_eq!(app.document_colors(), vec![(linked, 3)]);
    assert_eq!(app.tab.doc.recent_colors, before.recent_colors);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn drawing_undo_is_suspended_while_editing_a_theme_draft() {
    use crate::app::{color_editor, theme_generator::Action};
    let mut app = app();
    app.set_selection(app.tab.doc.all_ids());
    app.apply_selection_color(Paint::Palette(Hue::Blue, Row::Strong));
    let colored = app.tab.doc.clone();
    assert!(app.tab.history.can_undo());
    let _ = app.update(Message::ThemeGenerator(Action::Open));
    let _ = app.update(Message::ThemeGenerator(Action::Color(
        color_editor::Action::HexInput("#146780".into()),
    )));
    assert!(app.editing_theme_draft());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, colored);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, colored);
    let _ = app.update(Message::ThemeGenerator(Action::Back));
    let _ = app.update(Message::Undo);
    assert_ne!(app.tab.doc, colored);
}

#[test]
fn a_duplicate_saved_color_does_not_discard_either_name() {
    let mut app = app();
    let a = [7, 8, 9];
    let b = [3, 2, 1];
    app.save_color("Metal".into(), a);
    app.save_color("Ligand".into(), b);
    assert!(!app.update_saved_color(a, b));
    assert_eq!(
        app.saved_colors()[0],
        SavedColor {
            name: "Metal".into(),
            rgb: a
        }
    );
    assert_eq!(
        app.saved_colors()[1],
        SavedColor {
            name: "Ligand".into(),
            rgb: b
        }
    );
    assert!(!app.tab.history.can_undo());
}

#[test]
fn strokes_and_fills_are_independent_and_a_swap_is_one_undo_step() {
    let mut app = app();
    let shape = |id, kind| {
        Graphic::dragged(
            id,
            kind,
            Point::new(150., 0.),
            Point::new(208., 62.),
            GraphicStyle::default(),
            BracketSides::Both,
            false,
        )
    };
    let rectangle = app.tab.doc.next_id();
    let line = rectangle + 1;
    app.tab.doc.graphics = vec![
        shape(rectangle, GraphicKind::Rectangle),
        shape(line, GraphicKind::Line),
    ];
    app.tab.selected = app.tab.doc.all_ids();
    let original = app.tab.doc.clone();
    let tint = Paint::Palette(Hue::Teal, Row::Tint);
    let paint = Paint::Custom([144, 3, 21]);
    app.set_color_scope(ColorScope::Fill);
    let _ = app.update(Message::TextStyle(StyleChange::Color(tint)));
    assert_eq!(app.current_selection_color(), Some(tint));
    assert_eq!(app.tab.doc.graphics[0].style.stroke, Paint::Ink);
    assert_eq!(
        app.tab.doc.graphics[1], original.graphics[1],
        "an open line cannot be filled"
    );
    app.set_color_scope(ColorScope::Stroke);
    let _ = app.update(Message::TextStyle(StyleChange::Color(paint)));
    assert_eq!(app.current_selection_color(), Some(paint));
    assert_eq!(app.tab.doc.graphics[0].style.fill, Some(tint));
    assert_eq!(app.tab.doc.graphics[1].style.stroke, paint);
    assert_eq!(app.tab.doc.bonds, original.bonds);
    assert_eq!(app.tab.doc.atoms, original.atoms);
    let before = app.tab.doc.clone();
    app.swap_shape_colors();
    assert_eq!(app.tab.doc.graphics[0].style.fill, Some(paint));
    assert_eq!(app.tab.doc.graphics[0].style.stroke, tint);
    assert_eq!(app.tab.doc.graphics[1], before.graphics[1]);
    assert_eq!(app.current_selection_color(), None, "mixed strokes");
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    app.clear_shape_fill();
    assert_eq!(app.tab.doc.graphics[0].style.fill, None);
    assert_eq!(app.tab.doc.graphics[0].style.stroke, paint);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn a_colored_atom_counts_once_and_restoring_its_theme_keeps_its_font() {
    let mut app = app();
    let paint = Paint::Custom([121, 41, 87]);
    let id = app.tab.doc.atoms[0].id;
    app.tab.doc.atoms[0].element = "N".into();
    app.set_selection(vec![id]);
    app.apply_text_style(StyleChange::Bold(true));
    app.apply_selection_color(paint);
    assert_eq!(app.document_colors(), vec![(paint, 1)]);
    let before = app.tab.doc.clone();
    app.restore_atom_color(id);
    assert!(app.document_colors().is_empty());
    let atom = app.tab.doc.atom(id).unwrap();
    assert!(!atom.display.color_override);
    assert_eq!(atom.text_style.as_ref().unwrap().color, Paint::Ink);
    assert!(atom.text_style.as_ref().unwrap().bold);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}
