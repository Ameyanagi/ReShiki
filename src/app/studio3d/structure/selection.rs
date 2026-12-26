//! Smart selection by connectivity, chemistry and slab layers.
use super::{Lattice, SmartSelectKind, Structure, bfs_component, dot3, is_metal_element};
use std::collections::{HashMap, HashSet, VecDeque};

impl Structure {
    /// The component containing the picked atom with all metal contacts
    /// and the measurement center cut. This works for chelates and for
    /// imported structures without explicit metal-to-ligand bonds.
    pub(in super::super) fn buried_ligand(&self, seed: usize, center: usize) -> Vec<usize> {
        let mut graph = self.nonmetal_adjacency(self.with_displayed_bonds().adjacency());
        for neighbors in &mut graph {
            neighbors.retain(|&i| i != center);
        }
        bfs_component(&graph, seed, None).into_iter().collect()
    }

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
        let preserve_order = |mut set: HashSet<usize>| -> Vec<usize> {
            let mut out = Vec::with_capacity(set.len());
            for &i in &valid_seed {
                if set.remove(&i) {
                    out.push(i);
                }
            }
            let mut rest: Vec<usize> = set.into_iter().collect();
            rest.sort_unstable();
            out.extend(rest);
            out
        };

        // A box or lasso may seed every atom of the same molecule.
        let seeded_components = || {
            let mut seen = HashSet::new();
            for &seed in &valid_seed {
                if !seen.contains(&seed) {
                    seen.extend(bfs_component(&adj, seed, None));
                }
            }
            seen
        };

        match kind {
            SmartSelectKind::Adsorbate => {
                let Some(cell) = self.cell else {
                    return Err("Adsorbate selection requires a periodic slab".into());
                };
                let set = self.slab_surface(cell).adsorbates;
                if set.is_empty() {
                    return Err("No surface adsorbates found".into());
                }
                let out = preserve_order(set);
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
                let layers = self.slab_layers(cell)?;
                let Some(layer_idx) = layers.iter().position(|lay| lay.contains(&anchor)) else {
                    return Err("Selected atom is not in a substrate layer".into());
                };
                let mut set = HashSet::new();
                if kind == SmartSelectKind::Layer {
                    if let Some(lay) = layers.get(layer_idx) {
                        set.extend(lay.iter().copied());
                    }
                    let out = preserve_order(set);
                    let cnt = out.len();
                    Ok((
                        out,
                        format!("Selected slab layer {} ({cnt} atoms)", layer_idx + 1),
                    ))
                } else {
                    for lay in layers.iter().take(layer_idx + 1) {
                        set.extend(lay.iter().copied());
                    }
                    let out = preserve_order(set);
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
                if valid_seed.is_empty() {
                    return Err("Pick an atom first".into());
                }
                let out = preserve_order(seeded_components());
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
                let (set, label) = match self.select_group_in_graph(&adj, &adj, anchor) {
                    Some(res) => res,
                    None => {
                        let nm_adj = self.nonmetal_adjacency(adj.clone());
                        self.select_group_in_graph(&nm_adj, &adj, anchor)
                            .unwrap_or_else(|| (HashSet::from([anchor]), "Selected single atom"))
                    }
                };
                let out = preserve_order(set);
                let cnt = out.len();
                let msg = if cnt <= 1 {
                    "Selected single atom".into()
                } else {
                    format!("{label} ({cnt} atoms)")
                };
                Ok((out, msg))
            }
            SmartSelectKind::Ligand => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick a ligand or metal atom first".into());
                };
                let nm_adj = self.nonmetal_adjacency(adj.clone());
                if is_metal(anchor) {
                    // From a metal center, select all directly coordinated nonmetal ligands.
                    let mut set = HashSet::new();
                    if let Some(nbs) = adj.get(anchor) {
                        for &nb in nbs {
                            if !is_metal(nb) && !set.contains(&nb) {
                                set.extend(bfs_component(&nm_adj, nb, None));
                            }
                        }
                    }
                    if set.is_empty() {
                        return Err("No ligands coordinated to this metal atom".into());
                    }
                    let out = preserve_order(set);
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
                    let out = preserve_order(lig);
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
                    adj.clone()
                } else {
                    self.nonmetal_adjacency(adj.clone())
                };
                let start = self
                    .terminal_nonmetal_h_parent(anchor, &ring_adj)
                    .unwrap_or(anchor);
                let comp = bfs_component(&ring_adj, start, None);
                let bridges = tarjan_bridges(&ring_adj, &comp);
                let mut set = HashSet::new();
                let mut q = VecDeque::new();
                set.insert(start);
                q.push_back(start);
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
                self.attach_terminal_hydrogens(&mut set, &adj);
                let out = preserve_order(set);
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
                    seeded_components()
                };
                let set: HashSet<usize> = scope
                    .into_iter()
                    .filter(|&i| {
                        self.atoms
                            .get(i)
                            .is_some_and(|a| els.contains(a.element.as_str()))
                    })
                    .collect();
                let out = preserve_order(set);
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
                let out = preserve_order(set);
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
                let out = preserve_order(interior);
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

    /// If `atom` is a terminal hydrogen bonded to a single non-metal heavy atom in `graph`,
    /// return that parent atom so clicking a ring/group H selects its parent ring/group
    /// (while keeping metal hydrides `M-H` selectable as standalone ligands).
    fn terminal_nonmetal_h_parent(&self, atom: usize, graph: &[Vec<usize>]) -> Option<usize> {
        if self.atoms.get(atom).is_some_and(|a| a.element == "H")
            && let Some(nbs) = graph.get(atom)
            && nbs.len() == 1
            && let Some(&nb) = nbs.first()
            && self
                .atoms
                .get(nb)
                .is_some_and(|a| a.element != "H" && !is_metal_element(&a.element))
        {
            return Some(nb);
        }
        None
    }

    /// Include terminal hydrogens directly bonded to non-metal atoms already in `set`.
    fn attach_terminal_hydrogens(&self, set: &mut HashSet<usize>, full_adj: &[Vec<usize>]) {
        let members: Vec<usize> = set.iter().copied().collect();
        for u in members {
            if self
                .atoms
                .get(u)
                .is_some_and(|a| a.element != "H" && !is_metal_element(&a.element))
                && let Some(nbs) = full_adj.get(u)
            {
                for &v in nbs {
                    if self.terminal_nonmetal_h_parent(v, full_adj) == Some(u) {
                        set.insert(v);
                    }
                }
            }
        }
    }

    /// Select a chemical group around `anchor` within `adj`, attaching terminal hydrogens
    /// from `full_adj`. Returns `None` when `anchor` is a non-metal atom merged into a
    /// metal-containing cyclic core (such as η⁵-Cp or κ²-bpy) so the caller can re-run on
    /// the non-metal subgraph without grabbing the metal center.
    fn select_group_in_graph(
        &self,
        adj: &[Vec<usize>],
        full_adj: &[Vec<usize>],
        anchor: usize,
    ) -> Option<(HashSet<usize>, &'static str)> {
        let focus = self
            .terminal_nonmetal_h_parent(anchor, adj)
            .unwrap_or(anchor);
        let comp = bfs_component(adj, focus, None);
        if comp.len() <= 1 {
            return Some((HashSet::from([anchor]), "Selected single atom"));
        }
        if comp.len() == 2
            && !comp.iter().any(|&u| {
                self.atoms
                    .get(u)
                    .is_some_and(|a| is_metal_element(&a.element))
            })
        {
            return Some((comp, "Selected group"));
        }
        let bridges = tarjan_bridges(adj, &comp);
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
        let block_has_metal = |blk: &[usize]| {
            blk.iter().any(|&i| {
                self.atoms
                    .get(i)
                    .is_some_and(|a| is_metal_element(&a.element))
            })
        };
        // Identify the core block: prefers metal center, else largest cyclic block (>= 3),
        // else heaviest atom with highest heavy-atom degree (e.g. P in PMe3, central C in tBu).
        let core_bid = blocks
            .iter()
            .enumerate()
            .max_by_key(|(_, blk)| {
                let has_metal = block_has_metal(blk);
                let is_ring = blk.len() >= 3;
                let heavy = blk
                    .iter()
                    .filter(|&&i| self.atoms.get(i).is_some_and(|a| a.element != "H"))
                    .count();
                let heavy_deg: usize = blk
                    .iter()
                    .map(|&i| {
                        adj.get(i).map_or(0, |nbs| {
                            nbs.iter()
                                .filter(|&&nb| self.atoms.get(nb).is_some_and(|a| a.element != "H"))
                                .count()
                        })
                    })
                    .sum();
                let deg: usize = blk.iter().map(|&i| adj.get(i).map_or(0, Vec::len)).sum();
                (has_metal, is_ring, blk.len(), heavy, heavy_deg, deg)
            })
            .map_or(0, |(bid, _)| bid);
        let anchor_bid = block_of.get(&focus).copied().unwrap_or(0);
        if anchor_bid == core_bid {
            let core = blocks.get(core_bid)?;
            let focus_is_metal = self
                .atoms
                .get(focus)
                .is_some_and(|a| is_metal_element(&a.element));
            if !focus_is_metal && block_has_metal(core) {
                return None;
            }
            // Anchor is in the core ring system or central atom; select that core + its
            // terminal hydrogens (or whole molecule if acyclic).
            let mut set: HashSet<usize> = if core.len() >= 3 {
                core.iter().copied().collect()
            } else {
                comp
            };
            if core.len() >= 3 {
                self.attach_terminal_hydrogens(&mut set, full_adj);
            }
            return Some((set, "Selected core group"));
        }
        // Build the bridge tree and find the unique path from `anchor_bid` to `core_bid`.
        let mut tree_adj: Vec<Vec<(usize, (usize, usize))>> = vec![Vec::new(); blocks.len()];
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
        // Reconstruct path: `steps` holds `(bid, edge_entering_bid)` from `anchor_bid` to `core_bid`.
        let mut rev = Vec::new();
        let mut cur = core_bid;
        while let Some(&(prev, edge)) = parent.get(&cur) {
            rev.push((cur, edge));
            cur = prev;
        }
        rev.reverse();
        let is_terminal_h_block = |bid: usize| {
            blocks.get(bid).is_some_and(|blk| {
                blk.len() == 1
                    && blk
                        .first()
                        .and_then(|&idx| self.atoms.get(idx))
                        .is_some_and(|a| a.element == "H")
                    && tree_adj.get(bid).is_some_and(|e| e.len() == 1)
            })
        };
        let cut_edge = if let Some(&(next_bid, first_edge)) = rev.first() {
            let anchor_is_ring = blocks.get(anchor_bid).is_some_and(|blk| blk.len() >= 3);
            let anchor_has_heavy_branch = tree_adj.get(anchor_bid).is_some_and(|edges| {
                edges
                    .iter()
                    .any(|&(nb, _)| nb != next_bid && !is_terminal_h_block(nb))
            });
            if anchor_is_ring && !anchor_has_heavy_branch {
                // Terminal ring (e.g. outer phenyl in Ph-Ph-Naph or Ph-CH2-Ph): select just that ring.
                Some(first_edge)
            } else {
                // Walk toward `core_bid` and stop at the first ring or metal block so
                // substituents on a secondary ring (e.g. -CF3 on Naph-Ph-CF3) pick just -CF3.
                rev.iter()
                    .find(|&&(bid, _)| {
                        blocks
                            .get(bid)
                            .is_some_and(|blk| blk.len() >= 3 || block_has_metal(blk))
                    })
                    .or_else(|| rev.last())
                    .map(|&(_, edge)| edge)
            }
        } else {
            None
        };
        let mut branch = bfs_component(adj, focus, cut_edge);
        self.attach_terminal_hydrogens(&mut branch, full_adj);
        Some((branch, "Selected group"))
    }

    /// Cluster substrate atoms of a periodic slab into bottom-to-top atomic layers along `a × b`.
    fn slab_layers(&self, cell: Lattice) -> Result<Vec<Vec<usize>>, String> {
        let n_hat = cell.surface_normal()?;
        let surface = self.slab_surface(cell);
        let mut ordered: Vec<_> = surface
            .atoms
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !surface.adsorbates.contains(i))
            .map(|(i, (_, p))| (i, dot3(p, n_hat)))
            .collect();
        ordered.sort_by(|a, b| a.1.total_cmp(&b.1));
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
        Ok(layers)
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
