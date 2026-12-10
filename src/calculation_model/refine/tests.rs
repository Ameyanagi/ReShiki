use super::*;
use crate::{document::Point, models3d};
use reshiki_xtb_jobs::run;

const CEF3: [u8; 4] = [58, 9, 9, 9];
const PROPYL: [u8; 10] = [6, 6, 6, 1, 1, 1, 1, 1, 1, 1];

#[test]
fn refinement_selects_gxtb_for_f_block_elements_and_gfn2_for_other_examples() {
    for (z, expected) in [
        (56, XtbMethod::Gfn2Xtb),
        (57, XtbMethod::GXtb),
        (71, XtbMethod::GXtb),
        (72, XtbMethod::Gfn2Xtb),
        (86, XtbMethod::Gfn2Xtb),
        (87, XtbMethod::GXtb),
    ] {
        assert_eq!(refine_method(&[1, z]), expected);
    }
    for (name, numbers) in [
        ("CeF3", CEF3.as_slice()),
        ("UF6", &[92, 9, 9, 9, 9, 9, 9][..]),
        ("ThCl4", &[90, 17, 17, 17, 17][..]),
    ] {
        assert_eq!(refine_method(numbers), XtbMethod::GXtb, "{name}");
    }
    for (name, numbers) in [
        ("XeF4", &[54, 9, 9, 9, 9][..]),
        ("O2", &[8, 8][..]),
        ("propyl radical", PROPYL.as_slice()),
    ] {
        assert_eq!(refine_method(numbers), XtbMethod::Gfn2Xtb, "{name}");
    }
}

#[test]
fn refinement_spin_respects_electron_parity_and_drawn_radicals() {
    assert_eq!(unpaired_electrons(&CEF3, 0, 0), 1, "neutral CeF3");
    assert_eq!(unpaired_electrons(&[8, 8], 0, 0), 0, "drawn O=O");
    assert_eq!(unpaired_electrons(&PROPYL, 0, 1), 1, "drawn propyl radical");
    assert_eq!(
        unpaired_electrons(&CEF3, 1, 0),
        0,
        "the charge participates in electron parity"
    );
}

#[test]
fn refinement_nudges_are_deterministic_small_and_break_coordinate_symmetry() {
    for (index, axis, bits) in [
        (0, 0, 0x3fa3_7f67_88f9_e5cf),
        (0, 1, 0x3f9a_ca6a_f04d_fd9d),
        (0, 2, 0x3f8f_9414_0fb9_2dad),
        (1, 0, 0x3f63_0d15_6b46_404d),
        (12, 2, 0xbf47_6dc7_2017_6dcd),
    ] {
        assert_eq!(nudge(index, axis).to_bits(), bits);
    }
    let offsets: Vec<_> = (0..256)
        .map(|index| {
            std::array::from_fn::<_, 3, _>(|axis| {
                let offset = nudge(index, axis);
                assert_eq!(offset, nudge(index, axis));
                assert!(offset.is_finite());
                assert!(offset.abs() <= 0.05, "atom {index}, axis {axis}: {offset}");
                offset
            })
        })
        .collect();
    assert!(offsets.iter().flatten().any(|offset| *offset != 0.));
    assert!(
        offsets.windows(2).any(|pair| pair[0] != pair[1]),
        "the displacement must change relative positions, rather than only translate the molecule"
    );
}

#[test]
fn a_hydrogen_that_moved_to_another_atom_is_caught() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let prepared = Prepared::new(&doc, &[a]).unwrap();
    let model = models3d::Model3d::new(
        &doc,
        vec![
            models3d::Placed {
                id: a,
                xyz: [0., 0., 0.],
            },
            models3d::Placed {
                id: b,
                xyz: [3., 0., 0.],
            },
        ],
        vec![models3d::Hydrogen {
            parent: a,
            xyz: [0.96, 0., 0.],
        }],
        models3d::ForceField::Uff,
    );
    let kept = [[0., 0., 0.], [3., 0., 0.], [0.96, 0., 0.]];
    let moved = [[0., 0., 0.], [3., 0., 0.], [2.04, 0., 0.]];
    assert!(hydrogens_kept(&prepared, &model, &kept));
    assert!(!hydrogens_kept(&prepared, &model, &moved));
    // A drawn bond that came apart (C–C 5 Å) is refused like the worker would.
    let apart = [[0., 0., 0.], [5., 0., 0.], [0.96, 0., 0.]];
    assert!(!hydrogens_kept(&prepared, &model, &apart));
}

const WATER: [[f64; 3]; 3] = [[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]];
const STEPS: [[f64; 3]; 3] = [[0.01, -0.02, 0.03], [0.97, 0., 0.], [-0.23, 0.94, 0.]];

// Same generated UFF conformers injected into the desktop at bb2012622.
fn uff(
    doc: &Document,
    prepared: &Prepared,
    positions: &[[f64; 3]],
    hydrogen_parents: Vec<usize>,
) -> Refinement {
    let optimized = Optimized {
        conformer: crate::geometry::Conformer {
            positions: positions
                .iter()
                .map(|&[x, y, z]| crate::geometry::Point3 { x, y, z })
                .collect(),
            original_atom_count: prepared.ids().len(),
            hydrogen_parents,
        },
        initial_energy: 1.,
        energy: 1.,
        gradient: None,
        converged: true,
        iterations: 1,
        force_field: ForceField::Uff,
        diagnostics: vec![],
        approximations: vec![],
        ensemble: vec![],
    };
    Refinement::new(
        doc,
        prepared,
        prepared.model(&optimized).unwrap(),
        &optimized,
    )
    .unwrap()
}

fn water() -> (Document, Prepared, Refinement) {
    let mut doc = Document::default();
    let oxygen = doc.add_atom("O", Point::default());
    let prepared = Prepared::starting(&doc, &[oxygen], crate::geometry::Mode::Strict)
        .unwrap()
        .without_retained_depth();
    let refinement = uff(&doc, &prepared, &WATER, vec![0, 0]);
    (doc, prepared, refinement)
}

fn report(positions: &[[f64; 3]]) -> run::Report {
    run::Report {
        engine: run::example_engine(),
        computed: run::example_computed(-25., 2.),
        energy: -25.,
        converged: false,
        positions: positions.to_vec(),
        steps: 3,
        optimizers: vec![],
        energies: vec![],
        path: vec![],
        evaluations: vec![],
    }
}

#[test]
fn water_uses_the_desktop_frame_and_gas_phase_job() {
    use reshiki_xtb_worker::protocol::Method;
    let (_, _, refine) = water();
    let job = refine.job(8);
    assert_eq!(refine.frame.drawing_atoms, [Some(1), None, None]);
    assert!(refine.frame.isotopes.is_empty() && refine.frame.masses_amu.is_empty());
    assert_eq!(refine.frame.multiplicity, 1);
    assert_eq!(job.numbers, [8, 1, 1]);
    assert_eq!(
        job.positions,
        [
            [
                0.038081393690798764,
                0.026162787358314444,
                0.015419155816877994
            ],
            [
                0.9623255532589567,
                -0.008055037483120114,
                -0.019161688389527073
            ],
            [
                -0.27415955660030233,
                0.8846511565858152,
                0.04626023305958608
            ],
        ]
    );
    assert_eq!(
        (job.method, job.charge, job.uhf, job.threads),
        (Method::Gfn2, 0, 0, 8)
    );
    assert_eq!(job.conventions, Conventions::Axtb);
    assert_eq!(job.scf, Default::default());
    assert!(job.optimize && !job.frequencies && !job.tight);
    assert!(job.solvent.is_none() && job.masses.is_none() && job.topology.is_none());
    assert!(job.max_steps.is_none());
    let props = job
        .properties
        .as_ref()
        .expect("refinement disables orbital and bond-order output");
    assert!(
        !props.gradient
            && !props.bond_orders
            && props.orbitals == reshiki_xtb_worker::protocol::OrbitalOutput::None
    );
    assert!(job.isotope_labels.is_empty() && job.fixed.is_empty());
}

#[test]
fn usable_unconverged_refinement_keeps_the_last_reported_positions() {
    let (doc, prepared, refine) = water();
    let refined = refine
        .finish(&doc, &prepared, None, Ok(&report(&STEPS)), Instant::now())
        .unwrap();
    assert_eq!(refined.field, ForceField::Uff);
    assert_eq!(refined.numbers, [8, 1, 1]);
    assert_eq!(refined.model.atoms[0].xyz, [0.01, -0.02, 0.03]);
    assert_eq!(refined.model.hydrogens[0].xyz, [0.97, 0., 0.]);
    assert_eq!(refined.model.hydrogens[1].xyz, [-0.23, 0.94, 0.]);
    assert_eq!(
        refined.note,
        "Refined with GFN2-xTB · stopped after 3 steps, not converged"
    );
}

#[test]
fn rejected_optional_refinement_keeps_the_force_field_model_and_reason() {
    let (doc, prepared, refine) = water();
    let original = refine.model.clone();
    let refined = refine
        .finish(
            &doc,
            &prepared,
            None,
            Ok(&report(&STEPS[..2])),
            Instant::now(),
        )
        .unwrap();
    assert_eq!(refined.model, original);
    assert_eq!(refined.model.force_field, models3d::ForceField::Uff);
    assert_eq!(refined.model.atoms[0].xyz, [0., 0., 0.]);
    assert_eq!(refined.model.hydrogens[0].xyz, [0.96, 0., 0.]);
    assert_eq!(refined.model.hydrogens[1].xyz, [-0.24, 0.93, 0.]);
    assert_eq!(
        refined.note,
        "xTB refinement returned a different number of atoms; showing the UFF model"
    );
}

#[test]
fn rejected_rough_refinement_returns_the_named_atom_and_failure() {
    let mut doc = Document::default();
    let ce = doc.add_atom("Ce", Point::default());
    for i in 0..3 {
        let angle = std::f32::consts::TAU * i as f32 / 3.;
        let f = doc.add_atom("F", Point::new(42. * angle.cos(), 42. * angle.sin()));
        doc.add_bond(ce, f, 1, "plain");
    }
    let mut rough = None;
    let prepared = prepare(
        Prepared::starting(&doc, &[ce], crate::geometry::Mode::Relaxed).unwrap(),
        &mut rough,
    )
    .unwrap()
    .without_retained_depth();
    assert!(rough.is_some());
    let start = [
        [0., 0., 0.],
        [2.3, 0., 0.],
        [-1.15, 1.99, 0.],
        [-1.15, -1.99, 0.],
    ];
    let refine = uff(&doc, &prepared, &start, vec![]);
    let job = refine.job(8);
    assert_eq!(job.numbers, CEF3);
    assert_eq!(
        (job.method, job.charge, job.uhf),
        (reshiki_xtb_worker::protocol::Method::Gxtb, 0, 1)
    );
    let Err(failure) = refine.finish(
        &doc,
        &prepared,
        rough.as_ref(),
        Ok(&report(&start[..3])),
        Instant::now(),
    ) else {
        panic!("a rejected rough start must not return a model");
    };
    assert_eq!(failure.atom, 1);
    assert_eq!(
        failure.message,
        "Can't build a starting 3D structure for Ce (cerium): g-xTB returned a different number of atoms."
    );
}
