use super::*;
use crate::canvas::Edit;
use reshiki::document::{Arrow, Point as World};

fn run_item(app: &mut App, page: Page, label: &str) -> Result<(), String> {
    let action = app
        .context_entries(page)
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Item {
                label: name,
                action,
                enabled: true,
                ..
            } if name == label => Some(action),
            _ => None,
        })
        .ok_or_else(|| format!("Missing enabled menu item: {label}"))?;
    let _ = app.context_action(action);
    Ok(())
}

fn labels(app: &App, page: Page) -> Vec<&'static str> {
    app.context_entries(page)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Item { label, .. } => Some(label),
            _ => None,
        })
        .collect()
}

#[test]
fn the_selection_context_menu_exports_with_the_picture_panel_settings() {
    let (mut app, _) = App::new();
    app.tab.doc = Default::default();
    app.tab.busy = false;
    assert!(!labels(&app, Page::Main).contains(&"Export selection…"));

    let atom = app.tab.doc.add_atom("O", World::default());
    app.set_selection(vec![atom]);
    app.tab.inspector_ui.figure = inspector::FigureFormat::Pdf;
    app.export_tab_editable = Some(false);

    let entries = labels(&app, Page::Main);
    let copy_as = entries
        .iter()
        .position(|label| *label == "Copy as")
        .unwrap();
    assert_eq!(entries[copy_as + 1], "Export selection…");
    let export = app
        .context_entries(Page::Main)
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Item {
                label: "Export selection…",
                action: Action::Run(message),
                enabled: true,
                ..
            } => Some(message),
            _ => None,
        });
    assert!(matches!(
        export.as_deref(),
        Some(Message::ExportSelectionFigure("pdf", false))
    ));
}

#[test]
fn template_command_keeps_the_mixed_selection_and_protects_the_open_draft() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let caption = add_caption(&mut app.tab.doc, "Catalyst");
    let selected = app.tab.doc.all_ids();
    app.tab.doc.add_atom("O", World::new(300., 0.));
    let before = app.tab.doc.clone();
    app.set_selection(selected.clone());
    app.inspector_open = false;
    app.templates.active = true;
    app.tool = Tool::Template;
    let _ = app.update(Message::Canvas(Edit::ContextMenu {
        at: World::new(150., 100.),
        position: Point::ORIGIN,
        selected: selected.clone(),
        hit: vec![caption],
    }));
    let label = "Save selection as template…";
    run_item(&mut app, Page::Main, label)?;
    assert!(app.context_menu.is_none());
    assert!(app.inspector_open && app.inspector_tab == InspectorTab::Templates);
    assert!(app.templates.editor.is_some());
    assert_eq!(app.tool, Tool::Select);
    assert_eq!(app.tab.selected, selected);
    assert_eq!(app.templates.preview().unwrap().all_ids(), selected);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());

    app.edit(Edit::ContextMenu {
        at: World::default(),
        position: Point::ORIGIN,
        selected: vec![caption],
        hit: vec![caption],
    });
    assert_eq!(enabled(&app, Page::Main, label), Some(false));
    Ok(())
}

#[test]
fn template_command_expands_only_a_newly_picked_fragment() -> Result<(), String> {
    for already_selected in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
        let molecule = app.tab.doc.all_ids();
        let fragment = molecule[..2].to_vec();
        let other = add_caption(&mut app.tab.doc, "Other selection");
        app.set_selection(if already_selected {
            fragment.clone()
        } else {
            vec![other]
        });
        app.edit(Edit::ContextMenu {
            at: World::default(),
            position: Point::ORIGIN,
            selected: fragment.clone(),
            hit: fragment.clone(),
        });
        assert_eq!(app.tab.selected, fragment);
        let (label, expected) = if already_selected {
            ("Save selection as template…", fragment)
        } else {
            ("Save molecule as template…", molecule)
        };
        run_item(&mut app, Page::Main, label)?;
        assert_eq!(app.tab.selected, expected);
        assert_eq!(app.templates.preview().unwrap().all_ids(), expected);
    }
    Ok(())
}

#[test]
fn reaction_calculate_command_uses_the_clicked_arrow_and_respects_xtb_availability() {
    use crate::app::xtb::{self, ts};
    use reshiki::purpose::Purpose;

    let (mut app, _) = App::new();
    app.tab.doc = Default::default();
    app.tab.busy = false;
    let arrows = [0., 100.].map(|y| {
        let id = app.tab.doc.next_id();
        app.tab.doc.arrows.push(Arrow::new(
            id,
            World::new(0., y),
            World::new(100., y),
            Default::default(),
            Default::default(),
        ));
        id
    });
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: arrows.into(),
        hit: vec![arrows[1]],
    });
    assert_eq!(
        labels(&app, Page::Main).contains(&"Calculate scheme…"),
        xtb::available()
    );
    let commands: Vec<_> = app
        .context_entries(Page::Main)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Item {
                label: "Calculate",
                action: Action::Run(message),
                enabled,
                ..
            } => Some((message, enabled)),
            _ => None,
        })
        .collect();
    if xtb::available() {
        assert_eq!(commands.len(), 1);
        let (message, enabled) = &commands[0];
        assert!(*enabled);
        assert!(matches!(
            message.as_ref(),
            Message::Xtb(xtb::Action::Ts(ts::Action::Calculate(id))) if *id == arrows[1]
        ));
        assert_eq!(
            crate::app::shortcuts::label(message),
            Some(xtb::rerun_keys()),
        );
    } else {
        assert!(
            commands.is_empty(),
            "builds without xTB hide reaction calculation"
        );
    }
    app.tab.busy = true;
    assert_eq!(
        enabled(&app, Page::Main, "Calculate"),
        xtb::available().then_some(false)
    );
    app.tab.busy = false;
    app.tab.doc.arrows[1].purpose = Purpose::Illustration;
    assert!(!labels(&app, Page::Main).contains(&"Calculate"));
}

#[test]
fn defining_equipment_is_offered_for_supported_groups_with_the_shared_action() {
    use reshiki::graphics::{Graphic, GraphicKind};

    const LABEL: &str = "Define as equipment piece…";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    assert!(!labels(&app, Page::Main).contains(&LABEL));

    let mut shapes = Vec::new();
    for x in [0., 60.] {
        let id = app.tab.doc.next_id();
        app.tab.doc.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Rectangle,
            World::new(x, 0.),
            World::new(x + 40., 50.),
            Default::default(),
            Default::default(),
            false,
        ));
        shapes.push(id);
    }
    app.tab.doc.group_selection(&shapes).unwrap();
    app.tab.selected = vec![shapes[0]];
    let entries = app.context_entries(Page::Main);
    let commands: Vec<_> = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item {
                label: LABEL,
                action: Action::Run(message),
                enabled: true,
                ..
            } => Some(message.as_ref()),
            _ => None,
        })
        .collect();
    assert!(matches!(
        commands.as_slice(),
        [Message::EquipmentAuthoring(
            super::super::equipment_authoring::Action::Begin
        )]
    ));

    app.tab.busy = true;
    assert!(!labels(&app, Page::Main).contains(&LABEL));
    app.tab.busy = false;
    let atom = app.tab.doc.add_atom("C", World::new(150., 0.));
    app.tab.selected.push(atom);
    assert!(!labels(&app, Page::Main).contains(&LABEL));
    app.tab.selected = vec![shapes[0]];
    app.tab.doc.graphics[1].layer += 1;
    assert!(!labels(&app, Page::Main).contains(&LABEL));
}

#[test]
fn redraw_stereo_bonds_is_available_for_atom_selections_and_dispatches() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    assert!(!labels(&app, Page::Main).contains(&"Redraw stereo bonds"));
    let atom = app.tab.doc.add_atom("C", World::default());
    app.tab.selected = vec![atom];
    assert!(!labels(&app, Page::Main).contains(&"Redraw stereo bonds"));
    let f = app.tab.doc.add_atom("F", World::new(28., 0.));
    let cl = app.tab.doc.add_atom("Cl", World::new(-14., -24.));
    let br = app.tab.doc.add_atom("Br", World::new(-14., 24.));
    app.tab.doc.add_bond(atom, f, 1, "plain");
    app.tab.doc.add_bond(atom, cl, 1, "plain");
    app.tab.doc.add_bond(atom, br, 1, "plain");
    assert!(!labels(&app, Page::Main).contains(&"Redraw stereo bonds"));
    app.tab.doc.bonds[0].display = "wedge".into();
    let other = app.tab.doc.add_atom("C", World::new(200., 0.));
    app.tab.selected = vec![other];
    assert!(!labels(&app, Page::Main).contains(&"Redraw stereo bonds"));
    // An atom elsewhere in the same molecule still offers Redraw.
    app.tab.selected = vec![cl];
    assert!(labels(&app, Page::Main).contains(&"Redraw stereo bonds"));
    run_item(&mut app, Page::Main, "Redraw stereo bonds").unwrap();
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.status, "Redrew stereo bonds at 1 stereocenter");
    app.tab.selected = vec![other, br];
    assert_eq!(enabled(&app, Page::Main, "Redraw stereo bonds"), Some(true));
    app.tab.busy = true;
    assert_eq!(
        enabled(&app, Page::Main, "Redraw stereo bonds"),
        Some(false)
    );
}

#[test]
fn nitrogen_depiction_action_is_conditional_and_runs_from_the_context_menu() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let c = app.tab.doc.add_atom("C", World::new(-42., 0.));
    let n = app.tab.doc.add_atom("N", World::default());
    let o = app.tab.doc.add_atom("O", World::new(42., 0.));
    let other = app.tab.doc.add_atom("O", World::new(0., -42.));
    app.tab.doc.add_bond(c, n, 1, "plain");
    app.tab.doc.add_bond(n, o, 2, "plain");
    app.tab.doc.add_bond(n, other, 2, "plain");
    app.tab.selected = vec![c];
    assert!(!labels(&app, Page::Main).contains(&"Draw as charge-separated"));
    app.tab.selected = vec![n];
    assert!(labels(&app, Page::Main).contains(&"Draw as charge-separated"));
    assert!(!labels(&app, Page::Main).contains(&"Bracket ion"));
    let before = app.tab.doc.clone();
    run_item(&mut app, Page::Main, "Draw as charge-separated").unwrap();
    assert_eq!(app.tab.doc.atom(n).unwrap().charge, 1);
    assert!(!labels(&app, Page::Main).contains(&"Draw as charge-separated"));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    app.tab.doc.atom_mut(o).unwrap().charge = -1;
    app.tab.selected = vec![c, n, o, other];
    assert!(labels(&app, Page::Main).contains(&"Bracket ion"));
}

#[test]
fn path_cleanup_entries_follow_eligible_selection_and_run_through_menu() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let mut graphic = reshiki::graphics::Graphic::pen_curve(
        1,
        World::default(),
        World::new(100., 0.),
        Default::default(),
    );
    graphic.path = vec![
        reshiki::graphics::PathCommand::Move(World::default()),
        reshiki::graphics::PathCommand::Line(World::new(50., 0.)),
        reshiki::graphics::PathCommand::Line(World::new(100., 0.)),
    ];
    graphic.node_types.clear();
    app.tab.doc.graphics = vec![graphic];
    assert!(!labels(&app, Page::Main).contains(&"Smooth"));
    app.tab.selected = vec![1];
    assert!(labels(&app, Page::Main).contains(&"Smooth"));
    assert!(labels(&app, Page::Main).contains(&"Symmetrize"));
    let before = app.tab.doc.clone();
    run_item(&mut app, Page::Main, "Smooth").unwrap();
    assert_eq!(app.status, "Smoothed 1 object");
    assert_eq!(
        app.tab.doc.graphics[0].path_summary().unwrap().node_count(),
        2
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    app.tab.doc.arrows.push(Arrow::new(
        2,
        World::default(),
        World::new(100., 0.),
        Default::default(),
        Default::default(),
    ));
    app.tab.selected = vec![2];
    assert!(!labels(&app, Page::Main).contains(&"Symmetrize"));
    app.tab.doc.arrows[0].cubic = Some([World::new(20., -20.), World::new(80., -22.)]);
    assert!(labels(&app, Page::Main).contains(&"Symmetrize"));
}

/// Labels and separators ("—") of a menu page, in order.
fn outline(app: &App, page: Page) -> Vec<&'static str> {
    app.context_entries(page)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Item { label, .. } => Some(label),
            Entry::Separator => Some("—"),
            Entry::Hint(_) => None,
        })
        .collect()
}

fn enabled(app: &App, page: Page, label: &str) -> Option<bool> {
    app.context_entries(page)
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Item {
                label: name,
                enabled,
                ..
            } if name == label => Some(enabled),
            _ => None,
        })
}

#[test]
fn make_ionic_menu_is_eligible_only_and_one_undo_step() {
    for (metal, order, eligible) in [("Na", 1, true), ("Mg", 1, false), ("Na", 2, false)] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let c = app.tab.doc.add_atom("C", World::new(-42., 0.));
        let o = app.tab.doc.add_atom("O", World::default());
        let m = app.tab.doc.add_atom(metal, World::new(42., 0.));
        app.tab.doc.add_bond(c, o, 1, "plain");
        app.tab.doc.add_bond(o, m, order, "plain");
        app.tab.selected = vec![o, m];
        assert_eq!(
            enabled(&app, Page::Bonds, "Make ionic"),
            eligible.then_some(true)
        );
        if !eligible {
            continue;
        }
        let before = app.tab.doc.clone();
        run_item(&mut app, Page::Bonds, "Make ionic").unwrap();
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.atom(o).unwrap().charge, -1);
        assert_eq!(app.tab.doc.atom(m).unwrap().charge, 1);
        assert_eq!(app.tab.doc.atom(o).unwrap().label_h, 0);
        assert!(app.tab.doc.bond_between(o, m).is_none());
        assert!((app.tab.doc.atom(m).unwrap().position.x - 84.).abs() < 0.001);
        let after = app.tab.doc.clone();
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, after);
    }
}

#[test]
fn centre_ring_charge_menu_requires_a_complete_charged_circle_and_is_undoable() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let ids = reshiki::editing::ring(&mut app.tab.doc, World::default(), 5, true, 5.);
    app.tab.selected = ids.clone();
    assert!(!labels(&app, Page::Bonds).contains(&"Center charge in ring"));
    app.tab.doc.atom_mut(ids[0]).unwrap().charge = -1;
    assert_eq!(
        enabled(&app, Page::Bonds, "Center charge in ring"),
        Some(true)
    );
    let before = app.tab.doc.clone();
    run_item(&mut app, Page::Bonds, "Center charge in ring").unwrap();
    assert!(!app.error, "{}", app.status);
    assert!(
        app.tab
            .doc
            .atoms
            .iter()
            .all(|a| a.display.center_charge_in_ring)
    );
    assert_eq!(app.tab.doc.atom(ids[0]).unwrap().charge, -1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    app.tab.selected.pop();
    assert!(!labels(&app, Page::Bonds).contains(&"Center charge in ring"));
}

#[test]
fn marked_atom_menu_starts_positioning_without_changing_the_drawing() -> Result<(), String> {
    use reshiki::scientific::{AtomMark, MarkKind};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let atom = app.tab.doc.add_atom("O", World::default());
    let other = app.tab.doc.add_atom("C", World::new(42., 0.));
    app.tab
        .doc
        .atom_mut(atom)
        .ok_or("Oxygen")?
        .marks
        .push(AtomMark {
            id: None,
            kind: MarkKind::LonePair,
            offset: World::new(0., -20.),
            angle: 0.,
            size_pt: None,
        });
    let before = app.tab.doc.clone();
    for target in [other, atom] {
        app.edit(Edit::ContextMenu {
            at: Default::default(),
            position: Point::new(30., 40.),
            selected: vec![target],
            hit: vec![target],
        });
        assert_eq!(
            labels(&app, Page::Main).contains(&"Position atom marks"),
            target == atom
        );
    }
    app.inspector_open = false;
    app.inspector_tab = InspectorTab::Abbreviations;
    run_item(&mut app, Page::Main, "Position atom marks")?;
    assert!(app.context_menu.is_none());
    assert_eq!(app.tool, Tool::EditPoints);
    assert!(app.inspector_open);
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    assert_eq!(app.tab.selected, vec![atom]);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[test]
fn isotope_envelope_targets_the_hit_molecule_inside_a_multi_selection() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let a = app.tab.doc.add_atom("C", World::new(0., 0.));
    let b = app.tab.doc.add_atom("O", World::new(110., 0.));
    let original = app.tab.doc.clone();
    app.edit(Edit::ContextMenu {
        at: World::new(110., 0.),
        position: Point::new(40., 20.),
        selected: vec![a, b],
        hit: vec![b],
    });
    run_item(&mut app, Page::Main, "Isotope envelope")?;
    assert_eq!(app.inspector_tab, InspectorTab::IsotopeEnvelope);
    assert_eq!(app.tab.selected, [b]);
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[test]
fn many_color_commands_fold_into_a_page_without_the_first() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let atom = app.tab.doc.atoms.first_mut().ok_or("ring atom")?;
    atom.display.color_override = true;
    let id = atom.id;
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![id],
        hit: vec![id],
    });
    let main = outline(&app, Page::Main);
    assert!(
        main.windows(2)
            .any(|pair| pair == ["Edit atom color…", "Color options"])
    );
    assert!(!main.contains(&"Use theme color"));
    assert_eq!(
        outline(&app, Page::Color),
        ["Use theme color", "—", "Edit element color in theme…"]
    );
    Ok(())
}

#[test]
fn atom_menu_groups_editing_naming_connecting_and_clipboard_commands() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let ring = app.tab.doc.all_ids();
    let atom = app.tab.doc.atoms.first().ok_or("ring atom")?.id;
    let before = app.tab.doc.clone();
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![atom],
        hit: vec![atom],
    });
    assert_eq!(
        outline(&app, Page::Main),
        [
            "Edit atom label…",
            "Edit atom map…",
            "—",
            "Edit atom color…",
            "Edit element color in theme…",
            "—",
            "Mark as resting state",
            "Show chemical name",
            "Chemical names…",
            "Compound labels…",
            "Number compound",
            "Isotope envelope",
            "MS Scissors",
            "Show formula & masses below",
            "Show properties",
            "Select molecule",
            "Purpose",
            "Save molecule as template…",
            "—",
            "Join selected atoms or bonds",
            "Merge selected atoms",
            "Show as",
            "Edit in 3D",
            "Calculate",
            "Arrange & transform",
            "Add callout",
            "—",
            "Cut",
            "Copy",
            "Copy image on",
            "Copy as",
            "Export selection…",
            "Paste",
            "Duplicate",
            "—",
            "Properties…",
            "—",
            "Delete"
        ]
        .into_iter()
        // Copy image on needs a native clipboard, as Copy image does.
        .filter(|label| *label != "Copy image on" || reshiki::clipboard::available())
        // Calculate needs a build with xTB, as Run does.
        .filter(
            |label| !matches!(*label, "Calculate" | "Mark as resting state")
                || super::super::xtb::available()
        )
        .collect::<Vec<_>>()
    );
    assert!(app.context_entries(Page::Main).iter().any(|entry| matches!(
        entry,
        Entry::Item {
            label: "Isotope envelope",
            action: Action::Run(message),
            enabled: true,
            ..
        } if matches!(message.as_ref(), Message::Inspector(InspectorTab::IsotopeEnvelope))
    )));
    assert!(app.context_entries(Page::Main).iter().any(|entry| matches!(
        entry,
        Entry::Item {
            label: "MS Scissors",
            action: Action::Run(message),
            enabled: true,
            ..
        } if matches!(message.as_ref(), Message::Tool(Tool::MsScissors))
    )));
    // Join and Merge both stay, unavailable below their minimum selection.
    assert_eq!(
        enabled(&app, Page::Main, "Join selected atoms or bonds"),
        Some(false)
    );
    assert_eq!(
        enabled(&app, Page::Main, "Merge selected atoms"),
        Some(false)
    );
    // Move & attach and Coordinate in place have one menu home, Arrange &
    // transform, built from the same commands as the context row.
    let main = labels(&app, Page::Main);
    assert!(!main.contains(&"Move & attach…"));
    assert!(!main.contains(&"Coordinate in place…"));
    let entries = app.context_entries(Page::Align);
    let index = entries
        .iter()
        .position(|entry| {
            matches!(
                entry,
                Entry::Item {
                    label: "Coordinate in place…",
                    ..
                }
            )
        })
        .ok_or("Missing Coordinate in place…")?;
    let Some(Entry::Item { action, .. }) = entries.get(index) else {
        return Err("Coordinate in place… is not a command".into());
    };
    assert_eq!(item_id(Page::Align, index, action), "coordination.begin");
    assert!(matches!(
        entries.get(index - 1),
        Some(Entry::Item {
            label: "Move & attach…",
            enabled: true,
            ..
        })
    ));
    // Clear atom map appears once the atom has a map number.
    app.tab.doc.atom_mut(atom).ok_or("atom")?.map_num = 3;
    assert_eq!(
        outline(&app, Page::Main)[..4],
        ["Edit atom label…", "Edit atom map…", "Clear atom map", "—"]
    );
    app.tab.doc.atom_mut(atom).ok_or("atom")?.map_num = 0;
    assert_eq!(app.tab.doc, before);
    // Three or more atoms: both Join and Merge run.
    app.tab.selected = ring.into_iter().take(3).collect();
    assert_eq!(
        enabled(&app, Page::Main, "Join selected atoms or bonds"),
        Some(true)
    );
    assert_eq!(
        enabled(&app, Page::Main, "Merge selected atoms"),
        Some(true)
    );
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[test]
fn expand_generic_structures_follows_the_target_and_waits_for_a_running_expansion()
-> Result<(), String> {
    use super::super::generic::Action as Generic;
    let (mut app, _) = App::new();
    let mut doc = reshiki::rings::Preset::Regular.document(42., false);
    let ring_atom = doc.atoms.first().ok_or("ring atom")?.id;
    let carbon = doc.add_atom("C", World::new(200., 0.));
    let halogen = doc.add_atom("Cl", World::new(242., 0.));
    doc.add_bond(carbon, halogen, 1, "plain");
    app.tab.doc =
        reshiki::atom_text::apply(&doc, halogen, "[Cl,Br,I]", reshiki::atom_text::Mode::Auto)?;
    assert!(reshiki::generic::present(&app.tab.doc));
    const EXPAND: &str = "Expand generic structures";
    app.tab.selected = vec![ring_atom];
    assert_eq!(
        enabled(&app, Page::Main, EXPAND),
        None,
        "A target outside every generic structure has no Expand"
    );
    app.tab.selected = vec![carbon];
    assert_eq!(enabled(&app, Page::Main, EXPAND), Some(true));
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![carbon],
        hit: vec![ring_atom],
    });
    assert_eq!(enabled(&app, Page::Main, EXPAND), None);
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![ring_atom],
        hit: vec![carbon],
    });
    assert_eq!(enabled(&app, Page::Main, EXPAND), Some(true));
    app.context_menu = None;
    app.tab.selected = vec![carbon];
    let outline = outline(&app, Page::Main);
    assert!(
        outline
            .windows(4)
            .any(|group| group == ["—", EXPAND, "—", "Cut"]),
        "Expand is its own group before the clipboard: {outline:?}"
    );
    assert!(app.generic_expand_enabled());
    app.tab.busy = false;
    app.tab.selected = app.tab.doc.all_ids();
    let _ = app.update(Message::Generic(Generic::Expand));
    assert!(app.generic.is_pending(), "{}", app.status);
    app.tab.selected = vec![carbon];
    assert_eq!(
        enabled(&app, Page::Main, EXPAND),
        Some(false),
        "The entry and the button wait for the running expansion"
    );
    assert!(!app.generic_expand_enabled());
    Ok(())
}

fn pet_repeat() -> reshiki::document::Document {
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind};
    let mut doc = reshiki::document::Document::default();
    let chain: Vec<_> = ["C", "O", "C", "C", "O", "C"]
        .into_iter()
        .enumerate()
        .map(|(i, element)| doc.add_atom(element, World::new(i as f32 * 42., 0.)))
        .collect();
    for pair in chain.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    let ring: Vec<_> = [
        (252., 0.),
        (273., -36.),
        (315., -36.),
        (336., 0.),
        (315., 36.),
        (273., 36.),
    ]
    .into_iter()
    .map(|(x, y)| doc.add_atom("C", World::new(x, y)))
    .collect();
    doc.add_bond(chain[5], ring[0], 1, "plain");
    for i in 0..6 {
        doc.add_bond(
            ring[i],
            ring[(i + 1) % 6],
            if i % 2 == 0 { 2 } else { 1 },
            "plain",
        );
    }
    let carbonyl = doc.add_atom("C", World::new(378., 0.));
    doc.add_bond(ring[3], carbonyl, 1, "plain");
    let end = doc.add_atom("C", World::new(420., 0.));
    doc.add_bond(carbonyl, end, 1, "plain");
    for (carbon, x) in [(chain[5], 210.), (carbonyl, 378.)] {
        let oxygen = doc.add_atom("O", World::new(x, -42.));
        doc.add_bond(carbon, oxygen, 2, "plain");
    }
    let bracket = doc.next_id();
    doc.graphics.push(Graphic::dragged(
        bracket,
        GraphicKind::Brackets,
        World::new(20., -10.),
        World::new(398., 10.),
        Default::default(),
        BracketSides::Both,
        false,
    ));
    reshiki::generic::define_bracket(
        &doc,
        bracket,
        "3",
        reshiki::generic::RepeatPattern::HeadToTail,
    )
    .unwrap()
}

fn add_caption(doc: &mut reshiki::document::Document, text: &str) -> u64 {
    let id = doc.next_id();
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id,
        position: World::new(150., 100.),
        text: text.into(),
        format: Default::default(),
    });
    id
}

fn expansion_command(app: &App) -> Result<Action, String> {
    app.context_entries(Page::Main)
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Item {
                label: "Expand generic structures",
                action,
                enabled: true,
                ..
            } => Some(action),
            _ => None,
        })
        .ok_or("Missing caption expansion command".into())
}

#[test]
fn expand_context_follows_grouped_graphics_and_generated_name_captions() -> Result<(), String> {
    use super::super::generic::Action as Generic;
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind};
    let (mut app, _) = App::new();
    app.tab.doc = pet_repeat();
    let first = app.tab.doc.atoms.first().ok_or("PET atom")?.id;
    let atoms = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    let graphic = app.tab.doc.next_id();
    app.tab.doc.graphics.push(Graphic::dragged(
        graphic,
        GraphicKind::Line,
        World::new(20., 100.),
        World::new(100., 100.),
        Default::default(),
        BracketSides::Both,
        false,
    ));
    app.tab.doc.group_selection(&[first, graphic])?;
    let name = add_caption(&mut app.tab.doc, "PET");
    app.tab
        .doc
        .molecule_names
        .push(reshiki::molecule_names::MoleculeName {
            annotation: name,
            atoms,
            smiles: "OCCOC(=O)c1ccc(C(=O)C)cc1".into(),
            text: "PET".into(),
        });
    let unrelated = app.tab.doc.add_atom("C", World::new(700., 0.));
    let ordinary = add_caption(&mut app.tab.doc, "Unrelated caption");
    app.tab.doc.validate()?;
    let before = app.tab.doc.clone();
    for hit in [graphic, name] {
        assert!(!reshiki::generic::touches(&app.tab.doc, &[hit]));
        app.edit(Edit::ContextMenu {
            at: Default::default(),
            position: Point::new(30., 40.),
            selected: vec![unrelated],
            hit: vec![hit],
        });
        assert!(app.context_entries(Page::Main).iter().any(|entry| matches!(entry,
            Entry::Item {
                label: "Expand generic structures",
                enabled: true,
                action: Action::Run(message),
                ..
            } if matches!(message.as_ref(), Message::Generic(Generic::ExpandComponent(ids)) if *ids == [hit])
        )));
    }
    for hit in [unrelated, ordinary] {
        app.edit(Edit::ContextMenu {
            at: Default::default(),
            position: Point::new(30., 40.),
            selected: app.tab.doc.all_ids(),
            hit: vec![hit],
        });
        assert_eq!(enabled(&app, Page::Main, "Expand generic structures"), None);
    }
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[test]
fn expand_context_from_grouped_pet_caption_prepares_its_component() -> Result<(), String> {
    use super::super::generic::Action as Generic;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = pet_repeat();
    let caption = add_caption(&mut app.tab.doc, "PET");
    let grouped: Vec<_> = app
        .tab
        .doc
        .atoms
        .iter()
        .map(|atom| atom.id)
        .chain([caption])
        .collect();
    app.tab.doc.group_selection(&grouped)?;
    let expected = app.tab.doc.all_ids();
    let unrelated = app.tab.doc.add_atom("C", World::new(700., 0.));
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![unrelated],
        hit: vec![caption],
    });
    let before = app.tab.doc.clone();
    let source = app.tab.id;
    assert!(!reshiki::generic::touches(&app.tab.doc, &[caption]));
    assert_eq!(
        reshiki::generic::component_scope(&app.tab.doc, &[caption])?,
        expected
    );
    let action = expansion_command(&app)?;
    assert!(matches!(&action, Action::Run(message)
        if matches!(message.as_ref(), Message::Generic(Generic::ExpandComponent(ids)) if *ids == [caption])
    ));
    let task = app.context_action(action);
    assert!(app.generic.is_pending(), "{}", app.status);
    assert!(task.units() > 0);
    assert_eq!(app.tab.selected, [unrelated]);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.id, source);
    assert!(!app.tab.history.can_undo());
    assert!(app.tabs.background.is_empty());
    Ok(())
}

#[tokio::test]
async fn expand_context_from_grouped_alternative_caption_opens_concrete_products()
-> Result<(), String> {
    use super::super::generic::Action as Generic;
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let carbon = app.tab.doc.add_atom("C", World::default());
    let halogen = app.tab.doc.add_atom("Cl", World::new(42., 0.));
    app.tab.doc.add_bond(carbon, halogen, 1, "plain");
    app.tab.doc = reshiki::atom_text::apply(
        &app.tab.doc,
        halogen,
        "[Cl,Br]",
        reshiki::atom_text::Mode::Auto,
    )?;
    let caption = add_caption(&mut app.tab.doc, "Choices");
    app.tab.doc.group_selection(&[carbon, halogen, caption])?;
    let unrelated = app.tab.doc.add_atom("C", World::new(700., 0.));
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![unrelated],
        hit: vec![caption],
    });
    let before = app.tab.doc.clone();
    let source = app.tab.id;
    let action = expansion_command(&app)?;
    assert!(matches!(&action, Action::Run(message)
        if matches!(message.as_ref(), Message::Generic(Generic::ExpandComponent(ids)) if *ids == [caption])
    ));
    let task = app.context_action(action);
    assert!(app.generic.is_pending(), "{}", app.status);
    assert_eq!(app.tab.selected, [unrelated]);
    assert_eq!(app.tab.doc, before);
    let mut stream = iced_runtime::task::into_stream(task).ok_or("Missing expansion task")?;
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(!app.error, "{}", app.status);
    assert_eq!(
        app.status,
        "Expanded 2 concrete structures in a new drawing"
    );
    assert_ne!(app.tab.id, source);
    assert_eq!(app.tab.doc.atoms.len(), 4);
    assert_eq!(app.tab.doc.bonds.len(), 2);
    assert_eq!(app.tab.doc.annotations.len(), 2);
    assert!(
        app.tab
            .doc
            .annotations
            .iter()
            .all(|caption| caption.text == "Choices")
    );
    assert_eq!(app.tab.doc.groups.len(), 2);
    app.tab.doc.validate()?;
    let background = app.tabs.background.first().ok_or("Expansion source tab")?;
    assert_eq!(background.doc, before);
    assert!(!background.history.can_undo());
    Ok(())
}

#[tokio::test]
async fn expand_pet_from_ring_bond_context_opens_complete_product() {
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = pet_repeat();
    let bond = app.tab.doc.bonds[6].clone();
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![bond.a, bond.b],
        hit: vec![bond.a, bond.b],
    });
    let before = app.tab.doc.clone();
    let selected = app.tab.selected.clone();
    let source = app.tab.id;
    let action = app
        .context_entries(Page::Main)
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Item {
                label: "Expand generic structures",
                action,
                enabled: true,
                ..
            } => Some(action),
            _ => None,
        })
        .unwrap();
    let task = app.context_action(action);
    assert!(app.generic.is_pending(), "{}", app.status);
    assert_eq!(app.tab.selected, selected);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(!app.error, "{}", app.status);
    assert_eq!(
        app.status,
        "Expanded 1 concrete structures in a new drawing"
    );
    assert_ne!(app.tab.id, source);
    assert_eq!(app.tab.doc.atoms.len(), 44);
    assert_eq!(app.tab.doc.bonds.len(), 46);
    let molecule = reshiki::chemistry::document::prepare(&app.tab.doc).unwrap();
    let facts = molecule
        .state
        .graph
        .atoms
        .iter()
        .zip(&molecule.state.valences)
        .map(|(atom, valence)| reshiki::chemistry::AtomFacts {
            atomic_number: atom.atomic_number,
            isotope: atom.isotope,
            charge: atom.charge,
            hydrogens: (u32::from(atom.explicit_hydrogens) + valence.implicit_hydrogens) as u8,
            radical_electrons: atom.radical_electrons,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        reshiki::chemistry::properties(&facts).unwrap().formula,
        "C32H30O12"
    );
    assert_eq!(app.tabs.background.first().unwrap().doc, before);
    assert!(!app.tabs.background.first().unwrap().history.can_undo());
}

#[tokio::test]
async fn expand_context_uses_clicked_molecule_when_selection_contains_another_molecule() {
    use iced::futures::StreamExt;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = pet_repeat();
    let carbon = app.tab.doc.add_atom("C", World::new(700., 0.));
    let oxygen = app.tab.doc.add_atom("O", World::new(742., 0.));
    app.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    let bond = app.tab.doc.bonds[6].clone();
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: app.tab.doc.all_ids(),
        hit: vec![bond.a, bond.b],
    });
    let before = app.tab.doc.clone();
    let action = app
        .context_entries(Page::Main)
        .into_iter()
        .find_map(|entry| match entry {
            Entry::Item {
                label: "Expand generic structures",
                action,
                enabled: true,
                ..
            } => Some(action),
            _ => None,
        })
        .unwrap();
    let mut stream = iced_runtime::task::into_stream(app.context_action(action)).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
    assert!(!app.error, "{}", app.status);
    assert_eq!(
        app.status,
        "Expanded 1 concrete structures in a new drawing"
    );
    assert_eq!(app.tab.doc.atoms.len(), 44);
    assert_eq!(app.tab.doc.bonds.len(), 46);
    assert_eq!(app.tabs.background.first().unwrap().doc, before);
}

#[test]
fn properties_expand_pet_ring_bond_selection_explains_whole_molecule_requirement() {
    let (mut app, _) = App::new();
    app.tab.doc = pet_repeat();
    let bond = &app.tab.doc.bonds[6];
    app.tab.selected = vec![bond.a, bond.b];
    let before = app.tab.doc.clone();
    let task = app.generic_action(super::super::generic::Action::Expand);
    assert_eq!(task.units(), 0);
    assert!(app.error);
    assert_eq!(
        app.status,
        "Select whole molecules, or clear the selection to expand the whole drawing"
    );
    assert!(!app.generic.is_pending());
    assert_eq!(app.tab.doc, before);
    assert!(app.tabs.background.is_empty());
}

#[test]
fn chemical_name_menu_uses_clicked_component_and_switches_between_show_and_hide()
-> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::document::Document::from_json(include_bytes!(
        "../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))?;
    let first: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    let source = app.tab.doc.clone();
    reshiki::editing::append(&mut app.tab.doc, &source, World::new(250., 0.));
    let all = app.tab.doc.all_ids();
    app.tab.doc.group_selection(&all)?;
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: all,
        hit: vec![first[0]],
    });
    // One molecule's name is the Name row of its property caption.
    assert!(app.context_entries(Page::Main).iter().any(|entry| matches!(entry,
        Entry::Item { label: "Show chemical name", enabled: true, action: Action::Run(message), .. }
            if matches!(message.as_ref(), Message::Naming(super::super::naming::Action::NameRow(atoms)) if *atoms == first)
    )));
    let before = app.tab.doc.clone();
    let reopen = |app: &mut App| {
        app.edit(Edit::ContextMenu {
            at: Default::default(),
            position: Point::new(30., 40.),
            selected: app.tab.doc.all_ids(),
            hit: vec![first[0]],
        })
    };
    run_item(&mut app, Page::Main, "Show chemical name")?;
    assert!(reshiki::linked_properties::shown(
        &app.tab.doc,
        &first,
        reshiki::linked_properties::Property::Name
    ));
    reopen(&mut app);
    assert!(labels(&app, Page::Main).contains(&"Hide chemical name"));
    // Only the Show properties rows carry ticks.
    assert!(
        app.context_entries(Page::Main).iter().all(
            |entry| !matches!(entry, Entry::Item { action, .. } if app.ticked(action).is_some())
        )
    );
    run_item(&mut app, Page::Main, "Hide chemical name")?;
    assert!(app.tab.doc.property_captions.is_empty());
    let _ = app.update(Message::Undo);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    reopen(&mut app);
    // A name caption from an older drawing still hides on its own.
    reshiki::molecule_names::show(
        &mut app.tab.doc,
        &first,
        "ethan-1-ol".into(),
        "CCO".into(),
        Default::default(),
        true,
    )?;
    assert!(labels(&app, Page::Main).contains(&"Hide chemical name"));
    assert!(!labels(&app, Page::Main).contains(&"Show chemical name"));
    let shown = app.tab.doc.clone();
    run_item(&mut app, Page::Main, "Hide chemical name")?;
    assert!(app.tab.doc.annotations.is_empty());
    assert!(app.tab.doc.molecule_names.is_empty());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, shown);
    Ok(())
}

#[test]
fn chemical_names_entry_selects_the_clicked_molecule_and_opens_its_inspector() -> Result<(), String>
{
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::document::Document::from_json(include_bytes!(
        "../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))?;
    let mut first: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    let source = app.tab.doc.clone();
    reshiki::editing::append(&mut app.tab.doc, &source, World::new(250., 0.));
    let before = app.tab.doc.clone();
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![first[1]],
        hit: vec![first[1]],
    });
    let entries = app.context_entries(Page::Main);
    let index = entries
        .iter()
        .position(|entry| {
            matches!(
                entry,
                Entry::Item {
                    label: "Chemical names…",
                    ..
                }
            )
        })
        .ok_or("Missing Chemical names…")?;
    let Some(Entry::Item {
        action, enabled, ..
    }) = entries.get(index)
    else {
        return Err("Chemical names… is not a command".into());
    };
    assert!(enabled);
    assert_eq!(item_id(Page::Main, index, action), "menu-chemical-names");
    // It follows Show chemical name, which keeps its positional id.
    let Some(Entry::Item {
        label: "Show chemical name",
        action: show,
        ..
    }) = entries.get(index - 1)
    else {
        return Err("Chemical names… does not follow Show chemical name".into());
    };
    assert_eq!(
        item_id(Page::Main, index - 1, show),
        format!("menu-Main-{}", index - 1)
    );
    run_item(&mut app, Page::Main, "Chemical names…")?;
    assert!(app.context_menu.is_none());
    assert_eq!(app.inspector_tab, InspectorTab::Names);
    assert!(app.inspector_open);
    assert_eq!(app.inspector_width(), 320.);
    let mut selected = app.tab.selected.clone();
    selected.sort_unstable();
    first.sort_unstable();
    assert_eq!(selected, first);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[test]
fn copy_as_menu_names_scope_and_explains_disabled_reactions() -> Result<(), String> {
    use reshiki::clipboard::CopyFormat;
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let original = app.tab.doc.clone();
    assert!(labels(&app, Page::Main).contains(&"Copy as"));
    assert!(
        app.context_entries(Page::CopyAs)
            .iter()
            .any(|entry| { matches!(entry, Entry::Hint("Copy as · whole drawing")) })
    );
    app.tab.selected = app.tab.doc.all_ids();
    assert!(
        app.context_entries(Page::CopyAs)
            .iter()
            .any(|entry| { matches!(entry, Entry::Hint("Copy as · selected objects")) })
    );
    assert!(app.context_entries(Page::CopyAs).iter().any(|entry| {
        matches!(entry, Entry::Hint(reason) if reason.contains("one complete defined reaction"))
    }));
    for format in [CopyFormat::Mol, CopyFormat::Smiles, CopyFormat::Rxn] {
        assert!(app.context_entries(Page::CopyAs).iter().any(|entry| {
            matches!(entry, Entry::Item { action: Action::Run(message), enabled, .. }
                    if matches!(message.as_ref(), Message::CopyAs(value) if *value == format)
                    && *enabled == (format != CopyFormat::Rxn))
        }));
    }
    app.context_menu = Some(State::new(Point::new(20., 20.), Page::Main));
    let _ = app.context_action(Action::Page(Page::CopyAs));
    assert_eq!(
        app.context_menu
            .as_ref()
            .unwrap()
            .children
            .last()
            .unwrap()
            .page,
        Page::CopyAs
    );
    let _ = app.context_action(Action::Page(Page::Main));
    assert_eq!(
        app.context_menu.as_ref().map(|state| state.page),
        Some(Page::Main)
    );
    assert_eq!(app.tab.doc, original);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[test]
fn copy_as_reuses_one_snapshot_until_selection_or_drawing_changes() {
    let (mut app, _) = App::new();
    let a = app.tab.doc.add_atom("C", World::default());
    let b = app.tab.doc.add_atom("O", World::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.context_menu = Some(State::new(Point::ORIGIN, Page::CopyAs));
    let name_enabled = |app: &App| {
        app.context_entries(Page::CopyAs).iter().any(|entry| {
            matches!(entry, Entry::Item { action: Action::Run(message), enabled: true, .. }
                if matches!(message.as_ref(), Message::CopyAs(CopyFormat::Name)))
        })
    };
    let count = || COPY_SNAPSHOTS.with(std::cell::Cell::get);
    let before = count();
    assert!(name_enabled(&app));
    assert!(name_enabled(&app));
    app.copy_as_busy = true;
    assert!(!name_enabled(&app));
    app.copy_as_busy = false;
    assert_eq!(count(), before + 1);
    app.tab.selected = vec![a];
    assert!(!name_enabled(&app));
    assert_eq!(count(), before + 2);
    app.tab.doc.bonds.clear();
    app.tab.revision += 1;
    assert!(name_enabled(&app));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.file_epoch += 1;
    assert!(!name_enabled(&app));
    assert_eq!(count(), before + 4);
}

#[test]
fn copy_as_name_menu_requires_a_complete_molecule() {
    use reshiki::clipboard::CopyFormat;

    let (mut app, _) = App::new();
    let carbon = app.tab.doc.add_atom("C", World::default());
    let oxygen = app.tab.doc.add_atom("O", World::new(42., 0.));
    app.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    for (selected, expected) in [(vec![carbon], false), (vec![carbon, oxygen], true)] {
        app.tab.selected = selected;
        assert!(app.context_entries(Page::CopyAs).iter().any(|entry| {
            matches!(entry, Entry::Item { action: Action::Run(message), enabled, .. }
                if matches!(message.as_ref(), Message::CopyAs(CopyFormat::Name))
                && *enabled == expected)
        }));
        if !expected {
            assert!(app.context_entries(Page::CopyAs).iter().any(|entry| {
                matches!(entry, Entry::Hint(reason) if reason.contains("charge-balanced salt"))
            }));
        }
    }
}

#[test]
fn copy_as_menu_offers_both_model_files_for_one_current_model() {
    use reshiki::{
        clipboard::CopyFormat,
        models3d::{ForceField, Model3d, Placed},
    };
    let (mut app, _) = App::new();
    let id = app.tab.doc.add_atom("O", World::default());
    app.tab.doc.models.push(Model3d::new(
        &app.tab.doc,
        vec![Placed { id, xyz: [0.; 3] }],
        vec![],
        ForceField::default(),
    ));
    app.context_menu = Some(State::new(Point::ORIGIN, Page::CopyAs));
    let offered = |app: &App, format| {
        app.context_entries(Page::CopyAs).iter().find_map(|entry| {
            let Entry::Item {
                action: Action::Run(message),
                enabled,
                ..
            } = entry
            else {
                return None;
            };
            matches!(message.as_ref(), Message::CopyAs(value) if *value == format)
                .then_some(*enabled)
        })
    };
    for format in [CopyFormat::Glb, CopyFormat::Stl] {
        assert_eq!(offered(&app, format), Some(false));
    }
    app.tab.selected = vec![id];
    for format in [CopyFormat::Glb, CopyFormat::Stl] {
        assert_eq!(offered(&app, format), Some(format.available()));
    }
    app.tab.inspector_ui.stl_size = Some("invalid".into());
    assert_eq!(offered(&app, CopyFormat::Stl), Some(false));
    assert_eq!(
        offered(&app, CopyFormat::Glb),
        Some(CopyFormat::Glb.available())
    );
    app.copy_as_busy = true;
    assert_eq!(offered(&app, CopyFormat::Glb), Some(false));
}

#[test]
fn copy_as_menu_and_command_share_inference_and_explicit_selection_guards() {
    use reshiki::clipboard::CopyFormat;
    let (mut app, _) = App::new();
    let reactant = app.tab.doc.add_atom("O", World::default());
    let product = app.tab.doc.add_atom("O", World::new(240., 0.));
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        World::new(90., 0.),
        World::new(150., 0.),
        Default::default(),
        Default::default(),
    ));
    app.tab.selected = app.tab.doc.all_ids();
    let enabled = |app: &App, format| {
        app.context_entries(Page::CopyAs).iter().any(|entry| {
            matches!(entry, Entry::Item { action: Action::Run(message), enabled: true, .. }
                if matches!(message.as_ref(), Message::CopyAs(value) if *value == format))
        })
    };
    assert!(enabled(&app, CopyFormat::ChemDoodleReaction));
    assert!(enabled(&app, CopyFormat::Rxn));
    assert!(!enabled(&app, CopyFormat::Smiles));
    let original = app.tab.doc.clone();
    let selection = app.tab.selected.clone();
    assert!(app.copy_as(CopyFormat::ChemDoodleReaction).units() > 0);
    assert_eq!(app.tab.doc, original);
    assert_eq!(app.tab.selected, selection);
    assert!(!app.tab.history.can_undo());
    app.copy_as_busy = false;
    app.tab.clipboard_busy = false;
    app.tab.doc.reactions = vec![
        reshiki::reactions::copy_reaction(&original, &original)
            .unwrap()
            .unwrap(),
    ];
    app.tab.selected = vec![reactant, arrow];
    let explicit = app.tab.doc.clone();
    assert!(!enabled(&app, CopyFormat::Smiles));
    assert!(!enabled(&app, CopyFormat::ChemDoodleReaction));
    assert!(enabled(&app, CopyFormat::Cdxml));
    for format in [CopyFormat::Smiles, CopyFormat::ChemDoodleReaction] {
        assert_eq!(app.copy_as(format).units(), 0);
        assert!(app.error);
        assert!(app.status.contains("complete defined reaction"));
    }
    assert_eq!(app.tab.doc, explicit);
    assert!(!app.tab.history.can_undo());
    app.tab.selected = vec![reactant, product];
    assert!(!enabled(&app, CopyFormat::Smiles));
    assert_eq!(app.copy_as(CopyFormat::Smiles).units(), 0);
    assert!(app.status.contains("participant"));
    app.tab.selected = vec![product];
    assert!(enabled(&app, CopyFormat::Smiles));
}

#[test]
fn row_menus_toggle_and_explain_unavailable_arrange_commands() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    app.tab.selected = app.tab.doc.all_ids();
    let before = app.tab.doc.clone();
    let open = Message::ContextMenu(Action::Open(Page::AlignObjects, 300.));
    let _ = app.update(open.clone());
    assert_eq!(
        app.context_menu.as_ref().map(|m| m.page),
        Some(Page::AlignObjects)
    );
    let _ = app.update(open);
    assert!(
        app.context_menu.is_none(),
        "The same button closes its menu"
    );
    // One molecule is one object: alignment is unavailable and says why.
    assert_eq!(
        labels(&app, Page::Arrange),
        [
            "Align needs 2 objects",
            "Distribute needs 3 objects",
            "Bring to front",
            "Send to back",
            "Flip horizontal",
            "Flip vertical",
            "Rotate 180°"
        ]
    );
    assert!(run_item(&mut app, Page::Arrange, "Align needs 2 objects").is_err());
    let model = if super::super::xtb::available() {
        vec![
            "Optimize with GFN2-xTB",
            "Opt + freq",
            "Force-field 3D model (MMFF94s)…",
            "Calculation settings…",
        ]
    } else {
        vec!["3D optimize…"]
    };
    let folded = |labels: &[&'static str]| -> Vec<&'static str> { [labels, &model].concat() };
    assert_eq!(
        labels(&app, Page::More(3)),
        folded(&["Group", "Compound labels…"]),
        "Default keyboard drawing folds the global commands first"
    );
    assert_eq!(
        labels(&app, Page::More(5)),
        folded(&[
            "Move & attach…",
            "Coordinate in place…",
            "Group",
            "Compound labels…"
        ]),
        "⋯ keeps the folded commands in row order"
    );
    let _ = app.update(Message::KeyboardDrawing(
        super::super::keyboard_drawing::Action::Leave,
    ));
    assert_eq!(
        labels(&app, Page::More(2)),
        folded(&["Keyboard drawing"]),
        "⋯ lists the folded commands in row order"
    );
    let _ = app.update(Message::ContextMenu(Action::Open(Page::Arrange, 300.)));
    run_item(&mut app, Page::Arrange, "Flip horizontal")?;
    assert!(app.context_menu.is_none());
    assert_ne!(app.tab.doc, before);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    Ok(())
}

#[test]
fn context_commands_follow_the_target_without_modifying_the_drawing() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let ring = app.tab.doc.all_ids();
    let atom = *ring.first().ok_or("ring")?;
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        World::new(100., 100.),
        World::new(160., 100.),
        Default::default(),
        Default::default(),
    ));
    let before = app.tab.doc.clone();
    assert_eq!(
        labels(&app, Page::Main),
        [
            "Undo",
            "Redo",
            "Paste",
            "Copy image on",
            "Copy as",
            "Select all",
            "Fit drawing"
        ]
        .into_iter()
        .filter(|label| *label != "Copy image on" || reshiki::clipboard::available())
        .collect::<Vec<_>>()
    );
    app.tab.selected = vec![atom];
    let single = labels(&app, Page::Main);
    assert!(single.contains(&"Edit atom label…"));
    assert!(!single.contains(&"3D tilt"));
    assert!(!single.contains(&"Bond appearance"));
    assert!(single.contains(&"Select molecule"));
    assert!(single.contains(&"Edit in 3D"));
    app.tab.selected = ring.clone();
    let molecule = labels(&app, Page::Main);
    assert!(!molecule.contains(&"Select molecule"));
    for expected in [
        "3D tilt",
        "Edit in 3D",
        "Arrange & transform",
        "Bond appearance",
        "Attachment points",
    ] {
        assert!(molecule.contains(&expected), "Missing {expected}");
    }
    assert!(!molecule.contains(&"Bond in front"));
    assert!(labels(&app, Page::Bonds).contains(&"Bond in front"));
    assert!(!labels(&app, Page::Align).contains(&"Align middle"));
    app.tab.selected.push(arrow);
    assert!(!labels(&app, Page::Main).contains(&"Attachment points"));
    assert!(!labels(&app, Page::Main).contains(&"Edit in 3D"));
    assert!(labels(&app, Page::Align).contains(&"Align middle"));
    app.tab.selected = vec![arrow];
    let arrow_items = labels(&app, Page::Main);
    assert!(arrow_items.contains(&"Reverse arrow"));
    assert!(!arrow_items.contains(&"Edit in 3D"));
    assert!(!arrow_items.contains(&"3D tilt"));
    assert!(!arrow_items.contains(&"Bond appearance"));
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

/// Align, distribute and flip have one name in the right-click menu, the
/// context row menus and the command palette.
#[test]
fn arrange_commands_have_one_name_on_every_surface() {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        World::new(100., 100.),
        World::new(160., 100.),
        Default::default(),
        Default::default(),
    ));
    app.tab.selected = app.tab.doc.all_ids();
    let menu: Vec<_> = app
        .context_entries(Page::Align)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Item {
                label,
                action: Action::Run(message),
                ..
            } => Some((format!("{message:?}"), label)),
            _ => None,
        })
        .collect();
    let palette = super::super::command_palette::catalog::build(&app);
    let commands = [
        &Command::HORIZONTAL[..],
        &Command::VERTICAL,
        &Command::DISTRIBUTE,
        &Command::TRANSFORM[..2],
    ];
    for command in commands.concat() {
        let message = format!("{:?}", command.message());
        assert!(
            menu.contains(&(message.clone(), command.name())),
            "{message} is {} in the right-click menu",
            command.name()
        );
        assert!(
            palette.iter().any(|c| {
                matches!(&c.run, super::super::command_palette::catalog::Run::Send(messages)
                    if messages.first().is_some_and(|m| format!("{m:?}") == message)
                        && c.name == command.name())
            }),
            "{message} is {} in the palette",
            command.name()
        );
    }
}

#[test]
fn context_tilt_routes_all_axes_and_tool_without_losing_selection() -> Result<(), String> {
    for (label, around_x, degrees) in [
        ("X −15°", true, -15.),
        ("X +15°", true, 15.),
        ("Y −15°", false, -15.),
        ("Y +15°", false, 15.),
    ] {
        let (mut app, _) = App::new();
        app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
        let ids = app.tab.doc.all_ids();
        let source = app.tab.doc.clone();
        reshiki::editing::append(&mut app.tab.doc, &source, World::new(240., 0.));
        let before = app.tab.doc.clone();
        app.edit(Edit::ContextMenu {
            at: Default::default(),
            position: Point::new(20., 20.),
            hit: vec![],
            selected: ids.clone(),
        });
        run_item(&mut app, Page::Main, "3D tilt")?;
        assert!(matches!(
            app.context_menu
                .as_ref()
                .and_then(|s| s.children.last())
                .map(|child| child.page),
            Some(Page::Tilt)
        ));
        let _ = app.context_action(Action::Page(Page::Main));
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
        run_item(&mut app, Page::Main, "3D tilt")?;
        run_item(&mut app, Page::Tilt, label)?;
        let mut expected = before.clone();
        reshiki::projection::tilt(&mut expected, &ids, degrees, around_x);
        assert_eq!(app.tab.doc, expected);
        assert_eq!(app.tab.selected, ids);
        assert!(app.context_menu.is_none());
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, expected);
        app.edit(Edit::ContextMenu {
            at: Default::default(),
            position: Point::new(20., 20.),
            hit: vec![],
            selected: ids.clone(),
        });
        run_item(&mut app, Page::Tilt, "Drag to tilt")?;
        assert_eq!(app.tool, Tool::Tilt);
        assert_eq!(app.tab.selected, ids);
        assert_eq!(app.tab.doc, expected);
        assert!(app.context_menu.is_none());
    }
    Ok(())
}

#[test]
fn tilt_drag_is_one_undo_step_and_matches_projection_preview() {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., true);
    let ids = app.tab.doc.all_ids();
    let source = app.tab.doc.clone();
    reshiki::editing::append(&mut app.tab.doc, &source, World::new(240., 0.));
    let before = app.tab.doc.clone();
    app.tab.selected = ids.clone();
    let _ = app.update(Message::Tool(Tool::Tilt));
    assert_eq!(app.tab.selected, ids);
    assert!(!app.tab.history.can_undo());
    let mut preview = before.clone();
    crate::canvas::tilt::apply(&mut preview, &ids, 30., -15.);
    app.edit(Edit::Tilt {
        ids: ids.clone(),
        x: 30.,
        y: -15.,
    });
    assert_eq!(app.tab.doc, preview);
    assert_eq!(app.tab.doc.bonds, before.bonds);
    assert_eq!(app.tool, Tool::Tilt);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, preview);
}

#[test]
fn context_alignment_preserves_molecular_geometry_and_undo_restores_every_group()
-> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let source = app.tab.doc.clone();
    reshiki::editing::append(&mut app.tab.doc, &source, World::new(240., 80.));
    let arrow = Arrow::new(
        app.tab.doc.next_id(),
        World::new(90., -60.),
        World::new(160., -60.),
        Default::default(),
        Default::default(),
    );
    app.tab.doc.arrows.push(arrow);
    let before = app.tab.doc.clone();
    let ids = app.tab.doc.all_ids();
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(20., 20.),
        hit: vec![],
        selected: ids.clone(),
    });
    assert_eq!(app.alignment_count(), 3);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::InspectorScroll(0.));
    assert!(
        app.context_menu.is_some(),
        "Background inspector updates must leave the menu open"
    );
    let _ = app.context_action(Action::Run(Box::new(Message::Arrange(
        Arrange::AlignVertical,
    ))));
    assert!(app.context_menu.is_none());
    let centers: Vec<_> = reshiki::editing::groups(&app.tab.doc, &ids)
        .iter()
        .map(|ids| {
            let (lo, hi) =
                reshiki::scene::selection_bounds(&app.tab.doc, ids).ok_or("selection bounds")?;
            Ok::<_, String>((lo.y + hi.y) / 2.)
        })
        .collect::<Result<_, _>>()?;
    let center = centers.first().ok_or("alignment center")?;
    assert!(centers.iter().all(|y| (y - center).abs() < 0.001));
    for bond in &app.tab.doc.bonds {
        let length = |doc: &reshiki::document::Document| -> Result<f32, String> {
            Ok(doc
                .atom(bond.a)
                .ok_or("bond start")?
                .position
                .distance(doc.atom(bond.b).ok_or("bond end")?.position))
        };
        assert!((length(&app.tab.doc)? - length(&before)?).abs() < 0.001);
    }
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(20., 20.),
        hit: vec![],
        selected: ids,
    });
    let _ = app.update(Message::Escape);
    assert!(app.context_menu.is_none());
    assert_eq!(app.tab.doc, before);
    Ok(())
}

#[tokio::test]
async fn inserted_examples_keep_existing_objects_and_can_be_removed_in_one_undo()
-> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let before = app.tab.doc.clone();
    let result = app
        .engine
        .request(reshiki::engine::Request::import_smiles("CCO"))
        .await?;
    let _ = app.update(Message::EngineDone {
        revision: app.tab.revision,
        kind: super::super::Job::Insert,
        result: Box::new(Ok(result)),
    });
    assert_eq!(app.tab.doc.atoms.len(), before.atoms.len() + 3);
    assert_eq!(app.tab.selected.len(), 3);
    for atom in &before.atoms {
        assert_eq!(app.tab.doc.atom(atom.id), Some(atom));
    }
    let (_, old_max) = before.bounds();
    assert!(app.tab.selected.iter().all(|id| {
        app.tab
            .doc
            .atom(*id)
            .is_some_and(|a| a.position.x > old_max.x)
    }));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    Ok(())
}

#[test]
fn edit_in_3d_targets_one_flat_molecule_or_the_clicked_frame() {
    use crate::app::studio3d::Action as Studio;
    use reshiki::models3d::{Display, frame_origin};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, [a, b], [c, n]) = crate::canvas::tilt::shown(Display::ThreeD);
    app.tab.doc = doc;
    app.set_selection(vec![c, n]);
    assert!(matches!(
        app.main_context_menu_action("Edit in 3D"),
        Some(Message::ContextMenu(Action::Run(message)))
            if matches!(*message, Message::Studio3d(Studio::OpenLinkedFromSelection))
    ));
    app.tab.busy = true;
    assert_eq!(enabled(&app, Page::Main, "Edit in 3D"), Some(false));
    app.tab.busy = false;
    app.set_selection(vec![a, c]);
    assert_eq!(enabled(&app, Page::Main, "Edit in 3D"), None);

    let at = frame_origin(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    app.edit(Edit::ContextMenu {
        at,
        position: Point::ORIGIN,
        selected: vec![a, b],
        hit: vec![a, b],
    });
    assert_eq!(
        labels(&app, Page::Main)
            .iter()
            .filter(|&&label| label == "Edit in 3D")
            .count(),
        1
    );
    assert!(matches!(
        app.main_context_menu_action("Edit in 3D"),
        Some(Message::ContextMenu(Action::Run(message)))
            if matches!(*message, Message::Studio3d(Studio::OpenLinkedModel(_)))
    ));
}

#[test]
fn show_as_offers_the_views_the_molecule_is_not_in() {
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    app.tab.selected = app.tab.doc.all_ids();
    assert!(outline(&app, Page::Main).contains(&"Show as"));
    assert_eq!(enabled(&app, Page::Model, "2D drawing"), Some(false));
    assert_eq!(enabled(&app, Page::Model, "3D model"), Some(true));
    assert_eq!(enabled(&app, Page::Model, "2D and 3D"), Some(true));
}

#[test]
fn show_as_can_cancel_a_generation_in_flight() {
    use reshiki::models3d::Display;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    app.tab.selected = app.tab.doc.all_ids();
    let _ = app.update(Message::Models3d(super::super::models3d::Action::Show(
        Display::ThreeD,
    )));
    assert!(app.tab.model_job.is_some(), "generation started");
    assert_eq!(enabled(&app, Page::Model, "2D drawing"), Some(true));
    assert_eq!(enabled(&app, Page::Model, "3D model"), Some(false));
}

#[test]
fn show_as_is_offered_for_a_molecule_shown_in_3d() {
    use reshiki::models3d::{self, Display, ForceField, Model3d, Placed};
    let (mut app, _) = App::new();
    let doc = &mut app.tab.doc;
    let c = doc.add_atom("C", World::new(0., 0.));
    let o = doc.add_atom("O", World::new(36., 0.));
    doc.add_bond(c, o, 1, "plain");
    let placed = |id, xyz| Placed { id, xyz };
    let model = Model3d::new(
        doc,
        vec![placed(c, [-0.7, 0., 0.]), placed(o, [0.7, 0., 0.])],
        vec![],
        ForceField::Mmff94s,
    );
    doc.models.push(model);
    reshiki::models3d::require_version(doc);
    assert!(models3d::set_display(doc, 0, Display::ThreeD));
    app.tab.selected = vec![c, o];
    assert!(outline(&app, Page::Main).contains(&"Show as"));
    assert_eq!(enabled(&app, Page::Model, "3D model"), Some(false));
    assert_eq!(enabled(&app, Page::Model, "2D drawing"), Some(true));
    assert_eq!(
        enabled(&app, Page::Model, "2D from the 3D view"),
        Some(true)
    );
    assert_eq!(enabled(&app, Page::Model, "2D and 3D"), Some(true));
}

#[test]
fn chemical_name_format_menu_targets_annotations_and_uses_document_history() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let atom = app.tab.doc.add_atom("C", World::default());
    app.tab.selected = vec![atom];
    assert!(!labels(&app, Page::Main).contains(&"Format as chemical name"));
    app.tab.doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: 2,
        position: World::new(0., 50.),
        text: "tert-butyl".into(),
        format: Default::default(),
    });
    app.tab.selected = vec![2];
    let before = app.tab.doc.clone();
    run_item(&mut app, Page::Main, "Format as chemical name").unwrap();
    let label = &app.tab.doc.annotations[0];
    assert_eq!(label.format.spans.len(), 1);
    assert_eq!(
        &label.text[label.format.spans[0].start..label.format.spans[0].end],
        "tert"
    );
    assert!(label.format.spans[0].style.italic);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn show_properties_menu_ticks_shown_rows_and_starts_with_weight() -> Result<(), String> {
    use reshiki::linked_properties::{Property, shown};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::document::Document::from_json(include_bytes!(
        "../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))?;
    let ethanol: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    // A counter-ion is its own molecule.
    app.tab.doc.add_atom("Na", World::new(200., 0.));
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![ethanol[0]],
        hit: vec![ethanol[0]],
    });
    assert_eq!(
        labels(&app, Page::Properties),
        [
            "Name",
            "Formula",
            "Mol. Wt.",
            "Exact Mass",
            "cLogP",
            "TPSA",
            "Elemental analysis"
        ]
    );
    let index = app
        .context_entries(Page::Main)
        .iter()
        .position(|entry| {
            matches!(
                entry,
                Entry::Item {
                    label: "Show properties",
                    ..
                }
            )
        })
        .ok_or("Missing Show properties")?;
    // ArrowRight only opens the list.
    let _ = app.context_action(Action::FocusedKey(0, index, Named::ArrowRight));
    assert!(app.tab.doc.property_captions.is_empty());
    // Clicking the row itself shows Mol. Wt. and opens the list.
    let _ = app.context_action(Action::Activate(0, index));
    assert!(shown(&app.tab.doc, &ethanol, Property::Weight));
    assert_eq!(app.tab.doc.property_captions[0].atoms, ethanol);
    assert!(
        app.context_menu
            .as_ref()
            .is_some_and(|menu| menu.children.len() == 1)
    );
    let ticks: Vec<_> = app
        .context_entries(Page::Properties)
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item { action, .. } => app.ticked(action),
            _ => None,
        })
        .collect();
    assert_eq!(ticks, [false, false, true, false, false, false, false]);
    // The name row sits above a separator.
    assert!(matches!(
        app.context_entries(Page::Properties)[1],
        Entry::Separator
    ));
    run_item(&mut app, Page::Properties, "Formula")?;
    assert!(app.context_menu.is_none());
    assert!(shown(&app.tab.doc, &ethanol, Property::Formula));
    let _ = app.update(Message::Undo);
    assert!(!shown(&app.tab.doc, &ethanol, Property::Formula));
    assert!(shown(&app.tab.doc, &ethanol, Property::Weight));
    // Enter on the row does what a click does.
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.property_captions.is_empty());
    app.edit(Edit::ContextMenu {
        at: Default::default(),
        position: Point::new(30., 40.),
        selected: vec![ethanol[0]],
        hit: vec![ethanol[0]],
    });
    let _ = app.context_action(Action::FocusedKey(0, index, Named::Enter));
    assert!(shown(&app.tab.doc, &ethanol, Property::Weight));
    assert!(
        app.context_menu
            .as_ref()
            .is_some_and(|menu| menu.children.len() == 1)
    );
    Ok(())
}

#[test]
fn copy_image_on_lists_backgrounds_then_saved_colors_and_ticks_the_default() {
    use crate::appearance::Background;
    let (mut app, _) = App::new();
    app.appearance.background_colors = vec![[30, 42, 68]];
    app.appearance.copy_background = Background::Canvas;
    // The submenu sits before Copy as, with or without a selection.
    let main = labels(&app, Page::Main);
    let at = main.iter().position(|label| *label == "Copy image on");
    assert_eq!(
        at.map(|at| main[at + 1]),
        reshiki::clipboard::available().then_some("Copy as")
    );
    let entries = app.context_entries(Page::CopyImageOn);
    let rows: Vec<_> = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item { label, swatch, .. } => Some((shown(label, *swatch), *swatch)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Transparent".into(), Some((Paper::Transparent, false))),
            ("Canvas".into(), Some((Paper::Canvas, true))),
            ("White".into(), Some((Paper::Color([255; 3]), false))),
            ("Black".into(), Some((Paper::Color([0; 3]), false))),
            ("#1E2A44".into(), Some((Paper::Color([30, 42, 68]), false))),
            ("Editable drawing".into(), None),
            ("Change the default…".into(), None),
        ]
    );
    // A pick copies on that background once; the default stays.
    let Some(Entry::Item { action, .. }) = entries.get(2) else {
        panic!("White row");
    };
    assert!(matches!(
        action,
        Action::Run(message) if matches!(**message, Message::CopyImageOn(Paper::Color([255, 255, 255]), true))
    ));
    app.context_menu = Some(State::new(Point::ORIGIN, Page::Main));
    let _ = app.context_action(Action::Run(Box::new(Message::Settings(
        crate::app::settings_page::Action::Open(Some(
            crate::app::settings_page::Section::CopyExport,
        )),
    ))));
    assert!(app.context_menu.is_none());
    assert_eq!(app.appearance.copy_background, Background::Canvas);
}

/// Copy image on's Editable drawing row starts at the Settings default each
/// time the menu opens, stays open when toggled, and changes only that copy.
#[test]
fn copy_image_on_editable_drawing_changes_one_copy_and_keeps_the_default() {
    let (mut app, _) = App::new();
    app.appearance.export_editable_drawing = false;
    // Opened on its own: the main menu lists Copy image on only where a
    // native clipboard is available, which a headless Linux session lacks.
    let open = |app: &mut App| {
        app.context_menu = Some(State::new(Point::ORIGIN, Page::CopyImageOn));
    };
    let row = |app: &App, find: fn(&Action) -> bool| {
        app.context_entries(Page::CopyImageOn)
            .iter()
            .position(|entry| matches!(entry, Entry::Item { action, .. } if find(action)))
            .expect("row")
    };
    let editable = |action: &Action| matches!(action, Action::Editable);
    let background = |action: &Action| match action {
        Action::Run(message) => matches!(**message, Message::CopyImageOn(..)),
        _ => false,
    };
    // What each background row copies with: the same pictures dispatch uses.
    let copies = |app: &App| {
        app.context_entries(Page::CopyImageOn)
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item {
                    action: Action::Run(message),
                    ..
                } => match *message {
                    Message::CopyImageOn(paper, editable) => {
                        Some(app.copy_pictures(Some((paper, editable))).editable)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    open(&mut app);
    assert!(!app.copy_editable(), "starts at the default");
    assert_eq!(copies(&app), [false; 4]);
    let _ = app.context_action(Action::Activate(0, row(&app, editable)));
    assert!(app.context_menu.is_some(), "the menu stays open");
    assert!(app.copy_editable());
    assert_eq!(copies(&app), [true; 4], "every background copies with it");
    assert!(!app.appearance.export_editable_drawing, "the default stays");
    // Picking a background copies once and closes the menu.
    let _ = app.context_action(Action::Activate(0, row(&app, background)));
    assert!(app.context_menu.is_none());
    assert!(app.clipboard_working(), "the copy started");
    assert!(!app.appearance.export_editable_drawing);
    assert!(
        !app.copy_pictures(None).editable,
        "Copy, Copy image and Copy as follow the default"
    );
    open(&mut app);
    assert!(
        !app.copy_editable(),
        "a new menu starts at the default again"
    );
}

#[test]
fn show_formula_and_masses_below_adds_the_missing_lines_in_one_step() -> Result<(), String> {
    use reshiki::linked_properties::{Property, shown};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::document::Document::from_json(include_bytes!(
        "../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))?;
    app.appearance.two_decimal_weight = true;
    let ethanol: Vec<_> = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    let open = |app: &mut App| {
        app.edit(Edit::ContextMenu {
            position: Point::new(30., 40.),
            at: app.tab.doc.atom(ethanol[0]).unwrap().position,
            selected: vec![ethanol[0]],
            hit: vec![ethanol[0]],
        })
    };
    let _ = app.update(Message::ToggleProperty(ethanol.clone(), Property::Weight));
    let weight = app.tab.doc.clone();
    open(&mut app);
    run_item(&mut app, Page::Main, "Show formula & masses below")?;
    assert!(app.context_menu.is_none());
    let link = &app.tab.doc.property_captions[0];
    assert_eq!(link.properties, Property::MASSES);
    assert_eq!(
        app.tab
            .doc
            .annotations
            .iter()
            .find(|a| Some(a.id) == link.annotation)
            .map(|a| a.text.as_str()),
        Some("Formula: C2H6O\nMol. Wt.: 46.07\nExact Mass: 46.0419")
    );
    // Everything shown: the entry stays, unavailable.
    open(&mut app);
    assert!(app.context_entries(Page::Main).iter().any(|entry| matches!(
        entry,
        Entry::Item {
            label: "Show formula & masses below",
            enabled: false,
            ..
        }
    )));
    app.context_menu = None;
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, weight);
    assert!(!shown(&app.tab.doc, &ethanol, Property::ExactMass));
    Ok(())
}

#[test]
fn compound_caption_menu_edits_its_molecule_even_in_a_larger_selection() -> Result<(), String> {
    use crate::app::compound_numbers::Action as Labels;
    use reshiki::compound_numbers::label;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Default::default();
    let other = app.tab.doc.add_atom("C", World::default());
    let oxygen = app.tab.doc.add_atom("O", World::new(200., 0.));
    let _ = app.update(Message::NumberCompound(vec![oxygen]));
    let caption = label(&app.tab.doc, &[oxygen]).unwrap().annotation;
    let before = app.tab.doc.clone();
    for selected in [vec![caption], vec![other, caption]] {
        app.edit(Edit::ContextMenu {
            at: app.tab.doc.annotations[0].position,
            position: Point::new(30., 40.),
            selected,
            hit: vec![caption],
        });
        assert_eq!(enabled(&app, Page::Main, "Number compound"), None);
        app.tab.busy = true;
        assert_eq!(enabled(&app, Page::Main, "Compound labels…"), Some(false));
        app.tab.busy = false;
        run_item(&mut app, Page::Main, "Compound labels…")?;
        assert!(app.compound_labels.open());
        let _ = app.update(Message::CompoundLabels(Labels::Label("3a".into())));
        let _ = app.update(Message::CompoundLabels(Labels::Apply));
        let link = label(&app.tab.doc, &[oxygen]).unwrap();
        assert_eq!(link.annotation, caption);
        assert_eq!(link.text, "3a");
        assert!(label(&app.tab.doc, &[other]).is_none());
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
    Ok(())
}

#[test]
fn ordinary_text_that_looks_like_a_compound_label_keeps_its_text_menu() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Default::default();
    app.tab.doc.add_atom("C", World::default());
    let text = add_caption(&mut app.tab.doc, "3a (81%)");
    app.edit(Edit::ContextMenu {
        at: app.tab.doc.annotations[0].position,
        position: Point::new(30., 40.),
        selected: vec![text],
        hit: vec![text],
    });
    assert_eq!(enabled(&app, Page::Main, "Compound labels…"), None);
    assert_eq!(
        enabled(&app, Page::Main, "Format as chemical name"),
        Some(true)
    );
}

#[test]
fn number_compound_context_action_targets_clicked_molecule_once() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::document::Document::default();
    let left = app.tab.doc.add_atom("C", World::default());
    let right = app.tab.doc.add_atom("O", World::new(200., 0.));
    let before = app.tab.doc.clone();
    app.edit(Edit::ContextMenu {
        position: Point::new(30., 40.),
        at: app.tab.doc.atom(right).unwrap().position,
        selected: vec![right],
        hit: vec![right],
    });
    assert_eq!(enabled(&app, Page::Main, "Number compound"), Some(true));
    run_item(&mut app, Page::Main, "Number compound")?;
    assert_eq!(
        reshiki::compound_numbers::label(&app.tab.doc, &[right])
            .unwrap()
            .text,
        "1"
    );
    assert!(reshiki::compound_numbers::label(&app.tab.doc, &[left]).is_none());
    assert_eq!(enabled(&app, Page::Main, "Number compound"), Some(false));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    Ok(())
}

#[test]
fn a_shapes_arrange_menu_offers_its_stacking_order() {
    let (mut app, _) = App::new();
    let id = app.tab.doc.next_id();
    app.tab
        .doc
        .graphics
        .push(reshiki::graphics::Graphic::dragged(
            id,
            reshiki::graphics::GraphicKind::Rectangle,
            reshiki::document::Point::new(0., 0.),
            reshiki::document::Point::new(80., 40.),
            Default::default(),
            reshiki::graphics::BracketSides::Both,
            false,
        ));
    app.tab.selected = vec![id];
    let align = labels(&app, Page::Align);
    assert!(align.contains(&"Bring to front") && align.contains(&"Send to back"));
}

#[test]
fn the_align_menus_offer_the_align_commands_and_no_key_object_entry() {
    let (mut app, _) = App::new();
    // A molecule plus an arrow: two objects, as the align commands expect.
    app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        World::new(100., 100.),
        World::new(160., 100.),
        Default::default(),
        Default::default(),
    ));
    app.tab.selected = app.tab.doc.all_ids();
    // The key object is designated by clicking a selected object, never from
    // a menu entry.
    for page in [Page::AlignObjects, Page::Align] {
        assert!(
            !labels(&app, page)
                .iter()
                .any(|label| label.contains("key object")),
            "{page:?} kept a key-object entry"
        );
    }
    assert!(labels(&app, Page::AlignObjects).contains(&"Align left"));
}

#[test]
fn select_structures_in_cycle_picks_every_part_and_not_the_circle() -> Result<(), String> {
    let (mut app, _) = App::new();
    let mut parts = vec![];
    for (x, y, label) in [
        (0., -200., "Pd(0)L2"),
        (170., 90., "ArPdX"),
        (-230., 90., "ArPdAr"),
    ] {
        let id = app.tab.doc.next_id();
        let style = app.tab.doc.drawing_style.text_style();
        app.tab.doc.annotations.push(reshiki::document::Annotation {
            background: None,
            angle: 0.,
            id,
            position: World::new(x, y),
            text: label.into(),
            format: reshiki::typography::TextFormat {
                style,
                ..Default::default()
            },
        });
        parts.push(id);
    }
    app.tab.selected = parts.clone();
    let before = app.tab.doc.clone();
    run_item(&mut app, Page::Main, "Make catalytic cycle")?;
    assert!(app.tab.cycle_inputs.proposal.is_none());
    assert_eq!(app.tab.history.undo_frames().len(), 1);
    let made = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, made);
    assert!(!labels(&app, Page::Main).contains(&"Tidy cycle"));
    let circle = app.selected_cycle().ok_or("no cycle")?.0;
    // With the cycle selected, a click on its circle or arcs picks only them.
    let whole = app.tab.selected.clone();
    assert_eq!(app.tab.doc.click_selection(&whole, &[circle]), vec![circle]);
    assert_eq!(
        enabled(&app, Page::Main, "Select structures in cycle"),
        Some(true)
    );
    run_item(&mut app, Page::Main, "Select structures in cycle")?;
    let mut selected = app.tab.selected.clone();
    selected.sort_unstable();
    parts.sort_unstable();
    assert_eq!(selected, parts);
    Ok(())
}
