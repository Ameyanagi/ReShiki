use super::*;
use crate::{
    app::{InspectorTab, atom_labels},
    canvas::Edit,
};
use iced::futures::StreamExt;
use reshiki::{
    document::{Document, Point},
    engine::LocalEngine,
    fischer::{self, Compound},
};

fn app(document: Document) -> App {
    let (mut app, _) = App::new();
    app.engine = LocalEngine::in_process();
    app.tab.busy = false;
    app.tab.doc = document;
    app.tab.history = Default::default();
    app.tab.selected.clear();
    app
}

async fn dispatch(app: &mut App, message: Message) {
    let mut tasks = vec![app.update(message)];
    while let Some(task) = tasks.pop() {
        if let Some(mut stream) = iced_runtime::task::into_stream(task) {
            while let Some(action) = stream.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    tasks.push(app.update(message));
                }
            }
        }
    }
}

#[tokio::test]
async fn cleanup_applies_the_style_bond_length_preference() {
    let mut document = Document::default();
    document.drawing_style.set_bond_length(17.);
    let style = document.drawing_style.bond_length_world;
    let a = document.add_atom("C", Point::new(0., 0.));
    let b = document.add_atom("O", Point::new(2. * style, 0.));
    document.add_bond(a, b, 1, "plain");
    let mut app = app(document);

    assert!(!app.appearance.cleanup_style_bond_length);
    dispatch(&mut app, Message::Cleanup(Action::StyleBondLength(true))).await;
    assert!(app.appearance.cleanup_style_bond_length);
    dispatch(&mut app, Message::Cleanup(Action::Begin)).await;
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    let length = doc
        .atom(a)
        .unwrap()
        .position
        .distance(doc.atom(b).unwrap().position);
    assert!((length / style - 1.).abs() < 0.01, "{length} vs {style}");
}

#[tokio::test]
async fn clean_up_reaction_is_one_undo_step_and_then_tidy() {
    use reshiki::arrows::{ArrowStyle, Preset};
    let mut document = Document::default();
    let a = document.add_atom("C", Point::new(0., 20.));
    let b = document.add_atom("O", Point::new(40., 20.));
    document.add_bond(a, b, 1, "plain");
    let arrow = document.next_id();
    document.arrows.push(reshiki::document::Arrow::new(
        arrow,
        Point::new(100., 0.),
        Point::new(140., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    // The implicit hydrogens the editor shows, so the OH label is measured.
    document.atoms[0].label_h = 3;
    document.atoms[1].label_h = 1;
    let original = document.clone();
    let mut app = app(document);
    let shortcut = super::super::shortcuts::label(&Message::Cleanup(Action::Scheme));
    assert!(shortcut.is_some_and(|keys| keys.contains('X')));
    dispatch(&mut app, Message::Cleanup(Action::Scheme)).await;
    assert!(!app.error, "{}", app.status);
    let cleaned = app.tab.doc.clone();
    assert_ne!(cleaned, original);
    dispatch(&mut app, Message::Cleanup(Action::Scheme)).await;
    assert_eq!(app.tab.doc, cleaned);
    assert_eq!(app.status, "The reaction is already tidy");
    dispatch(&mut app, Message::Undo).await;
    assert_eq!(app.tab.doc, original);
}

#[tokio::test]
async fn clean_up_distant_recorded_reaction_keeps_signs_and_undoes_once() {
    let mut document = Document::from_json(include_bytes!(
        "../../../crates/model/src/reaction_cleanup/untidy_ester.rsk"
    ))
    .unwrap();
    let bond = document.drawing_style.bond_length_world;
    document.translate(&[1, 2, 3, 4, 5, 6, 7, 15, 16, 17], -bond * 8., 0.);
    document.translate(&[8, 9, 10, 11, 12, 13, 14, 19, 20, 21], bond * 8., 0.);
    let original = document.clone();
    let mut app = app(document);
    dispatch(&mut app, Message::Cleanup(Action::Scheme)).await;
    assert!(!app.error, "{}", app.status);
    let cleaned = app.tab.doc.clone();
    for id in [16, 20] {
        let sign = |doc: &Document| {
            doc.annotations
                .iter()
                .find(|a| a.id == id)
                .unwrap()
                .position
        };
        assert_ne!(sign(&cleaned), sign(&original), "Sign {id} stayed behind");
    }
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    dispatch(&mut app, Message::Cleanup(Action::Scheme)).await;
    assert_eq!(app.tab.doc, cleaned);
    assert_eq!(app.status, "The reaction is already tidy");
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    dispatch(&mut app, Message::Undo).await;
    assert_eq!(app.tab.doc, original);
    dispatch(&mut app, Message::Redo).await;
    assert_eq!(app.tab.doc, cleaned);
}

async fn placed_fischer_converts_to_three_arm_centers(name: &str, count: usize) -> Document {
    let mut app = app(Document::default());
    let index = app
        .templates
        .library
        .iter()
        .position(|template| template.name == name)
        .unwrap();
    dispatch(&mut app, Message::InsertTemplate(index)).await;
    dispatch(
        &mut app,
        Message::Canvas(Edit::Template(Point::new(180., 120.), None)),
    )
    .await;
    assert!(!app.error, "{name}: {}", app.status);
    app.tab.doc.atom_labels.stereo = true;
    dispatch(&mut app, Message::SelectAll).await;
    // Opening Labels for the selection makes its checkbox set per-object overrides.
    dispatch(&mut app, Message::Inspector(InspectorTab::Labels)).await;
    assert_eq!(app.tab.labels.scope, atom_labels::Scope::Selection);
    dispatch(&mut app, Message::Labels(atom_labels::Action::Stereo(true))).await;
    dispatch(&mut app, Message::Analyze).await;
    assert!(!app.error, "{name}: {}", app.status);
    assert!(app.tab.doc.atom_labels.stereo);
    let centers = fischer::marked_centers(&app.tab.doc);
    assert_eq!(centers.len(), count, "{name}");
    assert!(
        centers
            .iter()
            .all(|id| app.tab.doc.atom(*id).unwrap().cip_label.is_some())
    );
    let identity = app.tab.analysis.as_ref().unwrap().inchikey.clone();
    dispatch(&mut app, Message::Cleanup(Action::ToWedge)).await;
    assert!(!app.error, "{name}: {}", app.status);
    assert_eq!(
        app.tab.analysis.as_ref().unwrap().inchikey,
        identity,
        "{name}"
    );
    for center in centers {
        let atom = app.tab.doc.atom(center).unwrap();
        let vectors: Vec<_> = app
            .tab
            .doc
            .bonds
            .iter()
            .filter_map(|bond| {
                if bond.a == center {
                    Some(bond.b)
                } else if bond.b == center {
                    Some(bond.a)
                } else {
                    None
                }
            })
            .map(|id| {
                let p = app.tab.doc.atom(id).unwrap().position;
                (
                    f64::from(p.x - atom.position.x),
                    f64::from(p.y - atom.position.y),
                )
            })
            .collect();
        assert_eq!(vectors.len(), 3, "{name} centre {center}");
        for (index, &(ax, ay)) in vectors.iter().enumerate() {
            for &(bx, by) in &vectors[index + 1..] {
                let cosine = (ax * bx + ay * by) / (ax.hypot(ay) * bx.hypot(by));
                assert!(
                    cosine >= 165_f64.to_radians().cos(),
                    "{name} centre {center} retains an angle of {} degrees",
                    cosine.clamp(-1., 1.).acos().to_degrees()
                );
            }
        }
    }
    app.tab.doc
}

#[tokio::test]
async fn placed_alanine_fischer_converts_to_three_arm_centers() {
    let doc = placed_fischer_converts_to_three_arm_centers("L-alanine · Fischer", 1).await;
    let methyl = doc.abbreviations.iter().find(|g| g.label == "CH3").unwrap();
    let carbon = doc.atom(methyl.anchor).unwrap();
    let bond = doc
        .bonds
        .iter()
        .find(|b| b.a == carbon.id || b.b == carbon.id)
        .unwrap();
    let center = doc
        .atom(if bond.a == carbon.id { bond.b } else { bond.a })
        .unwrap();
    assert!(center.position.x > carbon.position.x);
    assert_eq!(methyl.text(&doc), "H3C");
    let runs = reshiki::scene::primitives(&doc);
    let hydrogen = runs
        .iter()
        .filter_map(|run| match run {
            reshiki::scene::Primitive::Text { position, text, .. } if text == "H" => Some(position),
            _ => None,
        })
        .min_by(|a, b| {
            a.distance(carbon.position)
                .total_cmp(&b.distance(carbon.position))
        })
        .unwrap();
    assert!(hydrogen.x < carbon.position.x);
    let labels: Vec<_> = doc
        .atoms
        .iter()
        .filter_map(|atom| {
            reshiki::scene::atom_label_bounds(atom, &doc).map(|bounds| (atom.id, bounds))
        })
        .collect();
    for (index, &(id, (lo, hi))) in labels.iter().enumerate() {
        for &(other, (a, b)) in &labels[index + 1..] {
            let dx = (lo.x - b.x).max(a.x - hi.x).max(0.);
            let dy = (lo.y - b.y).max(a.y - hi.y).max(0.);
            assert!(dx.hypot(dy) >= 2., "labels {id} and {other} nearly touch");
        }
    }
}

#[tokio::test]
async fn placed_glucose_fischer_converts_to_three_arm_centers() {
    placed_fischer_converts_to_three_arm_centers("aldehydo-D-glucose · Fischer", 4).await;
}

async fn convert(app: &mut App, action: Action) {
    let task = app.update(Message::Cleanup(action));
    let mut stream = iced_runtime::task::into_stream(task).expect("conversion task");
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
            if !app.tab.busy {
                break;
            }
        }
    }
    assert!(!app.tab.busy);
}

#[tokio::test]
async fn fischer_wedge_command_and_reverse_each_commit_one_undo_step() {
    for compound in [Compound::LAlanine, Compound::DGlucose] {
        let mut app = app(fischer::document(compound, 42.).unwrap());
        let original = app.tab.doc.clone();
        // Empty selection targets Fischer objects throughout the drawing.
        convert(&mut app, Action::ToWedge).await;
        assert!(!app.error, "{}", app.status);
        assert!(app.tab.doc.bonds.iter().all(|bond| !bond.projection));
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .any(|bond| { matches!(bond.display.as_str(), "wedge" | "hash") })
        );
        assert_eq!(app.tab.history.undo_frames().count(), 1);
        let wedge = app.tab.doc.clone();
        let identity = app.tab.analysis.as_ref().unwrap().inchikey.clone();
        app.step_history(false);
        assert_eq!(app.tab.doc, original);
        assert!(!app.tab.history.can_undo());
        app.step_history(true);
        assert_eq!(app.tab.doc, wedge);

        app.tab.selected = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
        convert(&mut app, Action::ToFischer).await;
        assert!(!app.error, "{}", app.status);
        assert!(!fischer::recognize(&app.tab.doc).crosses.is_empty());
        assert_eq!(app.tab.analysis.as_ref().unwrap().inchikey, identity);
        assert_eq!(app.tab.history.undo_frames().count(), 2);
        app.step_history(false);
        assert_eq!(app.tab.doc, wedge);
    }
}

#[tokio::test]
async fn fischer_conversion_rejections_preserve_drawing_and_history() {
    let document = reshiki::haworth::sugar_document(
        reshiki::haworth::Sugar::Glucose,
        reshiki::haworth::Anomer::Alpha,
        42.,
    )
    .unwrap();
    let mut app = app(document.clone());
    app.tab.selected = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    convert(&mut app, Action::ToFischer).await;
    assert!(app.error);
    assert_eq!(app.tab.doc, document);
    assert!(!app.tab.history.can_undo());
}
fn lutetium_phosphine() -> (App, u64, u64, u64) {
    let mut doc = Document::default();
    let lu = doc.add_atom("Lu", Point::new(42., 0.));
    let p = doc.add_atom("P", Point::default());
    for (x, y) in [(-41., 0.), (-22., -32.), (-21., 39.)] {
        let carbon = doc.add_atom("C", Point::new(x, y));
        doc.add_bond(p, carbon, 1, "plain");
    }
    let o = doc.add_atom("O", Point::new(81., 2.));
    doc.add_bond(lu, o, 1, "plain");
    let c = doc.add_atom("C", Point::new(107., 35.));
    doc.add_bond(o, c, 1, "plain");
    doc.add_bond(lu, p, 1, "plain");
    reshiki::atom_labels::refresh::refresh_edited(&Default::default(), &mut doc);
    (app(doc), lu, p, o)
}

#[tokio::test]
async fn solid_dative_checkbox_and_cleanup_leave_the_alkoxide_covalent() {
    use reshiki::bonds::{BondPreset, DATIVE};
    let (mut app, lu, p, o) = lutetium_phosphine();
    assert_eq!(app.tab.doc.atom(p).unwrap().label_h, 1);
    let _ = app.update(Message::Canvas(Edit::SelectBond(
        lu,
        p,
        Point::new(21., 0.),
    )));
    let before = app.tab.doc.clone();
    let _ = app.update(Message::SetBondDative(true));
    let check = |doc: &Document| {
        let contact = doc.bond_between(p, lu).unwrap().1;
        assert_eq!((contact.a, contact.b, contact.order), (p, lu, DATIVE));
        assert_eq!(BondPreset::of(contact), Some(BondPreset::SolidDative));
        assert_eq!(doc.bond_between(o, lu).unwrap().1.order, 1);
        for id in [p, lu, o] {
            assert_eq!(doc.atom(id).unwrap().label_h, 0);
        }
    };
    check(&app.tab.doc);
    let coordinated = app.tab.doc.clone();
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, coordinated);
    let _ = app.update(Message::Canvas(Edit::Select(vec![])));
    dispatch(&mut app, Message::Cleanup(Action::Begin)).await;
    assert!(!app.error, "{}", app.status);
    check(&app.tab.doc);
    let reopened = Document::from_native_file(&app.tab.doc.file_json().unwrap()).unwrap();
    check(&reopened);
    let _ = app.update(Message::Canvas(Edit::Select(vec![p, lu])));
    let _ = app.update(Message::SetBondDative(false));
    assert_eq!(app.tab.doc.bond_between(lu, p).unwrap().1.order, 1);
    assert_eq!(app.tab.doc.atom(p).unwrap().label_h, 1);
}

#[test]
fn solid_dative_tool_and_context_menu_start_at_phosphorus_even_from_the_metal() {
    use crate::canvas::Tool;
    use reshiki::bonds::BondPreset;
    for route in ["palette", "click", "drag"] {
        let (mut app, lu, p, _) = lutetium_phosphine();
        let before = app.tab.doc.clone();
        app.tool = Tool::StyledBond(BondPreset::SolidDative);
        let midpoint = Point::new(21., 0.);
        match route {
            "palette" => {
                let _ = app.update(Message::Canvas(Edit::SelectBond(lu, p, midpoint)));
                let _ = app.update(Message::ApplyBondPreset(BondPreset::SolidDative));
            }
            "click" => app.edit(Edit::Click(midpoint)),
            _ => app.edit(Edit::Bond(
                Point::new(42., 0.),
                Point::default(),
                Some(lu),
                Some(p),
            )),
        };
        let edge = app.tab.doc.bond_between(lu, p).unwrap().1;
        assert_eq!(
            BondPreset::of(edge),
            Some(BondPreset::SolidDative),
            "{route}"
        );
        assert_eq!((edge.a, edge.b), (p, lu), "{route}");
        assert_eq!(app.tab.doc.atom(p).unwrap().label_h, 0, "{route}");
        let after = app.tab.doc.clone();
        app.edit(Edit::Click(midpoint));
        assert_eq!(app.tab.doc, after, "{route}");
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before, "{route}");
    }
}

#[tokio::test]
#[ignore = "Opt-in renderer check for the bond checkbox"]
async fn solid_dative_toggle_is_visible_and_operates_on_the_picked_contact() {
    use crate::app::drawing_polish_qa::Ui;
    for (w, h) in [(1184., 720.), (1360., 840.)] {
        let size = iced::Size::new(w, h);
        let mut ui = Ui::new(size, false).await;
        let (mut app, lu, p, o) = lutetium_phosphine();
        let _ = app.update(Message::WindowSize(size));
        app.inspector_open = true;
        let _ = app.update(Message::Canvas(Edit::SelectBond(
            lu,
            p,
            Point::new(21., 0.),
        )));
        let id = "properties-bond-dative";
        for value in [false, true] {
            let snapshot = ui.semantics(&app);
            let node = snapshot
                .nodes
                .iter()
                .find(|n| n.id == id)
                .expect("Dative checkbox");
            assert!(node.enabled && node.visible_bounds.is_some(), "{w}");
            ui.activate(&mut app, id);
            assert_eq!(
                app.tab.doc.bond_between(p, lu).unwrap().1.is_dative(),
                !value
            );
            assert_eq!(app.tab.doc.bond_between(o, lu).unwrap().1.order, 1);
        }
    }
}

#[tokio::test]
async fn layout_choice_redraws_nothing_and_reaches_later_clean_ups() {
    use reshiki::cleanup::{Layout, Orientation, Scope};
    let mut document = Document::default();
    let a = document.add_atom("C", Point::new(0., 0.));
    let b = document.add_atom("O", Point::new(30., 25.));
    document.add_bond(a, b, 1, "plain");
    let mut app = app(document);
    assert_eq!(app.cleanup_options.layout, Layout::Automatic, "the default");
    app.cleanup_options.set_orientation(Orientation::Iupac);
    app.cleanup_options.scope = Scope::SelectedAtoms;
    app.appearance.cleanup_style_bond_length = true;
    let drawing = app.tab.doc.clone();

    for layout in [Layout::Native, Layout::CoordGen, Layout::Automatic] {
        let _ = app.update(Message::Cleanup(Action::Layout(layout)));
        assert_eq!(app.cleanup_options.layout, layout);
        assert!(!app.tab.busy, "Choosing {layout:?} does not run Clean up");
        assert_eq!(app.tab.doc, drawing);
        assert!(!app.tab.history.can_undo());
        // Orientation, scope and bond length stay as they were.
        assert_eq!(app.cleanup_options.orientation(), Orientation::Iupac);
        assert_eq!(app.cleanup_options.scope, Scope::SelectedAtoms);
        assert!(app.appearance.cleanup_style_bond_length);

        // Clean up, which Shift+Cmd/Ctrl+K also sends, takes the chosen layout.
        let _ = app.update(Message::Cleanup(Action::Begin));
        let Some(Job::Clean(job)) = app.tab.engine_job.as_ref().map(|job| job.kind()) else {
            panic!("Clean up started no cleanup job");
        };
        assert_eq!(job.options.layout, layout);
        assert_eq!(job.options.orientation(), Orientation::Iupac);
        assert!(job.options.style_bond_length);
        app.tab.engine_job = None;
        app.tab.busy = false;
    }
}

#[test]
fn forced_layout_status_names_the_selection_and_keeps_undo_and_warnings() {
    use reshiki::cleanup::Layout;
    let mut document = Document::default();
    let a = document.add_atom("C", Point::new(0., 0.));
    let b = document.add_atom("O", Point::new(30., 25.));
    document.add_bond(a, b, 1, "plain");
    let undo = super::super::shortcuts::keys(iced::keyboard::Modifiers::COMMAND, "Z");
    for (layout, cue) in [
        (Layout::Automatic, ""),
        (Layout::Native, " · Native selected"),
        (Layout::CoordGen, " · CoordGen selected"),
    ] {
        let mut app = app(document.clone());
        let _ = app.update(Message::Cleanup(Action::Layout(layout)));
        let _ = app.update(Message::Cleanup(Action::Begin));
        let key = app.tab.engine_job.as_ref().expect("cleanup job").key();
        let mut cleaned = app.tab.doc.clone();
        cleaned.atom_mut(b).unwrap().position.x += 10.;
        let warning = "Pinned atoms kept the Native layout";
        let _ = app.update(Message::EngineFinished {
            key,
            result: Box::new(Ok(reshiki::engine::Response {
                document: Some(cleaned.clone()),
                analysis: None,
                output: None,
                engine_version: "test".into(),
                warnings: vec![warning.into()],
            })),
        });
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc, cleaned);
        assert_eq!(
            app.status,
            format!("Cleaned up{cue} · {undo} undoes · {warning}"),
            "{layout:?}"
        );
    }
}
