use super::*;
use crate::document::Point;

#[test]
fn alignment_finds_the_full_rank_least_squares_fit_without_scaling_the_conformer() {
    let mut doc = Document::default();
    let points = [
        [0., 0., 0.],
        [2., 0.3, 0.1],
        [-0.4, 1.5, 0.2],
        [0.2, -0.4, 1.3],
    ];
    let atoms: Vec<_> = points
        .iter()
        .enumerate()
        .map(|(i, _)| doc.add_atom("C", Point::new(i as f32 * 36., 0.)))
        .collect();
    for pair in atoms.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    let old = models3d::Model3d::new(
        &doc,
        atoms
            .iter()
            .zip(points)
            .map(|(&id, xyz)| models3d::Placed { id, xyz })
            .collect(),
        vec![models3d::Hydrogen {
            parent: atoms[0],
            xyz: [0.1, -0.7, 0.3],
        }],
        models3d::ForceField::Mmff94s,
    );
    let centre: [f32; 3] = std::array::from_fn(|i| points.iter().map(|p| p[i]).sum::<f32>() / 4.);
    // Uniform scale noise has a known least-squares rigid fit: recover the
    // original frame and centre, while preserving the worker's changed size.
    let expected = |xyz: [f32; 3]| std::array::from_fn(|i| centre[i] + 1.07 * (xyz[i] - centre[i]));
    let place = |xyz: [f32; 3]| {
        let [x, y, z] = expected(xyz);
        let (s, c) = 0.73_f32.sin_cos();
        let (x, y) = (c * x - s * y, s * x + c * y);
        let (s, c) = (-0.51_f32).sin_cos();
        [x + 5., c * y - s * z - 3., s * y + c * z + 7.]
    };
    let mut model = old.clone();
    for atom in &mut model.atoms {
        atom.xyz = place(atom.xyz);
    }
    for hydrogen in &mut model.hydrogens {
        hydrogen.xyz = place(hydrogen.xyz);
    }
    align_conformer(&mut model, &old, &atoms);
    for (now, old) in model
        .atoms
        .iter()
        .map(|atom| atom.xyz)
        .chain(model.hydrogens.iter().map(|hydrogen| hydrogen.xyz))
        .zip(
            old.atoms
                .iter()
                .map(|atom| atom.xyz)
                .chain(old.hydrogens.iter().map(|hydrogen| hydrogen.xyz)),
        )
    {
        let expected = expected(old);
        assert!(
            now.into_iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-5),
            "{now:?} != {expected:?}"
        );
    }
}

#[test]
fn alignment_handles_one_point_and_parallel_or_opposite_two_point_sources() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(36., -21.));
    let c = doc.add_atom("O", Point::new(72., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    let atoms = [a, b, c];
    let saved = models3d::Model3d::new(
        &doc,
        atoms
            .into_iter()
            .zip([[0., 0., 0.], [1.4, 0.8, 0.1], [2.8, 0., 0.2]])
            .map(|(id, xyz)| models3d::Placed { id, xyz })
            .collect(),
        vec![models3d::Hydrogen {
            parent: a,
            xyz: [4.2, 0.8, 0.3],
        }],
        models3d::ForceField::Mmff94s,
    );
    for kind in ["one", "quarter", "half"] {
        let mut old = saved.clone();
        for (i, atom) in old.atoms.iter_mut().enumerate() {
            atom.xyz = [i as f32 * 2., 0., 0.];
        }
        old.hydrogens[0].xyz = [0., 1., 0.];
        let mut model = old.clone();
        let place = |[x, y, z]: [f32; 3]| match kind {
            "one" => [x + 5., y - 3., z + 7.],
            "quarter" => [-y + 5., x - 3., z + 7.],
            _ => [-x + 5., y - 3., -z + 7.],
        };
        for atom in &mut model.atoms {
            atom.xyz = place(atom.xyz);
        }
        for hydrogen in &mut model.hydrogens {
            hydrogen.xyz = place(hydrogen.xyz);
        }
        let n = if kind == "one" { 1 } else { 2 };
        align_conformer(&mut model, &old, &atoms[..n]);
        for (now, before) in model.atoms.iter().zip(&old.atoms).take(n) {
            assert!(
                now.xyz
                    .into_iter()
                    .zip(before.xyz)
                    .all(|(a, b)| (a - b).abs() < 1e-5)
            );
        }
        let hydrogen = model.hydrogens[0].xyz;
        assert!(hydrogen.into_iter().all(f32::is_finite));
        let bond: f32 = hydrogen
            .into_iter()
            .zip(model.atoms[0].xyz)
            .map(|(a, b)| (a - b).powi(2))
            .sum();
        assert!(
            (bond - 1.).abs() < 1e-5,
            "A rigid fit preserves the hydrogen bond"
        );
        if kind != "half" {
            assert!(
                hydrogen
                    .into_iter()
                    .zip(old.hydrogens[0].xyz)
                    .all(|(a, b)| (a - b).abs() < 1e-5)
            );
        }
    }
}

#[test]
fn staged_replacement_matches_the_desktop() {
    let mut doc = Document::default();
    let atoms: Vec<_> = (0..6)
        .map(|i| doc.add_atom("C", Point::new(i as f32 * 36., 0.)))
        .collect();
    doc.add_bond(atoms[0], atoms[1], 1, "plain");
    doc.add_bond(atoms[1], atoms[2], 1, "plain");
    let points = [[1., 2., 3.], [3., 2., 3.], [1., 4., 3.], [2., 3., 5.]];
    let make_model = |doc: &Document, ids: &[u64], points: &[[f32; 3]], hydrogens| {
        models3d::Model3d::new(
            doc,
            ids.iter()
                .zip(points)
                .map(|(&id, &xyz)| models3d::Placed { id, xyz })
                .collect(),
            hydrogens,
            models3d::ForceField::Mmff94s,
        )
    };
    let mut target = make_model(&doc, &atoms[..3], &points[..3], vec![]);
    target.display = Display::Both;
    target.rotation = [0., 0., 0., 1.];
    target.offset = Point::new(90., -40.);
    target.size = 1.5;
    target.style = models3d::Style::Wireframe;
    target.look = models3d::Look::Glossy;
    target.labels = models3d::Labels::Heteroatoms;
    target.show_hydrogens = models3d::Hydrogens::Polar;
    target.depth_fade = 0.7;
    target.perspective = 0.8;
    target.copy_opacity = 0.2;
    target.background = models3d::Background::Card;
    target.layout = models3d::Layout::View;
    target.manual_frame = true;
    let mut drawn = models3d::Drawn::of(&doc, &target);
    drawn.atoms[1].1 = Point::new(32., 7.);
    drawn.atoms[1].2 = 0.5;
    target.drawn = Some(drawn);
    let mut other_overlap = make_model(&doc, &atoms[3..4], &points[3..], vec![]);
    let mut drawn = models3d::Drawn::of(&doc, &other_overlap);
    drawn.atoms[0].1 = Point::new(107., -2.);
    other_overlap.drawn = Some(drawn);
    let first = make_model(&doc, &atoms[4..5], &[[0.; 3]], vec![]);
    let last = make_model(&doc, &atoms[5..], &[[0.; 3]], vec![]);
    doc.models = vec![
        other_overlap.clone(),
        first.clone(),
        target.clone(),
        last.clone(),
    ];
    doc.add_bond(atoms[2], atoms[3], 1, "plain");
    let place = |[x, y, z]: [f32; 3]| [-y + 5., x - 3., z + 7.];
    let mut replacement = make_model(
        &doc,
        &atoms[..4],
        &points.map(place),
        vec![models3d::Hydrogen {
            parent: atoms[0],
            xyz: place([1., 2., 4.]),
        }],
    );
    replacement.notes.push("replacement".into());

    let before = doc.clone();
    let staged = CalculationModel::new(&doc, replacement, Some(2));

    // Original alignment captured at abc026e45. The view and drawn layout
    // were captured with the non-default target at bb2012622.
    let aligned: Vec<_> = staged.model.atoms.iter().map(|atom| atom.xyz).collect();
    assert_eq!(aligned, points);
    assert_eq!(staged.model.hydrogens.len(), 1);
    assert_eq!(staged.model.hydrogens[0].xyz, [1., 2., 4.]);
    assert_eq!(staged.model.display, Display::Both);
    assert_eq!(staged.model.rotation, [0., 0., 0., 1.]);
    assert_eq!(staged.model.offset, Point::new(72., -40.));
    assert_eq!(staged.model.size, 1.5);
    assert_eq!(staged.model.style, models3d::Style::Wireframe);
    assert_eq!(staged.model.look, models3d::Look::Glossy);
    assert_eq!(staged.model.labels, models3d::Labels::Heteroatoms);
    assert_eq!(staged.model.show_hydrogens, models3d::Hydrogens::Polar);
    assert_eq!(staged.model.depth_fade, 0.7);
    assert_eq!(staged.model.perspective, 0.8);
    assert_eq!(staged.model.copy_opacity, 0.2);
    assert_eq!(staged.model.background, models3d::Background::Card);
    assert_eq!(staged.model.layout, models3d::Layout::View);
    assert!(staged.model.manual_frame);
    assert_eq!(
        staged.model.drawn,
        Some(models3d::Drawn {
            atoms: vec![
                (atoms[0], Point::new(0., 0.), 0., None),
                (atoms[1], Point::new(32., 7.), 0.5, None),
                (atoms[2], Point::new(72., 0.), 0., None),
                (atoms[3], Point::new(107., -2.), 0., None),
            ],
            bonds: atoms[..4]
                .windows(2)
                .map(|pair| (pair[0], pair[1], None, vec![], false))
                .collect(),
            depth_appearance: vec![],
            at: Some(Point::new(54., 0.)),
        })
    );
    assert_eq!(staged.model.notes, ["replacement"]);
    assert_eq!(staged.previous, [other_overlap, target]);
    assert_eq!(staged.target, Some(1));

    let mut applied = doc.clone();
    assert!(staged.apply(&mut applied));
    assert_eq!(doc, before);
    assert_eq!(
        applied,
        Document {
            models: vec![first, staged.model.clone(), last],
            version: crate::document::MODEL_POLISH,
            ..before.clone()
        }
    );

    let mut stale = before;
    stale.models[0].notes.push("edited overlap".into());
    let edited = stale.clone();
    assert!(!staged.apply(&mut stale));
    assert_eq!(stale, edited);
}

#[test]
fn staged_append_places_a_new_both_view_after_an_unrelated_model() {
    let mut doc = Document::default();
    let existing = doc.add_atom("O", Point::new(-250., 0.));
    let atom = doc.add_atom("C", Point::new(36., 0.));
    let make_model = |id| {
        models3d::Model3d::new(
            &doc,
            vec![models3d::Placed { id, xyz: [0.; 3] }],
            vec![],
            models3d::ForceField::Mmff94s,
        )
    };
    let old = make_model(existing);
    let mut model = make_model(atom);
    model.display = Display::Both;
    doc.models.push(old.clone());
    let staged = CalculationModel::new(&doc, model, None);
    assert!(staged.previous.is_empty());
    assert_eq!(staged.target, None);
    assert!(staged.apply(&mut doc));
    let [kept, appended] = doc.models.as_slice() else {
        panic!("expected the existing and appended models");
    };
    assert_eq!(kept, &old);
    // The desktop at bb2012622 placed the new Both view beside its drawing.
    assert_eq!(staged.model.offset, Point::default());
    assert_eq!(
        appended,
        &models3d::Model3d {
            offset: Point::new(61.596077, 0.),
            ..staged.model.clone()
        }
    );
    assert_eq!(appended.linked_atoms, [atom]);
    assert_eq!(doc.version, crate::document::MODEL_POLISH);
}

#[test]
fn build_notes_always_pass_model_validation() {
    let long = "C1, ".repeat(200);
    let note = super::model_note(&format!("worker said:\nheap limit {long}"));
    assert!(!note.chars().any(char::is_control));
    assert!(note.len() <= 512, "{}", note.len());
    assert!(note.starts_with("worker said: heap limit C1"));
}

#[test]
fn alternating_double_bond_borazine_build_falls_back_to_uff_and_queues_refinement() {
    let mut doc = Document::default();
    let radius = 42.0_f32;
    let elements = ["B", "N", "B", "N", "B", "N"];
    let atoms: Vec<_> = elements
        .iter()
        .enumerate()
        .map(|(i, element)| {
            let angle = std::f32::consts::TAU * i as f32 / 6.0;
            doc.add_atom(
                element,
                Point::new(radius * angle.cos(), radius * angle.sin()),
            )
        })
        .collect();
    for i in 0..6 {
        let order = if i % 2 == 0 { 2 } else { 1 };
        doc.add_bond(atoms[i], atoms[(i + 1) % 6], order, "plain");
    }

    // Shared build pipeline used by both Show as 3D and xTB Calculations.
    let build = stages::Build::prepare(&doc, &atoms, Default::default()).unwrap();
    assert!(!build.relaxed());
    assert_eq!(build.force_field, crate::geometry::ForceField::Mmff94s);

    let positions: Vec<_> = (0..6)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / 6.0;
            crate::geometry::Point3 {
                x: 1.44 * angle.cos(),
                y: 1.44 * angle.sin(),
                z: 0.0,
            }
        })
        .collect();
    let optimized = crate::geometry::Optimized {
        conformer: crate::geometry::Conformer {
            positions,
            original_atom_count: 6,
            hydrogen_parents: Vec::new(),
        },
        ensemble: Vec::new(),
        initial_energy: 1.0,
        energy: 0.5,
        gradient: None,
        converged: true,
        iterations: 10,
        force_field: crate::geometry::ForceField::Uff,
        diagnostics: Vec::new(),
        approximations: vec![
            "UFF used: MMFF94s parameters are unavailable for this molecule".into(),
            "UFF type B_2 (trigonal planar) for B".into(),
        ],
    };

    let generated = build.generated(&doc, &optimized).unwrap();
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    assert!(matches!(generated, stages::Generated::Refine(Some(_))));
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
    assert!(matches!(generated, stages::Generated::Model(_)));

    let direct = stages::Build::prepare_with_method(
        &doc,
        &atoms,
        Default::default(),
        stages::Model3dMethod::Uff,
    )
    .unwrap();
    assert_eq!(direct.force_field, crate::geometry::ForceField::Uff);
    let mut model = match direct.generated(&doc, &optimized).unwrap() {
        stages::Generated::Model(model) => model,
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        stages::Generated::Refine(_) => panic!("Explicit UFF should finish directly"),
    };
    direct.finish(&mut model, optimized.force_field, None);
    model.display = Display::Both;
    assert!(direct.stage(&doc, model).apply(&mut doc));
    let saved = serde_json::to_vec(&doc).unwrap();
    let reopened = Document::from_json(&saved).unwrap();
    assert_eq!(
        reopened.models[0].notes,
        ["UFF type B_2 (trigonal planar) for B"]
    );
}
