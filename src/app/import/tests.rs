use super::*;
use crate::app::{InspectorTab, Job};
use crate::canvas::Edit;

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}
fn ready() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app
}

fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(3, 2)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[tokio::test]
async fn png_drop_restores_editable_drawing_with_native_paste_colors() -> Result<(), String> {
    use reshiki::palette::{Color, Hue, Row};
    let mut drawing = Document {
        canvas_theme: CanvasTheme::Dark,
        ..Default::default()
    };
    let carbon = drawing.add_atom("C", Point::default());
    let oxygen = drawing.add_atom("O", Point::new(42., 0.));
    drawing.add_bond(carbon, oxygen, 1, "plain");
    drawing.bonds[0].color = Color::Palette(Hue::Teal, Row::Strong);
    let drawing = drawing.current();
    let contents = reshiki::payload::embed("png", png(), &reshiki::payload::encode(&drawing)?)?;
    let files = vec![Picked {
        path: "editable.PNG".into(),
        contents,
    }];
    let mut app = ready();
    app.tab.doc.canvas_theme = CanvasTheme::Light;
    let before = app.tab.doc.clone();
    let ticket = app.import_ticket();
    let _ = app.update(Message::Imports(Action::Read(ticket, Ok(files.clone()))));
    assert!(app.tab.busy && !app.error);
    let batch = load(
        LocalEngine::in_process(),
        files,
        (&app.tab.doc.drawing_style).into(),
        app.tab.doc.canvas_theme,
    )
    .await?;
    assert_eq!(
        batch.drawings,
        vec![reshiki::canvas_theme::for_native_paste(
            drawing,
            CanvasTheme::Light
        )]
    );
    let _ = app.update(Message::Imports(Action::Loaded(
        ticket,
        Box::new(Ok(batch)),
    )));
    assert!(!app.tab.busy && !app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atoms.len(), 2);
    assert!(app.tab.doc.graphics.is_empty());
    assert_eq!(
        app.tab.doc.bonds[0].color,
        Color::Palette(Hue::Teal, Row::Strong)
    );
    assert!(
        app.tab
            .doc
            .atoms
            .iter()
            .all(|atom| !atom.display.color_override)
    );
    assert!(
        app.status
            .contains("Restored the editable drawing from editable.PNG")
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    Ok(())
}

#[tokio::test]
async fn png_drop_without_readable_payload_inserts_a_picture() -> Result<(), String> {
    let ordinary = png();
    let invalid = reshiki::payload::embed("png", ordinary.clone(), b"invalid payload")?;
    for (contents, warning) in [(ordinary, false), (invalid, true)] {
        let batch = load(
            LocalEngine::in_process(),
            vec![Picked {
                path: "picture.png".into(),
                contents,
            }],
            Default::default(),
            Default::default(),
        )
        .await?;
        assert_eq!(batch.drawings[0].graphics.len(), 1);
        assert!(batch.drawings[0].atoms.is_empty());
        assert_eq!(batch.warnings.is_empty(), !warning);
        let mut app = ready();
        app.insert_batch(batch);
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.graphics.len(), 1);
        assert_eq!(
            app.status
                .contains("Inserted as a picture: its editable drawing could not be read ("),
            warning
        );
    }
    Ok(())
}

#[tokio::test]
async fn vector_drop_restores_the_drawing_and_inserts_it() -> Result<(), String> {
    let mut drawing = Document {
        canvas_theme: CanvasTheme::Dark,
        ..Default::default()
    };
    drawing.add_atom("O", Point::default());
    let drawing = drawing.current();
    let envelope = reshiki::payload::encode(&drawing)?;
    for format in ["svg", "pdf"] {
        let contents = reshiki::export::clipboard_figure_with_drawing(
            &drawing,
            format,
            reshiki::export::Background::Transparent,
            reshiki::style::DEFAULT.png_dpi,
            Some(&envelope),
        )?
        .bytes;
        let mut app = ready();
        let before = app.tab.doc.clone();
        let ticket = app.import_ticket();
        let files = vec![Picked {
            path: format!("editable.{format}").into(),
            contents,
        }];
        let _ = app.update(Message::Imports(Action::Read(ticket, Ok(files.clone()))));
        assert!(app.tab.busy && !app.error);
        let batch = load(
            LocalEngine::in_process(),
            files,
            Default::default(),
            CanvasTheme::Light,
        )
        .await?;
        assert_eq!(
            batch.drawings,
            [reshiki::canvas_theme::for_native_paste(
                drawing.clone(),
                CanvasTheme::Light
            )]
        );
        let _ = app.update(Message::Imports(Action::Loaded(
            ticket,
            Box::new(Ok(batch)),
        )));
        assert!(!app.error && !app.tab.busy, "{}", app.status);
        assert_eq!(app.tab.doc.atoms.len(), 1);
        assert!(app.tab.doc.graphics.is_empty());
        assert!(app.status.contains(&format!(
            "Restored the editable drawing from editable.{format}"
        )));
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
    }
    Ok(())
}

#[tokio::test]
async fn vector_drop_requires_a_readable_drawing() -> Result<(), String> {
    for format in ["svg", "pdf"] {
        for envelope in [None, Some(b"invalid payload".as_slice())] {
            let contents = reshiki::export::clipboard_figure_with_drawing(
                &Document::default(),
                format,
                reshiki::export::Background::Transparent,
                reshiki::style::DEFAULT.png_dpi,
                envelope,
            )?
            .bytes;
            let reason = reshiki::payload::read(&contents).map(Result::unwrap_err);
            let error = read(
                &LocalEngine::in_process(),
                Picked {
                    path: format!("picture.{format}").into(),
                    contents,
                },
                Default::default(),
                Default::default(),
            )
            .await
            .unwrap_err();
            let format = format.to_ascii_uppercase();
            assert_eq!(
                error,
                match reason {
                    Some(reason) => format!(
                        "This {format} carries a ReShiki drawing that could not be read: {reason}"
                    ),
                    None => format!("This {format} has no ReShiki drawing to import"),
                }
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn structure_file_insert_uses_the_documents_depiction_options() -> Result<(), String> {
    let file = Picked {
        path: PathBuf::from("chiral.smi"),
        contents: b"CC[C@](C)(Br)Cl".to_vec(),
    };
    let batch = load(
        LocalEngine::in_process(),
        vec![file],
        DrawingOptions {
            two_wedge_stereocentres: true,
            ..Default::default()
        },
        Default::default(),
    )
    .await?;
    assert_eq!(batch.drawings.len(), 1);
    assert_eq!(
        batch.drawings[0]
            .bonds
            .iter()
            .filter(|bond| matches!(bond.display.as_str(), "wedge" | "hash"))
            .count(),
        2
    );
    Ok(())
}

#[test]
fn reopening_structure_or_switching_from_name_selects_the_retained_draft() {
    const CAFFEINE: &str = "Cn1cnc2c1c(=O)n(C)c(=O)n2C";
    for from_name in [false, true] {
        let mut app = ready();
        app.imports.set_text(CAFFEINE);
        if from_name {
            let _ = app.update(Message::Imports(Action::InputKind(InputKind::Name)));
            let _ = app.update(Message::Imports(Action::InputKind(InputKind::Structure)));
        } else {
            let _ = app.update(Message::Inspector(InspectorTab::Import));
        }
        assert_eq!(app.imports.input.selection().as_deref(), Some(CAFFEINE));
        let _ = app.update(Message::Imports(Action::Edit(text_editor::Action::Edit(
            text_editor::Edit::Paste("CCO".to_owned().into()),
        ))));
        assert_eq!(app.imports.input.text(), "CCO");
        assert_eq!(app.imports.format, Some("smiles"));
    }
}

#[test]
fn clearing_structure_input_resets_detection_without_editing_the_drawing() {
    let mut app = ready();
    app.imports.set_text("InChI=1S/CH4/h1H4");
    let before = app.tab.doc.clone();
    let revision = app.tab.revision;
    let frames = app.tab.history.frames();
    let task = app.update(Message::Imports(Action::Clear));
    assert!(task.units() > 0, "Clear returns focus to the Structure box");
    assert!(app.imports.input.text().is_empty());
    assert!(app.imports.is_blank());
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(app.tab.history.frames(), frames);
}

#[test]
fn stereochemistry_limit_retains_structure_input_and_drawing_for_retry() {
    const MESSAGE: &str = "This structure has too much stereochemistry to process · Try a shorter chain or a fragment";
    let input = format!("{}O", "N[C@@H](C)C(=O)".repeat(400));
    for kind in [Job::Insert, Job::Import] {
        let mut app = ready();
        let before = app.tab.doc.clone();
        let atom = app.tab.doc.add_atom("O", Point::default());
        app.changed(before);
        app.tab.selected = vec![atom];
        app.imports.set_text(&input);
        let drawing = app.tab.doc.clone();
        let revision = app.tab.revision;
        let frames = app.tab.history.frames();
        app.tab.busy = true;
        let error = reshiki::chemistry::smiles::Error::Stereo(MESSAGE.into()).to_string();
        let _ = app.update(Message::EngineDone {
            revision,
            kind,
            result: Box::new(Err(error)),
        });
        assert!(app.error && !app.tab.busy);
        assert_eq!(app.status, MESSAGE);
        assert_eq!(app.imports.input.text(), input);
        assert_eq!(app.imports.format, Some("smiles"));
        assert_eq!(app.tab.doc, drawing);
        assert_eq!(app.tab.selected, vec![atom]);
        assert_eq!(app.tab.revision, revision);
        assert_eq!(app.tab.history.frames(), frames);
    }
}

#[test]
fn background_file_insertion_keeps_its_status_guards_and_undo() {
    use crate::app::tabs::{Action as Tabs, tests::Front};
    for stale in [false, true] {
        let mut app = ready();
        let id = app.tab.id;
        let ticket = Ticket {
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
        };
        app.tab.busy = true;
        if stale {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("N", Point::default());
            app.changed(before);
        }
        let before = app.tab.doc.clone();
        let front = Front::new(&mut app);
        let mut drawing = Document::default();
        drawing.add_atom("O", Point::default());
        let batch = Batch {
            label: "caffeine.mol".into(),
            drawings: vec![drawing],
            warnings: vec![],
        };
        let _ = app.update(Message::Tab(
            id,
            Box::new(Message::Imports(Action::Loaded(
                ticket,
                Box::new(Ok(batch)),
            ))),
        ));
        front.assert_unchanged(&app);
        assert!(!app.tabs.background[0].busy);
        let _ = app.update(Message::Tabs(Tabs::Select(id)));
        if stale {
            assert_eq!(app.tab.doc, before);
            assert!(app.status.contains("changed"));
        } else {
            assert!(app.status.starts_with("Inserted caffeine.mol"));
            assert_eq!(app.tab.doc.atoms.len(), before.atoms.len() + 1);
            let _ = app.update(Message::Undo);
            assert_eq!(app.tab.doc, before);
            assert!(!app.tab.history.can_undo());
        }
    }
}

#[test]
fn files_route_by_extension_and_label_the_drop() {
    let insert = paths(&[
        "caffeine.MOL",
        "b.rxn",
        "c.cdxml",
        "d.cdx",
        "e.smi",
        "f.smiles",
    ]);
    assert_eq!(plan(&insert), Plan::Insert(insert.clone()));
    assert_eq!(plan(&insert).label(), "Drop to insert · 6 files");
    let one = paths(&["caffeine.mol"]);
    assert_eq!(plan(&one).label(), "Drop to insert · caffeine.mol");
    let crystals = paths(&[
        "nacl.cif", "1abc.PDB", "POSCAR", "CONTCAR", "si.vasp", "w.xyz", "s.extxyz",
    ]);
    assert_eq!(plan(&crystals), Plan::Insert(crystals.clone()));
    let formats: Vec<_> = crystals.iter().map(|p| kind(p)).collect();
    assert_eq!(
        formats,
        ["cif", "pdb", "poscar", "poscar", "poscar", "xyz", "xyz"].map(Kind::Structure)
    );
    let pictures = paths(&["a.png", "b.JPG", "c.jpeg", "d.tif", "e.tiff", "f.webp"]);
    assert_eq!(plan(&pictures), Plan::Insert(pictures.clone()));
    let drawings = paths(&["a.SVG", "b.pdf", "c.png", "d.mol"]);
    assert_eq!(plan(&drawings), Plan::Insert(drawings.clone()));
    assert_eq!(kind(&drawings[0]), Kind::Drawing);
    assert_eq!(kind(&drawings[1]), Kind::Drawing);
    let metafile = paths(&["spectrum.EMF"]);
    if cfg!(windows) {
        assert_eq!(plan(&metafile), Plan::Insert(metafile.clone()));
    } else {
        assert_eq!(plan(&metafile).label(), "Can't import .emf");
    }
    for native in ["x.rsk", "x.reshiki", "x.moruno"] {
        let path = paths(&[native]);
        assert_eq!(plan(&path), Plan::Open(path.clone()));
    }
    assert_eq!(plan(&paths(&["x.rsk"])).label(), "Drop to open · x.rsk");
    assert_eq!(
        plan(&paths(&["a.rsk", "b.rsk"])).label(),
        "Drop to open · 2 files"
    );
    for (names, reason) in [
        (&["notes.docx"][..], "Can't import .docx"),
        (&["a.mol", "notes.docx"][..], "Can't import .docx"),
        (&["README"][..], "Can't import this file"),
        (
            &["a.rsk", "b.mol"][..],
            "Drop drawings apart from structures and pictures",
        ),
    ] {
        assert_eq!(plan(&paths(names)).label(), reason);
    }
}

#[test]
fn typed_text_reports_its_detected_format() {
    let mut app = ready();
    assert!(app.imports.is_blank());
    let paste = |text: &str| {
        Message::Imports(Action::Edit(text_editor::Action::Edit(
            text_editor::Edit::Paste(text.to_owned().into()),
        )))
    };
    let _ = app.update(paste("InChI=1S/CH4/h1H4"));
    assert_eq!(app.imports.format.map(format_name), Some("InChI"));
    let _ = app.update(Message::Imports(Action::Edit(
        text_editor::Action::SelectAll,
    )));
    let _ = app.update(paste("  "));
    assert!(app.imports.is_blank());
    app.imports.set_text("CCO>>CC=O");
    assert_eq!(app.imports.format.map(format_name), Some("Reaction SMILES"));
}

#[test]
fn structure_files_reject_invalid_text_and_preserve_binary_cdx() {
    for format in ["mol", "rxn", "cdxml", "smiles"] {
        assert!(
            contents(format, vec![b'C', 0xff])
                .unwrap_err()
                .contains("UTF-8")
        );
        assert_eq!(
            contents(format, "Label α".as_bytes().to_vec()).unwrap(),
            "Label α"
        );
    }
    assert_eq!(contents("cdx", vec![0xff, 0x00]).unwrap(), "/wA=");
}

#[test]
fn mixed_empty_batch_is_rejected_without_inserting_any_files() {
    let mut app = ready();
    app.tab.doc.add_atom("N", Point::new(-80., 0.));
    let before = app.tab.doc.clone();
    let mut visible = Document::default();
    visible.add_atom("O", Point::default());
    for drawings in [
        vec![visible.clone(), Document::default()],
        vec![Document::default(), visible],
    ] {
        app.insert_batch(Batch {
            label: "2 files".into(),
            drawings,
            warnings: vec![],
        });
        assert!(app.error && app.status.contains("contains no drawing"));
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn inserting_a_stored_drawing_preserves_both_source_and_destination_layouts() {
    let source = Document::from_json(include_bytes!(
        "../../../tests/fixtures/passive-drawing-geometry/unsettled-native.rsk"
    ))
    .unwrap();
    let mut app = ready();
    app.tab.doc = source.clone();
    app.viewport = iced::Size::new(1040., 680.);
    let before = app.tab.doc.clone();
    app.insert_batch(Batch {
        label: "authored drawing".into(),
        drawings: vec![source.clone()],
        warnings: vec![],
    });
    assert!(!app.error, "{}", app.status);
    assert_eq!(&app.tab.doc.arrows[..before.arrows.len()], &before.arrows);
    assert_eq!(
        &app.tab.doc.annotations[..before.annotations.len()],
        &before.annotations
    );
    let inserted = reshiki::editing::selection(&app.tab.doc, &app.tab.selected);
    assert_eq!(inserted.atoms.len(), source.atoms.len());
    assert_eq!(inserted.arrows.len(), source.arrows.len());
    assert_eq!(inserted.annotations.len(), source.annotations.len());
    let offset = inserted.atoms[0]
        .position
        .offset(-source.atoms[0].position.x, -source.atoms[0].position.y);
    let arrow_points = |arrow: &reshiki::document::Arrow| {
        let mut points = vec![arrow.start, arrow.end];
        points.extend(arrow.control);
        if let Some(controls) = arrow.cubic {
            points.extend(controls);
        }
        for node in &arrow.nodes {
            points.push(node.point);
            points.extend(node.controls);
        }
        points
    };
    for (actual, authored) in inserted.arrows.iter().zip(&source.arrows) {
        let actual = arrow_points(actual);
        let authored = arrow_points(authored);
        assert_eq!(actual.len(), authored.len());
        for (actual, authored) in actual.iter().zip(authored) {
            assert!(actual.distance(authored.offset(offset.x, offset.y)) < 0.001);
        }
    }
    for (actual, authored) in inserted.annotations.iter().zip(&source.annotations) {
        assert_eq!(actual.text, authored.text);
        assert_eq!(actual.format, authored.format);
        assert!(
            actual
                .position
                .distance(authored.position.offset(offset.x, offset.y))
                < 0.001
        );
    }
    assert_eq!(inserted.molecule_names.len(), source.molecule_names.len());
    assert_eq!(
        inserted.property_captions.len(),
        source.property_captions.len()
    );
    assert_eq!(inserted.arrow_labels.len(), source.arrow_labels.len());
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn stale_import_does_not_release_a_new_documents_operation() {
    let mut app = ready();
    let ticket = Ticket {
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
    };
    assert!(
        app.update(Message::Imports(Action::Files(paths(&["old.mol"]))))
            .units()
            > 0
    );
    app.reset_tab();
    assert_ne!(app.tab.file_epoch, ticket.epoch);
    assert!(app.update(Message::Analyze).units() > 0);
    assert!(app.tab.busy);
    let status = app.status.clone();
    let _ = app.update(Message::Imports(Action::Loaded(
        ticket,
        Box::new(Err("Old error".into())),
    )));
    assert!(app.tab.busy && !app.error);
    assert_eq!(app.status, status);
    assert!(app.tab.doc.all_ids().is_empty());
    assert_eq!(app.update(Message::Analyze).units(), 0);
}

#[test]
fn the_import_tab_focuses_its_box_and_its_menu_closes_like_other_menus() {
    use iced::keyboard::{Key, Modifiers};
    let mut app = ready();
    app.inspector_open = false;
    app.help_open = true;
    let command = Key::Character("i".into());
    let Some(show) = super::super::shortcuts::key_message(&command, &command, Modifiers::COMMAND)
    else {
        panic!("Cmd/Ctrl+I opens Import");
    };
    assert!(matches!(show, Message::Inspector(InspectorTab::Import)));
    assert!(app.update(show).units() > 0, "The text box takes focus");
    assert!(app.inspector_open && !app.help_open);
    assert_eq!(app.inspector_tab, InspectorTab::Import);
    let tool = app.tool;
    let _ = app.update(Message::Imports(Action::Menu(true)));
    let _ = app.update(Message::Escape);
    assert!(!app.imports.menu);
    assert_eq!(app.tool, tool, "Escape only closes the menu");
    let _ = app.update(Message::Imports(Action::Menu(true)));
    let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::default()))));
    assert!(app.imports.menu, "Passive events keep it open");
    let _ = app.update(Message::Imports(Action::Edit(
        text_editor::Action::SelectAll,
    )));
    assert!(!app.imports.menu);
}

#[test]
fn hovered_files_drop_together_and_unsupported_files_change_nothing() {
    let mut app = ready();
    for name in ["a.mol", "b.png", "a.mol"] {
        let _ = app.update(Message::Imports(Action::Hovered(name.into())));
    }
    assert_eq!(app.imports.hovered, paths(&["a.mol", "b.png"]));
    let _ = app.update(Message::Imports(Action::Dropped("a.mol".into())));
    assert!(!app.tab.busy, "Waits for the second file");
    assert_eq!(app.imports.hovered.len(), 2);
    assert!(
        app.update(Message::Imports(Action::Dropped("b.png".into())))
            .units()
            > 0
    );
    assert!(app.tab.busy && app.imports.hovered.is_empty() && app.imports.dropped.is_empty());
    assert_eq!(app.status, "Importing…");

    let mut app = ready();
    app.tab.doc.add_atom("C", Point::default());
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Imports(Action::Hovered("notes.docx".into())));
    let _ = app.update(Message::Imports(Action::Left));
    assert!(app.imports.hovered.is_empty());
    let _ = app.update(Message::Imports(Action::Hovered("notes.docx".into())));
    let _ = app.update(Message::Imports(Action::Dropped("notes.docx".into())));
    assert_eq!(app.tab.doc, before);
    assert!(app.error && !app.tab.busy);
    assert_eq!(app.status, "Can't import .docx");
}

#[tokio::test]
async fn dropped_drawings_open_in_tabs_without_a_save_dialog() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = ready();
    app.tab.doc.add_atom("O", Point::default());
    let mut dropped = vec![];
    for (name, element) in [("first.rsk", "N"), ("second.rsk", "S")] {
        let mut doc = Document::default();
        doc.add_atom(element, Point::default());
        let path = folder.path().join(name);
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        dropped.push(path);
    }
    let task = app.update(Message::Imports(Action::Files(dropped.clone())));
    assert!(task.units() > 0 && app.pending.is_none());
    for path in &dropped {
        let opened = super::super::files::read(path.clone()).await;
        let _ = app.update(Message::FilePrepared(opened));
    }
    let paths: Vec<_> = app.strip().map(|tab| tab.path.clone()).collect();
    assert_eq!(
        paths,
        [None, Some(dropped[0].clone()), Some(dropped[1].clone())]
    );
    assert_eq!(app.tab.doc.atoms[0].element, "S");
}

#[tokio::test]
async fn files_insert_side_by_side_at_the_pointer_as_one_undo_step() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let png = folder.path().join("blot.png");
    image::save_buffer(&png, &[0; 4 * 30 * 20], 30, 20, image::ColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let files = vec![
        fixtures.join("ethanol.mol"),
        fixtures.join("native-ethyl-clipboard.cdx"),
        png,
    ];
    let files = super::super::files::read_paths(files, limit).await?;
    let batch = load(
        LocalEngine::default(),
        files,
        Default::default(),
        Default::default(),
    )
    .await?;
    assert_eq!(batch.label, "3 files");
    assert_eq!(batch.drawings.len(), 3);
    assert_eq!(batch.drawings[0].atoms.len(), 3);
    assert!(!batch.drawings[1].atoms.is_empty(), "Binary CDX");
    assert_eq!(batch.drawings[2].graphics.len(), 1);

    let mut app = ready();
    app.viewport = iced::Size::new(900., 600.);
    app.tab.doc.add_atom("N", Point::new(-300., 0.));
    let at = Point::new(40., 25.);
    let _ = app.update(Message::Canvas(Edit::Hover(Some(at))));
    let before = app.tab.doc.clone();
    let ticket = Ticket {
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
    };
    app.tab.busy = true;
    let loaded = |ticket, batch: &Batch| {
        Message::Imports(Action::Loaded(ticket, Box::new(Ok(batch.clone()))))
    };
    let _ = app.update(loaded(ticket, &batch));
    assert!(!app.tab.busy && !app.error, "{}", app.status);
    let after = app.tab.doc.clone();
    assert!(before.atoms.iter().all(|a| after.atom(a.id) == Some(a)));
    assert_eq!(after.graphics.len(), 1);
    let (lo, hi) = reshiki::scene::selection_bounds(&after, &app.tab.selected).ok_or("bounds")?;
    assert!(((lo.x + hi.x) / 2. - at.x).abs() < 1. && ((lo.y + hi.y) / 2. - at.y).abs() < 1.);
    // Left to right in file order.
    let x = |ids: &[u64]| reshiki::scene::selection_bounds(&after, ids).map(|(lo, _)| lo.x);
    let mol: Vec<_> = app.tab.selected.iter().copied().take(3).collect();
    let picture = [after.graphics[0].id];
    assert!(x(&mol) < x(&picture));
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, after);

    // A newer drawing or file wins over a late result.
    for new_file in [false, true] {
        let ticket = Ticket {
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
        };
        if new_file {
            app.tab.file_epoch += 1;
        } else {
            app.tab.revision += 1;
        }
        let _ = app.update(loaded(ticket, &batch));
        assert_eq!(app.tab.doc, after);
    }
    // A pointer that left the canvas, as it does to reach Finder or the
    // Import tab, leaves files at the view center.
    let mut app = ready();
    let _ = app.update(Message::Canvas(Edit::Hover(Some(at))));
    assert_eq!(app.drop_point(0., 0.), at);
    let _ = app.update(Message::Canvas(Edit::Hover(None)));
    assert_eq!(app.drop_point(0., 0.), app.tab.camera.center);
    // Drawings dropped near an edge move inward rather than scroll the view.
    let edge = app.tab.camera.center.x + app.viewport.width / 2. / app.tab.camera.zoom;
    let _ = app.update(Message::Canvas(Edit::Hover(Some(Point::new(
        edge - 1.,
        at.y,
    )))));
    let x = app.drop_point(200., 0.).x;
    assert!(x + 100. < edge && x > app.tab.camera.center.x, "{x}");
    Ok(())
}

#[tokio::test]
async fn open_reads_binary_cdx() -> Result<(), String> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-ethyl-clipboard.cdx");
    let mut app = ready();
    let opened = super::super::files::read(path).await;
    let Some((
        _,
        Ok(super::super::files::Prepared::Import {
            format, contents, ..
        }),
    )) = &opened
    else {
        return Err(format!("{opened:?}"));
    };
    assert_eq!(*format, "cdx");
    let response = LocalEngine::default()
        .request(Request::import(format, contents))
        .await?;
    assert!(app.update(Message::FilePrepared(opened.clone())).units() > 0);
    assert!(app.tab.busy, "{}", app.status);
    assert!(!response.document.ok_or("drawing")?.atoms.is_empty());
    Ok(())
}

/// Browser files are a bare name and their contents, with no file to read.
fn browser_file(name: &str, fixture: &str) -> Picked {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    Picked {
        path: name.into(),
        contents: std::fs::read(fixtures.join(fixture)).unwrap(),
    }
}

#[tokio::test]
async fn browser_files_insert_and_open_from_their_contents() -> Result<(), String> {
    let mol = browser_file("ethanol.mol", "ethanol.mol");
    assert!(!mol.path.exists());
    let batch = load(
        LocalEngine::default(),
        vec![mol.clone()],
        Default::default(),
        Default::default(),
    )
    .await?;
    assert_eq!(
        (batch.label.as_str(), batch.drawings.len()),
        ("ethanol.mol", 1)
    );
    assert_eq!(batch.drawings[0].atoms.len(), 3);

    let mut app = ready();
    let task = app.update(Message::Imports(Action::Read(
        app.import_ticket(),
        Ok(vec![mol]),
    )));
    assert!(
        task.units() > 0 && app.tab.busy && !app.error,
        "{}",
        app.status
    );

    let mut app = ready();
    let mut doc = Document::default();
    doc.add_atom("S", Point::default());
    let drawing = Picked {
        path: "drawing.rsk".into(),
        contents: serde_json::to_vec(&doc).unwrap(),
    };
    let task = app.update(Message::Imports(Action::Read(
        app.import_ticket(),
        Ok(vec![drawing.clone()]),
    )));
    assert!(task.units() > 0 && !app.tab.busy && !app.error);
    let opened = super::super::files::prepare_contents(drawing.path, Ok(drawing.contents)).await;
    let _ = app.update(Message::FilePrepared(opened));
    assert_eq!(app.tab.doc.atoms[0].element, "S");
    assert_eq!(app.tab.path, Some(PathBuf::from("drawing.rsk")));

    let mut app = ready();
    let notes = Picked {
        path: "notes.docx".into(),
        contents: vec![],
    };
    let _ = app.update(Message::Imports(Action::Read(
        app.import_ticket(),
        Ok(vec![notes]),
    )));
    assert!(app.error && app.status == "Can't import .docx");
    let _ = app.update(Message::Imports(Action::Read(
        app.import_ticket(),
        Err("Could not read x".into()),
    )));
    assert_eq!(app.status, "Could not read x");
    Ok(())
}

#[test]
fn browser_drags_outline_the_canvas_until_the_files_leave() {
    let mut app = ready();
    app.browser_drag(2);
    assert_eq!(app.imports.hovered.len(), 2);
    assert_eq!(unnamed_label(2), "Drop to open or insert · 2 files");
    assert_eq!(unnamed_label(1), "Drop to open or insert");
    let _ = app.with_drop_overlay(iced::widget::text("").into());
    app.browser_drag(0);
    assert!(app.imports.hovered.is_empty());
}

/// S9: opening a named pipe with no writer waits forever, so opening a
/// drawing and inserting files both refuse it by its file type.
#[cfg(unix)]
#[tokio::test]
async fn a_named_pipe_is_refused_without_blocking() {
    let folder = tempfile::tempdir().unwrap();
    let pipe = folder.path().join("pipe.mol");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let reads = async {
        let opened = super::super::files::read(pipe.clone()).await.unwrap().1;
        let inserted = super::super::files::read_paths(vec![pipe.clone()], limit).await;
        (opened.unwrap_err(), inserted.err().unwrap())
    };
    let Ok((opened, inserted)) =
        tokio::time::timeout(std::time::Duration::from_secs(5), reads).await
    else {
        // A writer that closes ends each blocked read, so the test fails
        // instead of hanging.
        for _ in 0..2 {
            let writer = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe);
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            drop(writer);
        }
        panic!("reading a named pipe must not block");
    };
    assert_eq!(opened, "not a regular file");
    assert_eq!(inserted, "Could not read pipe.mol: not a regular file");
}

#[tokio::test]
async fn oversized_pictures_are_read_only_past_their_limit() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let max = reshiki::pictures::MAX_BYTES;
    for extension in ["png", "svg", "pdf"] {
        let huge = folder.path().join(format!("huge.{extension}"));
        std::fs::write(&huge, vec![0; max + 4096]).map_err(|e| e.to_string())?;
        let files = super::super::files::read_paths(vec![huge], limit).await?;
        assert_eq!(files[0].contents.len(), max + 1);
        let error = load(
            LocalEngine::default(),
            files,
            Default::default(),
            Default::default(),
        )
        .await
        .unwrap_err();
        assert!(error.contains("exceeds 16 MB"), "{error}");
    }
    Ok(())
}

/// S9: a structure file over the parsers' 16 MB limit is read one byte past
/// it and refused by its size, by Insert and by Open. A crystal file has no
/// such limit.
#[tokio::test]
async fn oversized_structure_files_are_read_only_past_their_limit() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
    let max = reshiki::exchange::LIMIT;
    for extension in ["mol", "rxn", "cdxml", "cdx", "smi"] {
        let huge = folder.path().join(format!("huge.{extension}"));
        std::fs::write(&huge, vec![b' '; max + 4096]).map_err(|e| e.to_string())?;
        let files = super::super::files::read_paths(vec![huge.clone()], limit).await?;
        assert_eq!(files[0].contents.len(), max + 1, "{extension}");
        let error = load(
            LocalEngine::default(),
            files,
            Default::default(),
            Default::default(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error,
            format!("Could not import huge.{extension}: File exceeds 16 MB")
        );
        let (_, opened) = super::super::files::read(huge).await.unwrap();
        assert_eq!(opened.unwrap_err(), "File exceeds 16 MB", "{extension}");
    }
    assert_eq!(limit(Path::new("cell.cif")), u64::MAX);
    assert_eq!(limit(Path::new("drawing.rsk")), u64::MAX);
    assert_eq!(open_limit(Path::new("huge.mol")), max as u64);
    for name in ["cell.cif", "drawing.rsk", "picture.png", "drawing.svg"] {
        assert_eq!(open_limit(Path::new(name)), u64::MAX, "{name}");
    }
    Ok(())
}

#[test]
fn chosen_files_belong_to_the_drawing_they_were_chosen_for() {
    let read = Message::Imports(Action::Read(
        Ticket {
            epoch: 0,
            revision: 0,
        },
        Ok(vec![]),
    ));
    assert!(super::super::tabs::document_result(&read));
}

#[test]
fn edits_made_while_files_are_read_do_not_cancel_their_import() {
    let mut app = ready();
    let ticket = app.import_ticket();
    // As when a caption draft is finished before the read files arrive.
    app.tab.doc.add_atom("N", Point::new(-80., 0.));
    app.tab.revision += 1;
    let mol = browser_file("ethanol.mol", "ethanol.mol");
    let task = app.update(Message::Imports(Action::Read(ticket, Ok(vec![mol]))));
    assert!(
        task.units() > 0 && app.tab.busy && !app.error,
        "{}",
        app.status
    );
    assert_eq!(app.import_ticket().revision, app.tab.revision);
}

#[test]
fn files_read_for_a_drawing_that_was_replaced_are_not_inserted() {
    let mut app = ready();
    let ticket = app.import_ticket();
    app.reset_tab();
    let mol = browser_file("ethanol.mol", "ethanol.mol");
    let task = app.update(Message::Imports(Action::Read(ticket, Ok(vec![mol]))));
    assert_eq!(task.units(), 0);
    assert!(!app.tab.busy && app.tab.doc.all_ids().is_empty());
}

#[test]
fn browser_files_are_read_one_byte_past_their_limit() {
    use super::super::files::read_length;
    assert_eq!(read_length(10, 20), 10);
    assert_eq!(read_length(21, 20), 21);
    assert_eq!(read_length(5_000_000_000, 20), 21);
    assert_eq!(read_length(5_000_000_000, u64::MAX), 5_000_000_000);
}

#[test]
fn a_new_file_epoch_releases_an_import_that_can_no_longer_finish() {
    let mut app = ready();
    let ticket = app.import_ticket();
    assert!(
        app.update(Message::Imports(Action::Files(paths(&["old.mol"]))))
            .units()
            > 0
    );
    assert!(app.tab.busy);
    // As when Office closes the drawing's document while the files load.
    app.begin_file_epoch();
    assert!(!app.tab.busy);
    let _ = app.update(Message::Imports(Action::Loaded(
        ticket,
        Box::new(Err("Old error".into())),
    )));
    assert!(!app.tab.busy && !app.error);
    assert!(app.update(Message::Analyze).units() > 0);
}

#[tokio::test]
async fn explicit_svg_artwork_import_is_one_undo_and_stays_editable() {
    let mut app = ready();
    let before = app.tab.doc.clone();
    let batch=load_svg(vec![Picked { path:"apparatus.svg".into(), contents:br##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96"><path d="M0 0H20V20H0Z" fill="#369"/><path d="M30 0H40V20H30Z"/></svg>"##.to_vec() }],app.tab.doc.drawing_style.clone()).await.unwrap();
    let ticket = app.import_ticket();
    let _ = app.update(Message::Imports(Action::Loaded(
        ticket,
        Box::new(Ok(batch)),
    )));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.graphics.len(), 2);
    assert_eq!(app.tab.doc.groups.len(), 1);
    assert!(
        app.tab
            .doc
            .graphics
            .iter()
            .all(|g| g.kind == reshiki::graphics::GraphicKind::Path)
    );
    assert!(app.status.contains("editable outlines"));
    let imported = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, imported);
}

#[test]
fn drop_opens_gbw_and_cube_files_alongside_other_calculation_formats() {
    let dropped = paths(&[
        "calc.GBW",
        "density.cub",
        "esp.CUBE",
        "orbitals.molden.input",
        "calc.fchk",
    ]);
    assert_eq!(plan(&dropped), Plan::Open(dropped));
}

async fn deliver_drop(app: &mut App, action: Action) {
    use iced::futures::StreamExt;
    let mut pending = vec![Message::Imports(action)];
    while let Some(message) = pending.pop() {
        if let Some(mut stream) = iced_runtime::task::into_stream(app.update(message)) {
            while let Some(event) = stream.next().await {
                if let iced_runtime::Action::Output(message) = event {
                    pending.push(message);
                }
            }
        }
    }
}

#[tokio::test]
async fn studio_drop_uses_import_for_coordinates_and_open_for_native_files() {
    use crate::app::studio3d::Action as StudioAction;
    let mut app = ready();
    let _ = app.studio3d_action(StudioAction::OpenNewTab);
    let blank = app.tab.id;
    let before = app.tab.doc.clone();
    let dir = tempfile::tempdir().unwrap();
    let xyz = dir.path().join("water.xyz");
    let text = "3\nstart\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n3\nend\nO 1 0 0\nH 2.25 0 0\nH 0.76 0.93 0\n";
    std::fs::write(&xyz, text).unwrap();
    assert!(
        app.drop_plan(std::slice::from_ref(&xyz))
            .label()
            .contains("this Studio tab")
    );
    deliver_drop(&mut app, Action::Dropped(xyz)).await;
    assert_eq!(app.tab.id, blank);
    assert_eq!(app.tab.doc, before);
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.title_name(), "water.xyz");
    assert!(studio.is_dirty());
    let json = studio.to_recovery_json().unwrap();
    for name in ["water.rsk3d", "water.RSK3D.JSON"] {
        let path = dir.path().join(name);
        std::fs::write(&path, &json).unwrap();
        deliver_drop(&mut app, Action::Dropped(path.clone())).await;
        assert_eq!(app.tab.display_path(), Some(path.as_path()));
        assert!(!app.dirty());
        let saved = app.tab.id;
        let count = app.strip().count();
        let pdb = Picked {
            path: "urea.PDB".into(),
            contents: include_bytes!("../../../tests/fixtures/crystal/urea.pdb").to_vec(),
        };
        assert!(
            app.drop_plan(std::slice::from_ref(&pdb.path))
                .label()
                .contains("a new Studio tab")
        );
        let read = Action::Read(app.import_ticket(), Ok(vec![pdb]));
        deliver_drop(&mut app, read).await;
        assert_ne!(app.tab.id, saved);
        assert_eq!(app.strip().count(), count + 1);
        assert_eq!(app.tab.studio3d.as_ref().unwrap().title_name(), "urea.PDB");
        assert!(app.tab.display_path().is_none() && app.dirty());
        deliver_drop(&mut app, Action::Dropped(path)).await;
        assert_eq!(app.tab.id, saved);
        assert_eq!(app.strip().count(), count + 1);
    }
}

#[tokio::test]
async fn studio_drop_preserves_linked_model_and_rejects_hidden_drawing_inserts() {
    use crate::app::studio3d::Action as StudioAction;
    let mut app = ready();
    app.tab.doc = crate::canvas::tilt::shown(reshiki::models3d::Display::ThreeD).0;
    let _ = app.studio3d_action(StudioAction::OpenLinkedFromSelection);
    let linked = app.tab.id;
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.has_destination());
    let before = studio.to_recovery_json();
    assert!(matches!(
        app.drop_plan(&paths(&["test.mol"])),
        Plan::Reject(_)
    ));
    assert!(matches!(
        app.drop_plan(&paths(&["a.xyz", "b.png"])),
        Plan::Reject(_)
    ));
    for file in ["POSCAR", "test.extxyz", "test.ent"] {
        assert!(matches!(
            app.drop_plan(&paths(&[file])),
            Plan::Studio { new_tab: true, .. }
        ));
    }
    let picked = Picked {
        path: "methane.xyz".into(),
        contents: b"1\ncarbon\nC 0 0 0\n".to_vec(),
    };
    let read = Action::Read(app.import_ticket(), Ok(vec![picked]));
    deliver_drop(&mut app, read).await;
    assert_ne!(app.tab.id, linked);
    assert_eq!(
        app.tab.studio3d.as_ref().unwrap().title_name(),
        "methane.xyz"
    );
    app.select_tab(app.tab_index(linked).unwrap());
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(studio.has_destination());
    assert_eq!(studio.to_recovery_json(), before);
}

#[tokio::test]
async fn smarts_input_edits_predicates_and_preserves_them_across_undo_and_reopen()
-> Result<(), String> {
    use crate::app::{atom_text, inspector};
    use iced::futures::StreamExt;
    use reshiki::bonds::BondPreset;

    let mut app = ready();
    app.engine = LocalEngine::in_process();
    let _ = app.update(Message::Imports(Action::InputKind(InputKind::Smarts)));
    let _ = app.update(Message::Imports(Action::ReplaceText(
        "[#6;R](=[#8])".into(),
    )));
    let mut stream = iced_runtime::task::into_stream(app.update(Message::InsertInput))
        .ok_or("Missing SMARTS import task")?;
    while let Some(event) = stream.next().await {
        if let iced_runtime::Action::Output(message) = event {
            let _ = app.update(message);
        }
    }
    assert!(!app.error, "{}", app.status);
    assert_eq!(reshiki::smarts::write(&app.tab.doc)?, "[#6;R]=[#8]");
    let carbon = app.tab.doc.atoms[0].id;
    app.tab.selected = vec![carbon];
    let _ = app.update(Message::AtomText(atom_text::Action::Begin(None)));
    for token in ["C=C", "[#6;!R]"] {
        let _ = app.update(Message::AtomText(atom_text::Action::Input(token.into())));
        let _ = app.update(Message::AtomText(atom_text::Action::Apply));
        if token == "C=C" {
            assert!(app.tab.atom_text.is_some());
            assert_eq!(reshiki::smarts::write(&app.tab.doc)?, "[#6;R]=[#8]");
        }
    }
    assert!(app.tab.atom_text.is_none());
    let reopened = Document::from_native_file(&app.tab.doc.file_json()?)?;
    assert_eq!(reshiki::smarts::write(&reopened)?, "[#6;!R]=[#8]");
    let _ = app.update(Message::Undo);
    assert_eq!(reshiki::smarts::write(&app.tab.doc)?, "[#6;R]=[#8]");
    let _ = app.update(Message::Redo);
    app.tab.selected = app.tab.doc.all_ids();
    let _ = app.update(Message::ApplyBondPreset(BondPreset::Single));
    assert_eq!(reshiki::smarts::write(&app.tab.doc)?, "[#6;!R]-[#8]");
    let _ = app.update(Message::InspectorAction(
        inspector::Action::ImplicitSmartsBond,
    ));
    assert_eq!(reshiki::smarts::write(&app.tab.doc)?, "[#6;!R][#8]");
    Ok(())
}
