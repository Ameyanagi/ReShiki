//! Exercise the conformer CLI with the bundled geometry and xTB workers.
use super::{assert_usage, cli, text};
use reshiki::{
    document::{Document, Point},
    grouping::Group,
};
use serde_json::Value;
use std::{fs, path::Path};

fn search(dir: &Path, molecule: &[&str], options: &[&str]) {
    let mut args = vec!["conformers"];
    args.extend_from_slice(molecule);
    args.extend_from_slice(options);
    let output = cli(dir, &args);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("lowest E"));
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn conformers_match_the_desktop_export() {
    use reshiki::qcread;

    // Capture the desktop's Calculate → Conformers Run action and XYZ export
    // on Apple silicon. Set diversity to Normal (the CLI default) and use UFF
    // for 2-butanol. Leave the other desktop settings at their defaults.
    // A new embedder can change the orientation and atom order of equivalent
    // ligands. Recapture from the desktop and verify CLI parity after upgrades.
    let fixtures = [
        (
            "CCCCC",
            &[][..],
            1,
            include_str!("../fixtures/xtb/conformers-desktop-pentane-macos-arm64.xyz"),
        ),
        (
            "CCCCCC",
            &[][..],
            2,
            include_str!("../fixtures/xtb/conformers-desktop-hexane-macos-arm64.xyz"),
        ),
        (
            "CCC(C)O",
            &["--minimizer", "uff"][..],
            1,
            include_str!("../fixtures/xtb/conformers-desktop-butanol-uff-macos-arm64.xyz"),
        ),
    ];
    let read = |xyz: &str| qcread::read("alkane.xyz", xyz.as_bytes()).unwrap();
    for (smiles, minimizer, frames, expected) in fixtures {
        let dir = tempfile::tempdir().unwrap();
        let mut options = vec!["-o", "alkane.xyz"];
        options.extend(minimizer);
        search(dir.path(), &["--smiles", smiles], &options);
        let xyz = fs::read_to_string(dir.path().join("alkane.xyz")).unwrap();
        let (actual_frames, expected_frames) = (read(&xyz), read(expected));
        let actual = &actual_frames.jobs[0].steps;
        let expected = &expected_frames.jobs[0].steps;
        assert_eq!(expected.len(), frames, "{smiles} desktop frames");
        assert_eq!(actual.len(), expected.len(), "{smiles} CLI frames");
        for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            let frame = index + 1;
            assert_eq!(
                actual.frame.numbers, expected.frame.numbers,
                "{smiles} frame {frame}"
            );
            for (component, (actual, expected)) in actual
                .frame
                .positions_angstrom
                .iter()
                .flatten()
                .zip(expected.frame.positions_angstrom.iter().flatten())
                .enumerate()
            {
                assert!(
                    (actual - expected).abs() < 1e-4,
                    "{smiles} frame {frame}, atom {}: coordinate {actual} differs from {expected}",
                    component / 3 + 1
                );
            }
            assert_eq!(actual.label, expected.label, "{smiles} frame {frame}");
        }
    }
}

#[test]
fn conformers_keep_trims_xyz_and_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = [
        "--smiles",
        "CCCCCC",
        "--starts",
        "4",
        "--per-cluster",
        "3",
        "--representatives",
        "2",
    ];
    search(dir.path(), &input, &["-o", "all.xyz"]);
    search(
        dir.path(),
        &input,
        &["--keep", "1", "-o", "best.xyz", "--json", "best.json"],
    );
    let all = fs::read_to_string(dir.path().join("all.xyz")).unwrap();
    let best = fs::read_to_string(dir.path().join("best.xyz")).unwrap();
    let report: Value =
        serde_json::from_slice(&fs::read(dir.path().join("best.json")).unwrap()).unwrap();
    let atoms = best.lines().next().unwrap().parse::<usize>().unwrap();
    assert!(all.lines().count() > best.lines().count());
    assert_eq!(best.lines().count(), atoms + 2);
    assert!(all.lines().skip(2).take(atoms).eq(best.lines().skip(2)));
    assert_eq!(report["xyz"], best);
    assert_eq!(report["seed"], 0x52534b);
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    assert!(
        report["method"]
            .as_str()
            .unwrap()
            .starts_with("MMFF94s ETKDG 4 starts")
    );
    for key in ["starts", "clusters", "reranked", "planned"] {
        assert!(report[key].as_u64().unwrap() > 0, "{key}");
    }
    assert!(report["notes"].is_array());
    let rows = report["conformers"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["rank"], 1);
    assert_eq!(row["delta"], 0.0);
    assert_eq!(row["population"], 1.0);
    assert_eq!(row["energy"], report["best"]["energy"]);
    for key in ["start_delta", "rmsd", "cluster_size"] {
        assert!(row[key].is_number(), "{row}");
    }
    assert!(row["stereo"].is_boolean());
    assert_eq!(row["geometry"], report["best"]["geometry"]);
}

#[test]
fn conformers_seed_repeats_the_default_and_changes_the_starts() {
    let dir = tempfile::tempdir().unwrap();
    let seed = reshiki_xtb_jobs::conformers::BASE_SEED.to_string();
    for (output, explicit) in [
        ("default.xyz", None),
        ("same.xyz", Some(seed.as_str())),
        ("other.xyz", Some("17")),
    ] {
        let mut options = vec!["--starts", "1", "-o", output];
        if let Some(seed) = explicit {
            options.extend(["--seed", seed]);
        }
        search(dir.path(), &["--smiles", "CCCCCC"], &options);
    }
    let read = |name| fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(read("default.xyz"), read("same.xyz"));
    assert_ne!(read("default.xyz"), read("other.xyz"));
}

#[test]
fn conformers_can_select_one_component_of_a_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = Document::default();
    doc.add_atom("O", Point::new(0., 0.));
    let c1 = doc.add_atom("C", Point::new(60., 0.));
    let c2 = doc.add_atom("C", Point::new(88., 0.));
    doc.add_bond(c1, c2, 1, "plain");
    let group = doc.next_id();
    doc.groups.push(Group {
        id: group,
        members: vec![c1, c2],
        integral: true,
        layout: None,
    });
    fs::write(dir.path().join("mixture.rsk"), doc.file_json().unwrap()).unwrap();
    let err = assert_usage(&dir, &["conformers", "mixture.rsk", "-o", "selected.xyz"]);
    assert!(err.contains("needs one molecule"), "{err}");
    for (id, output) in [(c2, "atom.xyz"), (group, "group.xyz")] {
        search(
            dir.path(),
            &["mixture.rsk"],
            &["--object", &id.to_string(), "--starts", "2", "-o", output],
        );
        let xyz = fs::read_to_string(dir.path().join(output)).unwrap();
        assert_eq!(xyz.lines().next(), Some("8"));
        assert_eq!(
            xyz.lines().nth(2).unwrap().split_whitespace().next(),
            Some("C")
        );
    }
}

#[test]
fn conformers_refuse_xyz_and_require_force_for_existing_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept.xyz");
    fs::write(&path, b"keep this").unwrap();
    let args = [
        "conformers",
        "--smiles",
        "O",
        "--starts",
        "2",
        "-o",
        "kept.xyz",
    ];
    assert!(assert_usage(&dir, &args).contains("exists; pass --force"));
    assert_eq!(fs::read(&path).unwrap(), b"keep this");

    let report = dir.path().join("kept.json");
    fs::write(&report, b"keep this too").unwrap();
    assert!(
        assert_usage(
            &dir,
            &[
                "conformers",
                "--smiles",
                "O",
                "-o",
                "new.xyz",
                "--json",
                "kept.json"
            ]
        )
        .contains("exists; pass --force")
    );
    assert_eq!(fs::read(&report).unwrap(), b"keep this too");

    let xyz_error = "conformers needs bonds and does not accept XYZ input";
    assert!(assert_usage(&dir, &["conformers", "kept.xyz", "-o", "out.xyz"]).contains(xyz_error));
    assert!(
        assert_usage(&dir, &["conformers", "-", "--from", "xyz", "-o", "out.xyz"])
            .contains(xyz_error)
    );
    search(
        dir.path(),
        &["--smiles", "O"],
        &["--starts", "2", "-o", "kept.xyz", "--force"],
    );
    assert_ne!(fs::read(&path).unwrap(), b"keep this");
}

#[test]
fn conformers_accept_a_single_sdf_record() {
    let dir = tempfile::tempdir().unwrap();
    let mol = cli(dir.path(), &["convert", "--smiles", "O", "--to", "mol"]);
    assert_eq!(mol.status.code(), Some(0));
    let mol = text(&mol.stdout);
    let sdf = format!("{mol}$$$$\n");
    fs::write(dir.path().join("water.sdf"), &sdf).unwrap();
    fs::write(dir.path().join("waters.sdf"), sdf.repeat(2)).unwrap();
    search(
        dir.path(),
        &["water.sdf"],
        &["--starts", "2", "-o", "water.xyz"],
    );
    let xyz = fs::read_to_string(dir.path().join("water.xyz")).unwrap();
    assert!(xyz.lines().nth(1).unwrap().starts_with("H2O conformer 1"));
    let many = cli(
        dir.path(),
        &["conformers", "waters.sdf", "-o", "waters.xyz"],
    );
    assert_eq!(many.status.code(), Some(1));
    assert!(text(&many.stderr).contains("multiple SDF records"));

    let stdin = super::headless::run_cli(
        dir.path(),
        &[
            "conformers",
            "-",
            "--from",
            "mol",
            "--starts",
            "2",
            "-o",
            "from-stdin.xyz",
        ],
        sdf.as_bytes(),
        super::CONVERT,
    );
    assert_eq!(stdin.status.code(), Some(0), "{}", text(&stdin.stderr));
    let xyz = fs::read_to_string(dir.path().join("from-stdin.xyz")).unwrap();
    assert!(xyz.lines().nth(1).unwrap().starts_with("H2O conformer 1"));

    fs::write(dir.path().join("water.MOL"), mol).unwrap();
    search(
        dir.path(),
        &["water.MOL"],
        &["--starts", "2", "-o", "from-mol.xyz"],
    );
    let xyz = fs::read_to_string(dir.path().join("from-mol.xyz")).unwrap();
    assert!(xyz.lines().nth(1).unwrap().starts_with("water conformer 1"));
}

#[test]
fn conformers_reports_content_errors_and_refuses_gfnff_solvent() {
    let dir = tempfile::tempdir().unwrap();
    for (method, solvent) in [("--method", "--gbsa"), ("--minimizer", "--alpb")] {
        let error = assert_usage(
            &dir,
            &[
                "conformers",
                "--smiles",
                "O",
                method,
                "gfnff",
                solvent,
                "water",
                "-o",
                "x.xyz",
            ],
        );
        assert!(
            error.contains("GFN-FF does not support --alpb or --gbsa"),
            "{error}"
        );
    }
    for (smiles, spin, odd) in [
        ("[CH3]", &[][..], true),
        ("O", &["--uhf", "2"][..], false),
        ("O", &["--uhf", "1"][..], false),
        ("[CH3]", &["--uhf", "1"][..], true),
        ("[CH3]", &["--charge", "1"][..], false),
    ] {
        let mut args = vec![
            "conformers",
            "--smiles",
            smiles,
            "--method",
            "gfnff",
            "-o",
            "x.xyz",
        ];
        args.extend(spin);
        let result = cli(dir.path(), &args);
        let stderr = text(&result.stderr);
        assert_eq!(result.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.contains("GFN-FF calculates closed shells only"),
            "{stderr}"
        );
        assert_eq!(stderr.contains("odd electron count"), odd, "{stderr}");
        assert_eq!(stderr.contains("Pass --uhf 0"), !odd, "{stderr}");
        assert!(!dir.path().join("x.xyz").exists());
    }
}

#[test]
fn conformers_corrects_untyped_spin_only_after_refinement() {
    let dir = tempfile::tempdir().unwrap();
    let ordinary = cli(
        dir.path(),
        &[
            "conformers",
            "--smiles",
            "O",
            "--charge",
            "1",
            "-o",
            "water-ion.xyz",
        ],
    );
    assert_eq!(ordinary.status.code(), Some(1));
    assert!(text(&ordinary.stderr).contains("electron count and spin multiplicity disagree"));
    assert!(!dir.path().join("water-ion.xyz").exists());

    // Borane falls back to UFF and goes through xTB refinement before launch.
    let result = cli(
        dir.path(),
        &[
            "conformers",
            "--smiles",
            "B",
            "--charge",
            "1",
            "--starts",
            "2",
            "-o",
            "ion.xyz",
            "--json",
            "ion.json",
        ],
    );
    let stderr = text(&result.stderr);
    assert_eq!(result.status.code(), Some(0), "{stderr}");
    let note = "Odd electron count: calculated with 1 unpaired electron";
    assert!(stderr.contains(note), "{stderr}");
    let report: Value =
        serde_json::from_slice(&fs::read(dir.path().join("ion.json")).unwrap()).unwrap();
    assert!(
        report["notes"]
            .as_array()
            .unwrap()
            .contains(&Value::from(note))
    );
    assert!(
        fs::read_to_string(dir.path().join("ion.xyz"))
            .unwrap()
            .contains("charge=1 mult=2")
    );

    let typed = cli(
        dir.path(),
        &[
            "conformers",
            "--smiles",
            "B",
            "--charge",
            "1",
            "--uhf",
            "0",
            "-o",
            "typed.xyz",
        ],
    );
    assert_eq!(typed.status.code(), Some(1));
    assert!(text(&typed.stderr).contains("electron count and spin multiplicity disagree"));
    assert!(!dir.path().join("typed.xyz").exists());
}
