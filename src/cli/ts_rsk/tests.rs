use super::*;
use crate::cli::{
    FAILURE, USAGE,
    args::{self, Command},
    run_with,
};
use std::{ffi::OsString, fs, path::Path};

const DRAWING: &[u8] = include_bytes!("../../../tests/fixtures/octatriene-energy-profile.rsk");

async fn cli(args: &[&str]) -> (i32, String, String) {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_with(
        args.iter().map(OsString::from).collect(),
        &mut out,
        &mut err,
    )
    .await;
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn parsed(args: &[&str]) -> Result<Command, String> {
    args::parse(
        "ts".as_ref(),
        &args.iter().map(OsString::from).collect::<Vec<_>>(),
    )
}

#[test]
fn drawing_options_select_the_destination_and_keep_xyz_parsing() {
    let Command::TsRsk(command) = parsed(&[
        "-o",
        "output.rsk",
        "--rsk",
        "drawing.rsk",
        "--pin",
        "1:2",
        "--pin",
        "3:4",
        "--arrow",
        "17",
        "--unit",
        "kJ/mol",
        "--solvent",
        "gas",
    ])
    .unwrap() else {
        panic!("expected drawing mode")
    };
    assert_eq!(command.input, Path::new("drawing.rsk"));
    assert_eq!(command.output, Path::new("output.rsk"));
    assert!(!command.force);
    assert_eq!(command.arrow, Some(17));
    assert_eq!(command.unit, EnergyUnit::KjPerMol);
    assert_eq!(command.solvent, Some(None));
    assert_eq!(command.pins, [(1, 2), (3, 4)]);

    let Command::TsRsk(command) = parsed(&["--rsk", "drawing.rsk", "--force"]).unwrap() else {
        panic!("expected drawing mode")
    };
    assert_eq!(command.output, command.input);
    assert!(command.force);
    assert_eq!(
        parsed(&["--rsk", "drawing.rsk"]).unwrap_err(),
        "ts --rsk needs -o OUT.rsk or --force to save in place",
    );

    let Command::Ts(xyz) = parsed(&["--reactant", "--rsk", "--product", "p.xyz"]).unwrap() else {
        panic!("--rsk is an XYZ filename here")
    };
    assert_eq!(xyz.reactant.as_deref(), Some(Path::new("--rsk")));
    assert_eq!(xyz.product.as_deref(), Some(Path::new("p.xyz")));
    assert_eq!(
        parsed(&["--gbsa", "water"]).unwrap_err(),
        "ts uses ALPB, as the app's calculation level does; use --alpb NAME instead of --gbsa"
    );
    assert!(parsed(&["--rsk", "drawing.rsk", "--force", "--reactant", "r.xyz"]).is_err());
}

#[tokio::test]
async fn arrow_selection_reports_candidates_and_uses_a_stable_id() {
    let mut doc = Document::from_native_file(DRAWING).unwrap();
    let first = doc.arrows[0].id;
    let mut roles = select_arrow(&doc, None).unwrap();
    assert_eq!(roles.arrow, first);
    doc.reactions.push(roles.clone());
    let mut other = doc.arrows[0].clone();
    other.id = doc.next_id();
    other.kind = "equilibrium".into();
    let second = other.id;
    doc.arrows.push(other);
    roles.arrow = second;
    doc.reactions.push(roles);
    let mut invalid = doc.arrows[0].clone();
    invalid.id = doc.next_id();
    invalid.kind = "resonance".into();
    let invalid_id = invalid.id;
    doc.arrows.push(invalid);
    assert_eq!(select_arrow(&doc, Some(second)).unwrap().arrow, second);

    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("scheme.rsk");
    fs::write(&input, doc.file_json().unwrap()).unwrap();
    let (code, out, err) = cli(&["ts", "--rsk", input.to_str().unwrap(), "--force"]).await;
    assert_eq!(code, USAGE, "{err}");
    assert!(out.is_empty());
    assert!(err.contains(&format!("{first} (forward) · ")), "{err}");
    assert!(err.contains(&format!("{second} (equilibrium) · ")), "{err}");
    assert!(
        err.contains(&format!(
            "{invalid_id} (resonance) · This kind of arrow has no reaction roles."
        )),
        "{err}"
    );
    assert!(err.contains("C₈H₁₂"), "{err}");
}

#[tokio::test]
async fn a_refused_review_leaves_both_destinations_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("scheme.rsk");
    let output = directory.path().join("output.rsk");
    fs::write(&input, DRAWING).unwrap();
    fs::write(&output, b"previous output").unwrap();
    let input_path = input.to_str().unwrap();
    let output_path = output.to_str().unwrap();

    let (code, _, err) = cli(&["ts", "--rsk", input_path, "-o", output_path]).await;
    assert_eq!(code, FAILURE, "{err}");
    assert!(err.contains("exists; pass --force"));

    // Unknown atom IDs pass syntax parsing, then fail the arrow review.
    let invalid = "1:999999";
    for arguments in [
        vec!["ts", "--rsk", input_path, "--force", "--pin", invalid],
        vec![
            "ts",
            "--rsk",
            input_path,
            "-o",
            output_path,
            "--force",
            "--pin",
            invalid,
        ],
    ] {
        let (code, _, err) = cli(&arguments).await;
        assert_eq!(code, USAGE, "{err}");
    }
    assert_eq!(fs::read(input).unwrap(), DRAWING);
    assert_eq!(fs::read(output).unwrap(), b"previous output");
}

#[test]
fn an_optimization_that_changes_stereo_is_discarded_by_default() {
    let (mut doc, launch, frame, result, _) =
        crate::calculation_result::tests::stereogenic_optimization();
    let original = doc.clone();
    let mut diagnostics = Vec::new();
    for force in [false, true] {
        let stored = store(
            &mut doc,
            StoreInput {
                launch: &launch,
                frames: std::slice::from_ref(&frame),
                result: &result,
                generated: None,
                accepted: None,
                pushed: false,
                same_source: true,
                segments: &[],
                energy_arrow: None,
            },
            force,
            &mut |line| diagnostics.push(line),
            |_, _, _| false,
        )
        .unwrap();
        assert_eq!(stored.is_some(), force);
        if !force {
            assert_eq!(doc, original);
            assert!(
                diagnostics
                    .iter()
                    .any(|line| line.contains("Result discarded"))
            );
        } else {
            assert_eq!(doc.science.results.len(), 1);
        }
    }
}

/// Run the workers for the desktop capture’s build target. Frame hashes
/// include every floating-point coordinate. The desktop ran before the
/// automatic names were available in its session.
#[cfg(all(
    feature = "test-fixtures",
    target_os = "macos",
    target_arch = "aarch64"
))]
#[test]
fn native_output_matches_the_desktop_claisen_save() {
    use crate::calculation_result::tests::assert_native_json;
    const INPUT: &[u8] = include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/claisen-allyl-vinyl-ether.rsk"
    );
    const CAPTURE: &[u8] = include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/claisen-desktop-save.rsk"
    );
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("claisen.rsk");
    let output = directory.path().join("output.rsk");
    let mut drawing: serde_json::Value = serde_json::from_slice(INPUT).unwrap();
    drawing["view"] = serde_json::to_value(View::read(CAPTURE).unwrap()).unwrap();
    let bytes = serde_json::to_vec(&drawing).unwrap();
    fs::write(&input, &bytes).unwrap();

    let executable = std::env::var_os("RESHIKI_NAMING_HELPER")
        .expect("set RESHIKI_NAMING_HELPER to the built reshiki binary");
    let process = std::process::Command::new(executable)
        .args(["--cli", "ts", "--rsk"])
        .arg(&input)
        .args([
            "--arrow",
            "19",
            "--method",
            "gfn2",
            "--accept-proposed",
            "-o",
        ])
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(
        process.status.code(),
        Some(crate::cli::SUCCESS),
        "{}\n{}",
        String::from_utf8_lossy(&process.stdout),
        String::from_utf8_lossy(&process.stderr),
    );
    let written = fs::read(&output).unwrap();
    assert_eq!(View::read(&written), View::read(CAPTURE));
    assert_eq!(fs::read(input).unwrap(), bytes);

    let mut actual: Document = serde_json::from_slice(&written).unwrap();
    let mut desktop: Document = serde_json::from_slice(CAPTURE).unwrap();
    // The native calculation's diagnostics carry each stage's elapsed time.
    for doc in [&mut actual, &mut desktop] {
        for stored in &mut doc.science.results {
            let Some(run) = &mut Arc::make_mut(&mut stored.result).run else {
                continue;
            };
            run.seconds = 0.;
            run.finished = None;
            if let Some(search) = &mut run.transition_state {
                for (label, value) in &mut search.diagnostics {
                    if label.starts_with("Time · ") {
                        assert!(value.strip_suffix(" s").unwrap().parse::<f64>().is_ok());
                        value.clear();
                    }
                }
            }
        }
    }
    assert_native_json(&actual, &serde_json::to_string(&desktop).unwrap());
}
