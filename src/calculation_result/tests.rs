use super::*;
use crate::document::History;
use crate::models3d::Model3d;
use serde::Deserialize;
use std::sync::Arc;

const CAPTURE: &str = include_str!("tests/desktop-store-capture.txt");
const INPUTS: &str = include_str!("tests/desktop-store-inputs.jsonl");

#[test]
fn inverted_geometry_pauses_the_optimization_store_until_forced() {
    // Mirrors a_stereo_change_waits_for_apply_anyway_or_discard in src/app/xtb/tests.rs.
    use crate::document::Point;
    use crate::models3d::{ForceField, Hydrogen, Placed};
    use crate::qcdata::{Provenance, Settings, Source};
    use crate::science::StereoChange;

    let mut doc = Document::default();
    let c = doc.add_atom("C", Point::default());
    let f = doc.add_atom("F", Point::new(0., -28.));
    let cl = doc.add_atom("Cl", Point::new(-28., 14.));
    let br = doc.add_atom("Br", Point::new(28., 14.));
    doc.add_bond(c, f, 1, "wedge");
    doc.add_bond(c, cl, 1, "plain");
    doc.add_bond(c, br, 1, "plain");
    let atoms = [c, f, cl, br]
        .into_iter()
        .zip([[0., 0., 0.], [0., 1., 0.8], [-1., -0.5, 0.], [1., -0.5, 0.]])
        .map(|(id, xyz)| Placed { id, xyz })
        .collect();
    let hydrogens = vec![Hydrogen {
        parent: c,
        xyz: [0., 0., -1.],
    }];
    doc.models
        .push(Model3d::new(&doc, atoms, hydrogens, ForceField::Mmff94s));
    crate::models3d::require_version(&mut doc);
    let launch = science::launch(&doc, c, 0, 1).unwrap();
    let mut frame = (*launch.frame).clone();
    for point in &mut frame.positions_angstrom {
        point[0] = -point[0];
    }
    let result = CalcResult {
        frame: frame.hash(),
        input_frame: Some(launch.frame.hash()),
        task: Task::Optimize,
        endpoints: None,
        settings: Settings::Imported { keywords: vec![] },
        provenance: Provenance {
            program: "xTB".into(),
            program_version: None,
            method: None,
            basis: None,
            source: Source::Calculated {
                engine_revision: "fixture".into(),
            },
        },
        status: Status::Converged,
        energy_hartree: Some(-5.070_176),
        energy_terms: Default::default(),
        gradient_hartree_per_bohr: vec![],
        hessian_hartree_per_bohr2: vec![],
        charges: vec![],
        dipole_e_bohr: None,
        bond_orders: vec![],
        orbitals: None,
        excited_states: vec![],
        vibrations: None,
        thermo: None,
        trajectory: None,
        keep_full: false,
        omitted_bytes: None,
        run: None,
    };
    let staged = prepare_store(
        &doc,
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
    )
    .unwrap();
    assert_eq!(
        staged.stereo_check(&launch, Some(&frame), false).unwrap(),
        [StereoChange::Centre {
            atom: c,
            inverted: true
        }]
    );
    assert!(doc.science.results.is_empty());
    assert!(
        staged
            .stereo_check(&launch, Some(&frame), true)
            .unwrap()
            .is_empty()
    );
    let committed = commit_store(staged).unwrap();
    assert_eq!(committed.document.science.results.len(), 1);
    assert!(committed.details.geometry_applied);
}

#[derive(Deserialize)]
struct Replay {
    before: Document,
    frame: Arc<Frame>,
    atoms: Vec<Option<u64>>,
    baseline: String,
    generated: Model3d,
    replacement: Option<usize>,
    result: CalcResult,
    frames: Vec<Frame>,
    segments: Vec<(Arc<CalcResult>, Vec<Arc<Frame>>)>,
    reaction: Option<u64>,
    fill_results: Option<usize>,
}

impl Replay {
    fn read(case: usize) -> Self {
        let mut replay: Self = serde_json::from_str(INPUTS.lines().nth(case).unwrap()).unwrap();
        if let Some(count) = replay.fill_results {
            let results = &mut replay.before.science.results;
            results.resize(count, results[0].clone());
        }
        replay
    }

    fn prepare(&self) -> Result<PreparedStore<'_>, ScienceError> {
        let generated =
            CalculationModel::new(&self.before, self.generated.clone(), self.replacement);
        let segments: Vec<_> = self
            .segments
            .iter()
            .map(|(ts, frames)| DiscoveredSegment {
                reactant: 0,
                product: 2,
                ts: ts.clone(),
                frames: frames.clone(),
            })
            .collect();
        let launch = Launch {
            frame: self.frame.clone(),
            atoms: self.atoms.clone(),
            baseline: self.baseline.clone(),
        };
        prepare_store(
            &self.before,
            StoreInput {
                launch: &launch,
                frames: &self.frames,
                result: &self.result,
                generated: Some(&generated),
                accepted: None,
                pushed: false,
                same_source: true,
                segments: &segments,
                energy_arrow: None,
            },
        )
    }
}

fn assert_native_json(doc: &Document, expected: &str) {
    let mut normalized = doc.clone();
    for stored in &mut normalized.science.results {
        if let Some(run) = &mut Arc::make_mut(&mut stored.result).run {
            run.seconds = 0.;
            run.finished = None;
        }
    }
    // A caption's height comes from the platform's text measurement, so the caption and
    // the 3D model placed below it sit about 0.4 units lower on Linux than in this macOS
    // capture. Those positions may differ by up to one unit; every other byte must match.
    let captured: Document = serde_json::from_str(expected).unwrap();
    let near = |a: crate::document::Point, b: crate::document::Point| {
        (a.x - b.x).abs() <= 1. && (a.y - b.y).abs() <= 1.
    };
    for (annotation, captured) in normalized.annotations.iter_mut().zip(&captured.annotations) {
        assert!(
            near(annotation.position, captured.position),
            "caption {} moved",
            annotation.id
        );
        annotation.position = captured.position;
    }
    for (model, captured) in normalized.models.iter_mut().zip(&captured.models) {
        assert!(near(model.offset, captured.offset), "3D model offset moved");
        model.offset = captured.offset;
    }
    let actual = serde_json::to_string(&normalized).unwrap();
    assert!(
        actual == expected,
        "native JSON first differs at byte {} (actual length {}, capture length {})",
        actual
            .bytes()
            .zip(expected.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(actual.len().min(expected.len())),
        actual.len(),
        expected.len(),
    );
}

fn replay_success(case: usize, name: &str) {
    let replay = Replay::read(case);
    let staged = replay.prepare().unwrap();
    assert!(staged.details().segment_errors.is_empty());
    let CommittedStore {
        mut document,
        edit,
        details,
    } = commit_store(staged).unwrap();
    assert_eq!(details.reaction_arrow, replay.reaction);
    assert!(!details.geometry_applied, "store the start model for a TS");
    let result = &details.stored(&document).unwrap().result;
    assert_eq!(details.result_key, science::result_key(result));
    assert_eq!(details.transition_state_id, result.transition_state_id());
    assert!(
        edit.commit(&mut document, &mut History::default(), false)
            .recorded
    );
    let expected = CAPTURE
        .lines()
        .find_map(|line| {
            let (case, json) = line.split_once('\t')?;
            (case == name).then_some(json)
        })
        .unwrap();
    assert_native_json(&document, expected);
}

#[test]
fn barrier_places_the_start_model_under_its_species() {
    replay_success(0, "barrier");
}

#[test]
fn stale_model_replacement_keeps_appearance_and_the_figure_link() {
    replay_success(1, "replacement");
}

#[test]
fn duplicate_local_saddle_is_stored_once_before_the_arrow_result() {
    replay_success(2, "duplicate");
}

#[test]
fn main_result_over_the_science_budget_discards_the_staged_local_saddle() {
    let replay = Replay::read(3);
    // The capture header records that the original app left this document unchanged.
    assert!(matches!(replay.prepare(), Err(ScienceError::TooLarge)));
}
