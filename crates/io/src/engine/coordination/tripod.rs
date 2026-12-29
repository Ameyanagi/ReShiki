//! Project three independent arms between a common hub and the metal.
//! Two arms flank the metal. The third folds behind them, with its
//! contact crossing a bond clear of both labels.
use super::{Ligand, Positions, branches, polar};
use crate::document::{Atom, Document};
use std::{
    collections::HashMap,
    f32::consts::{FRAC_1_SQRT_2, PI},
};

pub(super) fn place(
    doc: &Document,
    metal: &Atom,
    ligand: &Ligand,
    angle: f32,
    original: Option<&Positions>,
) -> Option<Positions> {
    let (bound, reach) = match ligand.donors.len() {
        7 if ligand.atoms.len() + 1 == doc.atoms.len() => (true, 1. + FRAC_1_SQRT_2),
        4 => (true, 1.55),
        3 => (false, 2.7),
        _ => return None,
    };
    let links = branches::neighbors(doc, ligand);
    let element = |id| Some(doc.atom(id)?.element.as_str());
    let root_element = if bound { "C" } else { "N" };
    let hub = doc
        .atoms
        .iter()
        .find(|a| {
            (if bound {
                a.element == "N" && ligand.donors.contains(&a.id)
            } else {
                matches!(a.element.as_str(), "B" | "C") && !ligand.donors.contains(&a.id)
            }) && links.get(&a.id).is_some_and(|ns| {
                ns.len() == 3 && ns.iter().all(|&n| element(n) == Some(root_element))
            })
        })?
        .id;
    let roots = links.get(&hub)?;
    let bond = doc.drawing_style.bond_length_world;
    let origin = polar(metal.position, reach * bond, angle);
    let mut shape = Positions::from([(hub, origin)]);
    let direction = |degrees: f32| angle + degrees.to_radians();
    if bound {
        // N–CH2–CH2–X arms. For a second donor on each arm, put the
        // two side imines level with M. Offset the rear arm so its two
        // donor lines cross different bonds of the same side arm.
        let paired = ligand.donors.len() == 7;
        let paths = if paired {
            [[90., 135., 180.], [15., -25., -105.], [-90., -135., -180.]]
        } else {
            [[60., 120., 180.], [0., -60., -120.], [-60., -120., -180.]]
        };
        let through_carbon = |from, id| {
            let ns = links.get(&id)?;
            if ns.len() != 2 || element(id)? != "C" {
                return None;
            }
            ns.iter().copied().find(|&n| n != from)
        };
        let mut arms = roots
            .iter()
            .map(|&a| {
                let b = through_carbon(hub, a)?;
                Some((a, b, through_carbon(a, b)?))
            })
            .collect::<Option<Vec<_>>>()?;
        // An N/O/S tripod has three different arms even if the spacers
        // have the same length. Keep the same rear donor across spellings.
        arms.sort_by_key(|&(_, _, donor)| {
            doc.atom(donor)
                .map(|a| (a.element.as_str(), a.charge, a.label_h))
        });
        for ((a, b, donor), steps) in arms.into_iter().zip(paths) {
            if !ligand.donors.contains(&donor) {
                return None;
            }
            let mut p = origin;
            for ((from, id), step) in [(hub, a), (a, b), (b, donor)].into_iter().zip(steps) {
                if doc.bond_between(from, id)?.1.order != 1 {
                    return None;
                }
                p = polar(p, bond, direction(step));
                shape.insert(id, p);
            }
            if paired {
                let [_, _, last] = steps;
                phenolate(
                    doc,
                    ligand,
                    &links,
                    &mut shape,
                    [b, donor],
                    direction(last),
                    last.signum() * PI / 3.,
                )?;
            } else if links.get(&donor)?.len() != 1 || !matches!(element(donor)?, "O" | "S" | "N") {
                return None;
            }
        }
    } else {
        // Three pyrazolyl arms. Tilt the rear pentagon off the hub axis
        // so its donor line passes beside the hub. Angles are relative to
        // the metal–hub axis: root, ring centre, turn around the pentagon.
        let radius = bond / (2. * (PI / 5.).sin());
        let poses = [(105., 115., -72.), (-5., 20., -72.), (-105., -115., 72.)];
        for (&root, (start, axis, turn)) in roots.iter().zip(poses) {
            let ns = links.get(&root)?;
            let donor = *ns.iter().find(|n| ligand.donors.contains(n))?;
            if ns.len() != 3 || element(donor)? != "N" || links.get(&donor)?.len() != 2 {
                return None;
            }
            let at = polar(origin, 1.1 * bond, direction(start));
            let center = polar(at, radius, direction(axis));
            let mut prev = root;
            let mut id = donor;
            shape.insert(root, at);
            for i in 1..=4 {
                if i > 1 && (element(id)? != "C" || links.get(&id)?.len() > 3) {
                    return None;
                }
                let ray = direction(axis + i as f32 * turn) + PI;
                shape.insert(id, polar(center, radius, ray));
                let mut next = None;
                for &n in links.get(&id)?.iter().filter(|&&n| n != prev) {
                    if links.get(&n)?.len() == 1
                        && element(n)? == "C"
                        && doc.bond_between(id, n)?.1.order == 1
                    {
                        shape.insert(n, polar(center, radius + bond, ray));
                    } else if next.replace(n).is_some() {
                        return None;
                    }
                }
                (prev, id) = (id, next?);
            }
            if id != root {
                return None;
            }
        }
    }
    if shape.len() != ligand.atoms.len() {
        return None;
    }
    if let Some(old) = original {
        super::rigid::preserve_order(&mut shape, ligand, old, metal, angle)?;
    }
    Some(shape)
}

// Complete a salicylaldimine arm. The donating oxygen identifies the
// ortho carbon, independent of ring direction and Kekulé assignment.
fn phenolate(
    doc: &Document,
    ligand: &Ligand,
    links: &HashMap<u64, Vec<u64>>,
    shape: &mut Positions,
    [from, imine]: [u64; 2],
    axis: f32,
    turn: f32,
) -> Option<()> {
    let length = doc.drawing_style.bond_length_world;
    let other = |a, b| links.get(&a)?.iter().copied().find(|&id| id != b);
    let ch = other(imine, from)?;
    let first = other(ch, imine)?;
    if doc.atom(imine)?.element != "N"
        || doc.atom(ch)?.element != "C"
        || doc.atom(first)?.element != "C"
        || doc.bond_between(imine, ch)?.1.order != 2
        || links.get(&imine)?.len() != 2
        || links.get(&ch)?.len() != 2
        || links.get(&first)?.len() != 3
    {
        return None;
    }
    let (second, oxygen) = links
        .get(&first)?
        .iter()
        .filter(|&&n| n != ch)
        .find_map(|&n| {
            let &o = links.get(&n)?.iter().find(|o| ligand.donors.contains(o))?;
            (doc.atom(o)?.element == "O" && links.get(&o)?.len() == 1).then_some((n, o))
        })?;
    let p = polar(*shape.get(&imine)?, length, axis - turn);
    shape.insert(ch, p);
    let mut p = polar(p, length, axis);
    shape.insert(first, p);
    let (mut prev, mut id) = (first, second);
    for i in 1..=5 {
        let ns = links.get(&id)?;
        let tail = i == 2 && ns.len() == 3;
        let degree = if i == 1 || tail { 3 } else { 2 };
        if doc.atom(id)?.element != "C" || ns.len() != degree {
            return None;
        }
        p = polar(p, length, axis + (2. - i as f32) * turn);
        shape.insert(id, p);
        if i == 1 {
            shape.insert(oxygen, polar(p, length, axis + 2. * turn));
        } else if tail {
            // Optional hydroxyl, methoxy or ethoxy substituent.
            let mut b = *ns
                .iter()
                .find(|&&n| doc.atom(n).is_some_and(|a| a.element == "O"))?;
            let mut q = p;
            let mut a = id;
            for ray in [axis + turn, axis, axis - turn] {
                if doc.bond_between(a, b)?.1.order != 1 || links.get(&b)?.len() > 2 {
                    return None;
                }
                q = polar(q, length, ray);
                shape.insert(b, q);
                let Some(next) = other(b, a) else { break };
                if doc.atom(next)?.element != "C" {
                    return None;
                }
                (a, b) = (b, next);
            }
        }
        let n = *ns
            .iter()
            .find(|&&n| n != prev && doc.atom(n).is_some_and(|a| a.element == "C"))?;
        (prev, id) = (id, n);
    }
    (id == first).then_some(())
}

#[cfg(test)]
mod tests {
    use crate::engine::{LocalEngine, Request};

    #[tokio::test]
    async fn paired_arms_keep_the_six_membered_rings_and_both_donor_lines() -> anyhow::Result<()> {
        for text in [
            "CCOc1cccc2C=N3CCN45CCN6=Cc7cccc(OCC)c7[O-]->[Y+3]<-3<-6<-47(<-[O-]c21)<-[O-]c1c(C=N->7CC5)cccc1OCC",
            "c1cccc2C=N3CCN45CCN6=Cc7ccccc7[O-]->[Y+3]<-3<-6<-47(<-[O-]c21)<-[O-]c1c(C=N->7CC5)cccc1",
        ] {
            let mut doc = LocalEngine::in_process()
                .request(Request::import_smiles(text))
                .await
                .map_err(anyhow::Error::msg)?
                .document
                .unwrap();
            for _ in 0..2 {
                let shape = super::super::rigid::place(&doc, None, false).unwrap();
                let length = doc.drawing_style.bond_length_world;
                assert_eq!(shape.len(), doc.atoms.len());
                assert_eq!(super::super::faults(&doc, &shape), 2);
                for b in &doc.bonds {
                    let d = shape[&b.a].distance(shape[&b.b]) / length;
                    if b.is_dative() {
                        assert!((1.6..3.6).contains(&d));
                    } else {
                        assert!((d - 1.).abs() < 0.001);
                    }
                }
                doc.atoms.reverse();
                doc.bonds.reverse();
            }
            // The six remaining donors can use the generic cage layout,
            // but must not be assigned the seven-contact tripod pattern.
            let contact = doc.bonds.iter().position(|b| b.is_dative()).unwrap();
            let metal_id = doc.bonds.remove(contact).b;
            let metal = doc.atom(metal_id).unwrap();
            let ligands = super::super::ligands(&doc, metal.id).unwrap();
            assert_eq!(ligands[0].donors.len(), 6);
            assert!(super::place(&doc, metal, &ligands[0], 0., None).is_none());
        }
        Ok(())
    }

    #[tokio::test]
    async fn three_arms_keep_distinct_atoms_and_clear_donor_lines() -> anyhow::Result<()> {
        for text in [
            "CN(C)c1ccc([N-2]->[V+5]234<-[O-]CCN->2(CC[O-]->3)CC[O-]->4)cc1",
            "O=C(O)CP(c1ccccc1)(c1ccccc1)->[Re+3]123<-[S-]CCN->1(CC[S-]->2)CC[S-]->3",
            "Cc1cc(C)n2->[Mn+]3(<-[C-]#[O+])(<-[C-]#[O+])(<-n4c(C)cc(C)n4C(n12)n1c(C)cc(C)n->31)<-P(C)(C)C",
            "CP(C)(C)->[Rh+3]12(<-[Cl-])(<-n3cccn3[BH-](n3cccn->13)n1cccn->21)<-[P-](c1ccccc1)c1ccccc1",
        ] {
            let doc = LocalEngine::in_process()
                .request(Request::import_smiles(text))
                .await
                .map_err(anyhow::Error::msg)?
                .document
                .unwrap();
            let metal = doc
                .atoms
                .iter()
                .find(|a| crate::joining::coordination_metal(a))
                .unwrap();
            let mut tripod = super::super::ligands(&doc, metal.id)
                .unwrap()
                .into_iter()
                .find(|l| l.donors.len() >= 3)
                .unwrap();
            let mut shape = super::place(&doc, metal, &tripod, 0.4, None).unwrap();
            shape.insert(metal.id, metal.position);
            let length = doc.drawing_style.bond_length_world;
            for (&id, &p) in &shape {
                for (&other, &q) in &shape {
                    if id != other {
                        assert!(
                            p.distance(q) > 0.85 * length,
                            "{text} atoms {id} and {other}"
                        );
                    }
                }
            }
            // Only the rear contact crosses a bond. No atom lies on a stroke.
            assert_eq!(super::super::faults(&doc, &shape), 1, "{text}");
            let score = super::super::quality::measure(&doc);
            assert!(score.readable(), "{text} {score:?}");
            tripod.donors.pop();
            assert!(super::place(&doc, metal, &tripod, 0., None).is_none());
        }
        Ok(())
    }
}
