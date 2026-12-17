use super::super::ImageBond;
use super::*;
use reshiki::{bonds::DATIVE, materials3d::SurfaceSiteKind};

#[test]
fn copy_keeps_only_internal_links_in_source_order_and_detaches_drawing_ids() {
    let mut source = Structure::empty();
    let scaffold = source.add_atom("C", [-2., 0., 0.], None);
    let metal = source.add_atom("Pt", [0.; 3], Some(scaffold));
    let donor = source.add_atom("N", [2., 0., 0.], None);
    source.bonds.push(Bond3::normalized(donor, metal, DATIVE));
    source.constraints.push(InternalConstraint {
        atoms: vec![scaffold, metal],
        scan: None,
    });
    source.constraints.push(InternalConstraint {
        atoms: vec![donor, metal],
        scan: Some((5, 0.1)),
    });
    source.atoms[metal].frozen = true;
    source.atoms[metal].adsorbate = true;
    source.atoms[donor].isotope = Some(15);
    source.atoms[donor].source = Some(42);
    source.atoms[donor].drawing_input = Some((true, [1.; 3]));
    source.atoms[donor].group_source = Some(GroupSource::Copied {
        from_drawing: false,
        edit: 53,
    });
    let before = source.clone();
    let cluster = source.copy_surface_cluster(&[donor, metal]).unwrap();
    assert_eq!(source, before);
    assert_eq!(cluster.atoms[0].element, "Pt");
    assert!(cluster.atoms[0].frozen);
    assert!(!cluster.atoms[0].adsorbate);
    assert_eq!(cluster.atoms[1].isotope, Some(15));
    assert_eq!(cluster.atoms[1].source, None);
    assert_eq!(cluster.atoms[1].drawing_input, None);
    assert_eq!(cluster.atoms[1].copy_edit(), None);
    assert_eq!(cluster.bonds, [Bond3::normalized(1, 0, DATIVE)]);
    assert_eq!(
        cluster.constraints,
        [InternalConstraint {
            atoms: vec![1, 0],
            scan: Some((5, 0.1))
        }]
    );
    let mut target = Structure::empty();
    target.add_atom("O", [0.; 3], None);
    let positions = vec![[3., 0., 0.], [5., 0., 0.]];
    assert_eq!(
        target.insert_cluster(&cluster, positions, false).unwrap(),
        [1, 2]
    );
    assert_eq!(target.bonds, [Bond3::normalized(2, 1, DATIVE)]);
    assert_eq!(target.constraints[0].atoms, [2, 1]);
    assert!(target.atoms.iter().all(|a| !a.adsorbate));
}

#[test]
fn copy_unwraps_finite_components_and_rejects_an_extended_network() {
    let mut source = Structure::empty();
    source.add_atom("N", [9.5, 0., 0.], None);
    source.add_atom("N", [0.6, 0., 0.], None);
    source.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
    source.crossings = Some(vec![ImageBond {
        a: 0,
        b: 1,
        image: [1, 0, 0],
        order: 3,
    }]);
    let cluster = source.copy_surface_cluster(&[]).unwrap();
    assert_eq!(cluster.bonds, [Bond3::normalized(0, 1, 3)]);
    assert!((cluster.atoms[1].xyz[0] - cluster.atoms[0].xyz[0] - 1.1).abs() < 1e-8);
    source.bonds.push(Bond3::normalized(0, 1, 1));
    assert!(
        source
            .copy_surface_cluster(&[])
            .unwrap_err()
            .contains("Extract shell")
    );
    assert_eq!(source.copy_surface_cluster(&[0]).unwrap().atoms.len(), 1);
}

#[test]
fn marker_preview_and_insert_share_a_rigid_pose_on_a_rotated_slab() {
    let mut slab = Structure::empty();
    slab.add_atom("Pt", [3., 6., 6.], None);
    slab.cell = Some(Lattice {
        vectors: [[0., 12., 0.], [0., 0., 12.], [20., 0., 0.]],
    });
    let mut molecule = Structure::empty();
    molecule.add_atom("Pt", [0.; 3], None);
    molecule.add_atom("Pt", [2.4, 0., 0.], Some(0));
    molecule.constraints.push(InternalConstraint {
        atoms: vec![0, 1],
        scan: None,
    });
    let cluster = molecule.copy_surface_cluster(&[]).unwrap();
    let top = |s: &Structure| {
        s.orient_cluster(&cluster, 30., 90.)
            .unwrap()
            .sites(2.5)
            .into_iter()
            .find(|site| site.kind == SurfaceSiteKind::Top)
            .unwrap()
    };
    let marker = top(&slab);
    assert!(!marker.occupied);
    let base = slab
        .orient_cluster(&cluster, 30., 90.)
        .unwrap()
        .resolve_site(AdsorbateSite::Top, 2.5)
        .unwrap();
    assert!(len3(sub3(marker.position, base)) < 1e-8);
    let preview = slab.cluster_positions(&cluster, base, 30., 90.).unwrap();
    let vector = sub3(preview[1], preview[0]);
    assert!((len3(vector) - 2.4).abs() < 1e-8);
    assert!((vector[0] + 1.2).abs() < 1e-8 && vector[1].abs() < 1e-8 && vector[2] > 2.);
    assert!((preview[1][0] - 5.5).abs() < 1e-8);
    assert!((preview[0][2] + preview[1][2] - 12.).abs() < 1e-8);
    let added = slab
        .place_cluster_at_position(&cluster, base, 30., 90.)
        .unwrap();
    assert_eq!(added, [1, 2]);
    for (&i, p) in added.iter().zip(preview) {
        assert_eq!(slab.atoms[i].xyz, p);
        assert!(slab.atoms[i].adsorbate);
    }
    assert_eq!(slab.bonds, [Bond3::normalized(1, 2, 1)]);
    assert_eq!(slab.constraints[0].atoms, [1, 2]);
    let occupied = top(&slab);
    assert_eq!(occupied.anchor_atoms, [0]);
    assert!(occupied.occupied);
    let before = slab.clone();
    assert!(
        slab.place_cluster_at_position(&cluster, base, 30., 90.)
            .is_err()
    );
    assert_eq!(slab, before);
}

#[test]
fn unbonded_cluster_checks_its_own_images_and_translated_substrate_atoms() {
    let mut slab = Structure::empty();
    slab.add_atom("Pt", [3., 7., 3.], None);
    slab.cell = Some(Lattice {
        vectors: [[6., 0., 0.], [0., 14., 0.], [2., 1., 20.]],
    });
    let mut particle = Structure::empty();
    particle.add_atom("Au", [0.; 3], None);
    particle.add_atom("Au", [5., 0., 0.], None);
    let cluster = particle.copy_surface_cluster(&[]).unwrap();
    let err = slab
        .cluster_positions(&cluster, [3., 7., 5.5], 0., 0.)
        .unwrap_err();
    assert!(
        err.contains("Au–Au") && err.contains("periodic copy") && err.contains("1.00 Å"),
        "{err}"
    );
    let positions = slab
        .cluster_positions(&cluster, [3., 7., 5.5], 0., 90.)
        .unwrap();
    assert!((len3(sub3(positions[0], positions[1])) - 5.).abs() < 1e-8);
    // The first atom would sit on a copy of the substrate shifted by 2a+c.
    assert!(
        slab.cluster_positions(&cluster, [17., 10.5, 23.], 0., 90.)
            .is_err()
    );
}

#[test]
fn unbonded_cluster_must_fit_below_the_next_layer_of_a_sheared_slab() {
    let mut slab = Structure::empty();
    slab.add_atom("Pt", [2., 4., 8.], None);
    slab.cell = Some(Lattice {
        vectors: [[12., 0., 0.], [0., 12., 0.], [4., 0., 12.]],
    });
    let mut particle = Structure::empty();
    particle.add_atom("C", [0.; 3], None);
    particle.add_atom("C", [0., 0., 9.65], None);
    let cluster = particle.copy_surface_cluster(&[]).unwrap();
    // The next Pt layer is at 20 Å, shifted 4 Å sideways from the top site.
    let top = slab
        .orient_cluster(&cluster, 0., 0.)
        .unwrap()
        .sites(2.5)
        .into_iter()
        .find(|s| s.kind == SurfaceSiteKind::Top)
        .unwrap();
    assert!(top.occupied);
    assert!(
        slab.orient_cluster(&cluster, 0., 0.)
            .unwrap()
            .resolve_site(AdsorbateSite::Top, 2.5)
            .is_err()
    );
    let before = slab.clone();
    assert!(
        slab.place_cluster_at_position(&cluster, top.position, 0., 0.)
            .unwrap_err()
            .contains("next slab")
    );
    assert_eq!(slab, before);
    let base = slab
        .orient_cluster(&cluster, 0., 0.)
        .unwrap()
        .resolve_site(AdsorbateSite::Top, 2.)
        .unwrap();
    assert_eq!(
        slab.place_cluster_at_position(&cluster, base, 0., 0.)
            .unwrap(),
        [1, 2]
    );
}

#[test]
fn marker_clearance_matches_full_image_checks_on_a_sheared_terrace() {
    let mut slab = Structure::empty();
    slab.add_atom("Pt", [3., 6., 6.], None);
    slab.add_atom("Pt", [3., 8.5, 6.], None);
    let o = slab.add_atom("O", [5.5, 6., 6.], None);
    slab.atoms[o].adsorbate = true;
    slab.cell = Some(Lattice {
        vectors: [[0., 12., 0.], [0., 0., 12.], [17., 3., -1.]],
    });
    let mut donor = Structure::empty();
    donor.add_atom("C", [0.; 3], None);
    donor.add_atom("N", [1., 1., 4.5], None);
    let cluster = donor.copy_surface_cluster(&[]).unwrap();
    for tilt in [-55., 0., 35.] {
        let mut pose = slab.orient_cluster(&cluster, tilt, 70.).unwrap();
        let checks: Vec<_> = (0..=45)
            .flat_map(|i| [5., 6., 8.5, 11.].map(|y| [3. + f64::from(i) * 0.25, y, 6.]))
            .collect();
        let observed: Vec<_> = checks.iter().map(|&p| pose.check_position(p)).collect();
        assert!(observed.iter().any(Result::is_ok));
        assert!(observed.iter().any(Result::is_err));
        // Disable only the layer rejection, leaving all contact radii and
        // periodic image queries unchanged.
        pose.grid.surface_reach = f64::INFINITY;
        for (&p, result) in checks.iter().zip(observed) {
            assert_eq!(pose.check_position(p), result, "{tilt}° at {p:?}");
        }
    }
}
