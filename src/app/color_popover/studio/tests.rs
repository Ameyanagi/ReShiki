use super::*;
use crate::app::color_popover::StudioAction as Studio;
use crate::canvas::Edit;
use reshiki::document::{History, Point as World};

const RUST: Rgb = [180, 80, 20];

fn app() -> App {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    app.tab.busy = false;
    app.tab.selected = app.tab.doc.all_ids();
    app.tab.history = History::default();
    app
}
fn act(app: &mut App, action: Studio) {
    let _ = app.update(Message::ColorStudio(action));
}
fn choose(app: &mut App, rgb: Rgb) {
    let mode = app.tab.doc.canvas_theme;
    let theme_l = app.theme_lightness(Row::Strong);
    if let Some(session) = &mut app.color_studio.session {
        session.editor = Editor::new(rgb, mode, theme_l);
    }
}

#[test]
fn a_clicked_bond_alone_changes_and_the_scope_returns() {
    let mut app = app();
    let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
    let before = app.tab.doc.clone();
    let edit = Studio::Edit {
        scope: ColorScope::Bonds,
        only: Some(vec![a, b]),
    };
    act(&mut app, edit.clone());
    assert!(app.color_studio.picking());
    assert_eq!(app.tab.color_scope, ColorScope::Bonds);
    choose(&mut app, RUST);
    let _ = app.update(Message::Escape);
    assert!(app.style_menu.is_none());
    assert_eq!(app.tab.color_scope, ColorScope::All);
    assert_eq!(app.tab.doc, before, "Opening and canceling change nothing");
    assert!(!app.tab.history.can_undo());

    act(&mut app, edit);
    choose(&mut app, RUST);
    act(&mut app, Studio::Apply);
    assert!(app.style_menu.is_none(), "Apply returns to the drawing");
    assert_eq!(app.tab.color_scope, ColorScope::All);
    let colored = |bond: &&reshiki::document::Bond| bond.color == Paint::Custom(RUST);
    assert_eq!(app.tab.doc.bonds.iter().filter(colored).count(), 1);
    assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(RUST));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc.bonds, before.bonds, "One Undo step");
    assert!(!app.tab.history.can_undo());
}

#[test]
fn the_toolbar_picker_returns_to_the_swatches_and_other_commands_drop_it() {
    let mut app = app();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::StyleMenu(Action::Color));
    act(&mut app, Studio::Pick(Target::Selection));
    choose(&mut app, RUST);
    let _ = app.update(Message::Escape);
    assert!(app.style_menu.is_some() && !app.color_studio.picking());
    act(&mut app, Studio::Pick(Target::Selection));
    choose(&mut app, RUST);
    let _ = app.update(Message::StyleMenu(Action::Close));
    assert!(app.style_menu.is_none() && !app.color_studio.picking());
    assert_eq!(app.tab.doc, before);
}

#[test]
fn every_use_changes_without_changing_the_selection() {
    let mut app = app();
    let old = Paint::Custom([10, 90, 160]);
    for bond in &mut app.tab.doc.bonds {
        bond.color = old;
    }
    app.tab.selected.clear();
    assert_eq!(app.uses_of(old), app.tab.doc.bonds.len());
    act(&mut app, Studio::Pick(Target::Uses(old)));
    choose(&mut app, RUST);
    act(&mut app, Studio::Apply);
    assert!(
        app.tab
            .doc
            .bonds
            .iter()
            .all(|b| b.color == Paint::Custom(RUST))
    );
    assert_eq!(app.uses_of(old), 0, "The cached uses follow the edit");
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.bonds.iter().all(|b| b.color == old));
}

#[test]
fn saved_swatches_are_named_edited_and_removed_without_touching_the_drawing() {
    let mut app = app();
    app.appearance.saved_colors.clear();
    let before = app.tab.doc.clone();
    let _ = app.update(Message::StyleMenu(Action::Color));
    act(&mut app, Studio::BeginSave(RUST));
    act(&mut app, Studio::Name(" Ligand ".into()));
    act(&mut app, Studio::Save);
    assert_eq!(app.saved_name(RUST), Some("Ligand"));
    act(&mut app, Studio::BeginSave(RUST));
    act(&mut app, Studio::Name("Metal".into()));
    act(&mut app, Studio::Save);
    assert_eq!(app.saved_colors().len(), 1, "Renaming keeps one swatch");
    assert_eq!(app.saved_name(RUST), Some("Metal"));
    act(&mut app, Studio::Pick(Target::Saved(RUST)));
    choose(&mut app, [1, 2, 3]);
    act(&mut app, Studio::Apply);
    assert_eq!(app.saved_name([1, 2, 3]), Some("Metal"));
    assert_eq!(app.saved_name(RUST), None);
    act(&mut app, Studio::Remove([1, 2, 3]));
    assert!(app.saved_colors().is_empty());
    assert_eq!(app.tab.doc, before);
    assert!(app.style_menu.is_some());
}

#[test]
fn the_menu_offers_the_clicked_object_inside_a_larger_selection() {
    let mut app = app();
    let selected = app.tab.selected.clone();
    let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
    let before = app.tab.doc.clone();
    app.edit(Edit::ContextMenu {
        position: iced::Point::new(30., 40.),
        at: World::default(),
        selected: selected.clone(),
        hit: vec![a, b],
    });
    assert!(
        app.main_context_menu_action("Edit selection color…")
            .is_some()
    );
    assert_eq!(app.tab.selected, selected);
    app.edit(Edit::ContextMenu {
        position: iced::Point::new(30., 40.),
        at: World::default(),
        selected: vec![a, b],
        hit: vec![a, b],
    });
    let action = app.main_context_menu_action("Edit bond color…").unwrap();
    let _ = app.update(action);
    assert!(app.color_studio.picking());
    assert_eq!(app.tab.color_scope, ColorScope::Bonds);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn the_background_picker_adds_a_color_and_closes() {
    use crate::app::settings_page::Action as Settings;
    let mut app = app();
    let _ = app.update(Message::Settings(Settings::AddColor));
    assert!(
        app.background_picker().is_none(),
        "The rich picker is opt-in"
    );
    act(&mut app, Studio::Background);
    assert!(app.background_picker().is_some());
    let _ = app.update(Message::Settings(Settings::PickColor(RUST)));
    assert_eq!(app.appearance.custom_background, RUST);
    let _ = app.update(Message::Settings(Settings::AddColor));
    assert!(app.background_picker().is_none());
}

#[test]
fn the_background_picker_takes_the_themes_tint_lightness_and_cancels_cleanly() {
    let mut app = app();
    app.tab.doc.color_theme = reshiki::canvas_theme::ColorTheme::Pastel;
    app.tab.doc.canvas_theme = CanvasTheme::Dark;
    let stored = [30, 42, 68];
    app.appearance.custom_background = stored;
    act(&mut app, Studio::Background);
    let shown = |app: &App| app.color_studio.background.as_ref().unwrap().color();
    assert_eq!(shown(&app), stored, "Opening keeps the exact color");
    for action in [
        color_editor::Action::SetHue(0.5),
        color_editor::Action::SetChroma(0.02),
    ] {
        act(&mut app, Studio::BackgroundEditor(action));
        let l = reshiki::color_contrast::Oklch::from_rgb(shown(&app)).l;
        assert!((l - 0.53).abs() < 0.005, "{l}");
    }
    act(&mut app, Studio::Background);
    assert!(app.background_picker().is_none());
    assert_eq!(app.appearance.custom_background, stored);
}

/// Two filled rectangles with a gradient, a caption and an arrow.
fn panels() -> App {
    use reshiki::document::{Annotation, Arrow};
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle};
    let mut app = app();
    for id in [101, 102] {
        app.tab.doc.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            World::new(id as f32 * 100., 0.),
            World::new(id as f32 * 100. + 80., 40.),
            GraphicStyle {
                fill: Some(Paint::Palette(Hue::Teal, Row::Tint)),
                ..Default::default()
            },
            BracketSides::Both,
            false,
        ));
    }
    app.tab.doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 103,
        position: World::new(0., 200.),
        text: "Label".into(),
        format: Default::default(),
    });
    app.tab.doc.arrows.push(Arrow::new(
        104,
        World::new(0., 300.),
        World::new(60., 300.),
        app.tab.arrow_style,
        Default::default(),
    ));
    app
}
fn select(app: &mut App, ids: Vec<u64>) {
    app.set_selection(ids);
    app.tab.history = History::default();
}

#[test]
fn every_panel_field_cancels_cleanly_and_applies_as_one_undo_step() {
    use crate::app::color_popover::Part;
    use crate::app::graphics::{Action as Graphics, GradientChoice};
    let mut app = panels();
    let ring = app.tab.doc.atoms.iter().map(|a| a.id).collect::<Vec<_>>();
    select(&mut app, vec![101, 102]);
    let _ = app.update(Message::Graphics(Graphics::Gradient(
        GradientChoice::Linear,
    )));
    for (entry, ids) in [
        (Entry::Bond, ring),
        (Entry::Arrow, vec![104]),
        (Entry::Shape(Part::Stroke), vec![101, 102]),
        (Entry::Shape(Part::Fill), vec![101, 102]),
        (Entry::Shape(Part::Gradient), vec![101, 102]),
        (Entry::TextBackground(Part::Stroke), vec![103]),
        (Entry::TextBackground(Part::Fill), vec![103]),
    ] {
        select(&mut app, ids.clone());
        let before = app.tab.doc.clone();
        let draft = app.entry_color(entry);
        act(&mut app, Studio::Pick(Target::Entry(entry)));
        assert_eq!(app.color_studio.entry(), Some(entry));
        choose(&mut app, RUST);
        let _ = app.update(Message::Escape);
        assert!(app.style_menu.is_none(), "{entry:?}");
        assert_eq!(app.entry_color(entry), draft, "{entry:?}");
        assert_eq!(app.tab.doc, before, "{entry:?}");
        assert!(!app.tab.history.can_undo(), "{entry:?}");

        act(&mut app, Studio::Pick(Target::Entry(entry)));
        choose(&mut app, RUST);
        act(&mut app, Studio::Apply);
        assert!(app.style_menu.is_none() && !app.color_studio.picking());
        assert_eq!(app.entry_color(entry), Some(RUST), "{entry:?}");
        assert!(app.uses_of(Paint::Custom(RUST)) > 0, "{entry:?}");
        assert_eq!(app.tab.selected, ids, "{entry:?}");
        let _ = app.update(Message::Undo);
        assert!(!app.tab.history.can_undo(), "{entry:?}: one step");
        assert_eq!(app.uses_of(Paint::Custom(RUST)), 0, "{entry:?}");
    }
}

#[test]
fn a_panel_field_sets_the_tool_default_without_a_selection() {
    use crate::app::color_popover::Part;
    let mut app = panels();
    let _ = app.update(Message::Tool(crate::canvas::Tool::Graphic(
        reshiki::graphics::GraphicKind::Rectangle,
    )));
    select(&mut app, vec![]);
    let before = app.tab.doc.clone();
    act(
        &mut app,
        Studio::Pick(Target::Entry(Entry::Shape(Part::Stroke))),
    );
    choose(&mut app, RUST);
    act(&mut app, Studio::Apply);
    assert_eq!(app.tab.graphic_style.stroke, Paint::Custom(RUST));
    assert_eq!(app.tab.doc.graphics, before.graphics);
}

#[test]
fn applying_an_unchanged_color_keeps_its_theme_link() {
    let mut app = app();
    let blue = Paint::Palette(Hue::Blue, Row::Strong);
    let _ = app.update(pick(blue));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::StyleMenu(Action::Color));
    act(&mut app, Studio::Pick(Target::Selection));
    act(&mut app, Studio::Apply);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.current_selection_color(), Some(blue));
}

#[test]
fn an_unchanged_panel_field_keeps_links_and_mixed_colors() {
    use crate::app::color_popover::Part;
    let mut app = panels();
    let blue = Paint::Palette(Hue::Blue, Row::Strong);
    app.tab.doc.bonds[0].color = blue;
    app.tab.doc.bonds[1].color = Paint::Custom(RUST);
    app.tab.doc.graphics[1].style.fill = Some(Paint::Custom(RUST));
    let ring: Vec<_> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    let bond = &app.tab.doc.bonds[0];
    let linked = vec![bond.a, bond.b];
    for (entry, ids) in [
        (Entry::Bond, linked.clone()),
        (Entry::Bond, ring),
        (Entry::Arrow, vec![104]),
        (Entry::Shape(Part::Stroke), vec![101]),
        (Entry::Shape(Part::Fill), vec![101]),
        (Entry::Shape(Part::Fill), vec![101, 102]),
    ] {
        select(&mut app, ids);
        let before = app.tab.doc.clone();
        act(&mut app, Studio::Pick(Target::Entry(entry)));
        act(&mut app, Studio::Apply);
        assert!(app.style_menu.is_none() && !app.color_studio.picking());
        assert_eq!(app.tab.doc, before, "{entry:?}");
        assert!(!app.tab.history.can_undo(), "{entry:?}");
    }

    // A color typed in the field but not applied yet is a choice.
    select(&mut app, linked);
    let _ = app.update(Message::BondColor(hex(RUST)));
    act(&mut app, Studio::Pick(Target::Entry(Entry::Bond)));
    act(&mut app, Studio::Apply);
    assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(RUST));
}

#[test]
fn wells_take_samples_and_library_colors_with_their_theme_link() {
    use crate::app::color_popover::Part;
    use crate::app::graphics::{Action as Graphics, GradientChoice};
    use reshiki::graphics::{BracketSides, GraphicKind, GraphicStyle};
    let mut app = panels();
    app.tab.doc.graphics.push(crate::canvas::tlc::dragged(
        105,
        GraphicKind::TlcPlate,
        World::new(0., 400.),
        World::new(140., 1000.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    ));
    select(&mut app, vec![101, 102]);
    let _ = app.update(Message::Graphics(Graphics::Gradient(
        GradientChoice::Linear,
    )));
    let bond = &app.tab.doc.bonds[0];
    let bond = vec![bond.a, bond.b];
    let mut fields = vec![
        (Entry::Bond, bond),
        (Entry::Arrow, vec![104]),
        (Entry::Shape(Part::Stroke), vec![101, 102]),
        (Entry::Shape(Part::Fill), vec![101, 102]),
        (Entry::Shape(Part::Gradient), vec![101, 102]),
        (Entry::TextBackground(Part::Stroke), vec![103]),
        (Entry::TextBackground(Part::Fill), vec![103]),
    ];
    select(&mut app, vec![105]);
    fields.push((Entry::TlcPlate(app.tlc_target().unwrap()), vec![105]));
    let purple = Paint::Palette(Hue::Purple, Row::Strong);
    for (entry, ids) in fields {
        for paint in [purple, Paint::Paper, Paint::Custom(RUST)] {
            for sample in [true, false] {
                select(&mut app, ids.clone());
                // A plate's target follows the drawing's revision.
                let entry = match entry {
                    Entry::TlcPlate(_) => Entry::TlcPlate(app.tlc_target().unwrap()),
                    entry => entry,
                };
                let scope = app.tab.color_scope;
                let before = app.tab.doc.clone();
                act(&mut app, Studio::Pick(Target::Entry(entry)));
                if sample {
                    app.sample_studio_paint(paint);
                    act(&mut app, Studio::Apply);
                } else {
                    let chip = app.use_paint(paint);
                    let _ = app.update(chip);
                }
                assert!(app.style_menu.is_none() && !app.color_studio.picking());
                assert_eq!(app.entry_paint(entry), Some(paint), "{entry:?}");
                assert_eq!(app.tab.selected, ids, "{entry:?}");
                assert_eq!(app.tab.color_scope, scope, "{entry:?}");
                let _ = app.update(Message::Undo);
                // Recent colors may outlast an undone edit.
                app.tab.doc.recent_colors = before.recent_colors.clone();
                assert_eq!(app.tab.doc, before, "{entry:?}: one step");
                assert!(!app.tab.history.can_undo(), "{entry:?}: one step");
            }
        }
    }
}

#[test]
fn a_color_edited_from_a_wells_library_returns_to_the_well() {
    let mut app = app();
    let blue = Paint::Palette(Hue::Blue, Row::Strong);
    app.appearance.saved_colors.clear();
    app.save_color("Rust".into(), RUST);
    app.tab.doc.bonds[0].color = blue;
    app.tab.doc.bonds[1].color = Paint::Custom(RUST);
    let ids = app.tab.doc.all_ids();
    select(&mut app, ids);
    let before = app.tab.doc.clone();
    act(&mut app, Studio::Pick(Target::Entry(Entry::Bond)));
    for library in [Library::Recent, Library::Document, Library::Saved] {
        act(&mut app, Studio::Library(library));
        assert!(app.picker_card().is_some());
    }
    for target in [Target::Saved(RUST), Target::Uses(blue)] {
        act(&mut app, Studio::Pick(target));
        assert_eq!(app.color_studio.entry(), Some(Entry::Bond), "Stays there");
        act(&mut app, Studio::Cancel);
        let session = app.color_studio.session.as_ref().unwrap();
        assert_eq!(session.target, Target::Entry(Entry::Bond));
    }
    act(&mut app, Studio::Apply);
    assert_eq!(app.tab.doc, before, "The mixed bonds stay mixed");
    assert!(!app.tab.history.can_undo());
}

#[test]
fn asking_to_save_again_keeps_the_typed_name() {
    let mut app = app();
    act(&mut app, Studio::Pick(Target::Selection));
    act(&mut app, Studio::BeginSave(RUST));
    act(&mut app, Studio::Name("Ligand".into()));
    act(&mut app, Studio::BeginSave(RUST));
    let naming = app.color_studio.naming.as_ref().unwrap();
    assert_eq!(naming.0, "Ligand");
}

#[test]
fn contrast_uses_what_each_canvas_shows() {
    fn shown(app: &App) -> Option<[Rgb; 2]> {
        app.canvas_colors(app.color_studio.session.as_ref().unwrap())
    }
    for mode in [CanvasTheme::Light, CanvasTheme::Dark] {
        let mut app = app();
        app.tab.doc.canvas_theme = mode;
        let on = |app: &App, paint| {
            Some(
                [CanvasTheme::Light, CanvasTheme::Dark]
                    .map(|canvas| Palette::in_mode(&app.tab.doc, canvas).rgb(paint)),
            )
        };
        let teal = Paint::Palette(Hue::Teal, Row::Strong);

        edit_bond(&mut app);
        assert_eq!(shown(&app), Some([[0; 3], [255; 3]]), "Ink");
        for paint in [teal, Paint::Paper] {
            app.sample_studio_paint(paint);
            assert_eq!(shown(&app), on(&app, paint), "A linked sample");
        }
        act(
            &mut app,
            Studio::Editor(color_editor::Action::HexInput(hex(RUST))),
        );
        assert_eq!(shown(&app), Some([RUST; 2]), "An edited color is fixed");
        act(&mut app, Studio::Cancel);

        app.tab.doc.bonds[0].color = teal;
        let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
        select(&mut app, vec![a, b]);
        act(&mut app, Studio::Pick(Target::Uses(teal)));
        assert_eq!(shown(&app), on(&app, teal), "Every use");
        act(&mut app, Studio::Cancel);
        act(&mut app, Studio::Pick(Target::Entry(Entry::Bond)));
        assert_eq!(shown(&app), on(&app, teal), "A linked field");
        app.sample_studio_paint(Paint::Ink);
        assert_eq!(shown(&app), on(&app, Paint::Ink), "A field's linked sample");
        act(&mut app, Studio::Cancel);

        // The theme's element color on the other canvas is not known here.
        app.tab.doc.atoms[0].element = "O".into();
        app.tab.doc.color_theme = reshiki::canvas_theme::ColorTheme::Jmol;
        let oxygen = app.tab.doc.atoms[0].id;
        select(&mut app, vec![oxygen]);
        let color = app.current_selection_color();
        assert!(matches!(color, Some(Paint::Custom(_))), "{color:?}");
        act(&mut app, Studio::Pick(Target::Selection));
        assert_eq!(shown(&app), None);
    }
}

#[test]
fn saving_from_the_picker_keeps_the_color_it_shows() {
    let mut app = app();
    app.appearance.saved_colors.clear();
    act(&mut app, Studio::Pick(Target::Selection));
    act(&mut app, Studio::BeginSave([1, 2, 3]));
    choose(&mut app, RUST);
    act(&mut app, Studio::Save);
    assert_eq!(app.saved_name(RUST), Some(hex(RUST).as_str()));
    assert!(app.color_studio.picking());

    // Renaming a listed swatch leaves the picked color out of it, and Apply
    // takes the name with it.
    choose(&mut app, [4, 5, 6]);
    act(&mut app, Studio::BeginSave(RUST));
    act(&mut app, Studio::Name("Metal".into()));
    act(&mut app, Studio::Apply);
    assert_eq!(app.saved_name(RUST), Some("Metal"));
    assert_eq!(app.saved_colors().len(), 1);
    assert_eq!(
        app.current_selection_color(),
        Some(Paint::Custom([4, 5, 6]))
    );
}

#[test]
fn a_preset_in_the_direct_picker_links_the_theme_color_and_finishes() {
    let mut app = app();
    let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
    let before = app.tab.doc.clone();
    for (scope, paint) in [
        (ColorScope::Bonds, Paint::Palette(Hue::Red, Row::Strong)),
        (
            ColorScope::Highlights,
            Paint::Palette(Hue::Amber, Row::Tint),
        ),
    ] {
        act(
            &mut app,
            Studio::Edit {
                scope,
                only: Some(vec![a, b]),
            },
        );
        act(&mut app, Studio::Preset(paint));
        assert!(app.style_menu.is_none() && !app.color_studio.picking());
        assert_eq!(app.tab.color_scope, ColorScope::All);
        let bond = &app.tab.doc.bonds[0];
        assert!(bond.color == paint || bond.highlight == Some(paint));
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn an_overridden_atom_offers_its_theme_color() {
    let mut app = app();
    let id = app.tab.doc.atoms[0].id;
    app.tab.doc.atoms[0].element = "N".into();
    let offered = |app: &mut App| {
        app.edit(Edit::ContextMenu {
            position: iced::Point::new(30., 40.),
            at: World::default(),
            selected: vec![id],
            hit: vec![id],
        });
        app.color_menu_labels()
    };
    let plain = offered(&mut app);
    assert!(!plain.contains(&"Use theme color"));
    assert!(plain.contains(&"Edit element color in theme…"));
    act(
        &mut app,
        Studio::Edit {
            scope: ColorScope::Text,
            only: Some(vec![id]),
        },
    );
    act(
        &mut app,
        Studio::Preset(Paint::Palette(Hue::Red, Row::Strong)),
    );
    let own = offered(&mut app);
    assert!(own.contains(&"Use theme color"));
    assert!(own.contains(&"Edit element color in theme…"));
    act(&mut app, Studio::UseThemeColor(id));
    assert!(!app.tab.doc.atoms[0].display.color_override);
    assert!(!offered(&mut app).contains(&"Use theme color"));
}

fn edit_bond(app: &mut App) -> (u64, u64) {
    let (a, b) = (app.tab.doc.bonds[0].a, app.tab.doc.bonds[0].b);
    act(
        app,
        Studio::Edit {
            scope: ColorScope::Bonds,
            only: Some(vec![a, b]),
        },
    );
    assert_eq!(app.tab.selected, [a, b]);
    (a, b)
}

#[test]
fn the_selection_returns_however_the_picker_closes() {
    let mut app = app();
    let bond = &app.tab.doc.bonds[2];
    let (a, b) = (bond.a, bond.b);
    // A bond is only picked while its two atoms are the whole selection.
    let picked = Some(((a, b), app.tab.file_epoch));
    for (selected, bond) in [(app.tab.doc.all_ids(), None), (vec![a, b], picked)] {
        app.set_selection(selected.clone());
        app.tab.selected_bond = bond;
        for leave in [
            Message::ColorStudio(Studio::Apply),
            Message::ColorStudio(Studio::Cancel),
            Message::ColorStudio(Studio::Preset(Paint::Palette(Hue::Red, Row::Strong))),
            Message::Escape,
            Message::StyleMenu(Action::Close),
        ] {
            let context = format!("{leave:?}, {bond:?}");
            edit_bond(&mut app);
            choose(&mut app, RUST);
            let _ = app.update(leave);
            assert!(app.style_menu.is_none(), "{context}");
            assert_eq!(app.tab.selected, selected, "{context}");
            assert_eq!(app.tab.selected_bond, bond, "{context}");
            assert_eq!(app.tab.color_scope, ColorScope::All, "{context}");
        }
    }
}

#[test]
fn a_nested_picker_returns_to_the_clicked_objects_draft() {
    let mut app = app();
    let selected = app.tab.selected.clone();
    app.appearance.saved_colors.clear();
    app.save_color("Metal".into(), RUST);
    app.save_color("Ligand".into(), [1, 2, 3]);
    edit_bond(&mut app);
    choose(&mut app, [7, 8, 9]);
    act(&mut app, Studio::Pick(Target::Saved(RUST)));
    // Ligand has this color, so Metal keeps its own and stays open.
    choose(&mut app, [1, 2, 3]);
    act(&mut app, Studio::Apply);
    let session = app.color_studio.session.as_ref().unwrap();
    assert_eq!(session.target, Target::Saved(RUST));
    assert_eq!(app.saved_name(RUST), Some("Metal"));
    assert_eq!(app.saved_name([1, 2, 3]), Some("Ligand"));
    choose(&mut app, [4, 5, 6]);
    act(&mut app, Studio::Apply);
    assert_eq!(app.saved_name([4, 5, 6]), Some("Metal"));
    let session = app.color_studio.session.as_ref().unwrap();
    assert_eq!(session.target, Target::Selection);
    assert_eq!(session.editor.color(), [7, 8, 9]);
    act(&mut app, Studio::Apply);
    assert!(app.style_menu.is_none());
    assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom([7, 8, 9]));
    assert_eq!(app.tab.selected, selected);
}

#[test]
fn every_use_can_take_a_theme_color() {
    let mut app = app();
    let (old, teal) = (Paint::Custom(RUST), Paint::Palette(Hue::Teal, Row::Strong));
    for bond in &mut app.tab.doc.bonds {
        bond.color = old;
    }
    app.tab.selected.clear();
    act(&mut app, Studio::Pick(Target::Uses(old)));
    act(&mut app, Studio::Preset(teal));
    assert!(app.style_menu.is_none());
    assert!(app.tab.doc.bonds.iter().all(|b| b.color == teal));
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.bonds.iter().all(|b| b.color == old));
    assert!(!app.tab.history.can_undo());
}

#[test]
fn a_sampled_paint_stays_linked_until_it_is_edited() {
    let mut app = app();
    let teal = Paint::Palette(Hue::Teal, Row::Strong);
    let shown = Palette::of(&app.tab.doc).rgb(teal);
    edit_bond(&mut app);
    app.sample_studio_paint(teal);
    let session = app.color_studio.session.as_ref().unwrap();
    assert!(session.editor.is_locked());
    assert_eq!(
        session.editor.color(),
        shown,
        "The lock never moves a sample"
    );
    act(&mut app, Studio::Apply);
    assert_eq!(app.tab.doc.bonds[0].color, teal);

    edit_bond(&mut app);
    app.sample_studio_paint(teal);
    act(
        &mut app,
        Studio::Editor(color_editor::Action::HexInput(hex(RUST))),
    );
    act(&mut app, Studio::Apply);
    assert_eq!(app.tab.doc.bonds[0].color, Paint::Custom(RUST));
}

/// Move the open picker's hue and chroma, and check the lightness they keep.
#[track_caller]
fn assert_gestures_keep(app: &mut App, l: f64) {
    use color_editor::Action::{PickOklchPlane, SetChroma, SetHue};
    for action in [
        PickOklchPlane {
            h_rad: 3.2,
            c: 0.03,
        },
        SetHue(0.5),
        SetChroma(0.02),
    ] {
        let context = format!("{action:?}");
        let old = app.color_studio.session.as_ref().unwrap().editor.color();
        act(app, Studio::Editor(action));
        let editor = &app.color_studio.session.as_ref().unwrap().editor;
        assert!(editor.is_locked(), "{context}");
        assert_ne!(editor.color(), old, "{context}");
        let kept = reshiki::color_contrast::Oklch::from_rgb(editor.color()).l;
        assert!((kept - l).abs() < 0.005, "{context}: {kept} is not {l}");
    }
}

#[test]
fn locked_edits_take_the_lightness_of_the_theme_canvas_and_role() {
    use crate::app::color_popover::Part;
    use reshiki::canvas_theme::ColorTheme;
    for (canvas, strong, tint) in [
        (CanvasTheme::Light, 0.55, 0.95),
        (CanvasTheme::Dark, 0.83, 0.53),
    ] {
        let mut app = panels();
        app.tab.doc.color_theme = ColorTheme::Pastel;
        app.tab.doc.canvas_theme = canvas;
        // Black or white ink takes a color in one gesture.
        edit_bond(&mut app);
        assert_gestures_keep(&mut app, strong);
        act(&mut app, Studio::Cancel);
        // Going from a shape's line to its fill changes the row.
        select(&mut app, vec![101]);
        act(
            &mut app,
            Studio::Edit {
                scope: ColorScope::Stroke,
                only: None,
            },
        );
        assert_gestures_keep(&mut app, strong);
        act(&mut app, Studio::Part(ColorScope::Fill));
        assert_gestures_keep(&mut app, tint);
        act(&mut app, Studio::Cancel);
        for (target, l) in [
            (Target::Uses(Paint::Palette(Hue::Teal, Row::Tint)), tint),
            (Target::Uses(Paint::Palette(Hue::Teal, Row::Strong)), strong),
            (Target::Entry(Entry::Shape(Part::Fill)), tint),
            (Target::Entry(Entry::Shape(Part::Stroke)), strong),
        ] {
            act(&mut app, Studio::Pick(target));
            assert_gestures_keep(&mut app, l);
            act(&mut app, Studio::Cancel);
        }
    }
}

#[test]
fn exact_colors_stay_exact_and_never_move_the_theme_lightness() {
    let mut app = app();
    let teal = Paint::Palette(Hue::Teal, Row::Strong);
    for paint in [teal, Paint::Custom([244, 227, 161])] {
        app.tab.doc.bonds[0].color = paint;
        let before = app.tab.doc.clone();
        for leave in [Studio::Cancel, Studio::Apply] {
            edit_bond(&mut app);
            let session = app.color_studio.session.as_ref().unwrap();
            assert_eq!(session.editor.color(), Palette::of(&before).rgb(paint));
            act(&mut app, leave);
            assert_eq!(app.tab.doc, before, "Opening alone changes nothing");
            assert!(!app.tab.history.can_undo());
        }
    }
    let strong = app.theme_lightness(Row::Strong);
    edit_bond(&mut app);
    act(
        &mut app,
        Studio::Editor(color_editor::Action::HexInput(hex(RUST))),
    );
    let session = app.color_studio.session.as_ref().unwrap();
    assert_eq!(session.editor.color(), RUST);
    assert_gestures_keep(&mut app, strong);
    app.sample_studio_paint(Paint::Paper);
    assert_gestures_keep(&mut app, strong);
}

#[test]
fn unlocking_carries_over_without_the_last_draft() {
    let mut app = app();
    edit_bond(&mut app);
    for action in [
        color_editor::Action::HexInput(hex(RUST)),
        color_editor::Action::ToggleLock,
    ] {
        act(&mut app, Studio::Editor(action));
    }
    act(&mut app, Studio::Cancel);
    let ink = Palette::of(&app.tab.doc).rgb(Paint::Ink);
    edit_bond(&mut app);
    let session = app.color_studio.session.as_ref().unwrap();
    assert!(!session.editor.is_locked());
    assert_eq!(session.editor.color(), ink, "The canceled color is gone");
}

#[test]
fn a_shape_leads_with_what_it_shows_and_offers_its_other_color() {
    let mut app = panels();
    app.tab.doc.graphics[1].style.fill = None;
    let offered = |app: &mut App, id| {
        app.edit(Edit::ContextMenu {
            position: iced::Point::new(30., 40.),
            at: World::default(),
            selected: vec![id],
            hit: vec![id],
        });
        app.color_menu_labels()
    };
    assert_eq!(offered(&mut app, 101)[0], "Edit fill color…");
    assert_eq!(offered(&mut app, 102)[0], "Edit line color…");
    let edit = Studio::Edit {
        scope: ColorScope::Stroke,
        only: None,
    };
    select(&mut app, vec![102]);
    act(&mut app, edit.clone());
    assert_eq!(app.shape_parts(), Some((Paint::Ink, None)));
    let amber = Paint::Palette(Hue::Amber, Row::Tint);
    act(&mut app, Studio::Part(ColorScope::Fill));
    act(&mut app, Studio::Preset(amber));
    assert!(app.style_menu.is_none());
    assert_eq!(app.tab.color_scope, ColorScope::All);
    let style = |app: &App| {
        let style = &app.tab.doc.graphics[1].style;
        (style.stroke, style.fill)
    };
    assert_eq!(style(&app), (Paint::Ink, Some(amber)));
    act(&mut app, edit.clone());
    act(&mut app, Studio::SwapShape);
    assert!(app.style_menu.is_none());
    assert_eq!(style(&app), (amber, Some(Paint::Ink)));
    act(&mut app, edit);
    act(&mut app, Studio::Clear(ColorScope::Fill));
    assert!(app.style_menu.is_none());
    assert_eq!(style(&app), (amber, None));
}

#[test]
fn a_fill_picker_samples_fills() {
    use crate::app::color_pick::Field;
    let mut app = app();
    for (scope, field) in [
        (ColorScope::Bonds, Field::Stroke),
        (ColorScope::Rings, Field::Fill),
        (ColorScope::Highlights, Field::Fill),
    ] {
        act(&mut app, Studio::Edit { scope, only: None });
        act(&mut app, Studio::Sample);
        assert_eq!(app.tab.color_pick.map(|pick| pick.field), Some(field));
        let _ = app.update(Message::StyleMenu(Action::Close));
        assert!(app.tab.color_pick.is_none());
    }
}
