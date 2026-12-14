use super::super::structure::{
    CoordMoveMode, ElementGeometry, ElementPlacement, FragmentKind, ImageBond, SmartSelectKind,
};
use super::{Lattice, Preset, Structure};
use reshiki::document::{Document, Point};
use reshiki::models3d::{Crossing, ForceField, Model3d, Placed};

fn imported_ligand() -> Structure {
    let mut doc = Document::default();
    let atoms = [("Fe", 7.), ("C", 9.), ("C", 0.5), ("C", 2.)].map(|(element, x)| Placed {
        id: doc.add_atom(element, Point::new(x, 0.)),
        xyz: [x, 0., 0.],
    });
    doc.add_bond(atoms[0].id, atoms[1].id, 1, "plain");
    doc.add_bond(atoms[2].id, atoms[3].id, 1, "plain");
    let lattice = Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
    let cell = lattice.to_cell(vec![Crossing {
        order: 1,
        a: atoms[1].id,
        b: atoms[2].id,
        image: [1, 0, 0],
    }]);
    let model = Model3d::new(&doc, atoms.into(), vec![], ForceField::Mmff94s).with_cell(
        &doc,
        Some(cell),
        vec![],
    );
    doc.models.push(model);
    Structure::from_document_model(&doc, 0).unwrap()
}

fn wrapped_ch() -> Structure {
    let mut s = Structure::empty();
    s.add_atom("H", [10.59, 5., 5.], None);
    s.add_atom("C", [9.5, 5., 5.], Some(0));
    let cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.).unwrap();
    s.cell = Some(cell);
    s.store_periodic_bonds();
    s.wrap_into_cell(cell).unwrap();
    assert!(s.bonds.is_empty());
    s
}

#[test]
fn wrapped_ch_atom_replacement_keeps_the_bond_and_its_direction() {
    let mut s = wrapped_ch();
    let f = s
        .place_element_fragment(
            "F",
            ElementGeometry::Terminal,
            ElementPlacement::ReplaceHydrogen(0),
        )
        .unwrap();
    assert_eq!(s.bond_order_sum(1), 1);
    let length = Structure::ideal_attach_distance("C", "F", 1);
    assert!((s.atoms[f].xyz[0] - (length - 0.5)).abs() < 1e-8);
    assert_eq!(s.crossings.unwrap()[0].image, [-1, 0, 0]);
}

#[test]
fn wrapped_ch_fragment_replaces_the_hydrogen_on_the_same_side() {
    let mut s = wrapped_ch();
    let site = s.attach_fragment(Some(0), FragmentKind::Methyl);
    assert_eq!(s.atoms.len(), 5);
    assert_eq!(s.bond_order_sum(0), 1);
    assert!((s.atoms[site].xyz[0] - 1.).abs() < 1e-6);
    let edge = &s.crossings.as_ref().unwrap()[0];
    assert_eq!((edge.a, edge.b, edge.image), (0, site, [1, 0, 0]));
}

#[test]
fn wrapped_ch_atom_replacement_trims_hydrogen_across_the_boundary() {
    let mut s = wrapped_ch();
    let c = s.add_atom("C", [8.25, 5., 5.], Some(1));
    s.set_bond_order(1, c, 3);
    let n = s
        .place_element_fragment(
            "N",
            ElementGeometry::Linear,
            ElementPlacement::ReplaceAtomInPlace(1),
        )
        .unwrap();
    assert_eq!(s.atoms.len(), 2);
    assert_eq!(s.atoms[n].element, "N");
    assert_eq!(s.bond_order_sum(n), 3);
}

#[test]
fn wrapped_ch_double_bond_substitution_can_drop_a_crossing_sibling() {
    let mut s = wrapped_ch();
    let o = s.add_atom("O", [8.89, 3.94, 5.], Some(1));
    s.set_bond_order(1, o, 2);
    let h = s.add_atom("H", [8.96, 5.94, 5.], Some(1));
    let replaced = s
        .place_element_fragment(
            "O",
            ElementGeometry::Terminal,
            ElementPlacement::ReplaceHydrogen(h),
        )
        .unwrap();
    assert_eq!(s.atoms.len(), 3);
    assert_eq!(s.atoms[replaced].element, "O");
    assert_eq!(s.bond_order_sum(0), 4);
    assert!(s.crossings.unwrap().is_empty());
}

#[test]
fn periodic_valence_h_uses_the_crossing_order_at_both_ends() {
    for (order, length, angle) in [(2, 1.34, 120.), (3, 1.20, 180.), (4, 1.40, 120.)] {
        let mut s = Structure::empty();
        s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        s.add_atom("C", [9.5, 0., 0.], None);
        s.add_atom("C", [length - 0.5, 0., 0.], None);
        s.crossings = Some(vec![ImageBond {
            a: 0,
            b: 1,
            image: [1, 0, 0],
            order,
        }]);
        for carbon in [0, 1] {
            let h = s.add_single_valence_h(carbon).unwrap();
            let actual = s.measure_angle_deg(1 - carbon, carbon, h).unwrap();
            assert!(
                (actual - angle).abs() < 1e-5,
                "{order} at {carbon}: {actual}"
            );
        }
        if order == 2 {
            assert_eq!(s.add_hydrogens(), 2);
            for carbon in [0, 1] {
                let hch = s.measure_angle_deg(2 + carbon, carbon, 4 + carbon).unwrap();
                assert!((hch - 120.).abs() < 1e-5);
            }
        }
    }
}

#[test]
fn periodic_valence_h_respects_the_stored_copy_in_a_short_cell() {
    // Moving the second carbon past half a cell changes which copy is
    // nearest, but the stored bond still points to the original copy.
    for (start, moved, sign) in [(1.2, 1.4, 1.), (1.4, 1.2, -1.)] {
        let mut s = Structure::empty();
        s.cell = Lattice::from_parameters(2.6, 8., 8., 90., 90., 90.);
        s.add_atom("C", [0.; 3], None);
        s.add_atom("C", [start, 0., 0.], None);
        s.set_bond_order(0, 1, 3);
        s.atoms[1].xyz[0] = moved;
        let h = s.add_single_valence_h(0).unwrap();
        assert!(sign * s.atoms[h].xyz[0] < -1.);
    }
}

#[test]
fn periodic_valence_h_avoids_both_ends_of_a_self_image() {
    for stored in [false, true] {
        let mut s = Structure::empty();
        s.add_atom("C", [0.; 3], None);
        s.cell = Lattice::from_parameters(1.54, 5., 5., 90., 90., 90.);
        if stored {
            s.store_periodic_bonds();
        }
        assert_eq!(s.bond_order_sum(0), 2);
        assert_eq!(s.add_hydrogens(), 2);
        assert!(s.atoms[1..].iter().all(|h| h.xyz[0].abs() < 1e-9));
    }
}

#[test]
fn baking_copies_benzene_orders_without_recreating_removed_bonds() {
    let mut s = Structure::preset(Preset::Benzene);
    s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
    s.remove_bond(0, 6);
    let original = s.bonds.clone();
    let n = s.atoms.len();
    assert!(s.toggle_internal_freeze(&[0, 1]));
    s.bake_supercell([2, 1, 1]).unwrap();
    assert!(s.notes.last().unwrap().contains("original cell only"));
    assert_eq!(s.constraints.len(), 1);
    assert_eq!(s.total_bond_count(), 2 * original.len());
    assert_eq!(s.bonds.iter().filter(|bond| bond.order == 2).count(), 6);
    for offset in [0, n] {
        for bond in &original {
            assert!(s.bonds.iter().any(|b| {
                b.connects(offset + bond.a, offset + bond.b) && b.order == bond.order
            }));
        }
    }
}

#[test]
fn baking_maps_crossings_to_the_right_copy_and_preserves_self_images() {
    let mut s = imported_ligand();
    let images = s.crossings.as_mut().unwrap();
    images[0].image = [-1, 1, 0];
    images[0].order = 2;
    images.push(ImageBond {
        a: 0,
        b: 0,
        image: [0, 0, 1],
        order: 1,
    });
    let n = s.atoms.len();
    s.bake_supercell([2, 3, 1]).unwrap();
    assert!(!s.notes.last().unwrap().contains("constraints"));
    assert_eq!(s.total_bond_count(), 6 * 4);
    // Copies are ordered by x, then y, then z. From (1,0,0), the
    // neighboring (0,1,0) copy lies inside the enlarged cell.
    assert!(
        s.bonds
            .iter()
            .any(|b| b.connects(3 * n + 1, n + 2) && b.order == 2)
    );
    let images = s.crossings.as_ref().unwrap();
    // From (0,2,0), that same displacement crosses both outer faces.
    assert!(images.contains(&ImageBond {
        a: 2 * n + 1,
        b: 3 * n + 2,
        image: [-1, 1, 0],
        order: 2,
    }));
    for copy in 0..6 {
        assert!(images.contains(&ImageBond {
            a: copy * n,
            b: copy * n,
            image: [0, 0, 1],
            order: 1,
        }));
    }
}

#[test]
fn redetecting_a_large_supercell_keeps_both_short_axis_neighbors() {
    let mut s = Structure::preset(Preset::NaCl);
    s.bake_supercell([1, 4, 4]).unwrap();
    s.bake_supercell([1, 2, 2]).unwrap();
    assert_eq!(s.atoms.len(), 512);
    assert_eq!(s.total_bond_count(), 1536);
    s.detect_bonds();
    assert_eq!(s.total_bond_count(), 1536);
    s.store_periodic_bonds();
    let mut degree = vec![0; s.atoms.len()];
    for (bond, _) in s.bonded_images() {
        degree[bond.a] += 1;
        degree[bond.b] += 1;
    }
    assert!(degree.iter().all(|&count| count == 6));
}

#[test]
fn auto_bond_keeps_the_metal_network_beneath_co_after_doping() {
    for count in [1, 12] {
        let mut slab = Structure::preset(Preset::Pt111Slab);
        slab.substitute_doping("Pt", "Ni", count).unwrap();
        // Wrap through the substrate so the adsorbate cannot be identified
        // by comparing raw Cartesian heights to the highest metal atom.
        let cell = slab.cell.unwrap();
        for atom in &mut slab.atoms {
            atom.xyz[2] -= 4.;
        }
        slab.wrap_into_cell(cell).unwrap();
        slab.detect_bonds();
        slab.store_periodic_bonds();
        let mut degree = [0; 12];
        for (bond, _) in slab.bonded_images() {
            if bond.a < 12 && bond.b < 12 {
                degree[bond.a] += 1;
                degree[bond.b] += 1;
            }
        }
        // Six in-plane neighbors plus three in each adjacent layer.
        assert_eq!(degree, [9, 9, 9, 9, 12, 12, 12, 12, 9, 9, 9, 9]);
    }
}

#[test]
fn co_below_a_step_edge_does_not_erase_the_metal_substrate() {
    let mut slab = Structure::preset(Preset::Pt111Slab);
    // Raise a neighboring terrace site to the height of the adsorbed C.
    slab.atoms[9].xyz[2] = slab.atoms[12].xyz[2];
    slab.detect_bonds();
    slab.store_periodic_bonds();
    let bottom_contacts = slab.bonded_images().filter(|(b, _)| b.a == 0 || b.b == 0);
    assert_eq!(bottom_contacts.count(), 9);
}

#[test]
fn wrapped_slab_uses_the_exposed_terrace_for_markers_and_placement() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(2.775, 2.775, 20., 90., 90., 120.);
    slab.add_atom("Pt", [0., 0., 19.], None);
    slab.add_atom("Pt", [0., 0., 1.], None);
    assert_eq!(
        slab.smart_select(&[0], SmartSelectKind::LayersBelow)
            .unwrap()
            .0,
        [0]
    );
    let sites = slab
        .enumerated_adsorption_sites(1.86, AdsorbateKind::H, 0.)
        .unwrap();
    assert!(!sites.is_empty());
    for site in sites {
        assert_eq!(site.anchor_atoms, [1]);
        assert!((site.position[2] - 2.86).abs() < 1e-9);
    }
    let added = slab
        .place_adsorbate_on_slab(AdsorbateSite::Top, AdsorbateKind::Co, 1.86, 0.)
        .unwrap();
    assert!((slab.atoms[added[0]].xyz[2] - 2.86).abs() < 1e-9);
    assert_eq!(slab.atoms[0].xyz[2], 19.);
    assert_eq!(
        slab.smart_select(&[], SmartSelectKind::Adsorbate)
            .unwrap()
            .0,
        added
    );
    assert!(
        slab.place_adsorbate_on_slab(AdsorbateSite::Top, AdsorbateKind::Co, 1.86, 0.)
            .is_err()
    );
}

#[test]
fn invalid_adsorption_inputs_do_not_place_atoms_or_create_undo_entries() {
    use super::super::{Action, Studio, handle_studio_local_action, viewport::ViewportEvent};
    let slab = Structure::preset(Preset::Pt111Slab);
    for (height, tilt) in [("NaN", "0"), ("1.95", "inf"), ("", "0")] {
        let mut studio = Studio::new(None, slab.clone(), None, None, [1; 3]);
        handle_studio_local_action(&mut studio, Action::SetAdsorbateHeight(height.into()));
        handle_studio_local_action(&mut studio, Action::SetAdsorbateTilt(tilt.into()));
        for action in [
            Action::PlaceAdsorbate,
            Action::Viewport(ViewportEvent::ClickAdsorptionSite(0)),
        ] {
            handle_studio_local_action(&mut studio, action);
            assert!(studio.status.contains("finite"), "{}", studio.status);
            assert_eq!(studio.structure, slab);
            assert!(!studio.can_undo());
        }
    }
}

#[test]
fn primitive_surface_markers_stay_on_platinum_for_every_template() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    for kind in AdsorbateKind::ALL {
        let mut slab = Structure::empty();
        slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
        slab.add_atom("Pt", [0.; 3], None);
        slab.detect_bonds();
        slab.place_adsorbate_on_slab(AdsorbateSite::Top, kind, 2.1, 0.)
            .unwrap();
        let sites = slab
            .enumerated_adsorption_sites(2.3, AdsorbateKind::H, 0.)
            .unwrap();
        assert!(sites.iter().any(|s| s.occupied), "{kind}");
        for site in sites {
            assert_eq!(site.anchor_atoms, [0], "{kind}");
            assert!((site.position[2] - 2.3).abs() < 1e-9, "{kind}");
        }
    }
}

#[test]
fn placed_oxygen_and_hydroxyl_stay_above_the_metal_after_auto_bond() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    use super::super::{Studio, StudioDocument};
    for kind in [AdsorbateKind::Oh, AdsorbateKind::O] {
        for (site, height, layers) in [
            (AdsorbateSite::Bridge, 1.5, 1),
            (AdsorbateSite::Hollow, 1.3, 1),
            (AdsorbateSite::Bridge, 1.95, 2),
        ] {
            let mut slab = Structure::empty();
            slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
            for layer in 0..layers {
                slab.add_atom("Pt", [0., 0., layer as f64 * 2.27], None);
            }
            slab.detect_bonds();
            slab.place_adsorbate_on_slab(site, kind, height, 0.)
                .unwrap();
            let studio = Studio::new(None, slab.clone(), None, None, [1; 3]);
            let json = StudioDocument::from_studio(&studio)
                .to_json_pretty()
                .unwrap();
            let reopened = StudioDocument::from_json(&json).unwrap().structure;
            assert!(reopened.atoms[layers].adsorbate);
            let [redetected, imported] = auto_bond_and_reimport(reopened);
            for s in [slab, redetected, imported] {
                let (metal, _) = s
                    .atoms
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.element == "Pt")
                    .max_by(|(_, a), (_, b)| a.xyz[2].total_cmp(&b.xyz[2]))
                    .unwrap();
                let sites = s
                    .enumerated_adsorption_sites(height, AdsorbateKind::H, 0.)
                    .unwrap();
                assert!(!sites.is_empty());
                assert!(
                    sites.iter().all(|s| s.anchor_atoms == [metal]),
                    "{kind} {site:?}"
                );
                assert_eq!(
                    s.bonded_images()
                        .filter(|(b, _)| b.connects(metal, metal))
                        .count(),
                    3
                );
            }
        }
    }
}

#[test]
fn visible_sites_report_and_recover_from_invalid_template_edits() {
    use super::super::{Action, Studio, handle_studio_local_action, structure::AdsorbateKind};
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
    slab.add_atom("Pt", [0.; 3], None);
    let mut studio = Studio::new(None, slab, None, None, [1; 3]);
    handle_studio_local_action(&mut studio, Action::SetAdsorbateKind(AdsorbateKind::Ooh));
    handle_studio_local_action(&mut studio, Action::ToggleAdsorptionSites);
    handle_studio_local_action(&mut studio, Action::SetAdsorbateTilt("30".into()));
    assert!(studio.status.contains("periodic copy"));
    handle_studio_local_action(&mut studio, Action::SetAdsorbateTilt("0".into()));
    assert!(studio.show_adsorption_sites);
    assert!(studio.status.contains("free"));
    assert!(!studio.can_undo());
}

#[test]
fn tilted_ooh_must_clear_its_own_periodic_copies() {
    use super::super::structure::{AdsorbateKind::Ooh, AdsorbateSite::Top};
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
    slab.add_atom("Pt", [0.; 3], None);
    slab.detect_bonds();
    let original = slab.clone();
    for tilt in [30., 75.] {
        assert!(slab.resolve_adsorbate_site(Top, Ooh, 2.1, tilt).is_err());
        assert!(
            slab.enumerated_adsorption_sites(2.1, Ooh, tilt)
                .unwrap_err()
                .contains("periodic copy")
        );
        for result in [
            slab.place_adsorbate_on_slab(Top, Ooh, 2.1, tilt),
            slab.place_adsorbate_at_position([0., 0., 2.1], [0., 0., 1.], Ooh, tilt),
        ] {
            assert!(result.unwrap_err().contains("periodic copy"));
        }
        assert_eq!(slab, original);
    }
    slab.bake_supercell([2, 2, 1]).unwrap();
    slab.place_adsorbate_on_slab(Top, Ooh, 2.1, 30.).unwrap();
    slab.detect_bonds();
    slab.store_periodic_bonds();
    assert_eq!(
        slab.bonded_images()
            .filter(|(b, _)| b.a >= 4 && b.b >= 4)
            .count(),
        2
    );
}

#[test]
fn occupied_nickel_island_leaves_gold_bridges_and_hollows_available() {
    use super::super::structure::{AdsorbateKind::H, AdsorbateSite};
    use reshiki::materials3d::SurfaceSiteKind;
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(20., 12., 18., 90., 90., 90.);
    for (element, x, spacing) in [("Ni", 5., 2.45), ("Au", 15., 2.88)] {
        let dy = spacing / (2. * 3_f64.sqrt());
        for (dx, y) in [(-spacing / 2., -dy), (spacing / 2., -dy), (0., 2. * dy)] {
            slab.add_atom(element, [x + dx, 6. + y, 3.], None);
        }
    }
    // The Ni hollow and all three adjacent bridges are blocked.
    slab.add_atom("H", [5., 6., 4.8], None);
    let sites = slab.enumerated_adsorption_sites(1.8, H, 0.).unwrap();
    for (site, kind, count) in [
        (AdsorbateSite::Bridge, SurfaceSiteKind::Bridge, 3),
        (AdsorbateSite::Hollow, SurfaceSiteKind::HollowFcc, 1),
    ] {
        let free: Vec<_> = sites
            .iter()
            .filter(|s| s.kind == kind && !s.occupied)
            .collect();
        assert_eq!(free.len(), count, "{site:?}");
        assert!(free.iter().all(|s| {
            s.anchor_atoms
                .iter()
                .all(|&i| slab.atoms[i].element == "Au")
        }));
        let mut placed = slab.clone();
        let added = placed.place_adsorbate_on_slab(site, H, 1.8, 0.).unwrap();
        assert!(
            free.iter()
                .any(|s| s.position == placed.atoms[added[0]].xyz)
        );
    }
}

#[test]
fn unreduced_square_surface_keeps_both_bridges_and_fourfold_hollow() {
    use super::super::structure::{AdsorbateKind::O, AdsorbateSite::Hollow};
    use reshiki::materials3d::SurfaceSiteKind::{Bridge, Hollow4Fold};
    let mut slab = Structure::empty();
    // b' = b + 2a is the same square net in an oblique basis.
    let cell = Lattice {
        vectors: [[2.55, 0., 0.], [5.10, 2.55, 0.], [0., 0., 16.]],
    };
    slab.cell = Some(cell);
    slab.add_atom("Cu", [0., 0., 3.], None);
    let sites = slab.enumerated_adsorption_sites(1.4, O, 0.).unwrap();
    assert_eq!(sites.iter().filter(|s| s.kind == Bridge).count(), 2);
    let hollows: Vec<_> = sites.iter().filter(|s| s.kind == Hollow4Fold).collect();
    assert_eq!(hollows.len(), 1);
    let f = cell.fractional(hollows[0].position).unwrap();
    assert!((f[0] - 0.5).abs() < 1e-9 && (f[1] - 0.5).abs() < 1e-9);
    let added = slab.place_adsorbate_on_slab(Hollow, O, 1.4, 0.).unwrap();
    assert_eq!(slab.atoms[added[0]].xyz, hollows[0].position);
}

#[test]
fn charged_halide_termination_is_a_layer_even_without_drawn_cation_bonds() {
    use super::super::structure::AdsorbateKind;
    for metal in ["K", "Cs"] {
        let mut slab = Structure::preset(Preset::NaCl);
        slab.substitute_atoms(&[0, 1, 2, 3], metal);
        slab.cleave_miller_slab(1, 1, 1, 2, 12.).unwrap();
        let top = slab
            .atoms
            .iter()
            .map(|a| a.xyz[2])
            .reduce(f64::max)
            .unwrap();
        let layer: Vec<_> = slab
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, atom)| (top - atom.xyz[2] < 1e-6).then_some(i))
            .collect();
        assert!(
            layer
                .iter()
                .all(|&i| slab.atoms[i].element == "Cl" && slab.atoms[i].charge < 0)
        );
        assert!(
            slab.smart_select(&[], SmartSelectKind::Adsorbate).is_err(),
            "{metal}Cl"
        );
        assert_eq!(
            slab.smart_select(&[layer[0]], SmartSelectKind::Layer)
                .unwrap()
                .0,
            layer
        );
        let sites = slab
            .enumerated_adsorption_sites(1.8, AdsorbateKind::H, 0.)
            .unwrap();
        assert!(!sites.is_empty());
        assert!(
            sites
                .iter()
                .flat_map(|s| &s.anchor_atoms)
                .all(|i| layer.contains(i))
        );
    }
}

#[test]
fn square_surface_hollow_placement_uses_the_fourfold_marker() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    use reshiki::materials3d::SurfaceSiteKind;
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(2.55, 2.55, 16., 90., 90., 90.);
    slab.add_atom("Cu", [0., 0., 3.], None);
    let sites = slab
        .enumerated_adsorption_sites(1.4, AdsorbateKind::O, 0.)
        .unwrap();
    let hollow = sites
        .iter()
        .find(|s| s.kind == SurfaceSiteKind::Hollow4Fold)
        .unwrap();
    let added = slab
        .place_adsorbate_on_slab(AdsorbateSite::Hollow, AdsorbateKind::O, 1.4, 0.)
        .unwrap();
    assert_eq!(slab.atoms[added[0]].xyz, hollow.position);
    assert_eq!(
        slab.bonded_images()
            .filter(|(b, _)| b.connects(0, added[0]))
            .count(),
        4
    );
}

#[test]
fn a_periodic_silicon_overlayer_remains_the_surface_after_stacking() {
    use super::super::structure::AdsorbateKind;
    let mut base = Structure::empty();
    base.cell = Lattice::from_parameters(5.43, 5.43, 18., 90., 90., 90.);
    for x in [0., 2.715] {
        for y in [0., 2.715] {
            base.add_atom("Cu", [x, y, 2.], None);
        }
    }
    let (stack, ..) = base.build_interface_with(Preset::Silicon, 2.5).unwrap();
    let [redetected, imported] = auto_bond_and_reimport(stack.clone());
    for slab in [stack, redetected, imported] {
        let top = slab
            .atoms
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.xyz[2].total_cmp(&b.xyz[2]))
            .unwrap()
            .0;
        assert_eq!(slab.atoms[top].element, "Si");
        assert!(slab.smart_select(&[], SmartSelectKind::Adsorbate).is_err());
        assert!(slab.smart_select(&[top], SmartSelectKind::Layer).is_ok());
        let markers = slab
            .enumerated_adsorption_sites(1.8, AdsorbateKind::H, 0.)
            .unwrap();
        assert!(markers.iter().any(|s| s.anchor_atoms == [top]));
    }
}

#[test]
fn a_bond_across_one_boundary_does_not_turn_a_molecule_into_a_layer() {
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(6., 6., 18., 90., 90., 90.);
    slab.add_atom("Pt", [0., 0., 3.], None);
    slab.add_atom("C", [0.25, 0., 5.], None);
    slab.add_atom("O", [5.1, 0., 5.], None);
    for s in auto_bond_and_reimport(slab) {
        assert_eq!(
            s.smart_select(&[], SmartSelectKind::Adsorbate).unwrap().0,
            [1, 2]
        );
        assert!(s.smart_select(&[1], SmartSelectKind::Layer).is_err());
    }
}

#[test]
fn multi_contact_ligands_stay_above_the_platinum_terrace() {
    use super::super::structure::AdsorbateKind;
    for ligand in ["Cl", "S"] {
        let mut slab = Structure::empty();
        slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
        slab.add_atom("Pt", [0., 0., 3.], None);
        slab.add_atom(ligand, [1.3875, 0.801, 5.], None);
        for s in auto_bond_and_reimport(slab) {
            assert_eq!(
                s.bonded_images()
                    .filter(|(b, _)| b.a == 0 && b.b == 0)
                    .count(),
                3,
                "{ligand}"
            );
            assert_eq!(
                s.smart_select(&[], SmartSelectKind::Adsorbate).unwrap().0,
                [1]
            );
            let markers = s
                .enumerated_adsorption_sites(1.8, AdsorbateKind::H, 0.)
                .unwrap();
            assert!(!markers.is_empty());
            assert!(markers.iter().all(|site| site.anchor_atoms == [0]));
        }
    }
}

#[test]
fn non_template_adsorbates_on_metals_are_selected_and_excluded_from_placement() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut slab = Structure::preset(Preset::Pt111Slab);
    slab.delete_atoms(&[12, 13]);
    slab.atoms[9].element = "Ni".into();
    let [x, y, z] = slab.atoms[8].xyz;
    let chlorine = slab.add_atom("Cl", [x, y, z + 2.3], Some(8));
    let (selection, _) = slab.smart_select(&[], SmartSelectKind::Adsorbate).unwrap();
    assert_eq!(selection, [chlorine]);
    let (anchor, _, _) = slab
        .resolve_adsorbate_site(AdsorbateSite::Top, AdsorbateKind::H, 1.8, 0.)
        .unwrap();
    assert!(
        (anchor[2] - z).abs() < 1e-6,
        "anchor {anchor:?}, Pt height {z}"
    );
    assert_ne!(anchor, slab.atoms[8].xyz);
    let sites = slab
        .enumerated_adsorption_sites(1.8, AdsorbateKind::H, 0.)
        .unwrap();
    assert!(sites.iter().any(|s| s.anchor_atoms == [9]), "Ni dopant");
    assert!(
        sites
            .iter()
            .all(|site| !site.anchor_atoms.contains(&chlorine))
    );
}

#[test]
fn oxygen_on_both_faces_of_a_multilayer_slab_keeps_metal_bonds() {
    let mut slab = Structure::empty();
    let cell = Lattice::from_parameters(2.775, 2.775, 22., 90., 90., 60.).unwrap();
    slab.cell = Some(cell);
    for layer in 0..4 {
        slab.add_atom("Pt", [0., 0., f64::from(layer) * 2.27], None);
    }
    for z in [22. - 1.3, 3. * 2.27 + 1.3] {
        slab.add_atom("O", cell.cartesian([1. / 3., 1. / 3., z / 22.]), None);
    }
    for s in auto_bond_and_reimport(slab) {
        let (selected, _) = s.smart_select(&[], SmartSelectKind::Adsorbate).unwrap();
        assert_eq!(selected.len(), 2);
        assert!(selected.iter().all(|&i| s.atoms[i].element == "O"));
        for (i, a) in s
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| a.element == "Pt")
        {
            assert_eq!(
                s.bonded_images().filter(|(b, _)| b.connects(i, i)).count(),
                3,
                "{a:?}"
            );
        }
    }
}

#[test]
fn oxygen_on_both_sides_of_a_metal_layer_is_not_a_surface_adsorbate() {
    // Wrapped O–Pt–O layer. Both oxygen sites touch three Pt images,
    // but the lower one lies across the periodic boundary.
    let mut slab = Structure::empty();
    let cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 60.).unwrap();
    slab.cell = Some(cell);
    slab.add_atom("Pt", [0.; 3], None);
    for sign in [-1., 1.] {
        let z = (sign * 1.3_f64).rem_euclid(18.);
        slab.add_atom("O", cell.cartesian([sign / 3., sign / 3., z / 18.]), None);
    }
    for s in auto_bond_and_reimport(slab) {
        assert_eq!(s.total_bond_count(), 6);
        assert!(s.bonded_images().all(|(b, _)| b.a != b.b));
    }
}

#[test]
fn packed_carbon_dioxide_keeps_two_double_bonds_after_auto_bond() {
    use super::super::structure::SolventKind;
    let mut s = Structure::empty();
    s.cell = Lattice::from_parameters(15., 15., 15., 90., 90., 90.);
    assert_eq!(s.pack_solvent(SolventKind::Co2, 1).unwrap(), 1);
    s.detect_bonds();
    s.store_periodic_bonds();
    assert_eq!(
        s.bonded_images().map(|(b, _)| b.order).collect::<Vec<_>>(),
        [2, 2]
    );
}

#[test]
fn stacking_a_wrapped_slab_preserves_its_thickness() {
    let mut slab = Structure::preset(Preset::Pt111Slab);
    let cell = slab.cell.unwrap();
    let stack = |s: &Structure| s.build_interface_with(Preset::Pt111Slab, 2.).unwrap().0;
    let reference = stack(&slab);
    for atom in &mut slab.atoms {
        atom.xyz[2] -= 4.;
    }
    slab.wrap_into_cell(cell).unwrap();
    let wrapped = stack(&slab);
    assert_eq!(reference.atoms.len(), wrapped.atoms.len());
    for (before, after) in reference.atoms.iter().zip(&wrapped.atoms) {
        assert!((before.xyz[2] - after.xyz[2]).abs() < 1e-9);
    }
}

#[test]
fn adsorption_keeps_every_contact_to_periodic_copies_of_one_metal_site() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    for (site, height, expected) in [
        (AdsorbateSite::Bridge, 1.5, 2),
        (AdsorbateSite::Hollow, 1.3, 3),
    ] {
        let mut slab = Structure::empty();
        slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
        slab.add_atom("Pt", [0.; 3], None);
        slab.detect_bonds();
        slab.store_periodic_bonds();
        let original = slab.crossings.clone().unwrap();
        let mut picked = slab.clone();
        let (_, base, _) = slab
            .resolve_adsorbate_site(site, AdsorbateKind::Co, height, 0.)
            .unwrap();
        slab.place_adsorbate_on_slab(site, AdsorbateKind::Co, height, 0.)
            .unwrap();
        picked
            .place_adsorbate_at_position(base, [0., 0., 1.], AdsorbateKind::Co, 0.)
            .unwrap();
        for placed in [slab, picked] {
            let contacts: std::collections::HashSet<_> = placed
                .bonded_images()
                .filter(|(b, _)| b.connects(0, 1))
                .map(|(_, image)| image.unwrap())
                .collect();
            assert_eq!(contacts.len(), expected);
            assert_eq!(placed.total_bond_count(), original.len() + expected + 1);
            assert!(placed.crossings.as_ref().unwrap().starts_with(&original));
            assert!(
                placed
                    .bonds
                    .iter()
                    .any(|b| b.connects(1, 2) && b.order == 3)
            );
            // Auto-bond must keep all three independent Pt self-images
            // even when the C and O atoms outnumber the Pt sites.
            let mut redetected = placed;
            redetected.detect_bonds();
            redetected.store_periodic_bonds();
            assert_eq!(
                redetected
                    .bonded_images()
                    .filter(|(b, _)| b.a == 0 && b.b == 0)
                    .count(),
                3
            );
        }
    }
}

#[test]
fn a_single_nickel_layer_with_co_keeps_its_in_plane_neighbors() {
    let mut slab = Structure::preset(Preset::Pt111Slab);
    slab.delete_atoms(&(0..8).collect::<Vec<_>>());
    slab.substitute_doping("Pt", "Ni", 4).unwrap();
    slab.detect_bonds();
    slab.store_periodic_bonds();
    let nickel_bonds = slab.bonded_images().filter(|(b, _)| b.a < 4 && b.b < 4);
    assert_eq!(nickel_bonds.count(), 12);
}

fn auto_bond_and_reimport(mut structure: Structure) -> [Structure; 2] {
    let text = super::super::input::write_extxyz(&structure);
    let (doc, _) = reshiki::crystal::read("xyz", &text).unwrap();
    let mut imported = Structure::from_document_model(&doc, 0).unwrap();
    imported.restore_imported_metal_contacts();
    structure.detect_bonds();
    structure.store_periodic_bonds();
    [structure, imported]
}

#[test]
fn bridge_and_hollow_ooh_keep_the_platinum_network() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    for (site, height, expected) in [
        (AdsorbateSite::Bridge, 1.5, 2),
        (AdsorbateSite::Hollow, 1.3, 3),
    ] {
        let mut slab = Structure::empty();
        slab.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
        slab.add_atom("Pt", [0.; 3], None);
        slab.detect_bonds();
        slab.place_adsorbate_on_slab(site, AdsorbateKind::Ooh, height, 0.)
            .unwrap();
        assert_eq!(
            slab.bonded_images()
                .filter(|(b, _)| b.connects(0, 1))
                .count(),
            expected
        );
        for s in auto_bond_and_reimport(slab) {
            let pt = |i: usize| s.atoms[i].element == "Pt";
            let mut molecule = s
                .bonded_images()
                .filter(|(b, _)| !pt(b.a) && !pt(b.b))
                .map(|(b, _)| {
                    let mut pair = [s.atoms[b.a].element.as_str(), s.atoms[b.b].element.as_str()];
                    pair.sort_unstable();
                    (pair, b.order)
                })
                .collect::<Vec<_>>();
            molecule.sort_unstable();
            assert_eq!(molecule, [(["H", "O"], 1), (["O", "O"], 1)]);
            assert_eq!(
                s.bonded_images()
                    .filter(|(b, _)| pt(b.a) && pt(b.b))
                    .count(),
                3,
                "{site:?}"
            );
        }
    }
}

#[test]
fn peroxide_without_hydrogen_still_coordinates_lithium() {
    // One peroxide between two Li layers. The in-plane repeat is short
    // enough to create Li self-image bonds if the O–O pair is ignored.
    let mut slab = Structure::empty();
    slab.cell = Lattice::from_parameters(3., 3., 16., 90., 90., 120.);
    for sign in [-1., 1.] {
        slab.add_atom("Li", [0., 0., 8. + sign * 2.65], None);
        slab.add_atom("O", [0., 0., 8. + sign * 0.75], None);
    }
    for s in auto_bond_and_reimport(slab) {
        assert_eq!(s.total_bond_count(), 3);
        assert!(s.bonded_images().all(|(b, _)| b.a != b.b));
    }
}

#[test]
fn solvent_does_not_remove_platinum_contacts_on_import_or_auto_bond() {
    use super::super::structure::SolventKind;
    let mut s = Structure::preset(Preset::Pt111Slab);
    s.add_vacuum_slab(2, 22.).unwrap();
    assert_eq!(s.pack_solvent(SolventKind::Water, 12).unwrap(), 12);
    for slab in auto_bond_and_reimport(s) {
        let pt = |i: usize| slab.atoms[i].element == "Pt";
        assert_eq!(
            slab.bonded_images()
                .filter(|(b, _)| pt(b.a) && pt(b.b))
                .count(),
            60
        );
    }
}

#[test]
fn neutral_carbonate_and_nitrate_oxygens_coordinate_the_metal() {
    // Calcite-type cells without formal charges. Each oxygen belongs to
    // a planar oxyanion and must still count toward cation coordination.
    for (metal, center, a, c, radius) in [
        ("Ca", "C", 4.99, 17.062, 1.286),
        ("Na", "N", 4.9, 16.2, 1.23),
    ] {
        let mut crystal = Structure::empty();
        let cell = Lattice::from_parameters(a, a, c, 90., 90., 120.).unwrap();
        crystal.cell = Some(cell);
        for [x, y, z] in [
            [0., 0., 0.],
            [2. / 3., 1. / 3., 1. / 3.],
            [1. / 3., 2. / 3., 2. / 3.],
        ] {
            for (shift, direction) in [(0., 1.), (0.5, -1.)] {
                crystal.add_atom(metal, cell.cartesian([x, y, z + shift]), None);
                let layer = z + shift + 0.25;
                crystal.add_atom(center, cell.cartesian([x, y, layer]), None);
                let u = direction * radius / a;
                for [dx, dy] in [[u, 0.], [0., u], [-u, -u]] {
                    crystal.add_atom("O", cell.cartesian([x + dx, y + dy, layer]), None);
                }
            }
        }
        for mut s in auto_bond_and_reimport(crystal) {
            let mut contacts = 0;
            for (b, _) in s.bonded_images() {
                let (left, right) = (&s.atoms[b.a].element, &s.atoms[b.b].element);
                assert!(!(left == metal && right == metal), "{metal}–{metal}");
                if (left == metal && right == "O") || (right == metal && left == "O") {
                    contacts += 1;
                }
            }
            assert_eq!(contacts, 36, "{metal}–O");
            s.add_vacuum_slab(2, 14.).unwrap();
            assert!(s.smart_select(&[], SmartSelectKind::Adsorbate).is_err());
        }
    }
}

#[test]
fn uncharged_hydroxide_keeps_oxygen_coordination_on_import_and_auto_bond() {
    // Mg(OH)₂ with hydroxides on opposite faces of the magnesium layer.
    // Both hollow sites touch three periodic copies of the same Mg.
    let mut s = Structure::empty();
    let cell = Lattice::from_parameters(3.145, 3.145, 4.77, 90., 90., 60.).unwrap();
    s.cell = Some(cell);
    s.add_atom("Mg", [0.; 3], None);
    for sign in [-1., 1.] {
        for (element, height) in [("O", 1.05), ("H", 2.02)] {
            let xyz = cell.cartesian([sign / 3., sign / 3., sign * height / 4.77]);
            s.add_atom(element, xyz, None);
        }
    }
    for mut crystal in auto_bond_and_reimport(s) {
        let mut mg_o = 0;
        let mut o_h = 0;
        for (b, _) in crystal.bonded_images() {
            let pair = (
                crystal.atoms[b.a].element.as_str(),
                crystal.atoms[b.b].element.as_str(),
            );
            match pair {
                ("Mg", "O") | ("O", "Mg") => mg_o += 1,
                ("O", "H") | ("H", "O") => o_h += 1,
                _ => panic!("unexpected hydroxide bond {pair:?}"),
            }
        }
        assert_eq!((mg_o, o_h), (6, 2));
        crystal.add_vacuum_slab(2, 14.).unwrap();
        assert!(
            crystal
                .smart_select(&[], SmartSelectKind::Adsorbate)
                .is_err()
        );
    }
}

#[test]
fn two_coordinating_waters_leave_platinum_metallic() {
    let mut s = Structure::empty();
    s.cell = Lattice::from_parameters(2.775, 2.775, 18., 90., 90., 120.);
    s.add_atom("Pt", [0.; 3], None);
    for sign in [-1., 1.] {
        s.add_atom("O", [0., 0., sign * 2.1], None);
        for x in [-0.76, 0.76] {
            s.add_atom("H", [x, 0., sign * 2.68], None);
        }
    }
    s.detect_bonds();
    s.store_periodic_bonds();
    assert_eq!(
        s.bonded_images().filter(|(b, _)| b.connects(0, 0)).count(),
        3
    );
    assert_eq!(s.total_bond_count(), 3 + 2 + 4);
}

#[test]
fn uncharged_li2o_has_no_metal_contacts_after_import_or_auto_bond() {
    // An O layer between two triangular Li layers in an antifluorite (111) slab.
    let mut slab = Structure::empty();
    let cell = Lattice::from_parameters(3.26, 3.26, 16., 90., 90., 60.).unwrap();
    slab.cell = Some(cell);
    slab.add_atom("O", [0., 0., 8.], None);
    for sign in [-1., 1.] {
        slab.add_atom(
            "Li",
            cell.cartesian([sign / 3., sign / 3., (8. + sign * 0.665) / 16.]),
            None,
        );
    }
    for s in auto_bond_and_reimport(slab) {
        assert_eq!(s.total_bond_count(), 6);
        assert!(
            s.bonded_images()
                .all(|(b, _)| s.atoms[b.a].element != s.atoms[b.b].element)
        );
    }
}

#[test]
fn imported_molecules_do_not_raise_the_rutile_surface() {
    use super::super::input::{InputFormat, write_extxyz};
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    use super::{ComputeConfig, InputConfig, generate_files};
    let mut oxide = Structure::preset(Preset::TiO2Rutile);
    oxide.add_vacuum_slab(2, 16.).unwrap();
    oxide.bake_supercell([2, 2, 1]).unwrap();
    let top = oxide
        .atoms
        .iter()
        .map(|a| a.xyz[2])
        .reduce(f64::max)
        .unwrap();
    for kind in [AdsorbateKind::H2o, AdsorbateKind::Nh3, AdsorbateKind::H] {
        let mut slab = oxide.clone();
        let mut placed = slab
            .place_adsorbate_on_slab(AdsorbateSite::Top, kind, 2.1, 0.)
            .unwrap();
        // Molecular hydrogen has no heavy atom to seed selection.
        if kind == AdsorbateKind::H {
            let [x, y, z] = slab.atoms[placed[0]].xyz;
            placed.push(slab.add_atom("H", [x, y, z + 0.74], Some(placed[0])));
        }
        let input = InputConfig {
            format: InputFormat::Vasp,
            ..Default::default()
        };
        let poscar = generate_files(&slab, &input, &ComputeConfig::default())
            .unwrap()
            .remove(0)
            .text;
        for (format, text) in [("xyz", write_extxyz(&slab)), ("poscar", poscar)] {
            let (doc, _) = reshiki::crystal::read(format, &text).unwrap();
            let mut s = Structure::from_document_model(&doc, 0).unwrap();
            s.restore_imported_metal_contacts();
            assert!(s.atoms.iter().all(|a| !a.adsorbate));
            let (anchor, _, _) = s
                .resolve_adsorbate_site(AdsorbateSite::Top, AdsorbateKind::H, 1.8, 0.)
                .unwrap();
            assert!(
                (anchor[2] - top).abs() < 1e-4,
                "{kind} {format}: {anchor:?}, top {top}"
            );
            let (selected, _) = s.smart_select(&[], SmartSelectKind::Adsorbate).unwrap();
            assert_eq!(selected.len(), placed.len());
            assert!(selected.iter().all(|&i| s.atoms[i].xyz[2] > top + 1.));
            let sites = s
                .enumerated_adsorption_sites(1.8, AdsorbateKind::H, 0.)
                .unwrap();
            assert!(!sites.is_empty());
            assert!(
                sites
                    .iter()
                    .flat_map(|site| &site.anchor_atoms)
                    .all(|&i| !selected.contains(&i))
            );
        }
    }
}

#[test]
fn a_tall_cluster_does_not_hide_imported_terrace_molecules() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut oxide = Structure::preset(Preset::TiO2Rutile);
    oxide.add_vacuum_slab(2, 16.).unwrap();
    oxide.bake_supercell([2, 2, 1]).unwrap();
    oxide
        .place_adsorbate_on_slab(AdsorbateSite::Top, AdsorbateKind::H2o, 2.1, 0.)
        .unwrap();
    let mut platinum = Structure::preset(Preset::Pt111Slab);
    platinum.bake_supercell([2, 2, 1]).unwrap();
    platinum.delete_atoms(&[26, 27, 40, 41, 54, 55]);
    for (mut slab, count) in [(oxide, 3), (platinum, 2)] {
        let top = slab
            .atoms
            .iter()
            .filter(|a| !a.adsorbate)
            .map(|a| a.xyz[2])
            .reduce(f64::max)
            .unwrap();
        slab.add_atom("Pt", [0., 0., top + 2.2], None);
        slab.add_atom("Pt", [0., 0., top + 4.7], None);
        let [_, imported] = auto_bond_and_reimport(slab);
        let (selected, _) = imported
            .smart_select(&[], SmartSelectKind::Adsorbate)
            .unwrap();
        assert_eq!(selected.len(), count);
        assert!(selected.iter().all(|&i| imported.atoms[i].element != "Pt"));
        let peak = imported
            .atoms
            .iter()
            .position(|a| a.xyz[2] > top + 4.)
            .unwrap();
        let (layers, _) = imported
            .smart_select(&[peak], SmartSelectKind::LayersBelow)
            .unwrap();
        assert_eq!(layers.len(), imported.atoms.len() - count);
        assert!(selected.iter().all(|i| !layers.contains(i)));
    }
}

#[test]
fn supported_metal_cluster_keeps_its_bonds_without_linking_oxide_cations() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut slab = Structure::preset(Preset::TiO2Rutile);
    slab.add_vacuum_slab(2, 16.).unwrap();
    let z = slab
        .atoms
        .iter()
        .map(|a| a.xyz[2])
        .fold(f64::NEG_INFINITY, f64::max)
        + 2.2;
    let a = slab.add_atom("Pt", [0., 0., z], None);
    let b = slab.add_atom("Pt", [2.775, 0., z], None);
    slab.detect_bonds();
    slab.store_periodic_bonds();
    assert!(slab.bonded_images().any(|(edge, _)| edge.connects(a, b)));
    assert!(slab.bonded_images().all(|(edge, _)| {
        slab.atoms[edge.a].element != "Ti" || slab.atoms[edge.b].element != "Ti"
    }));
    let (anchor, _, _) = slab
        .resolve_adsorbate_site(AdsorbateSite::Top, AdsorbateKind::H, 1.8, 0.)
        .unwrap();
    assert!((anchor[2] - z).abs() < 1e-6);
    let sites = slab
        .enumerated_adsorption_sites(1.8, AdsorbateKind::H, 0.)
        .unwrap();
    for pt in [a, b] {
        assert!(sites.iter().any(|site| site.anchor_atoms == [pt]));
    }
}

#[test]
fn ionic_layer_selection_includes_both_species_and_excludes_placed_atoms() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut slab = Structure::preset(Preset::NaCl);
    slab.add_vacuum_slab(2, 10.).unwrap();
    let added = slab
        .place_adsorbate_on_slab(AdsorbateSite::Top, AdsorbateKind::H2o, 2.1, 0.)
        .unwrap();
    for seed in [0, 4] {
        let (mut layer, _) = slab.smart_select(&[seed], SmartSelectKind::Layer).unwrap();
        layer.sort_unstable();
        assert_eq!(layer, [0, 3, 4, 5]);
    }
    let (mut through_top, _) = slab
        .smart_select(&[6], SmartSelectKind::LayersBelow)
        .unwrap();
    through_top.sort_unstable();
    assert_eq!(through_top, (0..8).collect::<Vec<_>>());
    assert!(slab.smart_select(&added, SmartSelectKind::Layer).is_err());
}

#[test]
fn a_placed_hydrogen_is_not_a_silicon_layer() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut slab = Structure::preset(Preset::Silicon);
    slab.cleave_miller_slab(1, 1, 1, 2, 12.).unwrap();
    let added = slab
        .place_adsorbate_on_slab(AdsorbateSite::Top, AdsorbateKind::H, 1.5, 0.)
        .unwrap();
    assert!(slab.smart_select(&added, SmartSelectKind::Layer).is_err());
    assert_eq!(
        slab.smart_select(&[], SmartSelectKind::Adsorbate)
            .unwrap()
            .0,
        added
    );
}

#[test]
fn auto_bond_excludes_metal_pairs_inside_ionic_slabs() {
    for preset in [Preset::NaCl, Preset::TiO2Rutile] {
        let mut slab = Structure::preset(preset);
        slab.add_vacuum_slab(2, 10.).unwrap();
        slab.detect_bonds();
        slab.store_periodic_bonds();
        assert!(slab.total_bond_count() > 0);
        assert!(
            slab.bonded_images()
                .all(|(bond, _)| slab.atoms[bond.a].element != slab.atoms[bond.b].element)
        );
    }
}

#[test]
fn polar_nacl_monolayer_keeps_only_three_opposite_neighbors_per_site() {
    for charged in [true, false] {
        let mut slab = Structure::preset(Preset::NaCl);
        if !charged {
            // Imported cells need not carry oxidation states.
            for atom in &mut slab.atoms {
                atom.charge = 0;
            }
        }
        slab.cleave_miller_slab(1, 1, 1, 1, 10.).unwrap();
        for copies in [1, 2] {
            if copies == 2 {
                slab.bake_supercell([2, 1, 1]).unwrap();
                slab.detect_bonds();
            }
            slab.store_periodic_bonds();
            assert_eq!(slab.total_bond_count(), 12 * copies);
            let mut degree = vec![0; slab.atoms.len()];
            for (bond, _) in slab.bonded_images() {
                assert_ne!(slab.atoms[bond.a].element, slab.atoms[bond.b].element);
                degree[bond.a] += 1;
                degree[bond.b] += 1;
            }
            assert!(degree.iter().all(|&n| n == 3));
        }
        slab.create_vacancy("Cl").unwrap();
        slab.detect_bonds();
        slab.store_periodic_bonds();
        assert_eq!(slab.total_bond_count(), 21);
    }
}

#[test]
fn polar_oxide_excludes_metal_self_images_without_halides_or_charge_labels() {
    use super::super::structure::{AdsorbateKind, AdsorbateSite};
    let mut slab = Structure::empty();
    let cell = Lattice::from_parameters(3., 3., 12., 90., 90., 60.).unwrap();
    slab.cell = Some(cell);
    slab.add_atom("Mg", [0.; 3], None);
    slab.add_atom("O", cell.cartesian([1. / 3., 1. / 3., 0.1]), None);
    slab.detect_bonds();
    slab.store_periodic_bonds();
    // The oxygen sits over the center of a triangle of magnesium sites.
    assert_eq!(slab.total_bond_count(), 3);
    assert!(slab.bonded_images().all(|(b, _)| b.connects(0, 1)));
    // Both placement paths use the exposed oxygen, not the buried Mg.
    let (_, base, _) = slab
        .resolve_adsorbate_site(AdsorbateSite::Top, AdsorbateKind::H, 1.5, 0.)
        .unwrap();
    assert!((base[2] - 2.7).abs() < 1e-9);
    let sites = slab
        .enumerated_adsorption_sites(1.5, AdsorbateKind::H, 0.)
        .unwrap();
    assert!(!sites.is_empty());
    assert!(sites.iter().all(|s| s.anchor_atoms == [1]));
    assert!(slab.smart_select(&[], SmartSelectKind::Adsorbate).is_err());
}

#[test]
fn rutile_has_six_oxygen_neighbors_without_titanium_image_springs() {
    let mut s = Structure::preset(Preset::TiO2Rutile);
    for copies in [1, 2] {
        if copies == 2 {
            s.bake_supercell([1, 1, 2]).unwrap();
            s.detect_bonds();
        }
        s.store_periodic_bonds();
        assert_eq!(s.total_bond_count(), 12 * copies);
        assert!(
            s.bonded_images()
                .all(|(b, _)| s.atoms[b.a].element != s.atoms[b.b].element)
        );
        assert!(s.atom_coordination_summary(0).unwrap().contains("CN = 6"));
    }
}

#[test]
fn interstitial_only_infers_bonds_incident_to_the_new_site() {
    let mut s = imported_ligand();
    s.remove_bond(2, 3);
    s.set_bond_order(1, 2, 3);
    let direct = s.bonds.clone();
    let images = s.crossings.clone();
    s.insert_interstitial("C").unwrap();
    assert_eq!(s.bonds, direct);
    assert_eq!(s.crossings, images);

    // Existing Na sites remain ionic when a new interstitial site
    // neighbors them. Their Cl contacts are outside the new pair list.
    let mut salt = Structure::preset(Preset::NaCl);
    let inserted = salt.insert_interstitial("Na").unwrap();
    let neighbors: Vec<_> = salt
        .bonded_images()
        .filter(|(b, _)| b.a == inserted || b.b == inserted)
        .collect();
    assert!(!neighbors.is_empty());
    assert!(
        neighbors
            .iter()
            .all(|(b, _)| salt.atoms[b.a].element != salt.atoms[b.b].element)
    );

    // A short cell has several close images of the new site. Inserting
    // into a pristine crystal should agree with full bond detection.
    let mut short = Structure::empty();
    short.cell = Lattice::from_parameters(2., 2., 2., 90., 90., 90.);
    short.add_atom("C", [0.; 3], None);
    short.insert_interstitial("C").unwrap();
    assert!(short.total_bond_count() > 1);
    let mut reference = short.clone();
    reference.detect_bonds();
    reference.store_periodic_bonds();
    assert_eq!(short.bonds, reference.bonds);
    assert_eq!(short.crossings, reference.crossings);
}

#[test]
fn vacuum_expands_the_empty_gap_even_when_the_slab_straddles_the_boundary() {
    for wrapped in [true, false] {
        let mut slab = Structure::empty();
        let cell = Lattice {
            vectors: [[10., 0., 0.], [0., 10., 0.], [4., 0., 20.]],
        };
        slab.cell = Some(cell);
        let (a, b) = if wrapped {
            ([0., 0., 1.], [4., 0., 19.])
        } else {
            ([0., 0., 11.], [0., 0., 9.])
        };
        slab.add_atom("C", a, None);
        slab.add_atom("C", b, None);
        slab.set_bond_order(0, 1, 2);
        slab.add_vacuum_slab(2, 10.).unwrap();
        assert_eq!(slab.cell.unwrap().vectors[2], [4., 0., 30.]);
        assert_eq!(slab.total_bond_count(), 1);
        assert_eq!(slab.bonds[0].order, 2);
        let delta = super::super::structure::sub3(slab.atoms[0].xyz, slab.atoms[1].xyz);
        assert!(delta[0].abs() < 1e-8 && (delta[2] - 2.).abs() < 1e-8);
    }
}

#[test]
fn vacuum_only_severs_bonds_across_the_opened_faces() {
    let mut s = imported_ligand();
    s.set_bond_order(0, 1, 2);
    s.set_bond_order(1, 2, 3);
    s.crossings.as_mut().unwrap().push(ImageBond {
        a: 0,
        b: 3,
        image: [0, 0, 1],
        order: 1,
    });
    s.add_vacuum_slab(2, 10.).unwrap();
    assert_eq!(s.bonds[0].order, 2);
    assert_eq!(
        s.crossings.unwrap(),
        [ImageBond {
            a: 1,
            b: 2,
            image: [1, 0, 0],
            order: 3,
        }]
    );
}

#[test]
fn imported_image_connects_selections_and_group_edits() {
    use SmartSelectKind::{Group, Ligand, Molecule, Ring};
    let mut s = imported_ligand();
    assert_eq!(s.smart_select(&[0], Molecule).unwrap().0, [0, 1, 2, 3]);
    assert_eq!(s.smart_select(&[0, 1], Group).unwrap().0, [1, 2, 3]);
    assert_eq!(s.smart_select(&[0], Ligand).unwrap().0, [1, 2, 3]);

    assert!(s.set_bond_length_with_modes(0, 1, 2.5, CoordMoveMode::Fixed, CoordMoveMode::Group));
    assert!((s.atoms[2].xyz[0] - 1.).abs() < 1e-9);
    assert!((s.atoms[3].xyz[0] - 2.5).abs() < 1e-9);
    s.atoms[3].frozen = true;
    assert!(!s.set_bond_length_with_modes(0, 1, 2., CoordMoveMode::Fixed, CoordMoveMode::Group));

    s.crossings.as_mut().unwrap().push(ImageBond {
        order: 1,
        a: 1,
        b: 3,
        image: [1, 0, 0],
    });
    assert_eq!(s.smart_select(&[1], Ring).unwrap().0, [1, 2, 3]);
}

#[test]
fn duplicate_preserves_each_internal_image_in_reverse_selection_order() {
    let mut s = imported_ligand();
    s.crossings.as_mut().unwrap().extend([
        ImageBond {
            order: 1,
            a: 1,
            b: 2,
            image: [1, 1, 0],
        },
        ImageBond {
            order: 1,
            a: 1,
            b: 1,
            image: [0, 0, 1],
        },
        ImageBond {
            order: 1,
            a: 1,
            b: 3,
            image: [1, 0, 0],
        },
    ]);
    assert_eq!(s.duplicate_atoms(&[2, 1], [0., 2., 0.]), [4, 5]);
    assert_eq!(s.adjacency()[5], [4]);
    assert_eq!(
        s.smart_select(&[4], SmartSelectKind::Molecule).unwrap().0,
        [4, 5]
    );
    let (_, images) = s.drawing_bonds(s.cell, |_, atom| atom.xyz, |i| Some(i as u64 + 1));
    assert_eq!(images.len(), 7);
    for image in [[-1, 0, 0], [-1, -1, 0]] {
        assert!(images.contains(&Crossing {
            order: 1,
            a: 5,
            b: 6,
            image
        }));
    }
    assert!(images.contains(&Crossing {
        order: 1,
        a: 6,
        b: 6,
        image: [0, 0, 1]
    }));
}
