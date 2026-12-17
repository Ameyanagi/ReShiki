use super::*;
use crate::app::xtb::level::Level;
use reshiki::qcdata;
#[cfg(not(target_arch = "wasm32"))]
use reshiki::qcdata::KCAL_PER_HARTREE;
#[cfg(not(target_arch = "wasm32"))]
use reshiki::{
    qcdata::Frame,
    reaction_energy::{matches_minimum as matching, totals},
};

#[cfg(not(target_arch = "wasm32"))]
fn result(energy: f64) -> (Frame, CalcResult) {
    let frame = Frame {
        numbers: vec![8, 1, 1],
        positions_angstrom: crate::app::xtb::tests::START.to_vec(),
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    let mut result = crate::app::xtb::run::example_computed(energy, 1.)
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &crate::app::xtb::run::example_engine(),
            None,
        )
        .unwrap();
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.convergence = Some(qcdata::Convergence::Normal);
    }
    (frame, result)
}

fn species(product: bool, coefficient: u32) -> Species {
    Species {
        atoms: vec![1],
        coefficient,
        product,
        charge: 0,
        multiplicity: 1,
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn scheme_reuse_accepts_tight_electronic_minima_but_checks_state_method_and_freshness() {
    let mut doc = Document::default();
    let atom = doc.add_atom("O", reshiki::document::Point::default());
    let (frame, mut result) = result(-1.);
    result.input_frame = Some(frame.hash());
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.convergence = Some(qcdata::Convergence::Tight);
    }
    let launch = science::Launch {
        frame: Arc::new(frame),
        atoms: vec![Some(atom), None, None],
        baseline: science::baseline(&doc, &[atom]),
    };
    science::attach(&mut doc, &launch, Vec::new(), result).unwrap();
    let method = qcdata::XtbMethod::Gfn2Xtb;
    assert!(scheme_reusable(&doc, &[atom], 0, 1, Level::gas(method), false).is_some());
    assert!(scheme_reusable(&doc, &[atom], 0, 1, Level::gas(method), true).is_none());
    assert!(scheme_reusable(&doc, &[atom], 1, 1, Level::gas(method), false).is_none());
    assert!(scheme_reusable(&doc, &[atom], 0, 3, Level::gas(method), false).is_none());
    assert!(
        scheme_reusable(
            &doc,
            &[atom],
            0,
            1,
            Level::gas(qcdata::XtbMethod::GXtb),
            false
        )
        .is_none()
    );
    doc.atom_mut(atom).unwrap().isotope = 18;
    assert!(scheme_reusable(&doc, &[atom], 0, 1, Level::gas(method), false).is_none());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_frequency_request_finds_older_eligible_thermo_before_a_newer_electronic_result() {
    let mut doc = Document::default();
    let atom = doc.add_atom("O", reshiki::document::Point::default());
    let (frame, mut electronic) = result(-0.9);
    let input = frame.hash();
    electronic.input_frame = Some(input);
    let report =
        crate::app::xtb::tests::optfreq(&frame.positions_angstrom, &frame.positions_angstrom);
    let mut thermo = report
        .computed
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &crate::app::xtb::run::example_engine(),
            None,
        )
        .unwrap();
    thermo.input_frame = Some(input);
    if let qcdata::Settings::Xtb(settings) = &mut thermo.settings {
        settings.convergence = Some(qcdata::Convergence::Tight);
    }
    let launch = science::Launch {
        frame: Arc::new(frame),
        atoms: vec![Some(atom), None, None],
        baseline: science::baseline(&doc, &[atom]),
    };
    science::attach(&mut doc, &launch, Vec::new(), thermo).unwrap();
    science::attach(&mut doc, &launch, Vec::new(), electronic).unwrap();
    let method = qcdata::XtbMethod::Gfn2Xtb;
    let (_, electronic, _) =
        scheme_reusable(&doc, &[atom], 0, 1, Level::gas(method), false).unwrap();
    assert_eq!(electronic.energy_hartree, Some(-0.9));
    assert!(electronic.thermo.is_none());
    let (_, thermo, _) = scheme_reusable(&doc, &[atom], 0, 1, Level::gas(method), true).unwrap();
    assert!(thermo.thermo.is_some());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn totals_use_products_minus_reactants_and_each_coefficient() {
    let (_, a) = result(-1.);
    let (_, b) = result(-0.75);
    let (_, c) = result(-1.4);
    let a_species = species(false, 2);
    let b_species = species(false, 1);
    let c_species = species(true, 2);
    let total = totals(
        [(&a_species, &a), (&b_species, &b), (&c_species, &c)],
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb),
    )
    .unwrap();
    assert!((total.energy - (-0.05 * KCAL_PER_HARTREE)).abs() < 1e-10);
    assert_eq!(total.gibbs, None);
    assert_eq!(total.level.method, qcdata::XtbMethod::Gfn2Xtb);
    assert_eq!(
        total.line(EnergyUnit::default(), true),
        "Reaction energy · ΔE −31.4 kcal/mol (separated species) · GFN2-xTB"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn selected_method_is_required_for_reuse_and_all_total_terms() {
    let (frame, gfn2) = result(-1.);
    let (_, mut gxtb) = result(-0.9);
    let qcdata::Settings::Xtb(settings) = &mut gxtb.settings else {
        unreachable!()
    };
    settings.method = qcdata::XtbMethod::GXtb;
    let reactant = species(false, 1);
    let product = species(true, 1);
    assert!(!matching(
        &gfn2,
        &frame,
        &reactant,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::GXtb)
    ));
    assert!(!matching(
        &gxtb,
        &frame,
        &product,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    assert!(matching(
        &gxtb,
        &frame,
        &product,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::GXtb)
    ));
    assert!(
        totals(
            [(&reactant, &gfn2), (&product, &gxtb)],
            CalcTask::Optimize,
            Level::gas(qcdata::XtbMethod::GXtb)
        )
        .is_none()
    );
    let total = totals(
        [(&reactant, &gxtb), (&product, &gxtb)],
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::GXtb),
    )
    .unwrap();
    assert_eq!(total.level.method, qcdata::XtbMethod::GXtb);
    assert!(total.line(EnergyUnit::default(), true).contains("g-xTB"));
    assert_eq!(total.energy, 0.);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn mlip_reuse_requires_matching_model_id_and_weights_digest() {
    use reshiki::reaction_energy::MlipIdentity;

    let (frame, mut v2) = result(-1.0);
    if let qcdata::Settings::Xtb(settings) = &mut v2.settings {
        settings.method = qcdata::XtbMethod::Mlip;
        settings.mlip = Some(Box::new(qcdata::MlipSettings {
            model_id: "orbmol-v2-compact".into(),
            model_name: "OrbMol-v2 Compact".into(),
            weights_sha256: Some("sha256-a".into()),
            backend: Some("metal-fp32".into()),
            electronic_properties: None,
        }));
    }
    let reactant = species(false, 1);
    let same = MlipIdentity {
        model_id: "orbmol-v2-compact".into(),
        weights_sha256: Some("sha256-a".into()),
    };
    let same_id_other_weights = MlipIdentity {
        model_id: "orbmol-v2-compact".into(),
        weights_sha256: Some("sha256-b".into()),
    };
    let other_id = MlipIdentity {
        model_id: "orb-v3-direct-20-omat".into(),
        weights_sha256: Some("sha256-a".into()),
    };
    let missing_digest = MlipIdentity {
        model_id: "orbmol-v2-compact".into(),
        weights_sha256: None,
    };
    assert!(reshiki::reaction_energy::matches_minimum_with_mlip(
        &v2,
        &frame,
        &reactant,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Mlip),
        Some(&same),
    ));
    assert!(!reshiki::reaction_energy::matches_minimum_with_mlip(
        &v2,
        &frame,
        &reactant,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Mlip),
        Some(&same_id_other_weights),
    ));
    assert!(!reshiki::reaction_energy::matches_minimum_with_mlip(
        &v2,
        &frame,
        &reactant,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Mlip),
        Some(&other_id),
    ));
    assert!(!reshiki::reaction_energy::matches_minimum_with_mlip(
        &v2,
        &frame,
        &reactant,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Mlip),
        Some(&missing_digest),
    ));
    assert!(!reshiki::reaction_energy::matches_minimum_with_mlip(
        &v2,
        &frame,
        &reactant,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Mlip),
        None,
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn failed_or_unconverged_terms_never_produce_reaction_totals() {
    let (frame, mut failed) = result(-1.);
    let (_, product) = result(-0.9);
    let reactant_species = species(false, 1);
    let product_species = species(true, 1);
    for status in [
        qcdata::Status::Failed {
            reason: "SCF failure".into(),
        },
        qcdata::Status::NotConverged {
            reason: "step limit".into(),
        },
    ] {
        failed.status = status;
        assert!(!matching(
            &failed,
            &frame,
            &reactant_species,
            CalcTask::Optimize,
            Level::gas(qcdata::XtbMethod::Gfn2Xtb)
        ));
        assert!(
            totals(
                [(&reactant_species, &failed), (&product_species, &product)],
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .is_none()
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gibbs_includes_the_same_weighted_electronic_energies_and_thermal_corrections() {
    let (frame, mut a) = result(-1.);
    let (_, mut b) = result(-2.1);
    let thermo =
        crate::app::xtb::tests::optfreq(&frame.positions_angstrom, &frame.positions_angstrom)
            .computed
            .thermo
            .unwrap();
    a.thermo = Some(qcdata::Thermo {
        gibbs_correction_hartree: 0.02,
        ..thermo.clone()
    });
    b.thermo = Some(qcdata::Thermo {
        gibbs_correction_hartree: 0.03,
        ..thermo
    });
    let a_species = species(false, 2);
    let b_species = species(true, 1);
    let values = [(&a_species, &a), (&b_species, &b)];
    let total = totals(
        values,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb),
    )
    .unwrap();
    assert!((total.energy - -0.1 * KCAL_PER_HARTREE).abs() < 1e-10);
    assert!((total.gibbs.unwrap() - -0.11 * KCAL_PER_HARTREE).abs() < 1e-10);
    b.thermo = None;
    assert!(
        totals(
            [(&a_species, &a), (&b_species, &b)],
            CalcTask::OptFreq,
            Level::gas(qcdata::XtbMethod::Gfn2Xtb)
        )
        .is_none()
    );
}

/// A 2→2 barrier: the TS against both separated reactants, each weighted,
/// with ΔG‡ from the same thermal corrections.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_separated_barrier_uses_every_reactant_and_only_reactants() {
    let (frame, mut a) = result(-1.);
    let (_, mut b) = result(-2.);
    let (_, mut c) = result(-3.5);
    let (_, mut ts) = result(-2.98);
    let thermo =
        crate::app::xtb::tests::optfreq(&frame.positions_angstrom, &frame.positions_angstrom)
            .computed
            .thermo
            .unwrap();
    for (result, correction) in [
        (&mut a, 0.01),
        (&mut b, 0.02),
        (&mut c, 0.03),
        (&mut ts, 0.04),
    ] {
        result.thermo = Some(qcdata::Thermo {
            gibbs_correction_hartree: correction,
            ..thermo.clone()
        });
    }
    let reactant = species(false, 1);
    let product = species(true, 1);
    let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
    let values = [(&reactant, &a), (&reactant, &b), (&product, &c)];
    let total = totals(values, CalcTask::OptFreq, level).unwrap();
    let (energy, gibbs) = total.separated_barrier(&ts).unwrap();
    assert!((energy - 0.02 * KCAL_PER_HARTREE).abs() < 1e-9);
    assert!((gibbs.unwrap() - 0.03 * KCAL_PER_HARTREE).abs() < 1e-9);
    let total = totals(values, CalcTask::Optimize, level).unwrap();
    assert_eq!(total.separated_barrier(&ts).unwrap().1, None);
}

/// Species at one level and a saddle at another give no separated barrier:
/// the card falls back to the one from the encounter complex.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_separated_barrier_needs_the_saddle_at_the_species_level() {
    let (_, a) = result(-1.);
    let (_, b) = result(-2.);
    let reactant = species(false, 1);
    let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
    let total = totals(
        [(&reactant, &a), (&reactant, &b)],
        CalcTask::Optimize,
        level,
    )
    .unwrap();
    let (_, ts) = result(-2.98);
    let barrier = |edit: fn(&mut qcdata::XtbSettings)| {
        let mut ts = ts.clone();
        if let qcdata::Settings::Xtb(settings) = &mut ts.settings {
            edit(settings);
        }
        total.separated_barrier(&ts)
    };
    assert!(barrier(|_| {}).is_some(), "same level");
    assert_eq!(
        barrier(|s| s.method = qcdata::XtbMethod::GXtb),
        None,
        "g-xTB saddle"
    );
    let water = |s: &mut qcdata::XtbSettings| {
        s.solvent = Some(qcdata::Solvent {
            model: qcdata::SolventModel::Alpb,
            name: "water".into(),
            state: Default::default(),
            correction: None,
        })
    };
    assert_eq!(barrier(water), None, "saddle in water");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reuse_requires_matching_method_electronic_state_task_and_unconstrained_convergence() {
    let (frame, result) = result(-1.);
    let species = species(false, 1);
    assert!(matching(
        &result,
        &frame,
        &species,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    assert!(!matching(
        &result,
        &frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    assert!(!matching(
        &result,
        &Frame {
            charge: 1,
            ..frame.clone()
        },
        &species,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    assert!(!matching(
        &result,
        &Frame {
            multiplicity: 3,
            ..frame.clone()
        },
        &species,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    for change in 0..7 {
        let mut result = result.clone();
        let qcdata::Settings::Xtb(settings) = &mut result.settings else {
            unreachable!()
        };
        match change {
            0 => settings.method = qcdata::XtbMethod::GfnFf,
            1 => settings.fixed_atoms = vec![0],
            2 => settings.conventions = qcdata::XtbConventions::Xtb68,
            3 => settings.electronic_temperature_k = Some(1000.),
            4 => settings.convergence = Some(qcdata::Convergence::Tight),
            5 => settings.convergence = None,
            _ => {
                result.status = qcdata::Status::NotConverged {
                    reason: "step limit".into(),
                }
            }
        }
        assert!(!matching(
            &result,
            &frame,
            &species,
            CalcTask::Optimize,
            Level::gas(qcdata::XtbMethod::Gfn2Xtb)
        ));
    }
    let mut single_point = result;
    single_point.task = qcdata::Task::Energy;
    assert!(!matching(
        &single_point,
        &frame,
        &species,
        CalcTask::Optimize,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn optfreq_reuse_requires_all_thermochemistry_settings_and_known_tight_convergence() {
    let (mut frame, _) = result(-1.);
    // The engine detects C2v at its automatic tolerance even when the
    // isotope-aware geometry counter sees a slightly distorted structure.
    frame.positions_angstrom[1][0] += 0.01;
    assert_eq!(
        qcdata::vibrational::rotational_symmetry_number(
            &[8000, 1000, 1000],
            &frame.positions_angstrom,
            &[15.999, 1.008, 1.008],
        ),
        1
    );
    let report =
        crate::app::xtb::tests::optfreq(&frame.positions_angstrom, &frame.positions_angstrom);
    let mut result = report
        .computed
        .to_calc_result(
            &frame,
            qcdata::Task::Optimize,
            &crate::app::xtb::run::example_engine(),
            None,
        )
        .unwrap();
    let species = species(false, 1);
    assert!(!matching(
        &result,
        &frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    if let qcdata::Settings::Xtb(settings) = &mut result.settings {
        settings.convergence = Some(qcdata::Convergence::Tight);
    }
    assert!(matching(
        &result,
        &frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    for change in 0..6 {
        let mut changed = result.clone();
        let thermo = changed.thermo.as_mut().unwrap();
        match change {
            0 => thermo.temperature_k = 350.,
            1 => thermo.pressure_pa = 1_000.,
            2 => thermo.frequency_scale = 0.95,
            3 => thermo.rotor_cutoff_cm1 = 100.,
            4 => thermo.imaginary_cutoff_cm1 = 10.,
            _ => thermo.symmetry_number = 1,
        }
        assert!(
            !matching(
                &changed,
                &frame,
                &species,
                CalcTask::OptFreq,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            ),
            "thermochemistry override {change} must not be reused"
        );
    }
    let mut unlabelled = result.clone();
    unlabelled.thermo.as_mut().unwrap().point_group = None;
    assert!(!matching(
        &unlabelled,
        &frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));

    let mut isotopologue = result.clone();
    let mut labelled_frame = frame.clone();
    labelled_frame.isotopes = vec![0, 2, 0];
    isotopologue.vibrations.as_mut().unwrap().masses_amu =
        reshiki::science::isotope_masses(&labelled_frame).unwrap();
    assert!(!matching(
        &isotopologue,
        &labelled_frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
    isotopologue.thermo.as_mut().unwrap().symmetry_number = 1;
    assert!(matching(
        &isotopologue,
        &labelled_frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));

    result.vibrations = None;
    assert!(!matching(
        &result,
        &frame,
        &species,
        CalcTask::OptFreq,
        Level::gas(qcdata::XtbMethod::Gfn2Xtb)
    ));
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod execution {
    use super::*;
    use crate::app::xtb::tests::{MOVED, START, event, optimized, send};
    use crate::app::xtb::ts::tests::{assert_batch_status, batch_capture, configure_batch_capture};
    use reshiki::document::{Arrow, Point};
    use reshiki::geometry::Point3;
    use reshiki::reaction_energy::reusable;
    use reshiki::reactions::{Participant, Reaction};

    fn optimized_method(method: qcdata::XtbMethod) -> crate::app::xtb::run::Event {
        let mut answer = optimized(&START, &MOVED);
        let crate::app::xtb::run::Event::Done(Ok(report)) = &mut answer else {
            unreachable!()
        };
        Arc::get_mut(report).unwrap().computed.method =
            reshiki_xtb_jobs::run::worker_method(method);
        answer
    }

    fn reaction(app: &mut App, a: u64, b: u64) -> (u64, Vec<Species>) {
        let arrow = app.tab.doc.next_id();
        app.tab.doc.arrows.push(Arrow::new(
            arrow,
            Point::new(30., 0.),
            Point::new(70., 0.),
            Default::default(),
            Default::default(),
        ));
        let mut reaction = Reaction::new(arrow);
        reaction.reactants = vec![Participant {
            atoms: vec![a],
            coefficient: 1,
        }];
        reaction.products = vec![Participant {
            atoms: vec![b],
            coefficient: 1,
        }];
        app.tab.doc.reactions.push(reaction);
        let species = vec![
            Species {
                atoms: vec![a],
                ..species(false, 1)
            },
            Species {
                atoms: vec![b],
                ..species(true, 1)
            },
        ];
        app.tab.selected = vec![arrow];
        (arrow, species)
    }

    fn model(app: &mut App) {
        let _ = app.finish_model(
            START.iter().map(|&[x, y, z]| Point3 { x, y, z }).collect(),
            vec![0, 0],
        );
        assert!(
            app.tab.xtb.run.as_ref().unwrap().launch.is_some(),
            "{}",
            app.status
        );
    }

    fn saved_model(app: &mut App, atom: u64, offset: Point) {
        use reshiki::models3d::{Display, ForceField, Hydrogen, Model3d, Placed};

        let mut model = Model3d::new(
            &app.tab.doc,
            vec![Placed {
                id: atom,
                xyz: START[0].map(|v| v as f32),
            }],
            START[1..]
                .iter()
                .map(|xyz| Hydrogen {
                    parent: atom,
                    xyz: xyz.map(|v| v as f32),
                })
                .collect(),
            ForceField::default(),
        );
        model.display = Display::Both;
        model.offset = offset;
        app.tab.doc.models.push(model);
        reshiki::models3d::require_version(&mut app.tab.doc);
    }

    fn summary_totals(app: &App) -> Option<Totals> {
        let summary = app.tab.xtb.energy_state.summaries.first()?;
        summary
            .terms
            .result(&app.tab.doc)
            .map(|result| result.totals)
    }

    #[test]
    fn every_species_uses_ordinary_optimization_storage_and_queue_advances() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 50.));
        let (arrow, species) = reaction(&mut app, a, b);
        let bounds = reshiki::scene::selections_bounds(&app.tab.doc, &[vec![a], vec![b]]);
        let _ = app.xtb_reaction_energy_begin(arrow, species.clone(), CalcTask::Optimize, None);
        assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, [a]);
        model(&mut app);
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
        assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, [b]);
        model(&mut app);
        assert_eq!(app.tab.doc.models.len(), 1, "B is staged until its result");
        event(&mut app, optimized(&START, &MOVED));
        let doc = &app.tab.doc;
        let frames: Vec<_> = doc
            .models
            .iter()
            .map(|model| reshiki::models3d::frame(doc, model).unwrap())
            .collect();
        let [(a_lo, a_hi), (b_lo, b_hi)] = frames[..] else {
            panic!("one model per species");
        };
        for ((lo, hi), (species_lo, species_hi)) in frames.iter().zip(bounds.into_iter().flatten())
        {
            assert!(((lo.x + hi.x - species_lo.x - species_hi.x) / 2.).abs() < 0.01);
            assert!(lo.y >= species_hi.y + doc.drawing_style.bond_length_world - 0.01);
        }
        assert!((a_lo.y - b_lo.y).abs() < 0.01);
        assert!(a_hi.x <= b_lo.x + 0.001 && b_lo.x < b_hi.x && a_lo.y < a_hi.y);
        assert_eq!(app.tab.doc.science.results.len(), 2, "{}", app.status);
        assert!(
            app.tab
                .doc
                .science
                .results
                .iter()
                .all(|stored| stored.result.task == qcdata::Task::Optimize)
        );
        assert!(app.tab.xtb.run.is_none());
        assert!(app.tab.xtb.energy_state.batch.is_none());
        assert!(
            app.status.contains("Reaction energy · ΔE 0.0 kcal/mol"),
            "{}",
            app.status
        );
        let _ = app.xtb_reaction_energy_begin(arrow, species.clone(), CalcTask::Optimize, None);
        assert!(app.tab.xtb.run.is_none(), "both current results are reused");
        assert_eq!(app.tab.doc.science.results.len(), 2);
        assert_eq!(app.tab.xtb.energy_state.summaries[0].terms.reused(), 2);
        let before = app.tab.doc.clone();
        send(
            &mut app,
            xtb::Action::Ts(xtb::ts::Action::PlaceEnergyProfile(Some(arrow))),
        );
        let diagram = app
            .tab
            .doc
            .graphics
            .last()
            .unwrap()
            .energy_profile
            .as_ref()
            .unwrap();
        use reshiki::graphics::EnergyProfileStateKind::{Product, Reactant};
        assert_eq!(
            [diagram.states[0].kind, diagram.states[1].kind],
            [Reactant, Product]
        );
        assert_eq!(diagram.states.len(), 2);
        assert!(diagram.states.iter().all(|s| s.geometry.is_some()));
        assert!(diagram.steps[0].transition.is_none() && diagram.steps[0].irc.is_empty());
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);

        send(
            &mut app,
            xtb::Action::Ts(xtb::ts::Action::PlaceEnergyProfile(Some(arrow))),
        );
        app.xtb_set_level(Level::gas(qcdata::XtbMethod::GXtb));
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        event(&mut app, optimized_method(qcdata::XtbMethod::GXtb));
        let before_last = app.tab.doc.clone();
        event(&mut app, optimized_method(qcdata::XtbMethod::GXtb));
        let diagram = app
            .tab
            .doc
            .graphics
            .last()
            .unwrap()
            .energy_profile
            .as_ref()
            .unwrap();
        assert_eq!(diagram.method, "g-xTB");
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before_last);
    }

    #[test]
    fn queued_method_is_captured_and_survives_a_settings_change() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        app.xtb_set_level(Level::gas(qcdata::XtbMethod::GXtb));
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_eq!(
            app.tab.xtb.run.as_ref().unwrap().config.method,
            qcdata::XtbMethod::GXtb
        );
        app.xtb_set_level(Level::gas(qcdata::XtbMethod::Gfn2Xtb));
        model(&mut app);
        event(&mut app, optimized_method(qcdata::XtbMethod::GXtb));
        assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, [b]);
        assert_eq!(
            app.tab.xtb.run.as_ref().unwrap().config.method,
            qcdata::XtbMethod::GXtb
        );
        model(&mut app);
        event(&mut app, optimized_method(qcdata::XtbMethod::GXtb));
        assert!(app.tab.xtb.energy_state.batch.is_none(), "{}", app.status);
        assert_eq!(
            summary_totals(&app).unwrap().level.method,
            qcdata::XtbMethod::GXtb
        );
        assert!(app.tab.doc.science.results.iter().all(|stored|
            matches!(&stored.result.settings, qcdata::Settings::Xtb(settings) if settings.method == qcdata::XtbMethod::GXtb)
        ));
    }

    /// The same reaction calculated in the gas phase, then in water.
    fn energies_at_two_levels() -> (App, u64, Vec<Species>, Level, Level) {
        let gas = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
        let water = Level {
            solvent: Some("water"),
            ..gas
        };
        let (app, arrow, species) = energies_at(&[gas, water]);
        (app, arrow, species, gas, water)
    }

    /// The same reaction calculated at each level in turn.
    fn energies_at(levels: &[Level]) -> (App, u64, Vec<Species>) {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        for &level in levels {
            let _ = app.update(Message::Xtb(xtb::Action::Level(level)));
            let _ = app.xtb_reaction_energy_begin(arrow, species.clone(), CalcTask::Optimize, None);
            assert_eq!(
                app.tab.xtb.run.as_ref().unwrap().config.solvent,
                level.solvent(),
                "{level:?} runs again rather than reusing the other level"
            );
            for _ in 0..2 {
                let run = app.tab.xtb.run.as_ref();
                if run
                    .unwrap_or_else(|| panic!("{}", app.status))
                    .launch
                    .is_none()
                {
                    model(&mut app);
                }
                let mut answer = optimized_method(level.method);
                let crate::app::xtb::run::Event::Done(Ok(report)) = &mut answer else {
                    unreachable!()
                };
                Arc::get_mut(report).unwrap().computed.settings.solvent =
                    level.solvent().map(|name| {
                        reshiki_xtb_jobs::method::solvent(qcdata::SolventModel::Alpb, name)
                    });
                if level.method == qcdata::XtbMethod::GfnFf {
                    // GFN-FF results carry the topology they were built on.
                    Arc::get_mut(report).unwrap().computed.settings.gfnff =
                        Some(reshiki_xtb_worker::protocol::GfnFfSettings {
                            reference_positions_bohr: START
                                .iter()
                                .map(|xyz| xyz.map(|v| v / qcdata::ANGSTROM_PER_BOHR))
                                .collect(),
                            fragment_charges: vec![0],
                        });
                }
                event(&mut app, answer);
            }
            assert!(app.tab.xtb.energy_state.batch.is_none(), "{}", app.status);
        }
        (app, arrow, species)
    }

    /// Undo of a species result leaves that level's energy invalid: the card
    /// falls back to the valid one and links no dead level.
    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    #[ignore = "Opt-in renderer check: needs a graphics adapter"]
    async fn an_undone_result_falls_back_without_a_dead_link() {
        let (mut app, arrow, _, gas, _) = energies_at_two_levels();
        let _ = app.update(Message::Undo);
        let status = app
            .xtb_energy_status(arrow)
            .expect("the gas energy still shows");
        assert!(status.ends_with("· GFN2-xTB"), "{status}");
        let _ = app.update(Message::Xtb(xtb::Action::Level(gas)));
        let ui = crate::app::xtb::ts::card::tests::ViewHarness::new().await;
        let card = ui.inspect(app.xtb_reaction_card(arrow));
        assert!(
            card.semantics
                .nodes
                .iter()
                .all(|node| !node.id.starts_with("xtb-energy-also")),
            "{:?}",
            card.texts
        );
    }

    #[test]
    fn show_results_reopens_a_completed_reaction_without_a_path() {
        use crate::app::xtb::{palette::Action, results::View};

        let (mut app, arrow, _) = energies_at(&[Level::gas(qcdata::XtbMethod::Gfn2Xtb)]);
        assert!(app.xtb_arrow_result(arrow).is_none());
        assert_eq!(app.tab.xtb.palette.view, View::Reaction);
        let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::Close)));
        assert!(app.xtb_can_show());
        let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::Show)));
        assert!(app.tab.xtb.palette.open);
        assert_eq!(app.tab.xtb.palette.view, View::Reaction);
    }

    fn store_path(
        app: &mut App,
        arrow: u64,
        endpoint_energies: Option<[f64; 2]>,
    ) -> Arc<CalcResult> {
        let mut stored = app.tab.doc.science.results[0].clone();
        let result = Arc::make_mut(&mut stored.result);
        result.task = qcdata::Task::TransitionState;
        result.trajectory = None;
        if let Some([reactant, product]) = endpoint_energies {
            result.energy_hartree = Some(reactant.max(product) + 0.05);
        }
        result.endpoints = Some(qcdata::Endpoints {
            reactant: result.frame,
            product: app.tab.doc.science.results[1].result.frame,
        });
        result.run.as_mut().unwrap().transition_state =
            Some(Box::new(qcdata::TransitionStateRun {
                independent_endpoints: None,
                separated_reactants_hartree: None,
                method: qcdata::XtbMethod::Gfn2Xtb,
                refined_from: None,
                irc: None,
                arrow: Some(arrow),
                context: None,
                free_energy: false,
                endpoint_energies_hartree: endpoint_energies,
                endpoint_thermo: None,
                reached_positions_angstrom: vec![],
                saddle_converged: true,
                imaginary: 1,
                imaginary_cm1: Some(-387.),
                climbing_image: 0,
                forming_bonds: vec![],
                breaking_bonds: vec![],
                mapping: qcdata::TransitionStateMapping {
                    formed: vec![],
                    broken: vec![],
                    hydrogen_moves: vec![],
                    automatic: false,
                },
                diagnostics: vec![],
            }));
        let path = Arc::clone(&stored.result);
        app.tab.doc.science.results.push(stored);
        path
    }

    #[tokio::test]
    async fn opening_a_saved_path_leaves_the_reaction_tab_available() {
        use crate::app::xtb::{palette::Action, results::View};

        let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
        let (mut app, arrow, _) = energies_at(&[level]);
        app.xtb.dock.inspector = true;
        let path = store_path(&mut app, arrow, None);

        let ui = crate::app::xtb::ts::card::tests::ViewHarness::new()
            .await
            .at_width(330.);
        for (label, action) in [
            ("Open path", Action::Path(path.clone())),
            ("Show results", Action::Show),
        ] {
            app.tab.xtb.palette.clear_result();
            let _ = app.update(Message::Xtb(xtb::Action::Palette(action)));
            assert_eq!(app.tab.xtb.palette.view, View::Path, "{label}");
            assert!(Arc::ptr_eq(&app.xtb_shown().unwrap().stored.result, &path));
            let snapshot = ui.inspect(app.xtb_inspector_palette().unwrap());
            assert!(
                snapshot
                    .semantics
                    .nodes
                    .iter()
                    .any(|node| node.id == "xtb-results-reaction" && node.enabled)
            );

            let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::View(
                View::Reaction,
            ))));
            assert_eq!(app.tab.xtb.palette.view, View::Reaction);
            let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::ReactionSpecies(
                arrow, 0,
            ))));
            assert_eq!(app.tab.xtb.palette.view, View::Summary);
            assert!(!app.xtb_can_show());
        }
    }

    #[tokio::test]
    async fn opening_a_new_path_uses_its_own_reaction_energy_and_level() {
        use crate::app::xtb::{palette::Action, results::View, ts};

        let gas = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
        let water = Level {
            solvent: Some("water"),
            ..gas
        };
        let (mut app, arrow, _) = energies_at(&[water]);
        app.xtb.dock.inspector = true;
        let previous = app.xtb_reaction_energy_for_dock(arrow, water).unwrap().2;
        let path = store_path(&mut app, arrow, Some([-5., -5.1]));
        assert!(ts::view::presentation(&path, None).reliable());
        let _ = app.update(Message::Xtb(xtb::Action::Level(gas)));
        assert_eq!(app.xtb_level(), gas);
        let energy = ts::view::reaction_energy_kcal(&path).unwrap();
        let unit = app.appearance.energy_unit;
        assert_ne!(unit.format(energy), unit.format(previous.energy));

        let ui = ts::card::tests::ViewHarness::new().await.at_width(330.);
        for (action, view) in [
            (Action::Show, View::Path),
            (Action::Path(path.clone()), View::Path),
            (Action::Show, View::Reaction),
        ] {
            let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::Close)));
            let _ = app.update(Message::Xtb(xtb::Action::Palette(action)));
            assert_eq!(app.tab.xtb.palette.view, view);
            let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::View(
                View::Reaction,
            ))));
            assert_eq!(app.tab.xtb.palette.view, View::Reaction);
            let snapshot = ui.inspect(app.xtb_inspector_palette().unwrap());
            assert!(
                snapshot.texts.contains(&"GFN2-xTB · water (ALPB)".into()),
                "{:?}",
                snapshot.texts
            );
            let shown = |energy| format!("ΔE {}", crate::app::xtb::state::energy(unit, energy));
            assert!(snapshot.texts.contains(&shown(energy)));
            assert!(!snapshot.texts.contains(&shown(previous.energy)));
            assert!(
                snapshot
                    .semantics
                    .nodes
                    .iter()
                    .all(|n| !n.id.starts_with("xtb-reaction-species-"))
            );
        }
    }

    #[tokio::test]
    async fn scf_failure_offers_retries_when_an_earlier_reaction_is_displayed() {
        use crate::app::xtb::{palette::Action, results::View, run::Event, state::Failure};

        let (mut app, _, species) = energies_at(&[Level::gas(qcdata::XtbMethod::Gfn2Xtb)]);
        let compact_size = iced::Size::new(1024., 700.);
        let _ = app.update(Message::WindowSize(compact_size));
        app.xtb.dock.inspector = true;
        app.set_selection(species[0].atoms.clone());
        app.xtb.settings.task = CalcTask::Energy;
        app.xtb.settings.iterations = "120".into();
        let _ = app.update(Message::Xtb(xtb::Action::Run));
        assert_eq!(app.tab.xtb.palette.view, View::Reaction);
        event(
            &mut app,
            Event::Done(Err(Failure::Scf("not converged".into()))),
        );

        let ui = crate::app::xtb::ts::card::tests::ViewHarness::new()
            .await
            .at_width(330.);
        let contents = ui.inspect(app.xtb_inspector_palette().unwrap());
        for control in ["xtb-retry-500", "xtb-retry-gfn-ff"] {
            assert!(
                contents
                    .semantics
                    .nodes
                    .iter()
                    .any(|node| node.id == control && node.enabled),
                "{control}: {:?}",
                contents.texts
            );
        }
        let mut ui = crate::app::drawing_polish_qa::Ui::new(compact_size, false).await;
        let snapshot = ui.semantics(&app);
        for id in ["xtb-retry-500", "xtb-retry-gfn-ff"] {
            let button = snapshot
                .nodes
                .iter()
                .find(|node| node.id == id)
                .unwrap_or_else(|| panic!("Missing retry control {id} in compact Predict"));
            assert!(button.enabled, "{id}");
            let visible = button.visible_bounds.expect("retry is in the viewport");
            assert!(
                (visible.width - button.bounds.width).abs() < 0.01
                    && (visible.height - button.bounds.height).abs() < 0.01,
                "{id}"
            );
        }

        if let Some(directory) = std::env::var_os("RESHIKI_SCF_REVIEW_QA") {
            use crate::app::drawing_polish_qa::Ui;
            use crate::appearance::Mode;
            use reshiki::canvas_theme::CanvasTheme;

            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            reshiki::atom_labels::refresh::refresh_hydrogens(&Default::default(), &mut app.tab.doc);
            for size in [compact_size, iced::Size::new(1280., 820.)] {
                let _ = app.update(Message::WindowSize(size));
                app.set_viewport(iced::Size::new(
                    app.canvas_column_width(),
                    size.height - 180.,
                ));
                let _ = app.update(Message::Fit);
                for (theme, mode, paper) in [
                    ("light", Mode::Light, CanvasTheme::Light),
                    ("dark", Mode::Dark, CanvasTheme::Dark),
                ] {
                    app.appearance.mode = mode;
                    app.tab.doc.canvas_theme = paper;
                    let mut ui = Ui::new(size, false).await;
                    ui.capture(
                        &app,
                        Some(
                            &directory
                                .join(format!("reaction-scf-retry-{theme}-{}.png", size.width)),
                        ),
                    );
                }
            }
        }

        let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::View(
            View::Reaction,
        ))));
        assert_eq!(app.tab.xtb.palette.view, View::Reaction);
    }

    #[test]
    fn a_species_failure_belongs_to_its_reaction_while_the_arrow_is_selected() {
        let level = Level::gas(qcdata::XtbMethod::Gfn2Xtb);
        let (mut app, arrow, species) = energies_at(&[level]);
        let _ = app.update(Message::Xtb(xtb::Action::Level(Level {
            solvent: Some("water"),
            ..level
        })));
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        event(
            &mut app,
            xtb::run::Event::Done(Err(xtb::state::Failure::Scf("not converged".into()))),
        );
        assert_eq!(app.xtb_selected_reaction(), Some(arrow));
        assert!(app.xtb_palette_has_failure());
    }

    /// GFN-FF ignores the solvent, so two solvents are one level: the second
    /// run reuses the first and no Also entry repeats GFN-FF.
    #[test]
    fn gfn_ff_in_two_solvents_is_one_level() {
        let force_field = Level {
            method: qcdata::XtbMethod::GfnFf,
            solvent: Some("water"),
        };
        let (mut app, arrow, species) = energies_at(&[force_field]);
        let _ = app.update(Message::Xtb(xtb::Action::Level(Level {
            solvent: Some("methanol"),
            ..force_field
        })));
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert!(app.tab.xtb.energy_state.batch.is_none(), "{}", app.status);
        assert_eq!(app.tab.xtb.energy_state.summaries.len(), 1);
        let status = app.xtb_energy_status(arrow).unwrap();
        assert!(status.ends_with("· GFN-FF"), "{status}");
        assert_eq!(app.tab.xtb.palette.view, xtb::results::View::Reaction);
        assert!(app.xtb_shown().is_none());
        let reactant = app
            .xtb_reaction_species_result(arrow, force_field.effective(), 0)
            .unwrap();
        let _ = app.update(Message::Xtb(xtb::Action::Palette(
            xtb::palette::Action::ReactionSpecies(arrow, 0),
        )));
        assert_eq!(app.tab.xtb.palette.view, xtb::results::View::Summary);
        assert!(Arc::ptr_eq(
            &reactant,
            &app.xtb_shown().unwrap().stored.result
        ));
    }

    /// After a newer search, only energies calculated with it count: neither
    /// the shown energy nor Also offers the older standalone ones.
    #[test]
    fn energies_before_a_newer_search_are_not_offered() {
        let (app, arrow, _, gas, _) = energies_at_two_levels();
        let newer = Arc::clone(&app.tab.doc.science.results[0].result);
        let doc = &app.tab.doc;
        let (shown, others) = app.xtb_energy_levels(doc, arrow, Some(&newer));
        assert!(shown.is_none() && others.is_empty());
        let (shown, others) = app.xtb_energy_levels(doc, arrow, None);
        assert!(shown.is_some());
        assert_eq!(others, [gas]);
    }

    #[test]
    fn the_shown_energy_follows_the_level_and_names_the_others() {
        let (mut app, arrow, _, gas, water) = energies_at_two_levels();
        let status = |app: &App| app.xtb_energy_status(arrow).unwrap();
        assert!(
            status(&app).ends_with("GFN2-xTB · water"),
            "{}",
            status(&app)
        );
        // Back at the gas phase, its own energy shows again, not the newer one.
        let _ = app.update(Message::Xtb(xtb::Action::Level(gas)));
        assert!(status(&app).ends_with("· GFN2-xTB"), "{}", status(&app));
        // A level with no result of its own shows the newest, named by its level.
        let _ = app.update(Message::Xtb(xtb::Action::Level(Level {
            solvent: Some("toluene"),
            ..gas
        })));
        assert!(
            status(&app).ends_with("GFN2-xTB · water"),
            "{}",
            status(&app)
        );
        let _ = water;
    }

    #[tokio::test]
    async fn reaction_dock_keeps_the_batch_level_when_the_drawing_level_differs() {
        use crate::app::xtb::palette::Action;
        let (mut app, arrow, species, gas, water) = energies_at_two_levels();
        app.xtb.dock.inspector = true;
        assert_eq!(app.xtb_level(), water);
        let _ = app.xtb_reaction_energy_begin_at_level(
            arrow,
            species,
            CalcTask::Optimize,
            None,
            gas,
            (None, None),
        );
        assert!(app.tab.xtb.energy_state.batch.is_none(), "{}", app.status);

        let basis = |level: Level| format!("{} · separated species", level.label());
        let inspect = |app: &App, ui: &crate::app::xtb::ts::card::tests::ViewHarness| {
            let snapshot = ui.inspect(app.xtb_inspector_palette().unwrap());
            assert!(
                snapshot.texts.iter().any(|text| text == &basis(gas)),
                "{:?}",
                snapshot.texts
            );
            assert!(
                !snapshot.texts.iter().any(|text| text == &basis(water)),
                "{:?}",
                snapshot.texts
            );
        };
        let ui = crate::app::xtb::ts::card::tests::ViewHarness::new()
            .await
            .at_width(330.);
        inspect(&app, &ui);
        let _ = app.update(Message::Xtb(xtb::Action::Level(Level {
            solvent: Some("toluene"),
            ..gas
        })));
        inspect(&app, &ui);
        let _ = app.update(Message::Xtb(xtb::Action::Palette(Action::ReactionSpecies(
            arrow, 0,
        ))));
        let shown = app.xtb_shown().unwrap();
        assert!(
            matches!(&shown.stored.result.settings, qcdata::Settings::Xtb(settings) if gas.matches(settings))
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    #[ignore = "Opt-in renderer check: needs a graphics adapter"]
    async fn one_click_on_also_shows_the_other_levels_energy() {
        let (mut app, arrow, _, gas, water) = energies_at_two_levels();
        let _ = app.update(Message::Xtb(xtb::Action::Level(gas)));
        let ui = crate::app::xtb::ts::card::tests::ViewHarness::new().await;
        let card = ui.inspect(app.xtb_reaction_card(arrow));
        assert!(
            card.texts.iter().any(|text| text == "Also:"),
            "{:?}",
            card.texts
        );
        let entry = card
            .semantics
            .nodes
            .iter()
            .find(|node| node.id == "xtb-energy-also-0")
            .expect("one Also entry");
        assert_eq!(entry.name, "Show the reaction energy at GFN2-xTB · water");
        let action = ui
            .activate(app.xtb_reaction_card(arrow), "xtb-energy-also-0")
            .unwrap();
        let _ = app.update(action);
        assert_eq!(app.xtb_level(), water);
        let status = app.xtb_energy_status(arrow).unwrap();
        assert!(status.ends_with("GFN2-xTB · water"), "{status}");
        // Now the gas-phase energy is the other one.
        let card = ui.inspect(app.xtb_reaction_card(arrow));
        assert_eq!(
            card.semantics
                .nodes
                .iter()
                .find(|node| node.id == "xtb-energy-also-0")
                .map(|node| node.name.as_str()),
            Some("Show the reaction energy at GFN2-xTB")
        );
    }

    /// Real-renderer evidence of the reaction card's Also line.
    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    #[ignore = "Capture under isolated RESHIKI_DATA_DIR with RESHIKI_LEVEL_QA_DIR set"]
    async fn manual_also_renderer_evidence() {
        use iced::advanced::{renderer::Headless, widget::Tree};
        let output = std::path::PathBuf::from(std::env::var_os("RESHIKI_LEVEL_QA_DIR").unwrap());
        std::env::var_os("RESHIKI_DATA_DIR").expect("Isolated application data folder");
        std::fs::create_dir_all(&output).unwrap();
        let mut renderer = <iced::Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            None,
        )
        .await
        .expect("Renderer");
        let (mut app, _, _, gas, _) = energies_at_two_levels();
        let _ = app.update(Message::Xtb(xtb::Action::Level(gas)));
        let _ = app.update(Message::Inspector(crate::app::InspectorTab::Predict));
        app.xtb.page = xtb::Page::Xtb;
        // The species results would push the reaction card out of view.
        app.tab.xtb.palette.open = false;
        let size = iced::Size::new(1280., 820.);
        let mut tree = Tree::empty();
        for _ in 0..3 {
            let messages = crate::app::workspace::layout_snapshots::pass(
                &app,
                &mut renderer,
                &mut tree,
                size,
                None,
            );
            if messages.is_empty() {
                break;
            }
            for message in messages {
                let _ = app.update(message);
            }
        }
        let _ = crate::app::workspace::layout_snapshots::pass(
            &app,
            &mut renderer,
            &mut tree,
            size,
            Some(&output.join("reaction-card-also.png")),
        );
    }

    #[test]
    fn a_rerun_at_another_level_keeps_the_first_result_and_names_both() {
        let (mut app, arrow, species, gas, water) = energies_at_two_levels();
        // Both reaction energies remain, each named by its level.
        let summaries: Vec<_> = app
            .tab
            .xtb
            .energy_state
            .summaries
            .iter()
            .map(|summary| summary.terms.level())
            .collect();
        assert_eq!(summaries, [gas, water]);
        let status = app.xtb_energy_status(arrow).unwrap();
        assert!(status.ends_with("GFN2-xTB · water"), "{status}");
        // Both levels' species results stay in the drawing and list their medium.
        let media: Vec<_> = app
            .tab
            .doc
            .science
            .results
            .iter()
            .map(|stored| {
                let frame = app.tab.doc.science.frame(&stored.result.frame).unwrap();
                crate::app::xtb::headline(&stored.result, frame)
            })
            .collect();
        assert_eq!(media.len(), 4, "{media:?}");
        assert_eq!(media.iter().filter(|h| h.contains("gas phase")).count(), 2);
        assert_eq!(media.iter().filter(|h| h.contains("in water")).count(), 2);
        // A rerun at the same level replaces only that level's energy.
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert!(
            app.tab.xtb.energy_state.batch.is_none(),
            "reused: {}",
            app.status
        );
        assert_eq!(app.tab.xtb.energy_state.summaries.len(), 2);
        assert_eq!(app.tab.xtb.energy_state.summaries[1].terms.level(), water);
        // Omitting the method compares the energy's own method against the
        // shown headline method, keeping any solvent.
        let beside_same = app
            .xtb_energy_status_beside(arrow, Some("GFN2-xTB"))
            .unwrap();
        assert!(beside_same.ends_with("· water"), "{beside_same}");
        assert!(!beside_same.contains("GFN2-xTB"), "{beside_same}");
        let beside_other = app.xtb_energy_status_beside(arrow, Some("g-xTB")).unwrap();
        assert!(beside_other.ends_with("GFN2-xTB · water"), "{beside_other}");
        // Without a reliable path profile, the reaction placement command
        // identifies itself as endpoint energies rather than an energy profile.
        assert!(!app.xtb_arrow_places_path_profile(arrow));
        assert_eq!(
            app.xtb_place_profile_label(arrow),
            "Place endpoint energies"
        );
    }

    #[test]
    fn a_gfn2_cached_result_is_not_reused_for_a_gxtb_queue() {
        let (mut app, a) = crate::app::xtb::tests::water(CalcTask::Optimize);
        event(&mut app, optimized(&START, &MOVED));
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        assert!(
            reusable(
                &app.tab.doc,
                &species[0],
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .is_some()
        );
        assert!(
            reusable(
                &app.tab.doc,
                &species[0],
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::GXtb)
            )
            .is_none()
        );
        app.xtb_set_level(Level::gas(qcdata::XtbMethod::GXtb));
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_eq!(
            app.tab
                .xtb
                .energy_state
                .batch
                .as_ref()
                .unwrap()
                .terms
                .reused(),
            0
        );
        assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, [a]);
        assert_eq!(
            app.tab.xtb.run.as_ref().unwrap().config.method,
            qcdata::XtbMethod::GXtb
        );
        send(&mut app, xtb::Action::Cancel);
    }

    #[test]
    fn a_failed_target_method_optimization_stops_without_a_summary() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        app.xtb_set_level(Level::gas(qcdata::XtbMethod::GXtb));
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        model(&mut app);
        let mut answer = optimized_method(qcdata::XtbMethod::GXtb);
        let crate::app::xtb::run::Event::Done(Ok(report)) = &mut answer else {
            unreachable!()
        };
        Arc::get_mut(report).unwrap().converged = false;
        event(&mut app, answer);
        assert!(app.tab.xtb.run.is_none());
        assert!(app.tab.xtb.energy_state.batch.is_none());
        assert!(app.xtb_energy_result(arrow, None).0.is_none());
        assert!(app.tab.xtb.energy_state.summaries.is_empty());
        assert!(app.status.contains("did not converge"), "{}", app.status);
    }

    #[test]
    fn optimization_relocates_existing_models_in_its_own_undo_step() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 50.));
        let (arrow, species) = reaction(&mut app, a, b);
        use reshiki::models3d::{ForceField, Hydrogen, Model3d, Placed, frame};

        for (id, offset) in [(a, Point::new(70., 40.)), (b, Point::new(100., 0.))] {
            let mut model = Model3d::new(
                &app.tab.doc,
                vec![Placed {
                    id,
                    xyz: START[0].map(|v| v as f32),
                }],
                START[1..]
                    .iter()
                    .map(|xyz| Hydrogen {
                        parent: id,
                        xyz: xyz.map(|v| v as f32),
                    })
                    .collect(),
                ForceField::default(),
            );
            model.offset = offset;
            app.tab.doc.models.push(model);
        }
        reshiki::models3d::require_version(&mut app.tab.doc);
        let original = app.tab.doc.models.clone();

        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert!(app.tab.model_job.is_none(), "{}", app.status);
        assert!(!app.tab.history.can_undo());
        event(
            &mut app,
            crate::app::xtb::run::Event::Steps {
                first: 0,
                energies: vec![-5.06],
                positions: MOVED.to_vec(),
            },
        );
        assert_eq!(app.tab.doc.models, original);
        let preview = app.display_document();
        assert_eq!(preview.models[0].atoms[0].xyz, MOVED[0].map(|v| v as f32));
        assert_eq!(preview.models[1], original[1]);
        assert!(!app.tab.history.can_undo(), "live steps create no history");
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
        let laid_out = app.tab.doc.models.clone();
        assert_ne!(laid_out[0].offset, original[0].offset);
        assert_ne!(laid_out[1].offset, original[1].offset);
        assert!(
            (frame(&app.tab.doc, &laid_out[0]).unwrap().0.y
                - frame(&app.tab.doc, &laid_out[1]).unwrap().0.y)
                .abs()
                < 0.01
        );
        let _ = app.update(Message::Undo);
        assert!(app.tab.doc.science.results.is_empty());
        assert_eq!(app.tab.doc.models, original);
        assert!(!app.tab.history.can_undo());

        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc.science.results.len(), 1);
        assert_eq!(app.tab.doc.models, laid_out);
    }

    #[test]
    fn a_species_in_a_model_of_two_waters_runs_alone() {
        use reshiki::models3d::{Display, ForceField, Hydrogen, Model3d, Placed};
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 50.));
        let (arrow, species) = reaction(&mut app, a, b);
        // An opened water dimer: one model holds both species' waters.
        let at = |xyz: [f64; 3], dx: f64| [(xyz[0] + dx) as f32, xyz[1] as f32, xyz[2] as f32];
        let waters = [(a, 0.), (b, 3.)];
        let placed = waters.map(|(id, dx)| Placed {
            id,
            xyz: at(START[0], dx),
        });
        let hydrogens = waters.iter().flat_map(|&(parent, dx)| {
            START[1..].iter().map(move |&xyz| Hydrogen {
                parent,
                xyz: at(xyz, dx),
            })
        });
        let mut model = Model3d::new(
            &app.tab.doc,
            placed.to_vec(),
            hydrogens.collect(),
            ForceField::default(),
        );
        model.display = Display::Both;
        app.tab.doc.models.push(model);
        reshiki::models3d::require_version(&mut app.tab.doc);

        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        let launched = app.tab.xtb.run.as_ref().and_then(|run| run.launch.as_ref());
        assert!(
            launched.is_none_or(|launch| launch.frame.numbers.len() == 3),
            "the run is for one water, never the dimer"
        );
        assert!(app.tab.doc.science.results.is_empty());
        assert!(
            app.status.contains("holds more than this molecule"),
            "{}",
            app.status
        );
    }

    #[test]
    fn a_missing_model_and_existing_row_moves_commit_with_the_result() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 50.));
        let (arrow, species) = reaction(&mut app, a, b);
        saved_model(&mut app, b, Point::new(70., 40.));
        let original = app.tab.doc.clone();

        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert!(app.tab.model_job.is_some(), "{}", app.status);
        model(&mut app);
        assert_eq!(app.tab.doc, original, "generation leaves the drawing alone");
        assert!(
            !app.tab.history.can_undo(),
            "generation is not a separate edit"
        );

        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert_ne!(app.tab.doc.models[0].offset, original.models[0].offset);
        let frames: Vec<_> = app
            .tab
            .doc
            .models
            .iter()
            .map(|model| reshiki::models3d::frame(&app.tab.doc, model).unwrap())
            .collect();
        assert!((frames[0].0.y - frames[1].0.y).abs() < 0.01);
        let committed = app.tab.doc.clone();

        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, original, "one Undo removes A and restores B");
        assert!(!app.tab.history.can_undo());
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, committed);
    }

    #[test]
    fn a_stale_model_replacement_and_existing_row_moves_commit_with_the_result() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 50.));
        let (arrow, species) = reaction(&mut app, a, b);
        saved_model(&mut app, a, Point::new(70., 40.));
        saved_model(&mut app, b, Point::new(100., 0.));
        app.tab.doc.atom_mut(a).unwrap().isotope = 18;
        assert!(app.tab.doc.models[0].is_stale(&app.tab.doc));
        let original = app.tab.doc.clone();

        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert!(app.tab.model_job.is_some(), "{}", app.status);
        model(&mut app);
        assert_eq!(app.tab.doc, original, "regeneration is staged in memory");
        assert!(!app.tab.history.can_undo());

        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 1, "{}", app.status);
        assert_eq!(app.tab.doc.models.len(), 2);
        assert!(!app.tab.doc.models[0].is_stale(&app.tab.doc));
        assert_ne!(app.tab.doc.models[0].offset, original.models[0].offset);
        assert_ne!(app.tab.doc.models[1].offset, original.models[1].offset);
        let committed = app.tab.doc.clone();

        let _ = app.update(Message::Undo);
        assert_eq!(
            app.tab.doc, original,
            "one Undo restores the stale model and B"
        );
        assert!(!app.tab.history.can_undo());
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, committed);
    }

    #[test]
    fn an_unrelated_annotation_allows_result_placement_and_survives_its_undo() {
        let (mut app, a) = crate::app::xtb::tests::water(CalcTask::Optimize);
        event(&mut app, optimized(&START, &MOVED));
        let reused = Arc::clone(&app.tab.doc.science.results[0].result);
        let b = app.tab.doc.add_atom("O", Point::new(100., 50.));
        let (arrow, species) = reaction(&mut app, a, b);
        app.tab.doc.models[0].offset = Point::new(70., 40.);
        saved_model(&mut app, b, Point::new(100., 0.));

        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_eq!(
            app.tab
                .xtb
                .energy_state
                .batch
                .as_ref()
                .unwrap()
                .terms
                .reused(),
            1
        );
        assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, [b]);
        let started_revision = app.tab.revision;
        let before_edit = app.tab.doc.clone();
        let note = app.tab.doc.next_id();
        app.tab.doc.annotations.push(reshiki::document::Annotation {
            background: None,
            id: note,
            position: Point::new(1000., 1000.),
            text: "Independent note".into(),
            format: Default::default(),
            angle: 0.,
        });
        app.changed(before_edit);
        assert_ne!(app.tab.revision, started_revision);
        assert!(
            app.tab
                .xtb
                .energy_state
                .batch
                .as_ref()
                .unwrap()
                .terms
                .is_current(&app.tab.doc)
        );
        let before_result = app.tab.doc.clone();

        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 2, "{}", app.status);
        assert!(app.tab.xtb.run.is_none());
        assert!(app.tab.xtb.energy_state.batch.is_none(), "{}", app.status);
        assert!(summary_totals(&app).is_some());
        assert!(Arc::ptr_eq(&app.tab.doc.science.results[0].result, &reused));
        assert_eq!(
            app.tab.doc.models[1].atoms[0].xyz,
            MOVED[0].map(|v| v as f32)
        );
        assert_ne!(app.tab.doc.models[0].offset, before_result.models[0].offset);
        assert_ne!(app.tab.doc.models[1].offset, before_result.models[1].offset);

        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before_result);
        assert!(
            app.tab
                .doc
                .annotations
                .iter()
                .any(|annotation| annotation.id == note)
        );
        let _ = app.update(Message::Undo);
        assert!(
            !app.tab
                .doc
                .annotations
                .iter()
                .any(|annotation| annotation.id == note)
        );
    }

    #[test]
    fn a_current_result_is_reused_and_cancel_stops_remaining_species() {
        let (mut app, a) = crate::app::xtb::tests::water(CalcTask::Optimize);
        event(&mut app, optimized(&START, &MOVED));
        let original = app.tab.doc.science.results[0].result.clone();
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        assert!(
            reusable(
                &app.tab.doc,
                &species[0],
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .is_some()
        );
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_eq!(
            app.tab
                .xtb
                .energy_state
                .batch
                .as_ref()
                .unwrap()
                .terms
                .reused(),
            1
        );
        assert_eq!(app.tab.xtb.run.as_ref().unwrap().atoms, [b]);
        send(&mut app, xtb::Action::Cancel);
        assert!(app.tab.xtb.run.is_none());
        assert!(app.tab.model_job.is_none());
        assert!(app.tab.xtb.energy_state.batch.is_none());
        assert_eq!(app.tab.doc.science.results.len(), 1);
        assert!(Arc::ptr_eq(
            &original,
            &app.tab.doc.science.results[0].result
        ));
        assert_eq!(app.status, "Reaction energy canceled");
    }

    fn assert_captured_end(app: &App, case: &str) {
        let captured = batch_capture(case, "final", 0);
        assert_batch_status(app, &captured);
        let state = &app.tab.xtb.energy_state;
        assert_eq!(
            state.stopped,
            serde_json::from_value(captured["stopped"].clone()).unwrap()
        );
        assert_eq!(state.in_progress(), captured["running"].as_bool().unwrap());
        assert_eq!(app.error, captured["error"].as_bool().unwrap());
    }

    #[test]
    fn a_reused_minimum_skips_the_first_job() {
        let (mut app, a) = crate::app::xtb::tests::water(CalcTask::Optimize);
        event(&mut app, optimized(&START, &MOVED));
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        configure_batch_capture(&mut app);
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_batch_status(&app, &batch_capture("reuse", "job", 0));
        model(&mut app);
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.xtb.energy_state.summaries[0].terms.reused(), 1);
        assert_captured_end(&app, "reuse");
    }

    #[test]
    fn discarding_a_stereo_change_stops_the_batch() {
        let (mut app, a, start) = crate::app::xtb::tests::halocarbon();
        send(&mut app, xtb::Action::Cancel);
        let atoms = reshiki::molecule_names::component(&app.tab.doc, a);
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, mut species) = reaction(&mut app, a, b);
        app.tab.doc.reactions[0].reactants[0]
            .atoms
            .clone_from(&atoms);
        species[0].atoms = atoms;
        configure_batch_capture(&mut app);
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_batch_status(&app, &batch_capture("stereo", "job", 0));
        let mirrored: Vec<_> = start.iter().map(|&[x, y, z]| [-x, y, z]).collect();
        event(&mut app, optimized(&start, &mirrored));
        let review = batch_capture("stereo", "review", 0);
        assert!(matches!(app.tab.xtb.outcome, Some(Outcome::Review(_))));
        assert_batch_status(&app, &review);
        assert_eq!(
            app.tab.xtb.energy_state.progress().as_deref(),
            review["progress"].as_str()
        );
        send(&mut app, xtb::Action::Discard);
        let native: serde_json::Value =
            serde_json::from_slice(&app.tab.doc.file_json().unwrap()).unwrap();
        let expected = batch_capture("stereo", "final", 0);
        assert_eq!(native["science"], expected["native"]["science"]);
        assert_eq!(native["version"], expected["native"]["version"]);
        assert_captured_end(&app, "stereo");
    }

    #[test]
    fn an_unconverged_second_term_leaves_both_results_and_stops_the_batch() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        configure_batch_capture(&mut app);
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        assert_batch_status(&app, &batch_capture("later-failure", "job", 0));
        model(&mut app);
        event(&mut app, optimized(&START, &MOVED));
        assert_batch_status(&app, &batch_capture("later-failure", "job", 1));
        let first = app.tab.doc.science.results[0].result.clone();
        model(&mut app);
        let mut answer = optimized(&START, &MOVED);
        let xtb::run::Event::Done(Ok(report)) = &mut answer else {
            unreachable!()
        };
        Arc::get_mut(report).unwrap().converged = false;
        event(&mut app, answer);
        let [kept, rejected] = &app.tab.doc.science.results[..] else {
            panic!("expected both species results");
        };
        assert!(Arc::ptr_eq(&kept.result, &first));
        assert!(matches!(
            rejected.result.status,
            qcdata::Status::NotConverged { .. }
        ));
        assert!(app.tab.xtb.energy_state.summaries.is_empty());
        assert_captured_end(&app, "later-failure");
    }

    #[test]
    fn stale_results_are_not_reused() {
        let (mut app, a) = crate::app::xtb::tests::water(CalcTask::Optimize);
        event(&mut app, optimized(&START, &MOVED));
        let species = Species {
            atoms: vec![a],
            ..species(false, 1)
        };
        assert!(
            reusable(
                &app.tab.doc,
                &species,
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .is_some()
        );
        app.tab.doc.atom_mut(a).unwrap().isotope = 18;
        assert!(
            reusable(
                &app.tab.doc,
                &species,
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .is_none()
        );
    }

    #[test]
    fn a_queued_species_geometry_stereo_edit_stops_before_its_launch() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let water = app.tab.doc.add_atom("O", Point::default());
        let alkene = [
            Point::new(100., 0.),
            Point::new(140., 0.),
            Point::new(80., -28.),
            Point::new(160., -28.),
        ]
        .map(|position| app.tab.doc.add_atom("C", position));
        app.tab.doc.add_bond(alkene[0], alkene[1], 2, "plain");
        app.tab.doc.add_bond(alkene[0], alkene[2], 1, "plain");
        app.tab.doc.add_bond(alkene[1], alkene[3], 1, "plain");
        let (arrow, mut species) = reaction(&mut app, water, alkene[0]);
        species[1].atoms = alkene.to_vec();
        app.tab.doc.reactions[0].products[0].atoms = alkene.to_vec();
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        model(&mut app);
        let terms = &app.tab.xtb.energy_state.batch.as_ref().unwrap().terms;
        assert!(terms.is_current(&app.tab.doc));
        // Stored stereo fields stay unchanged; E/Z is perceived from drawing geometry.
        let stereo: Vec<_> = app
            .tab
            .doc
            .bonds
            .iter()
            .map(|bond| bond.stereo.clone())
            .collect();
        app.tab.doc.atom_mut(alkene[3]).unwrap().position.y = 28.;
        assert_eq!(
            app.tab
                .doc
                .bonds
                .iter()
                .map(|bond| bond.stereo.clone())
                .collect::<Vec<_>>(),
            stereo
        );
        assert!(!terms.is_current(&app.tab.doc));
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 1);
        assert!(app.tab.xtb.run.is_none());
        assert!(app.tab.xtb.energy_state.batch.is_none());
        assert!(
            app.status.contains("the reaction changed"),
            "{}",
            app.status
        );
    }

    #[test]
    fn completed_energy_keeps_its_exact_results_and_expires_if_an_input_is_stale_or_removed() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        let _ = app.xtb_reaction_energy_begin(arrow, species.clone(), CalcTask::Optimize, None);
        model(&mut app);
        event(&mut app, optimized(&START, &MOVED));
        model(&mut app);
        event(&mut app, optimized(&START, &MOVED));
        let _ = app.xtb_reaction_energy_begin(arrow, species.clone(), CalcTask::Optimize, None);
        assert_eq!(app.tab.xtb.energy_state.summaries[0].terms.reused(), 2);
        let original_total = summary_totals(&app).unwrap();
        assert!(
            app.status
                .contains(&original_total.line(EnergyUnit::default(), true)),
            "{}",
            app.status
        );
        let original = Arc::clone(app.tab.xtb.energy_state.summaries[0].terms.inputs()[1].result());

        // An ordinary optimization starts from a different conformer with the same settings.
        app.tab.doc.models[1].atoms[0].xyz[2] += 0.1;
        app.tab.selected = vec![b];
        app.xtb.settings.task = CalcTask::Optimize;
        send(&mut app, xtb::Action::Run);
        let start = app
            .tab
            .xtb
            .run
            .as_ref()
            .unwrap()
            .launch
            .as_ref()
            .unwrap()
            .frame
            .positions_angstrom
            .clone();
        let mut end = MOVED;
        end[1][2] += 0.05;
        let mut answer = optimized(&start, &end);
        let crate::app::xtb::run::Event::Done(Ok(report)) = &mut answer else {
            unreachable!()
        };
        let report = Arc::get_mut(report).unwrap();
        report.energy -= 0.1;
        report.computed.energy = report.energy;
        *report.energies.last_mut().unwrap() = report.energy;
        event(&mut app, answer);
        assert_eq!(app.tab.doc.science.results.len(), 3, "{}", app.status);
        assert!(Arc::ptr_eq(
            &reusable(
                &app.tab.doc,
                &species[1],
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .unwrap()
            .stored
            .result,
            &app.tab.doc.science.results[2].result,
        ));
        assert_eq!(summary_totals(&app), Some(original_total));
        assert_eq!(app.tab.xtb.energy_state.summaries[0].terms.reused(), 2);
        assert!(Arc::ptr_eq(
            app.tab.xtb.energy_state.summaries[0].terms.inputs()[1].result(),
            &original,
        ));

        app.tab.doc.atom_mut(b).unwrap().isotope = 18;
        assert!(summary_totals(&app).is_none());
        app.tab.doc.atom_mut(b).unwrap().isotope = 0;
        assert!(summary_totals(&app).is_some());
        app.tab
            .doc
            .science
            .results
            .retain(|stored| !Arc::ptr_eq(&stored.result, &original));
        assert!(
            app.tab.xtb.energy_state.summaries[0]
                .terms
                .is_current(&app.tab.doc)
        );
        assert!(
            reusable(
                &app.tab.doc,
                &species[1],
                CalcTask::Optimize,
                Level::gas(qcdata::XtbMethod::Gfn2Xtb)
            )
            .is_some()
        );
        assert!(
            summary_totals(&app).is_none(),
            "a newer result cannot replace a missing input"
        );
    }

    #[tokio::test]
    #[ignore = "Opt-in renderer check: needs a graphics adapter"]
    async fn completed_energy_follows_light_copies_and_keeps_its_card_summary() {
        use crate::app::prompt::{Answer, Prompt};

        let ui = crate::app::xtb::ts::card::tests::ViewHarness::new().await;
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        model(&mut app);
        app.tab.xtb.run.as_mut().unwrap().keep_full = true;
        event(&mut app, optimized(&START, &MOVED));
        model(&mut app);
        app.tab.xtb.run.as_mut().unwrap().keep_full = true;
        let mut answer = optimized(&START, &MOVED);
        let crate::app::xtb::run::Event::Done(Ok(report)) = &mut answer else {
            unreachable!()
        };
        let report = Arc::get_mut(report).unwrap();
        report.energy -= 0.1;
        report.computed.energy = report.energy;
        *report.energies.last_mut().unwrap() = report.energy;
        event(&mut app, answer);
        assert!(app.tab.xtb.energy_state.batch.is_none());
        let expected = summary_totals(&app).unwrap();
        assert!((expected.energy + 0.1 * KCAL_PER_HARTREE).abs() < 1e-10);
        let shown = EnergyUnit::default().number(expected.energy);
        assert!(
            ui.inspect(app.xtb_reaction_card(arrow))
                .texts
                .contains(&shown)
        );
        let full: Vec<_> = app
            .tab
            .doc
            .science
            .results
            .iter()
            .map(|stored| Arc::clone(&stored.result))
            .collect();
        assert!(
            full.iter()
                .all(|result| !result.gradient_hartree_per_bohr.is_empty())
        );
        let prompt = Prompt::LargeResults {
            tab: app.tab.id,
            epoch: app.tab.file_epoch,
            bytes: app.tab.doc.science.file_bytes(),
            lighter: Some((2, 0)),
            then: Box::new(Message::Cancel),
        };
        let _ = app.xtb_size_answer(prompt, Answer::Save);
        for (index, stored) in app.tab.doc.science.results.iter().enumerate() {
            assert!(!stored.keep_full);
            assert!(!Arc::ptr_eq(&stored.result, &full[index]));
            assert!(stored.result.gradient_hartree_per_bohr.is_empty());
            assert!(Arc::ptr_eq(
                app.tab.xtb.energy_state.summaries[0].terms.inputs()[index].result(),
                &stored.result,
            ));
        }
        assert_eq!(summary_totals(&app), Some(expected));
        assert!(
            ui.inspect(app.xtb_reaction_card(arrow))
                .texts
                .contains(&shown)
        );
        for action in [Message::Undo, Message::Redo] {
            let _ = app.update(action);
            assert_eq!(
                EnergyUnit::default().number(summary_totals(&app).unwrap().energy),
                shown
            );
            assert!(
                ui.inspect(app.xtb_reaction_card(arrow))
                    .texts
                    .contains(&shown)
            );
        }
    }

    #[test]
    fn a_reaction_edit_stops_the_queue_after_keeping_the_finished_species_result() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let a = app.tab.doc.add_atom("O", Point::default());
        let b = app.tab.doc.add_atom("O", Point::new(100., 0.));
        let (arrow, species) = reaction(&mut app, a, b);
        saved_model(&mut app, b, Point::new(70., 40.));
        let original_b = app.tab.doc.models[0].clone();
        let _ = app.xtb_reaction_energy_begin(arrow, species, CalcTask::Optimize, None);
        model(&mut app);
        app.tab.doc.reactions[0].products[0].coefficient = 2;
        event(&mut app, optimized(&START, &MOVED));
        assert_eq!(app.tab.doc.science.results.len(), 1);
        assert_eq!(
            app.tab.doc.models[0], original_b,
            "a changed reaction is not placed"
        );
        assert!(app.tab.xtb.run.is_none());
        assert!(app.tab.xtb.energy_state.batch.is_none());
        assert!(
            app.status.contains("the reaction changed"),
            "{}",
            app.status
        );
    }
}

/// A triplet CO + O₂ → CO₂ + O search saved with singlet CO₂ and triplet O:
/// triplet CO₂ with singlet O has the same states between them, but each
/// molecule is in another state, so it is not the saved species.
#[test]
fn swapped_spins_are_not_the_saved_species() {
    let frame = |atoms: &[u64], numbers: &[u8], multiplicity| {
        Arc::new(Frame {
            numbers: numbers.to_vec(),
            positions_angstrom: vec![[0.; 3]; numbers.len()],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity,
            drawing_atoms: atoms.iter().copied().map(Some).collect(),
        })
    };
    let reactants = vec![frame(&[1, 2], &[6, 8], 1), frame(&[3, 4], &[8, 8], 3)];
    let saved = [
        reactants.clone(),
        vec![frame(&[1, 2, 3], &[6, 8, 8], 1), frame(&[4], &[8], 3)],
    ];
    let swapped = [
        reactants.clone(),
        vec![frame(&[1, 2, 3], &[6, 8, 8], 3), frame(&[4], &[8], 1)],
    ];
    assert!(reshiki::reaction_energy::same_species(
        &saved,
        &saved.clone()
    ));
    assert!(!reshiki::reaction_energy::same_species(&saved, &swapped));
}
