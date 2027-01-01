//! Desktop TS launch cases captured at c877d6ea9. The generated coordinates
//! for fresh, stale, optional and radical were recaptured with COSMolKit
//! 0.6.6 (c753835e), which updated the distance bounds for atoms two bonds apart.
use super::*;
use crate::{models3d::Model3d, qcdata::Frame};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    input: Input,
    expected: Expected,
}

#[derive(Deserialize)]
struct Input {
    doc: Document,
    atoms: Vec<u64>,
    charge: i32,
    unpaired: u32,
    threads: u32,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Expected {
    Started {
        frame: Frame,
        atoms: Vec<Option<u64>>,
        baseline: String,
        model: Option<Box<Model3d>>,
        notes: Vec<String>,
        run_notes: Vec<String>,
    },
    Failed {
        error: String,
        atom: u64,
    },
}

// Converged refinements record wall-clock tenths. Only that time can vary.
fn assert_notes(actual: &[String], captured: &[String]) {
    assert_eq!(actual.len(), captured.len());
    for (note, expected) in actual.iter().zip(captured) {
        let (expected_body, expected_start) = expected
            .split_once(" (start: ")
            .map_or((expected.as_str(), None), |(body, start)| {
                (body, Some(start))
            });
        if !expected_body.starts_with("Refined with ") || !expected_body.ends_with(" s") {
            assert_eq!(note, expected);
            continue;
        }
        let (body, start) = note
            .split_once(" (start: ")
            .map_or((note.as_str(), None), |(body, start)| (body, Some(start)));
        assert_eq!(start, expected_start, "refinement start detail in {note:?}");
        let Some((expected_prefix, _)) = expected_body.rsplit_once(", ") else {
            panic!("captured refinement note lacks an elapsed time: {expected:?}");
        };
        let Some((prefix, seconds)) = body
            .strip_suffix(" s")
            .and_then(|body| body.rsplit_once(", "))
        else {
            panic!("expected a converged refinement note with an elapsed time, got {note:?}");
        };
        assert_eq!(prefix, expected_prefix);
        let Ok(elapsed) = seconds.parse::<f64>() else {
            panic!("invalid elapsed time in refinement note {note:?}");
        };
        assert!(
            elapsed.is_finite() && elapsed >= 0.,
            "invalid elapsed time in {note:?}"
        );
        assert_eq!(seconds, format!("{elapsed:.1}"), "elapsed time in {note:?}");
    }
}

#[track_caller]
fn assert_coordinates<T: Copy + Into<f64>>(actual: [T; 3], expected: [T; 3]) {
    const TOLERANCE: f64 = 1e-6;
    let actual = actual.map(Into::into);
    let expected = expected.map(Into::into);
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() <= TOLERANCE),
        "expected coordinates {expected:?}, got {actual:?} (tolerance {TOLERANCE} Å)"
    );
}

fn assert_model(actual: &Model3d, expected: &mut Model3d) {
    assert_eq!(actual.atoms.len(), expected.atoms.len());
    for (actual, expected) in actual.atoms.iter().zip(&mut expected.atoms) {
        assert_coordinates(actual.xyz, expected.xyz);
        expected.xyz = actual.xyz;
    }
    assert_eq!(actual.hydrogens.len(), expected.hydrogens.len());
    for (actual, expected) in actual.hydrogens.iter().zip(&mut expected.hydrogens) {
        assert_coordinates(actual.xyz, expected.xyz);
        expected.xyz = actual.xyz;
    }
    assert_eq!(actual, expected);
}

impl Input {
    fn start(&self, cancel: &Cancel, progress: impl FnMut(Progress)) -> Result<Start, StartError> {
        start(
            &self.doc,
            &self.atoms,
            self.charge,
            Some(self.unpaired),
            self.threads,
            cancel,
            progress,
        )
    }
}

fn helper_available() -> bool {
    let available = std::env::var_os("RESHIKI_NAMING_HELPER").is_some();
    assert!(
        available || std::env::var_os("RESHIKI_REQUIRE_INCHI_HELPER").is_none(),
        "missing the built reshiki helper"
    );
    available
}

fn compare(bytes: &str, needs_worker: bool) {
    if needs_worker && !helper_available() {
        return;
    }
    let Fixture { input, expected } = serde_json::from_str(bytes).unwrap();
    let result = input.start(&Cancel::default(), |_| {});
    match expected {
        Expected::Started {
            mut frame,
            atoms,
            baseline,
            model,
            notes,
            run_notes,
        } => {
            let actual = result.unwrap();
            assert_eq!(actual.staged.is_some(), model.is_some());
            let actual_frame = &*actual.launch.frame;
            // Staged models include generated metal-cluster coordinates.
            if model.is_some() {
                assert_eq!(
                    actual_frame.positions_angstrom.len(),
                    frame.positions_angstrom.len()
                );
                for (actual, expected) in actual_frame
                    .positions_angstrom
                    .iter()
                    .zip(&mut frame.positions_angstrom)
                {
                    assert_coordinates(*actual, *expected);
                    *expected = *actual;
                }
            }
            assert_eq!(actual_frame, &frame);
            assert_eq!(actual.launch.atoms, atoms);
            assert_eq!(actual.launch.baseline, baseline);
            assert!(run_notes.is_empty(), "desktop TS run notes: {run_notes:?}");
            assert_notes(&actual.notes, &notes);
            if let Some((staged, mut expected)) = actual.staged.zip(model) {
                assert_eq!(staged.notes(), actual.notes);
                assert_notes(staged.notes(), &expected.notes);
                expected.notes = actual.notes;
                let mut applied = input.doc.clone();
                assert!(staged.apply(&mut applied));
                let [model] = applied.models.as_slice() else {
                    panic!("expected one staged model, got {}", applied.models.len());
                };
                assert_model(model, &mut expected);
                assert_eq!(applied.science, input.doc.science);
            }
        }
        Expected::Failed { error, atom } => {
            let Err(failure) = result else {
                panic!("a rough start must be rejected")
            };
            assert_eq!(failure.to_string(), error);
            assert!(
                matches!(failure, StartError::Build(Failure { atom: Some(id), .. }) if id == atom)
            );
        }
    }
}

#[test]
fn refinement_notes_with_start_details() {
    let stopped = "Refined with GFN2-xTB · stopped after 3 steps, not converged";
    let start = " (start: Ce ligands spread out)";
    assert_notes(&[stopped.into()], &[stopped.into()]);
    assert_notes(
        &[format!("{stopped}{start}")],
        &[format!("{stopped}{start}")],
    );
    assert_notes(
        &[format!("Refined with GFN2-xTB · 4 steps, 2.9 s{start}")],
        &[format!("Refined with GFN2-xTB · 4 steps, 0.0 s{start}")],
    );
}

#[test]
fn existing_model() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/existing.json"),
        false,
    );
}

#[test]
fn fresh_generation() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/fresh.json"),
        true,
    );
}

#[test]
fn stale_saved_model() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/stale.json"),
        true,
    );
}

#[test]
fn metal_cluster() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/metal.json"),
        false,
    );
}

#[test]
fn radical_refinement() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/radical.json"),
        true,
    );
}

#[test]
fn optional_refinement_failure() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/optional.json"),
        true,
    );
}

#[test]
fn required_refinement_failure() {
    compare(
        include_str!("../../../tests/fixtures/calculation_start/required.json"),
        true,
    );
}

#[test]
fn cancellation_at_generation() {
    let Fixture { input, .. } = serde_json::from_str(include_str!(
        "../../../tests/fixtures/calculation_start/fresh.json"
    ))
    .unwrap();
    let cancel = Cancel::default();
    let result = input.start(&cancel, |_| cancel.cancel());
    assert!(matches!(result, Err(StartError::Canceled)));
}

#[test]
fn canceling_an_active_optional_refinement_discards_its_start() {
    if !helper_available() {
        return;
    }
    let Fixture { input, .. } = serde_json::from_str(include_str!(
        "../../../tests/fixtures/calculation_start/radical.json"
    ))
    .unwrap();
    let cancel = Cancel::default();
    let result = input.start(&cancel, |event| {
        if matches!(event, Progress::Optimizer(_)) {
            cancel.cancel();
        }
    });
    assert!(matches!(result, Err(StartError::Canceled)));
}
