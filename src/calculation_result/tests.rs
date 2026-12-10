use super::*;
use crate::document::History;
use crate::models3d::Model3d;
use serde::Deserialize;
use std::sync::Arc;

const CAPTURE: &str = include_str!("tests/desktop-store-capture.txt");
const INPUTS: &str = include_str!("tests/desktop-store-inputs.jsonl");

pub(crate) fn stereogenic_optimization() -> (Document, Launch, Frame, CalcResult, u64) {
    use crate::document::Point;
    use crate::models3d::{ForceField, Hydrogen, Placed};
    use crate::qcdata::{Provenance, Settings, Source};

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
    (doc, launch, frame, result, c)
}

fn stage<'a>(
    doc: &'a Document,
    launch: &Launch,
    frames: &[Frame],
    result: &CalcResult,
) -> PreparedStore<'a> {
    prepare_store(
        doc,
        StoreInput {
            launch,
            frames,
            result,
            generated: None,
            accepted: None,
            pushed: false,
            same_source: true,
            segments: &[],
            energy_arrow: None,
            withheld: false,
        },
    )
    .unwrap()
}

// These decisions mirror App::xtb_store_with_session in src/app/xtb.rs at
// b55650778d0e6b9b2da2137034d4b541cdf96c9c.
#[test]
fn inverted_geometry_pauses_the_optimization_store_until_forced() {
    use crate::science::StereoChange;

    let (doc, launch, frame, result, c) = stereogenic_optimization();
    let frames = std::slice::from_ref(&frame);
    let staged = stage(&doc, &launch, frames, &result);
    let StoreDecision::PauseForStereoReview(Ok(changes)) = staged.decision(&launch, frames, false)
    else {
        panic!("expected the inverted centre to need review");
    };
    assert_eq!(
        changes,
        [StereoChange::Centre {
            atom: c,
            inverted: true
        }]
    );
    assert!(matches!(
        staged.decision(&launch, frames, true),
        StoreDecision::ProceedForced
    ));
    let committed = commit_store(staged).unwrap();
    assert_eq!(committed.document.science.results.len(), 1);
    assert!(committed.details.geometry_applied);
}

#[test]
fn store_proceeds_when_no_stereo_review_is_needed() {
    let (doc, launch, mirrored, mut result, _) = stereogenic_optimization();
    result.frame = launch.frame.hash();
    for frames in [&[][..], std::slice::from_ref(launch.frame.as_ref())] {
        let staged = stage(&doc, &launch, frames, &result);
        assert!(matches!(
            staged.decision(&launch, frames, false),
            StoreDecision::Proceed
        ));
    }

    // The first frame would change stereo, but an energy-only store skips that check.
    result.task = Task::Energy;
    let frames = std::slice::from_ref(&mirrored);
    let staged = stage(&doc, &launch, frames, &result);
    assert!(matches!(
        staged.decision(&launch, frames, false),
        StoreDecision::Proceed
    ));
}

#[test]
fn a_failed_stereo_check_pauses_the_store() {
    let (doc, launch, frame, result, _) = stereogenic_optimization();
    // The former app checks the first supplied frame against the launch atoms.
    let incompatible = Frame {
        numbers: vec![2],
        positions_angstrom: vec![[0.; 3]],
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let frames = [incompatible, frame];
    let staged = stage(&doc, &launch, &frames, &result);
    assert!(matches!(
        staged.decision(&launch, &frames, false),
        StoreDecision::PauseForStereoReview(Err(ScienceError::ModelMismatch))
    ));
}

#[test]
fn changed_molecule_and_moved_model_notes_take_precedence() {
    let (mut doc, launch, frame, result, c) = stereogenic_optimization();
    let frames = std::slice::from_ref(&frame);
    doc.models[0].atoms[0].xyz[0] += 0.2;
    let moved = stage(&doc, &launch, frames, &result);
    for forced in [false, true] {
        assert!(matches!(
            moved.decision(&launch, frames, forced),
            StoreDecision::ProceedWithNote(
                "The 3D model changed during the calculation: the result is kept, the model is not moved."
            )
        ));
    }

    doc.atom_mut(c).unwrap().isotope = 13;
    let stale = stage(&doc, &launch, frames, &result);
    assert!(stale.details().model_moved);
    for forced in [false, true] {
        assert!(matches!(
            stale.decision(&launch, frames, forced),
            StoreDecision::ProceedWithNote(
                "The molecule changed during the calculation: the result is kept, the 3D model is unchanged."
            )
        ));
    }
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
                withheld: false,
            },
        )
    }
}

pub(crate) fn assert_native_json(doc: &Document, expected: &str) {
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

/// A 2→2 species inside its search's encounter complex, as `ts --rsk` and
/// the desktop store it: withheld, the complex stays and the species' own
/// model waits; applied, that model replaces the complex.
#[test]
fn a_withheld_species_leaves_the_encounter_complex() {
    use crate::calculation_model::{
        CalculationModel,
        stages::{self, Decision},
    };
    use crate::document::Point;
    use crate::models3d::{EncounterComplex, ForceField, Placed};

    let mut doc = Document::default();
    let ne = doc.add_atom("Ne", Point::default());
    let ar = doc.add_atom("Ar", Point::new(100., 0.));
    let placed = |id, x| Placed {
        id,
        xyz: [x, 0., 0.],
    };
    let mut complex = Model3d::new(
        &doc,
        vec![placed(ne, 0.), placed(ar, 3.5)],
        vec![],
        ForceField::default(),
    );
    complex.encounter = Some(EncounterComplex {
        form: vec![],
        break_: vec![],
        hydrogen_moves: vec![],
        method: crate::qcdata::XtbMethod::Gfn2Xtb,
        solvent: None,
        free_energy: false,
    });
    doc.models.push(complex);
    crate::models3d::require_version(&mut doc);
    let own = Model3d::new(&doc, vec![placed(ne, 0.)], vec![], ForceField::default());
    let staged = CalculationModel::new(&doc, own, None);
    assert!(staged.replaces_encounter());
    let Ok(Decision::Ready(launch)) =
        stages::decide(&doc, &[ne], 0, 0, false, Some(&staged), false)
    else {
        panic!("the species launches from its own model");
    };
    let frame = (*launch.frame).clone();
    let (_, _, _, mut result, _) = stereogenic_optimization();
    result.frame = frame.hash();
    result.input_frame = Some(frame.hash());
    let store = |withheld| {
        let input = StoreInput {
            launch: &launch,
            frames: std::slice::from_ref(&frame),
            result: &result,
            generated: Some(&staged),
            accepted: None,
            pushed: false,
            same_source: true,
            segments: &[],
            energy_arrow: None,
            withheld,
        };
        commit_store(prepare_store(&doc, input).unwrap())
            .unwrap()
            .document
    };
    let kept = store(true);
    assert_eq!(kept.science.results.len(), 1);
    assert_eq!(kept.models, doc.models, "the complex stays");
    let applied = store(false);
    assert!(applied.models.iter().all(|model| model.encounter.is_none()));
    assert!(
        applied
            .models
            .iter()
            .any(|model| model.linked_atoms == [ne])
    );
}
