//! Recognize explicit donations by alkenes, conjugated chains and aromatic
//! faces. Keep the ligand's own bond orders in the view.
use super::{Document, Graph, HashMap, HashSet};

pub struct PiContact {
    pub metal: u64,
    pub donors: Vec<u64>,
    pub dative_bonds: Vec<usize>,
    /// A four- or five-atom donation can be either a path or a ring.
    pub cyclic: bool,
}

pub(super) fn recognize(doc: &Document, graph: &Graph<'_>, cp: HashSet<u64>) -> Vec<PiContact> {
    let mut donations = HashMap::new();
    for (index, b) in doc.bonds.iter().enumerate() {
        if b.is_dative() && graph.atom(b.a).is_some_and(|a| a.element == "C") {
            donations.insert((b.a, b.b), index);
        }
    }
    let mut seen = HashSet::new();
    let mut faces = Vec::new();
    for b in doc.bonds.iter().filter(|b| b.is_dative()) {
        if !donations.contains_key(&(b.a, b.b))
            || cp.contains(&b.a)
            || seen.contains(&(b.a, b.b))
            || !graph
                .atom(b.b)
                .is_some_and(crate::joining::coordination_metal)
        {
            continue;
        }
        // Include every contiguous donor, even a charged one. In particular,
        // never turn the neutral end of an allyl or Cp into a separate alkene.
        let mut pending = vec![b.a];
        let mut donors = Vec::new();
        let mut dative_bonds = Vec::new();
        while let Some(id) = pending.pop() {
            // A second acceptor must not truncate the donor chain to the
            // first metal. Track the two contacts independently.
            if !seen.insert((id, b.b)) {
                continue;
            }
            donors.push(id);
            if let Some(&edge) = donations.get(&(id, b.b)) {
                dative_bonds.push(edge);
            }
            for (_, edge) in graph.bonds(id).filter(|(_, e)| e.is_covalent()) {
                let other = if edge.a == id { edge.b } else { edge.a };
                if donations.contains_key(&(other, b.b)) {
                    pending.push(other);
                }
            }
        }
        // An anionic N can close a donated diene into a pyrrolide face.
        // Require both ring neighbors and the actual N→metal bond. A
        // pendant amine must never become part of a carbon π contact.
        if donors.len() == 4
            && let Some((index, n)) = graph.bonds(b.b).find(|(_, n)| {
                n.is_dative()
                    && n.b == b.b
                    && graph
                        .atom(n.a)
                        .is_some_and(|a| a.element == "N" && a.charge == -1 && a.explicit_h == 0)
                    && graph.bonds(n.a).count() == 3
                    && graph
                        .bonds(n.a)
                        .filter(|(_, edge)| {
                            edge.is_covalent()
                                && donors.contains(&if edge.a == n.a { edge.b } else { edge.a })
                        })
                        .count()
                        == 2
            })
        {
            donors.push(n.a);
            dative_bonds.push(index);
        }
        if !(2..=12).contains(&donors.len()) || dative_bonds.len() != donors.len() {
            continue;
        }
        let cyclic = donors.len() >= 4
            && donors.iter().all(|&id| {
                graph
                    .bonds(id)
                    .filter(|(_, e)| {
                        e.is_covalent() && donors.contains(&if e.a == id { e.b } else { e.a })
                    })
                    .count()
                    == 2
            });
        let face = PiContact {
            metal: b.b,
            donors,
            dative_bonds,
            cyclic,
        };
        if complete(graph, &face) {
            faces.push(face);
        }
    }
    faces
}

// A Kekulé double can lie outside the donated ring in an annulated
// arene. Follow conjugated atoms back to the other end of a shared
// ring edge. A pendant alkene or carbonyl cannot complete this path.
fn conjugated_path(graph: &Graph<'_>, donors: &[u64], root: u64, first: u64) -> bool {
    let mut pending = vec![first];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        let Some(atom) = graph.atom(id) else { continue };
        if !seen.insert(id) || !matches!(atom.element.as_str(), "C" | "N" | "O" | "S") {
            continue;
        }
        // Pyrrolic N and divalent O/S contribute a lone pair in a
        // Kekulé drawing even though both ring bonds are single.
        let lone_pair = atom.charge == 0 && matches!(atom.element.as_str(), "N" | "O" | "S")
            || id == first && atom.element == "N" && atom.charge == -1;
        if !lone_pair && !graph.bonds(id).any(|(_, e)| matches!(e.order, 2 | 4)) {
            continue;
        }
        for (_, edge) in graph
            .bonds(id)
            .filter(|(_, e)| matches!(e.order, 1 | 2 | 4))
        {
            let other = if edge.a == id { edge.b } else { edge.a };
            if !donors.contains(&other) {
                pending.push(other);
            } else if other != root && graph.bonds(root).any(|(_, e)| e.a == other || e.b == other)
            {
                return true;
            }
        }
    }
    false
}

// A path of other donors can close a heterocycle. Grouping only its
// carbons would split the face into a diene or alkene and separate spokes.
fn donor_bridge(graph: &Graph<'_>, donors: &[u64], metal: u64, start: u64, first: u64) -> bool {
    let donates = |id| graph.bonds(id).any(|(_, b)| b.is_dative() && b.b == metal);
    if !donates(first) {
        return false;
    }
    let mut pending = vec![first];
    let mut seen = HashSet::from([start]);
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        if donors.contains(&id) {
            return true;
        }
        for (_, edge) in graph.bonds(id).filter(|(_, e)| e.is_covalent()) {
            let other = if edge.a == id { edge.b } else { edge.a };
            if donates(other) {
                pending.push(other);
            }
        }
    }
    false
}

// A pendant aryl group or carbonyl is separate from the donated
// chain. An unsaturated path back to a donated carbon would make this
// a partial ring. A dangling C=C is a continuation of the chain.
fn pendant_pi_group(graph: &Graph<'_>, donors: &[u64], root: u64, first: u64) -> bool {
    let mut stack = vec![(root, first)];
    let mut seen = HashSet::new();
    let mut separate = false;
    while let Some((from, id)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        for (_, bond) in graph.bonds(id).filter(|(_, b)| b.is_covalent()) {
            let other = if bond.a == id { bond.b } else { bond.a };
            if other == from {
                continue;
            }
            if donors.contains(&other) {
                return false;
            }
            if other == first
                || (id == first
                    && bond.order == 2
                    && graph
                        .atom(other)
                        .is_some_and(|a| matches!(a.element.as_str(), "O" | "N" | "S")))
            {
                separate = true;
            }
            stack.push((id, other));
        }
    }
    separate
}

fn complete(graph: &Graph<'_>, face: &PiContact) -> bool {
    let donors = &face.donors;
    let metal = face.metal;
    let mut minus = 0;
    let mut outside = HashSet::new();
    let mut ends = 0;
    let chain = !face.cyclic && donors.len() > 2;
    if chain && donors.len() > 5 {
        return false;
    }
    // Larger faces must also be complete conjugated cycles. Allow
    // the two anionic positions of an explicitly donated 4n dianion.
    let anion = matches!(donors.len(), 3 | 5);
    let dianion = donors.len() >= 8 && donors.len().is_multiple_of(4);
    for &id in donors {
        let Some(atom) = graph.atom(id) else {
            return false;
        };
        if atom.radical_electrons != 0
            || atom.attachment.is_some()
            || !atom.centroid.is_empty()
            || ((donors.len() == 2 || chain) && atom.aromatic)
        {
            return false;
        }
        if atom.charge == -1 && (anion || dianion) {
            minus += 1;
        } else if atom.charge != 0 {
            return false;
        }
        let (mut inside, mut double, mut aromatic) = (0, 0, 0);
        for (_, edge) in graph.bonds(id).filter(|(_, e)| !e.is_dative()) {
            let other = if edge.a == id { edge.b } else { edge.a };
            if donors.contains(&other) {
                inside += 1;
            } else if (chain || donors.len() == 2) && donor_bridge(graph, donors, metal, id, other)
            {
                return false;
            } else if chain {
                // A saturated bridge may close a cyclohexadienyl ring.
                // Never group part of a conjugated ring or a missing Cp anion.
                if edge.order != 1
                    || graph
                        .atom(other)
                        .is_none_or(|a| a.charge != 0 || a.radical_electrons != 0)
                    || (graph.bonds(other).any(|(_, e)| matches!(e.order, 2..=4))
                        && !pendant_pi_group(graph, donors, id, other))
                {
                    return false;
                }
            } else if donors.len() > 2 {
                if !outside.insert(other)
                    || (edge.order != 1 && !conjugated_path(graph, donors, id, other))
                {
                    return false;
                }
            } else if edge.order != 1
                || graph.atom(other).is_some_and(|a| {
                    a.charge == -1
                        && (a.element == "C"
                            || a.element == "N" && conjugated_path(graph, donors, id, other))
                })
            {
                // Removing just the charged end of an allyl contact must
                // not make the remaining two look like a complete alkene.
                // Nor should a partial pyrrolide become an alkene.
                return false;
            }
            match edge.order {
                1 => (),
                2 => double += 1,
                4 => aromatic += 1,
                _ => return false,
            }
        }
        let conjugated = aromatic == 0 && double == i32::from(atom.charge == 0);
        let valid = if chain {
            ends += usize::from(inside == 1);
            (1..=2).contains(&inside) && conjugated
        } else if donors.len() == 2 {
            inside == 1 && conjugated
        } else {
            inside == 2 && ((aromatic >= 2 && double == 0) || conjugated)
        };
        if !valid {
            return false;
        }
    }
    (minus == usize::from(anion) || dianion && minus == 2) && (!chain || ends == 2)
}
