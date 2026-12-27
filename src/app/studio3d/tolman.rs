//! Estimate a phosphine’s Tolman angle at its current geometry or after a torsion search.
//! Both modes measure tangent angles with unscaled Bondi-based radii.
//! See Tolman, Chem. Rev. 1977, 77, 313–348, eq 2.
mod minimum;
pub(super) use minimum::CLEARANCE;

use super::{
    Contributors, Structure,
    analyze::{bondi_vdw_radius, norm3, orthonormal_basis},
    structure::{add3, cross3, dot3, is_metal_element, len3, scale3, sub3},
};
use std::{f64::consts::TAU, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Current,
    Minimum,
}

// Hold even an automatic choice while inspecting a pose. A measurement
// ending at another phosphorus must not change which molecule is on screen.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub geometry: u64,
    pub selected: Option<(usize, Option<usize>)>,
    pub contributors: Option<Contributors>,
}

#[derive(Debug)]
pub(super) struct Minimum {
    pub current_degrees: f64,
    pub torsions: usize,
    pub pose: Option<Arc<Structure>>,
}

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
// A drawing stores coordinates as f32. Treat angular differences of this
// scale (under 0.000007°) as ties only when choosing a representative.
const ANGULAR_TIE: f64 = f32::EPSILON as f64;
pub(super) const RIM_STEPS: usize = 96;

#[derive(Debug, Clone, Copy)]
struct Site {
    id: usize,
    center: Point3,
    input: Point3,
    radius: f64,
}

#[derive(Clone, Copy)]
struct Axis {
    apex: Point3,
    direction: Point3,
}

impl Axis {
    fn half_angle(self, site: Site) -> Result<f64, &'static str> {
        let v = sub3(site.center, self.apex);
        let d = len3(v);
        if d <= site.radius {
            return Err(
                "The cone apex lies inside a substituent. Check the geometry and M–P distance.",
            );
        }
        let polar = len3(cross3(self.direction, v)).atan2(dot3(self.direction, v));
        let angle = polar + (site.radius / d).asin();
        if angle > std::f64::consts::PI {
            return Err(
                "A substituent wraps around the cone axis. Inspect its solid angle instead.",
            );
        }
        Ok(angle)
    }

    // Use the exact maximum for scoring and for the stationary-atom bound.
    fn widest(self, arm: &[Site]) -> Result<(Site, f64), &'static str> {
        let mut best = None;
        for &site in arm {
            let angle = self.half_angle(site)?;
            if best.is_none_or(|(_, previous)| angle > previous) {
                best = Some((site, angle));
            }
        }
        best.ok_or("Choose a phosphorus with three complete substituents.")
    }

    fn contact(self, arm: &[Site]) -> Result<Contact, &'static str> {
        let (mut site, maximum) = self.widest(arm)?;
        let mut angle = maximum;
        // Symmetric methyls have two limiting H. Prefer the higher atom
        // number on a tie, regardless of bond list order. Construct the
        // marker from that atom's own tangent, keeping the measured maximum.
        for &other in arm {
            if other.id > site.id {
                let candidate = self.half_angle(other)?;
                if maximum - candidate <= ANGULAR_TIE {
                    site = other;
                    angle = candidate;
                }
            }
        }
        let v = sub3(site.center, self.apex);
        let radial = sub3(v, scale3(self.direction, dot3(self.direction, v)));
        let u = if len3(radial) > 1e-8 {
            norm3(radial)
        } else {
            orthonormal_basis(self.direction).0
        };
        let (sin, cos) = angle.sin_cos();
        let ray = add3(scale3(self.direction, cos), scale3(u, sin));
        let distance = (dot3(v, v) - site.radius * site.radius).sqrt();
        Ok(Contact {
            atom: site.id,
            center: site.center,
            radius: site.radius,
            tangent: add3(self.apex, scale3(ray, distance)),
            half_degrees: maximum.to_degrees(),
        })
    }
}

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
    pub minimum: Option<Minimum>,
    pub hydrogens: usize,
    pub apex: Point3,
    pub axis: Point3,
    pub side: Point3,
    pub rim: [Point3; RIM_STEPS],
}

fn degrees(contacts: &[Contact; 3]) -> f64 {
    contacts.iter().map(|c| c.half_degrees).sum::<f64>() * (2.0 / 3.0)
}

impl Cone {
    pub fn degrees(&self) -> f64 {
        degrees(&self.contacts)
    }

    pub fn pose(&self) -> Option<&Arc<Structure>> {
        self.minimum.as_ref()?.pose.as_ref()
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
    mode: Mode,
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
    Some(calculate(structure, donor, metal, observed, mode).map(Arc::new))
}

fn calculate(
    structure: &Structure,
    donor: usize,
    selected_metal: Option<usize>,
    observed: bool,
    mode: Mode,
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
    let mut groups: [Vec<Site>; 3] = Default::default();
    let mut hydrogens = 0;
    for (arm, (root, sites)) in arms.into_iter().zip(&mut groups).enumerate() {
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
            let atom = s.atoms.get(i).ok_or("Choose a complete ligand.")?;
            hydrogens += usize::from(atom.element == "H");
            sites.push(Site {
                id: i,
                center,
                input: center,
                radius: bondi_vdw_radius(&atom.element),
            });
        }
    }

    let frame = Axis {
        apex,
        direction: axis,
    };
    let problem = |message| Problem {
        message,
        observed_distance,
    };
    let measure = |groups: &[Vec<Site>; 3]| {
        let [a, b, c] = groups;
        Ok::<_, Problem>([
            frame.contact(a).map_err(problem)?,
            frame.contact(b).map_err(problem)?,
            frame.contact(c).map_err(problem)?,
        ])
    };
    let mut contacts = measure(&groups)?;
    let minimum = if mode == Mode::Minimum {
        let current_degrees = degrees(&contacts);
        let phosphorus = Site {
            id: donor,
            center: p,
            input: p,
            radius: bondi_vdw_radius("P"),
        };
        let torsions =
            minimum::search(&s, &graph, phosphorus, frame, &mut groups).map_err(problem)?;
        contacts = measure(&groups)?;
        let pose = (degrees(&contacts) < current_degrees - 1e-8).then(|| {
            // Draw the finite complex in the same image as the measured P.
            // The working structure, atom order and cell are never edited.
            let mut pose = s.as_ref().clone();
            let mut coords: Vec<_> = positions
                .iter()
                .zip(&pose.atoms)
                .map(|(position, atom)| position.unwrap_or(atom.xyz))
                .collect();
            for site in groups.iter().flatten() {
                if let Some(coord) = coords.get_mut(site.id) {
                    *coord = site.center;
                }
            }
            pose.apply_frame(&coords, None);
            Arc::new(pose)
        });
        Some(Minimum {
            current_degrees,
            torsions,
            pose,
        })
    } else {
        None
    };

    let mut extent = distance;
    let mut height = distance;
    for site in groups.iter().flatten() {
        let v = sub3(site.center, apex);
        extent = extent.max(len3(v));
        height = height.max(dot3(axis, v));
    }
    let [a, _, _] = contacts;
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
        minimum,
        hydrogens,
        apex,
        axis,
        side: v,
        rim,
    })
}

#[cfg(test)]
pub(super) mod tests {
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

    pub(in crate::app::studio3d) fn twisted_methyls(degrees: f64) -> Structure {
        let mut s = complex();
        let p = s.atoms[1].xyz;
        for arm in s.atoms[2..].as_chunks_mut::<4>().0 {
            let c = arm[0].xyz;
            let axis = norm3(sub3(c, p));
            for h in &mut arm[1..] {
                assert_eq!(h.element, "H");
                h.xyz = add3(
                    c,
                    super::super::structure::rotate_around_axis(
                        sub3(h.xyz, c),
                        axis,
                        degrees.to_radians(),
                    ),
                );
            }
        }
        s
    }

    #[test]
    fn tied_contact_is_stable_without_rounding_the_half_angle_or_the_tangent() {
        let axis = Axis {
            apex: [0.; 3],
            direction: [0., 0., 1.],
        };
        let atom = |id, polar: f64| {
            let center = [3. * polar.sin(), 0., 3. * polar.cos()];
            Site {
                id,
                center,
                input: center,
                radius: 1.2,
            }
        };
        let widest = atom(1, 0.7);
        for (delta, expected) in [(0.5 * ANGULAR_TIE, 2), (2. * ANGULAR_TIE, 1)] {
            let next = atom(2, 0.7 - delta);
            for arm in [[widest, next], [next, widest]] {
                let contact = axis.contact(&arm).unwrap();
                assert_eq!(contact.atom, expected);
                assert_eq!(
                    contact.half_degrees,
                    axis.half_angle(widest).unwrap().to_degrees()
                );
                let normal = sub3(contact.tangent, contact.center);
                assert!(dot3(normal, contact.tangent).abs() < 1e-10);
                assert!((len3(normal) - contact.radius).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn minimum_keeps_equivalent_methyl_rotations_and_contacts_across_drawing_precision() {
        let mut input = twisted_methyls(60.);
        input.attach_fragment_with_site(Some(0), [0., 0., -1.], FragmentKind::PMe3, None);
        // Give the opposite ligand the same three methyl torsions.
        for i in 1..14 {
            let [x, y, z] = input.atoms[i].xyz;
            input.atoms[i + 13].xyz = [-x, -y, z];
        }
        let mut saved = input.clone();
        for a in &mut saved.atoms {
            a.xyz = a.xyz.map(|x| f64::from(x as f32));
        }
        for donor in [1, 14] {
            for observed in [false, true] {
                let measure = |s| calculate(s, donor, None, observed, Mode::Minimum).unwrap();
                let before = measure(&input);
                let after = measure(&saved);
                assert_eq!(
                    before.contacts.map(|c| c.atom),
                    after.contacts.map(|c| c.atom),
                    "donor {donor}, observed {observed}"
                );
                assert!((before.degrees() - after.degrees()).abs() < 1e-5);
                for (a, b) in before
                    .pose()
                    .unwrap()
                    .atoms
                    .iter()
                    .zip(&after.pose().unwrap().atoms)
                {
                    assert!(
                        len3(sub3(a.xyz, b.xyz)) < 1e-6,
                        "donor {donor}, observed {observed}"
                    );
                }
                for contact in after.contacts {
                    let normal = sub3(contact.tangent, contact.center);
                    assert!((len3(normal) - contact.radius).abs() < 1e-9);
                    assert!(dot3(normal, sub3(contact.tangent, after.apex)).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn tolman_minimum_recovers_the_symmetric_methyl_tangents_without_editing() {
        // Of three H spaced 120° apart, the lowest axial height is maximized
        // when two tie, as in the template. A 73° twist is off the coarse grid.
        let expected = calculate(&complex(), 1, None, false, Mode::Current)
            .unwrap()
            .degrees();
        for twist in [60., 73.] {
            let s = twisted_methyls(twist);
            let original = s.clone();
            let current = calculate(&s, 1, None, false, Mode::Current).unwrap();
            let minimum = calculate(&s, 1, None, false, Mode::Minimum).unwrap();
            assert!(current.degrees() > 133.);
            assert!(current.minimum.is_none());
            assert!(
                (minimum.degrees() - expected).abs() < 0.01,
                "{}",
                minimum.degrees()
            );
            let result = minimum.minimum.as_ref().unwrap();
            assert_eq!(result.torsions, 3);
            assert_eq!(result.current_degrees, current.degrees());
            let pose = result.pose.as_ref().unwrap();
            assert_eq!(s, original);
            for i in [0, 1, 2, 6, 10] {
                assert_eq!(pose.atoms[i].xyz, s.atoms[i].xyz);
            }
            for contact in minimum.contacts {
                let center = pose.atoms[contact.atom].xyz;
                assert_eq!(center, contact.center);
                assert!(len3(sub3(center, s.atoms[contact.atom].xyz)) > 0.5);
                let normal = sub3(contact.tangent, center);
                assert!((len3(normal) - contact.radius).abs() < 1e-8);
                assert!(dot3(normal, sub3(contact.tangent, minimum.apex)).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn tolman_minimum_chooses_compatible_arms_instead_of_three_independent_minima() {
        // Three symmetric forks. Pointing all three sideways minimizes
        // each angle in isolation but puts neighboring tips 2.49 Å apart.
        let mut s = Structure::empty();
        let p = [0., 0., STANDARD_DISTANCE];
        let donor = s.add_atom("P", p, None);
        s.add_atom("Pd", [0.; 3], Some(donor));
        for a in 0..3 {
            let (sin, cos) = (TAU * f64::from(a) / 3.).sin_cos();
            let arm = [1.8 * cos, 1.8 * sin, 0.5];
            let root = add3(p, arm);
            let id = s.add_atom("C", root, Some(donor));
            let center = add3(root, scale3(norm3(arm), 0.5));
            let up = cross3(norm3(arm), [-sin, cos, 0.]);
            for d in [-1.46, 1.46] {
                s.add_atom("C", add3(center, scale3(up, d)), Some(id));
            }
        }
        let cone = calculate(&s, donor, None, false, Mode::Minimum).unwrap();
        let pose = cone.pose().unwrap();
        // A 60° rotation of each fork is feasible and gives 160.223°.
        // The colliding independent minima would give 136.42°.
        assert!(cone.degrees() > 136.5 && cone.degrees() < 160.23);
        let arms = pose.atoms[2..].as_chunks::<3>().0;
        for (i, arm) in arms.iter().enumerate() {
            for a in arm {
                for b in arms[i + 1..].iter().flatten() {
                    assert!(len3(sub3(a.xyz, b.xyz)) >= 2.89 - 1e-8);
                }
            }
        }
    }

    #[test]
    fn tolman_rigid_arms_and_internal_single_bonds_respect_ring_connectivity() {
        let mut s = Structure::empty();
        let p = s.add_atom("P", [0., 0., 2.28], None);
        let pd = s.add_atom("Pd", [0.; 3], Some(p));
        s.add_atom("F", [-0.72, 1.3, 2.9], Some(p));
        s.add_atom("F", [-0.72, -1.3, 2.9], Some(p));
        let a = s.add_atom("C", [1.7, 0., 2.9], Some(p));
        let rigid = calculate(&s, p, Some(pd), false, Mode::Minimum).unwrap();
        let result = rigid.minimum.unwrap();
        assert_eq!(result.torsions, 0);
        assert!(result.pose.is_none());

        // The P–C bond can turn the entire ring. No ring edge may rotate.
        let b = s.add_atom("C", [2.4, 1.2, 2.6], Some(a));
        let c = s.add_atom("C", [2.4, 0., 1.6], Some(b));
        s.set_bond_order(c, a, 1);
        let ring = calculate(&s, p, None, false, Mode::Minimum).unwrap();
        let result = ring.minimum.unwrap();
        assert_eq!(result.torsions, 1);
        let pose = result.pose.unwrap();
        for i in [a, b, c] {
            for j in [a, b, c] {
                let d = |s: &Structure| len3(sub3(s.atoms[i].xyz, s.atoms[j].xyz));
                assert!((d(&s) - d(&pose)).abs() < 1e-8);
            }
        }
        let d = s.add_atom("C", [3.8, 1.6, 2.7], Some(b));
        s.add_atom("H", [4.2, 1.8, 1.7], Some(d));
        let count = |s: &Structure| {
            calculate(s, p, None, false, Mode::Minimum)
                .unwrap()
                .minimum
                .unwrap()
                .torsions
        };
        assert_eq!(count(&s), 2);
        for bond in &mut s.bonds {
            std::mem::swap(&mut bond.a, &mut bond.b);
        }
        assert_eq!(count(&s), 2);
        s.set_bond_order(b, d, 2);
        assert_eq!(count(&s), 1);
    }

    #[test]
    fn tolman_minimum_uses_the_unwrapped_ligand_without_rewriting_the_cell() {
        let mut s = twisted_methyls(60.);
        let expected = calculate(&s, 1, None, false, Mode::Minimum).unwrap();
        s.cell = Lattice::from_parameters(20., 20., 20., 90., 90., 90.);
        for atom in &mut s.atoms[2..6] {
            atom.xyz[0] += 20.;
        }
        s.bonds
            .retain(|b| (b.a, b.b) != (1, 2) && (b.a, b.b) != (2, 1));
        s.crossings = Some(vec![ImageBond {
            a: 1,
            b: 2,
            image: [-1, 0, 0],
            order: 1,
        }]);
        let original = s.clone();
        let across = calculate(&s, 1, None, false, Mode::Minimum).unwrap();
        assert_eq!(s, original);
        assert!((expected.degrees() - across.degrees()).abs() < 1e-8);
        let pose = across.pose().unwrap();
        assert!(pose.crossings.as_ref().unwrap().is_empty());
        assert_eq!(pose.total_bond_count(), s.total_bond_count());
        for contact in across.contacts {
            assert_eq!(pose.atoms[contact.atom].xyz, contact.center);
        }
    }

    #[test]
    fn tolman_modes_reuse_the_pose_and_do_not_consume_an_edit() {
        use super::super::{StudioDocument, Tool};
        let input = twisted_methyls(73.);
        let mut s = Studio::new(None, input.clone(), None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        s.show_buried_volume = true;
        s.tool = Tool::Erase;
        let original = StudioDocument::from_studio(&s).to_json_pretty().unwrap();
        let ids = (s.state_id, s.geometry_state_id, s.undo_stack.len());
        let current = s.tolman_cone().unwrap().unwrap();
        let volume = s.buried_volume_result().unwrap();
        assert_eq!(s.tolman_mode, Mode::Current);
        act(&mut s, Action::SetTolmanMode(Mode::Minimum));
        let minimum = s.visible_tolman().unwrap();
        assert!(minimum.degrees() < current.degrees());
        assert!(!s.minimum_pose().unwrap().atoms.is_empty());
        let vp = view::viewport(&s, Default::default(), Default::default());
        assert!(vp.buried_volume.is_none());
        assert!(Arc::ptr_eq(&minimum, vp.tolman_cone.as_ref().unwrap()));
        assert!(s.preview_edit_block().is_some());
        let hit = minimum.contacts[0];
        act(
            &mut s,
            Action::Viewport(ViewportEvent::ClickAtom {
                index: hit.atom,
                additive: false,
                alt: false,
            }),
        );
        assert_eq!(s.tool, Tool::Select);
        assert_eq!(s.selection, [hit.atom]);
        act(&mut s, Action::DeleteSelected);
        let [x, y, z] = hit.center;
        assert!(
            s.geometry_readout()
                .unwrap()
                .contains(&format!("({x:.3}, {y:.3}, {z:.3})"))
        );
        let (n, xyz) = s.selected_xyz().unwrap();
        assert_eq!(n, 1);
        assert!(xyz.contains("Minimum cone preview"));
        assert!(xyz.contains(&format!("{x:.6}")));
        act(&mut s, Action::AlignTolmanCone);
        act(
            &mut s,
            Action::Viewport(ViewportEvent::Orbit(8., 3., false)),
        );
        act(&mut s, Action::Viewport(ViewportEvent::EndOrbit));
        act(&mut s, Action::ToggleBuriedIncludeH);
        assert!(Arc::ptr_eq(&minimum, &s.visible_tolman().unwrap()));
        assert_eq!(minimum.hydrogens, 9);
        act(&mut s, Action::SetTolmanMode(Mode::Current));
        assert!(Arc::ptr_eq(&current, &s.visible_tolman().unwrap()));
        assert!(s.minimum_pose().is_none());
        assert!(s.preview_edit_block().is_none());
        act(&mut s, Action::SetTolmanMode(Mode::Minimum));
        assert!(Arc::ptr_eq(&minimum, &s.visible_tolman().unwrap()));
        act(&mut s, Action::SetTolmanObserved(true));
        let observed = s.visible_tolman().unwrap();
        assert!(!Arc::ptr_eq(&observed, &minimum));
        assert!(observed.degrees() > minimum.degrees());
        act(&mut s, Action::SelectPage(InspectorPage::Build));
        assert!(s.minimum_pose().is_none());
        act(&mut s, Action::SelectPage(InspectorPage::Analyze));
        assert!(s.minimum_pose().is_some());
        act(&mut s, Action::ToggleBuriedVolume);
        assert!(s.visible_tolman().is_none());
        assert!(
            view::viewport(&s, Default::default(), Default::default())
                .buried_volume
                .is_some()
        );
        assert_ne!(
            s.buried_volume_result().unwrap().percent_buried,
            volume.percent_buried
        );
        assert_eq!(input, s.structure);
        assert_eq!(ids, (s.state_id, s.geometry_state_id, s.undo_stack.len()));
        assert_eq!(
            original,
            StudioDocument::from_studio(&s).to_json_pretty().unwrap()
        );
    }

    #[test]
    fn tolman_minimum_keeps_the_site_when_measuring_and_copying_two_phosphines() {
        use super::super::Tool;
        let mut m = twisted_methyls(60.);
        let second = m.atoms.len();
        m.attach_fragment_with_site(Some(0), [0., 0., -1.], FragmentKind::PMe3, None);
        let mut s = Studio::new(None, m.clone(), None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        s.selection = vec![1];
        act(&mut s, Action::SetTolmanMode(Mode::Minimum));
        let first = s.visible_tolman().unwrap();
        let pose = first.pose().unwrap();
        act(&mut s, Action::SetTool(Tool::Measure));
        let click = |index| {
            Action::Viewport(ViewportEvent::ClickAtom {
                index,
                additive: false,
                alt: false,
            })
        };
        act(&mut s, click(2));
        assert_eq!(s.selection, [1, 2]);
        assert!(Arc::ptr_eq(&first, &s.visible_tolman().unwrap()));
        act(&mut s, Action::ClearSelection);
        assert_eq!(s.status, "Measurement cleared");
        let (count, xyz) = s.selected_xyz().unwrap();
        assert_eq!(count, m.atoms.len());
        assert!(xyz.contains("Minimum cone preview"));
        act(&mut s, click(3));
        act(&mut s, click(6));
        let distance = pose.measure_distance(3, 6).unwrap();
        assert!((distance - m.measure_distance(3, 6).unwrap()).abs() > 0.01);
        assert!(
            s.geometry_readout()
                .unwrap()
                .contains(&format!("{distance:.3} Å"))
        );
        act(&mut s, click(second));
        assert!(Arc::ptr_eq(&first, &s.visible_tolman().unwrap()));
        act(
            &mut s,
            Action::Viewport(ViewportEvent::ContextMenu {
                pos: iced::Point::ORIGIN,
                atom: Some(2),
            }),
        );
        assert_eq!(s.selection, [2]);
        assert!(s.preview_edit_block().is_some());
        act(&mut s, Action::DeleteSelected);
        assert_eq!(s.structure, m);

        // Changing the ligand filter is an explicit request for another site.
        act(&mut s, Action::SetBuriedCenterAtom(0));
        act(&mut s, Action::PickBuried(Some(BuriedPick::Ligand)));
        act(&mut s, Action::SelectAtomFromList(second));
        act(&mut s, Action::PickBuried(None));
        assert_eq!(s.visible_tolman().unwrap().donor, second);
        act(&mut s, Action::ResetBuriedPicks);
        assert!(s.visible_tolman().is_none());
        act(&mut s, Action::SelectAtomFromList(1));
        assert_eq!(s.visible_tolman().unwrap().donor, 1);
        act(&mut s, Action::SetTolmanMode(Mode::Current));
        assert!(s.minimum_pose().is_none());
        act(&mut s, Action::SelectAtomFromList(second));
        assert_eq!(s.tolman_cone().unwrap().unwrap().donor, second);
    }

    #[test]
    fn tolman_minimum_keeps_the_manual_metal_until_the_cone_is_hidden() {
        let mut m = twisted_methyls(60.);
        m.bonds.retain(|b| b.a != 0 && b.b != 0);
        m.atoms[0].xyz[0] = 0.35;
        let mut s = Studio::new(None, m, None, None, [1; 3]);
        s.page = InspectorPage::Analyze;
        s.selection = vec![1, 0];
        act(&mut s, Action::SetTolmanObserved(true));
        act(&mut s, Action::SetTolmanMode(Mode::Minimum));
        let manual = s.visible_tolman().unwrap();
        assert_eq!(manual.metal, Some(0));
        assert!(manual.pose().is_some());
        act(&mut s, Action::SelectAtomFromList(3));
        assert!(Arc::ptr_eq(&manual, &s.visible_tolman().unwrap()));
        act(&mut s, Action::SetTolmanObserved(false));
        let standard = s.visible_tolman().unwrap();
        assert_eq!(standard.metal, Some(0));
        assert_eq!(standard.axis, manual.axis);
        assert_ne!(standard.apex, manual.apex);
        act(&mut s, Action::ToggleTolmanCone);
        assert!(s.minimum_pose().is_none());
        assert_eq!(s.tolman_cone().unwrap().unwrap().metal, None);
    }

    #[test]
    fn tolman_minimum_studio_clipboard_copies_the_same_pose_as_xyz() {
        use crate::app::App;
        let mut app = App::new().0;
        app.tab.busy = false;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let input = twisted_methyls(60.);
        app.tab.studio3d = Some(Box::new(Studio::new(
            None,
            input.clone(),
            None,
            None,
            [1; 3],
        )));
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Analyze));
        let _ = app.studio3d_action(Action::SetTolmanMode(Mode::Minimum));
        let s = app.tab.studio3d.as_ref().unwrap();
        let pose = s.minimum_pose().unwrap();
        let start = (s.state_id, s.undo_stack.len());
        for selection in [vec![], vec![1, 2, 3, 4, 5]] {
            app.tab.studio3d.as_mut().unwrap().selection = selection.clone();
            let _ = app.studio3d_action(Action::CopyCluster);
            let s = app.tab.studio3d.as_ref().unwrap();
            let copied = &app.studio_cluster.as_ref().unwrap().0;
            assert_eq!(**copied, pose.copy_surface_cluster(&selection).unwrap());
            assert!(s.status.contains("Minimum cone preview"));
            assert_eq!((s.state_id, s.undo_stack.len()), start);
            assert_eq!(s.structure, input);
        }
        let _ = app.studio3d_action(Action::SetTolmanMode(Mode::Current));
        let _ = app.studio3d_action(Action::CopyCluster);
        let s = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(
            *app.studio_cluster.as_ref().unwrap().0,
            input.copy_surface_cluster(&s.selection).unwrap()
        );
        assert!(!s.status.contains("preview"));
    }

    #[test]
    fn tolman_sends_working_coordinates_even_when_the_minimum_is_visible() {
        use crate::app::App;
        let mut app = App::new().0;
        app.tab.busy = false;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let input = twisted_methyls(60.);
        app.tab.studio3d = Some(Box::new(Studio::new(
            None,
            input.clone(),
            None,
            None,
            [1; 3],
        )));
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Analyze));
        let _ = app.studio3d_action(Action::SetTolmanMode(Mode::Minimum));
        let s = app.tab.studio3d.as_ref().unwrap();
        assert_ne!(s.minimum_pose().unwrap().atoms, input.atoms);
        let _ = app.studio3d_action(Action::SendTo2d);
        assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
        // A fresh drawing stores the implicit H after the five drawn sites.
        let model = &app.tab.doc.models[0];
        assert_eq!((model.atoms.len(), model.hydrogens.len()), (5, 9));
        let expected: Vec<_> = input
            .atoms
            .iter()
            .filter(|a| a.element != "H")
            .chain(input.atoms.iter().filter(|a| a.element == "H"))
            .map(|a| a.xyz.map(|v| v as f32))
            .collect();
        assert_eq!(app.tab.doc.models[0].frame_positions(), expected);
    }

    #[test]
    fn tolman_standard_and_observed_match_the_template_tangents() {
        let mut s = complex();
        s.attach_fragment_with_site(Some(0), [1., 0., 0.], FragmentKind::Carbonyl, None);
        // The template uses the fragment placement distance. It need not
        // coincide with the standard or the sum of the two covalent radii.
        let measured = FragmentKind::PMe3.attachment_offset("Ru");
        for (observed, distance) in [(false, 2.28_f64), (true, measured)] {
            let cone = for_selection(&s, None, None, observed, Mode::Current)
                .unwrap()
                .unwrap();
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
        let cone = calculate(&s, p, None, false, Mode::Current).unwrap();
        assert!((cone.degrees() - 136.).abs() < 1e-7);
        let h = s.add_atom("H", [2.4, 0., 0.], Some(roots[0]));
        let with_h = calculate(&s, p, None, false, Mode::Current).unwrap();
        assert_eq!(with_h.contacts[0].atom, h);
        assert_eq!(with_h.hydrogens, 1);
        assert!((with_h.contacts[0].half_degrees - 120.).abs() < 1e-7);
        for i in roots {
            s.atoms[i].xyz[2] = -0.5;
        }
        let reflex = calculate(&s, p, None, false, Mode::Current).unwrap();
        assert!(reflex.degrees() > 180.);
        assert!(reflex.rim.into_iter().all(|r| r[2] < 0.));
        s.atoms[h].xyz = [0.2, 0., 0.1];
        assert!(
            calculate(&s, p, None, false, Mode::Current)
                .unwrap_err()
                .message
                .contains("apex")
        );
    }

    #[test]
    fn tolman_distinguishes_free_phosphines_manual_axes_and_reconnected_arms() {
        let mut s = complex();
        let reference = calculate(&s, 1, None, false, Mode::Current).unwrap();
        s.bonds.retain(|b| b.a != 0 && b.b != 0);
        let free = for_selection(&s, None, None, true, Mode::Current)
            .unwrap()
            .unwrap();
        assert_eq!(free.metal, None);
        assert!((free.degrees() - reference.degrees()).abs() < 1e-6);
        let bound = for_selection(&s, Some((1, Some(0))), None, true, Mode::Current)
            .unwrap()
            .unwrap();
        assert!(bound.degrees() > free.degrees());
        // Connect two methyl carbons, irrespective of their limiting atoms.
        s.set_bond_order(2, 6, 1);
        assert!(
            calculate(&s, 1, None, false, Mode::Current)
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
            calculate(&planar, 0, None, false, Mode::Current)
                .unwrap_err()
                .message
                .contains("planar")
        );
    }

    #[test]
    fn tolman_follows_periodic_bonds_without_changing_the_document() {
        let mut s = complex();
        let reference = calculate(&s, 1, None, false, Mode::Current).unwrap();
        s.cell = Lattice::from_parameters(20., 20., 20., 90., 90., 90.);
        s.atoms[0].xyz[2] += 20.;
        s.bonds.retain(|b| b.a != 0 && b.b != 0);
        s.crossings = Some(Vec::new());
        let manual = calculate(&s, 1, Some(0), false, Mode::Current).unwrap();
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
        let across = calculate(&s, 1, None, false, Mode::Current).unwrap();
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
            calculate(&s, 1, None, false, Mode::Current)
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
