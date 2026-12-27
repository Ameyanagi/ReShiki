use super::*;
use std::collections::{BTreeSet, HashSet, VecDeque};

fn stereo_edges(doc: &Document) -> Vec<(u64, u64)> {
    // ChemDraw scopes a stereo group to its fragment, so the members of a
    // drawing-wide group must share one.
    let mut stereo: HashMap<_, Vec<u64>> = HashMap::new();
    for atom in &doc.atoms {
        if let Some(group) = atom.stereo_group {
            stereo.entry(group).or_default().push(atom.id);
        }
    }
    stereo
        .values()
        .flat_map(|ids| ids.iter().copied().zip(ids.iter().copied().skip(1)))
        .collect()
}

#[derive(Default)]
pub(super) struct Fragments {
    components: Vec<HashSet<u64>>,
    indices: HashMap<u64, usize>,
}

impl Fragments {
    pub(super) fn of(doc: &Document) -> Self {
        Self::new(doc, stereo_edges(doc))
    }

    fn new(doc: &Document, edges: Vec<(u64, u64)>) -> Self {
        let components = connected_components(doc, edges);
        let indices = components
            .iter()
            .enumerate()
            .flat_map(|(i, ids)| ids.iter().map(move |&id| (id, i)))
            .collect();
        Self {
            components,
            indices,
        }
    }

    pub(super) fn containing(&self, atom: u64) -> Option<(u64, &HashSet<u64>)> {
        let &i = self.indices.get(&atom)?;
        Some((i as u64, self.components.get(i)?))
    }
}

fn connected_components(doc: &Document, stereo_edges: Vec<(u64, u64)>) -> Vec<HashSet<u64>> {
    let mut remaining: BTreeSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    let mut neighbors: HashMap<u64, Vec<u64>> = HashMap::new();
    for (a, b) in crate::attachments::edges(doc).chain(stereo_edges) {
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
    }
    let mut components = Vec::new();
    while let Some(&first) = remaining.first() {
        let mut component = HashSet::new();
        let mut queue = VecDeque::from([first]);
        remaining.remove(&first);
        while let Some(id) = queue.pop_front() {
            component.insert(id);
            for &other in neighbors.get(&id).into_iter().flatten() {
                if remaining.remove(&other) {
                    queue.push_back(other);
                }
            }
        }
        components.push(component);
    }
    components
}

impl Writer<'_> {
    pub(super) fn crossings(
        &mut self,
        middle: usize,
        rings: &[crate::attachments::cp::CpRing],
    ) -> Result<()> {
        // The painted view retains ordinary bonds in source order, followed by
        // one centroid line per ring. Only the ordinary bonds have a single
        // XML node that can be named in another bond's CrossingBonds.
        let painted;
        let ordinary;
        let (doc, nodes) = if rings.is_empty() {
            (self.doc, self.bond_nodes.as_slice())
        } else {
            painted = crate::scene::label_view(self.doc);
            let contacts: HashSet<_> = rings.iter().flat_map(|r| r.dative_bonds).collect();
            ordinary = self
                .bond_nodes
                .iter()
                .enumerate()
                .filter_map(|(i, &n)| (!contacts.contains(&i)).then_some(n))
                .collect::<Vec<_>>();
            (painted.as_ref(), ordinary.as_slice())
        };
        let mut segments = doc
            .bonds
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let start = if i < nodes.len() {
                    self.atom(b.a)?
                } else {
                    doc.atom(b.a)
                        .ok_or_else(|| invalid("Missing ring centre"))?
                };
                Ok((
                    i,
                    P::from(start.position),
                    P::from(self.atom(b.b)?.position),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        segments.sort_by(|(i, a, b), (j, c, d)| {
            a.x.min(b.x).total_cmp(&c.x.min(d.x)).then_with(|| i.cmp(j))
        });
        let mut active: Vec<(usize, P, P)> = Vec::new();
        let mut budget = 200_000;
        let mut crossings = vec![Vec::new(); doc.bonds.len()];
        let mut in_front = vec![Vec::new(); doc.bonds.len()];
        let mut incoming = vec![0_usize; doc.bonds.len()];
        'sweep: for (i, a, b) in segments {
            active.retain(|(_, c, d)| c.x.max(d.x) >= a.x.min(b.x));
            for &(j, c, d) in &active {
                if budget == 0 {
                    break 'sweep;
                }
                budget -= 1;
                let first = doc
                    .bonds
                    .get(i)
                    .ok_or_else(|| invalid("Missing crossing bond"))?;
                let second = doc
                    .bonds
                    .get(j)
                    .ok_or_else(|| invalid("Missing crossing bond"))?;
                if first.a == second.a
                    || first.a == second.b
                    || first.b == second.a
                    || first.b == second.b
                {
                    continue;
                }
                let (ax, ay, bx, by) = (b.x - a.x, b.y - a.y, d.x - c.x, d.y - c.y);
                let det = ax * by - ay * bx;
                if det.abs() < 0.001 {
                    continue;
                }
                let (dx, dy) = (c.x - a.x, c.y - a.y);
                let t = (dx * by - dy * bx) / det;
                let u = (dx * ay - dy * ax) / det;
                if t > 0.04 && t < 0.96 && u > 0.04 && u < 0.96 {
                    let (under, over) =
                        if crate::crossings::bond_over(doc, i, t as f32, j, u as f32) {
                            (j, i)
                        } else {
                            (i, j)
                        };
                    in_front.get_mut(under).ok_or(Error::Limit)?.push(over);
                    *incoming.get_mut(over).ok_or(Error::Limit)? += 1;
                    if i < nodes.len() && j < nodes.len() {
                        crossings.get_mut(i).ok_or(Error::Limit)?.push(j);
                        crossings.get_mut(j).ok_or(Error::Limit)?.push(i);
                    }
                }
            }
            active.push((i, a, b));
        }
        if rings.is_empty() && crossings.iter().all(Vec::is_empty) {
            return Ok(());
        }
        let mut ready: BTreeSet<_> = incoming
            .iter()
            .zip(&doc.bonds)
            .enumerate()
            .filter(|(_, (n, _))| **n == 0)
            .map(|(i, (_, bond))| (bond.z_order, i))
            .collect();
        let mut ordered = Vec::new();
        while let Some((_, i)) = ready.pop_first() {
            ordered.push(i);
            for &over in in_front.get(i).ok_or(Error::Limit)? {
                let count = incoming.get_mut(over).ok_or(Error::Limit)?;
                *count = count.checked_sub(1).ok_or(Error::Limit)?;
                if *count == 0 {
                    ready.insert((doc.bonds.get(over).ok_or(Error::Limit)?.z_order, over));
                }
            }
        }
        if ordered.len() != doc.bonds.len() {
            return Err(invalid(
                "Cyclic crossing depths cannot be represented by CDX stacking order",
            ));
        }
        if middle + ordered.len() + doc.graphics.len() > 32760 {
            return Err(invalid("Too many bond layers for editable interchange"));
        }
        for n in self.tree.descendants(self.page)? {
            if let Some(z) = self.tree.get(n, "Z")? {
                let z: usize = z.parse().map_err(|_| invalid("Invalid drawing layer"))?;
                if z > middle {
                    self.tree.set(n, "Z", (z + ordered.len()).to_string())?;
                }
            }
        }
        for (rank, i) in ordered.into_iter().enumerate() {
            let z = (middle + rank).to_string();
            let Some(&n) = nodes.get(i) else {
                let face = rings.get(i - nodes.len()).ok_or(Error::Limit)?;
                for index in face.dative_bonds {
                    let node = *self.bond_nodes.get(index).ok_or(Error::Limit)?;
                    self.tree.set(node, "Z", z.clone())?;
                }
                continue;
            };
            self.tree.set(n, "Z", z)?;
            let crossing = crossings
                .get(i)
                .ok_or_else(|| invalid("Missing crossing list"))?;
            if !crossing.is_empty() {
                let ids = crossing
                    .iter()
                    .map(|j| {
                        self.tree.value(
                            *nodes
                                .get(*j)
                                .ok_or_else(|| invalid("Missing crossing node"))?,
                            "id",
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                self.tree.set(n, "CrossingBonds", ids.join(" "))?;
            }
        }
        Ok(())
    }
    pub(super) fn groups(&mut self) -> Result<()> {
        let doc = self.doc;
        if doc.groups.is_empty() && !self.split_fragments {
            return Ok(());
        }
        let sets: Vec<HashSet<_>> = doc
            .groups
            .iter()
            .map(|g| g.members.iter().copied().collect())
            .collect();
        // Attachment targets share a drawing fragment with their point even
        // though the target membership is not a chemical bond.
        let edge_count = crate::attachments::edges(doc).count();
        self.spend(edge_count)?;
        for set in &sets {
            self.spend(edge_count)?;
            if crate::attachments::edges(doc).any(|(a, b)| set.contains(&a) != set.contains(&b)) {
                return Err(invalid(
                    "A group cuts through a molecule; group the whole molecule before editable export",
                ));
            }
        }
        let stereo_edges = stereo_edges(doc);
        if sets.iter().any(|set| {
            stereo_edges
                .iter()
                .any(|(a, b)| set.contains(a) != set.contains(b))
        }) {
            return Err(invalid(
                "A stereo group spans molecules that are grouped apart; group them together before editable export",
            ));
        }
        let fragments = Fragments::new(doc, stereo_edges);
        let indices = &fragments.indices;
        let xml_indices = indices
            .iter()
            .map(|(&atom, &index)| Ok((self.atom_xml(atom)?, index)))
            .collect::<Result<HashMap<_, _>>>()?;
        let children = self.tree.node(self.fragment)?.children.clone();
        let mut by_component = vec![Vec::new(); fragments.components.len()];
        for n in children {
            self.spend(1)?;
            let el = self.tree.node(n)?;
            let component = self
                .atom_artwork
                .get(&n)
                .and_then(|id| indices.get(id))
                .copied()
                .or(match el.tag {
                    "n" => self
                        .tree
                        .get(n, "id")?
                        .and_then(|id| xml_indices.get(id))
                        .copied(),
                    "b" => self
                        .tree
                        .get(n, "B")?
                        .and_then(|id| xml_indices.get(id))
                        .copied(),
                    "graphic" => el.children.iter().find_map(|&k| {
                        self.tree.node(k).ok().filter(|n| n.tag == "represent")?;
                        self.tree
                            .get(k, "object")
                            .ok()
                            .flatten()
                            .and_then(|id| xml_indices.get(id))
                            .copied()
                    }),
                    _ => None,
                });
            if let Some(index) = component {
                by_component.get_mut(index).ok_or(Error::Limit)?.push(n);
            }
        }
        // Detach moved children together instead of scanning the shrinking
        // original fragment once for every disconnected component.
        let moved: HashSet<_> = by_component.iter().skip(1).flatten().copied().collect();
        self.tree
            .node_mut(self.fragment)?
            .children
            .retain(|n| !moved.contains(n));
        for &n in &moved {
            self.tree.node_mut(n)?.parent = None;
        }
        let mut targets = Vec::with_capacity(by_component.len());
        for (index, children) in by_component.into_iter().enumerate() {
            let target = if index == 0 {
                self.fragment
            } else {
                let id = self.id()?;
                let z = self.tree.value(self.fragment, "Z")?;
                self.tree
                    .add(Some(self.page), "fragment", [("id", id), ("Z", z)])?
            };
            for n in children {
                if target != self.fragment {
                    self.tree.attach(target, n)?;
                }
            }
            targets.push(target);
        }
        for (id, n) in &mut self.objects {
            if let Some(&index) = indices.get(id) {
                *n = *targets.get(index).ok_or(Error::Limit)?;
            }
        }
        let mut containers = Vec::new();
        for g in &doc.groups {
            let id = self.id()?;
            containers.push(self.tree.add(
                None,
                "group",
                [("id", id), ("Integral", yes(g.integral).into())],
            )?);
        }
        for (i, set) in sets.iter().enumerate() {
            self.spend(sets.iter().map(HashSet::len).sum())?;
            let parent = sets
                .iter()
                .enumerate()
                .filter(|(_, other)| other.len() > set.len() && set.is_subset(other))
                .min_by_key(|(_, other)| other.len())
                .and_then(|(j, _)| containers.get(j))
                .copied()
                .unwrap_or(self.page);
            self.tree.attach(
                parent,
                *containers
                    .get(i)
                    .ok_or_else(|| invalid("Missing drawing group"))?,
            )?;
        }
        let mut moved = HashSet::new();
        for (id, n) in self.objects.clone() {
            self.spend(sets.len())?;
            let owner = sets
                .iter()
                .enumerate()
                .filter(|(_, set)| set.contains(&id))
                .min_by_key(|(_, set)| set.len())
                .map(|(i, _)| i);
            if let Some(i) = owner
                && moved.insert(n)
            {
                self.tree.attach(
                    *containers
                        .get(i)
                        .ok_or_else(|| invalid("Missing drawing group"))?,
                    n,
                )?;
            }
        }
        for n in containers {
            let values = self
                .tree
                .descendants(n)?
                .into_iter()
                .filter_map(|k| self.tree.get(k, "Z").transpose())
                .collect::<Result<Vec<_>>>()?;
            let z = values
                .iter()
                .map(|s| {
                    s.parse::<usize>()
                        .map_err(|_| invalid("Invalid drawing layer"))
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .min()
                .unwrap_or(0);
            self.tree.set(n, "Z", z.to_string())?;
        }
        Ok(())
    }
    pub(super) fn abbreviations(&mut self) -> Result<()> {
        let doc = self.doc;
        self.next = self
            .tree
            .descendants(0)?
            .iter()
            .filter_map(|&n| self.tree.get(n, "id").transpose())
            .map(|s| s.and_then(|s| s.parse::<usize>().map_err(|_| invalid("Invalid XML id"))))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .max()
            .unwrap_or(0)
            + 1;
        for group in &doc.abbreviations {
            let member_ids = group
                .members
                .iter()
                .map(|id| self.atom_xml(*id))
                .collect::<Result<HashSet<_>>>()?;
            let anchor = self.atom_node(group.anchor)?;
            let parent = self
                .tree
                .node(anchor)?
                .parent
                .ok_or_else(|| invalid("Missing abbreviation fragment"))?;
            for id in &group.members {
                let atom = self.atom(*id)?;
                let n = self.atom_node(*id)?;
                if self.tree.node(n)?.parent != Some(parent) {
                    return Err(invalid("Abbreviation crosses drawing fragments"));
                }
                if !atom.marks.is_empty() || atom.display.number.is_some() {
                    return Err(invalid(
                        "Expand abbreviations with attached marks or atom numbers before editable export",
                    ));
                }
            }
            let mut internal = Vec::new();
            let mut external = Vec::new();
            for &n in &self.tree.node(parent)?.children {
                if self.tree.node(n)?.tag != "b" {
                    continue;
                }
                let a = self
                    .tree
                    .get(n, "B")?
                    .is_some_and(|s| member_ids.contains(s));
                let b = self
                    .tree
                    .get(n, "E")?
                    .is_some_and(|s| member_ids.contains(s));
                if a && b {
                    internal.push(n);
                } else if a != b {
                    external.push((n, self.tree.value(n, if a { "B" } else { "E" })?));
                }
            }
            // Pair the N-side attachment before the C-side attachment even
            // when the document's bonds were created in the opposite order.
            let anchor_id = self.tree.value(anchor, "id")?;
            external.sort_by_key(|(_, target)| target != &anchor_id);
            let id = self.id()?;
            let position = self.tree.value(anchor, "p")?;
            let z = self.tree.get(anchor, "Z")?.unwrap_or("0").to_owned();
            let outer = self.tree.add(
                Some(parent),
                "n",
                [
                    ("id", id),
                    ("p", position.clone()),
                    (
                        "NodeType",
                        if group.exit.is_some() {
                            "Nickname"
                        } else {
                            "Fragment"
                        }
                        .into(),
                    ),
                    ("Z", z),
                ],
            )?;
            if let Some(color) = group.highlight {
                let color = self.color(color)?;
                self.tree.set(outer, "highlightColor", color)?;
            }
            let id = self.id()?;
            let inner = self.tree.add(Some(outer), "fragment", [("id", id)])?;
            for id in &group.members {
                self.tree.attach(inner, self.atom_node(*id)?)?;
            }
            for n in internal {
                self.tree.attach(inner, n)?;
            }
            let mut left = false;
            let mut connection_ids = Vec::new();
            let mut bond_ids = Vec::new();
            for (bond, target) in &external {
                let bond = *bond;
                let side = if self
                    .tree
                    .get(bond, "B")?
                    .is_some_and(|s| member_ids.contains(s))
                {
                    "B"
                } else {
                    "E"
                };
                let other = if side == "B" { "E" } else { "B" };
                let other_id = self.tree.value(bond, other)?;
                let other_node = self
                    .tree
                    .descendants(0)?
                    .into_iter()
                    .find(|&n| {
                        self.tree.node(n).is_ok_and(|n| n.tag == "n")
                            && self
                                .tree
                                .get(n, "id")
                                .is_ok_and(|id| id == Some(other_id.as_str()))
                    })
                    .ok_or_else(|| invalid("Missing outside abbreviation atom"))?;
                let other_p = self.tree.value(other_node, "p")?;
                let first = |s: &str| -> Result<f64> {
                    s.split_whitespace()
                        .next()
                        .ok_or_else(|| invalid("Missing abbreviation position"))?
                        .parse()
                        .map_err(|_| invalid("Invalid abbreviation position"))
                };
                left = first(&other_p)? > first(&position)? + 0.01;
                let connection = self.id()?;
                self.tree.add(
                    Some(inner),
                    "n",
                    [
                        ("id", connection.clone()),
                        ("p", other_p),
                        ("NodeType", "ExternalConnectionPoint".into()),
                    ],
                )?;
                let id = self.id()?;
                let order = self.tree.get(bond, "Order")?.unwrap_or("1").to_owned();
                self.tree.add(
                    Some(inner),
                    "b",
                    [
                        ("id", id),
                        ("B", connection.clone()),
                        ("E", target.clone()),
                        ("Order", order),
                    ],
                )?;
                connection_ids.push(connection);
                bond_ids.push(self.tree.value(bond, "id")?);
                self.tree.set(bond, side, self.tree.value(outer, "id")?)?;
            }
            if !connection_ids.is_empty() {
                self.tree
                    .set(inner, "ConnectionOrder", connection_ids.join(" "))?;
                self.tree.set(outer, "BondOrdering", bond_ids.join(" "))?;
            }
            let mut style = group.text_style(self.doc);
            let original = self
                .atom_indices
                .get(&group.anchor)
                .and_then(|&index| self.original.atoms.get(index))
                .filter(|atom| atom.id == group.anchor)
                .ok_or_else(|| invalid("Missing original abbreviation anchor"))?;
            // The label's paint can differ from its hidden anchor's halo.
            // Store each foreground independently for editable exchange and
            // ReShiki expansion; explicit user foregrounds take priority.
            style.color = crate::palette::Color::Custom(
                self.original
                    .canvas_theme
                    .color(crate::canvas_theme::atom_color(self.original, original)),
            );
            style.formula = true;
            style.script = crate::typography::Script::Normal;
            let mut attributes = vec![
                ("p", position),
                (
                    "LabelAlignment",
                    if group.alignment.is_auto() {
                        if external.len() > 1 {
                            "Auto"
                        } else if left {
                            "Right"
                        } else {
                            "Left"
                        }
                    } else {
                        group.alignment.cdxml()
                    }
                    .into(),
                ),
            ];
            if !group.alignment.is_auto() {
                attributes.push(("LabelJustification", group.alignment.cdxml().into()));
                // ChemDraw 26 keeps an explicit choice only with the node's
                // LabelDisplay; without it, paste lays the label out again.
                self.tree
                    .set(outer, "LabelDisplay", group.alignment.cdxml())?;
            }
            self.text(
                outer,
                &group.label,
                &TextFormat {
                    style,
                    ..Default::default()
                },
                attributes,
            )?;
        }
        Ok(())
    }
}
