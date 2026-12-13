use super::*;
use crate::document::Point;

fn dist(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0] - b[0]);
    let dy = f64::from(a[1] - b[1]);
    let dz = f64::from(a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn angle_deg(a: [f32; 3], center: [f32; 3], b: [f32; 3]) -> f64 {
    let u = [
        f64::from(a[0] - center[0]),
        f64::from(a[1] - center[1]),
        f64::from(a[2] - center[2]),
    ];
    let v = [
        f64::from(b[0] - center[0]),
        f64::from(b[1] - center[1]),
        f64::from(b[2] - center[2]),
    ];
    let nu = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let nv = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let c = ((u[0] * v[0] + u[1] * v[1] + u[2] * v[2]) / (nu * nv)).clamp(-1.0, 1.0);
    c.acos().to_degrees()
}

fn min_all_pair_distance(model: &Model3d) -> f64 {
    let pts: Vec<[f32; 3]> = model
        .atoms
        .iter()
        .map(|a| a.xyz)
        .chain(model.hydrogens.iter().map(|h| h.xyz))
        .collect();
    let mut best = f64::INFINITY;
    for i in 0..pts.len() {
        for j in (i + 1)..pts.len() {
            best = best.min(dist(pts[i], pts[j]));
        }
    }
    best
}

fn add_haptic_ring(
    doc: &mut Document,
    metal: Option<u64>,
    center: Point,
    size: usize,
) -> (u64, Vec<u64>) {
    let radius = 42.0 / (2.0 * (std::f32::consts::PI / size as f32).sin());
    let mut ring = Vec::with_capacity(size);
    for i in 0..size {
        let t = i as f32 * std::f32::consts::TAU / size as f32;
        let id = doc.add_atom("C", center.offset(radius * t.cos(), radius * t.sin()));
        let a = doc.atom_mut(id).unwrap();
        a.aromatic = true;
        a.explicit_h = 1;
        a.label_h = 1;
        a.no_implicit = true;
        ring.push(id);
    }
    for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        doc.add_bond(a, b, 4, "plain");
    }
    let anchor = doc.add_atom("*", center);
    let p = doc.atom_mut(anchor).unwrap();
    p.centroid = ring.clone();
    p.attachment = Some(Kind::MultiCenter);
    p.no_implicit = true;
    if let Some(m) = metal {
        doc.add_bond(m, anchor, 1, "plain");
    }
    (anchor, ring)
}

fn model_xyz_by_source(model: &Model3d) -> HashMap<u64, [f32; 3]> {
    let sources = model.geometry_sources();
    model
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, placed)| sources.get(i).copied().flatten().map(|id| (id, placed.xyz)))
        .collect()
}

#[test]
fn ferrocene_l2x_metallocene_seeds_clean_3d_sandwich_and_launches() {
    let mut doc = Document::default();
    let fe = doc.add_atom("Fe", Point::new(0., 0.));
    let (_, r1) = add_haptic_ring(&mut doc, Some(fe), Point::new(0., -60.), 5);
    let (_, r2) = add_haptic_ring(&mut doc, Some(fe), Point::new(0., 60.), 5);

    let model = starting_model(&doc, &[]).unwrap().expect("ferrocene model");
    assert_eq!(model.atoms.len(), 11, "Fe + 10 C (no dummy anchors)");
    assert_eq!(model.hydrogens.len(), 10, "10 folded Cp hydrogens");
    assert!(min_all_pair_distance(&model) > 0.90);

    let pos = model_xyz_by_source(&model);
    let fe_p = pos[&fe];
    for &c in r1.iter().chain(&r2) {
        let d = dist(fe_p, pos[&c]);
        assert!((1.90..=2.25).contains(&d), "Fe–C distance {d}");
    }
    let c1 = {
        let s = r1.iter().fold([0.0f32; 3], |a, id| {
            [a[0] + pos[id][0], a[1] + pos[id][1], a[2] + pos[id][2]]
        });
        [s[0] / 5., s[1] / 5., s[2] / 5.]
    };
    let c2 = {
        let s = r2.iter().fold([0.0f32; 3], |a, id| {
            [a[0] + pos[id][0], a[1] + pos[id][1], a[2] + pos[id][2]]
        });
        [s[0] / 5., s[1] / 5., s[2] / 5.]
    };
    let cp_fe_cp = angle_deg(c1, fe_p, c2);
    assert!(cp_fe_cp > 170.0, "Cp–Fe–Cp angle {cp_fe_cp}");

    // Confirm end-to-end compatibility with science::launch & stereo_changes.
    doc.models.push(model);
    let (charge, mult) = crate::science::drawn_state(&doc, fe);
    assert_eq!((charge, mult), (0, 1));
    let launch = crate::science::launch(&doc, fe, charge, mult).unwrap();
    assert_eq!(launch.frame.numbers.len(), 21);
    assert_eq!(
        crate::science::stereo_changes(&doc, &launch.atoms, &launch.frame).unwrap(),
        vec![]
    );
}

#[test]
fn titanocene_dichloride_seeds_bent_metallocene_geometry() {
    let mut doc = Document::default();
    let ti = doc.add_atom("Ti", Point::new(0., 0.));
    let (_, r1) = add_haptic_ring(&mut doc, Some(ti), Point::new(-55., -45.), 5);
    let (_, r2) = add_haptic_ring(&mut doc, Some(ti), Point::new(55., -45.), 5);
    let cl1 = doc.add_atom("Cl", Point::new(-35., 45.));
    let cl2 = doc.add_atom("Cl", Point::new(35., 45.));
    doc.add_bond(ti, cl1, 1, "plain");
    doc.add_bond(ti, cl2, 1, "plain");

    let model = starting_model(&doc, &[]).unwrap().expect("Cp2TiCl2 model");
    assert_eq!(model.atoms.len(), 13);
    assert_eq!(model.hydrogens.len(), 10);
    assert!(min_all_pair_distance(&model) > 0.90);

    let pos = model_xyz_by_source(&model);
    let ti_p = pos[&ti];
    let cl_angle = angle_deg(pos[&cl1], ti_p, pos[&cl2]);
    assert!(
        (80.0..=118.0).contains(&cl_angle),
        "Cl–Ti–Cl angle {cl_angle}"
    );
    let ring_center = |ring: &[u64]| {
        let s = ring.iter().fold([0.0f32; 3], |a, id| {
            [a[0] + pos[id][0], a[1] + pos[id][1], a[2] + pos[id][2]]
        });
        [s[0] / 5., s[1] / 5., s[2] / 5.]
    };
    let cp_angle = angle_deg(ring_center(&r1), ti_p, ring_center(&r2));
    assert!(
        (115.0..=150.0).contains(&cp_angle),
        "Cp–Ti–Cp angle {cp_angle}"
    );
}

#[test]
fn cymantrene_piano_stool_has_linear_carbonyls_and_tripod_legs() {
    let mut doc = Document::default();
    let mn = doc.add_atom("Mn", Point::new(0., 0.));
    let (_, ring) = add_haptic_ring(&mut doc, Some(mn), Point::new(0., -60.), 5);
    let mut cs = Vec::new();
    let mut os = Vec::new();
    for (x, y) in [(-42., 30.), (0., 45.), (42., 30.)] {
        let c = doc.add_atom("C", Point::new(x, y));
        let o = doc.add_atom("O", Point::new(x * 1.8, y * 1.8));
        doc.add_bond(mn, c, 1, "plain");
        doc.add_bond(c, o, 3, "plain");
        cs.push(c);
        os.push(o);
    }

    let model = starting_model(&doc, &[]).unwrap().expect("CpMn(CO)3 model");
    assert_eq!(model.atoms.len(), 12);
    assert_eq!(model.hydrogens.len(), 5);
    assert!(min_all_pair_distance(&model) > 0.90);

    let pos = model_xyz_by_source(&model);
    let mn_p = pos[&mn];
    for (&c, &o) in cs.iter().zip(&os) {
        let mco = angle_deg(mn_p, pos[&c], pos[&o]);
        assert!(mco > 165.0, "Mn–C–O angle {mco}");
        let co = dist(pos[&c], pos[&o]);
        assert!((1.05..=1.25).contains(&co), "C≡O length {co}");
    }
    let cp_c = {
        let s = ring.iter().fold([0.0f32; 3], |a, id| {
            [a[0] + pos[id][0], a[1] + pos[id][1], a[2] + pos[id][2]]
        });
        [s[0] / 5., s[1] / 5., s[2] / 5.]
    };
    for &c in &cs {
        let ang = angle_deg(cp_c, mn_p, pos[&c]);
        assert!((105.0..=145.0).contains(&ang), "Cp–Mn–CO angle {ang}");
    }
}

#[test]
fn bis_benzene_chromium_and_eta3_allyl_and_standalone_cp_seed_cleanly() {
    // Cr(η6-C6H6)2
    let mut cr_doc = Document::default();
    let cr = cr_doc.add_atom("Cr", Point::new(0., 0.));
    add_haptic_ring(&mut cr_doc, Some(cr), Point::new(0., -65.), 6);
    add_haptic_ring(&mut cr_doc, Some(cr), Point::new(0., 65.), 6);
    let cr_model = starting_model(&cr_doc, &[]).unwrap().expect("Cr(C6H6)2");
    assert_eq!(cr_model.atoms.len(), 13);
    assert_eq!(cr_model.hydrogens.len(), 12);
    assert!(min_all_pair_distance(&cr_model) > 0.90);

    // (η3-allyl)PdCl
    let mut pd_doc = Document::default();
    let pd = pd_doc.add_atom("Pd", Point::new(0., 0.));
    let cl = pd_doc.add_atom("Cl", Point::new(0., 45.));
    pd_doc.add_bond(pd, cl, 1, "plain");
    let c1 = pd_doc.add_atom("C", Point::new(-35., -45.));
    let c2 = pd_doc.add_atom("C", Point::new(0., -60.));
    let c3 = pd_doc.add_atom("C", Point::new(35., -45.));
    for (id, h) in [(c1, 2), (c2, 1), (c3, 2)] {
        let a = pd_doc.atom_mut(id).unwrap();
        a.explicit_h = h;
        a.no_implicit = true;
    }
    pd_doc.add_bond(c1, c2, 4, "plain");
    pd_doc.add_bond(c2, c3, 4, "plain");
    let anchor = pd_doc.add_atom("*", Point::new(0., -50.));
    pd_doc.atom_mut(anchor).unwrap().centroid = vec![c1, c2, c3];
    pd_doc.atom_mut(anchor).unwrap().attachment = Some(Kind::MultiCenter);
    pd_doc.add_bond(pd, anchor, 1, "plain");
    let pd_model = starting_model(&pd_doc, &[]).unwrap().expect("allyl PdCl");
    assert_eq!(pd_model.atoms.len(), 5);
    assert_eq!(pd_model.hydrogens.len(), 5);
    assert!(min_all_pair_distance(&pd_model) > 0.90);

    // Standalone Cp with centroid (no metal)
    let mut cp_doc = Document::default();
    add_haptic_ring(&mut cp_doc, None, Point::new(0., 0.), 5);
    let cp_model = starting_model(&cp_doc, &[])
        .unwrap()
        .expect("standalone Cp");
    assert_eq!(cp_model.atoms.len(), 5);
    assert_eq!(cp_model.hydrogens.len(), 5);
    assert!(min_all_pair_distance(&cp_model) > 0.90);
}

#[test]
fn vsepr_hypervalent_shapes_and_cis_trans_platinum_preserve_isomers() {
    // 1. XeF4 -> square planar
    let mut xef4 = Document::default();
    let xe = xef4.add_atom("Xe", Point::new(0., 0.));
    let mut fs = Vec::new();
    for (x, y) in [(42., 0.), (0., 42.), (-42., 0.), (0., -42.)] {
        let f = xef4.add_atom("F", Point::new(x, y));
        xef4.add_bond(xe, f, 1, "plain");
        fs.push(f);
    }
    let m = vsepr_start(&xef4, &[]).unwrap().expect("XeF4");
    let pos = model_xyz_by_source(&m);
    let mut angles = Vec::new();
    for i in 0..4 {
        for j in (i + 1)..4 {
            angles.push(angle_deg(pos[&fs[i]], pos[&xe], pos[&fs[j]]));
        }
    }
    angles.sort_by(f64::total_cmp);
    assert!(angles[0] > 85.0 && angles[3] < 95.0, "XeF4 90°: {angles:?}");
    assert!(
        angles[4] > 175.0 && angles[5] > 175.0,
        "XeF4 180°: {angles:?}"
    );

    // 2. SF4 -> seesaw
    let mut sf4 = Document::default();
    let s = sf4.add_atom("S", Point::new(0., 0.));
    let mut sfs = Vec::new();
    for (x, y) in [(0., -42.), (0., 42.), (36., -20.), (36., 20.)] {
        let f = sf4.add_atom("F", Point::new(x, y));
        sf4.add_bond(s, f, 1, "plain");
        sfs.push(f);
    }
    let m = vsepr_start(&sf4, &[]).unwrap().expect("SF4");
    let pos = model_xyz_by_source(&m);
    let mut angles = Vec::new();
    for i in 0..4 {
        for j in (i + 1)..4 {
            angles.push(angle_deg(pos[&sfs[i]], pos[&s], pos[&sfs[j]]));
        }
    }
    angles.sort_by(f64::total_cmp);
    assert!(angles[5] > 165.0, "SF4 axial angle: {angles:?}");
    assert!(angles[4] < 120.0, "SF4 equatorial angle: {angles:?}");

    // 3. cis- vs trans-PtCl2(NH3)2 -> square planar preserving cis/trans!
    for (is_cis, coords) in [
        (true, [(-42., -42.), (42., -42.), (-42., 42.), (42., 42.)]),
        (false, [(-42., -42.), (42., 42.), (42., -42.), (-42., 42.)]),
    ] {
        let mut pt_doc = Document::default();
        let pt = pt_doc.add_atom("Pt", Point::new(0., 0.));
        let cl1 = pt_doc.add_atom("Cl", Point::new(coords[0].0, coords[0].1));
        let cl2 = pt_doc.add_atom("Cl", Point::new(coords[1].0, coords[1].1));
        let n1 = pt_doc.add_atom("N", Point::new(coords[2].0, coords[2].1));
        let n2 = pt_doc.add_atom("N", Point::new(coords[3].0, coords[3].1));
        for n in [n1, n2] {
            let a = pt_doc.atom_mut(n).unwrap();
            a.explicit_h = 3;
            a.no_implicit = true;
        }
        pt_doc.add_bond(pt, cl1, 1, "plain");
        pt_doc.add_bond(pt, cl2, 1, "plain");
        pt_doc.add_bond(n1, pt, 5, "plain");
        pt_doc.add_bond(n2, pt, 5, "plain");
        let m = vsepr_start(&pt_doc, &[]).unwrap().expect("Pt complex");
        let pos = model_xyz_by_source(&m);
        let cl_pt_cl = angle_deg(pos[&cl1], pos[&pt], pos[&cl2]);
        if is_cis {
            assert!(
                (82.0..=98.0).contains(&cl_pt_cl),
                "cis Cl–Pt–Cl expected ~90°, got {cl_pt_cl}"
            );
        } else {
            assert!(
                cl_pt_cl > 170.0,
                "trans Cl–Pt–Cl expected ~180°, got {cl_pt_cl}"
            );
        }
    }
}
