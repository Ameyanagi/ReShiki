//! Compare completed projections in the same view that supplies the ink
//! to the renderer. A face has one centroid line and the labels stay upright.
use super::{Document, Point, Positions, conflicts};
use crate::scene;
use std::collections::{HashMap, HashSet};

#[derive(Copy, Clone, Default, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Quality {
    obscured: usize,
    crossed: usize,
    short: usize,
    core_crossings: usize,
    near: usize,
}
impl Quality {
    pub(super) fn clear(self) -> bool {
        self.readable() && self.core_crossings == 0
    }
    pub(super) fn readable(self) -> bool {
        self.obscured == 0 && self.crossed == 0 && self.short == 0
    }
}

fn topology(doc: &Document, view: &Document, bridge: Option<[u64; 4]>) -> Quality {
    let metals: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a))
        .map(|a| a.id)
        .collect();
    let mut core = metals.clone();
    let mut allowance = 0;
    if let Some(ends) = bridge {
        // This projection identifies the exact donor ray and the bond
        // in front of it. No other crossing gets this allowance.
        core.extend(ends);
        allowance = 1;
    } else if metals.len() > 1 {
        let mut bound = HashSet::new();
        for b in &doc.bonds {
            let id = if metals.contains(&b.a) {
                b.b
            } else if metals.contains(&b.b) {
                b.a
            } else {
                continue;
            };
            if !bound.insert(id) {
                core.insert(id);
            }
        }
    } else if let Some(&id) = metals.iter().next()
        && let Some(metal) = doc.atom(id)
        && let Some(ligands) = super::ligands(doc, id)
    {
        // In a tripod a rear metal contact crosses a flanking arm.
        // Crossings between ligand bonds still count as ordinary clashes.
        for ligand in ligands {
            if super::tripod::place(doc, metal, &ligand, 0., None).is_some()
                || super::branches::Tripod::find(doc, &ligand).is_some()
            {
                allowance += if ligand.donors.len() == 7 { 2 } else { 1 };
                core.extend(ligand.atoms);
            }
        }
    }
    let points: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let (mut obscured, crossed, core_crossings) = conflicts(view, &points, |sites| {
        sites.iter().all(|id| core.contains(id))
            && (metals.len() > 1 || sites.iter().any(|id| metals.contains(id)))
    });
    // A single rear contact is intentional, additional crossings are not.
    let excess = if metals.len() == 1 {
        core_crossings.saturating_sub(allowance)
    } else {
        0
    };
    // A straight run of two bonds through an unlabelled sp³ or sp²
    // carbon hides the atom just as surely as covering it with a label.
    let mut links = HashMap::<u64, Vec<(u64, u8)>>::new();
    for b in &view.bonds {
        let order = if b.is_dative() { 1 } else { b.order };
        links.entry(b.a).or_default().push((b.b, order));
        links.entry(b.b).or_default().push((b.a, order));
    }
    for atom in &view.atoms {
        if atom.element == "C"
            && let Some(&[(a, x), (b, y)]) = links.get(&atom.id).map(Vec::as_slice)
            && x + y < 4
            && !crate::atom_labels::visible(atom, view)
            && let (Some(&p), Some(&q)) = (points.get(&a), points.get(&b))
            && crate::graphics::segment_distance(atom.position, p, q)
                < 0.10 * doc.drawing_style.bond_length_world
        {
            obscured += 1;
        }
    }
    Quality {
        obscured,
        crossed: crossed + excess,
        core_crossings: core_crossings - excess,
        ..Quality::default()
    }
}

fn ink(view: &Document, mut result: Quality) -> Quality {
    let style = &view.drawing_style;
    let pad = style.line_width() / 2.;
    let paint = scene::LabelInk::new(view);
    let mut labels = Vec::<(u64, Point, Point)>::new();
    let mut boxes = HashMap::new();
    for atom in &view.atoms {
        let bounds = paint.ink_boxes(atom);
        for &(lo, hi) in &bounds {
            for &(id, l, h) in &labels {
                if id == atom.id {
                    continue;
                }
                let gap = (lo.x - h.x).max(lo.y - h.y).max(l.x - hi.x).max(l.y - hi.y);
                if gap < 0. {
                    result.obscured += 1;
                } else if gap < 2. * pad {
                    result.near += 1;
                }
            }
            labels.push((atom.id, lo, hi));
        }
        boxes.insert(atom.id, (atom, bounds));
    }
    for b in &view.bonds {
        let (Some((a, l)), Some((z, r))) = (boxes.get(&b.a), boxes.get(&b.b)) else {
            continue;
        };
        if !l.is_empty() || !r.is_empty() {
            let visible = scene::label_free_span(view, a, z, l, r);
            if visible < style.line_width() {
                result.obscured += 1;
            } else if visible < 0.18 * style.bond_length_world {
                result.short += 1;
            }
        }
        for &(id, lo, hi) in &labels {
            if id != a.id
                && id != z.id
                && !a.centroid.contains(&id)
                && !z.centroid.contains(&id)
                && crate::atom_labels::segment_hits_rect(
                    a.position,
                    z.position,
                    lo.offset(-pad, -pad),
                    hi.offset(pad, pad),
                )
            {
                if crate::atom_labels::segment_hits_rect(a.position, z.position, lo, hi) {
                    result.obscured += 1;
                } else {
                    result.near += 1;
                }
            }
        }
    }
    result
}

pub(super) fn measure(doc: &Document) -> Quality {
    let view = scene::label_view(doc);
    ink(&view, topology(doc, &view, None))
}

/// Only the ink changes under a rigid rotation. Stop at the first clear
/// orientation, keeping the original on ties.
pub(super) fn finish(doc: &mut Document, bridge: Option<[u64; 4]>) -> Quality {
    let view = scene::label_view(doc);
    let shape = topology(doc, &view, bridge);
    let mut best = ink(&view, shape);
    if best.obscured == shape.obscured && best.short == 0 {
        return best;
    }
    let mut trial = view.into_owned();
    let Some(pivot) = doc
        .atoms
        .iter()
        .find(|a| crate::joining::coordination_metal(a))
        .map(|a| a.position)
    else {
        return best;
    };
    let original: Vec<_> = trial.atoms.iter().map(|a| a.position).collect();
    let mut rotation = 0.;
    // Use coarse steps first when several labels collide. Small turns
    // suffice for an isolated close contact.
    let steps = if best.obscured > shape.obscured + 1 {
        [
            20_f32, 40., 60., 80., 5., 15., 30., 45., 90., 10., 25., 50., 75.,
        ]
    } else {
        [
            5., 15., 30., 45., 60., 90., 10., 25., 40., 50., 75., 20., 80.,
        ]
    };
    for angle in steps.into_iter().flat_map(|a| [a, -a]) {
        for (a, &p) in trial.atoms.iter_mut().zip(&original) {
            a.position = p.turned(pivot, angle);
        }
        let score = ink(&trial, shape);
        if score < best {
            best = score;
            rotation = angle;
            if score.obscured == shape.obscured && score.short == 0 {
                break;
            }
        }
    }
    if rotation != 0. {
        for a in &mut doc.atoms {
            a.position = a.position.turned(pivot, rotation);
        }
    }
    best
}

#[test]
fn a_flat_alkyl_donor_needs_a_corner_but_cyanide_can_stay_linear() {
    let mut doc = Document::default();
    let length = doc.drawing_style.bond_length_world;
    let metal = doc.add_atom("Pd", Point::new(-length, 0.));
    let carbon = doc.add_atom("C", Point::default());
    let end = doc.add_atom("N", Point::new(length, 0.));
    doc.add_bond(carbon, metal, crate::bonds::DATIVE, "plain");
    doc.add_bond(carbon, end, 1, "plain");
    assert_eq!(topology(&doc, &doc, None).obscured, 1);
    doc.add_bond(carbon, end, 3, "plain");
    assert_eq!(topology(&doc, &doc, None).obscured, 0);
}
