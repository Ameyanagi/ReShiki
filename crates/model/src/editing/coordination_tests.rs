use super::*;
use crate::{
    bonds::BondPreset,
    chemistry::document::{coordination_matches, project_coordination},
    document::AtomStereo,
};

fn sphere(winding: &str, dative: bool) -> Document {
    let mut doc = Document::default();
    let center = doc.add_atom("Pt", Point::default());
    let sites: &[(f32, f32)] = match winding {
        "SP1" => &[(0., -40.), (40., 0.), (0., 40.), (-40., 0.)],
        "TB1" => &[(0., -40.), (40., 0.), (-35., 20.), (-35., -20.), (0., 40.)],
        "OH1" => &[
            (0., -40.),
            (35., -20.),
            (35., 20.),
            (-35., 20.),
            (-35., -20.),
            (0., 40.),
        ],
        _ => unreachable!(),
    };
    let mut neighbors = Vec::new();
    for (&(x, y), element) in sites.iter().zip(["N", "Cl", "F", "Br", "I", "O"]) {
        let id = doc.add_atom(element, Point::new(x, y));
        if dative {
            doc.add_bond(id, center, 5, "solid");
        } else {
            doc.add_bond(center, id, 1, "plain");
        }
        neighbors.push(id);
    }
    doc.atoms[0].stereo = Some(AtomStereo {
        winding: winding.into(),
        neighbors,
    });
    assert_eq!(project_coordination(&mut doc), None);
    assert!(coordination_matches(&doc, center));
    doc
}

#[test]
fn coordination_flips_keep_winding_and_dative_direction() {
    for winding in ["OH1", "TB1"] {
        for dative in [false, true] {
            let before = sphere(winding, dative);
            for flip in [Transform::FlipHorizontal, Transform::FlipVertical] {
                let mut doc = before.clone();
                transform(&mut doc, &before.all_ids(), flip);
                assert_eq!(doc.atoms[0].stereo, before.atoms[0].stereo);
                assert!(coordination_matches(&doc, 1), "{winding}, {flip:?}");
                for (was, now) in before.bonds.iter().zip(&doc.bonds) {
                    assert_eq!((was.a, was.b), (now.a, now.b));
                    if was.projection {
                        assert_ne!(was.base_display(), now.base_display());
                        assert_eq!(now.narrowed_at_acceptor(), dative);
                    }
                }
            }
        }
    }
}

#[test]
fn coordination_survives_substituent_edits_but_not_lost_donors() {
    let mut doc = sphere("OH1", true);
    let methyl = doc.add_atom("C", Point::new(0., -80.));
    doc.add_bond(2, methyl, 1, "plain");
    assert!(coordination_matches(&doc, 1));
    transform_about(&mut doc, &[methyl], Point::default(), 1., 30.);
    assert!(coordination_matches(&doc, 1));
    doc.delete_bonds(&[(2, methyl)]);
    assert!(coordination_matches(&doc, 1));
    let mut cut = doc.clone();
    cut.delete_bonds(&[(1, 2)]);
    doc.delete(&[2]);
    for part in [doc, cut] {
        assert!(part.atoms[0].stereo.is_none());
        assert!(
            part.bonds
                .iter()
                .all(|b| !b.projection && b.display == "solid")
        );
        part.validate().unwrap();
    }
}

#[test]
fn partial_moves_clear_incompatible_coordination_only() {
    let mut doc = sphere("SP1", false);
    doc.translate(&[3], 4., 0.);
    assert!(coordination_matches(&doc, 1));
    doc.translate_units(&[(vec![3], -44., 40.), (vec![4], 40., -40.)]);
    assert!(doc.atoms[0].stereo.is_none());

    let mut doc = sphere("OH1", true);
    doc.translate(&[3], -70., 0.);
    assert!(doc.atoms[0].stereo.is_none());
    assert!(doc.bonds.iter().all(|b| !b.projection));
}

#[test]
fn coordination_tilt_preserves_the_configuration_and_reprojects_depth() {
    let mut doc = sphere("OH1", false);
    let ids = doc.all_ids();
    let stereo = doc.atoms[0].stereo.clone();
    crate::projection::depth_bonds(&mut doc, &ids);
    for degrees in [30., 150.] {
        crate::projection::tilt(&mut doc, &ids, degrees, true);
        assert_eq!(doc.atoms[0].stereo, stereo);
        assert!(coordination_matches(&doc, 1));
        assert_eq!(doc.bonds.iter().filter(|b| b.projection).count(), 4);
    }
    crate::projection::tilt(&mut doc, &[2, 7], 90., true);
    assert!(doc.atoms[0].stereo.is_none());
    assert!(doc.bonds.iter().all(|b| !b.projection));
}

#[test]
fn coordination_restyle_keeps_the_requested_ink_without_stale_stereo() {
    for dative in [false, true] {
        let mut doc = sphere("OH1", dative);
        let mut batch = doc.clone();
        let i = doc
            .bonds
            .iter()
            .position(|b| b.base_display() == "wedge")
            .unwrap();
        let ligand = if dative {
            doc.bonds[i].a
        } else {
            doc.bonds[i].b
        };
        BondPreset::Wedge.place(&mut doc, 1, ligand);
        assert!(coordination_matches(&doc, 1));
        BondPreset::HashedWedge.place(&mut doc, 1, ligand);
        assert_eq!(doc.bonds[i].base_display(), "hash");
        assert!(doc.bonds[i].projection);
        assert!(doc.atoms[0].stereo.is_none());

        let before = batch.clone();
        batch.bonds[i].reverse_drawn();
        let _ = crate::transaction::reconcile(&mut batch, before).unwrap();
        assert!(batch.atoms[0].stereo.is_none());
    }
}

#[test]
fn in_plane_contacts_reject_projected_ink_from_either_end() {
    for winding in ["SP1", "TB1", "OH1"] {
        for dative in [true, false] {
            let mut before = sphere(winding, dative);
            // Imported 3D singles can carry projection even on a plain line.
            before.bonds[0].projection = !dative;
            assert!(coordination_matches(&before, 1));
            for preset in [
                BondPreset::Wedge,
                BondPreset::HashedWedge,
                BondPreset::HollowWedge,
                BondPreset::Bold,
                BondPreset::Hashed,
            ] {
                for (a, b) in [(2, 1), (1, 2)] {
                    let mut doc = before.clone();
                    preset.place(&mut doc, a, b);
                    assert!(doc.atoms[0].stereo.is_none(), "{winding} {preset} {a}");
                    assert_eq!(doc.bonds[0].base_display(), preset.parts().1);
                    assert!(doc.bonds[0].projection);
                    if dative {
                        assert_eq!((doc.bonds[0].a, doc.bonds[0].b), (2, 1));
                    }
                    doc.validate().unwrap();
                }
            }
        }
        let mut doc = sphere(winding, true);
        for preset in [
            BondPreset::Dative,
            BondPreset::Dashed,
            BondPreset::SolidDative,
        ] {
            preset.place(&mut doc, 2, 1);
            assert!(coordination_matches(&doc, 1), "{winding} {preset}");
        }
    }
}

#[test]
fn in_plane_contact_can_carry_a_ligands_tetrahedral_wedge() {
    let mut doc = sphere("SP1", false);
    doc.atoms[1].element = "C".into();
    let mut neighbors = vec![1];
    for (element, x, y) in [("F", -40., -40.), ("Cl", 0., -80.), ("Br", 40., -40.)] {
        let id = doc.add_atom(element, Point::new(x, y));
        doc.add_bond(2, id, 1, "plain");
        neighbors.push(id);
    }
    doc.atoms[1].stereo = Some(AtomStereo {
        winding: "cw".into(),
        neighbors,
    });
    let before = doc.clone();
    BondPreset::Wedge.apply_from(&mut doc.bonds[0], 2);
    let _ = crate::transaction::reconcile(&mut doc, before).unwrap();
    assert!(coordination_matches(&doc, 1));
    assert_eq!(doc.atoms[1].stereo.as_ref().unwrap().winding, "cw");
    assert!(doc.bonds[0].specifies_stereo());
}

#[test]
fn ligand_merge_checks_the_actual_move_before_remapping_ids() {
    use crate::joining::{merge_atom_pair, merge_atom_pair_at};

    let mut doc = sphere("OH1", false);
    doc.atoms[0].element = "Co".into();
    let remote = doc.add_atom("Cl", Point::new(-105., 60.));
    let site = doc.atom(3).unwrap().position;
    for (a, b) in [(remote, 3), (3, remote)] {
        let (crossed, _) = merge_atom_pair(&doc, a, b).unwrap();
        assert!(crossed.atoms[0].stereo.is_none());
        assert!(
            crossed
                .bonds
                .iter()
                .all(|e| !e.projection && e.display == "plain")
        );
        let (kept, _) = merge_atom_pair_at(&doc, a, b, site).unwrap();
        assert!(coordination_matches(&kept, 1));
        assert_eq!(kept.atoms[0].stereo.as_ref().unwrap().neighbors[1], a);
    }
    // Moving the sites together must not bypass the duplicate donor guard.
    doc.atoms[3].element = "Cl".into();
    assert!(
        merge_atom_pair(&doc, 3, 4)
            .unwrap_err()
            .contains("distinct stereocenter neighbors")
    );
}

#[test]
fn nonuniform_scaling_removes_and_restores_depth_without_losing_the_assignment() {
    for (dative, contracted) in [(false, false), (true, false), (true, true)] {
        let mut doc = sphere("OH1", dative);
        let mut ids = doc.all_ids();
        if contracted {
            // The visible anchor is N, while the metal is inside the abbreviation.
            let carbon = doc.add_atom("C", Point::new(0., -80.));
            doc.add_bond(2, carbon, 1, "plain");
            doc.contract(&ids, "ML6", "").unwrap();
            assert_eq!(doc.abbreviations[0].anchor, 2);
            ids = vec![2, carbon];
        }
        let stereo = doc.atoms[0].stereo.clone();
        scale_axes_about(&mut doc, &ids, Point::default(), 5., 0.2);
        assert_eq!(doc.atoms[0].stereo, stereo);
        assert!(doc.bonds.iter().all(|b| !b.projection));
        assert!(!coordination_matches(&doc, 1));
        scale_axes_about(&mut doc, &ids, Point::default(), 0.2, 5.);
        assert_eq!(doc.atoms[0].stereo, stereo);
        assert!(coordination_matches(&doc, 1));
        assert_eq!(doc.bonds.iter().filter(|b| b.projection).count(), 4);
    }
}
