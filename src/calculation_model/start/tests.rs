//! Goldens captured through the desktop TS launch at c877d6ea9.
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
    },
    Failed {
        error: String,
        atom: u64,
    },
}

// Converged refinements record wall-clock tenths. Compare the step count and
// method verbatim, and require the desktop's precision for the elapsed time.
fn assert_notes(actual: &[String], captured: &[String]) {
    assert_eq!(actual.len(), captured.len());
    for (note, expected) in actual.iter().zip(captured) {
        if expected.starts_with("Refined with ") {
            let (prefix, seconds) = note.rsplit_once(", ").unwrap();
            assert_eq!(prefix, expected.rsplit_once(", ").unwrap().0);
            let seconds = seconds.strip_suffix(" s").unwrap();
            let elapsed = seconds.parse::<f64>().unwrap();
            assert!(elapsed.is_finite() && elapsed >= 0.);
            assert_eq!(seconds, format!("{elapsed:.1}"));
        } else {
            assert_eq!(note, expected);
        }
    }
}

impl Input {
    fn start(&self, cancel: &Cancel, progress: impl FnMut(Progress)) -> Result<Start, StartError> {
        start(
            &self.doc,
            &self.atoms,
            self.charge,
            self.unpaired,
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
            frame,
            atoms,
            baseline,
            model,
            notes,
        } => {
            let actual = result.unwrap();
            assert_eq!(*actual.launch.frame, frame);
            assert_eq!(actual.launch.atoms, atoms);
            assert_eq!(actual.launch.baseline, baseline);
            let mut applied = input.doc.clone();
            assert_eq!(actual.staged.is_some(), model.is_some());
            assert_notes(&actual.notes, &notes);
            if let Some((staged, mut expected)) = actual.staged.zip(model) {
                assert_eq!(staged.notes(), actual.notes);
                assert_notes(staged.notes(), &expected.notes);
                expected.notes = actual.notes;
                assert!(staged.apply(&mut applied));
                assert_eq!(applied.models, [*expected]);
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
