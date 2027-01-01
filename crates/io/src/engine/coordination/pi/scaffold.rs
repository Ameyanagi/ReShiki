//! Collapse metal contacts into a skeleton. A direct bond and one or more
//! shared donors occupy one edge, even when the direct bond is absent.
//! The skeleton is only a drawing aid. Only input bonds are ever drawn.
use super::super::{
    carbon, heading, install, molecular,
    quality::{self, Quality},
    ranking, turns,
};
use super::{
    Document, Neighbors, Point, Positions,
    clusters::{Bridge, Site},
    polar,
};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::{FRAC_PI_2, PI, TAU},
};

mod arms;
mod network;

pub(super) use arms::Link;

struct Edge<'a> {
    ends: [u64; 2],
    bonded: bool,
    donors: Vec<&'a Bridge>,
}

struct Scaffold<'a> {
    doc: &'a Document,
    center: Point,
    ranks: HashMap<u64, u32>,
    arms: HashMap<u64, Vec<arms::Arm>>,
    tails: HashMap<u64, arms::Arm>,
}

pub(super) fn arrange(
    doc: &Document,
    mut sites: Vec<Site>,
    mut bridges: Vec<Bridge>,
    adj: &Neighbors,
    center: Point,
) -> Option<Positions> {
    // Canonical tie breaking uses the complete chemical graph. Atom maps,
    // coordinates and isotope labels are not directions in a drawing.
    let m = molecular::prepare(doc).ok()?;
    let ranks = ranking::rank_cached(
        &m.state.graph,
        &m.state.rings.atoms,
        &m.state.metadata,
        ranking::Options {
            include_maps: false,
            include_isotopes: false,
            ..Default::default()
        },
        &m.state.valences,
    )
    .ok()?;
    let ranks: HashMap<_, _> = m.ids.into_iter().zip(ranks).collect();
    // A linker may bind through different atoms at its two ends.
    // Contract it for solving the metal polygon, retaining the ordered
    // path so both the bonds and their direction remain explicit.
    let terminals: HashMap<_, _> = sites
        .iter()
        .flat_map(|s| s.terminal.iter().map(move |&id| (id, s.id)))
        .collect();
    let mut spanned = HashSet::new();
    let mut seen = HashSet::<u64>::new();
    for site in &sites {
        for &start in &site.terminal {
            if seen.contains(&start) || !adj.contains_key(&start) {
                continue;
            }
            let atoms = arms::connected(adj, start);
            seen.extend(&atoms);
            let mut donors = atoms.iter().filter(|id| terminals.contains_key(id));
            let (Some(&a), Some(&b), None) = (donors.next(), donors.next(), donors.next()) else {
                continue;
            };
            let (start, end) = if (ranks.get(&a)?, a) < (ranks.get(&b)?, b) {
                (a, b)
            } else {
                (b, a)
            };
            let metals = vec![*terminals.get(&start)?, *terminals.get(&end)?];
            if metals.first() == metals.last() {
                continue;
            }
            let link = Link::new(doc, &atoms, start, end)?;
            bridges.push(Bridge {
                id: start,
                metals,
                link: Some(link),
            });
            spanned.extend([start, end]);
        }
    }
    for s in &mut sites {
        s.terminal.retain(|id| !spanned.contains(id));
    }
    let faces: Vec<_> = crate::scene::grouped_cp_rings(doc).collect();
    let contacts = crate::scene::pi_contacts(doc);
    let mut arms = HashMap::new();
    let mut tails = HashMap::new();
    for s in &sites {
        arms.insert(s.id, arms::collect(doc, s, adj, &faces, &contacts, &ranks)?);
    }
    for b in bridges
        .iter()
        .filter(|b| b.link.is_none() && adj.contains_key(&b.id))
    {
        tails.insert(b.id, arms::Arm::bridge(doc, adj, b.id)?);
    }
    // A chain attached at both ends is never two independent branches.
    // The fragments must partition the input, even for mixed bond types.
    let core: Vec<_> = sites
        .iter()
        .map(|s| s.id)
        .chain(bridges.iter().filter(|b| b.link.is_none()).map(|b| b.id))
        .collect();
    let mut covered: HashSet<_> = core.iter().copied().collect();
    for link in bridges.iter().filter_map(|b| b.link.as_ref()) {
        if !link.shape.keys().all(|&id| covered.insert(id)) {
            return None;
        }
    }
    for arm in arms.values().flatten().chain(tails.values()) {
        if !arm.atoms().all(|id| covered.insert(id)) {
            return None;
        }
    }
    if covered.len() != doc.atoms.len() {
        return None;
    }
    let layout = Scaffold {
        doc,
        center,
        ranks,
        arms,
        tails,
    };
    let flat = layout.regular(&sites, &bridges);
    // The spring view moves single sites independently. A covalent
    // linker must keep its shape even when no regular projection fits.
    if bridges.iter().any(|b| b.link.is_some())
        || flat.as_ref().is_some_and(|(quality, _)| quality.readable())
    {
        return flat.map(|(_, points)| points);
    }
    // A path may not reach the other end of a cap. A polygon may leave
    // too little space inside. Try a full projection in both cases.
    let projected = network::views(&layout, core);
    match (flat, projected) {
        (Some((before, points)), Some(other)) if before <= layout.quality(&other)? => Some(points),
        (_, Some(other)) => Some(other),
        (flat, None) => flat.map(|(_, points)| points),
    }
}

impl Scaffold<'_> {
    fn quality(&self, points: &Positions) -> Option<Quality> {
        let mut trial = self.doc.clone();
        install(&mut trial, points).then_some(())?;
        carbon::align(&mut trial);
        Some(quality::measure(&trial))
    }

    fn regular(&self, sites: &[Site], bridges: &[Bridge]) -> Option<(Quality, Positions)> {
        let doc = self.doc;
        let ranks = &self.ranks;
        let center = self.center;
        let tails = &self.tails;
        let mut edges = Vec::new();
        for (i, a) in sites.iter().enumerate() {
            for b in sites.iter().skip(i + 1) {
                let bonded = doc.bond_between(a.id, b.id).is_some();
                let donors: Vec<_> = bridges
                    .iter()
                    .filter(|e| {
                        e.metals.len() == 2 && e.metals.contains(&a.id) && e.metals.contains(&b.id)
                    })
                    .collect();
                if bonded || !donors.is_empty() {
                    edges.push(Edge {
                        ends: [a.id, b.id],
                        bonded,
                        donors,
                    });
                }
            }
        }
        let links = |i| edges.iter().filter(move |e| e.ends.contains(&i));
        let caps: Vec<_> = bridges.iter().filter(|b| b.metals.len() > 2).collect();
        if sites
            .iter()
            .any(|m| !(1..=2).contains(&links(m.id).count()))
            || caps.len() > 2
            || caps
                .iter()
                .any(|b| b.metals.len() != sites.len() || tails.contains_key(&b.id))
        {
            return None;
        }
        let first = sites
            .iter()
            .min_by_key(|m| (links(m.id).count(), ranks.get(&m.id)))?
            .id;
        let cycle = links(first).count() == 2;
        if !cycle && !caps.is_empty() {
            return None;
        }
        let mut path = vec![first];
        while path.len() < sites.len() {
            let next = links(*path.last()?)
                .flat_map(|e| e.ends)
                .filter(|i| !path.contains(i))
                .min_by_key(|i| ranks.get(i))?;
            path.push(next);
        }
        for edge in &mut edges {
            // Leave the inner slot for a bridge that can face out through
            // the empty axis, even if its substituents are longer.
            let pair = cycle && !edge.bonded && edge.donors.len() == 2;
            edge.donors.sort_by_key(|bridge| {
                let (outer, reach, width) = if let Some(link) = &bridge.link {
                    // Prefer the larger outward footprint. A wide inner
                    // layer forces both outer contacts around its corners.
                    let outer = link.bent || (pair && link.overhang() > 0.);
                    let (reach, width) = link
                        .shape
                        .values()
                        .fold((0_f32, 0_f32), |(r, w), p| (r.max(p.y), w.max(p.x.abs())));
                    (outer, reach, width)
                } else {
                    (
                        false,
                        tails.get(&bridge.id).map_or(0., arms::Arm::extent),
                        0.,
                    )
                };
                // Rotation introduces tiny differences between identical
                // bridges. Compare to a thousandth of a bond, then use rank.
                let descending = |x: f32| -(x * 1000.).round() as i32;
                (
                    !outer,
                    descending(reach),
                    descending(width),
                    ranks.get(&bridge.id),
                )
            });
        }
        let n = path.len() as f32;
        let span = bridges
            .iter()
            .filter_map(|b| b.link.as_ref().map(|l| l.gap))
            .fold(0., f32::max);
        let count = edges.iter().map(|e| e.donors.len()).max()?;
        let length = doc.drawing_style.bond_length_world;
        let view = crate::scene::label_view(doc);
        let mut best = None;
        let mut lowest = None;
        for (scale, spread, reverse) in [
            (1., 1., false),
            (1., 1., true),
            (1.2, 1.16, false),
            (1.42, 1.3, true),
        ] {
            let mut points = Positions::new();
            let mut gap = if n == 2. {
                if count == 0 {
                    2.44
                } else {
                    2.6 + 0.32 * count as f32
                }
            } else {
                3.65 + 0.48 * count as f32
            } * scale;
            gap = gap.max(span * scale);
            let mut profiles = Vec::new();
            for edge in &edges {
                let (profile, support) = edge.profile(tails, cycle, scale)?;
                gap = gap.max(support);
                profiles.push(profile);
            }
            // A bridge can extend into the centre even when its donors
            // sit on the metal axis. A lone inward edge can use the centre.
            let inward = profiles
                .iter()
                .filter(|points| points.values().any(|p| p.y < -0.0001))
                .count();
            if cycle && inward > 0 && inward + caps.len() > 1 {
                let (sin, cos) = (PI / n).sin_cos();
                // Distance from (x,y) to the nearer radial boundary
                // of this edge is (gap/2 - |x|) cos + y sin.
                for p in profiles.iter().flat_map(|profile| profile.values()) {
                    let half = p.x.abs() + (0.68 * scale - p.y * sin) / cos;
                    gap = gap.max(2. * half);
                    if !caps.is_empty() {
                        gap = gap.max(2. * (1.65 * scale - p.y) * sin / cos);
                    }
                }
            }
            for (i, &id) in path.iter().enumerate() {
                let point = if cycle {
                    polar(
                        Point::default(),
                        gap / (2. * (PI / n).sin()),
                        i as f32 * TAU / n - FRAC_PI_2,
                    )
                } else {
                    Point::new((i as f32 - (n - 1.) / 2.) * gap, 0.)
                };
                points.insert(id, point);
            }
            for (edge, profile) in edges.iter().zip(profiles) {
                let j = path.iter().position(|m| edge.ends.contains(m))?;
                let [a, b] = edge.ends;
                let (p, q) = (*points.get(&a)?, *points.get(&b)?);
                let mid = p.lerp(q, 0.5);
                let normal = if cycle {
                    heading(Point::default(), mid)
                } else if (j % 2 == 0) ^ reverse {
                    -FRAC_PI_2
                } else {
                    FRAC_PI_2
                };
                let axis = heading(p, q);
                for (id, local) in profile {
                    let at = polar(polar(mid, local.x, axis), local.y, normal);
                    points.insert(id, at);
                }
            }
            for (i, b) in caps.iter().enumerate() {
                points.insert(
                    b.id,
                    Point::new((i as f32 - (caps.len() - 1) as f32 / 2.) * 1.85, 0.),
                );
            }
            for (id, ligands) in &self.arms {
                let p = *points.get(id)?;
                let mut rays = Vec::new();
                for e in edges.iter().filter(|e| e.ends.contains(id)) {
                    if e.bonded {
                        let other = e.ends.iter().find(|&v| v != id)?;
                        rays.push(heading(p, *points.get(other)?));
                    }
                    for bridge in &e.donors {
                        let donor = if bridge.metals.first() == Some(id) {
                            &bridge.id
                        } else {
                            bridge.link.as_ref().map_or(&bridge.id, |l| &l.end)
                        };
                        rays.push(heading(p, *points.get(donor)?));
                    }
                }
                for cap in &caps {
                    rays.push(heading(p, *points.get(&cap.id)?));
                }
                let outside = (cycle || edges.iter().filter(|e| e.ends.contains(id)).count() == 1)
                    .then(|| heading(Point::default(), p));
                arms::place(&mut points, p, rays, outside, ligands, spread, reverse)?;
            }
            if points.len() != doc.atoms.len() {
                return None;
            }
            for p in points.values_mut() {
                *p = center.offset(p.x * length, p.y * length);
            }
            let distance = turns::cost(&view, &points);
            let score = self.quality(&points)?;
            let rank = (score, distance);
            if lowest.is_none_or(|cost| rank < cost) {
                best = Some((score, points));
                lowest = Some(rank);
                if score.clear() && distance == 0 {
                    break;
                }
            }
        }
        best
    }
}

impl Edge<'_> {
    // Project the bridges before fixing the metal separation. Local x
    // runs along the edge, and positive y points out of the polygon.
    fn profile(
        &self,
        tails: &HashMap<u64, arms::Arm>,
        cycle: bool,
        scale: f32,
    ) -> Option<(Positions, f32)> {
        let mut points = Positions::new();
        let mut half = 0_f32;
        let n = self.donors.len();
        let middle = n % 2 == 1
            && !self.bonded
            && !self.donors.last()?.link.as_ref().is_some_and(|l| l.bent);
        // With no metal bond a one-sided inner bridge can face outward
        // through the empty axis, keeping its substituents out of the centre.
        let parallel = cycle
            && n == 2
            && !self.bonded
            && self
                .donors
                .last()?
                .link
                .as_ref()
                .is_some_and(|l| l.overhang() == 0.);
        // Work from the axis outward. Reserve the full depth of both
        // neighbours, including substituents behind their donor axis.
        for (i, bridge) in self.donors.iter().enumerate().rev() {
            let top = i % 2 == 0;
            let side = if top { 1. } else { -1. };
            let direction = if parallel { 1. } else { side };
            let back = bridge.link.as_ref().map_or(0., Link::overhang);
            let used = points.values().map(|p| side * p.y).fold(0., f32::max);
            let mut y = if middle && i + 1 == n {
                0.
            } else if top && parallel {
                (1.43 * scale).max(used + 1.1 * scale) + back
            } else {
                let step = if i + 2 < n {
                    if bridge.link.is_some() { 1.86 } else { 1.38 }
                } else if n >= 3 && back == 0. {
                    if middle { 1.58 } else { 0.82 }
                } else if cycle && !top && (parallel || bridge.link.is_none()) {
                    0.92
                } else {
                    1.43
                };
                side * (used + step * scale + back)
            };
            // Keep the line from the metal to this donor outside
            // all earlier layers. Working on one side of the edge,
            // the donor is at (r, h) and the metal at (half, 0).
            if y != 0. {
                let r = match &bridge.link {
                    Some(link) => link.shape.get(&bridge.id)?.x.abs(),
                    None => 0.,
                };
                // For a padded corner at (r + x, k), clearance requires
                // half >= r + h*x/(h-k). The sum of this bound and h
                // is smallest at h = k + sqrt(k*x) for that corner.
                let corners = points.values().filter_map(|p| {
                    let x = p.x.abs() + 0.5 - r;
                    let k = side * p.y + 0.5;
                    (x > 0. && k > 0.).then_some((x, k))
                });
                let mut h = y.abs();
                for (x, k) in corners.clone() {
                    h = h.max(k + (k * x).sqrt());
                }
                y = side * h;
                for (x, k) in corners {
                    half = half.max(r + h * x / (h - k));
                }
            }
            if let Some(link) = &bridge.link {
                let axis = if bridge.metals.first() == self.ends.first() {
                    1.
                } else {
                    -1.
                };
                for (&atom, p) in &link.shape {
                    points.insert(atom, Point::new(axis * p.x, y + direction * p.y));
                }
            } else {
                let at = Point::new(0., y);
                points.insert(bridge.id, at);
                if let Some(branch) = tails.get(&bridge.id) {
                    branch.draw(&mut points, at, direction * FRAC_PI_2)?;
                }
            }
        }
        Some((points, 2. * half))
    }
}
