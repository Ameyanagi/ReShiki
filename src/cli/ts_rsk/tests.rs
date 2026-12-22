use super::*;
use crate::cli::{
    USAGE,
    args::{self, Command},
    run_with,
};
use std::{ffi::OsString, fs, path::Path};

const DRAWING: &[u8] = include_bytes!("../../../tests/fixtures/octatriene-energy-profile.rsk");
const CLAISEN: &[u8] = include_bytes!(
    "../../../tests/fixtures/transition-state-endpoints/claisen-allyl-vinyl-ether.rsk"
);
#[cfg(feature = "test-fixtures")]
const SN2: &[u8] = include_bytes!(
    "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
);
#[cfg(feature = "test-fixtures")]
const BRIDGEHEAD: &[u8] = include_bytes!(
    "../../../tests/fixtures/transition-state-endpoints/sn2-bridgehead-bicyclooctane.rsk"
);
const ETHANE: &[u8] =
    include_bytes!("../../../tests/fixtures/transition-state-endpoints/ethane-linked-profile.rsk");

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
        parsed(&["--rsk", "drawing.rsk", "--force", "--gbsa", "water"]).unwrap_err(),
        "ts --rsk uses the drawing’s ALPB level. Use --solvent NAME or run ts with XYZ input for GBSA."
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

#[test]
fn either_arrow_or_no_arrow_selects_the_whole_claisen_step() {
    let mut doc = Document::from_native_file(CLAISEN).unwrap();
    let outer = doc.reactions.remove(0);
    for requested in [None, Some(19), Some(20)] {
        let reaction = select_arrow(&doc, requested).unwrap();
        assert_eq!(reaction.arrow, outer.arrow);
        assert_eq!(reaction.reactants, outer.reactants);
        assert_eq!(reaction.products, outer.products);
    }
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
    assert_eq!(code, USAGE, "{err}");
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
                withheld: false,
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

#[test]
fn failed_automatic_mapping_allows_an_energy_run() {
    use crate::document::MapOrigin;
    let mut doc = Document::from_native_file(CLAISEN).unwrap();
    let reaction = select_arrow(&doc, Some(19)).unwrap();
    let reactant_carbon = reaction.reactants[0]
        .atoms
        .iter()
        .copied()
        .find(|id| doc.atom(*id).unwrap().element == "C")
        .unwrap();
    let product_oxygen = reaction.products[0]
        .atoms
        .iter()
        .copied()
        .find(|id| doc.atom(*id).unwrap().element == "O")
        .unwrap();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.map_origin = MapOrigin::default();
    }
    for id in [reactant_carbon, product_oxygen] {
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = 1;
        atom.map_origin = MapOrigin::User;
    }
    let reason =
        crate::reaction_mapping::propose(&doc, reaction.arrow, Default::default()).unwrap_err();
    assert!(reason.contains("different elements"), "{reason}");
    let Command::TsRsk(command) = parsed(&["--rsk", "drawing.rsk", "--force"]).unwrap() else {
        panic!("expected drawing mode")
    };
    let (_, reviewed) = review_arrow(&doc, &reaction, &command, &mut |_| {}).unwrap();
    assert!(reviewed.search.is_none());
    assert_eq!(
        reviewed.barrier_refusal.as_ref().map(|r| r.reason()),
        Some(reason.as_str())
    );
}

#[tokio::test]
async fn an_ambiguous_no_change_map_requires_consent() {
    let mut doc = Document::from_native_file(ETHANE).unwrap();
    for atom in &mut doc.atoms {
        atom.map_num = 0;
        atom.map_origin = Default::default();
    }
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("input.rsk");
    let output = dir.path().join("output.rsk");
    fs::write(&input, doc.file_json().unwrap()).unwrap();
    fs::write(&output, b"original output").unwrap();
    let (code, _, err) = cli(&[
        "ts",
        "--rsk",
        input.to_str().unwrap(),
        "-o",
        output.to_str().unwrap(),
        "--force",
    ])
    .await;
    assert_eq!(code, USAGE, "{err}");
    assert!(err.contains("proposed atom map is ambiguous"), "{err}");
    assert_eq!(fs::read(output).unwrap(), b"original output");
}

#[tokio::test]
async fn a_drawn_transition_state_is_warned_before_the_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("claisen.rsk");
    fs::write(&input, CLAISEN).unwrap();
    let args = [
        "ts",
        "--rsk",
        input.to_str().unwrap(),
        "--arrow",
        "20",
        "--force",
    ];
    // The desktop warns about the drawn endpoint and shows the refusal at once.
    let (code, _, err) = cli(&args).await;
    assert_eq!(code, USAGE, "{err}");
    assert!(
        err.contains("A drawn endpoint is marked as a transition state."),
        "{err}"
    );
    assert!(err.contains("Explicit valence"), "{err}");
    assert_eq!(fs::read(input).unwrap(), CLAISEN);
}

#[tokio::test]
async fn an_explicit_resting_state_arrow_requires_the_scheme() {
    let mut doc = Document::from_native_file(ETHANE).unwrap();
    let atoms = doc.reactions[0].reactants[0].atoms.clone();
    reactions::set_resting_state(&mut doc, &atoms, true);
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("resting-state.rsk");
    let bytes = doc.file_json().unwrap();
    fs::write(&input, &bytes).unwrap();
    let arrow = doc.arrows[0].id.to_string();
    let (code, _, err) = cli(&[
        "ts",
        "--rsk",
        input.to_str().unwrap(),
        "--arrow",
        &arrow,
        "--force",
    ])
    .await;
    assert_eq!(code, USAGE, "{err}");
    assert!(err.contains("uses a resting-state scheme"), "{err}");
    assert_eq!(fs::read(input).unwrap(), bytes);
}

/// The same native workers run on the capture's build target because frame
/// hashes include every coordinate. The capture waited for desktop names.
/// `--method gfn2` saves the level the desktop set, and `--accept-proposed`
/// agrees to the correspondence accepted by Run.
#[cfg(all(
    feature = "test-fixtures",
    target_os = "macos",
    target_arch = "aarch64"
))]
#[test]
fn native_output_matches_the_named_desktop_claisen_save() {
    const CAPTURE: &[u8] = include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/claisen-desktop-save.rsk"
    );
    let mut drawing: serde_json::Value = serde_json::from_slice(CLAISEN).unwrap();
    drawing["view"] = serde_json::to_value(View::read(CAPTURE).unwrap()).unwrap();
    let (actual, _) = saved_by_cli(
        &serde_json::to_vec(&drawing).unwrap(),
        &["--arrow", "19", "--accept-proposed"],
        crate::cli::SUCCESS,
    );
    assert_native_output(&actual, CAPTURE);
}

/// `--method gfn2` saves the same level as the desktop. The ethane map is
/// complete and unambiguous, so the run proceeds without consent (D1).
#[cfg(feature = "test-fixtures")]
#[test]
fn endpoint_only_exit_one_saves_two_minima_and_refreshes_the_linked_profile() {
    let (actual, _) = saved_by_cli(ETHANE, &[], crate::cli::FAILURE);
    let doc: Document = serde_json::from_slice(&actual).unwrap();
    assert_eq!(doc.science.results.len(), 2);
    assert!(doc.science.results.iter().all(|stored| {
        stored.result.task == crate::qcdata::Task::Optimize
            && stored.result.status == crate::qcdata::Status::Converged
    }));
    let profile = doc.graphics[0].energy_profile.as_ref().unwrap();
    assert_eq!(profile.states[0].label, "ethane");
    assert_eq!(profile.states[1].label, "ethane");
    assert!(profile.states[1].energy_kcal.abs() < 1e-6);
    assert!(profile.states.iter().all(|state| state.geometry.is_some()));

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_native_output(
        &actual,
        include_bytes!(
            "../../../tests/fixtures/transition-state-endpoints/ethane-desktop-save.rsk"
        ),
    );
}

/// Cl⁻ + CH₃Br → CH₃Cl + Br⁻ with no 3D models: `ts --rsk` runs the 2→2
/// search as Calculate → Run does, from both reactants' encounter complex,
/// which stays in the drawing with the result. Its reaction energy comes
/// from the separated species, as on the desktop card.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_two_to_two_search_starts_from_the_encounter_complex() {
    let (doc, stdout) = sn2_search(SN2, &[]);
    let stored = doc
        .science
        .results
        .iter()
        .find(|stored| crate::xtb_data::ts::saved_search(&stored.result).is_some())
        .expect("the search is stored");
    let search = crate::xtb_data::ts::saved_search(&stored.result).unwrap();
    assert_eq!(search.arrow, Some(19));
    // Saved with the search, so a reopened card reads the barrier from the
    // separated species, as after a desktop search.
    assert!(crate::reaction_energy::saved_separated_barrier(&stored.result).is_some());
    assert_eq!(
        search
            .independent_endpoints
            .as_ref()
            .map(|endpoints| endpoints.frames.each_ref().map(Vec::len)),
        Some([2, 2])
    );
    let complex = doc
        .models
        .iter()
        .find(|model| model.encounter.is_some())
        .expect("the encounter complex stays in the drawing");
    assert!([1, 2, 3].iter().all(|id| complex.linked_atoms.contains(id)));
    let alone = |atoms: &[u64]| {
        doc.science
            .results
            .iter()
            .find_map(|stored| {
                let link = doc.science.attachment(stored.attachment)?;
                let mut drawn: Vec<u64> = link.atoms.iter().flatten().copied().collect();
                drawn.sort_unstable();
                (stored.result.task == crate::qcdata::Task::Optimize && drawn == atoms)
                    .then_some(stored.result.energy_hartree?)
            })
            .expect("each species optimized alone")
    };
    let separated =
        (alone(&[13, 14, 15, 16, 17]) + alone(&[18]) - alone(&[1]) - alone(&[2, 3, 4, 5, 6]))
            * crate::qcdata::KCAL_PER_HARTREE;
    let energy = format!(
        "Reaction energy · {} · separated species",
        EnergyUnit::default().format(separated)
    );
    assert!(
        stdout.lines().any(|line| line == energy),
        "{energy}\n{stdout}"
    );
    assert!(
        stdout.lines().any(|line| line.starts_with("Barrier · ")
            && line.ends_with(" · from the encounter complex")),
        "{stdout}"
    );
}

/// The same search at another solvent: each reactant inside the saved
/// complex is optimized in a model of its own, as in the desktop, and the
/// search runs again.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_two_to_two_rerun_optimizes_each_reactant_outside_the_complex() {
    let gas = serde_json::to_vec(&sn2_search(SN2, &[]).0).unwrap();
    let (doc, _) = sn2_search(&gas, &["--solvent", "water"]);
    for atom in [1, 2] {
        assert!(
            doc.science.results.iter().any(|stored| {
                let crate::qcdata::Settings::Xtb(settings) = &stored.result.settings else {
                    return false;
                };
                stored.result.task == crate::qcdata::Task::Optimize
                    && settings
                        .solvent
                        .as_ref()
                        .is_some_and(|solvent| solvent.name == "water")
                    && doc
                        .science
                        .attachment(stored.attachment)
                        .is_some_and(|link| link.atoms.contains(&Some(atom)))
            }),
            "reactant of atom {atom} optimized in water"
        );
    }
    let searches = doc
        .science
        .results
        .iter()
        .filter_map(|stored| crate::xtb_data::ts::saved_search(&stored.result))
        .count();
    assert_eq!(searches, 2, "the water search is stored beside the gas one");
}

/// A profile linked to the SN2 arrow, then the search again: the profile
/// places the saddle between the separated species, at its barrier from
/// them, as the desktop does.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_two_to_two_search_places_its_saddle_on_a_linked_profile() {
    let doc = sn2_with_linked_profile();
    let search = doc
        .science
        .results
        .iter()
        .rev()
        .find(|stored| crate::xtb_data::ts::saved_search(&stored.result).is_some())
        .expect("the search is stored");
    let (barrier, _) = crate::reaction_energy::saved_separated_barrier(&search.result).unwrap();
    let profile = doc
        .graphics
        .iter()
        .find_map(|graphic| graphic.energy_profile.as_deref())
        .unwrap();
    use crate::graphics::EnergyProfileStateKind as Kind;
    let kinds: Vec<_> = profile.states.iter().map(|state| state.kind).collect();
    assert_eq!(
        kinds,
        [Kind::Reactant, Kind::TransitionState, Kind::Product]
    );
    assert!((profile.states[1].energy_kcal - barrier).abs() < 1e-6);
    assert!(
        profile.states[1].geometry.is_some(),
        "the saddle's thumbnail"
    );
}

/// Cl⁻ + 1-bromobicyclo[2.2.2]octane: the bridgehead's backside points into
/// the cage, so no encounter complex can be placed. As in the desktop, the
/// species just optimized still give the reaction energy, each optimized
/// once, and the drawing is written.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_blocked_two_to_two_keeps_its_species_energies() {
    let flags = ["--arrow", "21", "--accept-proposed"];
    let (written, output) = saved_by_cli(BRIDGEHEAD, &flags, crate::cli::FAILURE);
    let doc: Document = serde_json::from_slice(&written).unwrap();
    assert!(
        output.contains("Barrier search failed: Can't build the encounter complex"),
        "{output}"
    );
    assert!(output.contains("Endpoint energy only"), "{output}");
    assert!(
        output
            .lines()
            .any(|line| line.starts_with("Reaction energy · ")
                && line.ends_with(" · separated species")),
        "{output}"
    );
    let species: [Vec<u64>; 4] = [vec![1], (2..=10).collect(), (11..=19).collect(), vec![20]];
    for atoms in species {
        let runs = doc
            .science
            .results
            .iter()
            .filter(|stored| {
                let Some(link) = doc.science.attachment(stored.attachment) else {
                    return false;
                };
                let mut drawn: Vec<u64> = link.atoms.iter().flatten().copied().collect();
                drawn.sort_unstable();
                stored.result.task == crate::qcdata::Task::Optimize && drawn == atoms
            })
            .count();
        assert_eq!(runs, 1, "species {atoms:?} optimized once");
    }
    assert!(doc.models.iter().all(|model| model.encounter.is_none()));

    // Again at the same level, to a new file: every species is reused and
    // the complex still can't be placed, but the file asked for is written.
    let (again, output) = saved_by_cli(&written, &flags, crate::cli::FAILURE);
    let again: Document = serde_json::from_slice(&again).unwrap();
    assert_eq!(again.science.results.len(), doc.science.results.len());
    assert!(output.contains("No new calculation result · "), "{output}");
}

/// A verified gas search with its linked profile, its saddle set as the
/// zero, then a water rerun whose species finish but whose search fails:
/// the command line keeps the gas profile and its zero, as the desktop does,
/// rather than a two-state profile in water. No option makes a search fail
/// on demand, so this runs the refresh that path makes on a water rerun's
/// species with its search taken out.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_failed_solvent_rerun_keeps_the_gas_profile() {
    let mut gas = sn2_with_linked_profile();
    let figure = gas
        .graphics
        .iter_mut()
        .find_map(|graphic| graphic.energy_profile.as_deref_mut())
        .unwrap();
    assert_eq!(figure.states.len(), 3);
    assert!(figure.set_zero(1));
    let (water, _) = sn2_search(&serde_json::to_vec(&gas).unwrap(), &["--solvent", "water"]);
    let search = water
        .science
        .results
        .iter()
        .rev()
        .find(|stored| crate::xtb_data::ts::saved_search(&stored.result).is_some())
        .map(|stored| Arc::clone(&stored.result))
        .unwrap();
    let species = EndpointResult::saved_separated(&water, &search).expect("water species");
    let mut failed = water;
    failed
        .science
        .results
        .retain(|stored| !Arc::ptr_eq(&stored.result, &search));
    failed.graphics.clone_from(&gas.graphics);

    let Command::TsRsk(command) = parsed(&[
        "--rsk",
        "in.rsk",
        "--force",
        "--arrow",
        "19",
        "--accept-proposed",
        "--solvent",
        "water",
    ])
    .unwrap() else {
        panic!("expected drawing mode")
    };
    // Species names come from the naming worker, as in the command line.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _names = runtime.enter();
    let reaction = select_arrow(&failed, Some(19)).unwrap();
    let (_, reviewed) = review_arrow(&failed, &reaction, &command, &mut |_| {}).unwrap();
    let labels = ProfileLabels {
        names: SpeciesNames::collect(&failed, [&reaction]),
        unit: EnergyUnit::default(),
    };
    let reset = labels.refresh_arrow(&mut failed, 19, None, Some((&reviewed.species, &species)));
    assert!(!reset, "the zero stays on the saddle");
    assert_eq!(failed.graphics, gas.graphics, "the gas profile stays");
}

/// A verified gas search with its linked profile and the saddle as its
/// zero, then a g-xTB refinement of it that found no reliable saddle, then
/// the search in water. The card stays on the gas parent, so the command
/// line keeps the three states and their zero through the water species,
/// and the water saddle takes the zero after them.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_failed_refinement_leaves_the_profile_on_its_parent() {
    let mut gas = sn2_with_linked_profile();
    gas.graphics
        .iter_mut()
        .find_map(|graphic| graphic.energy_profile.as_deref_mut())
        .map(|figure| assert!(figure.set_zero(1)))
        .unwrap();
    let parent = gas
        .science
        .results
        .iter()
        .rev()
        .find(|stored| crate::xtb_data::ts::saved_search(&stored.result).is_some())
        .unwrap()
        .clone();
    let mut failed = (*parent.result).clone();
    let crate::qcdata::Settings::Xtb(settings) = &mut failed.settings else {
        unreachable!()
    };
    settings.method = XtbMethod::GXtb;
    let run = failed.run.as_mut().unwrap();
    let search = run.transition_state.as_mut().unwrap();
    search.method = XtbMethod::GXtb;
    search.refined_from = parent.result.transition_state_id();
    search.saddle_converged = false;
    let mut refinement = parent;
    refinement.result = Arc::new(failed);
    gas.science.results.push(refinement);

    let (water, _) = sn2_search(&serde_json::to_vec(&gas).unwrap(), &["--solvent", "water"]);
    let figure = water
        .graphics
        .iter()
        .find_map(|graphic| graphic.energy_profile.as_deref())
        .unwrap();
    assert_eq!(figure.states.len(), 3);
    assert_eq!(
        figure.reference.as_ref().and_then(|zero| zero.state),
        Some(1),
        "the saddle stays the zero"
    );
    let (answer, _) = profile::saved_arrow_search(&gas, 19).unwrap();
    assert!(
        crate::xtb_data::ts::saved_search(answer).is_some_and(|s| s.refined_from.is_none()),
        "the card answers the parent"
    );
}

/// A drawing whose 2→2 search was saved without its separated species, as
/// before they were saved, with a linked profile. The species run again at
/// the same level and the search fails: the command line draws the profile
/// from those species and saves them with the search, as the desktop does,
/// so the reopened card reads the barrier the profile shows. No option
/// makes a search fail on demand, so this runs the species step the failed
/// path runs, on species already at that level.
#[cfg(feature = "test-fixtures")]
#[test]
fn a_failed_same_level_rerun_saves_the_reference_its_profile_shows() {
    let mut doc = sn2_with_linked_profile();
    let stored = doc
        .science
        .results
        .iter_mut()
        .rev()
        .find(|stored| crate::xtb_data::ts::saved_search(&stored.result).is_some())
        .unwrap();
    let mut search = (*stored.result).clone();
    search
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap()
        .separated_reactants_hartree = None;
    stored.result = Arc::new(search);
    let search = Arc::clone(&stored.result);
    assert!(reaction_energy::saved_separated_barrier(&search).is_none());

    let Command::TsRsk(command) = parsed(&[
        "--rsk",
        "in.rsk",
        "--force",
        "--arrow",
        "19",
        "--accept-proposed",
    ])
    .unwrap() else {
        panic!("expected drawing mode")
    };
    // Species names come from the naming worker, as in the command line.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _names = runtime.enter();
    let reaction = select_arrow(&doc, Some(19)).unwrap();
    let (_, reviewed) = review_arrow(&doc, &reaction, &command, &mut |_| {}).unwrap();
    let labels = ProfileLabels {
        names: SpeciesNames::collect(&doc, [&reaction]),
        unit: EnergyUnit::default(),
    };
    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let mut batch = Batch::new(
        &doc,
        19,
        reviewed.species.clone(),
        CalcTask::Optimize,
        level,
    )
    .unwrap_or_else(|_| panic!("the species batch starts"));
    let mut warnings = Vec::new();
    let endpoints = run_batch(
        &mut doc,
        &mut batch,
        (&command, false),
        &labels,
        1,
        &Cancel::default(),
        &mut |line| warnings.push(line),
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    labels.refresh_arrow(&mut doc, 19, None, Some((&reviewed.species, &endpoints)));

    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    // The search the card answers, the newest.
    let search = reopened
        .science
        .results
        .iter()
        .rev()
        .find(|stored| crate::xtb_data::ts::saved_search(&stored.result).is_some())
        .unwrap();
    let (barrier, _) = reaction_energy::saved_separated_barrier(&search.result)
        .expect("the reopened card's separated barrier");
    let figure = reopened
        .graphics
        .iter()
        .find_map(|graphic| graphic.energy_profile.as_deref())
        .unwrap();
    assert_eq!(figure.states.len(), 3);
    assert!(
        (figure.states[1].energy_kcal - figure.states[0].energy_kcal - barrier).abs() < 1e-6,
        "{} vs {barrier}",
        figure.states[1].energy_kcal - figure.states[0].energy_kcal
    );
}

/// The SN2 search, then again with a profile linked to its arrow.
#[cfg(feature = "test-fixtures")]
fn sn2_with_linked_profile() -> Document {
    let (doc, _) = sn2_search(SN2, &[]);
    let reaction = crate::reactions::preview(&doc, 19).unwrap();
    let mut graphic =
        serde_json::from_slice::<serde_json::Value>(ETHANE).unwrap()["graphics"][0].clone();
    graphic["id"] = doc.next_id().into();
    graphic["energy_profile"]["source"] = 19.into();
    graphic["energy_profile"]["source_key"] =
        crate::reaction_profile::source_key(&doc, &reaction).into();
    let mut input = serde_json::to_value(&doc).unwrap();
    input["graphics"].as_array_mut().unwrap().push(graphic);
    sn2_search(&serde_json::to_vec(&input).unwrap(), &[]).0
}

#[cfg(feature = "test-fixtures")]
fn sn2_search(bytes: &[u8], flags: &[&str]) -> (Document, String) {
    let flags = [&["--arrow", "19", "--accept-proposed"], flags].concat();
    let (written, stdout) = saved_by_cli(bytes, &flags, crate::cli::SUCCESS);
    (serde_json::from_slice(&written).unwrap(), stdout)
}

#[cfg(feature = "test-fixtures")]
fn saved_by_cli(bytes: &[u8], flags: &[&str], expected_code: i32) -> (Vec<u8>, String) {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.rsk");
    let output = directory.path().join("output.rsk");
    fs::write(&input, bytes).unwrap();
    let executable = std::env::var_os("RESHIKI_NAMING_HELPER")
        .expect("set RESHIKI_NAMING_HELPER to the built reshiki binary");
    let process = std::process::Command::new(executable)
        .args(["--cli", "ts", "--rsk"])
        .arg(&input)
        .args(["--method", "gfn2"])
        .args(flags)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(
        process.status.code(),
        Some(expected_code),
        "{}\n{}",
        String::from_utf8_lossy(&process.stdout),
        String::from_utf8_lossy(&process.stderr),
    );
    let written = fs::read(&output).unwrap();
    assert_eq!(View::read(&written), View::read(bytes));
    assert_eq!(fs::read(input).unwrap(), bytes);
    // Standard output, then the diagnostics.
    let mut output = String::from_utf8(process.stdout).unwrap();
    output.push_str(&String::from_utf8(process.stderr).unwrap());
    (written, output)
}

#[cfg(all(
    feature = "test-fixtures",
    target_os = "macos",
    target_arch = "aarch64"
))]
fn assert_native_output(written: &[u8], capture: &[u8]) {
    use crate::calculation_result::tests::assert_native_json;
    assert_eq!(View::read(written), View::read(capture));
    let mut actual: Document = serde_json::from_slice(written).unwrap();
    let mut desktop: Document = serde_json::from_slice(capture).unwrap();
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
