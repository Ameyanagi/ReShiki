use super::*;
use crate::app::{Message, inline_text};
use iced::widget::text_editor::{Action as Input, Edit};
use reshiki::document::{Document, Point};

fn app() -> (App, Vec<u64>, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    let a = app.tab.doc.add_atom("C", Point::new(0., 0.));
    let b = app.tab.doc.add_atom("O", Point::new(200., 0.));
    (app, vec![a], vec![b])
}

#[test]
fn normal_actions_add_once_and_renumber_in_one_undo_step() {
    let (mut app, a, b) = app();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::NumberCompound(b.clone()));
    let _ = app.update(Message::NumberCompound(a.clone()));
    assert_eq!(compound_numbers::label(&app.tab.doc, &a).unwrap().text, "1");
    assert_eq!(compound_numbers::label(&app.tab.doc, &b).unwrap().text, "2");
    let numbered = app.tab.doc.clone();
    let _ = app.update(Message::NumberCompound(a.clone()));
    assert_eq!(app.tab.doc, numbered);
    let previous = app.tab.doc.clone();
    app.tab.doc.translate(&a, 400., 0.);
    app.changed(previous);
    let moved = app.tab.doc.clone();
    let commands = app.context_commands();
    assert!(commands.iter().any(|c| c.label == "Renumber" && c.enabled));
    let _ = app.update(Message::RenumberCompounds);
    assert_eq!(compound_numbers::label(&app.tab.doc, &b).unwrap().text, "1");
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, moved);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, numbered);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.compound_numbers.len(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn ordinary_inline_text_edit_pins_override_without_custom_chemical_name() {
    let (mut app, a, b) = app();
    let _ = app.update(Message::NumberCompound(a.clone()));
    let _ = app.update(Message::NumberCompound(b));
    let original = app.tab.doc.clone();
    let id = compound_numbers::label(&app.tab.doc, &a)
        .unwrap()
        .annotation;
    let _ = app.update(Message::InlineText(inline_text::Action::Begin(
        Some(id),
        Point::new(0., 100.),
    )));
    let _ = app.update(Message::CaptionAction(Input::SelectAll));
    let _ = app.update(Message::CaptionAction(Input::Edit(Edit::Paste(
        "2a".to_owned().into(),
    ))));
    assert!(app.finish_inline(true));
    let link = compound_numbers::label(&app.tab.doc, &a).unwrap();
    assert_eq!(link.text, "2a");
    assert!(link.fixed);
    assert!(app.tab.doc.property_captions.is_empty());
    assert!(app.tab.doc.molecule_names.is_empty());
    let edited = app.tab.doc.clone();
    let _ = app.update(Message::RenumberCompounds);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &a).unwrap().text,
        "2a"
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, edited);
}

#[test]
fn editing_a_compound_number_keeps_it_centred_over_the_molecule() {
    let (mut app, a, _b) = app();
    let _ = app.update(Message::NumberCompound(a.clone()));
    let id = compound_numbers::label(&app.tab.doc, &a)
        .unwrap()
        .annotation;
    let centre_before = app
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .centre();
    let _ = app.update(Message::InlineText(inline_text::Action::Begin(
        Some(id),
        Point::new(0., 100.),
    )));
    let _ = app.update(Message::CaptionAction(Input::SelectAll));
    let _ = app.update(Message::CaptionAction(Input::Edit(Edit::Paste(
        "10".to_owned().into(),
    ))));
    assert!(app.finish_inline(true));
    let label = app.tab.doc.annotations.iter().find(|x| x.id == id).unwrap();
    assert_eq!(label.text, "10");
    // The wider box grows about its centre instead of extending to the right,
    // so it stays centred over the molecule it numbers.
    let centre = label.centre();
    assert!(
        (centre.x - centre_before.x).abs() < 0.01,
        "centre x drifted: {} -> {}",
        centre_before.x,
        centre.x
    );
    assert!(
        (centre.y - centre_before.y).abs() < 0.01,
        "centre y drifted: {} -> {}",
        centre_before.y,
        centre.y
    );
}

#[test]
fn editing_a_compound_number_in_the_text_panel_keeps_it_centred() {
    let (mut app, a, _b) = app();
    let _ = app.update(Message::NumberCompound(a.clone()));
    let id = compound_numbers::label(&app.tab.doc, &a)
        .unwrap()
        .annotation;
    // Selecting the number loads it into the right-panel text editor.
    app.set_selection(vec![id]);
    app.sync_typography();
    let centre_before = app
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .centre();
    let _ = app.update(Message::CaptionAction(Input::SelectAll));
    let _ = app.update(Message::CaptionAction(Input::Edit(Edit::Paste(
        "10".to_owned().into(),
    ))));
    let label = app.tab.doc.annotations.iter().find(|x| x.id == id).unwrap();
    assert_eq!(label.text, "10");
    // The panel applies live on each keystroke; the box must still grow about
    // its centre instead of extending to the right.
    let centre = label.centre();
    assert!(
        (centre.x - centre_before.x).abs() < 0.01,
        "centre x drifted: {} -> {}",
        centre_before.x,
        centre.x
    );
    assert!(
        (centre.y - centre_before.y).abs() < 0.01,
        "centre y drifted: {} -> {}",
        centre_before.y,
        centre.y
    );
}

fn act(app: &mut App, action: super::Action) {
    let _ = app.update(Message::CompoundLabels(action));
}

#[test]
fn font_size_keeps_compound_captions_anchored_in_a_mixed_selection() {
    use super::dialog::Action as A;

    let (mut app, carbon, oxygen) = app();
    act(&mut app, A::Open(carbon.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Apply);
    let _ = app.update(Message::NumberCompound(oxygen.clone()));
    let number = compound_numbers::label(&app.tab.doc, &carbon)
        .unwrap()
        .annotation;
    let moved = compound_numbers::label(&app.tab.doc, &oxygen)
        .unwrap()
        .annotation;
    app.tab.doc.translate(&[moved], 32., 19.);
    // An unlinked copy has identical alignment and text but a fixed insertion point.
    let mut free = app
        .tab
        .doc
        .annotations
        .iter()
        .find(|a| a.id == number)
        .unwrap()
        .clone();
    free.id = app.tab.doc.next_id();
    free.position = Point::new(450., 100.);
    let plain = free.id;
    app.tab.doc.annotations.push(free);
    app.set_selection(vec![number, moved, plain]);

    let before = app.tab.doc.clone();
    let _ = app.update(Message::FontSize("24".into()));
    let _ = app.update(Message::ApplyFontSize);
    let after = app.tab.doc.clone();
    assert_eq!(after.compound_numbers, before.compound_numbers);
    for old in &before.annotations {
        let new = after.annotations.iter().find(|a| a.id == old.id).unwrap();
        assert_eq!(new.format.style.size_pt, 24.);
        assert!(new.size().0 > old.size().0);
        if old.id == number {
            assert!((new.centre().x - old.centre().x).abs() < 0.001);
            assert_eq!(new.position.y, old.position.y);
        } else if old.id == moved {
            assert!(new.centre().distance(old.centre()) < 0.001);
        } else {
            assert_eq!(new.position, old.position);
        }
    }
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);
}

#[test]
fn selecting_a_compound_caption_keeps_the_keyboard_point_without_covering_the_text() {
    use super::dialog::Action as A;
    use crate::canvas::Edit as CanvasEdit;
    use reshiki::keyboard_drawing::Target;
    let (mut app, carbon, _) = app();
    act(&mut app, A::Open(carbon.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Apply);
    let id = compound_numbers::label(&app.tab.doc, &carbon)
        .unwrap()
        .annotation;
    let caption = app.tab.doc.annotations.iter().find(|a| a.id == id).unwrap();
    assert_eq!(caption.text, "3a");
    let point = caption.centre();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Canvas(CanvasEdit::SelectAt(vec![id], point)));
    assert_eq!(app.tab.selected, [id]);
    assert!(app.keyboard_drawing_active());
    assert_eq!(app.tab.keyboard_drawing.point(&app.tab.doc), Some(point));
    assert!(!app.keyboard_marker_visible());

    let away = point.offset(100., 100.);
    let _ = app.update(Message::Canvas(CanvasEdit::Hover(Some(away))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Blank(away));
    assert!(app.keyboard_marker_visible());
    let _ = app.update(Message::Canvas(CanvasEdit::Hover(Some(point))));
    assert!(!app.keyboard_marker_visible());
    let atom = app.tab.doc.atom(carbon[0]).unwrap().position;
    let _ = app.update(Message::Canvas(CanvasEdit::Hover(Some(atom))));
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(carbon[0]));
    assert!(app.keyboard_marker_visible());
    assert_eq!(app.tab.doc, before);
}

#[test]
fn shared_labels_match_across_tabs_without_copying_the_yield_or_editing_the_parent() {
    use super::dialog::{Action as A, Source};
    let (mut app, carbon, _) = app();
    let duplicate = app.tab.doc.add_atom("C", Point::new(400., 0.));
    let before = app.tab.doc.clone();
    app.tab.selected = carbon.clone();
    act(&mut app, A::Open(vec![]));
    assert!(app.compound_labels.open());
    act(&mut app, A::Label("3a".to_owned()));
    act(&mut app, A::Caption("({number}), 82%".into()));
    act(&mut app, A::Apply);
    assert!(!app.compound_labels.open(), "{}", app.status);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &carbon).unwrap().text,
        "(3a), 82%"
    );
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &[duplicate])
            .unwrap()
            .text,
        "3a"
    );
    assert_eq!(app.tab.doc.compound_numbers.len(), 2);
    let labeled = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, labeled);
    let source = Source::Drawing(app.tab.id, app.tab.file_epoch, app.tab.name());
    app.add_tab();
    app.tab.busy = false;
    let n = app.tab.doc.add_atom("N", Point::new(-100., 0.));
    let c = app.tab.doc.add_atom("C", Point::new(50., 0.));
    let other = app.tab.doc.clone();
    act(&mut app, A::Open(vec![]));
    act(&mut app, A::Source(source));
    act(&mut app, A::Start("7".into()));
    act(&mut app, A::Apply);
    assert!(!app.compound_labels.open(), "{}", app.status);
    let file = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(compound_numbers::label(&file, &[c]).unwrap().text, "3a");
    assert_eq!(compound_numbers::label(&file, &[n]).unwrap().text, "7");
    assert_eq!(app.strip().next().unwrap().doc, labeled);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, other);
    act(&mut app, A::Open(vec![n]));
    act(&mut app, A::Source(Source::Last(2)));
    act(&mut app, A::Apply);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &[n]).unwrap().text,
        "7"
    );
    assert_eq!(app.tab.doc.compound_numbers.len(), 1);
    app.select_tab(0);
    assert_eq!(app.tab.doc, labeled);
}

#[test]
fn invalid_start_and_stale_selection_leave_the_drawing_and_history_untouched() {
    use super::dialog::Action as A;
    let (mut app, a, _) = app();
    let before = app.tab.doc.clone();
    act(&mut app, A::Open(a));
    act(&mut app, A::Start("0".into()));
    act(&mut app, A::Apply);
    assert!(app.compound_labels.open());
    assert_eq!(app.tab.doc, before);
    act(&mut app, A::Start("8".into()));
    app.tab.file_epoch += 1;
    act(&mut app, A::Apply);
    assert!(app.compound_labels.open());
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.history.undo_frames().count(), 0);
    act(&mut app, A::Close);
    assert!(!app.compound_labels.open());
}

#[test]
fn manual_occurrence_only_changes_one_caption_and_existing_scope_keeps_other_atoms_bare() {
    use super::dialog::{Action as A, Scope};
    let (mut app, a, _) = app();
    let same = app.tab.doc.add_atom("C", Point::new(400., 0.));
    act(&mut app, A::Open(a.clone()));
    act(&mut app, A::Local(true));
    act(&mut app, A::Label("cis-4".into()));
    act(&mut app, A::Apply);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &a).unwrap().text,
        "cis-4"
    );
    assert!(compound_numbers::label(&app.tab.doc, &[same]).is_none());
    let before = app.tab.doc.clone();
    act(&mut app, A::Open(vec![]));
    act(&mut app, A::Scope(Scope::Existing));
    act(&mut app, A::Apply);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn an_occurrence_only_caption_cannot_take_another_compounds_label() {
    use super::dialog::Action as A;
    let (mut app, carbon, oxygen) = app();
    let query = app.tab.doc.add_atom("*", Point::new(400., 0.));
    act(&mut app, A::Open(carbon.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Caption("({number}), 82%".into()));
    act(&mut app, A::Apply);
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    for target in [oxygen.as_slice(), &[query]] {
        act(&mut app, A::Open(target.to_vec()));
        act(&mut app, A::Local(true));
        act(&mut app, A::Label("3a".into()));
        act(&mut app, A::Apply);
        assert!(app.compound_labels.open());
        assert!(app.status.contains("3a"), "{}", app.status);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.revision, revision);
        act(&mut app, A::Close);
    }
    act(&mut app, A::Open(vec![query]));
    act(&mut app, A::Local(true));
    act(&mut app, A::Label("4b".into()));
    act(&mut app, A::Apply);
    assert!(!app.compound_labels.open(), "{}", app.status);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &[query])
            .unwrap()
            .text,
        "4b"
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn a_label_field_owns_keyboard_input_until_escape_or_a_tab_change() {
    use super::dialog::Action as A;
    let (mut app, carbon, _) = app();
    app.set_selection(carbon.clone());
    app.number_compound(&carbon);
    let before = app.tab.doc.clone();
    act(&mut app, A::Open(carbon.clone()));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(app.compound_labels.open());
    let _ = app.update(Message::Escape);
    assert!(!app.compound_labels.open());
    act(&mut app, A::Open(carbon));
    app.add_tab();
    assert!(!app.compound_labels.open());
    act(&mut app, A::Apply);
    assert!(app.tab.doc.compound_numbers.is_empty());
    assert_eq!(app.strip().next().unwrap().doc, before);
}

#[test]
fn a_yield_edit_after_reopening_keeps_the_inherited_automatic_suffix() {
    use super::dialog::{Action as A, Source};
    let (mut source, carbon, _) = app();
    act(&mut source, A::Open(carbon));
    act(&mut source, A::Label("3a".into()));
    act(&mut source, A::Apply);
    let parent = Source::Drawing(source.tab.id, source.tab.file_epoch, source.tab.name());
    source.add_tab();
    source.tab.busy = false;
    let a = source.tab.doc.add_atom("C", Point::new(40., 0.));
    let b = source.tab.doc.add_atom("C", Point::new(180., 0.));
    act(&mut source, A::Open(vec![]));
    act(&mut source, A::Source(parent));
    act(&mut source, A::Apply);
    let (mut reopened, _) = App::new();
    reopened.tab.busy = false;
    let saved = Document::from_native_file(&source.tab.doc.file_json().unwrap()).unwrap();
    reopened.tab.doc = saved.clone();
    act(&mut reopened, A::Open(vec![a]));
    act(&mut reopened, A::Caption("({number}), 93%".into()));
    act(&mut reopened, A::Apply);
    let changed = compound_numbers::label(&reopened.tab.doc, &[a]).unwrap();
    assert_eq!(changed.text, "(3a), 93%");
    assert!(changed.is_automatic());
    assert_eq!(
        compound_numbers::label(&reopened.tab.doc, &[b])
            .unwrap()
            .text,
        "3a"
    );
    let _ = reopened.update(Message::Undo);
    assert_eq!(reopened.tab.doc, saved);
    act(&mut reopened, A::Open(vec![a]));
    act(&mut reopened, A::Start("8".into()));
    act(&mut reopened, A::Apply);
    assert!(
        reopened
            .tab
            .doc
            .compound_numbers
            .iter()
            .all(|n| n.text == "8")
    );
}

#[tokio::test]
#[ignore = "Opt-in desktop controls for compound labels"]
async fn the_source_picker_exposes_the_current_series_and_accepts_the_named_parent() {
    use super::dialog::Action as A;
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::widget::{Operation, operation};
    use reshiki::accessibility::SetValue;
    let (mut app, a, _) = app();
    let size = crate::MIN_DESKTOP_SIZE;
    let _ = app.update(Message::WindowSize(size));
    act(&mut app, A::Open(a));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Apply);
    let source_label = format!("Tab 1 · {}", app.tab.name());
    app.add_tab();
    app.tab.busy = false;
    let target = app.tab.doc.add_atom("C", Point::default());
    act(&mut app, A::Open(vec![]));
    let mut ui = Ui::new(size, false).await;
    let id = "compound-label-source";
    let source = |ui: &mut Ui, app: &App| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|n| n.id == id && n.visible_bounds.is_some())
            .unwrap()
            .value
            .unwrap()
    };
    assert_eq!(source(&mut ui, &app), "New series");
    let mut edit = SetValue::<Message>::new(id, source_label.clone());
    ui.operate(&app, &mut operation::black_box(&mut edit));
    let operation::Outcome::Some(action) = edit.finish() else {
        panic!("missing source tab")
    };
    let _ = app.update(action);
    assert_eq!(source(&mut ui, &app), source_label);
    ui.activate(&mut app, "compound-label-apply");
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &[target])
            .unwrap()
            .text,
        "3a"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::test]
#[ignore = "Opt-in desktop controls for file and in-place numbering"]
async fn this_drawing_is_a_source_for_files_but_not_for_renaming_a_peer() {
    use super::dialog::Action as A;
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::widget::{Operation, operation};
    use reshiki::accessibility::SetValue;

    let (mut app, first, _) = app();
    let peer = [app.tab.doc.add_atom("C", Point::new(400., 0.))];
    let size = crate::MIN_DESKTOP_SIZE;
    let _ = app.update(Message::WindowSize(size));
    act(&mut app, A::Open(first.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Caption("{number} (81%)".into()));
    act(&mut app, A::Apply);
    let before = app.tab.doc.clone();
    assert_eq!(compound_numbers::label(&before, &peer).unwrap().text, "3a");

    let mut ui = Ui::new(size, false).await;
    let choose = |ui: &mut Ui, app: &App, name: &str| {
        let mut edit = SetValue::<Message>::new("compound-label-source", name.into());
        ui.operate(app, &mut operation::black_box(&mut edit));
        edit.finish()
    };
    act(&mut app, A::Open(peer.to_vec()));
    assert!(matches!(
        choose(&mut ui, &app, "New series"),
        operation::Outcome::Some(_)
    ));
    assert!(matches!(
        choose(&mut ui, &app, "This drawing"),
        operation::Outcome::None
    ));
    act(&mut app, A::Label("7b".into()));
    act(&mut app, A::Apply);
    assert!(!app.compound_labels.open(), "{}", app.status);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &first).unwrap().text,
        "7b (81%)"
    );
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &peer).unwrap().text,
        "7b"
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);

    act(&mut app, A::Open(peer.to_vec()));
    act(&mut app, A::Files);
    assert!(matches!(
        choose(&mut ui, &app, "This drawing"),
        operation::Outcome::Some(Message::CompoundBatch(super::batch::Action::Source(_)))
    ));
}

#[test]
fn changing_the_number_updates_only_the_reference_inside_each_custom_caption() {
    use super::dialog::Action as A;
    let (mut app, a, oxygen) = app();
    let copies = [
        a[0],
        app.tab.doc.add_atom("C", Point::new(400., 0.)),
        app.tab.doc.add_atom("C", Point::new(600., 0.)),
        app.tab.doc.add_atom("C", Point::new(800., 0.)),
        app.tab.doc.add_atom("C", Point::new(1000., 0.)),
    ];
    let templates = [
        "{number} (81%)",
        "{number}",
        "({number})",
        "{number} (R=Me)",
        "Product {number} from 3a (≥81%, R=Me)",
    ];
    act(&mut app, A::Open(a.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Apply);
    for (id, template) in copies.into_iter().zip(templates) {
        // An annotation selection opens just its own reference.
        let annotation = compound_numbers::label(&app.tab.doc, &[id])
            .unwrap()
            .annotation;
        app.set_selection(vec![annotation]);
        act(&mut app, A::Open(Vec::new()));
        act(&mut app, A::Caption(template.into()));
        act(&mut app, A::Apply);
        assert!(!app.compound_labels.open(), "{}", app.status);
        let link = compound_numbers::label(&app.tab.doc, &[id]).unwrap();
        assert_eq!(link.text, template.replace("{number}", "3a"));
        assert_eq!(link.is_automatic(), id != a[0]);
        assert_eq!(link.annotation, annotation);
    }
    assert!(compound_numbers::label(&app.tab.doc, &oxygen).is_none());
    let restored = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    assert_eq!(restored.compound_numbers, app.tab.doc.compound_numbers);
    let (mut reopened, _, _) = self::app();
    reopened.tab.doc = restored.clone();
    // Rename from a linked copy, not from the original assignment.
    act(&mut reopened, A::Open(vec![copies[3]]));
    act(&mut reopened, A::Label("107b".into()));
    act(&mut reopened, A::Apply);
    assert!(!reopened.compound_labels.open(), "{}", reopened.status);
    for (id, template) in copies.into_iter().zip(templates) {
        let link = compound_numbers::label(&reopened.tab.doc, &[id]).unwrap();
        assert_eq!(link.text, template.replace("{number}", "107b"));
    }
    let applied = reopened.tab.doc.clone();
    let _ = reopened.update(Message::Undo);
    assert_eq!(reopened.tab.doc, restored);
    let _ = reopened.update(Message::Redo);
    assert_eq!(reopened.tab.doc, applied);
}

#[test]
fn properties_tracks_shared_caption_edits_and_opens_the_live_editor_on_typing() {
    use super::dialog::Action as A;
    use iced::widget::text_editor::Motion;

    let (mut app, original, _) = app();
    let copy = [app.tab.doc.add_atom("C", Point::new(400., 0.))];
    act(&mut app, A::Open(original.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Apply);
    let id = compound_numbers::label(&app.tab.doc, &copy)
        .unwrap()
        .annotation;
    app.set_selection(vec![id]);
    let check = |app: &App, expected: &str| {
        assert_eq!(app.tab.caption_target, Some(id));
        assert_eq!(app.tab.caption, expected);
        assert_eq!(app.tab.caption_editor.text(), expected);
        let caption = app.tab.doc.annotations.iter().find(|a| a.id == id).unwrap();
        assert_eq!(caption.text, expected);
        assert_eq!(app.tab.caption_format, caption.format);
    };
    act(&mut app, A::Open(vec![]));
    act(&mut app, A::Caption("Product {number} (81%, R=Me)".into()));
    act(&mut app, A::Apply);
    check(&app, "Product 3a (81%, R=Me)");

    // Editing a peer also rewrites the selected occurrence.
    act(&mut app, A::Open(original.clone()));
    act(&mut app, A::Label("7b".into()));
    act(&mut app, A::Apply);
    check(&app, "Product 7b (81%, R=Me)");
    let _ = app.update(Message::Undo);
    check(&app, "Product 3a (81%, R=Me)");
    let _ = app.update(Message::Redo);
    check(&app, "Product 7b (81%, R=Me)");

    let before = app.tab.doc.clone();
    let _ = app.update(Message::CaptionAction(Input::Move(Motion::DocumentEnd)));
    let _ = app.update(Message::CaptionAction(Input::Edit(Edit::Insert('x'))));
    assert!(app.compound_labels.open());
    assert_eq!(app.tab.doc, before);
    act(&mut app, A::Apply);
    check(&app, "Product 7b (81%, R=Me)x");
    let _ = app.update(Message::Undo);
    check(&app, "Product 7b (81%, R=Me)");
    act(&mut app, A::Open(vec![id]));
    act(&mut app, A::Caption("Product {number} (92%, R=Me)".into()));
    act(&mut app, A::Apply);
    check(&app, "Product 7b (92%, R=Me)");
    let link = compound_numbers::label(&app.tab.doc, &copy).unwrap();
    assert!(link.reference.as_ref().unwrap().automatic);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &original)
            .unwrap()
            .text,
        "7b"
    );
}

#[test]
fn typing_at_the_number_or_in_an_identical_note_uses_the_selected_range() {
    use super::dialog::Action as A;
    use iced::widget::text_editor::{Cursor, Position};
    let (mut app, a, _) = app();
    act(&mut app, A::Open(a.clone()));
    act(&mut app, A::Label("3a".into()));
    act(&mut app, A::Caption("α 3a | {number} (3a)".into()));
    act(&mut app, A::Apply);
    let id = compound_numbers::label(&app.tab.doc, &a)
        .unwrap()
        .annotation;
    app.set_selection(vec![id]);
    for (index, replacement, expected, label) in [
        (0, "β", "α β | 3a (3a)", "3a"),
        (1, "7b", "α 3a | 7b (3a)", "7b"),
        (2, "98%", "α 3a | 3a (98%)", "3a"),
    ] {
        let col = app.tab.caption.match_indices("3a").nth(index).unwrap().0;
        app.tab.caption_editor.move_to(Cursor {
            position: Position {
                line: 0,
                column: col,
            },
            selection: Some(Position {
                line: 0,
                column: col + 2,
            }),
        });
        let _ = app.update(Message::CaptionAction(Input::Edit(Edit::Paste(
            std::sync::Arc::new(replacement.to_owned()),
        ))));
        assert!(app.compound_labels.open());
        act(&mut app, A::Apply);
        let link = compound_numbers::label(&app.tab.doc, &a).unwrap();
        assert_eq!(link.text, expected);
        assert_eq!(link.label_text(), label);
        let _ = app.update(Message::Undo);
    }
}

#[test]
fn a_local_caption_keeps_its_format_controls_and_opens_its_own_editor_on_canvas() {
    use super::dialog::Action as A;
    use reshiki::typography::StyleChange;
    let (mut app, a, _) = app();
    act(&mut app, A::Open(a.clone()));
    act(&mut app, A::Local(true));
    act(&mut app, A::Label("4a".into()));
    act(&mut app, A::Caption("({number})".into()));
    act(&mut app, A::Apply);
    let id = compound_numbers::label(&app.tab.doc, &a)
        .unwrap()
        .annotation;
    app.set_selection(vec![id]);
    let _ = app.update(Message::CaptionAction(Input::SelectAll));
    let _ = app.update(Message::TextStyle(StyleChange::Italic(true)));
    assert!(app.tab.doc.annotations[0].format.at(0).italic);
    assert!(!app.compound_labels.open());
    let _ = app.update(Message::Canvas(crate::canvas::Edit::BeginText(id)));
    assert!(app.compound_labels.open());
    assert!(app.tab.inline_text.is_none());
    act(&mut app, A::Caption("{number} (R=Et)".into()));
    act(&mut app, A::Apply);
    let link = compound_numbers::label(&app.tab.doc, &a).unwrap();
    assert!(link.reference.as_ref().unwrap().local);
    assert_eq!(app.tab.caption_editor.text(), "4a (R=Et)");
}

#[test]
fn invalid_caption_keeps_the_dialog_open_until_one_number_is_inserted() {
    use super::dialog::Action as A;
    use iced::widget::text_input;
    let (mut app, a, _) = app();
    let original = app.tab.doc.clone();
    let revision = app.tab.revision;
    act(&mut app, A::Open(a.clone()));
    act(&mut app, A::Label("3a".into()));
    for text in ["{number} and {number}", "Product: ", ""] {
        act(&mut app, A::Caption(text.into()));
        act(&mut app, A::Apply);
        assert!(app.compound_labels.open());
        assert_eq!(app.tab.doc, original);
        assert_eq!(app.tab.revision, revision);
    }
    let mut state = text_input::State::<
        <iced::Renderer as iced::advanced::text::Renderer>::Paragraph,
    >::default();
    act(&mut app, A::Caption("α-e\u{301} OLD (81%)".into()));
    state.select_range(7, 4);
    act(&mut app, A::Cursor(state.cursor()));
    act(&mut app, A::InsertNumber);
    act(&mut app, A::Apply);
    assert!(!app.compound_labels.open(), "{}", app.status);
    let link = compound_numbers::label(&app.tab.doc, &a).unwrap();
    assert_eq!(link.text, "α-e\u{301} 3a (81%)");
    act(&mut app, A::Open(a.clone()));
    act(&mut app, A::Preset("({number})"));
    act(&mut app, A::Apply);
    assert_eq!(
        compound_numbers::label(&app.tab.doc, &a).unwrap().text,
        "(3a)"
    );
}

#[test]
fn inline_font_only_edit_on_sequential_caption_keeps_top_clearance_wraps_and_preserves_manual_centre()
 {
    use reshiki::typography::StyleChange;
    // 1. Anchored sequential caption: inline font increase keeps top edge fixed
    //    (grows downward) and keeps horizontal centre aligned.
    let (mut editor, a, _) = app();
    let _ = editor.update(Message::NumberCompound(a.clone()));
    let id = compound_numbers::label(&editor.tab.doc, &a)
        .unwrap()
        .annotation;
    let before = editor
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .clone();
    let _ = editor.update(Message::InlineText(inline_text::Action::Begin(
        Some(id),
        before.position,
    )));
    let _ = editor.update(Message::CaptionAction(Input::SelectAll));
    let _ = editor.update(Message::TextStyle(StyleChange::Size(24.)));
    assert!(editor.finish_inline(true));
    let after = editor
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .clone();
    assert!(after.size().1 > before.size().1);
    assert!(
        (after.position.y - before.position.y).abs() < 0.01,
        "anchored inline font edit must keep top edge fixed: before={} after={}",
        before.position.y,
        after.position.y
    );
    assert!(
        (after.centre().x - before.centre().x).abs() < 0.01,
        "anchored inline font edit must stay horizontally centred"
    );

    // 2. Manually moved sequential caption: inline font increase preserves its
    //    manual centre without double-applying the centre correction.
    let mut moved_app = editor;
    let prev = moved_app.tab.doc.clone();
    moved_app.tab.doc.translate(&[id], 30., 25.);
    moved_app.changed(prev);
    let before_moved = moved_app
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .clone();
    let _ = moved_app.update(Message::InlineText(inline_text::Action::Begin(
        Some(id),
        before_moved.position,
    )));
    let _ = moved_app.update(Message::CaptionAction(Input::SelectAll));
    let _ = moved_app.update(Message::TextStyle(StyleChange::Size(36.)));
    assert!(moved_app.finish_inline(true));
    let after_moved = moved_app
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .clone();
    assert!(
        after_moved.centre().distance(before_moved.centre()) < 0.01,
        "manually placed caption must preserve its centre without double-correction: before={:?} after={:?}",
        before_moved.centre(),
        after_moved.centre()
    );

    // 3. Crowded anchored sequential caption: inline font increase triggers wrapping
    //    and keeps its top clearance intact.
    let (mut crowded, _, _) = app();
    crowded.tab.doc = Document::default();
    let left_atom = crowded.tab.doc.add_atom("C", Point::new(0., 0.));
    let right_atom = crowded.tab.doc.add_atom("C", Point::new(220., 0.));
    let _ = crowded.update(Message::NumberCompound(vec![left_atom]));
    let _ = crowded.update(Message::NumberCompound(vec![right_atom]));
    let left_id = compound_numbers::label(&crowded.tab.doc, &[left_atom])
        .unwrap()
        .annotation;
    // Give the sequential caption a multi-word override that fits on one line at
    // default size, then enlarge its font inline so it crowds its neighbor.
    let _ = crowded.update(Message::InlineText(inline_text::Action::Begin(
        Some(left_id),
        Point::default(),
    )));
    let _ = crowded.update(Message::CaptionAction(Input::SelectAll));
    let _ = crowded.update(Message::CaptionAction(Input::Edit(Edit::Paste(
        "Product 1a (81%, R=Me)".to_owned().into(),
    ))));
    assert!(crowded.finish_inline(true));
    let before_crowd = crowded
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == left_id)
        .unwrap()
        .clone();
    assert!(before_crowd.format.width_pt.is_none());
    let _ = crowded.update(Message::InlineText(inline_text::Action::Begin(
        Some(left_id),
        before_crowd.position,
    )));
    let _ = crowded.update(Message::CaptionAction(Input::SelectAll));
    let _ = crowded.update(Message::TextStyle(StyleChange::Size(18.)));
    assert!(crowded.finish_inline(true));
    let after_crowd = crowded
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id == left_id)
        .unwrap()
        .clone();
    let right_caption = crowded
        .tab
        .doc
        .annotations
        .iter()
        .find(|x| x.id != left_id)
        .unwrap()
        .clone();
    assert!(
        after_crowd.format.width_pt.is_some(),
        "crowded anchored inline font edit must trigger wrapping"
    );
    assert!(
        after_crowd.bounds().1.x < right_caption.position.x,
        "wrapped caption must stay clear of its neighbor"
    );
    assert!(
        (after_crowd.position.y - before_crowd.position.y).abs() < 0.01,
        "wrapped caption must keep its top clearance"
    );
}
