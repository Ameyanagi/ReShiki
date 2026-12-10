use super::*;
use crate::calculation_result::OrbitalRefresh;
use crate::document::{History, Point};
use crate::graphics::{EnergyProfileGeometry, Graphic};
use crate::orbital_levels::Column;
use crate::qcdata::{Frame, Status};
use crate::reaction_energy::Totals;
use crate::transaction;
use crate::xtb_data::{Level, arrow::reaction_label, ts::assess_result};
use serde::Deserialize;

const CAPTURE: &str = include_str!("tests/desktop-profile-capture.txt");
const INPUTS: &str = include_str!("tests/desktop-profile-inputs.jsonl");

#[derive(Deserialize)]
struct Replay {
    before: Document,
    staged: Option<Document>,
    row_arrow: Option<u64>,
    recipe: Option<Recipe>,
    fresh: Option<EnergyProfile>,
    mo: Option<MoRecipe>,
}

#[derive(Deserialize)]
struct Recipe {
    arrow: u64,
    unit: EnergyUnit,
    energy: f64,
    #[serde(flatten)]
    source: Source,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Source {
    Search {
        result: usize,
        barrier: Option<f64>,
    },
    Endpoints {
        level: crate::science::Level,
        gibbs: Option<f64>,
        frames: [Vec<Arc<Frame>>; 2],
    },
}

#[derive(Deserialize)]
struct MoRecipe {
    atoms: Vec<Option<u64>>,
    result_key: String,
    columns: Vec<Column>,
    alpha_gap: bool,
}

impl Replay {
    fn read(case: &str) -> Self {
        let input_case = if case == "stale-source" {
            "rerun"
        } else {
            case
        };
        let prefix = format!(r#"{{"case":"{input_case}","#);
        let input = INPUTS
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap();
        let mut replay: Self = serde_json::from_str(input).unwrap();
        if case == "stale-source" {
            for doc in [&mut replay.before, replay.staged.as_mut().unwrap()] {
                let profile = doc.graphics[0].energy_profile.as_mut().unwrap();
                profile.source_key = "b".repeat(64);
            }
        }
        replay
    }

    fn build_profile(&self) -> EnergyProfile {
        let Recipe {
            arrow,
            unit,
            energy,
            source,
        } = self.recipe.as_ref().unwrap();
        let doc = self.staged.as_ref().unwrap_or(&self.before);
        let reaction = reactions::preview(doc, *arrow).unwrap();
        let names = reaction_label(doc, Some(&reaction), |_| None).endpoint_names();
        let actual = match source {
            Source::Search { result, barrier } => {
                let result = &doc.science.results[*result].result;
                let assessment = assess_result(result, None);
                let (refined, delta) = search_energies(result, assessment.refined_kcal).unwrap();
                assert_eq!(Some(refined), *barrier);
                assert_eq!(delta, *energy);
                resolved_profile(
                    doc,
                    &reaction,
                    Some((result, (refined, delta))),
                    false,
                    None,
                    || names,
                    *unit,
                )
                .unwrap()
            }
            Source::Endpoints {
                level,
                gibbs,
                frames,
            } => {
                let batch = EndpointResult {
                    totals: Totals {
                        level: Level::from_doc(level),
                        energy: *energy,
                        gibbs: *gibbs,
                        reactants: None,
                    },
                    frames: frames.clone(),
                };
                resolved_profile(doc, &reaction, None, false, Some(&batch), || names, *unit)
                    .unwrap()
            }
        };
        assert_eq!(
            serde_json::to_string(&actual).unwrap(),
            serde_json::to_string(self.fresh.as_ref().unwrap()).unwrap()
        );
        actual
    }

    fn commit(&self, doc: Document, case: &str) {
        assert_undoable_native_edit(doc, self.before.clone(), self.row_arrow, captured(case));
    }
}

mod path;

fn assert_undoable_native_edit(
    mut doc: Document,
    before: Document,
    row_arrow: Option<u64>,
    expected: &str,
) {
    let edit = transaction::prepare_edit(&mut doc, before.clone(), |doc, before| {
        if let Some(arrow) = row_arrow {
            transaction::reconcile_with_reaction_row(doc, before, arrow)
        } else {
            transaction::reconcile(doc, before)
        }
    })
    .unwrap();
    let mut history = History::default();
    assert!(edit.commit(&mut doc, &mut history, false).recorded);
    assert_native_json(&doc, expected);
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(!history.can_undo());
}

fn captured(case: &str) -> &str {
    CAPTURE
        .lines()
        .find_map(|line| {
            let (name, json) = line.split_once('\t')?;
            (name == case).then_some(json)
        })
        .unwrap()
}

fn assert_native_json(doc: &Document, expected: &str) {
    let mut native = doc.current();
    let captured: Document = serde_json::from_str(expected).unwrap();
    // macOS and Linux text measurement can shift captions and labels by
    // about 0.4 units. The 3D model placed below a caption moves with it.
    // Only these positions may differ by up to one unit per coordinate.
    let near = |a: Point, b: Point| (a.x - b.x).abs() <= 1. && (a.y - b.y).abs() <= 1.;
    for (text, expected) in native.annotations.iter_mut().zip(&captured.annotations) {
        assert_eq!(text.id, expected.id);
        assert!(
            near(text.position, expected.position),
            "caption {} moved",
            text.id
        );
        text.position = expected.position;
    }
    for (model, expected) in native.models.iter_mut().zip(&captured.models) {
        assert!(near(model.offset, expected.offset), "3D model offset moved");
        model.offset = expected.offset;
    }
    let actual = serde_json::to_string(&native).unwrap();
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

fn replay_refresh(case: &str) {
    let replay = Replay::read(case);
    let mut doc = replay.staged.as_ref().unwrap().clone();
    let recipe = replay.recipe.as_ref().unwrap();
    assert!(linked_reaction(&doc, recipe.arrow).is_some());
    let fresh = replay.build_profile();
    assert!(!refresh_arrow(&mut doc, fresh));
    replay.commit(doc, case);
}

#[test]
fn rerun_refresh_preserves_authored_profile_edits() {
    replay_refresh("rerun");
}

#[test]
fn only_the_new_usable_search_supplies_a_refresh() {
    // Mirrors rerun_updates_the_profile_with_one_undo_and_keeps_its_frame_and_style
    // and reassigned_reactant_keeps_the_finished_rerun_off_the_card_and_profile
    // in src/app/xtb/ts/tests/placed_profile.rs.
    let replay = Replay::read("rerun");
    let doc = replay.staged.as_ref().unwrap();
    let [older @ .., latest] = doc.science.results.as_slice() else {
        panic!("expected the staged rerun");
    };
    let previous = &older.last().unwrap().result;
    let result = &latest.result;
    assert!(!is_new_arrow_answer(doc, Some(previous), false, None));
    assert!(is_new_arrow_answer(doc, Some(result), false, None));
    assert!(!is_new_arrow_answer(doc, Some(result), true, None));

    let recipe = replay.recipe.as_ref().unwrap();
    let reaction = linked_reaction(doc, recipe.arrow).unwrap();
    let assessment = assess_result(result, None);
    let energies = search_energies(result, assessment.refined_kcal).unwrap();
    let names = || reaction_label(doc, Some(&reaction), |_| None).endpoint_names();
    let search = Some((result.as_ref(), energies));
    assert_eq!(
        resolved_profile(doc, &reaction, search, false, None, names, recipe.unit),
        replay.fresh
    );
    assert!(resolved_profile(doc, &reaction, search, true, None, names, recipe.unit).is_none());
}

#[test]
fn a_finished_endpoint_batch_supplies_a_refresh() {
    // The endpoint-batch capture in desktop-profile-capture.txt completes the
    // same ordinary worker Done event used in src/app/xtb/ts/energy/tests.rs.
    let replay = Replay::read("endpoint-batch");
    let doc = replay.staged.as_ref().unwrap();
    let recipe = replay.recipe.as_ref().unwrap();
    let Source::Endpoints {
        level,
        gibbs,
        frames,
    } = &recipe.source
    else {
        panic!("expected endpoint energies from the desktop capture");
    };
    let batch = EndpointResult {
        totals: Totals {
            level: Level::from_doc(level),
            energy: recipe.energy,
            gibbs: *gibbs,
            reactants: None,
        },
        frames: frames.clone(),
    };
    assert!(is_new_arrow_answer(doc, None, true, Some(&batch)));
    let reaction = linked_reaction(doc, recipe.arrow).unwrap();
    let names = || reaction_label(doc, Some(&reaction), |_| None).endpoint_names();
    assert_eq!(
        resolved_profile(
            doc,
            &reaction,
            None,
            false,
            Some(&batch),
            names,
            recipe.unit
        ),
        replay.fresh
    );
}

#[test]
fn endpoint_batch_takes_precedence_over_current_and_stale_searches() {
    // App::xtb_resolved_profile at b55650778 returns the endpoint profile
    // before looking at the search's staleness or assessed energies.
    let replay = Replay::read("rerun");
    let doc = replay.staged.as_ref().unwrap();
    let recipe = replay.recipe.as_ref().unwrap();
    let reaction = linked_reaction(doc, recipe.arrow).unwrap();
    let result = &doc.science.results.last().unwrap().result;
    let assessment = assess_result(result, None);
    let energies = search_energies(result, assessment.refined_kcal).unwrap();
    let batch = EndpointResult {
        totals: Totals {
            level: Level::gas(crate::qcdata::XtbMethod::Gfn2Xtb),
            energy: energies.1 + 10.,
            gibbs: None,
            reactants: None,
        },
        frames: [vec![], vec![]],
    };
    for stale in [false, true] {
        let profile = resolved_profile(
            doc,
            &reaction,
            Some((result, energies)),
            stale,
            Some(&batch),
            || ["Reactant".into(), "Product".into()],
            recipe.unit,
        )
        .unwrap();
        assert_eq!(
            profile
                .states
                .iter()
                .map(|state| (state.kind, state.energy_kcal))
                .collect::<Vec<_>>(),
            [(Kind::Reactant, 0.), (Kind::Product, batch.totals.energy)]
        );
    }
}

#[test]
fn profile_follows_the_endpoint_energy_batch() {
    replay_refresh("endpoint-batch");
}

#[test]
fn endpoint_profile_keeps_each_sides_geometry_and_the_energy_difference() {
    let doc = Document::default();
    let reaction = Reaction::new(7);
    let level = Level::gas(crate::qcdata::XtbMethod::Gfn2Xtb);
    let frame = |positions_angstrom| Frame {
        numbers: vec![1, 1],
        positions_angstrom,
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let frames = [
        frame(vec![[3., 2., -4.], [3.75, 2., -4.]]),
        frame(vec![[-2., 1., 2.], [-1.5, 1., 2.]]),
    ];
    let delta = -6.25;
    let batch = EndpointResult {
        totals: Totals {
            level,
            energy: delta,
            gibbs: None,
            reactants: None,
        },
        frames: frames.map(|frame| vec![Arc::new(frame)]),
    };
    let names = ["Reactant".into(), "Product".into()];
    let unit = EnergyUnit::KjPerMol;
    let profile = from_endpoints(&doc, &reaction, &batch, None, names, unit);

    // The original xtb_endpoint_energy_profile gives R zero and P the
    // batch total. Its profile_side shifts each frame to x=0 and centers y/z.
    assert_eq!(profile.unit, unit);
    assert_eq!(profile.method, "GFN2-xTB");
    let [reactant, product] = profile.states.as_slice() else {
        panic!("expected two endpoints")
    };
    for (state, kind, label, energy, length) in [
        (reactant, Kind::Reactant, "Reactant", 0., 0.75),
        (product, Kind::Product, "Product", delta, 0.5),
    ] {
        assert_eq!(state.kind, kind);
        assert_eq!(state.label, label);
        assert_eq!(state.energy_kcal, energy);
        assert_eq!(
            state.geometry,
            Some(EnergyProfileGeometry {
                frame: frame(vec![[0., 0., 0.], [length, 0., 0.]]),
                bonds: vec![[0, 1]],
                forming: vec![],
                breaking: vec![],
            })
        );
    }
    assert_eq!(
        profile.steps,
        [EnergyProfileStep {
            unresolved: false,
            from: 0,
            to: 1,
            transition: None,
            source: None,
            source_key: None,
            irc: vec![],
        }]
    );
}

#[test]
fn unreliable_search_with_endpoint_energy_supplies_no_refresh_energies() {
    let replay = Replay::read("rerun");
    let mut result =
        Arc::unwrap_or_clone(replay.staged.unwrap().science.results.pop().unwrap().result);
    result.status = Status::NotConverged {
        reason: "saddle refinement did not converge".into(),
    };
    // The original desktop's path_endpoint_energy returned None before
    // looking up the endpoints when the presentation held no verified barrier.
    assert!(reaction_energy_kcal(&result).is_some());
    let assessment = assess_result(&result, None);
    assert_eq!(search_energies(&result, assessment.refined_kcal), None);
}

#[test]
fn refresh_skips_a_stale_profile_source() {
    replay_refresh("stale-source");
}

#[test]
fn refresh_keeps_the_scheme_with_the_same_first_arrow() {
    replay_refresh("scheme-refusal");
}

#[test]
fn irc_sampled_profile_matches_desktop_placement() {
    let case = "irc-sampled";
    let replay = Replay::read(case);
    let original: Document = serde_json::from_str(captured(case)).unwrap();
    // Placement is a separate edit. Use the desktop's frame, then insert the
    // library-built profile to verify the native figure and sample data.
    let mut graphic = original.graphics.into_iter().next().unwrap();
    graphic.energy_profile = Some(Box::new(replay.build_profile()));
    let mut doc = replay.before.clone();
    doc.graphics.push(graphic);
    replay.commit(doc, case);
}

#[test]
fn result_replacement_relinks_only_the_linked_mo_diagram() {
    let case = "mo-relink";
    let replay = Replay::read(case);
    let mut doc = replay.staged.as_ref().unwrap().clone();
    let mo = replay.mo.as_ref().unwrap();
    let result_key = crate::science::result_key(&doc.science.results.last().unwrap().result);
    assert_eq!(result_key, mo.result_key);
    let mut orphan = doc.graphics[0].clone();
    orphan.id = doc.next_id();
    let diagram = orphan.mo.as_deref_mut().unwrap();
    assert!(diagram.linked && mo.atoms.contains(&None));
    diagram.molecule = None;
    doc.graphics.push(orphan.clone());
    OrbitalRefresh {
        columns: mo.columns.clone(),
        alpha_gap: mo.alpha_gap,
    }
    .relink(&mut doc, &mo.atoms, &result_key);
    assert_eq!(doc.graphics.pop(), Some(orphan));
    replay.commit(doc, case);
}

fn figure(steps: usize, energy: f64) -> EnergyProfile {
    let mut states = vec![state(Kind::Reactant, "R".into(), 0.)];
    let mut path = Vec::new();
    for index in 0..steps {
        states.push(state(
            Kind::TransitionState,
            format!("TS{}‡", index + 1),
            20.,
        ));
        states.push(state(
            if index + 1 == steps {
                Kind::Product
            } else {
                Kind::Intermediate
            },
            "P".into(),
            energy,
        ));
        path.push(EnergyProfileStep {
            unresolved: false,
            from: index * 2,
            to: index * 2 + 2,
            transition: Some(index * 2 + 1),
            source: None,
            source_key: (index > 0).then(|| "b".repeat(64)),
            irc: vec![],
        });
    }
    EnergyProfile::new(7, "a".repeat(64), "GFN2-xTB".into(), states, path)
}

#[test]
fn single_arrow_refresh_cannot_replace_a_scheme_with_the_same_first_arrow() {
    let mut doc = Document::default();
    for (index, profile) in [figure(1, -3.), figure(2, -8.)].into_iter().enumerate() {
        doc.graphics.push(Graphic::energy_profile(
            index as u64 + 1,
            Point::new(0., 0.),
            Point::new(100., 100.),
            profile,
            Default::default(),
        ));
    }
    let scheme = doc.graphics[1].clone();
    refresh_arrow(&mut doc, figure(1, -5.));
    assert_eq!(
        doc.graphics[0]
            .energy_profile
            .as_deref()
            .unwrap()
            .states
            .last()
            .unwrap()
            .energy_kcal,
        -5.
    );
    assert_eq!(doc.graphics[1], scheme);
}
