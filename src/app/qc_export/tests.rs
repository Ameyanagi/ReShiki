use super::*;
use crate::app::models3d::Action as ModelAction;
use iced::keyboard::key::Named;
use reshiki::document::Point;
use reshiki::geometry::{Conformer, Point3};
use reshiki::models3d::Display;
use std::sync::Arc;

fn send(app: &mut App, action: Action) {
    let _ = app.update(Message::QcExport(action));
}

/// Ethanol, selected, and a separate oxygen atom.
fn ethanol() -> (App, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(36., -21.));
    let c = doc.add_atom("O", Point::new(72., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    doc.add_atom("O", Point::new(200., 80.));
    app.tab.selected = vec![b];
    (app, vec![a, b, c])
}

/// Finish the fake 3D model with an even number of electrons for a neutral singlet.
fn finish_model(app: &mut App) {
    let job = app.tab.model_job.as_ref().expect("a generation in flight");
    let n = job.prepared.ids().len();
    let atomic_numbers = job.prepared.ids().iter().map(|&id| {
        let atom = app.tab.doc.atom(id).unwrap();
        reshiki::editing::ELEMENTS
            .iter()
            .position(|symbol| *symbol == atom.element)
            .unwrap()
            + 1
    });
    let hydrogen_count = 2 - atomic_numbers.sum::<usize>() % 2;
    let positions = (0..n)
        .map(|i| Point3 {
            x: i as f64 * 1.4,
            y: (i % 2) as f64 * 0.8,
            z: i as f64 * 0.1,
        })
        .chain((0..hydrogen_count).map(|i| Point3 {
            x: -0.8,
            y: i as f64,
            z: 0.,
        }))
        .collect();
    let optimized = reshiki::geometry::Optimized {
        conformer: Conformer {
            positions,
            original_atom_count: n,
            hydrogen_parents: vec![0; hydrogen_count],
        },
        ensemble: vec![],
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: job.force_field,
        diagnostics: vec![],
        approximations: vec![],
    };
    let key = job.key;
    let _ = app.update(Message::Models3d(ModelAction::Generated(
        key,
        Ok(Arc::new(optimized)),
    )));
}

fn preview(app: &App) -> Result<String, String> {
    app.qc_output().map(|output| output.main.text.clone())
}

fn model_dialog() -> App {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    send(&mut app, Action::Job(Job::SinglePoint));
    app
}

#[test]
fn metal_basis_row_follows_the_exported_molecule() {
    let (mut app, atoms) = ethanol();
    let doc = &mut app.tab.doc;
    let pd = doc.add_atom("Pd", Point::new(50., 30.));
    let ru = doc.add_atom("Ru", Point::new(72., 30.));
    doc.add_bond(atoms[0], pd, 1, "plain");
    doc.add_bond(pd, ru, 1, "plain");
    doc.add_atom("Pt", Point::new(250., 80.));
    send(&mut app, Action::Open);
    let dialog = app.qc_export.as_ref().unwrap();
    assert_eq!(app.qc_metal_elements(dialog, &Model::Missing), vec![46, 44]);
    assert!(app.metal_basis_field(dialog, &Model::Missing).is_some());
    send(&mut app, Action::Program(Program::Gamess));
    let dialog = app.qc_export.as_ref().unwrap();
    assert!(app.metal_basis_field(dialog, &Model::Missing).is_some());
    assert_eq!(
        dialog.metal_basis_note(),
        Some("GAMESS: no heavy-atom ECPs here")
    );
    send(&mut app, Action::Program(Program::Xyz));
    assert!(
        app.metal_basis_field(app.qc_export.as_ref().unwrap(), &Model::Missing)
            .is_none()
    );

    let mut app = model_dialog();
    let dialog = app.qc_export.as_ref().unwrap();
    assert!(app.metal_basis_field(dialog, &Model::Missing).is_none());
    let unchanged = preview(&app).unwrap();
    send(&mut app, select_metal_basis_preset("SDD"));
    assert_eq!(preview(&app).unwrap(), unchanged);
}

#[test]
fn an_iodine_only_molecule_has_a_heavy_atom_basis_row() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let iodine = app.tab.doc.add_atom("I", Point::default());
    app.tab.selected = vec![iodine];
    send(&mut app, Action::Open);
    let dialog = app.qc_export.as_ref().unwrap();
    assert_eq!(app.qc_metal_elements(dialog, &Model::Missing), [53]);
    assert!(app.metal_basis_field(dialog, &Model::Missing).is_some());
}

#[test]

fn switching_programs_keeps_the_heavy_atom_basis() {
    let mut app = model_dialog();
    for (from, to, basis) in [
        (Program::Gaussian, Program::Orca, "SDD"),
        (Program::Orca, Program::Gaussian, "LANL2TZ(f)"),
    ] {
        send(&mut app, Action::Program(from));
        send(&mut app, select_metal_basis_preset(basis));
        send(&mut app, Action::Program(to));
        assert_eq!(app.qc_export.as_ref().unwrap().metal_basis, basis);
    }
}

#[test]
fn dialog_suggests_an_override_when_the_main_basis_lacks_a_heavy_atom() {
    let mut app = model_dialog();
    send(&mut app, Action::Field(Field::Basis, "6-31G(d)".into()));
    let dialog = app.qc_export.as_ref().unwrap();
    let sources = app.qc_sources(dialog);
    let (_, source) = dialog.selected_source(&sources).unwrap();
    let Model::Ready { mut frame, stale } = app.qc_model(dialog, Some(source)) else {
        panic!("expected a frame");
    };
    frame.numbers[0] = 46;
    let model = Model::Ready { frame, stale };
    let output = app
        .qc_output_for(dialog, source, model, app.appearance.energy_unit)
        .unwrap();
    assert!(
        output
            .warnings
            .iter()
            .any(|note| note == "6-31G(d) has no Pd. Pick a heavy-atom basis.")
    );
}

#[test]
fn metal_basis_preview_uses_the_selected_frame_and_electronic_state() {
    let mut app = model_dialog();
    send(&mut app, Action::Field(Field::Method, "B3LYP".into()));
    send(&mut app, Action::Field(Field::Basis, "6-31G(d)".into()));
    send(&mut app, Action::Field(Field::Charge, "1".into()));
    send(&mut app, Action::Field(Field::Multiplicity, "2".into()));
    send(&mut app, select_metal_basis_preset("SDD"));
    let dialog = app.qc_export.as_ref().unwrap();
    let sources = app.qc_sources(dialog);
    let (_, source) = dialog.selected_source(&sources).unwrap();
    let Model::Ready { mut frame, stale } = app.qc_model(dialog, Some(source)) else {
        panic!("expected a frame");
    };
    frame.numbers[0] = 46;
    let model = Model::Ready { frame, stale };
    assert_eq!(app.qc_metal_elements(dialog, &model), vec![46]);
    let output = app
        .qc_output_for(dialog, source, model, app.appearance.energy_unit)
        .unwrap();
    assert!(output.main.text.contains("#p UB3LYP/GenECP SP SCF=Tight\n"));
    assert!(output.main.text.contains("\n\n1 2\n"));
    assert!(
        output
            .main
            .text
            .ends_with("\n\nC H O 0\n6-31G(d)\n****\nPd 0\nSDD\n****\n\nPd 0\nSDD\n\n")
    );
    drop(sources);
    send(&mut app, select_metal_basis_preset(SAME_AS_MAIN));
    assert!(app.qc_export.as_ref().unwrap().metal_basis.is_empty());
}

#[test]

fn switching_programs_keeps_distinct_omega_methods() {
    let mut app = model_dialog();
    assert!(method_presets(Program::Gaussian).contains(&"ωB97X-D"));
    assert!(!method_presets(Program::Gaussian).contains(&"ωB97X-D3"));
    assert!(method_presets(Program::Orca).contains(&"ωB97X-D3"));
    assert!(!method_presets(Program::Orca).contains(&"ωB97X-D"));
    send(&mut app, select_method_preset("ωB97X-D"));
    assert!(preview(&app).unwrap().contains("wB97XD/Def2SVP"));
    send(&mut app, Action::Program(Program::Orca));
    assert_eq!(app.qc_export.as_ref().unwrap().method, "ωB97X-D");
    assert!(
        preview(&app)
            .unwrap_err()
            .contains("Choose a method for ORCA")
    );
    send(&mut app, select_method_preset("ωB97X-D3"));
    assert!(preview(&app).unwrap().contains("wB97X-D3 def2-SVP"));
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(
        preview(&app)
            .unwrap_err()
            .contains("Choose a method for Gaussian")
    );
}

#[test]

fn basis_presets_keep_supported_choices_on_program_switch() {
    let mut app = model_dialog();
    send(&mut app, Action::Field(Field::Method, "HF".into()));
    send(&mut app, Action::BasisPreset("def2-TZVPP"));
    assert!(
        preview(&app)
            .unwrap()
            .contains("#p HF/Def2TZVPP SP SCF=Tight")
    );
    send(&mut app, Action::Program(Program::Orca));
    assert!(
        preview(&app)
            .unwrap()
            .contains("! HF def2-TZVPP SP TightSCF")
    );
    send(&mut app, Action::Program(Program::Gamess));
    let dialog = app.qc_export.as_ref().unwrap();
    assert_eq!(dialog.basis, "6-31G(d)");
    assert_eq!(
        dialog.basis_note().as_deref(),
        Some("def2-TZVPP → 6-31G(d) for GAMESS")
    );
    assert!(
        preview(&app)
            .unwrap()
            .contains("GBASIS=N31 NGAUSS=6 NDFUNC=1")
    );
    send(&mut app, Action::Program(Program::Gamess));
    send(&mut app, Action::Program(Program::Orca));
    assert!(
        preview(&app)
            .unwrap()
            .contains("! HF def2-TZVPP SP TightSCF")
    );
    assert!(app.qc_export.as_ref().unwrap().basis_note().is_none());

    send(&mut app, Action::Program(Program::Gamess));
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    assert!(app.qc_export.as_ref().unwrap().basis_note().is_none());
    let input = preview(&app).unwrap();
    assert!(input.contains("GBASIS=CCT") && input.contains("ISPHER=1"));
    send(&mut app, Action::Program(Program::Orca));
    assert!(preview(&app).unwrap().contains("! HF cc-pVTZ SP TightSCF"));
}

#[test]
fn composite_methods_hide_basis_until_the_method_changes() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    send(&mut app, Action::BasisPreset("def2-TZVP"));
    for method in ["r2SCAN-3c", "B97-3c"] {
        send(&mut app, Action::Field(Field::Method, method.into()));
        let dialog = app.qc_export.as_ref().unwrap();
        assert!(dialog.uses_method_basis());
        assert!(dialog.settings(None).unwrap().basis.is_empty());
        assert!(
            preview(&app)
                .unwrap()
                .contains(&format!("! {method} SP TightSCF\n"))
        );
    }
    send(&mut app, Action::Field(Field::Method, "HF".into()));
    assert!(!app.qc_export.as_ref().unwrap().uses_method_basis());
    assert!(
        preview(&app)
            .unwrap()
            .contains("! HF def2-TZVP SP TightSCF\n")
    );
}

#[test]
fn semiempirical_methods_hide_basis_without_losing_the_edit() {
    let mut app = model_dialog();
    for (program, method, route, restored) in [
        (
            Program::Gaussian,
            "PM7",
            "#p PM7 SP\n",
            "#p HF/Def2TZVP SP SCF=Tight\n",
        ),
        (
            Program::Orca,
            "GFN2-xTB",
            "! GFN2-xTB SP\n",
            "! HF def2-TZVP SP TightSCF\n",
        ),
    ] {
        send(&mut app, Action::Program(program));
        send(&mut app, Action::BasisPreset("def2-TZVP"));
        send(&mut app, Action::Field(Field::Method, method.into()));
        let dialog = app.qc_export.as_ref().unwrap();
        assert!(dialog.uses_method_basis());
        assert_eq!(dialog.basis, "def2-TZVP");
        let output = app.qc_output().unwrap();
        assert!(output.main.text.contains(route));
        assert!(
            output
                .warnings
                .iter()
                .all(|warning| !warning.contains("basis")),
            "{:?}",
            output.warnings
        );
        send(&mut app, select_method_preset("HF"));
        assert!(!app.qc_export.as_ref().unwrap().uses_method_basis());
        assert!(preview(&app).unwrap().contains(restored));
    }
}

#[test]
fn leaving_an_orca_composite_template_supplies_a_basis() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    let [_, composite, _] = qc_input::builtin_templates();
    send(&mut app, Action::Template(Choice(composite)));
    assert!(app.qc_export.as_ref().unwrap().basis.is_empty());
    send(&mut app, select_method_preset("B3LYP-D3(BJ)"));
    assert_eq!(app.qc_export.as_ref().unwrap().basis, "def2-SVP");
    assert!(
        preview(&app)
            .unwrap()
            .contains("! B3LYP D3BJ def2-SVP TightOpt Freq TightSCF\n")
    );
    send(&mut app, Action::Field(Field::Basis, " ".into()));
    assert_eq!(preview(&app).unwrap_err(), "Choose a basis for ORCA.");
}

#[test]
fn saving_a_composite_template_keeps_the_users_basis() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    send(&mut app, Action::BasisPreset("def2-TZVPP"));
    send(&mut app, select_method_preset("B97-3c"));
    send(&mut app, Action::NameTemplate);
    send(&mut app, Action::TemplateName("Composite".into()));
    send(&mut app, Action::SaveTemplate);
    let saved = app.appearance.input_templates[0].clone();
    assert_eq!(saved.basis, "def2-TZVPP");

    send(&mut app, Action::Template(Choice(saved)));
    assert!(preview(&app).unwrap().contains("! B97-3c SP TightSCF\n"));
    send(&mut app, select_method_preset("HF"));
    assert!(
        preview(&app)
            .unwrap()
            .contains("! HF def2-TZVPP SP TightSCF\n")
    );
}

#[test]
fn dl_pno_preset_enables_only_single_point_and_supplies_autoaux() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    send(&mut app, Action::BasisPreset("def2-TZVP"));
    send(&mut app, Action::Job(Job::OptFreq));
    send(&mut app, select_method_preset("DLPNO-CCSD(T)"));
    let dialog = app.qc_export.as_ref().unwrap();
    assert_eq!(dialog.job, Job::SinglePoint);
    assert_eq!(
        Job::ALL
            .into_iter()
            .filter(|&job| dialog.offers_job(job))
            .collect::<Vec<_>>(),
        [Job::SinglePoint]
    );
    send(&mut app, Action::Job(Job::Optimize));
    let output = app.qc_output().unwrap();
    assert!(
        output
            .main
            .text
            .contains("! DLPNO-CCSD(T) def2-TZVP def2-TZVP/C TightPNO SP TightSCF\n")
    );
    assert!(
        output
            .warnings
            .iter()
            .all(|warning| !warning.contains("DLPNO"))
    );
}

#[test]

fn switching_programs_keeps_the_task_until_an_explicit_choice() {
    let mut app = model_dialog();
    send(&mut app, Action::Job(Job::Irc));
    send(&mut app, Action::Program(Program::Gamess));
    assert_eq!(app.qc_export.as_ref().unwrap().job, Job::Irc);
    assert!(
        preview(&app)
            .unwrap_err()
            .contains("GAMESS does not offer IRC")
    );
    send(&mut app, Action::Job(Job::SinglePoint));
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    assert!(preview(&app).is_ok());
}

#[test]
fn open_shell_omega_presets_use_native_spellings() {
    let mut app = model_dialog();
    send(&mut app, Action::Field(Field::Charge, "1".into()));
    send(&mut app, Action::Field(Field::Multiplicity, "2".into()));
    for (program, label, expected) in [
        (
            Program::Gaussian,
            "ωB97X-D",
            "#p UwB97XD/Def2SVP SP SCF=Tight\n",
        ),
        (
            Program::Orca,
            "ωB97X-D3",
            "! UKS wB97X-D3 def2-SVP SP TightSCF\n",
        ),
    ] {
        send(&mut app, Action::Program(program));
        assert!(method_presets(program).contains(&label));
        send(&mut app, select_method_preset(label));
        let input = preview(&app).unwrap();
        assert!(input.contains(expected), "{program:?}");
        assert!(input.is_ascii());
    }
}

#[tokio::test]
#[ignore = "Opt-in actual renderer method field keyboard regression"]
async fn edits_to_the_orca_omega_preset_use_the_literal_field_value() {
    use iced::advanced::{clipboard, renderer::Headless, widget::operation::focusable};
    use iced::keyboard::{
        self,
        key::{Code, Physical},
    };
    use iced::{Event, Size, mouse};
    use iced_runtime::{UserInterface, user_interface::Cache};

    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    send(&mut app, select_method_preset("ωB97X-D3"));
    let mut renderer = <iced::Renderer as Headless>::new(Font::default(), iced::Pixels(16.), None)
        .await
        .expect("headless renderer");
    let mut edit = |app: &mut App, key: Key, code: Code, glyph: Option<&str>, expected: &str| {
        let mut view = UserInterface::build(
            app.with_qc_export(Space::new().into()),
            Size::new(1280., 820.),
            Cache::new(),
            &mut renderer,
        );
        view.operate(&renderer, &mut focusable::focus(METHOD.into()));
        let mut messages = Vec::new();
        let (_, statuses) = view.update(
            &[Event::Keyboard(keyboard::Event::KeyPressed {
                modified_key: key.clone(),
                key,
                physical_key: Physical::Code(code),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
                text: glyph.map(Into::into),
                repeat: false,
            })],
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        assert_eq!(statuses, [iced::event::Status::Captured]);
        drop(view);
        let [message] = messages.try_into().expect("one input message");
        let _ = app.update(message);
        assert_eq!(app.qc_export.as_ref().unwrap().method, expected);
    };

    edit(
        &mut app,
        Key::Named(Named::Backspace),
        Code::Backspace,
        None,
        "ωB97X-D",
    );
    edit(
        &mut app,
        Key::Character("D".into()),
        Code::KeyD,
        Some("D"),
        "ωB97X-DD",
    );
    edit(
        &mut app,
        Key::Character("3".into()),
        Code::Digit3,
        Some("3"),
        "ωB97X-DD3",
    );
    edit(
        &mut app,
        Key::Named(Named::Backspace),
        Code::Backspace,
        None,
        "ωB97X-DD",
    );
    send(&mut app, select_method_preset("ωB97X-D"));
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(
        preview(&app)
            .unwrap()
            .contains("#p wB97XD/Def2SVP SP SCF=Tight\n")
    );
}

#[test]
fn typed_method_and_basis_text_pass_through() {
    let mut app = model_dialog();
    send(
        &mut app,
        Action::Field(Field::Method, "MyCustomMethod".into()),
    );
    send(
        &mut app,
        Action::Field(Field::Basis, "my-CustomBasis".into()),
    );
    assert!(
        preview(&app)
            .unwrap()
            .contains("#p MyCustomMethod/my-CustomBasis SP SCF=Tight\n")
    );
    send(&mut app, Action::Program(Program::Orca));
    assert!(
        preview(&app)
            .unwrap()
            .contains("! MyCustomMethod my-CustomBasis SP TightSCF\n")
    );
}

#[test]
fn solvent_presets_write_program_keywords() {
    let mut app = model_dialog();
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    for (solvent, gaussian, orca, gamess_smd, gamess_cpcm) in [
        (Solvent::Water, "Water", "Water", "WATER", Some("WATER")),
        (
            Solvent::Methanol,
            "Methanol",
            "Methanol",
            "METHANOL",
            Some("CH3OH"),
        ),
        (
            Solvent::Ethanol,
            "Ethanol",
            "Ethanol",
            "ETHANOL",
            Some("C2H5OH"),
        ),
        (
            Solvent::Acetonitrile,
            "Acetonitrile",
            "Acetonitrile",
            "ACETNTRL",
            None,
        ),
        (
            Solvent::Dmso,
            "DiMethylSulfoxide",
            "DMSO",
            "DMSO",
            Some("DMSO"),
        ),
        (Solvent::Dmf, "n,n-DiMethylFormamide", "DMF", "DMF", None),
        (Solvent::Thf, "TetraHydroFuran", "THF", "THF", Some("THF")),
        (
            Solvent::Dichloromethane,
            "Dichloromethane",
            "Dichloromethane",
            "DCM",
            Some("CH2CL2"),
        ),
        (
            Solvent::Chloroform,
            "Chloroform",
            "Chloroform",
            "CHCL3",
            Some("CHCL3"),
        ),
        (
            Solvent::Toluene,
            "Toluene",
            "Toluene",
            "TOLUENE",
            Some("TOLUENE"),
        ),
        (Solvent::Hexane, "n-Hexane", "Hexane", "HEXANE", None),
        (
            Solvent::Acetone,
            "Acetone",
            "Acetone",
            "ACETONE",
            Some("ACETONE"),
        ),
    ] {
        send(&mut app, Action::Program(Program::Gaussian));
        for solvation in [Solvation::Smd(solvent), Solvation::Cpcm(solvent)] {
            send(&mut app, Action::Solvation(solvation));
            assert!(
                preview(&app)
                    .unwrap()
                    .contains(&format!("SCRF=({solvation},Solvent={gaussian})"))
            );
        }
        send(&mut app, Action::Program(Program::Orca));
        assert!(preview(&app).unwrap().contains(&format!(" CPCM({orca})\n")));
        send(&mut app, Action::Solvation(Solvation::Smd(solvent)));
        assert!(preview(&app).unwrap().contains(&format!(
            "%cpcm\n  smd true\n  SMDsolvent \"{orca}\"\nend\n"
        )));
        send(&mut app, Action::Program(Program::Gamess));
        assert!(
            preview(&app)
                .unwrap()
                .contains(&format!(" $PCM SMD=.TRUE. SOLVNT={gamess_smd} $END\n"))
        );
        send(&mut app, Action::Solvation(Solvation::Cpcm(solvent)));
        if let Some(gamess_cpcm) = gamess_cpcm {
            let output = app.qc_output().unwrap();
            assert!(
                output
                    .main
                    .text
                    .contains(&format!(" $PCM IEF=-10 SOLVNT={gamess_cpcm} $END\n"))
            );
        } else {
            assert!(
                preview(&app)
                    .unwrap_err()
                    .contains("Choose SMD or another solvent.")
            );
        }
    }
    send(&mut app, Action::Program(Program::Xyz));
    let xyz = qc_input::parse_xyz(&preview(&app).unwrap()).unwrap();
    assert_eq!(xyz.numbers, [6, 6, 8, 1, 1]);
}

#[test]

fn switching_to_gamess_requires_a_supported_solvation_choice() {
    let mut app = model_dialog();
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    send(&mut app, Action::Program(Program::Orca));
    send(
        &mut app,
        Action::Solvation(Solvation::Cpcm(Solvent::Acetonitrile)),
    );
    assert!(preview(&app).unwrap().contains("CPCM(Acetonitrile)"));
    send(&mut app, Action::Program(Program::Gamess));
    assert_eq!(
        app.qc_export.as_ref().unwrap().solvation,
        Solvation::Cpcm(Solvent::Acetonitrile)
    );
    assert!(
        preview(&app)
            .unwrap_err()
            .contains("Choose SMD or another solvent.")
    );
    send(
        &mut app,
        Action::Solvation(Solvation::Smd(Solvent::Acetonitrile)),
    );
    assert!(
        preview(&app)
            .unwrap()
            .contains(" $PCM SMD=.TRUE. SOLVNT=ACETNTRL $END")
    );
}

#[test]
fn gas_phase_remembers_the_selected_solvent() {
    let mut app = model_dialog();
    send(&mut app, Action::Solvation(Solvation::Smd(Solvent::Dmso)));
    send(&mut app, Action::Solvation(Solvation::GasPhase));
    assert!(!preview(&app).unwrap().contains("SCRF"));
    let [_, smd, cpcm] = app.qc_export.as_ref().unwrap().solvation_choices();
    assert_eq!(smd, Solvation::Smd(Solvent::Dmso));
    assert_eq!(cpcm, Solvation::Cpcm(Solvent::Dmso));
    send(&mut app, Action::Solvation(smd));
    assert!(
        preview(&app)
            .unwrap()
            .contains("SCRF=(SMD,Solvent=DiMethylSulfoxide)")
    );
}

#[test]
fn solvent_picker_respects_manual_solvent_keywords() {
    let mut app = model_dialog();
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    for (program, extra) in [
        (Program::Gaussian, "SCRF=(SMD,Solvent=Water)"),
        (Program::Orca, "CPCM(Water)"),
        (Program::Gamess, "$PCM SOLVNT=WATER $END"),
    ] {
        send(&mut app, Action::Program(program));
        send(&mut app, Action::Field(Field::Extra, extra.into()));
        send(&mut app, Action::Solvation(Solvation::Smd(Solvent::Hexane)));
        assert_eq!(
            preview(&app),
            Err("Solvation in Extra keywords. Choose Gas phase.".into())
        );
        send(&mut app, Action::Solvation(Solvation::GasPhase));
        assert_eq!(preview(&app).unwrap().matches(extra).count(), 1);
    }
}

#[test]
fn opens_without_a_model_and_writes_once_the_model_is_generated() {
    let (mut app, atoms) = ethanol();
    send(&mut app, Action::Open);
    assert!(app.qc_export.is_some());
    assert_eq!(
        preview(&app),
        Err("The molecule needs a 3D model first.".into())
    );
    send(&mut app, Action::Generate);
    assert_eq!(app.tab.selected, atoms);
    finish_model(&mut app);
    assert_eq!(app.tab.doc.models[0].display, Display::Both);
    let text = preview(&app).unwrap();
    assert!(text.contains("#p B3LYP/Def2SVP EmpiricalDispersion=GD3BJ Opt=Tight Freq"));
    assert!(text.contains(", MMFF94s force-field model (ReShiki)"));
    assert!(text.contains("\n0 1\n"));
    // Three drawn atoms and two generated hydrogens.
    let atom_lines = text
        .lines()
        .filter(|l| l.starts_with(" C ") || l.starts_with(" O ") || l.starts_with(" H "))
        .count();
    assert_eq!(atom_lines, 5);
}

#[test]
fn charge_and_multiplicity_come_from_the_drawing() {
    let (mut app, atoms) = ethanol();
    let oxygen = app
        .tab
        .doc
        .atoms
        .iter_mut()
        .find(|a| a.id == atoms[2])
        .unwrap();
    oxygen.charge = -1;
    let carbon = app
        .tab
        .doc
        .atoms
        .iter_mut()
        .find(|a| a.id == atoms[0])
        .unwrap();
    carbon.radical_electrons = 1;
    send(&mut app, Action::Open);
    let dialog = app.qc_export.as_ref().unwrap();
    assert_eq!(
        (dialog.charge.as_str(), dialog.multiplicity.as_str()),
        ("-1", "2")
    );
}

#[test]
fn nothing_to_export_reports_instead_of_opening() {
    let (mut app, _) = ethanol();
    app.tab.selected.clear();
    send(&mut app, Action::Open);
    assert!(app.qc_export.is_none());
    assert!(app.error);
    assert_eq!(
        app.status,
        "Select one molecule to export as calculation input."
    );
}

#[test]

fn gaussian_switches_between_equivalent_b3lyp_variants() {
    let mut app = model_dialog();
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    send(&mut app, Action::Program(Program::Orca));
    assert!(preview(&app).unwrap().contains("B3LYP/G D3BJ cc-pVTZ"));
    send(&mut app, Action::Program(Program::Gamess));
    assert!(preview(&app).unwrap().contains("DFTTYP=B3LYPV3"));
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(
        preview(&app)
            .unwrap()
            .contains("B3LYP/cc-pVTZ EmpiricalDispersion=GD3BJ")
    );
}

#[test]
fn an_explicit_basis_edit_survives_switching_from_gamess() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Program(Program::Gamess));
    send(&mut app, Action::Field(Field::Basis, "6-31G".into()));
    send(&mut app, Action::Field(Field::Basis, "6-31G(d)".into()));
    send(&mut app, Action::Program(Program::Orca));
    assert_eq!(app.qc_export.as_ref().unwrap().basis, "6-31G(d)");
}

#[test]

fn gamess_recommended_templates_supply_their_basis() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Gamess));
    let template = qc_input::recommended_templates(Program::Gamess).remove(0);
    send(&mut app, Action::Template(Choice(template.clone())));
    assert!(preview(&app).unwrap().contains("GBASIS=CCT"));
    send(
        &mut app,
        Action::Template(Choice(Template {
            basis: String::new(),
            ..template
        })),
    );
    assert_eq!(
        preview(&app).unwrap_err(),
        "GAMESS: choose a built-in basis."
    );
}

#[test]

fn orca_only_templates_require_a_new_choice_in_gaussian() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    let template = qc_input::recommended_templates(Program::Orca).remove(0);
    send(&mut app, Action::Template(Choice(template)));
    assert!(preview(&app).unwrap().contains("r2SCAN-3c TightOpt Freq"));
    send(&mut app, Action::Program(Program::Gaussian));
    assert_eq!(app.qc_export.as_ref().unwrap().method, "r2SCAN-3c");
    assert!(
        preview(&app)
            .unwrap_err()
            .contains("Choose a method for Gaussian")
    );
    let template = qc_input::recommended_templates(Program::Gaussian).remove(0);
    send(&mut app, Action::Template(Choice(template)));
    assert!(preview(&app).unwrap().contains("B3LYP/Def2SVP"));
}

#[test]
fn ring_current_templates_prepare_response_without_changing_the_nmr_task() {
    let mut app = model_dialog();
    for (program, keyword) in [
        (
            Program::Gaussian,
            "PBE1PBE/Def2TZVP NMR=CSGT IOp(10/93=1) NoSymm",
        ),
        (Program::Orca, "PBE0 def2-TZVP NMR KeepDens"),
    ] {
        send(&mut app, Action::Program(program));
        let template = app
            .input_templates(program)
            .into_iter()
            .find(|t| t.job == Job::RingCurrent)
            .unwrap();
        assert_eq!(template.only, Some(program));
        send(&mut app, Action::Template(Choice(template)));
        assert!(preview(&app).unwrap().contains(keyword));
        send(&mut app, Action::Job(Job::Nmr));
        let shielding = preview(&app).unwrap();
        assert!(shielding.contains("GIAO"));
        assert!(!shielding.contains("KeepDens") && !shielding.contains("10/93"));
    }
}

#[test]
fn user_templates_are_saved_replaced_and_deleted() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Field(Field::Method, "PBE0".into()));
    send(&mut app, Action::NameTemplate);
    send(&mut app, Action::TemplateName(" PBE0 ".into()));
    send(&mut app, Action::SaveTemplate);
    assert_eq!(app.appearance.input_templates.len(), 1);
    assert_eq!(app.appearance.input_templates[0].name, "PBE0");
    assert_eq!(app.appearance.input_templates[0].method, "PBE0");
    assert_eq!(
        app.qc_export.as_ref().unwrap().template,
        app.appearance.input_templates[0]
    );

    send(&mut app, Action::Field(Field::Basis, "def2-TZVP".into()));
    send(
        &mut app,
        Action::Field(Field::MetalBasis, "MyBasis / MyECP".into()),
    );
    send(&mut app, Action::Solvation(Solvation::Smd(Solvent::Dmf)));
    send(&mut app, Action::NameTemplate);
    send(&mut app, Action::TemplateName("PBE0".into()));
    send(&mut app, Action::SaveTemplate);
    assert_eq!(app.appearance.input_templates.len(), 1);
    assert_eq!(app.appearance.input_templates[0].basis, "def2-TZVP");
    let saved = &app.appearance.input_templates[0];
    assert_eq!(saved.metal_basis, "MyBasis / MyECP");
    let serialized = serde_json::to_string(saved).unwrap();
    let loaded: Template = serde_json::from_str(&serialized).unwrap();
    assert_eq!(&loaded, saved);
    let [builtin, ..] = qc_input::builtin_templates();
    send(&mut app, Action::Template(Choice(builtin)));
    assert_eq!(
        app.qc_export.as_ref().unwrap().solvation,
        Solvation::GasPhase
    );
    send(&mut app, Action::Template(Choice(loaded)));
    let dialog = app.qc_export.as_ref().unwrap();
    assert_eq!(dialog.method, "PBE0");
    assert_eq!(dialog.basis, "def2-TZVP");
    assert_eq!(dialog.metal_basis, "MyBasis / MyECP");
    assert_eq!(dialog.solvation, Solvation::Smd(Solvent::Dmf));

    send(&mut app, Action::DeleteTemplate);
    assert!(app.appearance.input_templates.is_empty());
    assert_eq!(
        app.qc_export.as_ref().unwrap().template.name,
        "Optimize + check minimum"
    );
}

#[test]
fn an_older_template_resets_the_metal_basis_to_same_as_main() {
    let mut app = model_dialog();
    send(&mut app, select_metal_basis_preset("SDD"));
    let legacy = r#"{"name":"Old","method":"B3LYP","basis":"6-31G(d)","job":"single-point","cores":4,"memory_gb":8}"#;
    let legacy: Template = serde_json::from_str(legacy).unwrap();
    assert!(legacy.metal_basis.is_empty());
    send(&mut app, Action::Template(Choice(legacy)));
    assert!(app.qc_export.as_ref().unwrap().metal_basis.is_empty());
    assert!(preview(&app).unwrap().contains("B3LYP/6-31G(d)"));
}

#[test]
fn escape_closes_and_command_return_saves() {
    assert!(matches!(
        modal_key(&Key::Named(Named::Escape), Modifiers::empty()),
        Some(Message::QcExport(Action::Close))
    ));
    assert!(matches!(
        modal_key(&Key::Named(Named::Enter), Modifiers::COMMAND),
        Some(Message::QcExport(Action::Save))
    ));
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Close);
    assert!(app.qc_export.is_none());
}

#[test]
fn file_stems_keep_names_readable() {
    assert_eq!(stem("aspirin"), "aspirin");
    assert_eq!(stem(" 2-methyl propane "), "2-methyl_propane");
    assert_eq!(stem("(+)"), "molecule");
}

#[test]
fn each_program_has_its_own_default_file_name() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    app.qc_export.as_mut().unwrap().name = "ethanol".into();
    send(&mut app, Action::BasisPreset("cc-pVTZ"));
    for (program, name) in [
        (Program::Gaussian, "ethanol.gjf"),
        (Program::Orca, "ethanol-orca.inp"),
        (Program::Gamess, "ethanol-gamess.inp"),
        (Program::Xyz, "ethanol.xyz"),
    ] {
        send(&mut app, Action::Program(program));
        assert_eq!(app.qc_export.as_ref().unwrap().file_name(), name);
        assert_eq!(app.qc_output().unwrap().main.name, name);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_conformer_changes_the_written_geometry_and_only_the_automatic_title() {
    let (mut app, _) = App::xtb_searched_water();
    send(&mut app, Action::Open);
    send(&mut app, Action::Program(Program::Xyz));
    let first = preview(&app).unwrap();
    assert!(
        first
            .lines()
            .nth(1)
            .unwrap()
            .ends_with(", GFN2-xTB conformer 1 (ReShiki)")
    );

    let (cache, first_choice, second_choice) = {
        let sources = app.qc_sources(app.qc_export.as_ref().unwrap());
        (sources.as_ptr(), sources[0].0.clone(), sources[1].0.clone())
    };
    send(&mut app, Action::Source(second_choice.clone()));
    let second = preview(&app).unwrap();
    assert!(
        second
            .lines()
            .nth(1)
            .unwrap()
            .ends_with(", GFN2-xTB conformer 2 (ReShiki)")
    );
    let written = qc_input::parse_xyz(&second).unwrap();
    let pairs: Vec<_> = written
        .numbers
        .into_iter()
        .zip(written.positions_angstrom)
        .collect();
    assert_eq!(
        pairs,
        [(8, [0., 0., 0.]), (1, [0.97, 0., 0.]), (1, [-0.3, 0.9, 0.])]
    );
    assert_ne!(first.lines().nth(3), second.lines().nth(3));

    send(
        &mut app,
        Action::Field(Field::Title, "DFT follow-up".into()),
    );
    assert_eq!(
        app.qc_sources(app.qc_export.as_ref().unwrap()).as_ptr(),
        cache
    );
    send(&mut app, Action::Source(first_choice));
    let custom = preview(&app).unwrap();
    assert_eq!(custom.lines().nth(1), Some("DFT follow-up"));
    assert_eq!(custom.lines().nth(3), first.lines().nth(3));

    send(&mut app, Action::Source(second_choice));
    app.tab.doc.atoms[0].charge = -1;
    app.tab.revision += 1;
    assert_eq!(preview(&app), Err(GEOMETRY_CHANGED.into()));
    assert_eq!(app.qc_export.as_ref().unwrap().source.get(), 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_xtb_geometry_defaults_to_its_calculated_electronic_state() {
    use crate::app::xtb::{Action as XtbAction, CalcTask};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let n = doc.add_atom("N", Point::default());
    let o = doc.add_atom("O", Point::new(36., 0.));
    doc.add_bond(n, o, 2, "plain");
    app.tab.selected = vec![n];
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    assert!(preview(&app).unwrap().contains("\n0 1\n"));

    for action in [
        XtbAction::Task(CalcTask::Optimize),
        XtbAction::Charge("-2".into()),
        XtbAction::Unpaired("2".into()),
        XtbAction::Run,
    ] {
        let _ = app.update(Message::Xtb(action));
    }
    app.xtb_test_finish_optimization(
        &[[0., 0., 0.], [1.4, 0.8, 0.1], [-0.8, 0., 0.]],
        &[[0., 0., 0.], [1.3, 0.8, 0.1], [-0.75, 0., 0.]],
    );
    assert!(
        app.status.starts_with("Applied xTB geometry"),
        "{}",
        app.status
    );
    let gaussian = preview(&app).unwrap();
    assert!(gaussian.contains(", GFN2-xTB optimized geometry (ReShiki)"));
    assert!(gaussian.contains("\n-2 3\n"));

    let start = app.qc_sources(app.qc_export.as_ref().unwrap())[1].0.clone();
    send(&mut app, Action::Source(start));
    let gaussian = preview(&app).unwrap();
    assert!(gaussian.contains(", start geometry before xTB (ReShiki)"));
    assert!(gaussian.contains("\n-2 3\n"));
    send(&mut app, Action::Field(Field::Charge, "0".into()));
    assert!(preview(&app).unwrap().contains("\n0 3\n"));
    let dialog = app.qc_export.as_ref().unwrap();
    let sources = app.qc_sources(dialog);
    let (choice, source) = dialog.selected_source(&sources).unwrap();
    assert_eq!(choice.index, 1);
    assert_eq!(
        dialog.electronic_state_warning(Some(source)).as_deref(),
        Some("This geometry was calculated with charge -2 and multiplicity 3.")
    );
    let optimized = sources[0].0.clone();
    drop(sources);

    send(&mut app, Action::Field(Field::Multiplicity, "1".into()));
    assert!(preview(&app).unwrap().contains("\n0 1\n"));
    send(&mut app, Action::Program(Program::Xyz));
    let xyz = qc_input::parse_xyz(&preview(&app).unwrap()).unwrap();
    let expected = [(7, [0., 0., 0.]), (8, [1.4, 0.8, 0.1]), (1, [-0.8, 0., 0.])];
    assert_eq!(xyz.numbers.len(), expected.len());
    for ((number, xyz), (element, position)) in xyz
        .numbers
        .into_iter()
        .zip(xyz.positions_angstrom)
        .zip(expected)
    {
        assert_eq!(number, element);
        for (actual, expected) in xyz.into_iter().zip(position) {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        }
    }
    send(&mut app, Action::Source(optimized));
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(preview(&app).unwrap().contains("\n0 1\n"));
}

#[test]
fn xyz_ignores_the_fields_it_disables() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    send(&mut app, Action::Field(Field::Cores, String::new()));
    send(&mut app, Action::Field(Field::Charge, "-".into()));
    send(&mut app, Action::Program(Program::Xyz));
    assert!(preview(&app).unwrap().starts_with("5\n"));
}

#[test]
fn drawn_isotopes_reach_the_writer_warning() {
    let (mut app, atoms) = ethanol();
    let carbon = app
        .tab
        .doc
        .atoms
        .iter_mut()
        .find(|a| a.id == atoms[0])
        .unwrap();
    carbon.isotope = 13;
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    // Gaussian writes the isotope (`C(Iso=13)`); ORCA warns that it does not.
    let warnings = app.qc_output().unwrap().warnings;
    assert!(
        !warnings
            .iter()
            .any(|warning| warning.starts_with("Isotopes"))
    );
    assert!(preview(&app).unwrap().contains("C(Iso=13)"));
    send(&mut app, Action::Program(Program::Orca));
    let warnings = app.qc_output().unwrap().warnings;
    assert!(
        warnings.contains(&"Isotopes are not written; set them in ORCA if you need them.".into())
    );
}

#[test]
fn switching_tabs_closes_the_dialog() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    let _ = app.update(Message::New);
    assert!(app.qc_export.is_none());
}

#[test]
fn a_selection_across_molecules_opens_nothing_even_with_one_model() {
    let (mut app, atoms) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    send(&mut app, Action::Close);
    let water = app.tab.doc.atoms.last().unwrap().id;
    app.tab.selected = vec![atoms[0], water];
    send(&mut app, Action::Open);
    assert!(app.qc_export.is_none());
}

#[test]
fn charge_follows_the_drawing_after_the_model_was_made() {
    let (mut app, atoms) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    send(&mut app, Action::Close);
    let oxygen = app
        .tab
        .doc
        .atoms
        .iter_mut()
        .find(|a| a.id == atoms[2])
        .unwrap();
    oxygen.charge = -1;
    app.tab.revision += 1;
    app.tab.selected = vec![atoms[0]];
    send(&mut app, Action::Open);
    assert_eq!(app.qc_export.as_ref().unwrap().charge, "-1");
    send(&mut app, Action::Update);
    finish_model(&mut app);
    assert!(
        preview(&app)
            .unwrap_err()
            .contains("do not fit 23 electrons")
    );
    send(&mut app, Action::Field(Field::Multiplicity, "2".into()));
    assert!(preview(&app).unwrap().contains("\n-1 2\n"));
}

#[test]
fn a_stale_model_is_not_written_until_updated() {
    let (mut app, atoms) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    send(&mut app, Action::Close);
    let doc = &mut app.tab.doc;
    let added = doc.add_atom("C", Point::new(108., -21.));
    doc.add_bond(atoms[2], added, 1, "plain");
    // An edit moves the revision, which the staleness cache is keyed by.
    app.tab.revision += 1;
    app.tab.selected = vec![atoms[0]];
    send(&mut app, Action::Open);
    assert_eq!(
        preview(&app),
        Err("The drawing changed since this 3D model was made: update the model first.".into())
    );
    send(&mut app, Action::Update);
    finish_model(&mut app);
    assert!(preview(&app).unwrap().starts_with("%nprocshared"));
}

#[test]
fn an_earlier_dialogs_save_receipt_leaves_the_open_dialog_alone() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    let first = app.qc_export.as_ref().unwrap().id;
    send(&mut app, Action::Close);
    send(&mut app, Action::Open);
    send(&mut app, Action::Field(Field::Title, "typed".into()));
    send(&mut app, Action::Saved(first, Err("disk full".into())));
    assert_eq!(app.qc_export.as_ref().unwrap().title, "typed");
    assert_eq!((app.status.as_str(), app.error), ("disk full", true));
    send(
        &mut app,
        Action::Saved(first, Ok(Some("/tmp/old.gjf".into()))),
    );
    assert_eq!(app.qc_export.as_ref().unwrap().title, "typed");
    assert_eq!(app.status, "Saved /tmp/old.gjf");
    let current = app.qc_export.as_ref().unwrap().id;
    send(
        &mut app,
        Action::Saved(current, Ok(Some("/tmp/x.gjf".into()))),
    );
    let dialog = app.qc_export.as_ref().unwrap();
    assert!(dialog.saved);
    assert_eq!(
        dialog.message,
        "Saved x.gjf · choose another program or Close"
    );
    assert_eq!(app.status, "Saved /tmp/x.gjf");
    send(&mut app, Action::Close);
    assert!(app.qc_export.is_none());
}

#[test]
fn a_hidden_irc_field_does_not_block_other_tasks() {
    let (mut app, _) = ethanol();
    send(&mut app, Action::Open);
    send(&mut app, Action::Generate);
    finish_model(&mut app);
    send(&mut app, Action::Field(Field::IrcPoints, String::new()));
    assert!(preview(&app).is_ok());
    send(&mut app, Action::Job(Job::Irc));
    assert_eq!(
        preview(&app),
        Err("IRC points must be a whole number.".into())
    );
}

#[test]
fn excited_states_task_applies_the_default_level_and_keeps_user_edits() {
    for program in [Program::Gaussian, Program::Orca] {
        let mut app = model_dialog();
        send(&mut app, Action::Program(program));
        send(&mut app, Action::Solvation(Solvation::Cpcm(Solvent::Water)));
        send(&mut app, Action::Job(Job::ExcitedStates));
        let text = preview(&app).unwrap();
        let (method, roots) = if program == Program::Gaussian {
            ("CAM-B3LYP/Def2TZVP", "TD=(NStates=10)")
        } else {
            ("CAM-B3LYP def2-TZVP", "NRoots 10")
        };
        assert!(text.contains(method), "{text}");
        assert!(text.contains(roots), "{text}");
        assert!(text.contains("Water"), "{text}");

        send(&mut app, Action::Job(Job::SinglePoint));
        send(&mut app, Action::Field(Field::Method, "CAM-B3LYP".into()));
        send(&mut app, Action::Field(Field::Basis, "6-31G(d)".into()));
        send(&mut app, Action::Job(Job::ExcitedStates));
        let text = preview(&app).unwrap();
        assert!(
            text.contains("CAM-B3LYP") && text.contains("6-31G(d)"),
            "{text}"
        );
        assert!(text.contains(roots), "{text}");
    }
}

#[test]
fn switching_programs_clears_template_extras_and_warns_on_typed_orca_syntax() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    let template = qc_input::recommended_templates(Program::Orca)
        .into_iter()
        .find(|template| template.job == Job::ExcitedStates)
        .unwrap();
    send(&mut app, Action::Template(Choice(template)));
    assert!(preview(&app).unwrap().contains("def2/J RIJCOSX"));
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(!preview(&app).unwrap().contains("RIJCOSX"));
    assert!(app.qc_export.as_ref().unwrap().message.contains("Extra"));

    send(&mut app, Action::Program(Program::Orca));
    send(
        &mut app,
        Action::Field(Field::Extra, "def2/J RIJCOSX".into()),
    );
    send(&mut app, Action::Program(Program::Gaussian));
    assert_eq!(app.qc_export.as_ref().unwrap().extra, "def2/J RIJCOSX");
    assert!(
        app.qc_output()
            .unwrap()
            .warnings
            .iter()
            .any(|note| note.contains("RIJCOSX"))
    );
}

#[test]
fn switching_programs_clears_orca_refinement_template_keywords() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    let template = qc_input::recommended_templates(Program::Orca)
        .into_iter()
        .find(|template| template.job == Job::TwoLevel)
        .unwrap();
    send(&mut app, Action::Template(Choice(template)));
    assert!(
        app.qc_export
            .as_ref()
            .unwrap()
            .refinement
            .extra
            .contains("RIJCOSX")
    );
    send(&mut app, Action::Field(Field::Method, "HF".into()));
    send(&mut app, Action::Field(Field::Basis, "def2-SVP".into()));
    send(
        &mut app,
        Action::Field(Field::RefinementMethod, "PBE0".into()),
    );
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(!preview(&app).unwrap().contains("RIJCOSX"));
    assert!(app.qc_export.as_ref().unwrap().message.contains("Extra"));

    send(&mut app, Action::Program(Program::Orca));
    send(
        &mut app,
        Action::Field(Field::RefinementExtra, "def2/J RIJCOSX".into()),
    );
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(
        app.qc_output()
            .unwrap()
            .warnings
            .iter()
            .any(|note| note.starts_with("Refine energy ·") && note.contains("RIJCOSX"))
    );
}

#[test]
fn switching_b3lyp_explains_the_spelling_and_offers_a_gaussian_fix() {
    let mut app = model_dialog();
    send(&mut app, Action::Program(Program::Orca));
    assert!(app.qc_export.as_ref().unwrap().message.contains("B3LYP/G"));
    assert!(preview(&app).unwrap().contains("B3LYP/G D3BJ"));
    send(&mut app, Action::Field(Field::Method, "B3LYP".into()));
    send(&mut app, Action::Program(Program::Gaussian));
    assert!(preview(&app).unwrap_err().contains("VWN3"));
    let field = app
        .qc_export
        .as_ref()
        .unwrap()
        .gaussian_b3lyp_fix()
        .unwrap();
    send(&mut app, Action::Field(field, GAUSSIAN_B3LYP_D3BJ.into()));
    assert!(
        preview(&app)
            .unwrap()
            .contains("B3LYP/Def2SVP EmpiricalDispersion=GD3BJ")
    );
}

#[test]
fn only_flexible_or_ionizable_molecules_get_the_geometry_hint() {
    for (atoms, bonds, expected) in [
        (&["C", "C", "O"][..], &[(0, 1, 1), (1, 2, 1)][..], None),
        (
            &["C", "C", "C", "C"][..],
            &[(0, 1, 1), (1, 2, 1), (2, 3, 1)][..],
            Some("Compare conformers."),
        ),
        (
            &["C", "C", "C", "C"][..],
            &[(0, 1, 1), (1, 2, 1), (2, 3, 1), (3, 0, 1)][..],
            None,
        ),
        (
            &["C", "C", "O", "O"][..],
            &[(0, 1, 1), (1, 2, 1), (1, 3, 2)][..],
            Some("Compare plausible protonation states."),
        ),
        (
            &["C", "C", "O", "N"][..],
            &[(0, 1, 1), (1, 2, 2), (1, 3, 1)][..],
            None,
        ),
    ] {
        let (mut app, _) = App::new();
        let doc = &mut app.tab.doc;
        let ids: Vec<_> = atoms
            .iter()
            .map(|element| doc.add_atom(element, Point::default()))
            .collect();
        for &(a, b, order) in bonds {
            doc.add_bond(ids[a], ids[b], order, "plain");
        }
        assert_eq!(
            conformer_protomer_hint(doc, &ids),
            expected,
            "{atoms:?} {bonds:?}"
        );
    }
}

#[test]
fn wave_zero_switching_to_gamess_maps_def2_svp() {
    let mut app = model_dialog();
    assert_eq!(app.qc_export.as_ref().unwrap().basis, "def2-SVP");
    send(&mut app, Action::Program(Program::Gamess));
    assert_eq!(app.qc_export.as_ref().unwrap().basis, "6-31G(d)");
    assert!(preview(&app).unwrap().contains("GBASIS=N31"));
}

#[tokio::test]
async fn wave_zero_input_save_is_visible_when_the_dialog_opens() {
    use crate::app::drawing_polish_qa::Ui;
    for size in [crate::MIN_DESKTOP_SIZE, iced::Size::new(1024., 700.)] {
        let mut app = model_dialog();
        let _ = app.update(Message::WindowSize(size));
        let mut ui = Ui::new(size, false).await;
        let save = ui
            .semantics(&app)
            .nodes
            .into_iter()
            .find(|node| node.id == "qc-export-save")
            .expect("Save button");
        let visible = save.visible_bounds.expect("Save should be visible");
        assert!((visible.width - save.bounds.width).abs() < 0.01, "{size:?}");
        assert!(
            (visible.height - save.bounds.height).abs() < 0.01,
            "{size:?}"
        );
        assert!(save.enabled, "{size:?}");
        assert_eq!(save.name, "Save .gjf…", "{size:?}");
    }
}
