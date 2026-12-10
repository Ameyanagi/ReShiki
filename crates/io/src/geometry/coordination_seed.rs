//! General 3D template seeder for fixed multi-center haptic complexes
//! (`Kind::MultiCenter`) and hypervalent VSEPR / coordination polyhedra.
//!
//! Produces a physically reasonable, non-planar, clash-free starting `Model3d`
//! ready for MLIP or xTB refinement. Ring-centre anchors remain source links
//! and never become physical calculation atoms.
use super::Error;
use crate::{
    attachments::Kind,
    chemistry::ELEMENTS,
    document::Document,
    models3d::{ForceField, Hydrogen, Model3d, Placed},
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::f64::consts::{PI, TAU};

type V = [f64; 3];

/// Build a 3D starting model for any connected component containing one or
/// more fixed `Kind::MultiCenter` haptic attachments (metallocenes, half-
/// sandwiches, bent metallocenes, arene/allyl/alkene complexes, polynuclear
/// haptic clusters, or standalone haptic ligands).
///
/// Existing `Ru₂(Cp/Cp*)₂H_{2..4}` drawings continue to use the dedicated
/// [`super::metal_cluster`] template. Ordinary drawings without `MultiCenter`
/// attachments return `Ok(None)`.
pub fn starting_model(source: &Document, selection: &[u64]) -> Result<Option<Model3d>, Error> {
    if !source
        .atoms
        .iter()
        .any(|a| a.attachment == Some(Kind::MultiCenter))
    {
        return Ok(None);
    }
    if let Some(model) = super::metal_cluster::starting_model(source, selection)? {
        return Ok(Some(model));
    }
    source.validate().map_err(Error::Invalid)?;
    let selected = super::component(source, selection)?;
    if !source
        .atoms
        .iter()
        .any(|a| selected.contains(&a.id) && a.attachment == Some(Kind::MultiCenter))
    {
        return Ok(None);
    }
    build_model(source, &selected, true)
}

/// Build a 3D starting model for a coordination-metal or hypervalent VSEPR
/// complex (with or without `Kind::MultiCenter` attachments) using VSEPR /
/// d⁸ square-planar / polyhedral templates and 2D + wedge/hash hints.
///
/// Ordinary organic drawings without metals, haptic attachments, or hypervalent
/// centres return `Ok(None)` so the force-field generator handles them.
pub fn vsepr_start(source: &Document, selection: &[u64]) -> Result<Option<Model3d>, Error> {
    source.validate().map_err(Error::Invalid)?;
    let selected = super::component(source, selection)?;
    if source
        .atoms
        .iter()
        .any(|a| selected.contains(&a.id) && a.attachment == Some(Kind::MultiCenter))
    {
        if let Some(model) = super::metal_cluster::starting_model(source, selection)? {
            return Ok(Some(model));
        }
        return build_model(source, &selected, true);
    }
    build_model(source, &selected, false)
}

#[derive(Clone)]
struct HapticAnchor {
    id: u64,
    ring: Vec<u64>,
    is_cycle: bool,
    metals: Vec<u64>,
}

#[derive(Clone, Copy)]
struct EdgeInfo {
    other: u64,
    order: u8,
    /// +1.0 for wedge/bold pointing toward viewer from this atom, -1.0 for hash, 0.0 otherwise.
    depth_sign: f64,
}

#[derive(Clone, Copy)]
enum CoordSite {
    Haptic(usize),
    Atom(u64),
}

struct SeedContext<'a> {
    doc: &'a Document,
    physical: Vec<u64>,
    anchors: Vec<HapticAnchor>,
    /// Physical adjacency (excluding MultiCenter anchors).
    adj: HashMap<u64, Vec<EdgeInfo>>,
    /// Metal -> attached MultiCenter anchor indices.
    metal_anchors: HashMap<u64, Vec<usize>>,
    /// Atomic number for each physical atom.
    z_map: HashMap<u64, u8>,
    /// Folded (implicit + stored explicit_h) H count for each physical atom.
    folded_h: HashMap<u64, usize>,
    /// 2D + retained-depth hint coordinates in Å (Y-up).
    hints: HashMap<u64, V>,
}

fn build_model(
    source: &Document,
    selected: &HashSet<u64>,
    has_multicenter: bool,
) -> Result<Option<Model3d>, Error> {
    if source
        .generic
        .links
        .iter()
        .any(|l| selected.contains(&l.atom))
        || source
            .generic
            .repeats
            .iter()
            .any(|r| r.members.iter().any(|id| selected.contains(id)))
    {
        return Ok(None);
    }
    for atom in source.atoms.iter().filter(|a| selected.contains(&a.id)) {
        if atom.display.variable.is_some() {
            return Ok(None);
        }
        if atom.attachment.is_some() && atom.attachment != Some(Kind::MultiCenter) {
            return Ok(None);
        }
        if !atom.centroid.is_empty() && atom.attachment != Some(Kind::MultiCenter) {
            return Ok(None);
        }
        if atom.element == "*" && atom.attachment != Some(Kind::MultiCenter) {
            return Ok(None);
        }
        if atom.attachment == Some(Kind::MultiCenter) && atom.centroid.is_empty() {
            return Ok(None);
        }
    }

    let Some(ctx) = SeedContext::new(source, selected) else {
        return Ok(None);
    };
    if ctx.physical.is_empty() {
        return Ok(None);
    }

    // Decide primary coordination / VSEPR centers.
    let centers = ctx.coordination_centers();
    if !has_multicenter && centers.is_empty() {
        return Ok(None);
    }

    let mut positions: HashMap<u64, V> = HashMap::new();
    let mut ring_normals: HashMap<u64, V> = HashMap::new();
    let mut haptic_pairs: Vec<(u64, u64, f64)> = Vec::new();
    let mut rigid_13: Vec<(u64, u64, f64)> = Vec::new();

    if centers.is_empty() {
        // Standalone haptic ligand (no metal attached), e.g., standalone Cp from `j`.
        if let Some(anchor) = ctx.anchors.first() {
            place_haptic_fragment(
                &ctx,
                anchor,
                [0., 0., 0.],
                [0., 0., 1.],
                None,
                &mut positions,
                &mut ring_normals,
                &mut rigid_13,
            );
        } else {
            return Ok(None);
        }
    } else {
        place_coordination_skeleton(
            &ctx,
            &centers,
            &mut positions,
            &mut ring_normals,
            &mut haptic_pairs,
            &mut rigid_13,
        );
    }

    // Grow all remaining unplaced substituents, rings, and chelating bridges.
    grow_remaining_atoms(&ctx, &mut positions, &ring_normals, &mut rigid_13);

    // Place folded hydrogens for every physical atom with folded_h > 0.
    let mut folded = place_folded_hydrogens(&ctx, &positions, &ring_normals);

    // Soft steric unclash & bond-length refinement (pure Rust, fast & finite).
    unclash_and_relax(&ctx, &mut positions, &mut folded, &haptic_pairs, &rigid_13);

    // Validate finiteness and assemble `Model3d` in document order.
    let mut atoms = Vec::with_capacity(ctx.physical.len());
    for &id in &ctx.physical {
        let Some(&xyz) = positions.get(&id) else {
            return Err(Error::Coordinates("Missing seeded coordination atom"));
        };
        if !xyz.iter().all(|v| v.is_finite()) {
            return Err(Error::Coordinates("Non-finite seeded coordination atom"));
        }
        atoms.push(Placed {
            id,
            xyz: xyz.map(|v| v as f32),
        });
    }
    let mut model_hydrogens = Vec::with_capacity(folded.len());
    for (parent, xyz) in folded {
        if !xyz.iter().all(|v| v.is_finite()) {
            return Err(Error::Coordinates("Non-finite seeded hydrogen"));
        }
        model_hydrogens.push(Hydrogen {
            parent,
            xyz: xyz.map(|v| v as f32),
        });
    }

    let mut model = Model3d::new(source, atoms, model_hydrogens, ForceField::Uff);
    model.linked_atoms = model.chemistry_ids(source);
    model.seed = super::DEFAULT_SEED;
    model.coordination_guess = true;
    model.rotation = [1., 0., 0., 0.];
    let note = if has_multicenter {
        "Approximate haptic coordination starting geometry"
    } else {
        "Approximate VSEPR/coordination starting geometry"
    };
    model.notes.push(note.into());
    Ok(Some(model))
}

impl<'a> SeedContext<'a> {
    fn new(doc: &'a Document, selected: &'a HashSet<u64>) -> Option<Self> {
        let mut physical = Vec::new();
        let mut physical_set = HashSet::new();
        let mut z_map = HashMap::new();
        let mut anchor_ids = HashSet::new();
        let units = f64::from(doc.drawing_style.molecular_units_per_angstrom()).max(1e-3);
        let mut hints = HashMap::new();

        for atom in &doc.atoms {
            if !selected.contains(&atom.id) {
                continue;
            }
            hints.insert(
                atom.id,
                [
                    f64::from(atom.position.x) / units,
                    -f64::from(atom.position.y) / units,
                    f64::from(atom.depth) / units,
                ],
            );
            if atom.attachment == Some(Kind::MultiCenter) {
                anchor_ids.insert(atom.id);
                continue;
            }
            let z = atomic_number(&atom.element)?;
            if z == 0 || z > 103 {
                return None;
            }
            physical.push(atom.id);
            physical_set.insert(atom.id);
            z_map.insert(atom.id, z);
        }

        let mut adj: HashMap<u64, Vec<EdgeInfo>> = HashMap::new();
        let mut anchor_neighbors: HashMap<u64, Vec<u64>> = HashMap::new();
        for bond in &doc.bonds {
            if !selected.contains(&bond.a) || !selected.contains(&bond.b) {
                continue;
            }
            if bond.order == 0 {
                continue;
            }
            if anchor_ids.contains(&bond.a) && physical_set.contains(&bond.b) {
                anchor_neighbors.entry(bond.a).or_default().push(bond.b);
                continue;
            }
            if anchor_ids.contains(&bond.b) && physical_set.contains(&bond.a) {
                anchor_neighbors.entry(bond.b).or_default().push(bond.a);
                continue;
            }
            if physical_set.contains(&bond.a) && physical_set.contains(&bond.b) {
                let sign = match bond.display.as_str() {
                    "wedge" | "hollow_wedge" | "bold" if !bond.projection => 1.0,
                    "hash" | "hashed" if !bond.projection => -1.0,
                    _ => 0.0,
                };
                adj.entry(bond.a).or_default().push(EdgeInfo {
                    other: bond.b,
                    order: bond.order,
                    depth_sign: sign,
                });
                adj.entry(bond.b).or_default().push(EdgeInfo {
                    other: bond.a,
                    order: bond.order,
                    depth_sign: -sign,
                });
            }
        }

        let mut anchors = Vec::new();
        let mut metal_anchors: HashMap<u64, Vec<usize>> = HashMap::new();
        for atom in &doc.atoms {
            if !anchor_ids.contains(&atom.id) {
                continue;
            }
            let targets: Vec<u64> = atom
                .centroid
                .iter()
                .copied()
                .filter(|id| physical_set.contains(id))
                .collect();
            if targets.is_empty() {
                return None;
            }
            let (ordered, is_cycle) = order_haptic_targets(&targets, &adj);
            let metals = anchor_neighbors.remove(&atom.id).unwrap_or_default();
            let idx = anchors.len();
            for &m in &metals {
                metal_anchors.entry(m).or_default().push(idx);
            }
            anchors.push(HapticAnchor {
                id: atom.id,
                ring: ordered,
                is_cycle,
                metals,
            });
        }

        let folded_h = compute_folded_hydrogens(doc, &physical, &physical_set, &adj, &z_map);

        Some(Self {
            doc,
            physical,
            anchors,
            adj,
            metal_anchors,
            z_map,
            folded_h,
            hints,
        })
    }

    fn z(&self, id: u64) -> u8 {
        self.z_map.get(&id).copied().unwrap_or(6)
    }

    fn is_metal(&self, id: u64) -> bool {
        is_metal_z(self.z(id))
    }

    fn degree(&self, id: u64) -> usize {
        let phys = self.adj.get(&id).map_or(0, Vec::len);
        let hapt = self.metal_anchors.get(&id).map_or(0, Vec::len);
        phys + hapt
    }

    fn is_hypervalent_center(&self, id: u64) -> bool {
        let z = self.z(id);
        if is_metal_z(z) {
            return false;
        }
        let deg =
            self.adj.get(&id).map_or(0, Vec::len) + self.folded_h.get(&id).copied().unwrap_or(0);
        if deg < 2 {
            return false;
        }
        let lp = self.lone_pairs(id);
        let sn = deg + lp;
        // Noble gases (XeF2, XeF4, XeF6), T-shaped / seesaw / TBP / octahedral / PBP
        // main-group centers (SF4, ClF3, BrF5, PF5, SF6, IF7, I3-).
        matches!(z, 2 | 10 | 18 | 36 | 54 | 86) || sn >= 5
    }

    fn lone_pairs(&self, id: u64) -> usize {
        let z = self.z(id);
        let Some(valence_e) = main_group_valence_electrons(z) else {
            return 0;
        };
        let charge = self.doc.atom(id).map_or(0, |a| a.charge);
        let mut bond_e: i32 = self.folded_h.get(&id).copied().unwrap_or(0) as i32;
        if let Some(edges) = self.adj.get(&id) {
            for e in edges {
                bond_e += match e.order {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 2,
                    5 => 0,
                    _ => 1,
                };
            }
        }
        let rem = valence_e - charge - bond_e;
        if rem > 0 { (rem / 2) as usize } else { 0 }
    }

    /// Coordination / VSEPR centers sorted by priority (metals with haptic
    /// ligands first, then highest-degree metals, then hypervalent main-group).
    fn coordination_centers(&self) -> Vec<u64> {
        let mut centers: Vec<u64> = self
            .physical
            .iter()
            .copied()
            .filter(|&id| {
                self.metal_anchors.contains_key(&id)
                    || (self.is_metal(id) && self.degree(id) >= 1)
                    || self.is_hypervalent_center(id)
            })
            .collect();
        centers.sort_by(|&a, &b| {
            let score = |id: u64| {
                let hapt = self.metal_anchors.get(&id).map_or(0, Vec::len);
                let metal = usize::from(self.is_metal(id));
                let deg = self.degree(id);
                (hapt > 0, metal, deg)
            };
            score(b).cmp(&score(a)).then_with(|| a.cmp(&b))
        });
        centers
    }

    fn coord_sites(&self, center: u64) -> Vec<CoordSite> {
        let mut sites = Vec::new();
        if let Some(indices) = self.metal_anchors.get(&center) {
            for &idx in indices {
                sites.push(CoordSite::Haptic(idx));
            }
        }
        if let Some(edges) = self.adj.get(&center) {
            for edge in edges {
                sites.push(CoordSite::Atom(edge.other));
            }
        }
        sites
    }

    fn site_hint(&self, center: u64, site: CoordSite) -> V {
        let origin = self.hints.get(&center).copied().unwrap_or([0.; 3]);
        match site {
            CoordSite::Haptic(idx) => {
                let anchor_hint = self
                    .anchors
                    .get(idx)
                    .and_then(|a| self.hints.get(&a.id).copied())
                    .unwrap_or(origin);
                sub(anchor_hint, origin)
            }
            CoordSite::Atom(other) => {
                let mut v = sub(self.hints.get(&other).copied().unwrap_or(origin), origin);
                // Incorporate explicit 2D wedge/hash depth hints at coordination centers.
                if let Some(edge) = self
                    .adj
                    .get(&center)
                    .and_then(|edges| edges.iter().find(|e| e.other == other))
                    && edge.depth_sign.abs() > 0.5
                    && v[2].abs() < 0.25
                {
                    let xy = v[0].hypot(v[1]).max(1.0);
                    v[2] = edge.depth_sign * xy * 0.75;
                }
                v
            }
        }
    }

    fn bond_order(&self, a: u64, b: u64) -> u8 {
        self.adj
            .get(&a)
            .and_then(|edges| edges.iter().find(|e| e.other == b))
            .map_or(1, |e| e.order)
    }

    fn ideal_bond_length(&self, a: u64, b: u64) -> f64 {
        let za = self.z(a);
        let zb = self.z(b);
        let order = self.bond_order(a, b);
        ideal_distance(za, zb, order)
    }
}

fn compute_folded_hydrogens(
    doc: &Document,
    physical: &[u64],
    physical_set: &HashSet<u64>,
    adj: &HashMap<u64, Vec<EdgeInfo>>,
    z_map: &HashMap<u64, u8>,
) -> HashMap<u64, usize> {
    let mut folded = HashMap::new();
    // Try ReShiki's own chemistry graph atom_facts() on the physical subgraph
    // first so implicit/explicit H counts match the editor 100%.
    let atoms: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| physical_set.contains(&a.id))
        .cloned()
        .collect();
    let bonds: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| physical_set.contains(&b.a) && physical_set.contains(&b.b) && b.order != 0)
        .cloned()
        .collect();
    let stripped = Document {
        atoms,
        bonds,
        ..Document::default()
    };
    if let Ok(graph) = crate::chemistry::document::drawing_graph(&stripped) {
        let norm = crate::chemistry::normalize::functional_groups(&graph).unwrap_or(graph);
        if let Ok(facts) = norm.atom_facts()
            && facts.len() == stripped.atoms.len()
        {
            for (atom, fact) in stripped.atoms.iter().zip(facts) {
                folded.insert(atom.id, usize::from(fact.hydrogens));
            }
            return folded;
        }
    }
    // Fallback for exotic metal/valence states where strict valences fail.
    for &id in physical {
        let Some(atom) = doc.atom(id) else {
            continue;
        };
        if atom.no_implicit || atom.explicit_h > 0 {
            folded.insert(id, usize::try_from(atom.explicit_h).unwrap_or(0));
            continue;
        }
        let z = z_map.get(&id).copied().unwrap_or(6);
        if is_metal_z(z) {
            folded.insert(id, 0);
            continue;
        }
        let mut twice_val: i32 = 0;
        if let Some(edges) = adj.get(&id) {
            for e in edges {
                twice_val += match e.order {
                    1 => 2,
                    2 => 4,
                    3 => 6,
                    4 => 3,
                    5 => 0,
                    _ => 2,
                };
            }
        }
        let target: i32 = match z {
            5 => 3,
            6 | 14 => 4,
            7 | 15 => 3 + atom.charge.clamp(-1, 1),
            8 | 16 => 2 + atom.charge.clamp(-1, 1),
            9 | 17 | 35 | 53 => 1,
            _ => 0,
        };
        let used = (twice_val + 1) / 2;
        let rem = (target - used - i32::from(atom.radical_electrons)).max(0);
        folded.insert(id, rem as usize);
    }
    folded
}

/// Order haptic target atoms along their bonded cycle or open path so ring
/// vertices sit in proper cyclic order around the centroid.
fn order_haptic_targets(targets: &[u64], adj: &HashMap<u64, Vec<EdgeInfo>>) -> (Vec<u64>, bool) {
    if targets.len() <= 2 {
        return (targets.to_vec(), false);
    }
    let set: HashSet<u64> = targets.iter().copied().collect();
    let mut sub_adj: HashMap<u64, Vec<u64>> = HashMap::new();
    for &id in targets {
        let neigh: Vec<u64> = adj
            .get(&id)
            .into_iter()
            .flatten()
            .map(|e| e.other)
            .filter(|n| set.contains(n))
            .collect();
        sub_adj.insert(id, neigh);
    }
    // Check if every vertex has degree 2 in the induced subgraph -> cycle!
    let all_deg2 = targets
        .iter()
        .all(|id| sub_adj.get(id).is_some_and(|n| n.len() == 2));
    let start = if all_deg2 {
        targets.first().copied()
    } else {
        targets
            .iter()
            .copied()
            .find(|id| sub_adj.get(id).is_some_and(|n| n.len() == 1))
            .or_else(|| targets.first().copied())
    };
    let Some(start) = start else {
        return (targets.to_vec(), false);
    };
    let mut ordered = vec![start];
    let mut seen = HashSet::from([start]);
    let mut curr = start;
    while ordered.len() < targets.len() {
        let next = sub_adj
            .get(&curr)
            .and_then(|neigh| neigh.iter().copied().find(|n| !seen.contains(n)));
        if let Some(n) = next {
            seen.insert(n);
            ordered.push(n);
            curr = n;
        } else {
            break;
        }
    }
    if ordered.len() == targets.len() {
        let closed = all_deg2
            && ordered
                .last()
                .and_then(|last| sub_adj.get(last))
                .is_some_and(|n| n.contains(&start));
        (ordered, closed)
    } else {
        // Append any disconnected targets deterministically.
        for &id in targets {
            if !seen.contains(&id) {
                ordered.push(id);
            }
        }
        (ordered, false)
    }
}

fn place_coordination_skeleton(
    ctx: &SeedContext<'_>,
    centers: &[u64],
    positions: &mut HashMap<u64, V>,
    ring_normals: &mut HashMap<u64, V>,
    haptic_pairs: &mut Vec<(u64, u64, f64)>,
    rigid_13: &mut Vec<(u64, u64, f64)>,
) {
    let Some(&root) = centers.first() else {
        return;
    };
    positions.insert(root, [0., 0., 0.]);

    let center_set: HashSet<u64> = centers.iter().copied().collect();
    let mut processed = HashSet::new();
    let mut queue = VecDeque::from([root]);

    while let Some(center) = queue.pop_front() {
        if !processed.insert(center) {
            continue;
        }
        let Some(&origin) = positions.get(&center) else {
            continue;
        };
        let sites = ctx.coord_sites(center);
        if sites.is_empty() {
            continue;
        }

        // Collect already-placed sites around this center (e.g., M1-M2 bond or
        // bridging ligands from an earlier metal) so the polyhedron locks onto them.
        let mut locked: Vec<(usize, V)> = Vec::new();
        for (i, &site) in sites.iter().enumerate() {
            match site {
                CoordSite::Atom(other) => {
                    if let Some(&pos) = positions.get(&other)
                        && let Some(dir) = unit(sub(pos, origin))
                    {
                        locked.push((i, dir));
                    }
                }
                CoordSite::Haptic(idx) => {
                    if let Some(anchor) = ctx.anchors.get(idx)
                        && anchor.ring.iter().all(|id| positions.contains_key(id))
                    {
                        let c = centroid_of(&anchor.ring, positions);
                        if let Some(dir) = unit(sub(c, origin)) {
                            locked.push((i, dir));
                        }
                    }
                }
            }
        }

        let ideal_dirs = ideal_coordination_directions(ctx, center, &sites);
        let site_hints: Vec<V> = sites.iter().map(|&s| ctx.site_hint(center, s)).collect();
        let site_haptic: Vec<bool> = sites
            .iter()
            .map(|s| matches!(s, CoordSite::Haptic(_)))
            .collect();
        let assigned = assign_directions(&ideal_dirs, &site_hints, &site_haptic, &locked);

        // Track previously placed haptic ring phase on this metal so sandwich
        // complexes like ferrocene stagger their two rings cleanly.
        let mut prev_haptic_u: Option<V> = None;

        for (i, &site) in sites.iter().enumerate() {
            let dir = assigned
                .get(i)
                .copied()
                .and_then(unit)
                .unwrap_or([1., 0., 0.]);
            match site {
                CoordSite::Haptic(idx) => {
                    let Some(anchor) = ctx.anchors.get(idx) else {
                        continue;
                    };
                    let (r_ring, d_mx) = haptic_ring_metrics(ctx, center, anchor);
                    let d_mc = (d_mx * d_mx - r_ring * r_ring).max(1.25 * 1.25).sqrt();
                    let ring_center = add(origin, scale(dir, d_mc));
                    if !anchor.ring.iter().all(|id| positions.contains_key(id)) {
                        let used_u = place_haptic_fragment(
                            ctx,
                            anchor,
                            ring_center,
                            dir,
                            prev_haptic_u,
                            positions,
                            ring_normals,
                            rigid_13,
                        );
                        if prev_haptic_u.is_none() {
                            prev_haptic_u = used_u;
                        }
                    }
                    for &atom_id in &anchor.ring {
                        haptic_pairs.push((center, atom_id, d_mx));
                    }
                    // Queue any second metal sharing this haptic ring (triple-decker).
                    for &m2 in &anchor.metals {
                        if m2 != center && !processed.contains(&m2) {
                            positions
                                .entry(m2)
                                .or_insert_with(|| add(ring_center, scale(dir, d_mc)));
                            queue.push_back(m2);
                        }
                    }
                }
                CoordSite::Atom(other) => {
                    positions.entry(other).or_insert_with(|| {
                        let dist = ctx.ideal_bond_length(center, other);
                        add(origin, scale(dir, dist))
                    });
                    if center_set.contains(&other) && !processed.contains(&other) {
                        queue.push_back(other);
                    }
                    // Check if `other` bridges to another unprocessed metal.
                    if let Some(edges) = ctx.adj.get(&other) {
                        for e in edges {
                            if e.other != center
                                && center_set.contains(&e.other)
                                && !processed.contains(&e.other)
                            {
                                positions.entry(e.other).or_insert_with(|| {
                                    // Place bridged metal along 2D center->m2 hint or across bridge.
                                    let hint_dir = ctx
                                        .hints
                                        .get(&e.other)
                                        .zip(ctx.hints.get(&center))
                                        .and_then(|(&h2, &h1)| unit(sub(h2, h1)))
                                        .unwrap_or(dir);
                                    let bridge_dist = ctx.ideal_bond_length(center, other)
                                        + ctx.ideal_bond_length(e.other, other);
                                    let m2_dist = (bridge_dist * 0.72).max(2.35);
                                    add(origin, scale(hint_dir, m2_dist))
                                });
                                queue.push_back(e.other);
                            }
                        }
                    }
                }
            }
        }
    }

    // Handle any remaining centers in the component not directly adjacent to root.
    for &center in centers {
        if !processed.contains(&center) && !positions.contains_key(&center) {
            let hint_pos = ctx.hints.get(&center).copied().unwrap_or([3., 0., 0.]);
            positions.insert(center, hint_pos);
        }
    }
}

fn ideal_coordination_directions(
    ctx: &SeedContext<'_>,
    center: u64,
    sites: &[CoordSite],
) -> Vec<V> {
    let k = sites.len();
    let haptic_count = sites
        .iter()
        .filter(|s| matches!(s, CoordSite::Haptic(_)))
        .count();
    let mono_count = k.saturating_sub(haptic_count);

    // 1. Pure sandwich metallocene: 2 haptic rings, 0 other ligands (e.g. FeCp2, Cr(C6H6)2).
    if haptic_count == 2 && mono_count == 0 {
        return vec![[0., 0., 1.], [0., 0., -1.]];
    }

    // 2. Half-sandwich / piano-stool: 1 haptic ring + 1..=4 monodentate ligands (e.g. CpMn(CO)3).
    if haptic_count == 1 && (1..=4).contains(&mono_count) {
        let mut dirs = Vec::with_capacity(k);
        // Put haptic direction at index matching its position (sites has haptic first).
        dirs.push([0., 0., 1.]);
        let theta = match mono_count {
            1 => PI,
            2 => 128.0_f64.to_radians(),
            3 => 124.0_f64.to_radians(),
            _ => 112.0_f64.to_radians(),
        };
        let z = theta.cos();
        let r = theta.sin();
        for i in 0..mono_count {
            let phi = TAU * i as f64 / mono_count as f64;
            dirs.push([r * phi.cos(), r * phi.sin(), z]);
        }
        return dirs;
    }

    // 3. Bent metallocene: 2 haptic rings + 1..=3 monodentate ligands (e.g. Cp2TiCl2).
    if haptic_count == 2 && (1..=3).contains(&mono_count) {
        let half_cp = 65.0_f64.to_radians(); // 130° Cp-M-Cp
        let mut dirs = vec![
            [half_cp.sin(), 0., half_cp.cos()],
            [-half_cp.sin(), 0., half_cp.cos()],
        ];
        match mono_count {
            1 => dirs.push([0., 0., -1.]),
            2 => {
                let half_l = 48.0_f64.to_radians(); // 96° Cl-Ti-Cl
                dirs.push([0., half_l.sin(), -half_l.cos()]);
                dirs.push([0., -half_l.sin(), -half_l.cos()]);
            }
            _ => {
                let half_l = 65.0_f64.to_radians();
                dirs.push([0., 0., -1.]);
                dirs.push([0., half_l.sin(), -half_l.cos()]);
                dirs.push([0., -half_l.sin(), -half_l.cos()]);
            }
        }
        return dirs;
    }

    // 4. Main-group VSEPR (with lone pairs): XeF2, XeF4, SF4, ClF3, BrF5, PF5, SF6, IF7.
    if !ctx.is_metal(center) {
        let lp = ctx.lone_pairs(center);
        return vsepr_directions(k, lp);
    }

    // 5. Transition / f-block metal coordination polyhedra.
    if k == 4 && haptic_count == 0 && is_square_planar_metal(ctx, center, sites) {
        return vec![[1., 0., 0.], [0., 1., 0.], [-1., 0., 0.], [0., -1., 0.]];
    }
    polyhedron_directions(k)
}

fn is_square_planar_metal(ctx: &SeedContext<'_>, center: u64, sites: &[CoordSite]) -> bool {
    let z = ctx.z(center);
    // Classic d8 4-coordinate square-planar metals: Rh, Pd, Ir, Pt, Au.
    if matches!(z, 45 | 46 | 77 | 78 | 79) {
        return true;
    }
    // Ni(II) / Cu(II): square planar unless homoleptic carbonyl/isocyanide like Ni(CO)4.
    if matches!(z, 28 | 29) {
        let all_carbonyl = sites.iter().all(|s| match s {
            CoordSite::Atom(id) => {
                ctx.z(*id) == 6
                    && ctx
                        .adj
                        .get(id)
                        .is_some_and(|edges| edges.iter().any(|e| e.order == 3))
            }
            CoordSite::Haptic(_) => false,
        });
        return !all_carbonyl;
    }
    false
}

fn vsepr_directions(k: usize, lp: usize) -> Vec<V> {
    let sn = k + lp;
    match (sn, lp) {
        (2, 0) | (5, 3) => vec![[1., 0., 0.], [-1., 0., 0.]],
        (3, 0) => trigonal_planar(),
        (3, 1) => bent_dirs(118.0),
        (4, 0) => tetrahedral(),
        (4, 1) => trigonal_pyramidal(107.0),
        (4, 2) => bent_dirs(104.5),
        (5, 0) => trigonal_bipyramidal(),
        // Seesaw (SF4): 2 axial at ~173°, 2 equatorial at ~102°.
        (5, 1) => {
            let ax_tilt = 3.5_f64.to_radians();
            let eq_half = 51.0_f64.to_radians();
            vec![
                [-ax_tilt.sin(), 0., ax_tilt.cos()],
                [-ax_tilt.sin(), 0., -ax_tilt.cos()],
                [eq_half.cos(), eq_half.sin(), 0.],
                [eq_half.cos(), -eq_half.sin(), 0.],
            ]
        }
        // T-shaped (ClF3): 2 axial at ~175°, 1 equatorial.
        (5, 2) => {
            let tilt = 2.5_f64.to_radians();
            vec![
                [tilt.sin(), 0., tilt.cos()],
                [tilt.sin(), 0., -tilt.cos()],
                [1., 0., 0.],
            ]
        }
        (6, 0) => octahedral(),
        // Square pyramidal (BrF5, XeOF4).
        (6, 1) => {
            let tilt = 85.0_f64.to_radians();
            let z = tilt.cos();
            let r = tilt.sin();
            vec![
                [0., 0., 1.],
                [r, 0., -z],
                [0., r, -z],
                [-r, 0., -z],
                [0., -r, -z],
            ]
        }
        // Square planar (XeF4).
        (6, 2) => vec![[1., 0., 0.], [0., 1., 0.], [-1., 0., 0.], [0., -1., 0.]],
        (7, 0) => pentagonal_bipyramidal(),
        _ => polyhedron_directions(k),
    }
}

fn polyhedron_directions(k: usize) -> Vec<V> {
    match k {
        0 => vec![],
        1 => vec![[1., 0., 0.]],
        2 => vec![[1., 0., 0.], [-1., 0., 0.]],
        3 => trigonal_planar(),
        4 => tetrahedral(),
        5 => trigonal_bipyramidal(),
        6 => octahedral(),
        7 => pentagonal_bipyramidal(),
        8 => square_antiprismatic(),
        n => fibonacci_sphere(n),
    }
}

fn bent_dirs(angle_deg: f64) -> Vec<V> {
    let h = (angle_deg * 0.5).to_radians();
    vec![[h.cos(), h.sin(), 0.], [h.cos(), -h.sin(), 0.]]
}

fn trigonal_planar() -> Vec<V> {
    (0..3)
        .map(|i| {
            let a = TAU * i as f64 / 3.;
            [a.cos(), a.sin(), 0.]
        })
        .collect()
}

fn trigonal_pyramidal(angle_deg: f64) -> Vec<V> {
    // Angle between pairs is angle_deg -> cone polar angle from -z axis.
    let sin_half = (angle_deg * 0.5).to_radians().sin();
    let r = (2.0 * sin_half / 3.0_f64.sqrt()).clamp(0.1, 0.99);
    let z = -(1.0 - r * r).sqrt();
    (0..3)
        .map(|i| {
            let a = TAU * i as f64 / 3.;
            [r * a.cos(), r * a.sin(), z]
        })
        .collect()
}

fn tetrahedral() -> Vec<V> {
    let s = 1.0 / 3.0_f64.sqrt();
    vec![[s, s, s], [s, -s, -s], [-s, s, -s], [-s, -s, s]]
}

fn trigonal_bipyramidal() -> Vec<V> {
    let mut v = vec![[0., 0., 1.], [0., 0., -1.]];
    v.extend(trigonal_planar());
    v
}

fn octahedral() -> Vec<V> {
    vec![
        [1., 0., 0.],
        [-1., 0., 0.],
        [0., 1., 0.],
        [0., -1., 0.],
        [0., 0., 1.],
        [0., 0., -1.],
    ]
}

fn pentagonal_bipyramidal() -> Vec<V> {
    let mut v = vec![[0., 0., 1.], [0., 0., -1.]];
    for i in 0..5 {
        let a = TAU * i as f64 / 5.;
        v.push([a.cos(), a.sin(), 0.]);
    }
    v
}

fn square_antiprismatic() -> Vec<V> {
    let theta = 59.3_f64.to_radians();
    let r = theta.sin();
    let z = theta.cos();
    let mut v = Vec::with_capacity(8);
    for i in 0..4 {
        let a = TAU * i as f64 / 4.;
        v.push([r * a.cos(), r * a.sin(), z]);
    }
    for i in 0..4 {
        let a = TAU * (i as f64 + 0.5) / 4.;
        v.push([r * a.cos(), r * a.sin(), -z]);
    }
    v
}

fn fibonacci_sphere(n: usize) -> Vec<V> {
    let golden = PI * (3.0 - 5.0_f64.sqrt());
    (0..n)
        .map(|i| {
            let y = 1.0 - (2.0 * i as f64 + 1.0) / n as f64;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden * i as f64;
            [r * theta.cos(), y, r * theta.sin()]
        })
        .collect()
}

/// Rotate the ideal polyhedron frame and assign its slots to sites to maximize
/// agreement with 2D+depth+wedge/hash hints (and lock any already-placed sites).
/// Note that `sites` and `ideal` both place haptic entries first, so when both
/// haptic and monodentate ligands coexist, haptic sites stay on haptic slots.
fn assign_directions(
    ideal: &[V],
    hints: &[V],
    site_haptic: &[bool],
    locked: &[(usize, V)],
) -> Vec<V> {
    let k = ideal.len();
    if k == 0 {
        return vec![];
    }
    let unit_hints: Vec<Option<V>> = hints.iter().map(|&h| unit(h)).collect();

    // Candidate rotations of the ideal polyhedron:
    // If there is a locked direction, align ideal slots onto it; otherwise
    // sweep a compact set of 3D orientations covering screen-plane and tilted views.
    let mut rotations: Vec<[V; 3]> = Vec::new();
    if let Some(&(_, lock_dir)) = locked.first() {
        for &slot in ideal {
            let base = align_vec_rotation(slot, lock_dir);
            for step in 0..8 {
                let phi = TAU * step as f64 / 8.;
                let spin = axis_angle_rotation(lock_dir, phi);
                rotations.push(mat_mul(spin, base));
            }
        }
    } else {
        // Align first two principal axes along screen X/Y/Z and sweep in-plane azimuths.
        let bases: [[V; 3]; 3] = [
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            [[0., 0., 1.], [1., 0., 0.], [0., 1., 0.]],
            [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
        ];
        for base in bases {
            for step in 0..12 {
                let phi = TAU * step as f64 / 12.;
                let spin = axis_angle_rotation([0., 0., 1.], phi);
                rotations.push(mat_mul(spin, base));
            }
        }
    }

    let mut best_score = f64::NEG_INFINITY;
    let mut best_assigned = ideal.to_vec();

    for rot in rotations {
        let rotated: Vec<V> = ideal.iter().map(|&v| mat_vec(rot, v)).collect();
        let (perm, score) = best_slot_assignment(&rotated, &unit_hints, site_haptic, locked);
        if score > best_score {
            best_score = score;
            best_assigned = perm
                .into_iter()
                .map(|slot| rotated.get(slot).copied().unwrap_or([1., 0., 0.]))
                .collect();
        }
    }
    // Enforce exact directions for locked sites.
    for &(site_idx, lock_dir) in locked {
        if let Some(slot) = best_assigned.get_mut(site_idx) {
            *slot = lock_dir;
        }
    }
    best_assigned
}

fn best_slot_assignment(
    rotated: &[V],
    unit_hints: &[Option<V>],
    site_haptic: &[bool],
    locked: &[(usize, V)],
) -> (Vec<usize>, f64) {
    let k = rotated.len();
    let haptic_count = site_haptic.iter().filter(|&&h| h).count();
    let mixed = haptic_count > 0 && haptic_count < k;
    // Build score matrix: locked sites carry 10x weight; mixed haptic/mono
    // templates strongly pair haptic sites to haptic slots (indices 0..haptic_count).
    let mut scores = vec![vec![0.0_f64; k]; k];
    for (site_i, row) in scores.iter_mut().enumerate() {
        let lock_dir = locked
            .iter()
            .find(|&&(idx, _)| idx == site_i)
            .map(|&(_, d)| d);
        let hint = unit_hints.get(site_i).copied().flatten();
        let is_haptic = site_haptic.get(site_i).copied().unwrap_or(false);
        for (slot_j, cell) in row.iter_mut().enumerate() {
            let dir = rotated.get(slot_j).copied().unwrap_or([1., 0., 0.]);
            let slot_is_haptic = slot_j < haptic_count;
            let mismatch_penalty = if mixed && is_haptic != slot_is_haptic {
                -100.0
            } else {
                0.0
            };
            if let Some(ld) = lock_dir {
                *cell = 10.0 * dot(ld, dir) + mismatch_penalty;
            } else if let Some(h) = hint {
                *cell = dot(h, dir) + mismatch_penalty;
            } else {
                *cell = mismatch_penalty;
            }
        }
    }
    if k <= 6 {
        let mut used = vec![false; k];
        let mut curr = vec![0usize; k];
        let mut best = (0..k).collect::<Vec<_>>();
        let mut best_val = f64::NEG_INFINITY;
        search_perm(
            0,
            0.0,
            &scores,
            &mut used,
            &mut curr,
            &mut best,
            &mut best_val,
        );
        (best, best_val)
    } else {
        // Greedy matching for high coordination numbers (k >= 7).
        let mut used = vec![false; k];
        let mut perm = vec![0usize; k];
        let mut total = 0.0;
        for (site_i, row) in scores.iter().enumerate() {
            let mut best_j = 0;
            let mut best_s = f64::NEG_INFINITY;
            for (j, &s) in row.iter().enumerate() {
                if !used.get(j).copied().unwrap_or(true) && s > best_s {
                    best_s = s;
                    best_j = j;
                }
            }
            if let Some(u) = used.get_mut(best_j) {
                *u = true;
            }
            if let Some(p) = perm.get_mut(site_i) {
                *p = best_j;
            }
            total += best_s;
        }
        (perm, total)
    }
}

fn search_perm(
    site: usize,
    acc: f64,
    scores: &[Vec<f64>],
    used: &mut [bool],
    curr: &mut [usize],
    best: &mut Vec<usize>,
    best_val: &mut f64,
) {
    let k = scores.len();
    if site == k {
        if acc > *best_val {
            *best_val = acc;
            best.clear();
            best.extend_from_slice(curr);
        }
        return;
    }
    let Some(row) = scores.get(site) else {
        return;
    };
    for (j, &s) in row.iter().enumerate() {
        if used.get(j).copied().unwrap_or(true) {
            continue;
        }
        if let Some(u) = used.get_mut(j) {
            *u = true;
        }
        if let Some(c) = curr.get_mut(site) {
            *c = j;
        }
        search_perm(site + 1, acc + s, scores, used, curr, best, best_val);
        if let Some(u) = used.get_mut(j) {
            *u = false;
        }
    }
}

fn haptic_ring_metrics(ctx: &SeedContext<'_>, metal: u64, anchor: &HapticAnchor) -> (f64, f64) {
    let zm = ctx.z(metal);
    let h = anchor.ring.len();
    let avg_d_mx = anchor
        .ring
        .iter()
        .map(|&id| haptic_metal_atom_distance(zm, ctx.z(id)))
        .sum::<f64>()
        / h.max(1) as f64;
    let avg_edge = if h >= 2 {
        let mut sum = 0.0;
        let mut count = 0usize;
        for pair in anchor.ring.windows(2) {
            if let [a, b] = pair {
                sum += ctx.ideal_bond_length(*a, *b);
                count += 1;
            }
        }
        if anchor.is_cycle
            && let (Some(&first), Some(&last)) = (anchor.ring.first(), anchor.ring.last())
        {
            sum += ctx.ideal_bond_length(last, first);
            count += 1;
        }
        if count > 0 { sum / count as f64 } else { 1.42 }
    } else {
        1.42
    };
    let r_ring = if anchor.is_cycle && h >= 3 {
        avg_edge / (2.0 * (PI / h as f64).sin())
    } else {
        match h {
            0 | 1 => 0.0,
            2 => avg_edge * 0.5,
            3 => avg_edge * 0.62,
            4 => avg_edge * 0.95,
            _ => avg_edge / (2.0 * (PI / h as f64).sin()),
        }
    };
    (r_ring, avg_d_mx)
}

#[allow(clippy::too_many_arguments)]
fn place_haptic_fragment(
    ctx: &SeedContext<'_>,
    anchor: &HapticAnchor,
    center: V,
    normal: V,
    stagger_from: Option<V>,
    positions: &mut HashMap<u64, V>,
    ring_normals: &mut HashMap<u64, V>,
    rigid_13: &mut Vec<(u64, u64, f64)>,
) -> Option<V> {
    let h = anchor.ring.len();
    if h == 0 {
        return None;
    }
    let axis = unit(normal).unwrap_or([0., 0., 1.]);
    let anchor_hint = ctx.hints.get(&anchor.id).copied().unwrap_or([0.; 3]);
    let ring_hints: Vec<(V, usize)> = anchor
        .ring
        .iter()
        .enumerate()
        .filter_map(|(i, id)| Some((sub(ctx.hints.get(id).copied()?, anchor_hint), i)))
        .collect();

    let (mut u, mut v) = fit_ring_frame(axis, &ring_hints, h);
    // If this is a second opposing ring on the same metal and the drawing is
    // flat (hints didn't strongly pin a different phase), stagger by π/h!
    if let Some(prev_u) = stagger_from
        && anchor.is_cycle
        && h >= 3
    {
        let proj = sub(prev_u, scale(axis, dot(prev_u, axis)));
        if let Some(pu) = unit(proj) {
            let pv = cross(axis, pu);
            let stagger = PI / h as f64;
            u = add(scale(pu, stagger.cos()), scale(pv, stagger.sin()));
            v = cross(axis, u);
        }
    }

    let avg_edge = if h >= 2 {
        let mut sum = 0.0;
        let mut count = 0usize;
        for pair in anchor.ring.windows(2) {
            if let [a, b] = pair {
                sum += ctx.ideal_bond_length(*a, *b);
                count += 1;
            }
        }
        if anchor.is_cycle
            && let (Some(&first), Some(&last)) = (anchor.ring.first(), anchor.ring.last())
        {
            sum += ctx.ideal_bond_length(last, first);
            count += 1;
        }
        if count > 0 { sum / count as f64 } else { 1.42 }
    } else {
        1.42
    };

    let local_coords: Vec<[f64; 2]> = if anchor.is_cycle && h >= 3 {
        let radius = avg_edge / (2.0 * (PI / h as f64).sin());
        (0..h)
            .map(|i| {
                let a = TAU * i as f64 / h as f64;
                [radius * a.cos(), radius * a.sin()]
            })
            .collect()
    } else {
        match h {
            1 => vec![[0., 0.]],
            2 => vec![[-avg_edge * 0.5, 0.], [avg_edge * 0.5, 0.]],
            // η3-allyl (120° internal angle, centered at centroid).
            3 => {
                let half = avg_edge * (60.0_f64.to_radians()).sin();
                let rise = avg_edge * (60.0_f64.to_radians()).cos();
                let cy = rise / 3.0;
                vec![[-half, -cy], [0., rise - cy], [half, -cy]]
            }
            // η4-s-cis-diene (120° internal angles, centered at centroid).
            4 => {
                let c1 = [-avg_edge * 0.5, 0.0];
                let c2 = [avg_edge * 0.5, 0.0];
                let a = 60.0_f64.to_radians();
                let c0 = [c1[0] - avg_edge * a.cos(), avg_edge * a.sin()];
                let c3 = [c2[0] + avg_edge * a.cos(), avg_edge * a.sin()];
                let cy = (c0[1] + c3[1]) / 4.0;
                vec![
                    [c0[0], c0[1] - cy],
                    [c1[0], c1[1] - cy],
                    [c2[0], c2[1] - cy],
                    [c3[0], c3[1] - cy],
                ]
            }
            _ => {
                let radius = avg_edge / (2.0 * (PI / h as f64).sin());
                (0..h)
                    .map(|i| {
                        let a = TAU * i as f64 / h as f64;
                        [radius * a.cos(), radius * a.sin()]
                    })
                    .collect()
            }
        }
    };

    for (&id, &[lx, ly]) in anchor.ring.iter().zip(&local_coords) {
        let p = add(center, add(scale(u, lx), scale(v, ly)));
        positions.insert(id, p);
        ring_normals.insert(id, axis);
    }

    // Add 1–3 rigid distance constraints for planar haptic rings so unclash
    // preserves ring planarity and regular polygon geometry.
    if anchor.is_cycle && h >= 4 {
        for i in 0..h {
            let j = (i + 2) % h;
            if let (Some(&a), Some(&b)) = (anchor.ring.get(i), anchor.ring.get(j))
                && let (Some(&pa), Some(&pb)) = (positions.get(&a), positions.get(&b))
            {
                let d = norm(sub(pa, pb));
                rigid_13.push((a, b, d));
            }
        }
    }
    Some(u)
}

fn grow_remaining_atoms(
    ctx: &SeedContext<'_>,
    positions: &mut HashMap<u64, V>,
    ring_normals: &HashMap<u64, V>,
    rigid_13: &mut Vec<(u64, u64, f64)>,
) {
    // Seed any completely disconnected physical atoms if needed.
    if positions.is_empty()
        && let Some(&first) = ctx.physical.first()
    {
        positions.insert(first, [0., 0., 0.]);
    }

    // First handle short chelating bridges between already-placed donors (e.g. en, dppe, acac).
    place_chelating_bridges(ctx, positions);

    // Then BFS outward from all placed atoms, placing small aromatic rings
    // (like phenyl on PPh3 or Cp-Ph) as flat regular polygons when encountered.
    let mut queue: VecDeque<u64> = ctx
        .physical
        .iter()
        .copied()
        .filter(|id| positions.contains_key(id))
        .collect();
    let mut expanded = HashSet::new();

    while let Some(parent) = queue.pop_front() {
        if !expanded.insert(parent) {
            continue;
        }
        let Some(&p_pos) = positions.get(&parent) else {
            continue;
        };
        let Some(edges) = ctx.adj.get(&parent) else {
            continue;
        };

        let placed_dirs: Vec<V> = edges
            .iter()
            .filter_map(|e| positions.get(&e.other).and_then(|&q| unit(sub(q, p_pos))))
            .collect();
        let unplaced: Vec<EdgeInfo> = edges
            .iter()
            .copied()
            .filter(|e| !positions.contains_key(&e.other))
            .collect();
        if unplaced.is_empty() {
            continue;
        }

        let total_slots = edges.len() + ctx.folded_h.get(&parent).copied().unwrap_or(0);
        let is_linear = edges.iter().any(|e| e.order == 3)
            || (edges.iter().filter(|e| e.order == 2).count() >= 2 && total_slots == 2);
        let is_planar = !is_linear
            && (ctx.doc.atom(parent).is_some_and(|a| a.aromatic)
                || ring_normals.contains_key(&parent)
                || edges.iter().any(|e| e.order == 2 || e.order == 4)
                || total_slots <= 3);

        let child_dirs = choose_child_directions(
            p_pos,
            &placed_dirs,
            unplaced.len(),
            total_slots,
            is_linear,
            is_planar,
            ring_normals.get(&parent).copied(),
        );

        for (edge, dir) in unplaced.into_iter().zip(child_dirs) {
            if positions.contains_key(&edge.other) {
                continue;
            }
            let dist = ctx.ideal_bond_length(parent, edge.other);
            let child_pos = add(p_pos, scale(dir, dist));
            // Check if `edge.other` is the attachment atom of an unplaced 5- or 6-membered ring.
            if let Some(cycle) = find_unplaced_small_ring(ctx, edge.other, positions) {
                place_attached_ring(ctx, &cycle, child_pos, dir, positions, rigid_13);
                for &rid in &cycle {
                    queue.push_back(rid);
                }
            } else {
                positions.insert(edge.other, child_pos);
                queue.push_back(edge.other);
            }
        }
    }

    // Safety net for any remaining unplaced atom (e.g., disconnected counterion).
    for &id in &ctx.physical {
        positions
            .entry(id)
            .or_insert_with(|| ctx.hints.get(&id).copied().unwrap_or([4., 0., 0.]));
    }
}

/// Place short unplaced paths (`1..=4` atoms) bridging two already-placed donor
/// atoms (e.g., `N–CH2–CH2–N` in `Co(en)3`, `O–C–CH–C–O` in `acac`, `dppe`).
fn place_chelating_bridges(ctx: &SeedContext<'_>, positions: &mut HashMap<u64, V>) {
    let placed_ids: Vec<u64> = ctx
        .physical
        .iter()
        .copied()
        .filter(|id| positions.contains_key(id))
        .collect();
    let metal_center = {
        let metals: Vec<V> = ctx
            .physical
            .iter()
            .filter(|&&id| ctx.is_metal(id))
            .filter_map(|id| positions.get(id).copied())
            .collect();
        if metals.is_empty() {
            [0., 0., 0.]
        } else {
            scale(
                metals.iter().fold([0.; 3], |acc, &p| add(acc, p)),
                1.0 / metals.len() as f64,
            )
        }
    };
    let placed_set: HashSet<u64> = placed_ids.iter().copied().collect();

    for &start in &placed_ids {
        let Some(edges) = ctx.adj.get(&start) else {
            continue;
        };
        for edge in edges {
            if positions.contains_key(&edge.other) {
                continue;
            }
            // BFS through unplaced atoms looking for another already-placed donor within 4 hops.
            if let Some((path, end)) = shortest_unplaced_bridge(ctx, start, edge.other, &placed_set)
                && let (Some(&pa), Some(&pb)) = (positions.get(&start), positions.get(&end))
            {
                let mid = scale(add(pa, pb), 0.5);
                let outward = unit(sub(mid, metal_center)).unwrap_or_else(|| {
                    let ab = sub(pb, pa);
                    let ref_v = if ab[2].abs() < 0.9 {
                        [0., 0., 1.]
                    } else {
                        [0., 1., 0.]
                    };
                    unit(cross(ab, ref_v)).unwrap_or([0., 1., 0.])
                });
                let chord = norm(sub(pb, pa));
                let target_arc = (path.len() + 1) as f64 * 1.48;
                let bulge = ((target_arc * target_arc - chord * chord).max(0.4).sqrt() * 0.35)
                    .clamp(0.45, 2.2);
                let n = path.len();
                for (i, &atom_id) in path.iter().enumerate() {
                    if positions.contains_key(&atom_id) {
                        continue;
                    }
                    let t = (i + 1) as f64 / (n + 1) as f64;
                    let base = add(scale(pa, 1.0 - t), scale(pb, t));
                    let arch = (PI * t).sin() * bulge;
                    positions.insert(atom_id, add(base, scale(outward, arch)));
                }
            }
        }
    }
}

fn shortest_unplaced_bridge(
    ctx: &SeedContext<'_>,
    start: u64,
    first: u64,
    placed: &HashSet<u64>,
) -> Option<(Vec<u64>, u64)> {
    let mut queue = VecDeque::from([(first, vec![first])]);
    let mut visited = HashSet::from([start, first]);
    while let Some((curr, path)) = queue.pop_front() {
        if path.len() > 4 {
            continue;
        }
        if let Some(edges) = ctx.adj.get(&curr) {
            for e in edges {
                if e.other != start && placed.contains(&e.other) {
                    return Some((path, e.other));
                }
                if !placed.contains(&e.other) && visited.insert(e.other) && path.len() < 4 {
                    let mut next = path.clone();
                    next.push(e.other);
                    queue.push_back((e.other, next));
                }
            }
        }
    }
    None
}

fn find_unplaced_small_ring(
    ctx: &SeedContext<'_>,
    root: u64,
    positions: &HashMap<u64, V>,
) -> Option<Vec<u64>> {
    let edges = ctx.adj.get(&root)?;
    let unplaced_neigh: Vec<u64> = edges
        .iter()
        .map(|e| e.other)
        .filter(|id| !positions.contains_key(id))
        .collect();
    if unplaced_neigh.len() < 2 {
        return None;
    }
    // Search for shortest 5- or 6-cycle starting at `root` entirely inside unplaced atoms.
    for target_len in [6usize, 5] {
        let mut path = vec![root];
        if dfs_unplaced_cycle(ctx, root, root, target_len, positions, &mut path) {
            return Some(path);
        }
    }
    None
}

fn dfs_unplaced_cycle(
    ctx: &SeedContext<'_>,
    start: u64,
    curr: u64,
    target_len: usize,
    positions: &HashMap<u64, V>,
    path: &mut Vec<u64>,
) -> bool {
    let Some(edges) = ctx.adj.get(&curr) else {
        return false;
    };
    if path.len() == target_len {
        return edges.iter().any(|e| e.other == start);
    }
    for e in edges {
        let next = e.other;
        if next == start || positions.contains_key(&next) || path.contains(&next) {
            continue;
        }
        path.push(next);
        if dfs_unplaced_cycle(ctx, start, next, target_len, positions, path) {
            return true;
        }
        path.pop();
    }
    false
}

fn place_attached_ring(
    ctx: &SeedContext<'_>,
    cycle: &[u64],
    root_pos: V,
    outward: V,
    positions: &mut HashMap<u64, V>,
    rigid_13: &mut Vec<(u64, u64, f64)>,
) {
    let h = cycle.len();
    if h < 3 {
        return;
    }
    let avg_edge = cycle
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(ctx.ideal_bond_length(*a, *b)),
            _ => None,
        })
        .sum::<f64>()
        / (h - 1).max(1) as f64;
    let radius = avg_edge / (2.0 * (PI / h as f64).sin());
    let u = unit(outward).unwrap_or([1., 0., 0.]);
    let ref_v = if u[2].abs() < 0.85 {
        [0., 0., 1.]
    } else {
        [0., 1., 0.]
    };
    let v = unit(cross(u, ref_v)).unwrap_or([0., 1., 0.]);
    let center = add(root_pos, scale(u, radius));
    for (i, &id) in cycle.iter().enumerate() {
        let angle = PI + TAU * i as f64 / h as f64;
        let p = add(
            center,
            add(
                scale(u, radius * angle.cos()),
                scale(v, radius * angle.sin()),
            ),
        );
        positions.insert(id, p);
    }
    for i in 0..h {
        let j = (i + 2) % h;
        if let (Some(&a), Some(&b)) = (cycle.get(i), cycle.get(j))
            && let (Some(&pa), Some(&pb)) = (positions.get(&a), positions.get(&b))
        {
            rigid_13.push((a, b, norm(sub(pa, pb))));
        }
    }
}

fn choose_child_directions(
    _p_pos: V,
    placed_dirs: &[V],
    needed: usize,
    total_slots: usize,
    is_linear: bool,
    is_planar: bool,
    ring_normal: Option<V>,
) -> Vec<V> {
    if needed == 0 {
        return vec![];
    }
    if placed_dirs.is_empty() {
        return polyhedron_directions(needed);
    }
    // Mean vector pointing away from already-placed neighbors.
    let sum_placed = placed_dirs.iter().fold([0.; 3], |acc, &d| add(acc, d));
    let away = unit(scale(sum_placed, -1.0)).unwrap_or_else(|| {
        let d0 = placed_dirs.first().copied().unwrap_or([1., 0., 0.]);
        let ref_v = if d0[2].abs() < 0.9 {
            [0., 0., 1.]
        } else {
            [0., 1., 0.]
        };
        unit(cross(d0, ref_v)).unwrap_or([0., 1., 0.])
    });

    // Haptic ring exocyclic substituent: radial outward + slight bend away from metal.
    if let Some(n) = ring_normal
        && needed == 1
    {
        return vec![unit(add(away, scale(n, 0.08))).unwrap_or(away)];
    }

    if is_linear && needed == 1 {
        return vec![away];
    }

    // Build orthonormal frame (e1, e2) perpendicular to `away`.
    let ref_v = if placed_dirs.len() >= 2 {
        let d0 = placed_dirs.first().copied().unwrap_or([1., 0., 0.]);
        let d1 = placed_dirs.get(1).copied().unwrap_or([0., 1., 0.]);
        unit(cross(d0, d1)).unwrap_or_else(|| {
            if away[2].abs() < 0.9 {
                [0., 0., 1.]
            } else {
                [0., 1., 0.]
            }
        })
    } else if away[2].abs() < 0.9 {
        [0., 0., 1.]
    } else {
        [0., 1., 0.]
    };
    let e1 = unit(cross(away, ref_v)).unwrap_or([0., 1., 0.]);
    let e2 = cross(away, e1);

    if is_planar {
        match (placed_dirs.len(), needed) {
            (1, 1) => {
                // 120° bent from single bond (e.g. C=O or bent sp2).
                let c = 60.0_f64.to_radians().cos();
                let s = 60.0_f64.to_radians().sin();
                vec![add(scale(away, c), scale(e1, s))]
            }
            (1, 2) => {
                let c = 60.0_f64.to_radians().cos();
                let s = 60.0_f64.to_radians().sin();
                vec![
                    add(scale(away, c), scale(e1, s)),
                    add(scale(away, c), scale(e1, -s)),
                ]
            }
            (2, 1) => vec![away],
            _ => (0..needed)
                .map(|i| {
                    let a = TAU * i as f64 / needed as f64;
                    add(
                        scale(away, 0.5),
                        scale(add(scale(e1, a.cos()), scale(e2, a.sin())), 0.866),
                    )
                })
                .collect(),
        }
    } else {
        // Tetrahedral / pyramidal sp3 placement.
        match (placed_dirs.len(), needed) {
            (1, 1) => {
                let cone = 70.5_f64.to_radians();
                vec![add(scale(away, cone.cos()), scale(e1, cone.sin()))]
            }
            (1, 2) => {
                let cone = 70.5_f64.to_radians();
                let (c, s) = (cone.cos(), cone.sin());
                vec![
                    add(scale(away, c), scale(e1, s)),
                    add(
                        scale(away, c),
                        scale(add(scale(e1, -0.5), scale(e2, 0.8660254)), s),
                    ),
                ]
            }
            (1, 3) => {
                let cone = 70.5_f64.to_radians();
                let (c, s) = (cone.cos(), cone.sin());
                (0..3)
                    .map(|i| {
                        let phi = TAU * i as f64 / 3.0;
                        add(
                            scale(away, c),
                            scale(add(scale(e1, phi.cos()), scale(e2, phi.sin())), s),
                        )
                    })
                    .collect()
            }
            (2, 1) => {
                if total_slots <= 3 {
                    vec![away]
                } else {
                    let c = 54.75_f64.to_radians().cos();
                    let s = 54.75_f64.to_radians().sin();
                    vec![add(scale(away, c), scale(e2, s))]
                }
            }
            (2, 2) => {
                let c = 54.75_f64.to_radians().cos();
                let s = 54.75_f64.to_radians().sin();
                vec![
                    add(scale(away, c), scale(e2, s)),
                    add(scale(away, c), scale(e2, -s)),
                ]
            }
            (3, 1) => vec![away],
            _ => (0..needed)
                .map(|i| {
                    let phi = TAU * i as f64 / needed as f64;
                    add(
                        scale(away, 0.35),
                        scale(add(scale(e1, phi.cos()), scale(e2, phi.sin())), 0.9367),
                    )
                })
                .collect(),
        }
    }
}

fn place_folded_hydrogens(
    ctx: &SeedContext<'_>,
    positions: &HashMap<u64, V>,
    ring_normals: &HashMap<u64, V>,
) -> Vec<(u64, V)> {
    let mut folded = Vec::new();
    for &id in &ctx.physical {
        let count = ctx.folded_h.get(&id).copied().unwrap_or(0);
        if count == 0 {
            continue;
        }
        let Some(&p_pos) = positions.get(&id) else {
            continue;
        };
        let placed_dirs: Vec<V> = ctx
            .adj
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|e| positions.get(&e.other).and_then(|&q| unit(sub(q, p_pos))))
            .collect();
        let total_slots = placed_dirs.len() + count;
        let is_linear = ctx
            .adj
            .get(&id)
            .is_some_and(|edges| edges.iter().any(|e| e.order == 3));
        let is_planar = !is_linear
            && (ctx.doc.atom(id).is_some_and(|a| a.aromatic)
                || ring_normals.contains_key(&id)
                || ctx
                    .adj
                    .get(&id)
                    .is_some_and(|edges| edges.iter().any(|e| e.order == 2 || e.order == 4))
                || total_slots <= 3);
        let dirs = choose_child_directions(
            p_pos,
            &placed_dirs,
            count,
            total_slots,
            is_linear,
            is_planar,
            ring_normals.get(&id).copied(),
        );
        let d_xh = ideal_distance(ctx.z(id), 1, 1);
        for dir in dirs {
            let u = unit(dir).unwrap_or([1., 0., 0.]);
            folded.push((id, add(p_pos, scale(u, d_xh))));
        }
    }
    folded
}

/// Damped harmonic-bond + haptic-ring + soft steric repulsion cleanup so no
/// pair starts with a severe clash (`< 0.85 Å`) before MLIP / xTB refinement.
fn unclash_and_relax(
    ctx: &SeedContext<'_>,
    positions: &mut HashMap<u64, V>,
    folded: &mut [(u64, V)],
    haptic_pairs: &[(u64, u64, f64)],
    rigid_13: &[(u64, u64, f64)],
) {
    let n_phys = ctx.physical.len();
    let n_total = n_phys + folded.len();
    if n_total < 2 {
        return;
    }

    let mut id_to_idx: HashMap<u64, usize> = HashMap::with_capacity(n_phys);
    let mut coords: Vec<V> = Vec::with_capacity(n_total);
    let mut zs: Vec<u8> = Vec::with_capacity(n_total);
    for (i, &id) in ctx.physical.iter().enumerate() {
        id_to_idx.insert(id, i);
        coords.push(positions.get(&id).copied().unwrap_or([0.; 3]));
        zs.push(ctx.z(id));
    }
    for &(parent, xyz) in folded.iter() {
        let _ = parent;
        coords.push(xyz);
        zs.push(1);
    }

    // Collect springs (i, j, r_ideal, stiffness) and bonded exclusion pairs.
    let mut springs: Vec<(usize, usize, f64, f64)> = Vec::new();
    let mut excluded: HashSet<(usize, usize)> = HashSet::new();
    let pair_key = |a: usize, b: usize| (a.min(b), a.max(b));

    for (&a_id, edges) in &ctx.adj {
        let Some(&ia) = id_to_idx.get(&a_id) else {
            continue;
        };
        for e in edges {
            if a_id < e.other
                && let Some(&ib) = id_to_idx.get(&e.other)
            {
                let r0 = ctx.ideal_bond_length(a_id, e.other);
                springs.push((ia, ib, r0, 0.35));
                excluded.insert(pair_key(ia, ib));
            }
        }
    }
    for (h_i, &(parent, _)) in folded.iter().enumerate() {
        if let Some(&ip) = id_to_idx.get(&parent) {
            let ih = n_phys + h_i;
            let r0 = ideal_distance(ctx.z(parent), 1, 1);
            springs.push((ip, ih, r0, 0.35));
            excluded.insert(pair_key(ip, ih));
        }
    }
    for &(m_id, c_id, r0) in haptic_pairs {
        if let (Some(&im), Some(&ic)) = (id_to_idx.get(&m_id), id_to_idx.get(&c_id)) {
            springs.push((im, ic, r0, 0.25));
            excluded.insert(pair_key(im, ic));
        }
    }
    for &(a_id, b_id, r0) in rigid_13 {
        if let (Some(&ia), Some(&ib)) = (id_to_idx.get(&a_id), id_to_idx.get(&b_id)) {
            springs.push((ia, ib, r0, 0.20));
            excluded.insert(pair_key(ia, ib));
        }
    }
    // Also exclude 1–3 pairs sharing a common bonded neighbor from strong steric repulsion.
    let mut bonded_adj: Vec<Vec<usize>> = vec![Vec::new(); n_total];
    for &(a, b, _, _) in &springs {
        if let Some(v) = bonded_adj.get_mut(a) {
            v.push(b);
        }
        if let Some(v) = bonded_adj.get_mut(b) {
            v.push(a);
        }
    }
    let mut geminal: HashSet<(usize, usize)> = HashSet::new();
    for neigh in &bonded_adj {
        for (idx_a, &a) in neigh.iter().enumerate() {
            for &b in neigh.iter().skip(idx_a + 1) {
                geminal.insert(pair_key(a, b));
            }
        }
    }

    let mut forces = vec![[0.0_f64; 3]; n_total];
    for _iter in 0..80 {
        forces.fill([0., 0., 0.]);
        // 1. Harmonic springs.
        for &(i, j, r0, k) in &springs {
            let (Some(&pi), Some(&pj)) = (coords.get(i), coords.get(j)) else {
                continue;
            };
            let diff = sub(pj, pi);
            let r = norm(diff);
            if r > 1e-6 {
                let f = scale(diff, k * (r - r0) / r);
                if let Some(fi) = forces.get_mut(i) {
                    *fi = add(*fi, f);
                }
                if let Some(fj) = forces.get_mut(j) {
                    *fj = sub(*fj, f);
                }
            }
        }
        // 2. Soft steric repulsion for close non-bonded pairs.
        for i in 0..n_total {
            let Some(&pi) = coords.get(i) else {
                continue;
            };
            let zi = zs.get(i).copied().unwrap_or(6);
            for j in (i + 1)..n_total {
                let key = pair_key(i, j);
                if excluded.contains(&key) {
                    continue;
                }
                let Some(&pj) = coords.get(j) else {
                    continue;
                };
                let zj = zs.get(j).copied().unwrap_or(6);
                let mut r_min = if zi == 1 && zj == 1 {
                    1.35
                } else if zi == 1 || zj == 1 {
                    1.55
                } else {
                    ((alvarez_radius(zi) + alvarez_radius(zj)) * 1.10).clamp(1.75, 2.85)
                };
                if geminal.contains(&key) {
                    r_min *= 0.72;
                }
                let diff = sub(pj, pi);
                let r2 = dot(diff, diff);
                if r2 < r_min * r_min {
                    let r = r2.sqrt();
                    let dir = if r > 1e-6 {
                        scale(diff, 1.0 / r)
                    } else {
                        // Deterministic tie-breaker if two atoms coincide exactly.
                        let angle = (i * 7 + j * 13) as f64;
                        [angle.cos(), angle.sin(), 0.25]
                    };
                    let mag = 0.45 * (r_min - r);
                    let push = scale(dir, mag);
                    if let Some(fi) = forces.get_mut(i) {
                        *fi = sub(*fi, push);
                    }
                    if let Some(fj) = forces.get_mut(j) {
                        *fj = add(*fj, push);
                    }
                }
            }
        }
        // 3. Capped damped step.
        let mut max_step = 0.0_f64;
        for (coord, &f) in coords.iter_mut().zip(&forces) {
            let n = norm(f);
            let step = if n > 0.12 { scale(f, 0.12 / n) } else { f };
            max_step = max_step.max(norm(step));
            *coord = add(*coord, step);
        }
        if max_step < 1e-4 {
            break;
        }
    }

    for (i, &id) in ctx.physical.iter().enumerate() {
        if let Some(&p) = coords.get(i) {
            positions.insert(id, p);
        }
    }
    for (h_i, (_, xyz)) in folded.iter_mut().enumerate() {
        if let Some(&p) = coords.get(n_phys + h_i) {
            *xyz = p;
        }
    }
}

fn fit_ring_frame(axis: V, hints: &[(V, usize)], count: usize) -> (V, V) {
    let reference = if dot(axis, [0., 0., 1.]).abs() < 0.9 {
        [0., 0., 1.]
    } else {
        [0., 1., 0.]
    };
    let u = unit(cross(axis, reference)).unwrap_or([0., 1., 0.]);
    let v = cross(axis, u);
    if hints.is_empty() || count == 0 {
        return (u, v);
    }
    let (mut a, mut b) = ([0.; 3], [0.; 3]);
    for &(hint, i) in hints {
        let angle = TAU * i as f64 / count as f64;
        a = add(a, scale(hint, angle.cos()));
        b = add(b, scale(hint, angle.sin()));
    }
    let mut best = (u, v, -1.0_f64);
    for sign in [1.0, -1.0] {
        let c = dot(a, u) + sign * dot(b, v);
        let s = dot(a, v) - sign * dot(b, u);
        let phase = s.atan2(c);
        let score = c.hypot(s);
        if score > best.2 {
            best = (
                add(scale(u, phase.cos()), scale(v, phase.sin())),
                scale(add(scale(u, -phase.sin()), scale(v, phase.cos())), sign),
                score,
            );
        }
    }
    (best.0, best.1)
}

fn centroid_of(ids: &[u64], positions: &HashMap<u64, V>) -> V {
    if ids.is_empty() {
        return [0.; 3];
    }
    let sum = ids.iter().fold([0.; 3], |acc, id| {
        add(acc, positions.get(id).copied().unwrap_or([0.; 3]))
    });
    scale(sum, 1.0 / ids.len() as f64)
}

fn atomic_number(symbol: &str) -> Option<u8> {
    ELEMENTS
        .iter()
        .position(|e| e.symbol == symbol)
        .and_then(|z| u8::try_from(z).ok())
}

fn is_metal_z(z: u8) -> bool {
    matches!(
        z,
        3 | 4
            | 11..=13
            | 19..=31
            | 37..=50
            | 55..=83
            | 87..=103
    )
}

fn main_group_valence_electrons(z: u8) -> Option<i32> {
    match z {
        5 | 13 => Some(3),
        6 | 14 | 32 => Some(4),
        7 | 15 | 33 | 51 => Some(5),
        8 | 16 | 34 | 52 => Some(6),
        9 | 17 | 35 | 53 | 85 => Some(7),
        2 | 10 | 18 | 36 | 54 | 86 => Some(8),
        _ => None,
    }
}

/// Alvarez (2008, Dalton Trans. 2832–2838) CSD single-bond covalent radii (Å),
/// indexed by atomic number `Z` (1..=103).
fn alvarez_radius(z: u8) -> f64 {
    const RADII: [f64; 104] = [
        0.00, // 0
        0.31, 0.28, // H, He
        1.28, 0.96, 0.84, 0.76, 0.71, 0.66, 0.57, 0.58, // Li..Ne
        1.66, 1.41, 1.21, 1.11, 1.07, 1.05, 1.02, 1.06, // Na..Ar
        2.03, 1.76, 1.70, 1.52, 1.45, 1.39, 1.39, 1.32, 1.26, 1.24, 1.32, 1.22, // K..Zn
        1.22, 1.20, 1.19, 1.20, 1.20, 1.16, // Ga..Kr
        2.20, 1.95, 1.90, 1.75, 1.64, 1.54, 1.47, 1.46, 1.42, 1.39, 1.45, 1.44, // Rb..Cd
        1.42, 1.39, 1.39, 1.38, 1.39, 1.40, // In..Xe
        2.44, 2.15, // Cs, Ba
        2.07, 2.04, 2.03, 2.01, 1.99, 1.98, 1.98, 1.96, 1.94, 1.92, 1.92, 1.89, 1.90, 1.87,
        1.87, // La..Lu
        1.75, 1.70, 1.62, 1.51, 1.44, 1.41, 1.36, 1.36, 1.32, // Hf..Hg
        1.45, 1.46, 1.48, 1.40, 1.50, 1.50, // Tl..Rn
        2.60, 2.21, // Fr, Ra
        2.15, 2.06, 2.00, 1.96, 1.90, 1.87, 1.80, 1.69, 1.66, 1.68, 1.65, 1.67, 1.73, 1.76,
        1.61, // Ac..Lr
    ];
    RADII.get(usize::from(z)).copied().unwrap_or(1.40)
}

fn haptic_metal_atom_distance(zm: u8, zc: u8) -> f64 {
    (alvarez_radius(zm) + alvarez_radius(zc)).clamp(1.85, 3.10)
}

fn ideal_distance(za: u8, zb: u8, order: u8) -> f64 {
    if za == 1 && zb == 1 {
        return 0.74;
    }
    let sum = alvarez_radius(za) + alvarez_radius(zb);
    let corr = match order {
        2 => 0.14,
        3 => 0.24,
        4 => 0.09,
        _ => 0.0,
    };
    (sum - corr).max(0.85)
}

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> Option<V> {
    let n = norm(a);
    (n > 1e-8).then(|| scale(a, 1.0 / n))
}

fn mat_vec(m: [V; 3], v: V) -> V {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

fn mat_mul(a: [V; 3], b: [V; 3]) -> [V; 3] {
    let [[b00, b01, b02], [b10, b11, b12], [b20, b21, b22]] = b;
    let c0 = [b00, b10, b20];
    let c1 = [b01, b11, b21];
    let c2 = [b02, b12, b22];
    [
        [dot(a[0], c0), dot(a[0], c1), dot(a[0], c2)],
        [dot(a[1], c0), dot(a[1], c1), dot(a[1], c2)],
        [dot(a[2], c0), dot(a[2], c1), dot(a[2], c2)],
    ]
}

fn axis_angle_rotation(axis: V, angle: f64) -> [V; 3] {
    let u = unit(axis).unwrap_or([0., 0., 1.]);
    let (c, s) = (angle.cos(), angle.sin());
    let t = 1.0 - c;
    let [x, y, z] = u;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// Rotation matrix mapping unit vector `from` onto unit vector `to`.
fn align_vec_rotation(from: V, to: V) -> [V; 3] {
    let a = unit(from).unwrap_or([1., 0., 0.]);
    let b = unit(to).unwrap_or([1., 0., 0.]);
    let d = dot(a, b).clamp(-1.0, 1.0);
    if d > 1.0 - 1e-7 {
        return [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    }
    if d < -1.0 + 1e-7 {
        let ref_v = if a[2].abs() < 0.9 {
            [0., 0., 1.]
        } else {
            [0., 1., 0.]
        };
        let perp = unit(cross(a, ref_v)).unwrap_or([0., 1., 0.]);
        return axis_angle_rotation(perp, PI);
    }
    let axis = cross(a, b);
    axis_angle_rotation(axis, d.acos())
}

#[cfg(test)]
mod tests;
