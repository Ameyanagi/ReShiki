use super::*;
use crate::app::{App, Message, Pending, inline_text};
use crate::session::Binding;
use reshiki::document::{Document, Point};
use rfd::MessageDialogResult as Answer;

#[test]
fn save_as_formats_follow_the_preferred_chemdraw_order() {
    use crate::appearance::ChemDrawFormat;
    let codes = |chemdraw| save_formats(chemdraw).map(|(format, _)| format);
    assert_eq!(
        codes(ChemDrawFormat::Cdxml),
        ["rsk", "cdxml", "cdx", "mol", "mol2", "sdf", "pdb"]
    );
    assert_eq!(
        codes(ChemDrawFormat::Cdx),
        ["rsk", "cdx", "cdxml", "mol", "mol2", "sdf", "pdb"]
    );
    for name in [
        "water.CDXML",
        "water.cdx",
        "water.mol",
        "water.rsk",
        "water.MOL2",
        "water.Sdf",
        "water.pdb",
    ] {
        assert_eq!(
            save_as_target(std::path::Path::new(name), None),
            Ok(name.into())
        );
    }
    assert_eq!(
        save_as_target(std::path::Path::new("water"), None),
        Ok("water.rsk".into())
    );
    assert!(save_as_target(std::path::Path::new("water.svg"), None).is_err());
    for format in ["mol", "mol2", "sdf", "pdb"] {
        assert_eq!(
            save_as_target(std::path::Path::new("water.rsk"), Some(format)),
            Ok(format!("water.{format}").into())
        );
    }
}

async fn pick_save_destination(app: &mut App, destination: PathBuf) {
    use iced::futures::StreamExt;

    let _ = app.update(Message::SaveAs);
    let task = app.update(Message::SaveAsPicked(
        app.tab.id,
        app.tab.file_epoch,
        Ok(Some(destination)),
    ));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action {
            let _ = app.update(message);
        }
    }
}

#[tokio::test]
async fn save_as_structure_copies_preserves_the_working_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let drawing = dir.path().join("working.rsk");
    let (mut app, _) = App::new();
    app.tab.path = Some(drawing.clone());
    let saved = app.tab.doc.clone();
    let carbon = app.tab.doc.add_atom("C", Point::default());
    let oxygen = app.tab.doc.add_atom("O", Point::new(35., 0.));
    app.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    app.changed(saved.clone());
    let edited = app.tab.doc.clone();
    for (extension, marker) in [
        ("MOL2", "@<TRIPOS>MOLECULE"),
        ("sdf", "$$$$"),
        ("PDB", "HETATM"),
    ] {
        let path = drawing.with_extension(extension);
        assert!(kept_format(&path).is_none());
        pick_save_destination(&mut app, path.clone()).await;
        assert!(
            !app.error && app.status.contains("Structure only"),
            "{}",
            app.status
        );
        assert!(std::fs::read_to_string(&path).unwrap().contains(marker));
        assert_eq!(app.tab.doc, edited);
        assert_eq!(app.tab.saved, saved);
        assert!(app.dirty() && !app.file_io.saving);
        assert_eq!(app.drawing_save_target(false).0.as_ref(), Some(&drawing));
    }
    assert!(!drawing.exists());
}

#[tokio::test]
async fn save_as_preserves_smarts_queries_and_refuses_lossy_formats() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, _) = App::new();
    app.tab.doc = reshiki::smarts::read("[#6;R](=[#8])").unwrap();
    for extension in ["mol", "cdx", "cdxml", "mol2", "sdf", "pdb"] {
        let path = dir.path().join(format!("query.{extension}"));
        std::fs::write(&path, b"existing file").unwrap();
        pick_save_destination(&mut app, path.clone()).await;
        assert!(app.error && app.status.contains("SMARTS"), "{}", app.status);
        assert!(app.dirty() && app.tab.path.is_none() && !app.file_io.saving);
        assert_eq!(std::fs::read(&path).unwrap(), b"existing file");
    }
    let path = dir.path().join("query.rsk");
    pick_save_destination(&mut app, path.clone()).await;
    assert!(!app.error && !app.dirty(), "{}", app.status);
    let opened = Document::from_native_file(&std::fs::read(path).unwrap()).unwrap();
    assert!(opened.has_smarts());
}

const BUTANOL_ATOMS: &str = "\
        C 1.25803 -0.24884 -1.03575\n\
        C 0.71249 0.40000 0.22840\n\
        O 1.69559 0.24011 1.25103\n\
        C -0.60148 -0.22109 0.71030\n\
        C -1.75492 -0.03925 -0.26243\n\
        H 1.39531 -1.32664 -0.89494\n\
        H 2.24368 0.16273 -1.27992\n\
        H 0.59910 -0.08740 -1.89329\n\
        H 0.58481 1.47497 0.05823\n\
        H 1.36811 0.69385 2.04631\n\
        H -0.45617 -1.28893 0.91627\n\
        H -0.87532 0.22784 1.67349\n\
        H -1.90477 1.01849 -0.50054\n\
        H -1.58306 -0.58423 -1.19518\n\
        H -2.68140 -0.42161 0.17801\n";

const AMMONIUM_HYDROGENS: &str = "\
    H 10.59 0.59 0.59\n\
    H 9.41 -0.59 0.59\n\
    H 9.41 0.59 -0.59\n\
    H 10.59 -0.59 -0.59\n";

#[test]
fn adding_a_crown_drawing_to_an_xyz_frame_keeps_the_original_geometry() {
    // 12-crown-4 embedded with RDKit (seed 370) and relaxed with MMFF.
    // XYZ needs all 16 hydrogens to infer single C–C bonds.
    let xyz = b"28
12-crown-4
C -1.25567 -1.64793 -0.26708
C -0.26976 -2.53091  0.50652
O  0.73205 -1.74698  1.16628
C  1.81463 -1.36987  0.31137
C  2.39250 -0.02664  0.77141
O  1.47112  1.05260  0.57914
C  1.43035  1.54315 -0.76139
C  0.16021  2.37042 -0.97112
O -0.98475  1.51162 -1.06491
C -1.69352  1.41065  0.17842
C -2.67731  0.23707  0.12769
O -2.09703 -0.95820  0.66070
H -0.71640 -0.94561 -0.90559
H -1.89773 -2.27342 -0.89587
H  0.20859 -3.26251 -0.15447
H -0.80482 -3.07786  1.28984
H  2.58258 -2.14657  0.39006
H  1.49112 -1.31596 -0.73179
H  2.59662 -0.07077  1.84635
H  3.33346  0.19358  0.25493
H  2.31331  2.17117 -0.91944
H  1.44652  0.71716 -1.47881
H  0.23539  2.89303 -1.93009
H  0.02622  3.11963 -0.18217
H -2.25027  2.34544  0.30578
H -1.00031  1.28594  1.01608
H -3.06187  0.05453 -0.88209
H -3.52523  0.46727  0.78092
";
    let mut file = reshiki::qcread::read("crown.xyz", xyz).unwrap();
    let original: Vec<_> = file.jobs[0].steps[0]
        .frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|v| v as f32))
        .collect();
    let Prepared::Records(batch) = prepare_qc_drawing(file.clone(), 0, None, true).unwrap() else {
        panic!("expected XYZ coordinates");
    };
    let drawing = &batch.drawings[0];
    assert_eq!(drawing.models[0].display, reshiki::models3d::Display::Both);
    assert_eq!(drawing.models[0].frame_positions(), original);
    assert_eq!(drawing.bonds.len(), 28);
    assert!(drawing.bonds.iter().all(|bond| bond.order == 1));
    // Keeping the explicit hydrogens uses the CoordGen contour. The
    // regular Native dodecagon would have six equal diameters.
    let diameter = |i: usize| {
        drawing.atoms[i]
            .position
            .distance(drawing.atoms[i + 6].position)
    };
    assert!((1..6).any(|i| (diameter(i) - diameter(0)).abs() > 1.));

    // When a calculation output folds the H atoms into its model, the
    // bare crown can be made symmetric without changing the saved frame.
    file.format = reshiki::qcread::Format::OrcaOutput;
    let Prepared::Calculation(batch) = prepare_qc_drawing(file, 0, None, true).unwrap() else {
        panic!("expected a calculation output");
    };
    let drawing = &batch.drawings[0];
    assert_eq!(drawing.models[0].frame_positions(), original);
    assert_eq!(drawing.models[0].hydrogens.len(), 16);
    assert_eq!(drawing.bonds.len(), 12);
    // The new 2D layout has four equal bridges, each outside the oxygen square.
    let p = |i: usize| drawing.atoms[i].position;
    let center = p(2).lerp(p(8), 0.5);
    let radius = center.distance(p(2));
    for i in 0..12 {
        if drawing.atoms[i].element == "O" {
            assert!((center.distance(p(i)) - radius).abs() < 0.001);
        } else {
            assert!(center.distance(p(i)) > radius + 1.);
        }
    }
}

#[test]
fn calculation_output_draws_the_wedge_from_2_butanol_geometry() {
    use reshiki::chemistry::document::{for_drawing, prepare};
    use reshiki::qcread::{self, Format};

    // An S-2-butanol conformer with all ten hydrogens, followed by its mirror.
    let xyz = format!("15\n2-butanol\n{BUTANOL_ATOMS}");
    let mut file = qcread::read("butanol.xyz", xyz.as_bytes()).unwrap();
    file.format = Format::OrcaOutput;
    for expected in ["S", "R"] {
        let frame = &file.jobs[0].steps[0].frame;
        let Prepared::Calculation(batch) = prepare_qc_drawing(file.clone(), 0, None, true).unwrap()
        else {
            panic!("expected a calculation output");
        };
        let mut doc = batch.drawings.into_iter().next().unwrap();
        assert_eq!(doc.atoms.len(), 5);
        assert_eq!(doc.models[0].hydrogens.len(), 10);
        assert_eq!(
            doc.models[0].frame_positions(),
            frame
                .positions_angstrom
                .iter()
                .map(|p| p.map(|v| v as f32))
                .collect::<Vec<_>>()
        );
        let centre = doc.atoms[1].id;
        assert!(
            doc.bonds
                .iter()
                .any(|bond| bond.a == centre && matches!(bond.display.as_str(), "wedge" | "hash"))
        );
        // Read only the visible wedge, without the stored winding or label.
        doc.atoms[1].stereo = None;
        doc.atoms[1].cip_label = None;
        let drawing = for_drawing(&prepare(&doc).unwrap(), &doc).unwrap();
        assert_eq!(
            drawing.labels().unwrap().atoms[1].as_deref(),
            Some(expected)
        );
        for point in &mut file.jobs[0].steps[0].frame.positions_angstrom {
            point[2] = -point[2];
        }
    }
}

#[test]
fn calculation_output_perceives_butanol_stereo_beside_unsupported_ammonium() {
    use reshiki::chemistry::document::{for_drawing, prepare};
    use reshiki::qcread::{self, Format};

    // Interleave the first butanol atom with the ammonium atoms to exercise
    // both component index mapping and the original 3D frame order.
    let (first, rest) = BUTANOL_ATOMS.split_once('\n').unwrap();
    let xyz = format!("20\ncharge=1 mult=1\nN 10 0 0\n{first}\n{AMMONIUM_HYDROGENS}{rest}");
    let mut file = qcread::read("butanol-ammonium.xyz", xyz.as_bytes()).unwrap();
    file.format = Format::OrcaOutput;
    let frame = &file.jobs[0].steps[0].frame;
    assert_eq!(frame.charge, 1);
    let positions: Vec<_> = frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|v| v as f32))
        .collect();
    for add_2d in [false, true] {
        let Prepared::Calculation(batch) =
            prepare_qc_drawing(file.clone(), 0, None, add_2d).unwrap()
        else {
            panic!("expected a calculation output");
        };
        let mut doc = batch.drawings.into_iter().next().unwrap();
        assert_eq!(doc.atoms.len(), 6);
        assert_eq!(doc.models[0].hydrogens.len(), 14);
        assert_eq!(doc.models[0].frame_positions(), positions);
        let nitrogen = &doc.atoms[0];
        assert_eq!(nitrogen.element, "N");
        assert_eq!(nitrogen.charge, 0);
        assert_eq!(nitrogen.explicit_h, 4);
        assert!(prepare(&doc).is_err());
        let centre = doc.atoms[2].id;
        assert!(doc.atoms[2].stereo.is_some());
        assert!(
            doc.bonds
                .iter()
                .any(|b| b.a == centre && matches!(b.display.as_str(), "wedge" | "hash"))
        );

        // Recover S from the visible wedge on the supported fragment alone.
        doc.atoms.remove(0);
        doc.models.clear();
        doc.atoms[1].stereo = None;
        doc.atoms[1].cip_label = None;
        let drawing = for_drawing(&prepare(&doc).unwrap(), &doc).unwrap();
        assert_eq!(drawing.labels().unwrap().atoms[1].as_deref(), Some("S"));
    }
}

#[test]
fn calculation_output_leaves_pyramidalized_square_planar_complex_unwedged() {
    use reshiki::qcread::{self, Format};

    let xyz = "5\nplatinum tetrahalide\n\
        Pt 0 0 0.05\n\
        F 1.94 0 0\n\
        Cl 0 2.30 0\n\
        Br -2.44 0 0\n\
        I 0 -2.59 0\n";
    let mut file = qcread::read("platinum.xyz", xyz.as_bytes()).unwrap();
    file.format = Format::OrcaOutput;
    for add_2d in [false, true] {
        let Prepared::Calculation(batch) =
            prepare_qc_drawing(file.clone(), 0, None, add_2d).unwrap()
        else {
            panic!("expected a calculation output");
        };
        let doc = &batch.drawings[0];
        let platinum = &doc.atoms[0];
        assert_eq!(platinum.element, "Pt");
        assert_eq!(
            doc.bonds
                .iter()
                .filter(|b| b.a == platinum.id || b.b == platinum.id)
                .count(),
            4
        );
        assert!(platinum.stereo.is_none());
        assert!(
            doc.bonds
                .iter()
                .all(|b| !matches!(b.display.as_str(), "wedge" | "hash"))
        );
    }
}

#[test]
fn calculation_output_wedges_tetrahedral_tin() {
    use reshiki::qcread::{self, Format};

    let xyz = "5\ntin tetrahalide\n\
        Sn 0 0 0\n\
        F 1.13 1.13 1.13\n\
        Cl -1.36 -1.36 1.36\n\
        Br -1.44 1.44 -1.44\n\
        I 1.57 -1.57 -1.57\n";
    let mut file = qcread::read("tin.xyz", xyz.as_bytes()).unwrap();
    file.format = Format::OrcaOutput;
    let Prepared::Calculation(batch) = prepare_qc_drawing(file, 0, None, true).unwrap() else {
        panic!("expected a calculation output");
    };
    let doc = &batch.drawings[0];
    let tin = &doc.atoms[0];
    assert!(tin.stereo.is_some());
    assert!(
        doc.bonds
            .iter()
            .any(|b| b.a == tin.id && matches!(b.display.as_str(), "wedge" | "hash"))
    );
}

#[test]
fn calculation_output_leaves_seesaw_sulfur_unwedged() {
    use reshiki::qcread::{self, Format};

    for (name, f, i) in [
        ("axial", "0 0 1.65", "0 0 -2.45"),
        ("distorted", "-0.10 -0.19 1.65", "-0.12 -0.28 -2.45"),
    ] {
        // The first three ligands span a nonzero volume about sulfur.
        let xyz = format!(
            "5\nseesaw sulfur\n\
            S 0 0 0\n\
            F {f}\n\
            Cl 2.05 0 0\n\
            Br -1.10 1.90 0\n\
            I {i}\n"
        );
        let mut file = qcread::read("sulfur.xyz", xyz.as_bytes()).unwrap();
        file.format = Format::OrcaOutput;
        let Prepared::Calculation(batch) = prepare_qc_drawing(file, 0, None, true).unwrap() else {
            panic!("expected a calculation output");
        };
        let doc = &batch.drawings[0];
        let sulfur = &doc.atoms[0];
        assert_eq!(
            doc.bonds
                .iter()
                .filter(|b| b.a == sulfur.id || b.b == sulfur.id)
                .count(),
            4,
            "{name} seesaw"
        );
        assert!(sulfur.stereo.is_none(), "{name} seesaw");
        assert!(
            doc.bonds
                .iter()
                .all(|b| !matches!(b.display.as_str(), "wedge" | "hash")),
            "{name} seesaw"
        );
    }
}

#[test]
fn calculation_output_leaves_inverted_propellane_bridgeheads_unwedged() {
    use reshiki::qcread::{self, Format};

    // C123C([12CH2]1)([13CH2]2)[14CH2]3 with explicit H, embedded with
    // RDKit ETKDGv3 (seed 12345) and optimized with MMFF94.
    let xyz = "11\n[1.1.1]propellane isotopologue\n\
        C 0.07807 -0.10206 -0.75945\n\
        C -0.07807 0.10206 0.75945\n\
        12C 1.22660 -0.31151 0.16796\n\
        13C -0.89857 -0.90636 0.02943\n\
        14C -0.32803 1.21787 -0.19739\n\
        H 1.58905 -1.32150 0.34096\n\
        H 2.05066 0.39716 0.15745\n\
        H -1.96207 -0.72605 -0.10415\n\
        H -0.70427 -1.96343 0.19146\n\
        H 0.37302 2.04755 -0.23684\n\
        H -1.34639 1.56628 -0.34889\n";
    let mut file = qcread::read("propellane.xyz", xyz.as_bytes()).unwrap();
    file.format = Format::OrcaOutput;
    let Prepared::Calculation(batch) = prepare_qc_drawing(file, 0, None, true).unwrap() else {
        panic!("expected a calculation output");
    };
    let doc = &batch.drawings[0];
    assert_eq!(
        doc.atoms.iter().map(|a| a.isotope).collect::<Vec<_>>(),
        [0, 0, 12, 13, 14]
    );
    assert_eq!(doc.models[0].hydrogens.len(), 6);
    assert_eq!(doc.bonds.len(), 7);
    // Their winding would depend on the file's atom order, so the import
    // draws them without stereo rather than risk the wrong configuration.
    for bridgehead in &doc.atoms[..2] {
        assert!(bridgehead.stereo.is_none());
    }
    assert!(
        doc.bonds
            .iter()
            .all(|b| !matches!(b.display.as_str(), "wedge" | "hash"))
    );
}

#[test]
fn calculation_output_retains_alkene_geometry_when_hydrogens_fold() {
    use reshiki::qcread::{self, Format};

    // E-2-butene with its double bond inclined to the input coordinate plane.
    let atoms = "\
        C 1.93881 0.08271 -0.19188\n\
        C 0.53485 0.30156 0.27016\n\
        C -0.53485 -0.30156 -0.27017\n\
        C -1.93881 -0.08271 0.19188\n\
        H 1.99548 -0.62717 -1.02310\n\
        H 2.37417 1.03072 -0.52222\n\
        H 2.54540 -0.30653 0.63149\n\
        H 0.40429 0.99746 1.09615\n\
        H -0.40429 -0.99746 -1.09615\n\
        H -2.37417 -1.03072 0.52221\n\
        H -1.99548 0.62717 1.02311\n\
        H -2.54540 0.30653 -0.63148\n";
    for (xyz, offset, hydrogens) in [
        (format!("12\n2-butene\n{atoms}"), 0, 8),
        (
            format!("17\ncharge=1 mult=1\nN 10 0 0\n{AMMONIUM_HYDROGENS}{atoms}"),
            1,
            12,
        ),
    ] {
        let mut file = qcread::read("butene.xyz", xyz.as_bytes()).unwrap();
        file.format = Format::OrcaOutput;
        let Prepared::Calculation(batch) = prepare_qc_drawing(file, 0, None, true).unwrap() else {
            panic!("expected a calculation output");
        };
        let doc = batch.drawings.into_iter().next().unwrap();
        assert_eq!(doc.atoms.len(), offset + 4);
        assert_eq!(doc.models[0].hydrogens.len(), hydrogens);
        let bond = doc.bonds.iter().find(|bond| bond.order == 2).unwrap();
        assert!(matches!(bond.stereo.as_deref(), Some("e" | "trans")));
        assert_eq!(
            bond.stereo_atoms,
            [doc.atoms[offset].id, doc.atoms[offset + 3].id]
        );
    }
}

#[test]
fn each_office_host_selects_its_save_backend() {
    for (host, expected) in [
        (None, SaveBackend::Atomic),
        (Some(Host::Office), SaveBackend::OfficeOle),
        (Some(Host::LibreOffice), SaveBackend::LibreOfficeRetry),
        (Some(Host::Microsoft365), SaveBackend::Addin),
    ] {
        assert_eq!(save_backend(host), expected);
    }
}

fn prepared() -> Opened {
    let mut document = Document::default();
    document.add_atom("O", Point::default());
    Some((
        "oxygen.rsk".into(),
        Ok(Prepared::Native(Box::new(document), None)),
    ))
}

#[test]
fn native_open_names_results_and_counts_outdated_results_and_models() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    use reshiki::{qcdata, science};

    fn attach(doc: &mut Document, atom: u64) {
        let launch = science::launch(doc, atom, 0, 1).unwrap();
        let result: qcdata::CalcResult = serde_json::from_value(serde_json::json!({
            "frame": launch.frame.hash(),
            "task": "energy",
            "settings": {"imported": {}},
            "provenance": {
                "program": "test",
                "source": {"imported": {"format": "test", "file_name": "water.out", "job": 0}}
            },
            "status": "converged",
            "energy_hartree": -75.0
        }))
        .unwrap();
        science::attach(doc, &launch, vec![], result).unwrap();
    }

    let path = std::path::Path::new("drawings/water.rsk");
    let mut doc = Document::default();
    assert!(opened_results_status(path, &doc).is_none());
    let atoms = [0., 150.].map(|x| {
        let id = doc.add_atom("O", Point::new(x, 0.));
        doc.models.push(Model3d::new(
            &doc,
            vec![Placed { id, xyz: [0.; 3] }],
            vec![],
            ForceField::Mmff94s,
        ));
        id
    });
    attach(&mut doc, atoms[0]);
    assert_eq!(
        opened_results_status(path, &doc).as_deref(),
        Some("Opened water.rsk · 1 calculation result")
    );
    let mut outdated = doc.clone();
    outdated.atom_mut(atoms[1]).unwrap().charge = -1;
    assert_eq!(
        opened_results_status(path, &outdated).as_deref(),
        Some("Opened water.rsk · 1 calculation result · 1 outdated 3D model · drawing changed")
    );
    attach(&mut doc, atoms[0]);
    assert_eq!(
        opened_results_status(path, &doc).as_deref(),
        Some("Opened water.rsk · 2 calculation results")
    );
    attach(&mut doc, atoms[1]);
    doc.atom_mut(atoms[0]).unwrap().charge = -1;
    assert_eq!(doc.science.attachments.len(), 2);
    let (mut app, _) = App::new();
    let _ = app.file_prepared(Some((
        path.into(),
        Ok(Prepared::Native(Box::new(doc.clone()), None)),
    )));
    assert_eq!(
        app.status,
        "Opened water.rsk · 3 calculation results (2 outdated) · 1 outdated 3D model · drawing changed"
    );
    doc.atom_mut(atoms[1]).unwrap().charge = -1;
    assert_eq!(
        opened_results_status(path, &doc).as_deref(),
        Some(
            "Opened water.rsk · 3 calculation results (3 outdated) · 2 outdated 3D models · drawing changed"
        )
    );
}

#[test]
fn native_open_reports_outdated_models_without_calculation_results() {
    use reshiki::models3d::{ForceField, Model3d, Placed};

    let path = std::path::Path::new("drawings/x.rsk");
    let mut doc = Document::default();
    let id = doc.add_atom("O", Point::default());
    doc.models.push(Model3d::new(
        &doc,
        vec![Placed { id, xyz: [0.; 3] }],
        vec![],
        ForceField::Mmff94s,
    ));
    assert!(opened_results_status(path, &doc).is_none());
    doc.atom_mut(id).unwrap().charge = -1;
    let (mut app, _) = App::new();
    let _ = app.file_prepared(Some((
        path.into(),
        Ok(Prepared::Native(Box::new(doc), None)),
    )));
    assert_eq!(
        app.status,
        "Opened x.rsk · 1 outdated 3D model · drawing changed"
    );
}

fn png() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(3, 2)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[tokio::test]
async fn editable_png_opens_as_an_untitled_drawing_with_native_save_target() -> Result<(), String> {
    let mut drawing = Document::default();
    drawing.add_atom("O", Point::default());
    let contents = reshiki::payload::embed("png", png(), &reshiki::payload::encode(&drawing)?)?;
    let path = PathBuf::from("images/oxygen.PNG");
    let opened = prepare_contents(path.clone(), Ok(contents.clone())).await;
    assert!(matches!(&opened, Some((_, Ok(Prepared::Picture(_, None))))));
    let (mut app, _) = App::new();
    app.cancel_engine_job();
    app.tab.busy = false;
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::default());
    app.changed(before);
    let kept = app.tab.doc.clone();
    let _ = app.update(Message::FilePrepared(opened));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc, drawing);
    assert_eq!(app.tab.name(), "oxygen");
    assert!(app.tab.path.is_none() && app.dirty());
    assert_eq!(app.tabs.background.len(), 1);
    assert_eq!(app.tabs.background[0].doc, kept);
    assert_eq!(app.drawing_save_target(false), (None, "oxygen.rsk".into()));
    assert_eq!(app.status, "Opened the editable drawing from oxygen.PNG");
    // Opening the same PNG again is another editable import, not a saved-file duplicate.
    let _ = app.update(Message::FilePrepared(
        prepare_contents(path, Ok(contents)).await,
    ));
    assert_eq!(app.tabs.background.len(), 2);
    assert!(app.strip().all(|tab| tab.path.is_none()));
    Ok(())
}

#[test]
fn png_open_keeps_ordinary_refusal_and_opens_a_damaged_payload_as_a_picture() {
    let path = std::path::Path::new("picture.png");
    let ordinary = png();
    assert_eq!(
        prepare(path, ordinary.clone()).unwrap_err(),
        "Can't import .png"
    );
    let invalid = reshiki::payload::embed("png", ordinary, b"invalid payload").unwrap();
    let reason = reshiki::payload::read(&invalid).unwrap().unwrap_err();
    let prepared = prepare(path, invalid).unwrap();
    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(Some((path.into(), Ok(prepared)))));
    assert!(!app.error);
    assert_eq!(
        app.status,
        format!(
            "Opened picture.png as a picture: its editable drawing could not be read ({reason})"
        )
    );
    assert!(app.tab.doc.atoms.is_empty());
    assert_eq!(app.tab.doc.graphics.len(), 1);
    assert!(app.tab.doc.graphics[0].picture.is_some());
    assert!(app.tab.path.is_none());
}

#[tokio::test]
async fn vector_payloads_open_as_untitled_drawings() -> Result<(), String> {
    let mut drawing = Document::default();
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
        let path = PathBuf::from(format!("images/oxygen.{}", format.to_ascii_uppercase()));
        let opened = prepare_contents(path, Ok(contents)).await;
        assert!(matches!(&opened, Some((_, Ok(Prepared::Picture(_, None))))));
        let (mut app, _) = App::new();
        app.cancel_engine_job();
        app.tab.busy = false;
        let _ = app.update(Message::FilePrepared(opened));
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc, drawing);
        assert!(app.tab.path.is_none() && app.dirty());
        assert_eq!(app.drawing_save_target(false), (None, "oxygen.rsk".into()));
        assert_eq!(
            app.status,
            format!(
                "Opened the editable drawing from oxygen.{}",
                format.to_ascii_uppercase()
            )
        );
    }
    Ok(())
}

#[test]
fn vector_open_keeps_the_refusal_without_a_payload_and_explains_damage() -> Result<(), String> {
    for format in ["svg", "pdf"] {
        let name = format!("picture.{format}");
        let path = std::path::Path::new(&name);
        let ordinary = reshiki::export::drawing(&Document::default(), format)?;
        assert_eq!(
            prepare(path, ordinary).unwrap_err(),
            format!("Can't import .{format}")
        );
        let invalid = reshiki::export::clipboard_figure_with_drawing(
            &Document::default(),
            format,
            reshiki::export::Background::Transparent,
            reshiki::style::DEFAULT.png_dpi,
            Some(b"invalid payload"),
        )?
        .bytes;
        let reason = reshiki::payload::read(&invalid).unwrap().unwrap_err();
        assert_eq!(
            prepare(path, invalid).unwrap_err(),
            format!(
                "This {} carries a ReShiki drawing that could not be read: {reason}",
                format.to_ascii_uppercase()
            )
        );
    }
    Ok(())
}

#[test]
fn opening_takes_an_empty_tab_and_keeps_edited_and_drafting_tabs() {
    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(prepared()));
    assert!(
        app.tabs.background.is_empty(),
        "The empty startup tab is reused"
    );
    assert_eq!(app.tab.path, Some("oxygen.rsk".into()));
    for inline in [false, true] {
        let (mut app, _) = App::new();
        if inline {
            let _ = app.inline_action(inline_text::Action::Begin(None, Point::default()));
        } else {
            let before = app.tab.doc.clone();
            app.tab.doc.add_atom("N", Point::default());
            app.changed(before);
        }
        let expected = app.tab.doc.clone();
        let _ = app.update(Message::FilePrepared(prepared()));
        assert_eq!(app.tab.path, Some("oxygen.rsk".into()));
        assert!(!app.error);
        let [kept] = app.tabs.background.as_slice() else {
            panic!("One tab behind the opened file");
        };
        assert_eq!(kept.doc, expected);
        assert_eq!(kept.inline_text.is_some(), inline);
        assert!(kept.path.is_none());
    }
}

#[test]
fn open_errors_and_files_already_open_add_no_tab() {
    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(prepared()));
    let _ = app.update(Message::New);
    assert_eq!(app.tabs.active, 1);
    let _ = app.update(Message::FilePrepared(Some((
        "old.rsk".into(),
        Err("Old error".into()),
    ))));
    assert!(app.error && app.status == "Old error");
    let _ = app.update(Message::FilePrepared(prepared()));
    assert_eq!(app.strip().count(), 2);
    assert_eq!(app.tabs.active, 0, "The open file's tab comes to the front");
    assert_eq!(app.status, "oxygen.rsk is already open");
}

#[test]
fn native_worker_rejects_invalid_drawing_and_preserves_import_format() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (_, invalid) = runtime
        .block_on(prepare_contents("bad.rsk".into(), Ok(b"not JSON".to_vec())))
        .unwrap();
    assert!(invalid.unwrap_err().contains("Could not open document"));
    let (_, imported) = runtime
        .block_on(prepare_contents(
            "example.CDXML".into(),
            Ok(b"<CDXML/>".to_vec()),
        ))
        .unwrap();
    assert!(
        matches!(imported.unwrap(), Prepared::Import { format: "cdxml", contents, .. } if contents == "<CDXML/>")
    );
    let (_, cif) = runtime
        .block_on(prepare_contents(
            "nacl.CIF".into(),
            Ok(include_bytes!("../../../tests/fixtures/crystal/nacl.cif").to_vec()),
        ))
        .unwrap();
    assert!(matches!(cif.unwrap(), Prepared::Cif(_)));
    for (name, expected) in [
        ("ligand.pdb", "pdb"),
        ("POSCAR", "poscar"),
        ("CONTCAR", "poscar"),
        ("rutile.vasp", "poscar"),
        ("water.xyz", "xyz"),
        ("si.extxyz", "xyz"),
    ] {
        let (_, crystal) = runtime
            .block_on(prepare_contents(name.into(), Ok(b"text".to_vec())))
            .unwrap();
        assert!(
            matches!(crystal.unwrap(), Prepared::Import { format, .. } if format == expected),
            "{name}"
        );
    }
}

#[test]
fn native_open_raises_old_versions_and_clears_computed_labels() {
    let mut document = Document::default();
    let carbon = document.add_atom("C", Point::default());
    let oxygen = document.add_atom("O", Point::new(42., 0.));
    document.add_bond(carbon, oxygen, 1, "plain");
    document.version = 14;
    for atom in &mut document.atoms {
        atom.cip_label = Some("R".into());
    }
    document.bonds[0].cip_label = Some("E".into());
    // An explicit light canvas: dark drawings before version 17 migrate to 17.
    let mut json = serde_json::to_value(&document).unwrap();
    json["canvas_theme"] = serde_json::json!("light");
    let Prepared::Native(opened, _) = prepare(
        std::path::Path::new("old.rsk"),
        serde_json::to_vec(&json).unwrap(),
    )
    .unwrap() else {
        panic!("A native drawing opens natively");
    };
    assert_eq!(opened.version, 15);
    assert!(opened.atoms.iter().all(|atom| atom.cip_label.is_none()));
    assert!(opened.bonds[0].cip_label.is_none());
    let mut expected = document;
    expected.version = 15;
    reshiki::atom_labels::clear_computed(&mut expected);
    assert_eq!(*opened, expected);
    let error = prepare(std::path::Path::new("bad.rsk"), b"not JSON".to_vec()).unwrap_err();
    assert!(error.starts_with("Could not open document: "), "{error}");
}

#[test]
fn arrow_semantics_native_open_preserves_legacy_roles_and_warns() {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        reactions::{Participant, Reaction},
    };
    for count in 0..=2 {
        let mut document = Document::default();
        for index in 0..=count + 1 {
            let preset = if index == 0 {
                Preset::Forward
            } else {
                Preset::Resonance
            };
            let atom = document.add_atom("C", Point::new(0., index as f32 * 60.));
            let arrow = document.next_id();
            document.arrows.push(Arrow::new(
                arrow,
                Point::new(80., index as f32 * 60.),
                Point::new(160., index as f32 * 60.),
                preset,
                ArrowStyle::preset(preset),
            ));
            let mut reaction = Reaction::new(arrow);
            // The final resonance arrow retains a cleared reaction record.
            if index <= count {
                reaction.reactants.push(Participant {
                    atoms: vec![atom],
                    coefficient: 1,
                });
            }
            document.reactions.push(reaction);
        }
        document.version = reshiki::document::REACTIONS;
        document.validate().unwrap();
        let path = PathBuf::from(format!("legacy-{count}.rsk"));
        let prepared = prepare(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        let (mut app, _) = App::new();
        let _ = app.update(Message::FilePrepared(Some((path, Ok(prepared)))));
        assert_eq!(app.tab.doc, document);
        assert!(!app.error && !app.dirty());
        assert_eq!(
            app.status,
            match count {
                0 => "Document opened",
                1 => "Document opened · Warning: 1 arrow has incompatible reaction roles",
                _ => "Document opened · Warning: 2 arrows have incompatible reaction roles",
            }
        );
    }
}

#[test]
fn save_dialog_answers_map_to_save_discard_and_cancel() {
    for answer in [Answer::Custom(SAVE.into()), Answer::Yes] {
        assert!(matches!(save_answer(answer), Message::Save));
    }
    for answer in [Answer::Custom(DONT_SAVE.into()), Answer::No] {
        assert!(matches!(save_answer(answer), Message::Discard));
    }
    for answer in [Answer::Custom("Cancel".into()), Answer::Cancel, Answer::Ok] {
        assert!(matches!(save_answer(answer), Message::Cancel));
    }
}

#[test]
fn saves_are_serial_and_cancelled_save_releases_pending_slot() {
    let (mut app, _) = App::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.rsk");
    app.tab.path = Some(path.clone());
    let task = app.update(Message::Save);
    assert!(task.units() > 0);
    assert!(app.file_io.saving);
    assert!(
        !path.exists(),
        "dispatch cannot perform filesystem work synchronously"
    );
    let second = app.update(Message::Save);
    assert_eq!(second.units(), 0);
    let _ = app.update(Message::Saved(
        app.tab.file_epoch,
        Box::new(app.tab.doc.clone()),
        Ok(None),
    ));
    assert!(!app.file_io.saving);
    assert!(!path.exists());
}

#[test]
fn microsoft_365_save_waits_for_receipt_and_failure_cancels_close_without_clearing_dirty() {
    let (mut app, _) = App::new();
    let path = PathBuf::from("recovery/drawing.rsk");
    app.tab.path = Some(path.clone());
    app.tab.office = Some(Binding::standalone(path, Host::Microsoft365));
    app.tab.doc.add_atom("O", Point::default());
    let snapshot = app.tab.doc.clone();
    let saved_before = app.tab.saved.clone();
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Close(None)));
    let task = app.update(Message::Save);
    assert!(task.units() > 0 && app.file_io.saving);
    assert!(app.status.contains("Waiting for Microsoft 365"));
    assert!(app.dirty());
    let _ = app.update(Message::Saved(
        app.tab.file_epoch,
        Box::new(snapshot.clone()),
        Err("Draft saved; Microsoft 365 has not confirmed the update".into()),
    ));
    assert!(app.pending.is_none() && !app.file_io.saving);
    assert_eq!(app.tab.doc, snapshot);
    assert_eq!(app.tab.saved, saved_before);
    assert!(app.dirty() && app.error);
    assert!(!app.status.contains("Drawing updated"));
}

#[test]
fn stale_save_results_preserve_the_new_documents_pending_action() {
    for result in [
        Ok(Some("old.rsk".into())),
        Ok(None),
        Err("Old failure".into()),
    ] {
        let (mut app, _) = App::new();
        let epoch = app.tab.file_epoch;
        let snapshot = app.tab.doc.clone();
        let _ = app.update(Message::Save);
        app.reset_tab();
        app.tab.doc.add_atom("O", Point::default());
        let _ = app.update(Message::Tabs(crate::app::tabs::Action::Close(None)));
        app.status = "Current drawing".into();
        let before = app.tab.doc.clone();
        let _ = app.update(Message::Saved(epoch, Box::new(snapshot), result));
        assert!(!app.file_io.saving);
        assert!(matches!(app.pending, Some(Pending::CloseTab(_))));
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.status, "Current drawing");
        assert!(!app.error && app.tab.path.is_none());
        // The outstanding dialog still answers the new drawing's request.
        let _ = app.update(Message::Discard);
        assert!(app.tab.doc.all_ids().is_empty() && app.pending.is_none());
    }
}

#[test]
fn edits_during_a_save_reopen_the_pending_dialog() {
    let (mut app, _) = App::new();
    app.tab.doc.add_atom("O", Point::default());
    let snapshot = app.tab.doc.clone();
    let _ = app.update(Message::Tabs(crate::app::tabs::Action::Close(None)));
    let _ = app.update(Message::Save);
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::new(80., 0.));
    app.changed(before);
    let edited = app.tab.doc.clone();
    let task = app.update(Message::Saved(
        app.tab.file_epoch,
        Box::new(snapshot.clone()),
        Ok(Some("drawing.rsk".into())),
    ));
    assert!(task.units() > 0, "Ask about the edits made during the save");
    assert!(matches!(app.pending, Some(Pending::CloseTab(_))));
    assert_eq!(app.tab.saved, snapshot);
    assert_eq!(app.tab.doc, edited);
    assert!(app.dirty());
    let _ = app.update(Message::Cancel);
    assert!(app.pending.is_none());
    assert_eq!(app.tab.doc, edited);
}

#[test]
fn prepare_rejects_unsupported_files_and_shows_the_reason() {
    let contents = b"caffeine\n     RDKit          2D\n\n 14 15  0  0  0  0  0  0  0  0999 V2000\n";
    for (name, expected) in [
        ("simple.sd", "Can't import .sd"),
        ("notes.txt", "Can't import .txt"),
        ("drawing", "Can't import this file"),
    ] {
        let path = std::path::Path::new(name);
        let error = prepare(path, contents.to_vec()).unwrap_err();
        assert_eq!(error, expected, "{name}");
        let (mut app, _) = App::new();
        let _ = app.update(Message::FilePrepared(Some((path.into(), Err(error)))));
        assert!(app.error);
        assert_eq!(app.status, expected, "{name}");
    }
}

#[test]
fn prepare_preserves_smiles_extensions() {
    for name in ["drawing.smi", "drawing.smiles", "drawing.SMI"] {
        assert!(
            matches!(
                prepare(std::path::Path::new(name), b"C".to_vec()).unwrap(),
                Prepared::Import { format: "smiles", contents, .. } if contents == "C"
            ),
            "{name}"
        );
    }
}

/// The CLI and app agree on molecular file extensions the app opens.
/// Crystal inputs are recognized but rejected by the CLI argument parser.
#[test]
fn cli_input_formats_match_the_app() {
    let native = Document::default().file_json().unwrap();
    for extension in [
        "rsk", "RSK", "reshiki", "moruno", "mol", "rxn", "rsmi", "cdxml", "CDXML", "cdx", "inchi",
        "smi", "smiles",
    ] {
        let path = PathBuf::from(format!("drawing.{extension}"));
        let contents = if reshiki::compatibility::is_native_extension(extension) {
            native.clone()
        } else {
            b"C".to_vec()
        };
        let chosen = match prepare(&path, contents).unwrap() {
            Prepared::Native(_, _) => "reshiki",
            Prepared::Import { format, .. } => format,
            Prepared::Picture(..) => panic!("Structure files are not pictures"),
            Prepared::Records(_) => panic!("Structure files are not SD files"),
            Prepared::Calculation(_) => panic!("Structure files are not program outputs"),
            Prepared::Cif(_) => "cif",
            Prepared::Frames(_) => panic!("One structure has one frame"),
            Prepared::Studio3d(_) | Prepared::Phase(_) => {
                panic!("2D structure formats are not 3D Studio documents")
            }
            Prepared::Gbw(_) | Prepared::Cube(_) => panic!("The structure is a coordinate file"),
        };
        assert_eq!(
            chosen,
            reshiki::cli::input_format(extension),
            "{extension:?}"
        );
    }
}

const ETHANOL: &str = include_str!("../../../tests/fixtures/ethanol.mol");
const ACETOPHENONE: &str =
    include_str!("../../../tests/fixtures/carbonyl-rotation/acetophenone.mol");

/// Opens `contents` as the file `name`, as File › Open does once it is read.
async fn open_sd_file(app: &mut App, name: &str, contents: String) {
    let opened = prepare_contents(name.into(), Ok(contents.into_bytes())).await;
    assert!(
        matches!(&opened, Some((_, Ok(Prepared::Records(_))))),
        "{opened:?}"
    );
    let _ = app.update(Message::FilePrepared(opened));
}

#[test]
fn open_names_sd_files_among_what_it_reads() {
    // A name that starts like a VASP file is still an SD file.
    for name in ["two.sdf", "two.SDF", "POSCAR_library.sdf"] {
        assert!(
            matches!(
                prepare(std::path::Path::new(name), b"\n\n\n$$$$\n".to_vec()),
                Ok(Prepared::Import { format: "sdf", .. })
            ),
            "{name}"
        );
    }
}

#[tokio::test]
async fn an_sd_file_opens_its_records_side_by_side_and_saves_as_a_drawing() {
    let (mut app, _) = App::new();
    app.cancel_engine_job();
    app.tab.busy = false;
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("N", Point::default());
    app.changed(before);
    let kept = app.tab.doc.clone();
    let sdf = format!("{ETHANOL}$$$$\n{ACETOPHENONE}>  <Name>\nacetophenone\n\n$$$$\n");
    open_sd_file(&mut app, "library/two.SDF", sdf).await;
    assert!(!app.error, "{}", app.status);
    // Ethanol's three atoms, then acetophenone's nine to their right.
    let doc = &app.tab.doc;
    assert_eq!(doc.atoms.len(), 12, "{}", app.status);
    let ids = |range: std::ops::Range<usize>| -> Vec<u64> {
        doc.atoms[range].iter().map(|atom| atom.id).collect()
    };
    let (_, ethanol) = reshiki::scene::selection_bounds(doc, &ids(0..3)).unwrap();
    let (acetophenone, _) = reshiki::scene::selection_bounds(doc, &ids(3..12)).unwrap();
    assert!(ethanol.x < acetophenone.x);
    // The drawing that was in front stays in its tab.
    assert_eq!(app.tabs.background.len(), 1);
    assert_eq!(app.tabs.background[0].doc, kept);
    // A structure copy cannot retain the record boundaries or data fields.
    // Save still asks where to keep this new drawing as a .rsk.
    assert_eq!(app.tab.name(), "two.SDF");
    assert!(app.tab.path.is_none() && app.dirty());
    assert!(kept_format(std::path::Path::new("library/two.SDF")).is_none());
    assert_eq!(app.drawing_save_target(false), (None, "two.rsk".into()));
}

#[tokio::test]
async fn an_sd_file_without_a_structure_reports_it_and_opens_nothing() {
    let (mut app, _) = App::new();
    app.cancel_engine_job();
    app.tab.busy = false;
    let before = app.tab.doc.clone();
    open_sd_file(&mut app, "empty.sdf", "\n".into()).await;
    assert!(app.error);
    assert_eq!(app.status, "Could not open empty.sdf: it has no structure");
    assert_eq!(app.tab.doc, before);
    assert!(app.tabs.background.is_empty());
}

#[test]
fn an_sd_file_with_a_record_that_does_not_fit_opens_the_rest_and_says_so() {
    let (mut app, _) = App::new();
    app.cancel_engine_job();
    app.tab.busy = false;
    let mut good = Document::default();
    good.add_atom("O", Point::default());
    // A record the drawing cannot take: two atoms share an id.
    let mut bad = good.clone();
    bad.atoms.push(bad.atoms[0].clone());
    let mut batch = crate::app::import::Batch::default();
    batch.drawings = vec![good.clone(), good, bad];
    batch.warnings = vec!["Charge ignored".into()];
    let records = Prepared::Records(Box::new(batch));
    let _ = app.update(Message::FilePrepared(Some((
        "three.sdf".into(),
        Ok(records),
    ))));
    assert_eq!(app.tab.doc.atoms.len(), 2);
    assert_eq!(
        app.status,
        "Opened 2 of 3 structures · The rest don't fit · Charge ignored"
    );
    assert!(!app.error);
    #[cfg(not(feature = "desktop-lite"))]
    assert_eq!(app.github.amber.as_deref(), Some(app.status.as_str()));
}

#[test]
fn the_first_save_of_a_chemdraw_file_names_what_keeping_the_format_loses() {
    use reshiki::formats::ChemdrawLoss;
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/chemdraw-import-corpus/supported");
    let opened = |name: &str| {
        let path = corpus.join(name);
        match prepare(&path, std::fs::read(&path).unwrap()).unwrap() {
            Prepared::Import { format, loss, .. } => {
                keep_format_text(format, loss, &Document::default())
            }
            other => panic!("{name}: {other:?}"),
        }
    };
    let unchanged = "Save as ReShiki leaves the ChemDraw file unchanged.";
    assert_eq!(
        opened("075-multischeme-4-schemes-3-steps-3.cdxml"),
        "This drawing fits in CDXML."
    );
    assert_eq!(
        opened("105-freshmix-seeded-mixed-001.cdxml"),
        format!("Keep as CDXML loses 2 pages. {unchanged}")
    );
    assert_eq!(
        opened("105-freshmix-seeded-mixed-001.cdx"),
        format!("Keep as CDX loses 2 pages. {unchanged}")
    );
    // Lossless drawing formats get an explicit fit message.
    assert_eq!(
        opened("001-molecule-chain.cdxml"),
        "This drawing fits in CDXML."
    );
    assert_eq!(
        opened("001-molecule-chain.cdx"),
        "This drawing fits in CDX."
    );
    let one = ChemdrawLoss {
        schemes: 1,
        steps: 1,
        pages: 1,
        unsupported: 0,
    };
    assert_eq!(
        keep_format_text("cdxml", one, &Document::default()),
        format!("Keep as CDXML loses 1 reaction scheme, 1 step and 1 page. {unchanged}")
    );
    assert_eq!(
        keep_format_text("mol", one, &Document::default()),
        "MOL keeps the structure only."
    );

    // Arrow links and incomplete reaction roles are lost.
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(reshiki::document::Arrow::new(
        arrow,
        Point::new(0., 0.),
        Point::new(120., 0.),
        reshiki::arrows::Preset::Forward,
        reshiki::arrows::ArrowStyle::preset(reshiki::arrows::Preset::Forward),
    ));
    let annotation = doc.next_id();
    doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: annotation,
        position: Point::new(40., -40.),
        text: "heat".into(),
        format: Default::default(),
    });
    doc.arrow_labels.push(reshiki::arrow_labels::ArrowLabel {
        arrow,
        annotation,
        side: reshiki::arrow_labels::Side::Above,
        gap: None,
    });
    assert_eq!(
        keep_format_text("cdx", ChemdrawLoss::default(), &doc),
        format!("{} {unchanged}", reshiki::arrow_labels::EXPORT_NOTICE)
    );
    doc.reactions.push(reshiki::reactions::Reaction {
        colors: None,
        arrow,
        reactants: vec![],
        products: vec![],
        agents: vec![],
        annotations: vec![],
    });
    let message = keep_format_text(
        "cdxml",
        ChemdrawLoss {
            schemes: 4,
            steps: 12,
            pages: 0,
            unsupported: 3,
        },
        &doc,
    );
    assert!(message.starts_with("Keep as CDXML loses 4 reaction schemes, 12 steps and 3 objects ReShiki draws differently or leaves out."));
    assert!(message.contains("does not retain reaction roles"));
    assert!(message.contains(reshiki::arrow_labels::EXPORT_NOTICE));
    assert!(message.ends_with(unchanged));
    let reactant = doc.add_atom("C", Point::new(-40., 0.));
    let product = doc.add_atom("O", Point::new(160., 0.));
    doc.reactions[0]
        .reactants
        .push(reshiki::reactions::Participant {
            atoms: vec![reactant],
            coefficient: 1,
        });
    doc.reactions[0]
        .products
        .push(reshiki::reactions::Participant {
            atoms: vec![product],
            coefficient: 1,
        });
    assert_eq!(
        keep_format_text("cdx", ChemdrawLoss::default(), &doc),
        format!("{} {unchanged}", reshiki::arrow_labels::EXPORT_NOTICE)
    );
    let hydrogen = doc.add_atom("H", Point::new(-20., 0.));
    doc.add_bond(reactant, hydrogen, 1, "plain");
    doc.add_bond(hydrogen, product, 0, "dotted");
    doc.reactions[0].reactants[0].atoms.push(hydrogen);
    let message = keep_format_text("cdx", ChemdrawLoss::default(), &doc);
    assert!(message.contains("does not retain reaction roles"));
    assert!(message.contains(reshiki::arrow_labels::EXPORT_NOTICE));
}

#[tokio::test]
async fn keeping_chemdraw_reports_a_gradient_that_the_writer_flattens() {
    use iced::futures::StreamExt;
    use reshiki::graphics::{Effects, Gradient, GradientKind, Graphic, GraphicKind, GraphicStyle};
    let mut doc = Document::default();
    doc.graphics.push(Graphic::dragged(
        1,
        GraphicKind::Rectangle,
        Point::default(),
        Point::new(100., 60.),
        GraphicStyle {
            fill: Some(reshiki::palette::Color::Custom([0, 45, 180])),
            effects: Effects {
                gradient: Some(Gradient {
                    from: Gradient::PAPER,
                    kind: GradientKind::Radial,
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        Default::default(),
        false,
    ));
    let directory = tempfile::tempdir().unwrap();
    for format in ["cdxml", "cdx"] {
        let message = keep_format_text(format, Default::default(), &doc);
        assert!(
            message.contains(reshiki::graphics::EXPORT_NOTICE),
            "{message}"
        );
        let (mut app, _) = App::new();
        app.tab.doc = doc.clone();
        let path = directory.path().join(format!("Gradient.{format}"));
        app.tab.path = Some(path.clone());
        app.tab.keep_format = true;
        let task = app.update(Message::Save);
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        assert!(path.is_file(), "{}", app.status);
        assert!(
            app.status.contains(reshiki::graphics::EXPORT_NOTICE),
            "{}",
            app.status
        );
    }
}

#[test]
fn keeping_chemdraw_warns_about_ir_figure_settings() {
    use reshiki::graphics::{Graphic, GraphicKind, IrFigure, Journal};

    let mut doc = Document::default();
    let mut curve = Graphic::dragged(
        1,
        GraphicKind::Line,
        Point::default(),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
        false,
    );
    curve.ir = Some(Box::new(IrFigure::with_defaults(
        "water".into(),
        "GFN2-xTB".into(),
        vec![[1590., 1.]],
        Journal::Acs,
    )));
    doc.graphics.push(curve);
    for format in ["cdxml", "cdx"] {
        assert_eq!(
            keep_format_text(format, Default::default(), &doc),
            format!(
                "Keep as {} loses IR figure settings. Save as ReShiki leaves the ChemDraw file unchanged.",
                format.to_uppercase()
            )
        );
    }
    assert_eq!(
        keep_format_text("mol", Default::default(), &doc),
        "MOL keeps the structure only."
    );
}

#[test]
fn keeping_cdxml_keeps_panels_and_purpose_for_reshiki() {
    use reshiki::formats::ChemdrawLoss;
    let unchanged = "Save as ReShiki leaves the ChemDraw file unchanged.";
    let mut doc = Document::default();
    let mut arrow = reshiki::document::Arrow::new(
        1,
        Point::new(0., 0.),
        Point::new(120., 0.),
        reshiki::arrows::Preset::Forward,
        reshiki::arrows::ArrowStyle::preset(reshiki::arrows::Preset::Forward),
    );
    arrow.purpose = reshiki::purpose::Purpose::Reference;
    doc.arrows.push(arrow);
    let mut panel = reshiki::graphics::Graphic::dragged(
        2,
        reshiki::graphics::GraphicKind::RoundedRectangle,
        Point::new(0., 0.),
        Point::new(200., 100.),
        Default::default(),
        Default::default(),
        false,
    );
    panel.panel = Some(Default::default());
    doc.graphics.push(panel);
    let cdxml = keep_format_text("cdxml", ChemdrawLoss::default(), &doc);
    let cdx = keep_format_text("cdx", ChemdrawLoss::default(), &doc);
    for message in [&cdxml, &cdx] {
        assert!(message.contains("ChemDraw has no panels or object purpose"));
        assert!(message.ends_with(unchanged));
    }
    assert!(cdxml.contains("ReShiki reads them back from this CDXML file."));
    assert!(cdx.contains("Save a .rsk file to keep them."));
}

#[tokio::test]
async fn a_drawing_reopens_at_the_view_it_was_saved_in() {
    let mut drawing = Document::default();
    drawing.add_atom("O", Point::default());
    drawing.add_atom("N", Point::new(900., 0.));
    // Pages open fitted to the first page unless the file names a view.
    drawing.page_layout = Some(Default::default());
    let view = reshiki::document::View {
        center: Point::new(640., 12.5),
        zoom: 0.76,
    };
    // A view that shows none of the drawing or its page is not kept.
    let lost = reshiki::document::View {
        center: Point::new(1e30, 0.),
        zoom: 5.,
    };
    for (bytes, saved) in [
        (drawing.file_json_with_view(Some(view)).unwrap(), true),
        (drawing.file_json().unwrap(), false),
        (drawing.file_json_with_view(Some(lost)).unwrap(), false),
    ] {
        let (mut app, _) = App::new();
        let opened = prepare_contents("view.rsk".into(), Ok(bytes)).await;
        let _ = app.update(Message::FilePrepared(opened));
        assert!(!app.error, "{}", app.status);
        assert!(!app.dirty(), "A view is not an edit");
        let camera = (
            app.tab.camera.center.x,
            app.tab.camera.center.y,
            app.tab.camera.zoom,
        );
        assert_eq!(camera == (640., 12.5, 0.76), saved, "{camera:?}");
        // A restored view stays put when the window resizes; a fitted page refits.
        assert_eq!(app.tab.pages.fit.is_none(), saved);
    }
}

#[test]
fn program_outputs_use_the_qc_reader_byte_limit() {
    let limit = reshiki::qcread::MAX_FILE_BYTES as u64;
    for path in [
        "run.log",
        "run.OUT",
        "run.fchk",
        "run.fch",
        "run.molden",
        "run.MOLDEN.INPUT",
        "run.mold",
        "run.gjf",
        "run.com",
        "run.gau",
        "run.inp",
    ] {
        let open_limit = super::super::import::open_limit(std::path::Path::new(path));
        assert_eq!(read_length(u64::MAX, open_limit), limit + 1, "{path}");
    }
    for path in ["run.GBW", "run.cub", "run.CUBE"] {
        let limit = super::super::import::open_limit(std::path::Path::new(path));
        assert_eq!(limit, 512 * 1024 * 1024, "{path}");
    }
}

#[test]
fn program_inputs_and_charge_notices_open_without_a_chooser() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let open = |name: &str, path: &str| {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/qc/");
        let bytes = std::fs::read(format!("{fixtures}{path}")).unwrap();
        let (_, opened) = runtime
            .block_on(prepare_contents(name.into(), Ok(bytes)))
            .unwrap();
        opened
    };
    // An input has no results to mention.
    let Ok(Prepared::Records(batch)) = open("water.com", "cclib/g16_water_mp2.com") else {
        panic!("a Gaussian input opens as a drawing");
    };
    assert_eq!(batch.warnings[0], "Geometry from the Gaussian input file");
    // A .log that no reader recognizes is refused by name.
    let error = open("notes.log", "README.md").err().unwrap_or_default();
    assert!(error.contains("not a format ReShiki reads"), "{error}");

    // A result file asks first, under ORCA's double suffix too; see
    // `molden_results_open_only_when_chosen`.
    let Ok(Prepared::Frames(_)) = open("water.molden.input", "cclib/molden5.7_water_mp2.molden")
    else {
        panic!("a .molden.input file with results asks first");
    };

    // The anion radical's "-1 2" line: the drawing cannot say which atom carries them.
    let Ok(Prepared::Records(batch)) = open(
        "MethylPyrrolidine_drawn.gjf",
        "pymatgen/MethylPyrrolidine_drawn.gjf",
    ) else {
        panic!("a Gaussian Z-matrix input opens as a drawing");
    };
    assert_eq!(
        batch.warnings[0],
        "Geometry from the Gaussian input file · Kept, not drawn: total charge -1, spin multiplicity 2"
    );
    assert_keeps_frame(&batch.drawings[0], -1, 2);
    // Charge only, spin only, and a single ion whose charge is drawn on its atom (in memory).
    let input = |charge_spin: &str, atoms: &str| {
        let text = format!("#p hf/sto-3g\n\nion\n\n{charge_spin}\n{atoms}\n\n");
        let (_, opened) = runtime
            .block_on(prepare_contents("ion.gjf".into(), Ok(text.into_bytes())))
            .unwrap();
        let Ok(Prepared::Records(batch)) = opened else {
            panic!("{charge_spin}");
        };
        batch
    };
    let hydroxide = input("-1 1", "O 0 0 0\nH 0 0 0.96");
    assert!(hydroxide.warnings[0].ends_with(" · Kept, not drawn: total charge -1"));
    assert_keeps_frame(&hydroxide.drawings[0], -1, 1);
    let oxygen = input("0 3", "O 0 0 0\nO 0 0 1.21");
    assert!(oxygen.warnings[0].ends_with(" · Kept, not drawn: spin multiplicity 3"));
    assert_keeps_frame(&oxygen.drawings[0], 0, 3);
    let chloride = input("-1 1", "Cl 0 0 0");
    assert_eq!(chloride.drawings[0].atoms[0].charge, -1);
    assert_eq!(
        chloride.warnings[0],
        "Geometry from the Gaussian input file"
    );
    assert_keeps_frame(&chloride.drawings[0], -1, 1);
}

/// One frame with this charge and spin, linked to the model with no result,
/// before and after a save and reopen.
fn assert_keeps_frame(doc: &Document, charge: i32, multiplicity: u32) {
    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    for doc in [doc, &reopened] {
        let science = &doc.science;
        assert!(science.results.is_empty(), "{science:?}");
        let ([frame], [attachment]) = (science.frames.as_slice(), science.attachments.as_slice())
        else {
            panic!("one frame and one link: {science:?}");
        };
        assert_eq!(attachment.frame, frame.hash());
        assert_eq!((frame.charge, frame.multiplicity), (charge, multiplicity));
        assert_eq!(attachment.atoms, doc.models[0].frame_sources());
    }
}

/// Answer the open file's import sheet: with or without its results.
pub(in crate::app) async fn import_chosen(app: &mut App, results: bool) {
    use crate::app::frames_import::Action;
    use iced::futures::StreamExt;
    assert!(
        app.frames_import.is_some(),
        "the file asks first: {}",
        app.status
    );
    let _ = app.update(Message::FramesImport(Action::IncludeResults(results)));
    let task = app.update(Message::FramesImport(Action::Import));
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(message) = action
            && matches!(&message, Message::Tab(_, inner) if matches!(inner.as_ref(), Message::FilePrepared(_)))
        {
            let _ = app.update(message);
            assert!(app.frames_import.is_none());
            return;
        }
    }
    panic!("the chosen file did not open");
}

#[tokio::test]
async fn molden_results_open_only_when_chosen() {
    let water = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/qc/cclib/molden5.7_water_mp2.molden"
    ))
    .unwrap();
    let (mut app, _) = App::new();
    // The water Molden fixture under ORCA's double suffix, in memory.
    let opened =
        prepare_contents("water.molden.input".into(), Ok(water.clone().into_bytes())).await;
    let _ = app.update(Message::FilePrepared(opened));
    import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    assert_eq!(doc.atoms.len(), 1);
    assert_eq!(doc.models[0].hydrogens.len(), 2);
    assert_eq!(doc.science.results.len(), 1);
    assert!(
        app.status.contains("results below") || app.status.contains("results at the right"),
        "{}",
        app.status
    );

    // A Molden file that records its charge keeps it either way (H3O+ in memory).
    let ion = water.replacen("[Atoms]", "[Charge]\n1\n[Atoms]", 1);
    for results in [false, true] {
        let opened = prepare_contents("ion.molden".into(), Ok(ion.clone().into_bytes())).await;
        let _ = app.update(Message::FilePrepared(opened));
        import_chosen(&mut app, results).await;
        assert!(!app.error, "{}", app.status);
        assert!(
            app.status.contains(" · Kept, not drawn: total charge +1"),
            "{}",
            app.status
        );
        let doc = &app.tab.doc;
        assert_eq!(doc.science.results.len(), usize::from(results));
        if results {
            let science = &doc.science;
            let frame = science.frame(&science.results[0].result.frame).unwrap();
            assert_eq!((frame.charge, frame.multiplicity), (1, 2));
        } else {
            assert_keeps_frame(doc, 1, 2);
        }
    }
}

#[test]
fn mismatched_calculation_opens_the_geometry_with_a_warning() {
    let molden = b"[Molden Format]\n[Atoms] Angs\nH 1 1 0 0 0\nH 2 1 0 0 0\n\
                   [MO]\nEne= -0.5\nSpin= Alpha\nOccup= 2\n";
    // Results open when chosen in the import sheet.
    assert!(matches!(
        prepare_qc("overlap.molden".as_ref(), molden),
        Ok(Prepared::Frames(_))
    ));
    let file = reshiki::qcread::read("overlap.molden", molden).unwrap();
    let Prepared::Calculation(batch) = prepare_qc_drawing(file, 0, None, true).unwrap() else {
        panic!("the geometry should still open");
    };
    let doc = &batch.drawings[0];
    assert_eq!(doc.models[0].atoms.len(), 1);
    assert!(doc.science.results.is_empty());
    assert!(batch.warnings[0].contains("Results could not be attached"));
    assert!(batch.warnings[0].contains("Check the source geometry"));
}

#[tokio::test]
async fn molden_atoms_only_reports_no_calculated_results() {
    let (mut app, _) = App::new();
    let molden = b"[Molden Format]\n[Atoms] Angs\nH 1 1 0 0 0\nH 2 1 0 0 0.74\n";
    let opened = prepare_contents("hydrogen.molden".into(), Ok(molden.to_vec())).await;
    let _ = app.update(Message::FilePrepared(opened));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models[0].atoms.len(), 2);
    // With nothing to choose it opens at once, keeping its geometry.
    assert_keeps_frame(&app.tab.doc, 0, 1);
    assert!(app.xtb_inspector_palette().is_none());
    assert!(
        app.status.contains("The file has no calculated results."),
        "{}",
        app.status
    );
    assert!(
        !(app.status.contains("results below") || app.status.contains("results at the right")),
        "{}",
        app.status
    );
}

#[tokio::test]
async fn orca_molden_and_fchk_open_their_results_when_chosen() {
    let (mut app, _) = App::new();
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/qc/cclib/");
    for (name, modes, has_shapes) in [
        ("orca60_dvb_ir.out", 54, false),
        ("molden5.7_dvb_ir.molden", 54, true),
        ("g09_dvb_ir.fchk", 0, true),
    ] {
        let path = std::path::Path::new(fixtures).join(name);
        let file = reshiki::qcread::read(name, &std::fs::read(&path).unwrap()).unwrap();
        let job = &file.jobs[file.default_job().unwrap()];
        let source = crate::app::frames_import::job_step(job).unwrap();
        let opened = read(path).await;
        let _ = app.update(Message::FilePrepared(opened));
        import_chosen(&mut app, true).await;
        assert!(!app.error, "{name}: {}", app.status);
        let doc = &app.tab.doc;
        let [stored] = doc.science.results.as_slice() else {
            panic!("{name}: {}", app.status);
        };
        assert!(app.frames_import.is_none(), "{name}");
        assert!(
            app.status.contains("results below") || app.status.contains("results at the right"),
            "{name}: {}",
            app.status
        );
        let views = crate::app::xtb::View::available(&stored.result);
        assert_eq!(
            views.contains(&crate::app::xtb::View::Vibrations),
            modes > 0,
            "{name}"
        );
        assert!(views.contains(&crate::app::xtb::View::Orbitals), "{name}");
        assert_eq!(
            stored
                .result
                .vibrations
                .as_ref()
                .map_or(0, |v| v.frequencies_cm1.len()),
            modes,
            "{name}"
        );
        let orbitals = stored.result.orbitals.as_ref().unwrap();
        assert!(!orbitals.alpha.energies_hartree.is_empty());
        assert_eq!(!orbitals.alpha.rows.is_empty(), has_shapes, "{name}");
        assert_eq!(
            !orbitals.alpha.coefficients.is_empty(),
            has_shapes,
            "{name}"
        );
        let attachment = doc.science.attachment(stored.attachment).unwrap();
        let frame = doc.science.frame(&stored.result.frame).unwrap();
        let model = &doc.models[0];
        assert_eq!(doc.atoms.len(), 10, "{name}");
        assert!(
            doc.atoms
                .iter()
                .all(|atom| atom.element == "C" && atom.depth == 0.)
        );
        assert_eq!(doc.atoms.iter().map(|atom| atom.label_h).sum::<u32>(), 10);
        assert_eq!(model.hydrogens.len(), 10, "{name}");
        assert_eq!(
            model.frame_positions(),
            source
                .frame
                .positions_angstrom
                .iter()
                .map(|p| p.map(|x| x as f32))
                .collect::<Vec<_>>()
        );
        assert_eq!(frame.as_ref(), &source.frame);
        assert_eq!(attachment.atoms, model.frame_sources());
        for (&number, atom) in frame.numbers.iter().zip(&attachment.atoms) {
            assert_eq!(atom.is_some(), number == 6, "{name}");
        }
        if name == "orca60_dvb_ir.out" {
            assert_eq!(stored.result.energy_hartree, Some(-382.055107107616));
            assert!(!model.frame_atom_order.is_empty());
            let reopened: reshiki::document::Document =
                serde_json::from_str(&serde_json::to_string(doc).unwrap()).unwrap();
            reopened.validate().unwrap();
            assert_eq!(
                reopened.models[0].frame_positions(),
                model.frame_positions()
            );
            let launch = reshiki::science::launch(doc, doc.atoms[0].id, 0, 1).unwrap();
            assert_eq!(launch.frame.hash(), frame.hash());
            let parents = reshiki::science::hydrogen_parents(doc, &launch).unwrap();
            for (i, parent) in parents.iter().enumerate() {
                assert_eq!(parent.is_some(), frame.numbers[i] == 1);
                if let Some(parent) = parent {
                    let hydrogen = &model.hydrogens[model.frame_atom_order[i] - model.atoms.len()];
                    assert_eq!(hydrogen.parent, *parent);
                }
            }
        }
        assert_eq!(
            attachment.freshness(doc),
            reshiki::science::Freshness::Current
        );
        assert_eq!(app.tab.name(), name);
        assert!(app.xtb_inspector_palette().is_some());
        if name == "orca60_dvb_ir.out" {
            let _ = app.update(Message::Xtb(crate::app::xtb::Action::Palette(
                crate::app::xtb::palette::Action::View(crate::app::xtb::View::Vibrations),
            )));
            let _ = app.update(Message::Xtb(crate::app::xtb::Action::Vibrations(
                crate::app::xtb::VibrationsAction::Play(true),
            )));
            assert!(app.tab.xtb.vibrations.playing);
            // The mode plays on the canvas model; the drawing itself is kept.
            assert!(app.xtb_vibrations_ticking(), "vibration playing for {name}");
            assert!(app.xtb_preview().is_some(), "the canvas animates the mode");
        } else {
            let _ = app.update(Message::Xtb(crate::app::xtb::Action::Palette(
                crate::app::xtb::palette::Action::View(crate::app::xtb::View::Orbitals),
            )));
            let shown = app.display_document();
            assert!(
                reshiki::models3d::surface::draw::figure_ready(shown, &shown.models[0]),
                "orbital preview for {name}"
            );
        }
    }
}

#[tokio::test]
async fn opened_calculation_draws_hydroxyl_as_an_atom_label() {
    use reshiki::scene::{Primitive, primitives};
    let (mut app, _) = App::new();
    let molden = b"[Molden Format]\n[Atoms] Angs\n\
        H 1 1 1.75 0.90 0\nC 2 6 0 0 0\nO 3 8 1.42 0 0\n\
        H 4 1 -0.36 1.03 0\nH 5 1 -0.36 -0.51 0.89\nH 6 1 -0.36 -0.51 -0.89\n";
    let opened = prepare_contents("methanol.molden".into(), Ok(molden.to_vec())).await;
    let _ = app.update(Message::FilePrepared(opened));
    assert!(!app.error, "{}", app.status);
    let doc = &app.tab.doc;
    assert_eq!(
        doc.atoms
            .iter()
            .map(|a| a.element.as_str())
            .collect::<Vec<_>>(),
        ["C", "O"]
    );
    assert_eq!(doc.atoms[1].label_h, 1);
    let labels: Vec<_> = primitives(doc)
        .into_iter()
        .filter_map(|p| {
            if let Primitive::Text { text, .. } = p {
                Some(text)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(labels, ["O", "H"]);
    assert_eq!(doc.models[0].hydrogens[0].parent, doc.atoms[1].id);
}

#[tokio::test]
async fn orca_output_opens_its_result_in_the_palette() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/qc/cclib/orca60_water_mp2.out"
    );
    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(read(path.into()).await));
    import_chosen(&mut app, true).await;
    assert!(!app.error, "{}", app.status);
    let [stored] = app.tab.doc.science.results.as_slice() else {
        panic!("{}", app.status);
    };
    assert_eq!(stored.result.provenance.program, "ORCA");
    assert!(app.xtb_inspector_palette().is_some());

    // Without its results the single point keeps just its geometry.
    let _ = app.update(Message::FilePrepared(read(path.into()).await));
    import_chosen(&mut app, false).await;
    assert!(!app.error, "{}", app.status);
    assert_keeps_frame(&app.tab.doc, 0, 1);
    assert!(app.xtb_inspector_palette().is_none());
}

#[tokio::test]
async fn xyz_opens_without_calculation_results() {
    use iced::futures::StreamExt;

    let (mut app, _) = App::new();
    app.engine = reshiki::engine::LocalEngine::in_process();
    app.cancel_engine_job();
    let contents = b"2\nhydrogen\nH 0 0 0\nH 0 0 0.74\n".to_vec();
    let opened = prepare_contents("hydrogen.xyz".into(), Ok(contents)).await;
    let task = app.file_prepared(opened);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let Some(iced_runtime::Action::Output(message)) = stream.next().await else {
        panic!("missing XYZ import result");
    };
    let _ = app.update(message);
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.models[0].atoms.len(), 2);
    assert!(app.tab.doc.science.is_empty());
    assert!(app.xtb_inspector_palette().is_none());
}

#[tokio::test]
async fn importing_skips_failed_reads_in_place_while_open_still_fails() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.mol");
    let missing = dir.path().join("missing.mol");
    let last = dir.path().join("last.rsk");
    std::fs::write(&first, b"abcdef").unwrap();
    std::fs::write(&last, b"zyx").unwrap();
    let paths = vec![first.clone(), missing, last.clone()];
    let error = read_paths(paths.clone(), |_| 3).await.unwrap_err();
    assert!(error.contains("missing.mol"), "{error}");
    let (files, skipped) = read_import_paths(paths, |_| 3).await.unwrap();
    assert_eq!(skipped, vec![error]);
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, first);
    assert_eq!(files[0].contents, b"abcd");
    assert_eq!(files[1].path, last);
    assert_eq!(files[1].contents, b"zyx");
}

#[test]
fn emf_open_recovers_the_drawing_even_without_a_metafile_renderer() -> Result<(), String> {
    let original = include_bytes!("../../../tests/fixtures/emf-import/controlled-spectrum.emf");
    let mut drawing = Document::default();
    drawing.add_atom("O", Point::default());
    let drawing = drawing.current();
    let bytes = reshiki::payload::embed(
        "emf",
        original.to_vec(),
        &reshiki::payload::encode(&drawing)?,
    )?;
    let Prepared::Picture(doc, None) = prepare(std::path::Path::new("test.EMF"), bytes)? else {
        panic!("expected the embedded drawing")
    };
    assert_eq!(*doc, drawing);
    Ok(())
}

#[tokio::test]
async fn turbomole_coord_opens_as_a_model_with_the_original_frame() {
    let water = include_bytes!("../../../tests/fixtures/qc/reshiki/water.coord");
    for name in ["coord", "water.coord", "water.TMOL"] {
        let bytes = [b"\xef\xbb\xbf".as_slice(), water].concat();
        let (_, opened) = prepare_contents(name.into(), Ok(bytes)).await.unwrap();
        let Ok(Prepared::Records(batch)) = opened else {
            panic!("expected a Turbomole geometry for {name}");
        };
        assert!(batch.warnings[0].contains("Turbomole coord"));
        assert!(batch.warnings.iter().any(|w| w.contains("neutral charge")));
        let doc = &batch.drawings[0];
        assert_keeps_frame(doc, 0, 1);
        let frame = &doc.science.frames[0];
        assert_eq!(frame.numbers, [8, 1, 1]);
        assert!((frame.positions_angstrom[1][0] - 0.757).abs() < 0.001);
    }
}

#[test]
fn shared_calculation_names_open_only_when_the_text_is_recognized() {
    use std::path::Path;
    for name in [
        "job.in",
        "scf.pw",
        "scf.pwi",
        "scf.PWO",
        "OUTCAR",
        "OUTCAR.1",
        "vasprun.xml",
        "vasprun_relax.xml",
    ] {
        let path = Path::new(name);
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(is_qc_file(path, &extension), "{name}");
    }
    // Names another reader owns keep it.
    for (name, extension) in [
        ("coord.xyz", "xyz"),
        ("OUTCAR.xyz", "xyz"),
        ("OUTCAR.sdf", "sdf"),
        ("OUTCAR.smi", "smi"),
        ("OUTCAR.smiles", "smiles"),
        ("POSCAR", ""),
        ("notes.xml", "xml"),
    ] {
        assert!(!is_qc_file(Path::new(name), extension), "{name}");
    }
    // An unrelated .in is refused as before, not read as a broken calculation.
    let Err(error) = prepare(Path::new("Makefile.in"), b"all:\n\tcc main.c\n".to_vec()) else {
        panic!("a Makefile.in is not a calculation");
    };
    assert_eq!(error, "Can't import .in");
    let Err(error) = prepare(Path::new("map.coord"), b"10,20".to_vec()) else {
        panic!("a coordinate pair is not a calculation");
    };
    assert_eq!(error, "Can't import .coord");
}

#[test]
fn geometry_files_open_the_last_geometry_and_say_how_many_there_were() {
    let frame = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
    let file = reshiki::qcread::read("path.xyz", format!("{frame}{frame}").as_bytes()).unwrap();
    let Ok(Prepared::Records(batch)) = prepare_qc_file("path.xyz".into(), file) else {
        panic!("a geometry file opens as a drawing");
    };
    assert_eq!(batch.warnings[0], "Last of 2 geometries from the XYZ file");

    // A periodic reader keeps only the last geometry and counts the rest.
    let mut file = reshiki::qcread::read("one.xyz", frame.as_bytes()).unwrap();
    file.warnings
        .push("Read the last of 5 complete geometries".into());
    let Ok(Prepared::Records(batch)) = prepare_qc_file("one.xyz".into(), file) else {
        panic!("a geometry file opens as a drawing");
    };
    assert_eq!(batch.warnings[0], "Last of 5 geometries from the XYZ file");
    assert!(
        !batch
            .warnings
            .iter()
            .any(|w| w.starts_with("Read the last")),
        "{:?}",
        batch.warnings
    );
}

#[test]
fn an_orca_input_opened_with_the_xyz_file_it_names_reads_that_geometry() {
    let picked = |name: &str, text: &str| Picked {
        path: name.into(),
        contents: text.as_bytes().to_vec(),
    };
    let water = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
    let files = vec![
        picked("opt.inp", "! HF\n* xyzfile 0 1 water.xyz\n"),
        picked("other.xyz", water),
        picked("water.xyz", water),
        picked("inline.inp", "! HF\n* xyz 0 1\nO 0 0 0\n*\n"),
        picked(
            "spaced.inp",
            "! HF\n*xyzfile 0 1 \"my water.xyz\" # quoted\n",
        ),
        picked("my water.xyz", water),
        // A second input naming the same file shares it.
        picked("sp.inp", "! HF\n* xyzfile 0 1 water.xyz\n"),
    ];
    let pairs = orca_pairs(files);
    let (Some(Ok(first)), Some(Ok(second))) = (&pairs[0].1, &pairs[4].1) else {
        panic!("both inputs read water.xyz");
    };
    assert!(std::sync::Arc::ptr_eq(first, second));
    let names: Vec<_> = pairs
        .iter()
        .map(|(file, xyz)| {
            (
                file.path.to_string_lossy().into_owned(),
                xyz.as_ref()
                    .map(|xyz| xyz.as_ref().unwrap().path.to_string_lossy().into_owned()),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("opt.inp".into(), Some("water.xyz".into())),
            ("other.xyz".into(), None),
            ("inline.inp".into(), None),
            ("spaced.inp".into(), Some("my water.xyz".into())),
            ("sp.inp".into(), Some("water.xyz".into())),
        ]
    );

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for (input, xyz) in pairs
        .into_iter()
        .filter(|(file, _)| file.path.ends_with("opt.inp") || file.path.ends_with("sp.inp"))
    {
        let name = input.path.clone();
        let (path, opened) = runtime
            .block_on(prepare_orca_pair(input, xyz.unwrap().unwrap()))
            .unwrap();
        assert_eq!(path, name);
        let Ok(Prepared::Records(batch)) = opened else {
            panic!("the paired input opens as a drawing");
        };
        assert_eq!(batch.warnings[0], "Geometry from the ORCA input file");
        assert_eq!(batch.drawings[0].models[0].atoms.len(), 3);
    }
}

fn dvb_optimization(charge: i32, multiplicity: u32) -> reshiki::qcread::QcFile {
    let text = include_str!("../../../tests/fixtures/qc/cclib/g16_dvb_gopt.out");
    let mut file = reshiki::qcread::read("g16_dvb_gopt.out", text.as_bytes()).unwrap();
    for step in &mut file.jobs[0].steps {
        step.frame.charge = charge;
        step.frame.multiplicity = multiplicity;
    }
    file
}

#[test]
fn an_optimization_opened_as_geometry_keeps_the_last_step_charge_and_spin_only() {
    let file = dvb_optimization(1, 2);
    assert_eq!(file.jobs[0].steps.len(), 6);
    let last = file.jobs[0].steps[5].frame.clone();
    let Ok(Prepared::Calculation(batch)) = prepare_qc_geometry(file, 0, None, false) else {
        panic!("the optimization opens as a drawing");
    };
    let notice = &batch.warnings[0];
    assert!(
        notice.starts_with("Last of 6 geometries opened · "),
        "{notice}"
    );
    assert!(notice.contains(" · without calculated results"), "{notice}");
    assert!(
        notice.ends_with(" · Kept, not drawn: total charge +1, spin multiplicity 2"),
        "{notice}"
    );
    let doc = &batch.drawings[0];
    let check = |doc: &Document| {
        let science = &doc.science;
        assert!(science.results.is_empty());
        let ([frame], [attachment]) = (science.frames.as_slice(), science.attachments.as_slice())
        else {
            panic!("one frame and one link: {science:?}");
        };
        assert_eq!(attachment.frame, last.hash());
        assert_eq!(**frame, last);
        assert_eq!((frame.charge, frame.multiplicity), (1, 2));
        let model = &doc.models[0];
        let shown = model.frame_positions();
        assert_eq!(shown.len(), last.positions_angstrom.len());
        for (shown, exact) in shown.iter().zip(&last.positions_angstrom) {
            for (a, b) in shown.iter().zip(exact) {
                assert!((f64::from(*a) - b).abs() < 1e-3, "{shown:?} {exact:?}");
            }
        }
    };
    check(doc);

    // Saved and reopened, the drawing still holds just that frame.
    let saved = doc.file_json().unwrap();
    check(&Document::from_native_file(&saved).unwrap());

    // Opening it keeps the link after the editor tidies calculation data.
    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(Some((
        "g16_dvb_gopt.out".into(),
        Ok(Prepared::Calculation(batch)),
    ))));
    check(&app.tab.doc);
    assert!(
        app.status.starts_with("Last of 6 geometries opened"),
        "{}",
        app.status
    );
}

#[test]
fn an_optimization_geometry_can_be_any_step_while_results_stay_a_choice() {
    let file = dvb_optimization(0, 1);
    let first = file.jobs[0].steps[0].frame.clone();
    let Ok(Prepared::Calculation(batch)) = prepare_qc_geometry(file, 0, Some(0), false) else {
        panic!("the first step opens as a drawing");
    };
    assert!(
        batch.warnings[0].starts_with("Step 1 of 6 opened · "),
        "{:?}",
        batch.warnings
    );
    assert!(
        !batch.warnings[0].contains("not drawn"),
        "{:?}",
        batch.warnings
    );
    let science = &batch.drawings[0].science;
    assert!(science.results.is_empty());
    assert_eq!(science.frames.len(), 1);
    assert_eq!(*science.frames[0], first);
    assert!(prepare_qc_geometry(dvb_optimization(0, 1), 1, None, false).is_err());
    assert!(prepare_qc_geometry(dvb_optimization(0, 1), 0, Some(6), false).is_err());

    // The results command still attaches the optimization's result.
    let Ok(Prepared::Calculation(batch)) =
        prepare_qc_drawing(dvb_optimization(0, 1), 0, None, false)
    else {
        panic!("the optimization opens with its results");
    };
    assert_eq!(batch.drawings[0].science.results.len(), 1);
}

#[test]
fn a_geometry_open_skips_a_molden_reference_and_says_an_unfinished_job_did_not_finish() {
    let mut file = dvb_optimization(0, 1);
    let job = &mut file.jobs[0];
    let last = job.steps[5].frame.clone();
    let mut reference = job.steps[0].clone();
    reference.frame.positions_angstrom[0][0] += 0.5;
    job.steps.push(reference);
    job.separate_reference = true;
    job.completion = Some(reshiki::qcread::Completion::Truncated);
    assert!(prepare_qc_geometry(file.clone(), 0, Some(6), false).is_err());
    let Ok(Prepared::Calculation(batch)) = prepare_qc_geometry(file, 0, None, false) else {
        panic!("the optimization opens as a drawing");
    };
    let notice = &batch.warnings[0];
    assert!(
        notice.starts_with("Last of 6 geometries opened · "),
        "{notice}"
    );
    assert!(
        notice.contains(" · Truncated: the job did not finish normally"),
        "{notice}"
    );
    assert_eq!(*batch.drawings[0].science.frames[0], last);
}

#[test]
fn a_periodic_geometry_keeps_its_cell_charge_and_spin_without_allowing_a_calculation() {
    let mut file = dvb_optimization(1, 2);
    for step in &mut file.jobs[0].steps {
        step.cell = Some([[30., 0., 0.], [0., 30., 0.], [0., 0., 30.]]);
    }
    let last = file.jobs[0].steps[5].frame.clone();
    let Ok(Prepared::Calculation(batch)) = prepare_qc_geometry(file, 0, None, false) else {
        panic!("the periodic optimization opens as a drawing");
    };
    let notice = &batch.warnings[0];
    assert!(
        notice.ends_with(" · Kept, not drawn: total charge +1, spin multiplicity 2"),
        "{notice}"
    );
    let check = |doc: &Document| {
        assert!(doc.models[0].cell.is_some());
        let science = &doc.science;
        assert!(science.results.is_empty());
        let ([frame], [attachment]) = (science.frames.as_slice(), science.attachments.as_slice())
        else {
            panic!("one frame and one link: {science:?}");
        };
        assert_eq!(attachment.frame, last.hash());
        assert_eq!(**frame, last);
        let atom = doc.models[0]
            .frame_sources()
            .into_iter()
            .flatten()
            .next()
            .unwrap();
        assert!(matches!(
            reshiki::science::launch_model(doc, atom, 1, 2),
            Err(reshiki::science::ScienceError::Periodic)
        ));
    };
    check(&batch.drawings[0]);
    let saved = batch.drawings[0].file_json().unwrap();
    check(&Document::from_native_file(&saved).unwrap());

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(Some((
        "g16_dvb_gopt.out".into(),
        Ok(Prepared::Calculation(batch)),
    ))));
    check(&app.tab.doc);
}

#[test]
fn orca_inputs_read_the_xyz_file_in_their_own_folder() {
    let picked = |name: &str, text: &str| Picked {
        path: name.into(),
        contents: text.as_bytes().to_vec(),
    };
    let water = "3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n";
    let ammonia = "4\n\nN 0 0 0\nH 1.01 0 0\nH -0.34 0.95 0\nH -0.34 -0.48 0.83\n";
    let input = "! HF\n* xyzfile 0 1 mol.xyz\n";
    let files = vec![
        picked("A/opt.inp", input),
        picked("B/opt.inp", input),
        picked("A/mol.xyz", water),
        picked("B/mol.xyz", ammonia),
        // A second input beside A/mol.xyz shares it.
        picked("A/sp.inp", input),
        // Two of that name and neither beside it: refused, not guessed.
        picked("C/opt.inp", input),
        // A later job's xyzfile line is not the first job's geometry.
        picked(
            "link.inp",
            "! HF\n* xyz 0 1\nO 0 0 0\n*\n$new_job\n! HF\n* xyzfile 0 1 water.xyz\n",
        ),
        picked("water.xyz", water),
    ];
    let pairs = orca_pairs(files);
    let names: Vec<_> = pairs
        .iter()
        .map(|(file, xyz)| {
            (
                file.path.to_string_lossy().into_owned(),
                xyz.as_ref().map(|xyz| {
                    xyz.as_ref()
                        .map(|xyz| xyz.path.to_string_lossy().into_owned())
                        .map_err(Clone::clone)
                }),
            )
        })
        .collect();
    let error = "Several files are named mol.xyz. Open opt.inp with the matching XYZ file.";
    assert_eq!(
        names,
        [
            ("A/opt.inp".into(), Some(Ok("A/mol.xyz".into()))),
            ("B/opt.inp".into(), Some(Ok("B/mol.xyz".into()))),
            ("A/sp.inp".into(), Some(Ok("A/mol.xyz".into()))),
            ("C/opt.inp".into(), Some(Err(error.into()))),
            ("link.inp".into(), None),
            ("water.xyz".into(), None),
        ]
    );
    let (Some(Ok(first)), Some(Ok(shared))) = (&pairs[0].1, &pairs[2].1) else {
        panic!("both inputs in A read A/mol.xyz");
    };
    assert!(std::sync::Arc::ptr_eq(first, shared));

    // Each input opens the geometry beside it.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for ((input, xyz), atoms) in pairs.into_iter().take(2).zip([3, 4]) {
        let (_, opened) = runtime
            .block_on(prepare_orca_pair(input, xyz.unwrap().unwrap()))
            .unwrap();
        let Ok(Prepared::Records(batch)) = opened else {
            panic!("the paired input opens as a drawing");
        };
        assert_eq!(batch.drawings[0].models[0].atoms.len(), atoms);
    }

    // An ambiguous input leaves both XYZ files to open on their own.
    let pairs = orca_pairs(vec![
        picked("C/opt.inp", input),
        picked("A/mol.xyz", water),
        picked("B/mol.xyz", ammonia),
    ]);
    assert!(matches!(&pairs[0].1, Some(Err(e)) if e == error));
    assert!(pairs[1..].iter().all(|(_, xyz)| xyz.is_none()));
    assert_eq!(pairs.len(), 3);
}

#[tokio::test]
async fn unreadable_orca_geometry_never_selects_the_wrong_folder() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("A");
    let b = root.path().join("B");
    for folder in [&a, &b] {
        std::fs::create_dir(folder).unwrap();
        std::fs::write(folder.join("opt.inp"), "! HF\n* xyzfile 0 1 mol.xyz\n").unwrap();
    }
    let xyz = b.join("mol.xyz");
    std::fs::write(&xyz, "2\nhydrogen\nH 0 0 0\nH 0 0 0.74\n").unwrap();
    for folder in [&a, &b] {
        let paths = vec![folder.join("opt.inp"), a.join("mol.xyz"), xyz.clone()];
        let (files, skipped) = read_import_paths(paths, super::super::import::open_limit)
            .await
            .unwrap();
        let pairs = orca_pairs(files);
        assert_eq!(pairs.len(), 1);
        if folder == &a {
            assert_eq!(pairs[0].0.path, xyz);
            assert!(pairs[0].1.is_none());
            assert!(skipped.iter().any(|s| s.contains("opt.inp")));
        } else {
            assert_eq!(pairs[0].1.as_ref().unwrap().as_ref().unwrap().path, xyz);
            assert_eq!(skipped.len(), 1);
        }
    }
}

#[test]
fn an_orca_xyzfile_ion_keeps_its_charge_and_spin_through_save() {
    let input = Picked {
        path: "cation.inp".into(),
        contents: b"! UHF\n* xyzfile 1 2 water.xyz\n".to_vec(),
    };
    let xyz = Picked {
        path: "water.xyz".into(),
        contents: b"3\n\nO 0 0 0\nH 0.96 0 0\nH -0.24 0.93 0\n".to_vec(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (_, opened) = runtime
        .block_on(prepare_orca_pair(input, std::sync::Arc::new(xyz)))
        .unwrap();
    let Ok(Prepared::Records(batch)) = opened else {
        panic!("the paired input opens as a drawing");
    };
    assert_eq!(
        batch.warnings[0],
        "Geometry from the ORCA input file · Kept, not drawn: total charge +1, spin multiplicity 2"
    );
    assert_keeps_frame(&batch.drawings[0], 1, 2);
}

#[test]
fn a_periodic_output_keeps_its_last_geometry_and_cell_through_save() {
    let text = "vasp.6.4.2\n POTCAR: PAW_PBE Fe_pv 06Sep2000\n POTCAR: PAW_PBE O 08Apr2002\n\
        ions per type = 1 1\n direct lattice vectors reciprocal lattice vectors\n\
        4 0 0 0.25 0 0\n0 4 0 0 0.25 0\n0 0 4 0 0 0.25\n\
        POSITION TOTAL-FORCE (eV/Angst)\n-----\n0 0 0 0 0 0\n1 1 1 0 0 0\n-----\n\
        direct lattice vectors\n5 0 0\n1 5 0\n0 0 5\n\
        POSITION TOTAL-FORCE (eV/Angst)\n-----\n1 2 3 0 0 0\n4 3 2 0 0 0\n-----\n\
        direct lattice vectors\n6 0 0\n0 6 0\n0 0 6\nPOSITION TOTAL-FORCE (eV/Angst)\n-----\n0 0 0";
    let Ok(Prepared::Records(batch)) = prepare(std::path::Path::new("OUTCAR"), text.into()) else {
        panic!("an OUTCAR opens as a drawing");
    };
    assert!(
        batch.warnings[0].starts_with("Last of 2 geometries from the "),
        "{:?}",
        batch.warnings
    );
    let doc = &batch.drawings[0];
    assert_keeps_frame(doc, 0, 1);
    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    for doc in [doc, &reopened] {
        assert_eq!(
            doc.models[0].cell.as_ref().unwrap().vectors[1],
            [1., 5., 0.]
        );
        assert_eq!(
            doc.science.frames[0].positions_angstrom,
            [[1., 2., 3.], [4., 3., 2.]]
        );
    }

    let (mut app, _) = App::new();
    let _ = app.update(Message::FilePrepared(Some((
        "OUTCAR".into(),
        Ok(Prepared::Records(batch)),
    ))));
    assert!(
        app.status.contains("Last of 2 geometries from the "),
        "{}",
        app.status
    );
    assert_keeps_frame(&app.tab.doc, 0, 1);
}

#[test]
fn download_names_reopen_as_native_drawings() {
    let mut drawing = Document::default();
    drawing.add_atom("O", Point::default());
    for (input, expected) in [
        ("scheme", "scheme.rsk"),
        ("scheme.v2", "scheme.v2.rsk"),
        ("scheme.mol", "scheme.mol.rsk"),
        ("scheme.RSK", "scheme.RSK"),
    ] {
        let name = native_drawing_name(input);
        assert_eq!(name, expected);
        let Prepared::Native(opened, _) =
            prepare(std::path::Path::new(&name), drawing.file_json().unwrap()).unwrap()
        else {
            panic!("wrong reader for {name}");
        };
        assert_eq!(opened.atoms[0].element, "O");
    }
}

#[tokio::test]
async fn browser_ownership_uses_entry_identity_and_propagates_comparison_failure() {
    type Handle = (&'static str, usize);
    async fn same_entry(a: &Handle, b: &Handle) -> Result<bool, String> {
        Ok(a.1 == b.1)
    }
    let open = vec![(TabId(1), ("scheme.rsk", 1)), (TabId(2), ("scheme.rsk", 2))];
    for (entry, owner) in [(2, Some(TabId(2))), (3, None)] {
        assert_eq!(
            browser_owner(&("scheme.rsk", entry), open.clone(), same_entry).await,
            Ok(owner)
        );
    }
    let failed = browser_owner(&("scheme.rsk", 3), open, async |_, _| Err("offline".into())).await;
    assert_eq!(failed, Err("offline".into()));
}

#[tokio::test]
async fn save_as_refuses_an_owned_file_and_offers_to_switch_without_writing() {
    use crate::app::prompt::{Answer, Prompt};
    use iced::futures::StreamExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owner.rsk");
    std::fs::write(&path, b"original bytes").unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let (mut app, _) = App::new();
    app.tab.path = Some(path.clone());
    let owner = app.tab.id;
    app.add_tab();
    let source = app.tab.id;
    let before = app.tab.doc.clone();
    app.tab.doc.add_atom("O", Point::default());
    app.changed(before);

    for (destination, answer) in [
        (path.clone(), Answer::Cancel),
        (sub.join("../owner.rsk"), Answer::Save),
    ] {
        let _ = app.update(Message::SaveAs);
        let task = app.update(Message::SaveAsPicked(
            source,
            app.tab.file_epoch,
            Ok(Some(destination)),
        ));
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        while let Some(action) = stream.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"original bytes");
        assert_eq!(app.tab.id, source);
        assert!(app.dirty() && app.tab.path.is_none());
        assert!(!app.file_io.saving && app.pending.is_none());
        assert!(
            matches!(&app.prompt, Some(Prompt::SaveConflict { owner: id, name }) if *id == owner && name == "owner.rsk")
        );
        let _ = app.update(Message::Prompt(answer));
        assert_eq!(
            app.tab.id,
            if answer == Answer::Save {
                owner
            } else {
                source
            }
        );
    }
}
