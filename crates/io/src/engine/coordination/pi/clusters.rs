//! Project shared donors from the connectivity of the whole metal core.
//! Construction uses units of one drawing bond. The caller accepts a
//! projection only when every atom in the component has a position.
use super::{Atom, Document, Neighbors, Point, Positions, polar};
use crate::attachments::cp;
use std::{collections::HashMap, f32::consts::PI};

pub(super) struct Site {
    pub(super) id: u64,
    pub(super) terminal: Vec<u64>,
}

pub(super) struct Bridge {
    pub(super) id: u64,
    pub(super) metals: Vec<u64>,
    pub(super) link: Option<super::scaffold::Link>,
}

struct Projection<'a> {
    doc: &'a Document,
    adj: &'a Neighbors,
    points: Positions,
}

pub(super) fn arrange(
    doc: &Document,
    metals: &[&Atom],
    contacts: &HashMap<u64, Vec<u64>>,
    adj: &Neighbors,
) -> Option<Positions> {
    let mut sites = Vec::new();
    let mut bridges = Vec::new();
    let mut center = Point::default();
    let mut edges = 0;
    for (index, m) in metals.iter().enumerate() {
        let mut terminal = Vec::new();
        for &id in contacts.get(&m.id).into_iter().flatten() {
            let bound: Vec<_> = metals
                .iter()
                .filter(|x| contacts.get(&x.id).is_some_and(|ds| ds.contains(&id)))
                .map(|x| x.id)
                .collect();
            if bound.len() == 1 {
                terminal.push(id);
            } else if bound.first() == Some(&m.id) {
                bridges.push(Bridge {
                    id,
                    metals: bound,
                    link: None,
                });
            }
        }
        edges += metals
            .iter()
            .take(index)
            .filter(|n| doc.bond_between(n.id, m.id).is_some())
            .count();
        center = center.lerp(m.position, 1. / (index + 1) as f32);
        sites.push(Site { id: m.id, terminal });
    }
    sites.sort_by_key(|m| m.terminal.len());
    bridges.sort_by_key(|b| b.metals.len());
    let mut view = Projection {
        doc,
        adj,
        points: Positions::with_capacity(doc.atoms.len()),
    };
    // A regular cage has a conventional view with consistent depth.
    // Irregular cages share the full projection search with other cores.
    let projected = match sites.as_slice() {
        [a, b, c, d] if edges == 6 => view.tetrahedron([a, b, c, d], &bridges),
        [a, b, c, d] if edges == 0 && bridges.len() == 4 => view.cubane([a, b, c, d], &bridges),
        [_, _, _, _, _, _] if edges == 12 => view.octahedron(&sites, &bridges),
        _ => None,
    };
    if projected.is_none() || view.points.len() != doc.atoms.len() {
        return super::scaffold::arrange(doc, sites, bridges, adj, center);
    }
    let length = doc.drawing_style.bond_length_world;
    for p in view.points.values_mut() {
        *p = center.offset(p.x * length, p.y * length);
    }
    Some(view.points)
}

impl Projection<'_> {
    fn put(&mut self, id: u64, p: Point) -> Option<()> {
        self.points.insert(id, p).is_none().then_some(())
    }

    // A bridge can be a single atom or a carbonyl with an exposed oxygen.
    fn place(&mut self, id: u64, pt: Point, angle: f32) -> Option<()> {
        self.put(id, pt)?;
        if let Some(bonds) = self.adj.get(&id) {
            let &[(tail, 3)] = bonds.as_slice() else {
                return None;
            };
            if self.adj.get(&tail)?.len() != 1 {
                return None;
            }
            self.put(tail, polar(pt, 1.5, angle))?;
        }
        Some(())
    }

    fn terminal(&mut self, id: u64, pt: Point, axis: f32, bend: f32) -> Option<()> {
        // Keep a thiolate's whole pendant group together. Rotate it from
        // the S–C bond, not around an arbitrary carbon of an attached ring.
        if self.doc.atom(id)?.element == "S"
            && let Some(&[(carbon, 1)]) = self.adj.get(&id).map(Vec::as_slice)
            && self.doc.atom(carbon)?.element == "C"
        {
            let links = self
                .adj
                .iter()
                .map(|(&k, v)| (k, v.iter().map(|e| e.0).collect()))
                .collect();
            let scale = self.doc.drawing_style.bond_length_world;
            let current = self
                .doc
                .atoms
                .iter()
                .map(|a| (a.id, Point::new(a.position.x / scale, a.position.y / scale)))
                .collect();
            for (atom, p) in super::super::branches::spread(
                &links,
                &current,
                id,
                pt,
                1.,
                &[axis + bend.to_radians()],
                None,
            )? {
                self.put(atom, p)?;
            }
            Some(())
        } else {
            self.place(id, pt, axis)
        }
    }

    fn fan(&mut self, m: &Site, p: Point, axis: f32, step: f32) -> Option<()> {
        self.put(m.id, p)?;
        for (i, &id) in m.terminal.iter().enumerate() {
            let angle =
                axis + (i as f32 - (m.terminal.len() as f32 - 1.) * 0.5) * step.to_radians();
            self.terminal(
                id,
                polar(p, 2., angle),
                angle,
                if angle < axis { -58. } else { 58. },
            )?;
        }
        Some(())
    }

    fn face(&mut self, cp: &cp::CpRing, p: Point, axis: f32, reach: f32) -> Option<()> {
        self.put(cp.metal, p)?;
        let vertices = super::super::cp::projected_ring(polar(p, reach, axis), axis, 1.);
        // A single substituent faces outwards, whichever carbon came first.
        let slots = super::super::cp::substituent_slots(&cp.substituents, 0, 1)?;
        for ((c, branch), slot) in cp.ring.into_iter().zip(&cp.substituents).zip(slots) {
            let &(pos, dir) = vertices.get(slot)?;
            self.put(c, pos)?;
            match branch.as_slice() {
                [] => (),
                &[root] if self.adj.get(&root)?.len() == 1 => {
                    self.put(root, polar(pos, 1., dir))?
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn cubane(&mut self, sites: [&Site; 4], bridges: &[Bridge]) -> Option<()> {
        // Two offset squares. Exactly one metal is opposite each triply
        // bridging atom. The inside metal's ligand exits through the front.
        let corners = [
            (-2.95, -0.95, 203., 2., -58.),
            (1.2, 2.55, 36., 2., -58.),
            (-1.2, 0.95, 100., 2.92, 56.),
            (2.95, -2.55, -39., 2., -58.),
        ];
        let faces = cp::recognize(self.doc);
        let mut vertices = Vec::new();
        for m in sites {
            let ligand = match m.terminal.as_slice() {
                &[id] => id,
                [_, _, _, _, _] if faces.iter().any(|face| face.metal == m.id) => {
                    *m.terminal.first()?
                }
                _ => return None,
            };
            let bridge = bridges
                .iter()
                .find(|b| b.metals.len() == 3 && !b.metals.contains(&m.id))?;
            if self.adj.contains_key(&bridge.id) {
                return None;
            }
            vertices.push((m.id, bridge.id, ligand));
        }
        // A flat drawing breaks the earlier stroke at each crossing.
        // Choose a view where the same square is in front at both
        // crossings. Prefer to bring its terminal ligand forward too.
        let mut order: [_; 4] = vertices.try_into().ok()?;
        let mut view = None;
        let mut reverse = None;
        let edge = |a, b| self.doc.bond_between(a, b).map(|(i, _)| i);
        'faces: for _ in 0..4 {
            let [u, v, front, w] = order;
            for (a, b, back) in [(u, v, w), (v, w, u), (w, u, v)] {
                let above = |i, j| crate::crossings::bond_over(self.doc, i, 0.5, j, 0.5);
                let first = above(edge(front.0, b.1)?, edge(a.0, front.1)?);
                let second = above(edge(front.0, a.1)?, edge(b.0, front.1)?);
                if !first && !second {
                    reverse = Some([a, b, front, back]);
                }
                if first && second {
                    view = Some([a, b, front, back]);
                    if edge(front.0, front.2)? > edge(b.0, back.1)? {
                        break 'faces;
                    }
                    if edge(front.0, front.2)? > edge(a.0, back.1)? {
                        view = Some([b, a, front, back]);
                        break 'faces;
                    }
                }
            }
            order.rotate_left(1);
        }
        for ((metal, opposite, id), (x, y, angle, len, bend)) in
            view.or(reverse)?.into_iter().zip(corners)
        {
            let origin = Point::new(x, y);
            let axis = f32::to_radians(angle);
            self.put(opposite, Point::new(-x, -y))?;
            if let Some(face) = faces.iter().find(|cp| cp.metal == metal) {
                self.face(face, origin, axis, if len > 2. { 3.84 } else { 2.1 })?;
            } else {
                self.put(metal, origin)?;
                self.terminal(id, polar(origin, len, axis), axis, bend)?;
            }
        }
        Some(())
    }

    fn tetrahedron(&mut self, sites: [&Site; 4], bridges: &[Bridge]) -> Option<()> {
        match (sites.map(|m| m.terminal.len()), bridges) {
            ([3, 3, 3, 3], []) => {
                for (m, a) in sites.into_iter().zip([-90_f32, 0., 90., 180.]) {
                    let angle = a.to_radians();
                    self.fan(m, polar(Point::default(), 2.28, angle), angle, 60.)?;
                }
            }
            ([2, 2, 2, 3], [_, _, _]) => {
                // Project the unbridged apex inside the basal triangle.
                // Turn its carbonyls clear of all three metal spokes.
                let [a, b, c, apex] = sites;
                if bridges
                    .iter()
                    .any(|b| b.metals.len() != 2 || b.metals.contains(&apex.id))
                {
                    return None;
                }
                self.fan(apex, Point::default(), 8_f32.to_radians(), 120.)?;
                for (m, deg) in [a, b, c].into_iter().zip([-90_f32, 30., 150.]) {
                    let angle = deg.to_radians();
                    self.fan(m, polar(Point::default(), 6.9, angle), angle, 66.)?;
                    let b = bridges.iter().find(|b| !b.metals.contains(&m.id))?;
                    self.place(b.id, polar(Point::default(), 5.35, angle + PI), angle + PI)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn octahedron(&mut self, sites: &[Site], bridges: &[Bridge]) -> Option<()> {
        // Each vertex has a unique opposite metal. A face chooses one
        // metal from each of the three opposite pairs.
        let doc = self.doc;
        let find = |id| sites.iter().find(|m| m.id == id);
        let opposite = |id| {
            let mut choices = sites
                .iter()
                .filter(|m| m.id != id && doc.bond_between(id, m.id).is_none());
            let only = choices.next()?;
            choices.next().is_none().then_some(only)
        };
        let cap = |ids: [u64; 3]| {
            bridges
                .iter()
                .find(|b| ids.iter().all(|id| b.metals.contains(id)))
        };
        if bridges.iter().any(|b| b.metals.len() != 3) {
            return None;
        }
        let inner = bridges.first()?;
        let &[u, v, w] = inner.metals.as_slice() else {
            return None;
        };
        let [a, b, c] = [find(u)?, find(v)?, find(w)?];
        let [x, y, z] = [opposite(u)?, opposite(v)?, opposite(w)?];
        if bridges.len() == 4 && sites.iter().all(|m| m.terminal.len() == 2) {
            // Alternating faces of an octahedral carbonyl.
            self.place(inner.id, Point::new(-0.65, 0.), 0.)?;
            for (p, q, r, s, deg) in [(a, x, y, z, 0_f32), (b, y, z, x, 120.), (c, z, x, y, 240.)] {
                let theta = deg.to_radians();
                self.fan(p, polar(Point::default(), -4.1, theta), theta + PI, 100.)?;
                self.fan(q, polar(Point::default(), 3.6, theta), theta, 48.)?;
                self.place(
                    cap([p.id, r.id, s.id])?.id,
                    polar(Point::default(), -6.1, theta),
                    theta + PI,
                )?;
            }
        } else if bridges.len() == 8 && sites.iter().all(|m| m.terminal.len() == 1) {
            // A terminal and four face caps for each axial metal. A
            // half turn maps one set onto the other. Displace the two
            // axial sites so their halide contacts remain distinct.
            for (s, axial, north, south, far_south, far_north) in
                [(1., a, b, c, y, z), (-1., x, y, z, b, c)]
            {
                let turn = if s > 0. { 0. } else { PI };
                for (m, x, y, deg) in [
                    (axial, 4.65, 0., 102_f32),
                    (north, 5.6, 3.8, 43.),
                    (south, 5.6, -3.8, -43.),
                ] {
                    self.fan(m, Point::new(x * s, y * s), turn + deg.to_radians(), 0.)?;
                }
                for (j, k, px, py) in [
                    (north, south, 7.65, 0.),
                    (far_south, far_north, 0.95, 0.),
                    (north, far_north, 0.35, 2.8),
                    (far_south, south, -3.15, -6.),
                ] {
                    let id = cap([axial.id, j.id, k.id])?.id;
                    if self.adj.contains_key(&id) {
                        return None;
                    }
                    self.put(id, Point::new(px * s, py * s))?;
                }
            }
        } else {
            return None;
        }
        Some(())
    }
}
