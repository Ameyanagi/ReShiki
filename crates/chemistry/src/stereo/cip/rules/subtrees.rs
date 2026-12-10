//! Exact equivalence classes of fully expanded, descriptor-free ligand subtrees.
//! Keys describe nodes of the hierarchical digraph (Hanson et al., 2018,
//! doi:10.1021/acs.jcim.8b00324), including the root distance of ring duplicates.
//! One ranking context has a fixed root and set of auxiliary descriptors.
use super::super::{
    Error, at, at_mut,
    digraph::{Descriptor, Digraph, EXPANDED, RING_DUPLICATE},
};
use std::collections::HashMap;

/// A class is only a proof of equality. Unequal or incomplete keys always go
/// through the usual CIP sequence rules. In particular the interned IDs have
/// no priority order. Child order is immaterial in a descriptor-free tree.
#[derive(Hash, Eq, PartialEq)]
struct Key {
    number: u8,
    isotope: u16,
    fraction: (u32, u32),
    flags: u8,
    duplicate_distance: i32,
    children: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Subtrees {
    classes: Vec<usize>,
    probes: usize,
    intern: HashMap<Key, usize>,
}
impl Subtrees {
    // Only inspect stored nodes. Expanding an unrelated ligand here could
    // spend the node budget on a branch the sequence rules never need.
    pub(super) fn equivalent(
        &mut self,
        g: &Digraph<'_>,
        a: usize,
        b: usize,
        min_probes: usize,
    ) -> Result<bool, Error> {
        if g.rule6_reference().is_some() {
            return Ok(false);
        }
        // Building an index for a large auxiliary graph is worthwhile only
        // if this particular sort does enough deep comparisons to amortize it.
        if self.classes.is_empty() {
            self.probes += 1;
            if self.probes < min_probes {
                return Ok(false);
            }
        }
        self.update(g)?;
        let a = g.edge(a)?;
        let b = g.edge(b)?;
        let class = *at(&self.classes, a.end)?;
        Ok(a.aux == Descriptor::None
            && b.aux == Descriptor::None
            && class != 0
            && class == *at(&self.classes, b.end)?)
    }

    fn update(&mut self, g: &Digraph<'_>) -> Result<(), Error> {
        let start = self.classes.len();
        let end = g.node_count();
        if start == end {
            return Ok(());
        }
        self.classes.resize(end, 0);
        // Children usually have larger IDs. A reroot for auxiliary labels can
        // reverse that order: as each subtree becomes complete, propagate its
        // class up to the first ancestor with an outstanding sibling.
        for id in (start..end).rev() {
            let mut node = id;
            while self.classify(g, node)? {
                let mut parent = None;
                for &e in g.node(node)?.stored_edges() {
                    let edge = g.edge(e)?;
                    if edge.end == node {
                        parent = Some(edge.begin);
                        break;
                    }
                }
                let Some(id) = parent else { break };
                node = id;
            }
        }
        Ok(())
    }
    fn classify(&mut self, g: &Digraph<'_>, id: usize) -> Result<bool, Error> {
        let n = g.node(id)?;
        // Bound rescans as children become complete on high-degree input.
        if *at(&self.classes, id)? != 0
            || !n.is_expanded()
            || n.aux != Descriptor::None
            || n.stored_edges().len() > 16
        {
            return Ok(false);
        }
        let mut children = Vec::new();
        for &e in n.stored_edges() {
            let e = g.edge(e)?;
            if e.begin == id {
                let child = *at(&self.classes, e.end)?;
                if child == 0 || e.aux != Descriptor::None {
                    return Ok(false);
                }
                children.push(child);
            }
        }
        children.sort_unstable();
        let next = self.intern.len() + 1;
        *at_mut(&mut self.classes, id)? = *self
            .intern
            .entry(Key {
                number: n.number,
                isotope: n.isotope,
                fraction: (n.fraction.0, n.fraction.1),
                flags: n.flags & !EXPANDED,
                duplicate_distance: if n.flags & RING_DUPLICATE != 0 {
                    n.distance
                } else {
                    0
                },
                children,
            })
            .or_insert(next);
        Ok(true)
    }
}
