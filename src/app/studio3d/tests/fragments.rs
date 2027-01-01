use super::super::structure::{ElementGeometry, ElementPlacement, ImageBond};
use super::super::{Action, ViewportEvent, handle_studio_local_action};
use super::{ComputeConfig, ComputeTask, FragmentKind, Structure, Studio, run_local_calculation};

#[test]
fn inversion_preserves_the_ring_and_the_next_stereocenter() {
    use super::super::structure::{cross3, dot3, sub3};
    let mut s = Structure::empty();
    let center = s.add_atom("C", [0.; 3], None);
    let a = s.add_atom("N", [1., 1., 1.], Some(center));
    let b = s.add_atom("C", [1., -1., -1.], Some(center));
    let c = s.add_atom("C", [2., 1., 0.], Some(a));
    let d = s.add_atom("C", [2., -1., 0.], Some(b));
    s.set_bond_order(c, d, 1);
    let h = s.add_atom("H", [-1., 1., -1.], Some(center));
    let next = s.add_atom("C", [-1., -1., 1.], Some(center));
    let f = s.add_atom("F", [-2., -2., 0.], Some(next));
    let cl = s.add_atom("Cl", [-2., 0., 2.], Some(next));
    s.add_atom("H", [0., -2., 2.], Some(next));
    let volume = |s: &Structure, i: usize, neighbors: [usize; 3]| {
        let [p, q, r] = neighbors.map(|j| sub3(s.atoms[j].xyz, s.atoms[i].xyz));
        dot3(p, cross3(q, r))
    };
    let before = s.clone();
    s.invert_stereocenter(center).unwrap();
    assert_eq!(s.atoms[..=d], before.atoms[..=d]);
    assert!(volume(&s, center, [a, b, h]) * volume(&before, center, [a, b, h]) < 0.);
    assert!(volume(&s, next, [center, f, cl]) * volume(&before, next, [center, f, cl]) > 0.);
    for bond in &s.bonds {
        let length = |st: &Structure| st.measure_distance(bond.a, bond.b).unwrap();
        assert!((length(&s) - length(&before)).abs() < 1e-10);
    }

    // Wrap just the distal atoms, then also a bond at the center. Inversion
    // must give the same vectors along each stored bond as in the molecule.
    let cell = super::Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
    for z in [8.5, 9.5] {
        use super::super::structure::{add3, len3};
        let mut wrapped = before.clone();
        for a in &mut wrapped.atoms {
            a.xyz = add3(a.xyz, [5., 5., z]);
        }
        wrapped.cell = Some(cell);
        wrapped.store_periodic_bonds();
        wrapped.wrap_into_cell(cell).unwrap();
        assert!(!wrapped.crossings.as_ref().unwrap().is_empty());
        wrapped.invert_stereocenter(center).unwrap();
        for (bond, image) in wrapped.bonded_images() {
            let vector = |st: &Structure| sub3(st.atoms[bond.b].xyz, st.atoms[bond.a].xyz);
            let actual = add3(
                vector(&wrapped),
                cell.cartesian(image.unwrap().map(f64::from)),
            );
            assert!(len3(sub3(actual, vector(&s))) < 1e-9, "{bond:?} {actual:?}");
        }
    }

    let mut network = before.clone();
    network.cell = Some(cell);
    network.crossings = Some(vec![ImageBond {
        a: c,
        b: d,
        order: 1,
        image: [1, 0, 0],
    }]);
    let unchanged = network.clone();
    assert!(network.invert_stereocenter(center).is_err());
    assert_eq!(network, unchanged);

    // Only one free branch remains. A ring atom must never move in its place.
    s.atoms[cl].frozen = true;
    let locked = s.clone();
    assert!(s.invert_stereocenter(center).is_err());
    assert_eq!(s, locked);
}

fn fragment_controls(index: usize) -> [Action; 3] {
    [
        Action::AttachActiveFragmentToSelected,
        Action::Viewport(ViewportEvent::ClickAtom {
            index,
            additive: false,
            alt: false,
        }),
        Action::Viewport(ViewportEvent::ClickEmpty {
            world: [1., 0., 0.],
            snap_anchor: Some(index),
            additive: false,
        }),
    ]
}

#[test]
fn all_fragment_controls_accept_a_nine_coordinate_platinum_surface_site() {
    let slab = Structure::preset(super::Preset::Pt111Slab);
    let pt = 9; // Site 8 already carries the preset CO.
    assert_eq!(slab.bond_order_sum(pt), 9);
    for action in fragment_controls(pt) {
        let mut tab = Studio::new(None, slab.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::SelectAtomFromList(pt));
        handle_studio_local_action(&mut tab, Action::SelectFragmentKind(FragmentKind::Carbonyl));
        handle_studio_local_action(&mut tab, action);
        let s = &tab.structure;
        let carbon = slab.atoms.len();
        assert_eq!(s.atoms.len(), carbon + 2, "{}", tab.status);
        assert!(
            s.bonds
                .iter()
                .any(|b| b.connects(pt, carbon) && b.order == 1)
        );
        assert!(
            s.bonds
                .iter()
                .any(|b| b.connects(carbon, carbon + 1) && b.order == 3)
        );
        assert!(s.atoms[carbon].xyz[2] > s.atoms[pt].xyz[2]);
        assert_eq!(s.bond_order_sum(pt), 10);
        assert!(!tab.status.contains("overlap"), "{}", tab.status);
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure, slab);
    }
}

#[test]
fn metal_ions_accept_ligands_without_adding_automatic_hydrogens() {
    for (element, charge) in [("Al", 3), ("Ga", 3), ("In", 3), ("Sn", 4)] {
        let mut s = Structure::empty();
        let metal = s.add_atom(element, [0.; 3], None);
        s.atoms[metal].charge = charge;
        assert_eq!(s.add_hydrogens(), 0);
        // Al³⁺ has a defined zero hydrogen valence. The other ions have
        // no tabulated limit for manually placing a single hydrogen.
        if element == "Al" {
            assert!(s.add_single_valence_h(metal).is_err());
        }
        let mut chloride = s.clone();
        chloride
            .place_element_fragment(
                "Cl",
                ElementGeometry::Terminal,
                ElementPlacement::AttachToAtom(metal),
            )
            .unwrap();
        assert_eq!(chloride.bond_order_sum(metal), 1);
        let mut tab = Studio::new(None, s, None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::SelectAtomFromList(metal));
        handle_studio_local_action(&mut tab, Action::SelectFragmentKind(FragmentKind::Bipy));
        handle_studio_local_action(&mut tab, Action::AttachActiveFragmentToSelected);
        assert_eq!(tab.structure.atoms.len(), 21, "{element}: {}", tab.status);
        assert_eq!(tab.structure.bond_order_sum(metal), 2);
        assert_eq!(tab.structure.atoms[metal].charge, charge);
    }
}

#[test]
fn element_and_fragment_attachment_share_main_group_limits() {
    for (element, charge, limit) in [
        ("N", 0, 3),
        ("N", 1, 4),
        ("B", 0, 3),
        ("B", -1, 4),
        ("P", 0, 5),
        ("S", 0, 6),
        ("Ge", 0, 4),
        ("Se", 0, 6),
    ] {
        let mut s = Structure::empty();
        let site = s.add_atom(element, [0.; 3], None);
        s.atoms[site].charge = charge;
        for i in 0..=limit {
            let open = i < limit;
            assert_eq!(
                s.fragment_attachment_error(site, FragmentKind::Methyl)
                    .is_none(),
                open,
                "{element} {charge:+} at {i}"
            );
            let placed = s.place_element_fragment(
                "Cl",
                ElementGeometry::Terminal,
                ElementPlacement::AttachToAtom(site),
            );
            assert_eq!(placed.is_ok(), open, "{element} {charge:+} at {i}");
        }
    }
}

#[test]
fn all_fragment_controls_respect_ammonium_valence() {
    let mut s = Structure::empty();
    let n = s.add_atom("N", [0.; 3], None);
    s.atoms[n].charge = 1;
    assert_eq!(s.add_hydrogens(), 4);
    for action in fragment_controls(n) {
        let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::SelectAtomFromList(n));
        handle_studio_local_action(&mut tab, Action::SelectFragmentKind(FragmentKind::Methyl));
        tab.compute_job.start();
        handle_studio_local_action(&mut tab, action);
        assert_eq!(tab.structure.atoms.len(), 5);
        assert!(!tab.can_undo() && tab.compute_job.running());
        assert!(tab.status.contains("valence"));
    }
}

#[test]
fn carbon_substituents_keep_their_geometry_and_bond_orders_with_or_without_a_parent() {
    use FragmentKind::{Acetyl, Ethyl, Ethynyl, Isopropyl, TertButyl, Vinyl};
    for (kind, capped, attached, angle, multiple) in [
        (Ethyl, "C₂H₆", "C₃H₈", 109.47, None),
        (Isopropyl, "C₃H₈", "C₄H₁₀", 109.47, None),
        (TertButyl, "C₄H₁₀", "C₅H₁₂", 109.47, None),
        (Vinyl, "C₂H₄", "C₃H₆", 120., Some(("C", 2))),
        (Ethynyl, "C₂H₂", "C₃H₄", 180., Some(("C", 3))),
        (Acetyl, "C₂H₄O", "C₃H₆O", 120., Some(("O", 2))),
    ] {
        let mut free = Structure::empty();
        free.attach_fragment(None, kind);
        assert_eq!(free.formula_unicode(), capped, "{kind:?}");
        assert_eq!(free.add_hydrogens(), 0);
        assert!(free.steric_clashes().is_empty(), "{kind:?}");

        let mut molecule = Structure::empty();
        let c = molecule.add_atom("C", [0.; 3], None);
        assert_eq!(molecule.add_hydrogens(), 4);
        let root = molecule.attach_fragment(Some(1), kind);
        assert_eq!(molecule.formula_unicode(), attached, "{kind:?}");
        assert_eq!(molecule.add_hydrogens(), 0);
        let actual = molecule.measure_angle_deg(c, root, root + 1).unwrap();
        assert!((actual - angle).abs() < 0.1, "{kind:?} {actual}");
        let mut unsaturated = molecule.bonds.iter().filter(|b| b.order > 1);
        assert_eq!(
            unsaturated
                .next()
                .map(|b| (molecule.atoms[b.b].element.as_str(), b.order)),
            multiple
        );
        assert!(unsaturated.next().is_none());
        for (i, atom) in molecule.atoms.iter().enumerate() {
            let expected = match atom.element.as_str() {
                "O" => 2,
                "C" => 4,
                "H" => 1,
                _ => unreachable!(),
            };
            assert_eq!(molecule.bond_order_sum(i), expected, "{kind:?} atom {i}");
        }
    }
}

#[test]
fn pme3_places_each_methyl_tetrahedrally_about_its_own_pc_bond() {
    let tetrahedral = (-1_f64 / 3.).acos().to_degrees();
    for attached in [false, true] {
        let mut s = Structure::empty();
        let ru = attached.then(|| s.add_atom("Ru", [0.; 3], None));
        let p = s.attach_fragment(ru, FragmentKind::PMe3);
        assert_eq!(s.atoms.len(), p + 13);
        assert_eq!(s.atoms[p].element, "P");
        for c in [p + 1, p + 5, p + 9] {
            assert_eq!(s.atoms[c].element, "C");
            assert!((s.measure_distance(p, c).unwrap() - 0.82_f64.hypot(1.65)).abs() < 1e-8);
            if let Some(m) = ru {
                let anti = s.measure_dihedral_deg(m, p, c, c + 1).unwrap().abs();
                assert!((anti - 180.).abs() < 1e-6);
            }
            for h in c + 1..=c + 3 {
                assert_eq!(s.atoms[h].element, "H");
                assert!((s.measure_distance(c, h).unwrap() - 1.09).abs() < 1e-8);
                for other in std::iter::once(p).chain(c + 1..h) {
                    let angle = s.measure_angle_deg(other, c, h).unwrap();
                    assert!(
                        (angle - tetrahedral).abs() < 1e-6,
                        "{other}–{c}–{h}: {angle}°"
                    );
                }
            }
        }
        assert!(s.steric_clashes().is_empty());
    }
}

#[test]
fn nitro_has_balanced_charges_and_no_hydroxyl() {
    let mut s = Structure::empty();
    let n = s.attach_fragment(None, FragmentKind::Nitro);
    assert_eq!(s.atoms[n].charge, 1);
    assert_eq!(s.atoms[n + 2].charge, -1);
    assert_eq!(s.total_charge(), 0);
    assert_eq!(s.add_hydrogens(), 0);
}

#[test]
fn eta_five_cp_coordinates_all_ring_sites_like_the_ferrocene_preset() {
    let mut s = Structure::empty();
    let fe = s.add_atom("Fe", [0.; 3], None);
    for n in [1, 2] {
        let start = s.attach_fragment(Some(fe), FragmentKind::Cp);
        if n == 1 {
            assert_eq!(s.detect_point_group(0.05), "C5v");
        }
        assert_eq!(s.bond_order_sum(fe), 5 * n);
        for carbon in start..start + 5 {
            assert_eq!(s.bond_order_sum(carbon), 4);
            assert!((s.measure_distance(fe, carbon).unwrap() - 2.05).abs() < 0.05);
        }
    }
    assert_eq!(s.atoms.len(), 21);
    // Reversing the attachment axis staggers the second ring.
    assert_eq!(s.detect_point_group(0.05), "D5d");
}

#[test]
fn a_third_cp_on_ferrocene_warns_about_overlap_and_can_be_undone() {
    let s = Structure::preset(super::Preset::Ferrocene);
    let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
    handle_studio_local_action(&mut tab, Action::SelectFragmentKind(FragmentKind::Cp));
    handle_studio_local_action(&mut tab, Action::AttachActiveFragmentToSelected);
    assert!(tab.status.contains("overlap"), "{}", tab.status);
    handle_studio_local_action(&mut tab, Action::Undo);
    assert_eq!(tab.structure, s);
}

#[test]
fn phosphine_dative_is_explicit_and_donor_first_in_either_pick_order() {
    use super::super::{CleanOutcome, Tool};
    use reshiki::bonds::DATIVE;

    let mut s = Structure::empty();
    let lu = s.add_atom("Lu", [-2.8, 0., 0.], None);
    s.atoms[lu].charge = 3;
    let p = s.attach_fragment(None, FragmentKind::PMe3);
    for picks in [[lu, p], [p, lu]] {
        let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::SetTool(Tool::Bond));
        for index in picks {
            handle_studio_local_action(
                &mut tab,
                Action::Viewport(ViewportEvent::ClickAtom {
                    index,
                    additive: false,
                    alt: false,
                }),
            );
        }
        assert_eq!(tab.selection, picks);
        let (_, candidate) = tab.selected_dative_bond().unwrap();
        assert_eq!((candidate.a, candidate.b, candidate.order), (p, lu, 1));
        let single = tab.structure.clone();
        handle_studio_local_action(&mut tab, Action::SetSelectedBond(DATIVE));
        let (i, bond) = tab.selected_dative_bond().unwrap();
        assert_eq!((bond.a, bond.b, bond.order), (p, lu, DATIVE));
        assert_eq!(tab.structure.bonds[i], bond);
        assert_eq!(tab.structure.atoms, single.atoms);
        assert_eq!(tab.structure.bond_order_sum(p), 3);
        assert_eq!(tab.structure.bond_order_sum(lu), 1);
        assert_eq!(tab.structure.add_hydrogens(), 0);
        assert_eq!(
            tab.structure
                .atoms
                .iter()
                .filter(|a| a.element == "H")
                .count(),
            9
        );

        tab.selection.reverse();
        assert_eq!(tab.selected_dative_bond().unwrap().1, bond);
        let mut coords: Vec<_> = tab.structure.atoms.iter().map(|atom| atom.xyz).collect();
        coords[lu][0] -= 0.1;
        assert!(tab.apply_clean_result(
            Ok(CleanOutcome {
                coords,
                engine_label: "Test".into(),
                delta_e_ev: -0.1,
                fallback_note: None,
                internal_constraint_count: 0,
                held_frozen: 0,
            }),
            false
        ));
        assert_eq!(tab.structure.bonds[i], bond);
        assert_eq!(tab.structure.total_charge(), 3);
        handle_studio_local_action(&mut tab, Action::SetSelectedBond(1));
        assert_eq!(tab.structure.bonds, single.bonds);
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure.bonds[i], bond);
    }
}

#[test]
fn alkoxo_single_stays_covalent_and_multiple_or_missing_bonds_cannot_be_toggled() {
    let mut s = Structure::empty();
    let lu = s.add_atom("Lu", [0.; 3], None);
    let o = s.add_atom("O", [2.1, 0., 0.], Some(lu));
    let c = s.add_atom("C", [3.2, 0.8, 0.], Some(o));
    assert_eq!(s.add_hydrogens(), 3);
    assert_eq!(s.bond_order_sum(o), 2);
    let mut tab = Studio::new(None, s, None, None, [1; 3]);
    tab.selection = vec![lu, o];
    assert_eq!(tab.selected_dative_bond().unwrap().1.order, 1);
    handle_studio_local_action(&mut tab, Action::AddHydrogens);
    assert_eq!(tab.structure.bonds[0].order, 1);
    assert_eq!(tab.structure.atoms.len(), 6);
    tab.selection = vec![lu, c];
    assert!(tab.selected_dative_bond().is_none());
    tab.selection = vec![o, c];
    tab.structure.set_bond_order(o, c, 2);
    assert!(tab.selected_dative_bond().is_none());
}

#[test]
fn bipyridine_has_complete_rings_and_two_nitrogen_donors() {
    for bound in [false, true] {
        let mut s = Structure::empty();
        let anchor = bound.then(|| s.add_atom("Fe", [0.; 3], None));
        s.attach_fragment(anchor, FragmentKind::Bipy);
        assert_eq!(s.atoms.iter().filter(|a| a.element == "H").count(), 8);
        for (i, a) in s.atoms.iter().enumerate() {
            assert_eq!(
                s.bond_order_sum(i),
                match a.element.as_str() {
                    "N" => 3,
                    "C" => 4,
                    "H" => 1,
                    "Fe" => 2,
                    _ => unreachable!(),
                }
            );
            for j in 0..i {
                assert!(s.measure_distance(i, j).unwrap() > 1., "overlap {i} {j}");
            }
        }
        let donors = s
            .bonds
            .iter()
            .filter(|b| b.order == reshiki::bonds::DATIVE)
            .collect::<Vec<_>>();
        assert_eq!(donors.len(), if bound { 2 } else { 0 });
        for b in donors {
            assert_eq!(s.atoms[b.a].element, "N");
            assert_eq!(s.atoms[b.b].element, "Fe");
            assert!((1.9..2.2).contains(&s.measure_distance(b.a, b.b).unwrap()));
        }
        assert_eq!(s.add_hydrogens(), 0);
    }
}

#[test]
fn local_preview_respects_aromatic_partial_and_quadruple_orders() {
    let relaxed_length = |element: &str, order| {
        let mut s = Structure::empty();
        s.add_atom(element, [0.; 3], None);
        s.add_atom(element, [1.5, 0., 0.], Some(0));
        s.bonds[0].order = order;
        let config = ComputeConfig {
            task: ComputeTask::GeometryOpt,
            ..Default::default()
        };
        let result = run_local_calculation(&s, &config);
        let xyz = &result.frames.last().unwrap().coords;
        xyz[1][0] - xyz[0][0]
    };
    for order in [4, 7] {
        let length = relaxed_length("C", order);
        assert!((1.37..1.43).contains(&length), "{order} {length}");
    }
    assert!(relaxed_length("Mo", 6) < relaxed_length("Mo", 3));
}

#[test]
fn protected_hydrogens_block_overbonded_replacements_without_committing() {
    let mut s = Structure::empty();
    let c = s.add_atom("C", [0.; 3], None);
    assert_eq!(s.add_hydrogens(), 4);
    for (i, atom) in s.atoms.iter_mut().enumerate() {
        atom.source = Some(i as u64 + 1);
    }
    let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(c));
    handle_studio_local_action(&mut tab, Action::SetActiveElement("N".into()));
    tab.compute_job.start();
    for action in [
        Action::Viewport(ViewportEvent::ClickAtom {
            index: c,
            additive: false,
            alt: true,
        }),
        Action::SubstituteSelected("N".into()),
    ] {
        handle_studio_local_action(&mut tab, action);
        assert_eq!(tab.structure, s);
        assert!(tab.status.contains("valence"), "{}", tab.status);
        assert!(!tab.can_undo() && tab.compute_job.running());
    }
}

#[test]
fn replacement_checks_all_required_hydrogens_before_removing_any() {
    let mut s = Structure::empty();
    let c = s.add_atom("C", [0.; 3], None);
    assert_eq!(s.add_hydrogens(), 4);
    s.atoms[1].isotope = Some(2);
    s.atoms[2].frozen = true;
    s.atoms[3].source = Some(5);
    let before = s.clone();
    for placement in [
        ElementPlacement::ReplaceAtomInPlace(c),
        ElementPlacement::ReplaceHydrogen(4),
    ] {
        assert!(
            s.place_element_fragment("O", ElementGeometry::Terminal, placement)
                .is_err()
        );
        assert_eq!(s, before);
    }
    let mut tab = Studio::new(None, s, None, None, [1; 3]);
    handle_studio_local_action(&mut tab, Action::SelectAtomFromList(c));
    handle_studio_local_action(&mut tab, Action::SubstituteSelected("O".into()));
    assert_eq!(tab.structure, before);
    handle_studio_local_action(&mut tab, Action::SubstituteSelected("N".into()));
    assert_eq!(tab.structure.atoms[c].element, "N");
    assert_eq!(tab.structure.bond_order_sum(c), 3);
    assert_eq!(tab.structure.atoms[1..], before.atoms[1..4]);
}

/// Ethanol with the methyl first, so the scaffold indices shift on removal.
fn ethanol() -> Structure {
    let mut s = Structure::empty();
    let methyl = s.add_atom("C", [0.; 3], None);
    let carbon = s.add_atom("C", [1.53, 0., 0.], Some(methyl));
    s.add_atom("O", [2.0, 1.35, 0.], Some(carbon));
    assert_eq!(s.add_hydrogens(), 6);
    s
}

#[test]
fn substituents_replace_an_ordinary_methyl_along_its_scaffold_bond() {
    use super::super::structure::{dot3, len3, sub3};
    let mut before = ethanol();
    // Scaffold identity and protection survive the edit unchanged.
    before.atoms[2].source = Some(42);
    before.atoms[6].frozen = true;
    let removed = [0, 3, 4, 5];
    let axis = sub3(before.atoms[0].xyz, before.atoms[1].xyz);
    let kinds = FragmentKind::GROUPS.into_iter().chain(FragmentKind::RINGS);
    for kind in kinds.filter(|&k| k != FragmentKind::Methyl) {
        assert_eq!(
            before.methyl_replacement(0, kind),
            Some(removed),
            "{kind:?}"
        );
        assert_eq!(before.fragment_attachment_error(0, kind), None);
        let plan = before.fragment_plan(Some(0), kind);
        assert_eq!(plan.removed, removed);
        let mut placed = before.clone();
        let root = placed.attach_fragment(Some(0), kind);
        assert_eq!(root, before.atoms.len() - removed.len());
        let scaffold: Vec<_> = (0..before.atoms.len())
            .filter(|i| !removed.contains(i))
            .map(|i| before.atoms[i].clone())
            .collect();
        assert_eq!(placed.atoms[..root], scaffold[..], "{kind:?}");
        // The ghost shows exactly the committed atoms.
        for (atom, &(element, xyz)) in placed.atoms[root..].iter().zip(&plan.atoms) {
            assert_eq!((atom.element.as_str(), atom.xyz), (element, xyz));
        }
        assert_eq!(placed.atoms.len(), root + plan.atoms.len());
        let parent = 0;
        assert!(
            placed
                .bonds
                .iter()
                .any(|b| b.connects(parent, root) && b.order == 1)
        );
        assert_eq!(placed.bond_order_sum(parent), 4, "{kind:?}");
        let bond = sub3(placed.atoms[root].xyz, placed.atoms[parent].xyz);
        assert!((dot3(bond, axis) / (len3(bond) * len3(axis)) - 1.).abs() < 1e-9);
        assert!((len3(bond) - kind.attachment_offset("C")).abs() < 1e-9);
        assert_eq!(placed.add_hydrogens(), 0, "{kind:?} leaves an open valence");

        for action in fragment_controls(0) {
            let mut tab = Studio::new(None, before.clone(), None, None, [1; 3]);
            handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
            handle_studio_local_action(&mut tab, Action::SelectFragmentKind(kind));
            handle_studio_local_action(&mut tab, action);
            assert_eq!(tab.structure.atoms, placed.atoms, "{}", tab.status);
            assert_eq!(tab.structure.bonds, placed.bonds);
            handle_studio_local_action(&mut tab, Action::Undo);
            assert_eq!(tab.structure, before);
        }
    }
}

#[test]
fn methyl_replacement_keeps_a_periodic_bond_in_the_methyl_image() {
    use super::super::structure::{add3, len3, scale3, sub3};
    let cell = super::Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
    let mut s = ethanol();
    for atom in &mut s.atoms {
        atom.xyz = add3(atom.xyz, [9.2, 5., 5.]);
    }
    s.cell = Some(cell);
    s.store_periodic_bonds();
    s.wrap_into_cell(cell).unwrap();
    assert!(!s.crossings.as_ref().unwrap().is_empty());
    let plan = s.fragment_plan(Some(0), FragmentKind::Hydroxyl);
    let root = s.attach_fragment(Some(0), FragmentKind::Hydroxyl);
    for (atom, &(_, xyz)) in s.atoms[root..].iter().zip(&plan.atoms) {
        assert_eq!(atom.xyz, xyz);
    }
    let parent = 0;
    assert_eq!(s.atoms[parent].element, "C");
    assert_eq!(s.bond_order_sum(parent), 4);
    assert_eq!(s.bond_order_sum(root), 2);
    let (bond, image) = s
        .bonded_images()
        .find(|(b, _)| b.connects(parent, root))
        .unwrap();
    let image = image.unwrap();
    assert_ne!(image, [0; 3]);
    let vector = add3(
        sub3(s.atoms[bond.b].xyz, s.atoms[bond.a].xyz),
        cell.cartesian(image.map(f64::from)),
    );
    let outward = if bond.a == parent {
        vector
    } else {
        scale3(vector, -1.)
    };
    let expected = [-FragmentKind::Hydroxyl.attachment_offset("C"), 0., 0.];
    assert!(len3(sub3(outward, expected)) < 1e-9, "{outward:?}");
}

#[test]
fn methyl_replacement_skips_protected_bridging_and_non_substituent_sites() {
    let ordinary = ethanol();
    let hydroxyl = FragmentKind::Hydroxyl;
    for kind in [
        FragmentKind::Methyl,
        FragmentKind::Carbonyl,
        FragmentKind::Water,
        FragmentKind::Ammonia,
        FragmentKind::Cp,
        FragmentKind::PMe3,
        FragmentKind::Bipy,
    ] {
        assert_eq!(ordinary.methyl_replacement(0, kind), None, "{kind:?}");
        assert!(ordinary.fragment_attachment_error(0, kind).is_some());
    }
    // A methylene and a hydroxyl oxygen are not methyl groups.
    assert_eq!(ordinary.methyl_replacement(1, hydroxyl), None);
    assert_eq!(ordinary.methyl_replacement(2, hydroxyl), None);

    type EditSite = fn(&mut Structure);
    let edits: [(&str, EditSite); 8] = [
        ("frozen carbon", |s| s.atoms[0].frozen = true),
        ("13C", |s| s.atoms[0].isotope = Some(13)),
        ("charged carbon", |s| s.atoms[0].charge = -1),
        ("frozen H", |s| s.atoms[3].frozen = true),
        ("deuterium", |s| s.atoms[4].isotope = Some(2)),
        ("drawn H", |s| s.atoms[5].source = Some(7)),
        ("fixed C–H distance", |s| {
            s.constraints
                .push(super::super::structure::InternalConstraint {
                    atoms: vec![0, 3],
                    scan: None,
                })
        }),
        ("bridging methyl", |s| {
            let pt = s.add_atom("Pt", [-1.2, -1.5, 0.], Some(0));
            s.add_atom("Pt", [-1.2, 1.5, 0.], Some(0));
            assert_eq!(s.bond_order_sum(pt), 1);
        }),
    ];
    for (name, edit) in edits {
        let mut s = ordinary.clone();
        edit(&mut s);
        assert_eq!(s.methyl_replacement(0, hydroxyl), None, "{name}");
        let plan = s.fragment_plan(Some(0), hydroxyl);
        assert!(plan.removed.is_empty(), "{name}");
        let mut tab = Studio::new(None, s.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut tab, Action::SelectAtomFromList(0));
        handle_studio_local_action(&mut tab, Action::SelectFragmentKind(hydroxyl));
        handle_studio_local_action(&mut tab, Action::AttachActiveFragmentToSelected);
        assert_eq!(tab.structure, s, "{name}");
        assert!(!tab.can_undo(), "{name}");
    }

    // Methane has no scaffold. One protected H must not become one.
    let mut methane = Structure::empty();
    methane.add_atom("C", [0.; 3], None);
    methane.add_hydrogens();
    assert_eq!(methane.methyl_replacement(0, hydroxyl), None);
    methane.atoms[1].source = Some(1);
    assert_eq!(methane.methyl_replacement(0, hydroxyl), None);
}

#[test]
fn fragment_attachment_site_selection_reroutes_rings_groups_and_ligands() {
    // 2-pyridyl vs 4-pyridyl: attaching Pyridyl at C2 (Some(2)) places the root C directly bonded to N.
    let mut s_2py = Structure::empty();
    let c = s_2py.add_atom("C", [0., 0., 0.], None);
    let (root_2py, _) =
        s_2py.attach_fragment_with_site(Some(c), [0.; 3], FragmentKind::Pyridyl, Some(2));
    assert_eq!(s_2py.atoms[root_2py].element, "C");
    let neighbors_of_root: Vec<&str> = s_2py
        .bonds
        .iter()
        .filter_map(|b| {
            if b.a == root_2py {
                Some(s_2py.atoms[b.b].element.as_str())
            } else if b.b == root_2py {
                Some(s_2py.atoms[b.a].element.as_str())
            } else {
                None
            }
        })
        .collect();
    assert!(
        neighbors_of_root.contains(&"N"),
        "2-pyridyl root must be directly bonded to ring N, got {neighbors_of_root:?}"
    );

    // 1-indolyl (N1): attaches directly through the ring Nitrogen atom!
    let mut s_n_ind = Structure::empty();
    let c = s_n_ind.add_atom("C", [0., 0., 0.], None);
    let (root_n, _) =
        s_n_ind.attach_fragment_with_site(Some(c), [0.; 3], FragmentKind::Indolyl, Some(2));
    assert_eq!(s_n_ind.atoms[root_n].element, "N");
    // Indole has 9 ring atoms + 6 remaining H atoms = 15 atoms attached to 1 parent C -> 16 total.
    assert_eq!(s_n_ind.atoms.len(), 16);

    // 1-naphthyl (α) attaches to a ring carbon bonded to a bridgehead (degree 3 heavy atom).
    let mut s_naph = Structure::empty();
    let c = s_naph.add_atom("C", [0., 0., 0.], None);
    let (root_alpha, _) =
        s_naph.attach_fragment_with_site(Some(c), [0.; 3], FragmentKind::Naphthyl, Some(5));
    let heavy_deg = |s: &Structure, i: usize| {
        s.bonds
            .iter()
            .filter(|b| {
                (b.a == i && s.atoms[b.b].element != "H")
                    || (b.b == i && s.atoms[b.a].element != "H")
            })
            .count()
    };
    let touches_bridgehead = s_naph.bonds.iter().any(|b| {
        let nb = if b.a == root_alpha {
            b.b
        } else if b.b == root_alpha {
            b.a
        } else {
            return false;
        };
        nb != c && s_naph.atoms[nb].element == "C" && heavy_deg(&s_naph, nb) == 3
    });
    assert!(
        touches_bridgehead,
        "1-naphthyl root must be adjacent to a bridgehead carbon"
    );

    // η¹-Cp (Some(0)) can attach to a non-metal carbon via a single C–C bond.
    let mut s_cp = Structure::empty();
    let c = s_cp.add_atom("C", [0., 0., 0.], None);
    assert!(
        s_cp.fragment_attachment_error_at(c, FragmentKind::Cp, None)
            .is_some()
    );
    assert!(
        s_cp.fragment_attachment_error_at(c, FragmentKind::Cp, Some(0))
            .is_none()
    );
    let (root_cp, _) = s_cp.attach_fragment_with_site(Some(c), [0.; 3], FragmentKind::Cp, Some(0));
    assert_eq!(s_cp.atoms[root_cp].element, "C");
    let links_to_parent = s_cp.bonds.iter().filter(|b| b.a == c || b.b == c).count();
    assert_eq!(links_to_parent, 1, "η¹-Cp attaches by a single σ bond");

    // Carbonyl κO attaches through O instead of C.
    let mut s_co = Structure::empty();
    let fe = s_co.add_atom("Fe", [0., 0., 0.], None);
    let (root_o, _) =
        s_co.attach_fragment_with_site(Some(fe), [0.; 3], FragmentKind::Carbonyl, Some(1));
    assert_eq!(s_co.atoms[root_o].element, "O");
}
