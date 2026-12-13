use super::super::{Action, ViewportEvent, handle_studio_local_action};
use super::{ComputeConfig, ComputeTask, FragmentKind, Structure, Studio, run_local_calculation};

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
        handle_studio_local_action(&mut tab, Action::Undo);
        assert_eq!(tab.structure, slab);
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
        tab.compute_running = true;
        handle_studio_local_action(&mut tab, action);
        assert_eq!(tab.structure.atoms.len(), 5);
        assert!(!tab.can_undo() && tab.compute_running);
        assert!(tab.status.contains("valence"));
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
