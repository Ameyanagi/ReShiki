//! Estimate the Tolman cone angle of the current phosphine conformer.
//! Use unscaled Bondi radii without minimizing torsions.
//! See Tolman, Chem. Rev. 1977, 77, 313–348, eq 2.
use super::{
    Contributors, Structure,
    analyze::{bondi_vdw_radius, norm3, orthonormal_basis},
    structure::{add3, cross3, dot3, is_metal_element, len3, scale3, sub3},
};
use std::{f64::consts::TAU, sync::Arc};

pub(super) const STANDARD_DISTANCE: f64 = 2.28;
pub(super) type Outcome = Option<Result<Arc<Cone>, Problem>>;

#[derive(Clone, Debug)]
pub(super) struct Problem {
    pub message: &'static str,
    pub observed_distance: Option<f64>,
}

impl From<&'static str> for Problem {
    fn from(message: &'static str) -> Self {
        Self {
            message,
            observed_distance: None,
        }
    }
}
type Point3 = [f64; 3];
pub(super) const RIM_STEPS: usize = 96;

#[derive(Debug, Clone, Copy)]
pub(super) struct Contact {
    pub atom: usize,
    pub center: Point3,
    pub radius: f64,
    pub tangent: Point3,
    pub half_degrees: f64,
}

#[derive(Debug)]
pub(super) struct Cone {
    pub donor: usize,
    pub metal: Option<usize>,
    pub observed_distance: Option<f64>,
    pub contacts: [Contact; 3],
    pub hydrogens: usize,
    pub apex: Point3,
    pub axis: Point3,
    pub side: Point3,
    pub rim: [Point3; RIM_STEPS],
}

impl Cone {
    pub fn degrees(&self) -> f64 {
        self.contacts
            .iter()
            .map(|contact| contact.half_degrees)
            .sum::<f64>()
            * (2.0 / 3.0)
    }
}

/// The buried-volume filter chooses the donor, never a subset of an arm.
/// Selection can disambiguate several eligible P sites or provide an
/// explicit M–P direction for imports without a coordination bond.
pub(super) fn for_selection(
    structure: &Structure,
    selected: Option<(usize, Option<usize>)>,
    contributors: Option<&Contributors>,
    observed: bool,
) -> Outcome {
    let eligible = |i: usize| contributors.is_none_or(|set| set.includes(i));
    let mut sites = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| (a.element == "P").then_some(i));
    let first = sites.next()?;
    let (donor, metal) = if let Some(pair) = selected.filter(|&(p, _)| eligible(p)) {
        pair
    } else {
        let mut candidates = std::iter::once(first).chain(sites).filter(|&i| eligible(i));
        let Some(p) = candidates.next() else {
            return Some(Err(
                "No phosphorus in the included atoms. Pick a phosphine or reset the filter.".into(),
            ));
        };
        if candidates.next().is_some() {
            return Some(Err(
                "Select one phosphorus or use Pick ligand to isolate a phosphine.".into(),
            ));
        }
        (p, None)
    };
    Some(calculate(structure, donor, metal, observed).map(Arc::new))
}

fn calculate(
    structure: &Structure,
    donor: usize,
    selected_metal: Option<usize>,
    observed: bool,
) -> Result<Cone, Problem> {
    let s = structure.with_displayed_bonds();
    let graph = s.adjacency();
    let is_metal = |i: usize| s.atoms.get(i).is_some_and(|a| is_metal_element(&a.element));
    let (metals, roots): (Vec<_>, Vec<_>) = graph
        .get(donor)
        .into_iter()
        .flatten()
        .copied()
        .partition(|&i| is_metal(i));
    let metal = match metals.as_slice() {
        [] => selected_metal,
        &[m] => Some(m),
        _ => return Err("Choose a phosphorus bonded to just one metal.".into()),
    };
    let Ok(arms): Result<[usize; 3], _> = roots.try_into() else {
        return Err(
            "Choose a phosphorus with three substituents. Add any missing P–H bonds.".into(),
        );
    };
    if s.bonded_images().any(|(b, _)| {
        b.order > 1
            && ((b.a == donor && arms.contains(&b.b)) || (b.b == donor && arms.contains(&b.a)))
    }) {
        return Err("Choose a phosphorus with three single bonds to its substituents.".into());
    }

    let positions = s.complex_positions(donor)?;
    let xyz = |i: usize| {
        positions
            .get(i)
            .copied()
            .flatten()
            .ok_or("Choose atoms on the same ligand.")
    };
    let p = xyz(donor)?;
    let [a, b, c] = arms;
    let bonds = [xyz(a)?, xyz(b)?, xyz(c)?].map(|point| sub3(point, p));
    let direction = if let Some(m) = metal {
        if metals.is_empty()
            && let Some(cell) = s.cell
        {
            // An unbonded pair has no stored offset. Match the distance
            // inspector's nearest image only for this manual axis.
            let atom = s.atoms.get(m).ok_or("Select the metal and phosphorus.")?;
            cell.minimum_image(atom.xyz, p)
        } else {
            sub3(p, xyz(m)?)
        }
    } else {
        // Infer the direction opposite the lone pair from the three unit
        // bonds, rejecting flat donors with no unique axis.
        let bonds = bonds.map(norm3);
        if dot3(cross3(bonds[0], bonds[1]), bonds[2]).abs() < 1e-6 {
            return Err(
                "A planar phosphorus needs an axis. Select the metal and phosphorus together."
                    .into(),
            );
        }
        bonds.into_iter().fold([0.; 3], add3)
    };
    if len3(direction) < 1e-8 {
        return Err("The metal and phosphorus need distinct positions.".into());
    }
    let observed_distance = metal.map(|_| len3(direction));
    let axis = norm3(direction);
    let distance = if observed {
        observed_distance.unwrap_or(STANDARD_DISTANCE)
    } else {
        STANDARD_DISTANCE
    };
    let apex = sub3(p, scale3(axis, distance));

    // A ring within a single substituent is fine. Two arms joined away
    // from phosphorus do not define independent Tolman half-angles.
    let mut owner = vec![None; s.atoms.len()];
    let mut contacts: [Option<Contact>; 3] = [None; 3];
    let mut hydrogens = 0;
    let mut extent = distance;
    let mut height = distance;
    for (arm, (root, limiting)) in arms.into_iter().zip(&mut contacts).enumerate() {
        let mut remaining = vec![root];
        while let Some(i) = remaining.pop() {
            let Some(assigned) = owner.get_mut(i) else {
                continue;
            };
            if i == donor || *assigned == Some(arm) {
                continue;
            }
            if assigned.is_some() {
                return Err(
                    "The substituents reconnect. Choose a phosphorus with three separate arms."
                        .into(),
                );
            }
            if is_metal(i) {
                return Err(
                    "A second metal contact lies on a substituent. Choose a monodentate ligand."
                        .into(),
                );
            }
            *assigned = Some(arm);
            if let Some(neighbors) = graph.get(i) {
                remaining.extend_from_slice(neighbors);
            }
            let center = xyz(i)?;
            let v = sub3(center, apex);
            let d = len3(v);
            let atom = s.atoms.get(i).ok_or("Choose a complete ligand.")?;
            hydrogens += usize::from(atom.element == "H");
            let radius = bondi_vdw_radius(&atom.element);
            if d <= radius {
                return Err(Problem {
                    message: "The cone apex lies inside a substituent. Check the geometry and M–P distance.",
                    observed_distance,
                });
            }
            let axial = dot3(axis, v);
            let polar = len3(cross3(axis, v)).atan2(axial);
            let angle = polar + (radius / d).asin();
            if angle > std::f64::consts::PI {
                return Err(Problem {
                    message: "A substituent wraps around the cone axis. Inspect its solid angle instead.",
                    observed_distance,
                });
            }
            if limiting.is_none_or(|contact| angle.to_degrees() > contact.half_degrees) {
                let radial = sub3(v, scale3(axis, axial));
                let u = if len3(radial) > 1e-8 {
                    norm3(radial)
                } else {
                    orthonormal_basis(axis).0
                };
                let (sin, cos) = angle.sin_cos();
                let ray = add3(scale3(axis, cos), scale3(u, sin));
                *limiting = Some(Contact {
                    atom: i,
                    center,
                    radius,
                    tangent: add3(apex, scale3(ray, (d * d - radius * radius).sqrt())),
                    half_degrees: angle.to_degrees(),
                });
            }
            extent = extent.max(d);
            height = height.max(axial);
        }
    }

    let [Some(a), Some(b), Some(c)] = contacts else {
        return Err("Choose a phosphorus with three complete substituents.".into());
    };
    let contacts = [a, b, c];
    // Put the first limiting contact in the plane of the side view. Its
    // radius and tangent then meet at a visible right angle.
    let ray = sub3(a.tangent, apex);
    let radial = sub3(ray, scale3(axis, dot3(axis, ray)));
    let u = if len3(radial) > 1e-8 {
        norm3(radial)
    } else {
        orthonormal_basis(axis).0
    };
    let v = cross3(axis, u);
    let alpha = (contacts.iter().map(|c| c.half_degrees).sum::<f64>() / 3.).to_radians();
    let (sin, cos) = alpha.sin_cos();
    // Extend the guide past the displayed atoms. Bound its length for
    // nearly flat or reflex cones so Fit still shows the molecule.
    let slant = (extent + 0.35).max((height + 0.6) / cos.max(0.5));
    let rim = std::array::from_fn(|i| {
        let (s, c) = (TAU * i as f64 / RIM_STEPS as f64).sin_cos();
        let radial = add3(scale3(u, c), scale3(v, s));
        let ray = add3(scale3(axis, cos), scale3(radial, sin));
        add3(apex, scale3(ray, slant))
    });
    Ok(Cone {
        donor,
        metal,
        observed_distance,
        contacts,
        hydrogens,
        apex,
        axis,
        side: v,
        rim,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{
        Action, BuriedPick, FragmentKind, InspectorPage, Studio, ViewportEvent,
        handle_studio_local_action as act,
        structure::{ImageBond, Lattice},
        view,
    };

    fn complex() -> Structure {
        let mut s = Structure::empty();
        let m = s.add_atom("Ru", [0.; 3], None);
        s.attach_fragment_with_site(Some(m), [0., 0., 1.], FragmentKind::PMe3, None);
        s
    }

    #[test]
    fn tolman_standard_and_observed_match_the_template_tangents() {
        let mut s = complex();
        s.attach_fragment_with_site(Some(0), [1., 0., 0.], FragmentKind::Carbonyl, None);
        // The template uses the fragment placement distance. It need not
        // coincide with the standard or the sum of the two covalent radii.
        let measured = FragmentKind::PMe3.attachment_offset("Ru");
        for (observed, distance) in [(false, 2.28_f64), (true, measured)] {
            let cone = for_selection(&s, None, None, observed).unwrap().unwrap();
            assert_eq!((cone.metal, cone.donor), (Some(0), 1));
            assert_eq!(cone.hydrogens, 9);
            assert!((cone.observed_distance.unwrap() - measured).abs() < 1e-6);
            // Two side H atoms per methyl tie for the widest tangent.
            // Their axial and radial offsets follow from a tetrahedral
            // 1.09 Å C–H bond staggered about the P–C direction.
            let z = distance + 0.52155760939;
            let rho = 2.20404464876_f64.hypot(0.88998127321);
            let expected = 2. * (rho.atan2(z) + (1.20 / z.hypot(rho)).asin()).to_degrees();
            assert!(
                (cone.degrees() - expected).abs() < 1e-6,
                "{} vs {expected}",
                cone.degrees()
            );
            let v = sub3(s.atoms[cone.donor].xyz, cone.apex);
            assert!((len3(v) - distance).abs() < 1e-8);
            for contact in cone.contacts {
                assert_eq!(s.atoms[contact.atom].element, "H");
                let normal = sub3(contact.tangent, contact.center);
                let ray = sub3(contact.tangent, cone.apex);
                assert!((len3(normal) - contact.radius).abs() < 1e-8);
                assert!(dot3(normal, ray).abs() < 1e-8);
            }
            assert!(dot3(sub3(cone.contacts[0].tangent, cone.apex), cone.side).abs() < 1e-8);
            let height = dot3(sub3(cone.rim[0], cone.apex), cone.axis);
            for atom in &s.atoms[1..14] {
                assert!(height > dot3(sub3(atom.xyz, cone.apex), cone.axis));
            }
            for rim in &cone.rim {
                let ray = norm3(sub3(*rim, cone.apex));
                let angle = dot3(ray, cone.axis).acos().to_degrees();
                assert!((2. * angle - expected).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn tolman_averages_three_separate_half_angles_including_reflex_cones() {
        let mut s = Structure::empty();
        s.add_atom("Pt", [0.; 3], None);
        let p = s.add_atom("P", [0., 0., 2.28], Some(0));
        let mut roots = vec![];
        for (i, half) in [59.0_f64, 72.5, 72.5].into_iter().enumerate() {
            let (sin, cos) = (half.to_radians() - (1.70_f64 / 4.).asin()).sin_cos();
            let (y, x) = (TAU * i as f64 / 3.).sin_cos();
            roots.push(s.add_atom("C", [4. * sin * x, 4. * sin * y, 4. * cos], Some(p)));
        }
        let cone = calculate(&s, p, None, false).unwrap();
        assert!((cone.degrees() - 136.).abs() < 1e-7);
        let h = s.add_atom("H", [2.4, 0., 0.], Some(roots[0]));
        let with_h = calculate(&s, p, None, false).unwrap();
        assert_eq!(with_h.contacts[0].atom, h);
        assert_eq!(with_h.hydrogens, 1);
        assert!((with_h.contacts[0].half_degrees - 120.).abs() < 1e-7);
        for i in roots {
            s.atoms[i].xyz[2] = -0.5;
        }
        let reflex = calculate(&s, p, None, false).unwrap();
        assert!(reflex.degrees() > 180.);
        assert!(reflex.rim.into_iter().all(|r| r[2] < 0.));
        s.atoms[h].xyz = [0.2, 0., 0.1];
        assert!(
            calculate(&s, p, None, false)
                .unwrap_err()
                .message
                .contains("apex")
        );
    }

    #[test]
    fn tolman_distinguishes_free_phosphines_manual_axes_and_reconnected_arms() {
        let mut s = complex();
        let reference = calculate(&s, 1, None, false).unwrap();
        s.bonds.retain(|b| b.a != 0 && b.b != 0);
        let free = for_selection(&s, None, None, true).unwrap().unwrap();
        assert_eq!(free.metal, None);
        assert!((free.degrees() - reference.degrees()).abs() < 1e-6);
        let bound = for_selection(&s, Some((1, Some(0))), None, true)
            .unwrap()
            .unwrap();
        assert!(bound.degrees() > free.degrees());
        // Connect two methyl carbons, irrespective of their limiting atoms.
        s.set_bond_order(2, 6, 1);
        assert!(
            calculate(&s, 1, None, false)
                .unwrap_err()
                .message
                .contains("reconnect")
        );
        let mut planar = Structure::empty();
        planar.add_atom("P", [0.; 3], None);
        for v in [[2., 0., 0.], [-1., 1.7, 0.], [-1., -1.7, 0.]] {
            planar.add_atom("C", v, Some(0));
        }
        assert!(
            calculate(&planar, 0, None, false)
                .unwrap_err()
                .message
                .contains("planar")
        );
    }

    #[test]
    fn tolman_follows_periodic_bonds_without_changing_the_document() {
        let mut s = complex();
        let reference = calculate(&s, 1, None, false).unwrap();
        s.cell = Lattice::from_parameters(20., 20., 20., 90., 90., 90.);
        s.atoms[0].xyz[2] += 20.;
        s.bonds.retain(|b| b.a != 0 && b.b != 0);
        s.crossings = Some(Vec::new());
        let manual = calculate(&s, 1, Some(0), false).unwrap();
        assert!(len3(sub3(manual.apex, reference.apex)) < 1e-6);
        assert!(
            (manual.observed_distance.unwrap() - reference.observed_distance.unwrap()).abs() < 1e-6
        );
        s.crossings = Some(vec![ImageBond {
            a: 0,
            b: 1,
            image: [0, 0, 1],
            order: 1,
        }]);
        let across = calculate(&s, 1, None, false).unwrap();
        assert!((reference.degrees() - across.degrees()).abs() < 1e-6);
        assert!(len3(sub3(across.apex, reference.apex)) < 1e-6);
        assert_eq!(s.atoms[0].xyz[2], 20.);
        s.crossings.as_mut().unwrap().push(ImageBond {
            a: 0,
            b: 1,
            image: [0, 0, 0],
            order: 1,
        });
        assert!(
            calculate(&s, 1, None, false)
                .unwrap_err()
                .message
                .contains("periodic")
        );
    }

    #[test]
    fn tolman_uses_smart_picks_to_resolve_two_donors_and_preserves_the_view_state() {
        let mut m = complex();
        let second = m.atoms.len();
        m.attach_fragment_with_site(Some(0), [0., 0., -1.], FragmentKind::PMe3, None);
        let mut s = Studio::new(None, m.clone(), None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        let start = (s.state_id, s.geometry_state_id, s.undo_stack.len());
        assert!(s.tolman_cone().unwrap().is_err());
        s.selection = vec![0, second];
        assert_eq!(s.tolman_cone().unwrap().unwrap().donor, second);
        act(&mut s, Action::PickBuried(Some(BuriedPick::Ligand)));
        act(&mut s, Action::SelectAtomFromList(2));
        act(&mut s, Action::PickBuried(None));
        let first = s.tolman_cone().unwrap().unwrap();
        assert_eq!(first.donor, 1);
        act(&mut s, Action::AlignTolmanCone);
        let overlay =
            |s: &Studio| view::viewport(s, Default::default(), Default::default()).tolman_cone;
        assert!(Arc::ptr_eq(&first, &overlay(&s).unwrap()));
        assert!(s.camera.is_ortho());
        assert!((s.camera.rotate_vec(first.axis)[1] - 1.).abs() < 1e-6);
        act(&mut s, Action::ToggleBuriedIncludeH);
        act(&mut s, Action::SetBuriedRadius(5.));
        act(
            &mut s,
            Action::Viewport(ViewportEvent::Orbit(6., 13., false)),
        );
        act(&mut s, Action::Viewport(ViewportEvent::EndOrbit));
        assert!(Arc::ptr_eq(&first, &overlay(&s).unwrap()));
        act(&mut s, Action::ExcludeBuriedPicks(true));
        assert_eq!(overlay(&s).unwrap().donor, second);
        act(&mut s, Action::SetTolmanObserved(true));
        let second_cone = overlay(&s).unwrap();
        assert!(second_cone.degrees() > first.degrees());
        assert!(len3(sub3(second_cone.apex, m.atoms[0].xyz)) < 1e-7);
        act(&mut s, Action::ToggleTolmanCone);
        assert!(overlay(&s).is_none());
        assert_eq!(s.structure, m);
        assert_eq!(start, (s.state_id, s.geometry_state_id, s.undo_stack.len()));
    }
}
