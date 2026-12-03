//! Atomic full CIP labeling adapted from RDKit CIPLabeler.cpp (2026.09.1).
//! Copyright (C) 2020 Schrödinger, LLC. BSD-3-Clause; see licenses/rdkit/.
use super::{
    Error, Molecule, at, at_mut,
    configuration::{Configuration, PrimaryLabel, Target},
    digraph::{Descriptor, Digraph},
    invalid,
    rules::{Iterations, Rules},
};
use crate::stereo::perception::State;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// Two absent or empty selections mean the whole molecule. A nonempty
    /// selection restricts labeling to the supplied indices on each side,
    /// matching the native Python wrapper's truthiness-based selection.
    pub atoms: Option<Vec<usize>>,
    pub bonds: Option<Vec<usize>>,
    /// Shared comparison budget for both passes; zero means unlimited.
    pub max_iterations: u32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            atoms: None,
            bonds: None,
            max_iterations: 1_250_000,
        }
    }
}

#[derive(Debug)]
pub struct Assignment {
    pub state: State,
    /// Computed neighbor orders and labels written by this pass. Unselected
    /// centers retain their existing labels; unresolved selected labels clear.
    pub labels: Vec<PrimaryLabel>,
    pub warning: Option<&'static str>,
}

fn selected(selection: Option<&[usize]>, size: usize) -> Result<Vec<usize>, Error> {
    let Some(selection) = selection else {
        return Ok((0..size).collect());
    };
    if selection.len() > 300_000 {
        return Err(Error::Limit);
    }
    let mut flags = vec![false; size];
    for &index in selection {
        *at_mut(&mut flags, index)? = true;
    }
    Ok(flags
        .into_iter()
        .enumerate()
        .filter_map(|(i, yes)| yes.then_some(i))
        .collect())
}

fn configurations(molecule: &Molecule<'_>) -> Result<Vec<Configuration>, Error> {
    let mut configurations = Vec::new();
    let state = molecule.state;
    for atom in 0..state.graph.atoms.len() {
        let metadata = at(&state.metadata.atoms, atom)?;
        match metadata.chiral_tag {
            1 | 2 => {
                let configuration = Configuration::tetrahedral(molecule, atom)?;
                if configuration.carriers().len() == 4 {
                    configurations.push(configuration);
                }
            }
            5 if matches!(metadata.chiral_permutation, Some(1 | 2))
                && crate::stereo::allene::terminals(&state.graph, atom).is_some() =>
            {
                configurations.push(Configuration::extended_tetrahedral(molecule, atom)?)
            }
            _ => (),
        }
    }
    for bond in 0..state.graph.bonds.len() {
        let endpoints = at(&state.graph.bonds, bond)?;
        let foci = [endpoints.a, endpoints.b];
        let configuration = match at(&state.metadata.bonds, bond)?.stereo {
            2 | 4 if endpoints.order == 2 => Configuration::sp2(molecule, bond, foci, 4)?,
            3 | 5 if endpoints.order == 2 => Configuration::sp2(molecule, bond, foci, 5)?,
            cfg @ (6 | 7) if endpoints.order == 1 => {
                Configuration::atropisomer(molecule, bond, foci, cfg)?
            }
            _ => continue,
        };
        if configuration.carriers().len() == 2 {
            configurations.push(configuration);
        }
    }
    Ok(configurations)
}

// Bound each centre's graph storage as well as its node, visit-map and work
// limits. Only one graph is alive at a time.
const STORAGE_UNITS: usize = 16_000_000;
fn bounded(graph: &Digraph<'_>) -> Result<(), Error> {
    if graph.storage_units() > STORAGE_UNITS {
        return Err(Error::Limit);
    }
    Ok(())
}

fn auxiliary<'a>(
    configurations: &mut [Configuration],
    center: usize,
    molecule: &mut Molecule<'a>,
    graph: &mut Digraph<'a>,
    rules: &Rules,
    iterations: &mut Iterations,
) -> Result<(), Error> {
    let mut candidates = Vec::new();
    for (index, configuration) in configurations.iter().enumerate() {
        if index == center {
            continue;
        }
        let mut seen = false;
        for &atom in configuration.foci() {
            seen |= graph.seen_atom(atom)?;
        }
        if !seen {
            continue;
        }
        for node in graph.nodes_for_atom(molecule, configuration.focus()?)? {
            if graph.node(node)?.is_duplicate() {
                continue;
            }
            let mut low = node;
            if let Target::Bond(_) = configuration.target() {
                let other = *at(configuration.foci(), 1)?;
                for edge in graph.edges_to_atom(molecule, node, other)? {
                    let other = graph.edge(edge)?.other(node)?;
                    if graph.node(other)?.distance < graph.node(node)?.distance {
                        low = other;
                    }
                }
            }
            if !graph.node(low)?.is_duplicate() {
                if candidates.len() >= 2_000_000 {
                    return Err(Error::Limit);
                }
                let distance = graph.node(low)?.distance;
                candidates.push((low, index, distance));
            }
        }
    }
    candidates.sort_by_key(|&(_, _, distance)| std::cmp::Reverse(distance));
    let mut queue = BTreeMap::new();
    let mut previous = i32::MAX;
    for (node, configuration, distance) in candidates {
        if distance < previous {
            for (node, label) in std::mem::take(&mut queue) {
                graph.set_node_aux(node, label)?;
            }
            previous = distance;
        }
        let label = at_mut(configurations, configuration)?
            .label_at(molecule, graph, node, rules, iterations)?;
        // RDKit #9577: the later configuration at the same node wins.
        queue.insert(node, label);
    }
    for (node, label) in queue {
        graph.set_node_aux(node, label)?;
    }
    Ok(())
}

fn primary(
    configuration: &Configuration,
    descriptor: Descriptor,
    molecule: &Molecule<'_>,
) -> Result<PrimaryLabel, Error> {
    let label = configuration.primary_label(descriptor)?;
    if let (Target::Bond(bond), Some((_, atoms))) = (label.target, label.bond_stereo) {
        let endpoints = at(&molecule.state.graph.bonds, bond)?;
        for (endpoint, control) in [endpoints.a, endpoints.b].into_iter().zip(atoms) {
            if !at(&molecule.adjacent, endpoint)?
                .iter()
                .any(|&(neighbor, _)| neighbor == control)
            {
                return Err(invalid(
                    "CIP control atom is not adjacent to its bond endpoint",
                ));
            }
        }
    }
    Ok(label)
}

pub const BUDGET_WARNING: &str = "Some CIP descriptors were omitted because stereochemical ranking reached its calculation limit.";

fn resolve<'a>(
    configurations: &mut [Configuration],
    i: usize,
    molecule: &mut Molecule<'a>,
    graph: &mut Digraph<'a>,
    iterations: &mut Iterations,
) -> Result<Descriptor, Error> {
    let descriptor =
        at_mut(configurations, i)?.label(molecule, graph, &Rules::constitutional(), iterations)?;
    bounded(graph)?;
    if descriptor != Descriptor::Unknown {
        return Ok(descriptor);
    }
    let full = Rules::full();
    auxiliary(configurations, i, molecule, graph, &full, iterations)?;
    bounded(graph)?;
    let descriptor = at_mut(configurations, i)?.label(molecule, graph, &full, iterations)?;
    bounded(graph)?;
    Ok(descriptor)
}

/// Evaluate on detached graphs and publish only a complete successful result.
/// Input chemical state, cached labels and ring order remain untouched on error.
pub fn assign(input: &State, options: &Options) -> Result<Assignment, Error> {
    assign_inner(input, options, false)
}

/// Compute optional drawing labels, preserving the drawing's chemical stereo
/// and any completed labels if a comparison, node or storage budget runs out.
pub fn assign_for_display(input: &State) -> Result<Assignment, Error> {
    match assign_inner(input, &Options::default(), true) {
        Err(error) if error.is_budget() => {
            // A whole-molecule preparation limit was reached before ranking.
            let mut state = input.clone();
            for atom in &mut state.properties.atoms {
                atom.cip_code = None;
            }
            state.properties.bond_codes.fill(None);
            Ok(Assignment {
                state,
                labels: Vec::new(),
                warning: Some(BUDGET_WARNING),
            })
        }
        result => result,
    }
}

fn assign_inner(input: &State, options: &Options, for_display: bool) -> Result<Assignment, Error> {
    let mut iterations = Iterations::new(options.max_iterations);
    assign_with_iterations(input, options, for_display, &mut iterations)
}

fn assign_with_iterations(
    input: &State,
    options: &Options,
    for_display: bool,
    iterations: &mut Iterations,
) -> Result<Assignment, Error> {
    let mut prepared = std::borrow::Cow::Borrowed(input);
    for (index, bond) in input.metadata.bonds.iter().enumerate() {
        // RDKit #9577 skips out-of-range controls; strict metadata validation
        // would reject them before the configuration is considered.
        if matches!(bond.stereo, 2..=5)
            && bond
                .stereo_atoms
                .iter()
                .any(|&a| a >= input.graph.atoms.len())
        {
            let bond = at_mut(&mut prepared.to_mut().metadata.bonds, index)?;
            bond.stereo = 0;
            bond.stereo_atoms.clear();
        }
    }
    let mut molecule = Molecule::new(&prepared)?;
    let all = options.atoms.as_ref().is_none_or(Vec::is_empty)
        && options.bonds.as_ref().is_none_or(Vec::is_empty);
    let atoms = selected(
        (!all).then(|| options.atoms.as_deref().unwrap_or(&[])),
        input.graph.atoms.len(),
    )?;
    let bonds = selected(
        (!all).then(|| options.bonds.as_deref().unwrap_or(&[])),
        input.graph.bonds.len(),
    )?;
    let mut configurations = configurations(&molecule)?;
    let mut valid_bonds = vec![false; input.graph.bonds.len()];
    for configuration in &configurations {
        if let Target::Bond(bond) = configuration.target() {
            *at_mut(&mut valid_bonds, bond)? = true;
        }
    }
    let invalid_bonds: Vec<_> = molecule
        .state
        .metadata
        .bonds
        .iter()
        .zip(valid_bonds)
        .enumerate()
        .filter_map(|(i, (bond, valid))| (matches!(bond.stereo, 2..=7) && !valid).then_some(i))
        .collect();
    if !invalid_bonds.is_empty() {
        drop(molecule);
        for bond in invalid_bonds {
            let bond = at_mut(&mut prepared.to_mut().metadata.bonds, bond)?;
            bond.stereo = 0;
            bond.stereo_atoms.clear();
        }
        molecule = Molecule::new(&prepared)?;
    }
    let mut pending: VecDeque<_> = configurations
        .iter()
        .enumerate()
        .filter_map(|(i, configuration)| {
            match configuration.target() {
                Target::Atom(atom) => atoms.binary_search(&atom).is_ok(),
                Target::Bond(bond) => bonds.binary_search(&bond).is_ok(),
            }
            .then_some((i, false))
        })
        .collect();
    let seen_units = input
        .graph
        .atoms
        .len()
        .div_ceil(std::mem::size_of::<usize>());
    // Every centre builds a graph with an atom-sized visit map: bound the total.
    if pending
        .len()
        .checked_mul(seen_units + 64)
        .is_none_or(|n| n > STORAGE_UNITS)
    {
        return Err(Error::Limit);
    }
    let mut labels = Vec::new();
    let constitutional = Rules::constitutional();
    let mut warning = None;
    // For optional labels, give every centre its cheap preliminary pass before
    // any difficult one can consume the shared budget. Keep just the indices.
    while let Some((i, slow)) = pending.pop_front() {
        if iterations.remaining() == 0 && for_display {
            warning = Some(BUDGET_WARNING);
            break;
        }
        let result = (|| {
            let mut graph = at(&configurations, i)?.make_digraph(&molecule)?;
            bounded(&graph)?;
            if !slow {
                iterations.begin_preliminary();
                let fast = at_mut(&mut configurations, i)?.label(
                    &mut molecule,
                    &mut graph,
                    &constitutional,
                    iterations,
                );
                iterations.end_preliminary();
                bounded(&graph)?;
                match fast {
                    Ok(Descriptor::Unknown) | Err(Error::Iterations) => {
                        if for_display {
                            pending.push_back((i, true));
                            return Ok(Descriptor::Unknown);
                        }
                    }
                    other => return other,
                }
            }
            resolve(
                &mut configurations,
                i,
                &mut molecule,
                &mut graph,
                iterations,
            )
        })();
        match result {
            Ok(Descriptor::Unknown) => {}
            Ok(descriptor) => labels.push(primary(at(&configurations, i)?, descriptor, &molecule)?),
            Err(error) if for_display && error.is_budget() => warning = Some(BUDGET_WARNING),
            Err(error) => return Err(error),
        }
    }
    let mut state = input.clone();
    state.rings = molecule.ring_cache.clone();
    for atom in atoms {
        at_mut(&mut state.properties.atoms, atom)?.cip_code = None;
    }
    for bond in bonds {
        *at_mut(&mut state.properties.bond_codes, bond)? = None;
    }
    for label in &labels {
        let code = match label.descriptor {
            Descriptor::R => "R",
            Descriptor::S => "S",
            Descriptor::PseudoR => "r",
            Descriptor::PseudoS => "s",
            Descriptor::E => "E",
            Descriptor::Z => "Z",
            Descriptor::SeqTrans => "e",
            Descriptor::SeqCis => "z",
            Descriptor::M => "M",
            Descriptor::P => "P",
            Descriptor::PseudoM => "m",
            Descriptor::PseudoP => "p",
            _ => return Err(invalid("Unsupported completed CIP descriptor")),
        }
        .to_owned();
        match label.target {
            Target::Atom(atom) => at_mut(&mut state.properties.atoms, atom)?.cip_code = Some(code),
            Target::Bond(bond) => {
                *at_mut(&mut state.properties.bond_codes, bond)? = Some(code);
                if let Some((stereo, atoms)) = label.bond_stereo {
                    let metadata = at_mut(&mut state.metadata.bonds, bond)?;
                    metadata.stereo = stereo;
                    metadata.stereo_atoms = atoms.to_vec();
                }
            }
        }
    }
    Ok(Assignment {
        state,
        labels,
        warning,
    })
}
