//! Read the final clockwise order on the page, after layout rotations or
//! reflections. The configuration stays in AtomStereo. Wedge and hash here
//! show projection depth and must never become tetrahedral input.
use crate::{
    chemistry::smiles::Configuration,
    document::{Atom, Bond, Document},
};
use std::collections::HashMap;

const INCOMPLETE: &str = "A coordination configuration was retained, but the layout cannot show it unambiguously. Use stereochemical SMILES or native ReShiki to keep it.";

struct Ray {
    index: usize,
    bond: usize,
    available: bool,
    // Clockwise from page up, in radians.
    angle: f32,
}

fn opposite(a: &Ray, b: &Ray) -> bool {
    (a.angle - b.angle).cos() < -0.9
}

fn owned_mark(bond: &Bond, center: u64) -> bool {
    bond.projection
        && matches!(bond.base_display(), "wedge" | "hash")
        && (if bond.narrowed_at_acceptor() {
            bond.b
        } else {
            bond.a
        }) == center
}

fn unpaint(bond: &mut Bond, dative_display: &str) {
    bond.display = if bond.is_dative() {
        dative_display
    } else {
        "plain"
    }
    .into();
    bond.projection = false;
}

// A projected dative no longer has an arrow/line style. Match its untouched
// neighbors when restoring it, using the ordinary import default otherwise.
fn dative_style<'a>(mut bonds: impl Iterator<Item = &'a Bond>) -> &'static str {
    if bonds.any(|b| b.is_dative() && b.display == "plain") {
        "plain"
    } else {
        "solid"
    }
}

/// Remove only the projection depth owned by this center, preserving the
/// directed chemical contacts and marks belonging to neighboring ligands.
pub fn clear_coordination_projection(doc: &mut Document, center: u64) {
    let display = dative_style(doc.bonds.iter().filter(|b| b.a == center || b.b == center));
    for bond in &mut doc.bonds {
        if owned_mark(bond, center) {
            unpaint(bond, display);
        }
    }
}

/// Compute projection marks without touching the drawing. Prefer an existing
/// valid axial pair so a whole-molecule rotation doesn't restyle a dative.
fn projection(
    atom: &Atom,
    atoms: &HashMap<u64, &Atom>,
    edges: &HashMap<(u64, u64), usize>,
    bonds: &[Bond],
) -> Option<Vec<(usize, &'static str)>> {
    let stereo = atom.stereo.as_ref()?;
    let (class, value) = stereo.coordination()?;
    let mut rays = Vec::with_capacity(stereo.neighbors.len());
    for (index, &id) in stereo.neighbors.iter().enumerate() {
        let ligand = atoms.get(&id)?;
        let point = ligand.position;
        if point.distance(atom.position) < 0.001 {
            return None;
        }
        let edge = *edges.get(&(atom.id, id))?;
        let bond = bonds.get(edge)?;
        // A shared bond may be an in-plane axis, never a depth marker.
        let available = ligand
            .stereo
            .as_ref()
            .and_then(|s| s.coordination())
            .is_none()
            && matches!(bond.order, 1 | 5)
            && (owned_mark(bond, atom.id) || matches!(bond.display.as_str(), "plain" | "solid"))
            && !bond.specifies_stereo();
        rays.push(Ray {
            index,
            bond: edge,
            available,
            angle: (point.x - atom.position.x).atan2(atom.position.y - point.y),
        });
    }
    rays.sort_by(|a, b| a.angle.total_cmp(&b.angle));
    // Opposite pairs alone also accept collapsed, nearly collinear rays.
    // Native projections have at least 60° separation; allow distortion down
    // to 20° and check the wraparound interval too.
    if rays
        .iter()
        .zip(rays.iter().cycle().skip(1))
        .any(|(a, b)| (a.angle - b.angle).cos() > 20_f32.to_radians().cos())
    {
        return None;
    }
    let start = rays
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.angle.abs().total_cmp(&b.angle.abs()))?
        .0;
    rays.rotate_left(start);
    let mut best = None;
    let mut most_kept = 0;
    for _ in 0..rays.len() {
        // In the SMILES order below the two axes are first and last.
        // OH1 has the two upper equatorial bonds towards us. TB1 has
        // the upper of the two left equatorial bonds towards us.
        let (order, marks): (&[usize], &[(&Ray, bool)]) = match (class, rays.as_slice()) {
            (Configuration::SquarePlanar, [a, b, c, d]) if opposite(a, c) && opposite(b, d) => {
                return (class.reorder(value, &[a.index, b.index, c.index, d.index])? == 1)
                    .then(Vec::new);
            }
            (Configuration::Octahedral, [a, b, c, d, e, f])
                if opposite(a, d) && opposite(b, e) && opposite(c, f) =>
            {
                (
                    &[a.index, b.index, c.index, e.index, f.index, d.index],
                    &[(b, true), (c, false), (e, false), (f, true)],
                )
            }
            (Configuration::TrigonalBipyramidal, [a, b, c, d, e]) if opposite(a, c) => (
                &[a.index, b.index, d.index, e.index, c.index],
                &[(d, false), (e, true)],
            ),
            _ => {
                rays.rotate_left(1);
                continue;
            }
        };
        let permutation = class.reorder(value, order)?;
        if matches!(permutation, 1 | 2) && marks.iter().all(|(ray, _)| ray.available) {
            let mut kept = 0;
            let mut candidate = Vec::with_capacity(marks.len());
            for &(ray, front) in marks {
                let bond = bonds.get(ray.bond)?;
                kept += usize::from(owned_mark(bond, atom.id));
                let display = if front == (permutation == 1) {
                    "wedge"
                } else {
                    "hash"
                };
                candidate.push((ray.bond, display));
            }
            if best.is_none() || kept > most_kept {
                most_kept = kept;
                best = Some(candidate);
            }
        }
        rays.rotate_left(1);
    }
    best
}

/// Does a center's current projection still show its saved configuration?
pub fn coordination_matches(doc: &Document, center: u64) -> bool {
    let Some(atom) = doc.atom(center) else {
        return false;
    };
    let atoms = doc.atoms.iter().map(|a| (a.id, a)).collect();
    let edges: HashMap<_, _> = doc
        .bonds
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            if b.a == center {
                Some(((center, b.b), i))
            } else if b.b == center {
                Some(((center, b.a), i))
            } else {
                None
            }
        })
        .collect();
    let Some(marks) = projection(atom, &atoms, &edges, &doc.bonds) else {
        return false;
    };
    edges.len() == atom.stereo.as_ref().map_or(0, |s| s.neighbors.len())
        && edges.values().all(|&index| {
            doc.bonds.get(index).is_some_and(|b| {
                let expected = marks
                    .iter()
                    .find(|(i, _)| *i == index)
                    .map(|(_, display)| *display);
                match expected {
                    Some(display) => owned_mark(b, center) && b.base_display() == display,
                    // A reversed wedge or other depth emphasis still conflicts
                    // with an in-plane site. A ligand's chemical wedge does not.
                    None => !b.projection || !crate::bonds::dative_projects(b.base_display()),
                }
            })
        })
}

/// Apply after generating fresh XY. A distorted or occupied coordination
/// sphere keeps its stored permutation, with a notice about the drawing.
pub fn project_coordination(document: &mut Document) -> Option<&'static str> {
    project_coordination_matching(document, |_| true)
}

pub(crate) fn project_coordination_matching(
    document: &mut Document,
    selected: impl Fn(u64) -> bool,
) -> Option<&'static str> {
    let mut centers = document
        .atoms
        .iter()
        .filter(|a| a.stereo.as_ref().and_then(|s| s.coordination()).is_some() && selected(a.id))
        .peekable();
    centers.peek()?;
    let atoms = document.atoms.iter().map(|a| (a.id, a)).collect();
    let edges: HashMap<_, _> = document
        .bonds
        .iter()
        .enumerate()
        .flat_map(|(i, b)| [((b.a, b.b), i), ((b.b, b.a), i)])
        .collect();
    let mut warning = None;
    for atom in centers {
        let marks = projection(atom, &atoms, &edges, &document.bonds).unwrap_or_else(|| {
            warning = Some(INCOMPLETE);
            Vec::new()
        });
        let Some(stereo) = &atom.stereo else { continue };
        let adjacent = stereo
            .neighbors
            .iter()
            .filter_map(|&id| edges.get(&(atom.id, id)).copied());
        let display = dative_style(adjacent.clone().filter_map(|i| document.bonds.get(i)));
        for i in adjacent {
            if let Some(bond) = document.bonds.get_mut(i)
                && owned_mark(bond, atom.id)
                && !marks.iter().any(|(edge, _)| *edge == i)
            {
                unpaint(bond, display);
            }
        }
        for (i, display) in marks {
            let Some(bond) = document.bonds.get_mut(i) else {
                continue;
            };
            if bond.order == 1 && bond.a != atom.id {
                bond.reverse();
            }
            bond.display = if bond.a == atom.id {
                display.into()
            } else {
                crate::bonds::narrowed_display(display)
            };
            bond.projection = true;
        }
    }
    warning
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{AtomStereo, Point};

    fn sphere(winding: &str, angles: &[f32]) -> Document {
        let mut doc = Document::default();
        let center = doc.add_atom("Co", Point::default());
        let mut neighbors = Vec::new();
        for &angle in angles {
            let ligand = doc.add_atom("N", Point::new(0., -40.).turned(Point::default(), angle));
            doc.add_bond(ligand, center, 5, "plain");
            neighbors.push(ligand);
        }
        doc.atom_mut(center).unwrap().stereo = Some(AtomStereo {
            winding: winding.into(),
            neighbors,
        });
        doc
    }

    #[test]
    fn collapsed_directions_clear_only_the_centers_stale_marks() {
        for (tag, angles) in [
            ("SP1", &[0_f32, 90., 180., 270.][..]),
            ("TB1", &[0., 90., 240., 300., 180.]),
            ("OH1", &[0., 60., 120., 240., 300., 180.]),
        ] {
            let mut doc = sphere(tag, angles);
            let center = doc.atoms[0].id;
            assert!(project_coordination(&mut doc).is_none(), "{tag}");
            assert!(coordination_matches(&doc, center), "{tag}");
            doc.atoms[2].position = doc.atoms[1].position;
            assert!(!coordination_matches(&doc, center));
            assert_eq!(project_coordination(&mut doc), Some(INCOMPLETE));
            assert!(
                doc.bonds
                    .iter()
                    .all(|b| b.display == "plain" && !b.projection)
            );
            assert_eq!(doc.atoms[0].stereo.as_ref().unwrap().winding, tag);
        }
    }

    #[test]
    fn shared_bond_stays_in_plane_and_rotation_preserves_dative_marks() {
        let mut doc = sphere("OH1", &[0., 60., 120., 240., 300., 180.]);
        let center = doc.atoms[0].id;
        let other = doc.atoms[2].id;
        let origin = doc.atoms[2].position;
        doc.atoms[2].element = "Pt".into();
        let mut neighbors = vec![center];
        for a in [90., 180., 270.] {
            let id = doc.add_atom("Cl", Point::default().turned(origin, a));
            doc.bonds.push(Bond::plain(other, id, 1, "plain"));
            neighbors.push(id);
        }
        doc.atom_mut(other).unwrap().stereo = Some(AtomStereo {
            winding: "SP1".into(),
            neighbors,
        });
        assert_eq!(project_coordination(&mut doc), None);
        assert!(coordination_matches(&doc, center));
        assert!(coordination_matches(&doc, other));
        assert!(!doc.bonds[1].projection);
        let before = doc.bonds.clone();
        for atom in &mut doc.atoms {
            atom.position = atom.position.turned(Point::default(), 60.);
        }
        assert!(coordination_matches(&doc, center));
        assert_eq!(project_coordination(&mut doc), None);
        assert_eq!(doc.bonds, before);
        clear_coordination_projection(&mut doc, other);
        assert_eq!(doc.bonds, before);
        clear_coordination_projection(&mut doc, center);
        assert!(doc.bonds.iter().all(|b| b.display == "plain"));
    }
}
