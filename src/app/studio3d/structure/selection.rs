//! Smart selection by connectivity, chemistry and slab layers.
use super::{
    Lattice, SmartSelectKind, Structure, bfs_component, cross3, dot3, is_metal_element, len3,
    scale3,
};
use std::collections::{HashMap, HashSet, VecDeque};

impl Structure {
    /// Smart Selection: select chemical groups, ligands, rings, molecules, slab layers,
    /// adsorbates, or topological shells from the current ordered selection seed.
    pub(in super::super) fn smart_select(
        &self,
        seed: &[usize],
        kind: SmartSelectKind,
    ) -> Result<(Vec<usize>, String), String> {
        let n = self.atoms.len();
        if n == 0 {
            return Err("Structure has no atoms".into());
        }
        let valid_seed: Vec<usize> = seed.iter().copied().filter(|&i| i < n).collect();
        let adj = self.adjacency();
        let is_metal = |i: usize| {
            self.atoms
                .get(i)
                .is_some_and(|a| is_metal_element(&a.element))
        };
        let nonmetal_adjacency = || {
            let mut graph = adj.clone();
            for (i, neighbors) in graph.iter_mut().enumerate() {
                if is_metal(i) {
                    neighbors.clear();
                } else {
                    neighbors.retain(|&j| !is_metal(j));
                }
            }
            graph
        };

        let preserve_order = |set: &HashSet<usize>| -> Vec<usize> {
            let mut out = Vec::with_capacity(set.len());
            for &i in &valid_seed {
                if set.contains(&i) && !out.contains(&i) {
                    out.push(i);
                }
            }
            let mut rest: Vec<usize> = set.iter().copied().filter(|i| !out.contains(i)).collect();
            rest.sort_unstable();
            out.extend(rest);
            out
        };

        match kind {
            SmartSelectKind::Adsorbate => {
                let Some(cell) = self.cell else {
                    return Err("Adsorbate selection requires a periodic slab".into());
                };
                let (n_hat, max_sub_h, _) = self.slab_layer_info(&cell)?;
                let mut set = HashSet::new();
                let mut queue = VecDeque::new();
                for (i, atom) in self.atoms.iter().enumerate() {
                    if !is_metal_element(&atom.element) && dot3(atom.xyz, n_hat) > max_sub_h + 0.55
                    {
                        set.insert(i);
                        queue.push_back(i);
                    }
                }
                while let Some(u) = queue.pop_front() {
                    if let Some(nbs) = adj.get(u) {
                        for &v in nbs {
                            if !set.contains(&v)
                                && self
                                    .atoms
                                    .get(v)
                                    .is_some_and(|a| !is_metal_element(&a.element))
                            {
                                set.insert(v);
                                queue.push_back(v);
                            }
                        }
                    }
                }
                if set.is_empty() {
                    return Err("No surface adsorbates found above the top slab layer".into());
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected adsorbate ({cnt} atoms)")))
            }
            SmartSelectKind::Layer | SmartSelectKind::LayersBelow => {
                let Some(cell) = self.cell else {
                    return Err("Layer selection requires a periodic slab".into());
                };
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick a slab atom first to select its layer".into());
                };
                let (_, _, layers) = self.slab_layer_info(&cell)?;
                let Some(layer_idx) = layers.iter().position(|lay| lay.contains(&anchor)) else {
                    return Err("Selected atom is not in a substrate layer".into());
                };
                let mut set = HashSet::new();
                if kind == SmartSelectKind::Layer {
                    if let Some(lay) = layers.get(layer_idx) {
                        set.extend(lay.iter().copied());
                    }
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    Ok((
                        out,
                        format!("Selected slab layer {} ({cnt} atoms)", layer_idx + 1),
                    ))
                } else {
                    for lay in layers.iter().take(layer_idx + 1) {
                        set.extend(lay.iter().copied());
                    }
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    Ok((
                        out,
                        format!(
                            "Selected bottom {} {} ({cnt} atoms)",
                            layer_idx + 1,
                            if layer_idx == 0 { "layer" } else { "layers" }
                        ),
                    ))
                }
            }
            SmartSelectKind::Molecule => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick an atom first".into());
                };
                let mut set = HashSet::new();
                for &s in &valid_seed {
                    set.extend(bfs_component(&adj, s, None));
                }
                if set.is_empty() {
                    set.insert(anchor);
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected molecule ({cnt} atoms)")))
            }
            SmartSelectKind::Group => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick 1 atom (or 2 bonded atoms) to select a group".into());
                };
                // 2 bonded atoms A -> B: cut bond A-B and take B's substituent branch.
                if let [a, b] = *valid_seed.as_slice()
                    && adj.get(a).is_some_and(|nbs| nbs.contains(&b))
                {
                    let comp = bfs_component(&adj, b, Some((a, b)));
                    if !comp.contains(&a) {
                        let mut out = vec![b];
                        let mut rest: Vec<usize> = comp.into_iter().filter(|&i| i != b).collect();
                        rest.sort_unstable();
                        out.extend(rest);
                        let cnt = out.len();
                        return Ok((out, format!("Selected substituent group ({cnt} atoms)")));
                    }
                    // Bond A-B is inside a ring: select the ring system containing B.
                    if let Ok((ring, _)) = self.smart_select(&[b], SmartSelectKind::Ring) {
                        let cnt = ring.len();
                        return Ok((
                            ring,
                            format!("Bond is in a ring — selected ring system ({cnt} atoms)"),
                        ));
                    }
                }
                // 1 atom X: find Tarjan bridges in X's component and cut the bridge closest to core.
                let comp = bfs_component(&adj, anchor, None);
                if comp.len() <= 1 {
                    return Ok((vec![anchor], "Selected single atom".into()));
                }
                let bridges = tarjan_bridges(&adj, &comp);
                // Partition `comp` into 2-edge-connected blocks (dropping all bridges).
                let mut block_of: HashMap<usize, usize> = HashMap::new();
                let mut blocks: Vec<Vec<usize>> = Vec::new();
                for &u in &comp {
                    if block_of.contains_key(&u) {
                        continue;
                    }
                    let bid = blocks.len();
                    let mut blk = Vec::new();
                    let mut q = VecDeque::new();
                    block_of.insert(u, bid);
                    q.push_back(u);
                    while let Some(cur) = q.pop_front() {
                        blk.push(cur);
                        if let Some(nbs) = adj.get(cur) {
                            for &v in nbs {
                                let edge = (cur.min(v), cur.max(v));
                                if !bridges.contains(&edge) && !block_of.contains_key(&v) {
                                    block_of.insert(v, bid);
                                    q.push_back(v);
                                }
                            }
                        }
                    }
                    blocks.push(blk);
                }
                // Identify the core block: prefers metal center, else largest cyclic block (>= 3),
                // else heaviest atom with highest degree.
                let core_bid = blocks
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, blk)| {
                        let has_metal = blk.iter().any(|&i| {
                            self.atoms
                                .get(i)
                                .is_some_and(|a| is_metal_element(&a.element))
                        });
                        let is_ring = blk.len() >= 3;
                        let heavy = blk
                            .iter()
                            .filter(|&&i| self.atoms.get(i).is_some_and(|a| a.element != "H"))
                            .count();
                        let deg: usize = blk.iter().map(|&i| adj.get(i).map_or(0, Vec::len)).sum();
                        (has_metal, is_ring, blk.len(), heavy, deg)
                    })
                    .map_or(0, |(bid, _)| bid);
                let anchor_bid = block_of.get(&anchor).copied().unwrap_or(0);
                if anchor_bid == core_bid {
                    // Anchor is in the core ring system or central atom; select that core (or molecule if acyclic).
                    let set: HashSet<usize> = match blocks.get(core_bid) {
                        Some(core) if core.len() >= 3 => core.iter().copied().collect(),
                        _ => comp,
                    };
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    return Ok((out, format!("Selected core group ({cnt} atoms)")));
                }
                // Find the unique bridge-tree path from `anchor_bid` to `core_bid`, and cut the
                // bridge incident to `core_bid` so the entire substituent attached to the core is chosen.
                let mut tree_adj: Vec<Vec<(usize, (usize, usize))>> =
                    vec![Vec::new(); blocks.len()];
                for &(u, v) in &bridges {
                    if let (Some(&bu), Some(&bv)) = (block_of.get(&u), block_of.get(&v))
                        && bu != bv
                    {
                        if let Some(list) = tree_adj.get_mut(bu) {
                            list.push((bv, (u, v)));
                        }
                        if let Some(list) = tree_adj.get_mut(bv) {
                            list.push((bu, (u, v)));
                        }
                    }
                }
                let mut parent: HashMap<usize, (usize, (usize, usize))> = HashMap::new();
                let mut q = VecDeque::new();
                q.push_back(anchor_bid);
                let mut seen = HashSet::new();
                seen.insert(anchor_bid);
                while let Some(cur) = q.pop_front() {
                    if cur == core_bid {
                        break;
                    }
                    if let Some(edges) = tree_adj.get(cur) {
                        for &(nxt, edge) in edges {
                            if seen.insert(nxt) {
                                parent.insert(nxt, (cur, edge));
                                q.push_back(nxt);
                            }
                        }
                    }
                }
                let cut_edge = parent.get(&core_bid).map(|&(_, edge)| edge);
                let branch = bfs_component(&adj, anchor, cut_edge);
                let out = preserve_order(&branch);
                let cnt = out.len();
                Ok((out, format!("Selected group ({cnt} atoms)")))
            }
            SmartSelectKind::Ligand => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick a ligand or metal atom first".into());
                };
                let nm_adj = nonmetal_adjacency();
                if is_metal(anchor) {
                    // From a metal center, select all directly coordinated nonmetal ligands.
                    let mut set = HashSet::new();
                    if let Some(nbs) = adj.get(anchor) {
                        for &nb in nbs {
                            if !is_metal(nb) {
                                set.extend(bfs_component(&nm_adj, nb, None));
                            }
                        }
                    }
                    if set.is_empty() {
                        return Err("No ligands coordinated to this metal atom".into());
                    }
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    Ok((out, format!("Selected coordinated ligands ({cnt} atoms)")))
                } else {
                    let lig = bfs_component(&nm_adj, anchor, None);
                    let mut metals = HashSet::new();
                    for &u in &lig {
                        if let Some(nbs) = adj.get(u) {
                            for &v in nbs {
                                if is_metal(v) {
                                    metals.insert(v);
                                }
                            }
                        }
                    }
                    if metals.is_empty() {
                        return Err(
                            "Selected fragment is not coordinated to a metal (use Group or Molecule)"
                                .into(),
                        );
                    }
                    let out = preserve_order(&lig);
                    let cnt = out.len();
                    let kind_lbl = if metals.len() > 1 {
                        "bridging ligand"
                    } else {
                        "ligand"
                    };
                    Ok((out, format!("Selected {kind_lbl} ({cnt} atoms)")))
                }
            }
            SmartSelectKind::Ring => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick an atom in a ring first".into());
                };
                // Prefer nonmetal edges so chelates / metallacycles don't merge separate ligands.
                let ring_adj = if is_metal(anchor) {
                    adj
                } else {
                    nonmetal_adjacency()
                };
                let comp = bfs_component(&ring_adj, anchor, None);
                let bridges = tarjan_bridges(&ring_adj, &comp);
                let mut set = HashSet::new();
                let mut q = VecDeque::new();
                set.insert(anchor);
                q.push_back(anchor);
                while let Some(cur) = q.pop_front() {
                    if let Some(nbs) = ring_adj.get(cur) {
                        for &v in nbs {
                            let edge = (cur.min(v), cur.max(v));
                            if !bridges.contains(&edge) && set.insert(v) {
                                q.push_back(v);
                            }
                        }
                    }
                }
                if set.len() < 3 {
                    return Err("Selected atom is not part of a ring".into());
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected ring system ({cnt} atoms)")))
            }
            SmartSelectKind::SameElement => {
                if valid_seed.is_empty() {
                    return Err("Pick an atom first".into());
                }
                let els: HashSet<&str> = valid_seed
                    .iter()
                    .filter_map(|&i| self.atoms.get(i).map(|a| a.element.as_str()))
                    .collect();
                let scope: HashSet<usize> = if self.cell.is_some() {
                    (0..n).collect()
                } else {
                    let mut sc = HashSet::new();
                    for &s in &valid_seed {
                        sc.extend(bfs_component(&adj, s, None));
                    }
                    sc
                };
                let set: HashSet<usize> = scope
                    .into_iter()
                    .filter(|&i| {
                        self.atoms
                            .get(i)
                            .is_some_and(|a| els.contains(a.element.as_str()))
                    })
                    .collect();
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected {cnt} matching-element atoms")))
            }
            SmartSelectKind::Grow => {
                if valid_seed.is_empty() {
                    return Err("Pick at least one atom to grow selection".into());
                }
                let mut set: HashSet<usize> = valid_seed.iter().copied().collect();
                for &u in &valid_seed {
                    if let Some(nbs) = adj.get(u) {
                        set.extend(nbs.iter().copied());
                    }
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Grew selection to {cnt} atoms")))
            }
            SmartSelectKind::Shrink => {
                if valid_seed.len() <= 1 {
                    return Err("Selection cannot shrink further".into());
                }
                let cur: HashSet<usize> = valid_seed.iter().copied().collect();
                let mut interior = HashSet::new();
                for &u in &valid_seed {
                    let all_in = adj
                        .get(u)
                        .is_some_and(|nbs| !nbs.is_empty() && nbs.iter().all(|v| cur.contains(v)));
                    if all_in {
                        interior.insert(u);
                    }
                }
                if interior.is_empty()
                    && let Some(&first) = valid_seed.first()
                {
                    interior.insert(first);
                }
                let out = preserve_order(&interior);
                let cnt = out.len();
                Ok((out, format!("Shrank selection to {cnt} atoms")))
            }
            SmartSelectKind::Invert => {
                let cur: HashSet<usize> = valid_seed.iter().copied().collect();
                // Prefer inverting within the current molecule; fall back to whole structure.
                let mol_scope: HashSet<usize> = if self.cell.is_none()
                    && let Some(&anchor) = valid_seed.first()
                {
                    let m = bfs_component(&adj, anchor, None);
                    if m.len() > cur.len() && cur.is_subset(&m) {
                        m
                    } else {
                        (0..n).collect()
                    }
                } else {
                    (0..n).collect()
                };
                let inv: HashSet<usize> = mol_scope.difference(&cur).copied().collect();
                let mut out: Vec<usize> = inv.into_iter().collect();
                out.sort_unstable();
                let cnt = out.len();
                Ok((out, format!("Inverted selection ({cnt} atoms)")))
            }
        }
    }

    /// Cluster substrate atoms of a periodic slab into bottom-to-top atomic layers along `a × b`.
    #[allow(clippy::type_complexity)]
    fn slab_layer_info(&self, cell: &Lattice) -> Result<([f64; 3], f64, Vec<Vec<usize>>), String> {
        let (va, vb, vc) = (cell.vectors[0], cell.vectors[1], cell.vectors[2]);
        let raw_n = cross3(va, vb);
        let nl = len3(raw_n);
        if nl < 1e-6 {
            return Err("Degenerate slab surface vectors".into());
        }
        let mut n_hat = scale3(raw_n, 1.0 / nl);
        if dot3(n_hat, vc) < 0.0 {
            n_hat = scale3(n_hat, -1.0);
        }
        let c_height = dot3(vc, n_hat).abs().max(1.0);
        let has_metal = self.has_metals();
        let mut sub_heights: Vec<(usize, f64)> = self
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| !has_metal || is_metal_element(&a.element))
            .map(|(i, a)| {
                let h = dot3(a.xyz, n_hat).rem_euclid(c_height);
                (i, h)
            })
            .collect();
        if sub_heights.is_empty() {
            return Err("No substrate atoms found".into());
        }
        sub_heights.sort_by(|a, b| a.1.total_cmp(&b.1));
        // Find the largest circular gap (vacuum) to unwrap any boundary-crossing slab.
        let mut best_gap = -1.0_f64;
        let mut start_k = 0usize;
        for (k, &(_, h1)) in sub_heights.iter().enumerate() {
            let next_k = (k + 1) % sub_heights.len();
            let Some(&(_, next_h)) = sub_heights.get(next_k) else {
                continue;
            };
            let h2 = next_h + if next_k == 0 { c_height } else { 0.0 };
            let gap = h2 - h1;
            if gap > best_gap {
                best_gap = gap;
                start_k = next_k;
            }
        }
        let Some(&(_, base_h)) = sub_heights.get(start_k) else {
            return Err("No substrate atoms found".into());
        };
        let mut ordered: Vec<(usize, f64)> = Vec::with_capacity(sub_heights.len());
        for off in 0..sub_heights.len() {
            let Some(&(idx, h)) = sub_heights.get((start_k + off) % sub_heights.len()) else {
                continue;
            };
            let unwrapped = if h < base_h {
                h + c_height - base_h
            } else {
                h - base_h
            };
            ordered.push((idx, unwrapped));
        }
        let mut layers: Vec<Vec<usize>> = Vec::new();
        let mut prev_h = f64::NEG_INFINITY;
        for (idx, h) in ordered {
            if layers.is_empty() || h - prev_h > 0.55 {
                layers.push(vec![idx]);
            } else if let Some(last) = layers.last_mut() {
                last.push(idx);
            }
            prev_h = h;
        }
        let max_sub_h = self
            .atoms
            .iter()
            .filter(|a| !has_metal || is_metal_element(&a.element))
            .map(|a| dot3(a.xyz, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        Ok((n_hat, max_sub_h, layers))
    }
}

fn tarjan_bridges(adj: &[Vec<usize>], nodes: &HashSet<usize>) -> HashSet<(usize, usize)> {
    struct State<'a> {
        adj: &'a [Vec<usize>],
        nodes: &'a HashSet<usize>,
        timer: usize,
        disc: HashMap<usize, usize>,
        low: HashMap<usize, usize>,
        bridges: HashSet<(usize, usize)>,
    }

    fn dfs(u: usize, parent: Option<usize>, st: &mut State<'_>) {
        st.timer += 1;
        let t = st.timer;
        st.disc.insert(u, t);
        st.low.insert(u, t);
        let Some(neighbors) = st.adj.get(u) else {
            return;
        };
        for &v in neighbors {
            if !st.nodes.contains(&v) {
                continue;
            }
            if parent == Some(v) {
                continue;
            }
            if let Some(&dv) = st.disc.get(&v) {
                if let Some(lu) = st.low.get_mut(&u) {
                    *lu = (*lu).min(dv);
                }
            } else {
                dfs(v, Some(u), st);
                let lv = st.low.get(&v).copied().unwrap_or(usize::MAX);
                if let Some(lu) = st.low.get_mut(&u) {
                    *lu = (*lu).min(lv);
                }
                if lv > t {
                    let edge = if u < v { (u, v) } else { (v, u) };
                    st.bridges.insert(edge);
                }
            }
        }
    }

    let mut st = State {
        adj,
        nodes,
        timer: 0,
        disc: HashMap::with_capacity(nodes.len()),
        low: HashMap::with_capacity(nodes.len()),
        bridges: HashSet::new(),
    };
    let mut sorted: Vec<usize> = nodes.iter().copied().collect();
    sorted.sort_unstable();
    for u in sorted {
        if !st.disc.contains_key(&u) {
            dfs(u, None, &mut st);
        }
    }
    st.bridges
}
