//! Editable SMARTS. Atom and bond predicates belong to the graph, so drawing
//! edits, native saves and selection export all use the current connectivity.
use crate::{
    chemistry::{
        depict, document,
        electronic::Hybridization,
        graph,
        kekulize::Direction,
        ranking::Metadata,
        smarts,
        smiles::{
            self, symbols,
            traversal::{self, Token},
        },
        stereo::perception::{Properties, State},
    },
    document::{Bond, Document, Point, SMARTS_QUERIES},
};
use std::collections::HashMap;

#[cfg(test)]
mod tests;

pub fn read(text: &str) -> Result<Document, String> {
    let query = smarts::drawing(text)?;
    // The depictor needs only topology and drawing orders. Wildcard atoms keep
    // query expressions out of molecule sanitization and H removal.
    let graph = graph::Graph {
        atoms: vec![
            graph::Atom {
                no_implicit: true,
                ..Default::default()
            };
            query.atoms.len()
        ],
        bonds: query
            .bonds
            .iter()
            .map(|b| {
                Ok(graph::Bond {
                    a: b.a,
                    b: b.b,
                    order: smarts::drawing_bond_order(b.token).ok_or("Unsupported SMARTS bond")?,
                    aromatic: false,
                })
            })
            .collect::<Result<_, String>>()?,
    };
    let state = State {
        metadata: Metadata::unspecified(&graph),
        directions: vec![Direction::None; graph.bonds.len()],
        valences: graph.provisional_valences()?,
        conjugated: vec![false; graph.bonds.len()],
        hybridizations: vec![Hybridization::Unspecified; graph.atoms.len()],
        rings: Default::default(),
        properties: Properties::unspecified(&graph),
        conformer: None,
        graph,
    };
    let options = depict::Options::default();
    let conformer = depict::compute(&state, &vec![None; query.atoms.len()], None, options)
        .map_err(|e| format!("Could not lay out SMARTS query. {e}"))?;
    let mut doc = Document::default();
    doc.require_version(SMARTS_QUERIES);
    let style = &doc.drawing_style;
    let width = query
        .atoms
        .iter()
        .map(|token| crate::style::text_width(token, style.font_size()))
        .fold(0., f32::max);
    let scale = f64::from(style.bond_length_world + width) / options.bond_length;
    for (token, p) in query.atoms.into_iter().zip(conformer.positions) {
        doc.add_atom("*", Point::new((scale * p.x) as f32, (-scale * p.y) as f32));
        doc.atoms.last_mut().ok_or("Missing SMARTS atom")?.smarts = Some(token.into());
    }
    for (edge, predicate) in state.graph.bonds.iter().zip(query.bonds) {
        let id = |i: usize| doc.atoms.get(i).map(|a| a.id).ok_or("Missing SMARTS atom");
        let mut bond = Bond::plain(id(edge.a)?, id(edge.b)?, edge.order, "plain");
        bond.smarts = Some(predicate.token.into());
        doc.bonds.push(bond);
    }
    doc.validate()?;
    Ok(doc)
}

pub fn write(doc: &Document) -> Result<String, String> {
    if doc.atoms.is_empty() {
        return Err("SMARTS requires at least one atom".into());
    }
    if crate::generic::present(doc) || doc.atoms.iter().any(|a| a.display.variable.is_some()) {
        return Err("Expand generic structures and variable labels before exporting SMARTS".into());
    }
    if doc
        .atoms
        .iter()
        .any(|a| a.stereo.is_some() || a.stereo_group.is_some())
        || doc.bonds.iter().any(|b| {
            b.stereo.is_some() || !b.projection && crate::bonds::is_stereo_marker(&b.display)
        })
    {
        return Err("SMARTS export does not support stereochemistry".into());
    }
    if doc.atoms.iter().any(|a| a.radical_electrons != 0) {
        return Err("SMARTS export does not support radicals".into());
    }
    if doc.bonds.iter().any(|b| b.distance_derived) {
        return Err(document::Error::DistanceBonds.to_string());
    }
    let text = if doc.has_smarts() {
        write_query(doc)?
    } else {
        // Ordinary molecules can use chemical preparation and aromaticity.
        let molecule = document::prepare(doc).map_err(|e| e.to_string())?;
        smiles::write::write(&molecule.state, Default::default())
            .map_err(|e| e.to_string())?
            .text
    };
    smarts::drawing(&text)?;
    Ok(text)
}

fn write_query(doc: &Document) -> Result<String, String> {
    let graph = document::drawing_graph(doc).map_err(|e| e.to_string())?;
    let mut metadata = Metadata::unspecified(&graph);
    for (atom, meta) in doc.atoms.iter().zip(&mut metadata.atoms) {
        meta.map_number = atom.map_num as i32;
    }
    let symbols = symbols::Writer::new(&graph, &metadata, None).map_err(|e| e.to_string())?;
    let components = crate::molecule_names::components(doc, doc.atoms.iter().map(|a| a.id));
    let mut locations = HashMap::new();
    for (part, ids) in components.iter().enumerate() {
        for (i, id) in ids.iter().enumerate() {
            locations.insert(*id, (part, i));
        }
    }
    let mut labels = HashMap::new();
    for (i, atom) in doc.atoms.iter().enumerate() {
        let token = match &atom.smarts {
            Some(token) => token.clone(),
            None => symbols
                .atom(i, Default::default(), Default::default())
                .map_err(|e| e.to_string())?,
        };
        labels.insert(atom.id, token);
    }
    let mut edges = vec![Vec::new(); components.len()];
    for bond in &doc.bonds {
        let &(part, a) = locations.get(&bond.a).ok_or("Missing SMARTS atom")?;
        let &(_, b) = locations.get(&bond.b).ok_or("Missing SMARTS atom")?;
        let token = bond
            .smarts
            .as_deref()
            .or_else(|| smarts::explicit_bond(bond.order))
            .ok_or("SMARTS query drawings support only single, double and triple bonds")?;
        edges
            .get_mut(part)
            .ok_or("Missing SMARTS component")?
            .push((
                graph::Bond {
                    a,
                    b,
                    order: bond.order,
                    aromatic: false,
                },
                token,
            ));
    }

    // Use the SMILES writer's iterative traversal for branches and numbered
    // closures. Input order is sufficient, since the predicates are opaque.
    let mut text = String::new();
    for (ids, edges) in components.into_iter().zip(edges) {
        if !text.is_empty() {
            text.push('.');
        }
        let (bonds, tokens): (Vec<_>, Vec<_>) = edges.into_iter().unzip();
        let graph = graph::Graph {
            atoms: vec![Default::default(); ids.len()],
            bonds,
        };
        let ranks: Vec<_> = (0..ids.len() as u32).collect();
        let traversal = traversal::build(&graph, &vec![false; tokens.len()], &ranks, 0)
            .map_err(|e| e.to_string())?;
        for &token in traversal.tokens() {
            match token {
                Token::Atom(i) => text.push_str(
                    ids.get(i)
                        .and_then(|id| labels.get(id))
                        .ok_or("Missing SMARTS atom")?,
                ),
                Token::Bond { index, .. } => {
                    text.push_str(tokens.get(index).ok_or("Missing SMARTS bond")?)
                }
                Token::Ring(number) => {
                    if number > 99 {
                        text.push_str(&format!("%({number})"));
                    } else {
                        if number > 9 {
                            text.push('%');
                        }
                        text.push_str(&number.to_string());
                    }
                }
                Token::Open => text.push('('),
                Token::Close => text.push(')'),
            }
        }
    }
    Ok(text)
}
