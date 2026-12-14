use super::*;

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn rotation_about(axis: V3, degrees: f64) -> M3 {
    let k = scale(axis, 1. / norm(axis));
    let (s, c) = degrees.to_radians().sin_cos();
    let [x, y, z] = k;
    let t = 1. - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// A cell from lengths and angles in degrees.
fn lattice(a: f64, b: f64, c: f64, alpha: f64, beta: f64, gamma: f64) -> M3 {
    let (ca, cb, cg) = (
        alpha.to_radians().cos(),
        beta.to_radians().cos(),
        gamma.to_radians().cos(),
    );
    let sg = gamma.to_radians().sin();
    let cy = (ca - cb * cg) / sg;
    [
        [a, 0., 0.],
        [b * cg, b * sg, 0.],
        [c * cb, c * cy, c * (1. - cb * cb - cy * cy).sqrt()],
    ]
}

const CHIRAL: [V3; 5] = [
    [0., 0., 0.],
    [1.5, 0., 0.],
    [0., 1.2, 0.],
    [0., 0., 0.9],
    [0.4, -0.7, 1.3],
];

#[test]
fn kabsch_recovers_a_known_rotation_and_translation() {
    let r = rotation_about([1., 2., -0.5], 73.);
    let mobile = CHIRAL.to_vec();
    let reference: Vec<V3> = mobile
        .iter()
        .map(|p| add(mat_vec(r, *p), [3., -2., 7.5]))
        .collect();
    let fit = kabsch_align(&mobile, &reference).unwrap();
    assert!(fit.rmsd_ang < 1e-9, "{}", fit.rmsd_ang);
    assert!(fit.max_deviation_ang < 1e-9);
    assert!(close(det3(fit.rotation), 1., 1e-12));
    for (got, want) in fit.rotation.iter().flatten().zip(r.iter().flatten()) {
        assert!(close(*got, *want, 1e-9));
    }
    for (got, want) in fit.aligned.iter().zip(&reference) {
        assert!(norm(sub(*got, *want)) < 1e-9);
    }
}

#[test]
fn kabsch_never_reflects_a_mirror_image() {
    let mirror: Vec<V3> = CHIRAL.iter().map(|[x, y, z]| [*x, *y, -z]).collect();
    let fit = kabsch_align(&mirror, &CHIRAL).unwrap();
    assert!(close(det3(fit.rotation), 1., 1e-12));
    assert!(fit.rmsd_ang > 0.1, "Enantiomers do not superimpose");
}

#[test]
fn kabsch_handles_collinear_planar_and_single_atoms() {
    let line = [[0., 0., 0.], [1.2, 0., 0.], [2.4, 0., 0.]];
    let turned: Vec<V3> = line
        .iter()
        .map(|p| mat_vec(rotation_about([0., 1., 1.], 120.), *p))
        .collect();
    let fit = kabsch_align(&line, &turned).unwrap();
    assert!(fit.rmsd_ang < 1e-9 && close(det3(fit.rotation), 1., 1e-12));

    let ring: Vec<V3> = (0..6)
        .map(|k| {
            let (s, c) = (f64::from(k) * 60_f64).to_radians().sin_cos();
            [1.39 * c, 1.39 * s, 0.]
        })
        .collect();
    let flipped: Vec<V3> = ring
        .iter()
        .map(|p| mat_vec(rotation_about([1., 0., 0.], 180.), *p))
        .collect();
    let fit = kabsch_align(&ring, &flipped).unwrap();
    assert!(fit.rmsd_ang < 1e-9 && close(det3(fit.rotation), 1., 1e-12));

    let fit = kabsch_align(&[[1., 2., 3.]], &[[4., 5., 6.]]).unwrap();
    assert!(fit.rmsd_ang < 1e-12);
    assert_eq!(fit.aligned, vec![[4., 5., 6.]]);
}

#[test]
fn kabsch_rejects_mismatched_empty_and_non_finite_input() {
    assert!(kabsch_align(&[], &[]).is_none());
    assert!(kabsch_align(&[[0.; 3]], &[[0.; 3], [1., 0., 0.]]).is_none());
    assert!(kabsch_align(&[[f64::NAN, 0., 0.]], &[[0.; 3]]).is_none());
}

#[test]
fn clashes_are_sorted_by_severity_and_skip_bonds() {
    let elements = ["C", "C", "H", "H"];
    let positions = [[0., 0., 0.], [1.54, 0., 0.], [0., 5., 0.], [0., 5.3, 0.]];
    let clashes = find_clashes(&elements, &positions, None, 0.7);
    assert_eq!(clashes.len(), 1, "A C–C bond is not a clash");
    let first = clashes.first().unwrap();
    assert_eq!((first.a, first.b), (2, 3));
    assert!(close(first.distance_ang, 0.3, 1e-9));
    assert!(close(first.ratio, 0.3 / first.covalent_sum_ang, 1e-12));

    let positions = [[0., 0., 0.], [0.9, 0., 0.], [0., 5., 0.], [0., 5.2, 0.]];
    let clashes = find_clashes(&elements, &positions, None, 0.7);
    assert_eq!(clashes.len(), 2);
    assert!(clashes.windows(2).all(|w| w[0].ratio <= w[1].ratio));
    assert_eq!((clashes[0].a, clashes[0].b), (2, 3));
}

#[test]
fn periodic_clashes_use_the_minimum_image() {
    let elements = ["Na", "Cl"];
    let positions = [[0.1, 5., 5.], [9.8, 5., 5.]];
    let cell = [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]];
    assert!(find_clashes(&elements, &positions, None, 0.7).is_empty());
    let clashes = find_clashes(&elements, &positions, Some(cell), 0.7);
    assert_eq!(clashes.len(), 1);
    assert!(close(clashes[0].distance_ang, 0.3, 1e-9));

    // A strongly skewed cell describing the same lattice.
    let skewed = [[10., 0., 0.], [30., 10., 0.], [-20., 40., 10.]];
    let clashes = find_clashes(&elements, &positions, Some(skewed), 0.7);
    assert_eq!(clashes.len(), 1);
    assert!(close(clashes[0].distance_ang, 0.3, 1e-9));
}

/// An fcc(111) slab: a 2×2 surface cell, layers stacked A, B, C upward.
fn fcc111() -> (Vec<&'static str>, Vec<V3>, M3) {
    let d = 3.92 / 2_f64.sqrt();
    let h = 3.92 / 3_f64.sqrt();
    let a1 = [d, 0., 0.];
    let a2 = [d / 2., d * 3_f64.sqrt() / 2., 0.];
    let cell = [scale(a1, 2.), scale(a2, 2.), [0., 0., 25.]];
    let mut positions = Vec::new();
    for layer in 0..3 {
        let offset = scale(add(a1, a2), f64::from(layer) / 3.);
        for (i, j) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
            let p = add(add(scale(a1, i), scale(a2, j)), offset);
            positions.push(add(p, [0., 0., 5. + h * f64::from(layer)]));
        }
    }
    (vec!["Pt"; positions.len()], positions, cell)
}

fn count(sites: &[SurfaceSite], kind: SurfaceSiteKind) -> usize {
    sites.iter().filter(|s| s.kind == kind).count()
}

fn in_primary_cell(cell: M3, p: V3) -> bool {
    let f = fractional(cell, p).unwrap();
    (-1e-9..1. + 1e-9).contains(&f[0]) && (-1e-9..1. + 1e-9).contains(&f[1])
}

#[test]
fn wrapped_molecules_and_extended_networks_have_different_cycle_offsets() {
    let groups: Vec<_> = periodic_components(
        5,
        [
            (0, 1, [1, 0, 0]),
            (1, 2, [-1, 0, 0]),
            (2, 0, [0; 3]),
            (3, 4, [0; 3]),
            (3, 4, [0, 1, 0]),
        ],
    )
    .collect();
    assert_eq!(groups.len(), 2);
    assert!(!groups[0].extended);
    assert_eq!(groups[0].sites, [(0, [0; 3]), (1, [1, 0, 0]), (2, [0; 3])]);
    assert!(groups[1].extended);
}

#[test]
fn adsorption_registry_survives_shear_and_unwrapped_atoms() {
    let (elements, mut positions, mut cell) = fcc111();
    cell[1] = add(cell[1], scale(cell[0], 3.));
    positions[8] = add(positions[8], scale(cell[0], 4.));
    let sites = enumerate_adsorption_sites(&elements, &positions, &[], cell, 1.5);
    assert_eq!(count(&sites, SurfaceSiteKind::Top), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::Bridge), 12);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowFcc), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowHcp), 4);
    assert!(sites.iter().all(|s| in_primary_cell(cell, s.position)));
}

#[test]
fn fcc111_has_top_bridge_fcc_and_hcp_sites() {
    let (elements, positions, cell) = fcc111();
    let sites = enumerate_adsorption_sites(&elements, &positions, &[], cell, 1.5);
    assert_eq!(count(&sites, SurfaceSiteKind::Top), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::Bridge), 12);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowFcc), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowHcp), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::Hollow4Fold), 0);
    let top_z = 5. + 2. * 3.92 / 3_f64.sqrt();
    for site in &sites {
        assert!(close(site.position[2], top_z + 1.5, 1e-9));
        assert!(norm(sub(site.normal, [0., 0., 1.])) < 1e-12);
        assert!(in_primary_cell(cell, site.position), "{site:?}");
        assert!(site.anchor_atoms.iter().all(|i| (8..12).contains(i)));
        assert!(!site.occupied);
        let anchors = match site.kind {
            SurfaceSiteKind::Top => 1,
            SurfaceSiteKind::Bridge => 2,
            _ => 3,
        };
        assert_eq!(site.anchor_atoms.len(), anchors);
    }
    // Hcp hollows sit over the second layer, fcc hollows over the third.
    let surface = SurfaceLattice::new(cell).unwrap();
    for site in &sites {
        let over = |layer: std::ops::Range<usize>| {
            positions[layer]
                .iter()
                .any(|p| surface.lateral_distance(*p, site.position) < 0.1)
        };
        match site.kind {
            SurfaceSiteKind::HollowHcp => assert!(over(4..8)),
            SurfaceSiteKind::HollowFcc => assert!(over(0..4) && !over(4..8)),
            _ => {}
        }
    }
}

#[test]
fn an_adsorbate_occupies_the_sites_beneath_it() {
    let (mut elements, mut positions, cell) = fcc111();
    let sites = enumerate_adsorption_sites(&elements, &positions, &[], cell, 1.2);
    let fcc = sites
        .iter()
        .find(|s| s.kind == SurfaceSiteKind::HollowFcc)
        .unwrap();
    elements.push("O");
    positions.push(fcc.position);
    let sites = enumerate_adsorption_sites(&elements, &positions, &[], cell, 1.2);
    assert_eq!(sites.len(), 24, "The adsorbate is not a surface atom");
    let beneath = sites
        .iter()
        .find(|s| {
            s.kind == SurfaceSiteKind::HollowFcc && norm(sub(s.position, fcc.position)) < 1e-6
        })
        .unwrap();
    assert!(beneath.occupied);
    assert!(sites.iter().any(|s| !s.occupied));
    assert!(
        sites
            .iter()
            .filter(|s| s.kind == SurfaceSiteKind::Top && !s.occupied)
            .count()
            >= 1
    );
}

#[test]
fn fcc100_has_four_fold_hollows_and_no_three_fold_ones() {
    let d = 2.772;
    let cell = [[2. * d, 0., 0.], [0., 2. * d, 0.], [0., 0., 20.]];
    let mut positions = Vec::new();
    for (layer, offset) in [(0., 0.), (1., d / 2.)] {
        for (i, j) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
            positions.push([i * d + offset, j * d + offset, 5. + 1.96 * layer]);
        }
    }
    let elements = vec!["Cu"; positions.len()];
    let sites = enumerate_adsorption_sites(&elements, &positions, &[], cell, 1.4);
    assert_eq!(count(&sites, SurfaceSiteKind::Top), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::Bridge), 8);
    assert_eq!(count(&sites, SurfaceSiteKind::Hollow4Fold), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowFcc), 0);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowHcp), 0);
    for site in sites
        .iter()
        .filter(|s| s.kind == SurfaceSiteKind::Hollow4Fold)
    {
        assert_eq!(site.anchor_atoms.len(), 4);
        assert!(in_primary_cell(cell, site.position));
    }
}

#[test]
fn hollow_registry_uses_the_spacing_of_the_island_across_the_cell_face() {
    let cell = [[24., 0., 0.], [0., 14., 0.], [0., 0., 20.]];
    let dy = 2.88 / (2. * 3_f64.sqrt());
    let positions = [
        [10., 7., 4.],
        [12.45, 7., 4.],
        [24. - 1.44, 7. - dy, 4.],
        [1.44, 7. - dy, 4.],
        [0., 7. + 2. * dy, 4.],
        // Within 30% of the local edge length, but not of the shorter pair.
        [0.8, 7., 2.],
    ];
    let sites = adsorption_sites_on_substrate(&positions, &[true; 6], cell, 1.5);
    assert_eq!(count(&sites, SurfaceSiteKind::Bridge), 4);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowFcc), 0);
    assert_eq!(count(&sites, SurfaceSiteKind::HollowHcp), 1);
    assert!(
        sites
            .iter()
            .any(|s| s.kind == SurfaceSiteKind::HollowHcp && s.anchor_atoms == [2, 3, 4])
    );
}

#[test]
fn isolated_site_has_no_bridge_to_a_distant_copy() {
    let cell = [[8., 0., 0.], [0., 8., 0.], [0., 0., 20.]];
    let sites = adsorption_sites_on_substrate(&[[0., 0., 1.]], &[true], cell, 1.5);
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].kind, SurfaceSiteKind::Top);
}

#[test]
fn site_enumeration_rejects_bad_input() {
    let flat = [[1., 0., 0.], [2., 0., 0.], [0., 0., 1.]];
    assert!(enumerate_adsorption_sites(&["Pt"], &[[0.; 3]], &[], flat, 1.).is_empty());
    assert!(
        enumerate_adsorption_sites(
            &[],
            &[],
            &[],
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            1.
        )
        .is_empty()
    );
}

fn multiply(u: [[i32; 3]; 3], cell: M3) -> M3 {
    u.map(|r| cartesian(cell, r.map(f64::from)))
}

fn idet(u: [[i32; 3]; 3]) -> i64 {
    let [[a, b, c], [d, e, f], [g, h, i]] = u.map(|r| r.map(i64::from));
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

#[test]
fn minkowski_reduction_recovers_a_cubic_basis_from_a_skewed_one() {
    let cubic = [[3., 0., 0.], [0., 3., 0.], [0., 0., 3.]];
    let skew = [[1, 0, 0], [5, 1, 0], [3, -7, 1]];
    let skewed = multiply(skew, cubic);
    let (reduced, u) = reduce_cell_minkowski(skewed);
    assert_eq!(idet(u), 1);
    for (got, want) in reduced
        .iter()
        .flatten()
        .zip(multiply(u, skewed).iter().flatten())
    {
        assert!(close(*got, *want, 1e-9));
    }
    assert!(reduced.iter().all(|v| close(norm(*v), 3., 1e-9)));
    assert!(close(dot(reduced[0], reduced[1]), 0., 1e-9));
    assert!(close(dot(reduced[1], reduced[2]), 0., 1e-9));
    assert!(close(det3(reduced), det3(skewed), 1e-6));
}

#[test]
fn minkowski_reduction_keeps_handedness_and_sorts_by_length() {
    let left = [[0., 0., 5.], [0., 4., 0.], [3., 0., 0.]];
    let (reduced, u) = reduce_cell_minkowski(left);
    assert_eq!(idet(u), 1);
    assert!(det3(reduced) < 0.);
    let lengths = reduced.map(norm);
    assert!(lengths[0] <= lengths[1] && lengths[1] <= lengths[2]);
    assert_eq!(lengths, [3., 4., 5.]);

    let fcc = [[0., 2., 2.], [2., 0., 2.], [2., 2., 0.]];
    let skewed = multiply([[1, 2, 3], [0, 1, 4], [0, 0, 1]], fcc);
    let (reduced, u) = reduce_cell_minkowski(skewed);
    assert_eq!(idet(u), 1);
    assert!(reduced.iter().all(|v| close(norm(*v), 8_f64.sqrt(), 1e-9)));

    let flat = [[1., 0., 0.], [2., 0., 0.], [0., 0., 1.]];
    assert_eq!(
        reduce_cell_minkowski(flat),
        (flat, [[1, 0, 0], [0, 1, 0], [0, 0, 1]])
    );
}

#[test]
fn crystal_systems_follow_the_metric_symmetry() {
    let system = |cell| detect_crystal_system(cell, 1e-3, 0.1);
    assert_eq!(system(lattice(4., 4., 4., 90., 90., 90.)), "Cubic");
    assert_eq!(system(lattice(4., 4., 6., 90., 90., 90.)), "Tetragonal");
    assert_eq!(system(lattice(3., 4., 5., 90., 90., 90.)), "Orthorhombic");
    assert_eq!(system(lattice(3., 3., 5., 90., 90., 120.)), "Hexagonal");
    assert_eq!(system(lattice(5., 5., 5., 75., 75., 75.)), "Trigonal");
    assert_eq!(system(lattice(3., 4., 5., 90., 100., 90.)), "Monoclinic");
    assert_eq!(system(lattice(3., 4., 5., 80., 95., 105.)), "Triclinic");
    // Primitive cells of centered cubic lattices.
    assert_eq!(system([[0., 2., 2.], [2., 0., 2.], [2., 2., 0.]]), "Cubic");
    assert_eq!(
        system([[-1.5, 1.5, 1.5], [1.5, -1.5, 1.5], [1.5, 1.5, -1.5]]),
        "Cubic"
    );
    // A skewed basis of a cubic lattice, and a nearly cubic one within tolerance.
    let skewed = multiply(
        [[1, 0, 0], [5, 1, 0], [3, -7, 1]],
        lattice(4., 4., 4., 90., 90., 90.),
    );
    assert_eq!(system(skewed), "Cubic");
    assert_eq!(
        detect_crystal_system(lattice(4., 4.0005, 4., 90.05, 90., 90.), 1e-2, 0.2),
        "Cubic"
    );
    assert_eq!(
        system([[1., 0., 0.], [2., 0., 0.], [0., 0., 1.]]),
        "Triclinic"
    );
}

fn square(a: f64) -> M3 {
    [[a, 0., 0.], [0., a, 0.], [0., 0., 15.]]
}

#[test]
fn interface_matches_a_two_by_two_top_on_a_bottom_cell() {
    let bottom = [("Mo", [0., 0., 2.]), ("S", [2., 2., 3.5])];
    let top = [("C", [0.5, 0.5, 7.])];
    let slab = build_interface_slab(square(4.), &bottom, square(2.), &top, 3., 10., 3, 1.).unwrap();
    assert_eq!(slab.bottom_repeat, [1, 1]);
    assert_eq!(slab.top_repeat, [2, 2]);
    assert!(slab.strain_percent < 1e-9);
    assert_eq!(slab.atoms.len(), 6);
    assert_eq!(slab.atoms.iter().filter(|a| a.from_top).count(), 4);
    let height = |a: &InterfaceAtom| a.xyz[2];
    let bottom_high = slab
        .atoms
        .iter()
        .filter(|a| !a.from_top)
        .map(height)
        .fold(f64::MIN, f64::max);
    for atom in slab.atoms.iter().filter(|a| a.from_top) {
        assert!(close(height(atom) - bottom_high, 3., 1e-9));
        assert_eq!(atom.element, "C");
    }
    let mut lateral: Vec<(f64, f64)> = slab
        .atoms
        .iter()
        .filter(|a| a.from_top)
        .map(|a| (a.xyz[0], a.xyz[1]))
        .collect();
    lateral.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(lateral, [(0.5, 0.5), (0.5, 2.5), (2.5, 0.5), (2.5, 2.5)]);
    assert_eq!(slab.cell[0], [4., 0., 0.]);
    assert_eq!(slab.cell[1], [0., 4., 0.]);
    // 1.5 Å bottom slab, 3 Å gap, then vacuum.
    assert!(close(slab.cell[2][2], 1.5 + 3. + 10., 1e-9));
    let low = slab.atoms.iter().map(height).fold(f64::MAX, f64::min);
    assert!(close(low, 5., 1e-9), "Half the vacuum lies below");
}

#[test]
fn interface_strains_the_top_slab_and_respects_limits() {
    let bottom = [("Si", [0., 0., 0.])];
    let top = [("Ge", [0., 0., 0.])];
    let slab =
        build_interface_slab(square(3.), &bottom, square(3.1), &top, 2., 12., 3, 5.).unwrap();
    assert_eq!((slab.bottom_repeat, slab.top_repeat), ([1, 1], [1, 1]));
    assert!(close(slab.strain_percent, (1. - 3. / 3.1) * 100., 1e-9));

    // 3 × 3.0 = 9.0 ≈ 2 × 4.5: the larger cells match exactly.
    let slab =
        build_interface_slab(square(3.), &bottom, square(4.5), &top, 2., 12., 3, 5.).unwrap();
    assert_eq!((slab.bottom_repeat, slab.top_repeat), ([3, 3], [2, 2]));
    assert!(slab.strain_percent < 1e-9);

    assert!(build_interface_slab(square(3.), &bottom, square(3.1), &top, 2., 12., 3, 2.).is_err());
    assert!(build_interface_slab(square(3.), &bottom, square(3.), &top, 2., 12., 0, 2.).is_err());
    assert!(build_interface_slab(square(3.), &[], square(3.), &top, 2., 12., 2, 2.).is_err());
    assert!(build_interface_slab(square(3.), &bottom, square(3.), &top, -1., 12., 2, 2.).is_err());
    assert!(preview_interface_match(square(3.), 400, square(3.), 400, 2, 2.).is_some());
    let crowded = vec![("Si", [0., 0., 0.]); MAX_INTERFACE_ATOMS];
    assert!(build_interface_slab(square(3.), &crowded, square(3.), &top, 2., 12., 2, 2.).is_err());
    let flat = [[3., 0., 0.], [6., 0., 0.], [0., 0., 10.]];
    assert!(build_interface_slab(flat, &bottom, square(3.), &top, 2., 12., 2, 2.).is_err());
}

#[test]
fn minimum_image_handles_heavily_skewed_cells() {
    // Lattice with rows (3,0,0), (30,3,0), (0,0,15) and fractional displacement (0, 0.49, 0):
    // true shortest periodic image is (0.3, 1.47, 0) with length ~1.50 Å (not 11.79 Å).
    let skewed = [[3., 0., 0.], [30., 3., 0.], [0., 0., 15.]];
    let d = cartesian(skewed, [0., 0.49, 0.]);
    let img = minimum_image_delta(skewed, d);
    assert!(
        (norm(img) - 1.5003).abs() < 0.01,
        "Expected ~1.50 Å minimum image in skewed cell, got {:.3} Å ({img:?})",
        norm(img)
    );
    let clashes = find_clashes(&["I", "I"], &[[0., 0., 0.], d], Some(skewed), 0.7);
    assert_eq!(clashes.len(), 1);
}

#[test]
fn slab_in_plane_reduction_keeps_c_and_oxide_adsorbate_is_not_top_layer() {
    let c = [0., 0., 22.];
    let slab_cell = [[5., 0., 0.], [10., 4., 0.], c];
    let (red, u) = reduce_slab_in_plane(slab_cell);
    assert_eq!(red[2], c);
    assert_eq!(idet(u), 1);
    assert!(norm(red[0]) <= 4.01 && norm(red[1]) <= 5.01);

    let cell = [[6., 0., 0.], [0., 6., 0.], [0., 0., 18.]];
    let elements = [
        "Ti", "O", "Ti", "O", // lower layer z = 2.0
        "Ti", "O", "Ti", "O", // top terrace z = 4.2
        "O", // adsorbed *O at z = 6.0 above (0, 0)
    ];
    let positions = [
        [0., 0., 2.0],
        [3., 0., 2.0],
        [0., 3., 2.0],
        [3., 3., 2.0],
        [0., 0., 4.2],
        [3., 0., 4.2],
        [0., 3., 4.2],
        [3., 3., 4.2],
        [0., 0., 6.0],
    ];
    let sites = enumerate_adsorption_sites(&elements, &positions, &[], cell, 1.8);
    assert!(
        sites.iter().all(|s| (s.position[2] - 6.0).abs() < 0.15),
        "Sites should sit 1.8 Å above the z=4.2 terrace, not above the adsorbed *O"
    );
    let top_sites: Vec<_> = sites
        .iter()
        .filter(|s| s.kind == SurfaceSiteKind::Top)
        .collect();
    assert_eq!(top_sites.len(), 4);
    assert!(top_sites.iter().any(|s| s.occupied));
    assert!(top_sites.iter().any(|s| !s.occupied));
}

#[test]
fn interface_matches_hexagonal_pt111_with_rectangular_tio2_via_zur_mcgill() {
    let a_pt = 5.55;
    let pt_cell = [
        [a_pt, 0., 0.],
        [-0.5 * a_pt, 0.5 * 3_f64.sqrt() * a_pt, 0.],
        [0., 0., 18.],
    ];
    let tio2_cell = [[4.59, 0., 0.], [0., 4.59, 0.], [0., 0., 15.]];
    let pt_atoms = [("Pt", [0., 0., 2.]), ("Pt", [2.775, 0., 4.2])];
    let tio2_atoms = [("Ti", [0., 0., 2.]), ("O", [2.3, 2.3, 3.0])];
    let slab = build_interface_slab(
        pt_cell,
        &pt_atoms,
        tio2_cell,
        &tio2_atoms,
        2.6,
        12.0,
        3,
        8.0,
    )
    .expect("Zur-McGill 2D search should match hexagonal Pt(111) with rectangular TiO2(001)");
    assert!(slab.strain_percent <= 8.0);
    assert!(slab.atoms.iter().any(|a| !a.from_top && a.element == "Pt"));
    assert!(slab.atoms.iter().any(|a| a.from_top && a.element == "Ti"));
}
