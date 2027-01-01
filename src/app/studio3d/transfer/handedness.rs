//! Check the copied double bonds and draw new tetrahedral centers without changing user marks.
pub(super) fn copied_stereo_wedges(
    doc: &mut reshiki::document::Document,
    structure: &super::Structure,
    map: &[Option<u64>],
    retained: &std::collections::HashSet<u64>,
    copied: &std::collections::HashMap<u64, u64>,
    from_model: &std::collections::HashSet<u64>,
) -> Result<Vec<reshiki::document::Bond>, String> {
    use reshiki::chemistry::{document::prepare, kekulize::Direction, stereo::wedging};
    use std::collections::HashMap;

    if copied.is_empty() {
        return Ok(Vec::new());
    }
    let check_double_bonds = doc
        .bonds
        .iter()
        .any(|b| b.order == 2 && (copied.contains_key(&b.a) || copied.contains_key(&b.b)));
    if !check_double_bonds && from_model.is_empty() {
        return Ok(Vec::new());
    }
    let frame = structure
        .to_qc_frame(
            structure.total_charge(),
            structure.recommended_multiplicity(),
        )
        .ok_or("Cannot verify the copied group's 3D geometry")?;
    // Newly placed atoms have no Atom3::source yet. Use the new drawing IDs,
    // in Studio order, including holes for every folded hydrogen.
    if check_double_bonds {
        use reshiki::science::{StereoChange, stereo_changes_strict};
        for change in stereo_changes_strict(doc, map, &frame).map_err(|e| e.to_string())? {
            if let StereoChange::DoubleBond { atoms } = change
                && atoms.iter().any(|a| copied.contains_key(a))
            {
                return Err("The copied double bond would change configuration in 2D".into());
            }
        }
        if from_model.is_empty() {
            return Ok(Vec::new());
        }
    }
    let ids: Vec<_> = map.iter().flatten().copied().collect();
    let spatial = reshiki::science::tetrahedral_stereo(doc, &ids, Some((map, &frame)))
        .map_err(|e| e.to_string())?;
    let mut wanted = HashMap::new();
    for site in spatial.undefined {
        if from_model.contains(&site.atom) {
            let winding = site
                .winding
                .ok_or("The copied center has ambiguous 3D geometry")?;
            wanted.insert(site.atom, winding);
        }
    }
    if wanted.is_empty() {
        return Ok(Vec::new());
    }

    let mut part = reshiki::editing::analysis_document(doc, &ids);
    part.models.clear();
    if part.bonds.iter().any(|bond| {
        bond.order == 1
            && bond.display == "wavy"
            && !bond.projection
            && (wanted.contains_key(&bond.a) || wanted.contains_key(&bond.b))
    }) {
        return Err("The drawing explicitly leaves this center unspecified".into());
    }
    let molecule = prepare(&part).map_err(|e| e.to_string())?;
    let mut state = molecule.state;
    for (&id, atom) in molecule.ids.iter().zip(&mut state.metadata.atoms) {
        if let Some(&tag) = wanted.get(&id) {
            if atom.chiral_tag != 0 {
                return Err("The destination center already has a configuration".into());
            }
            atom.chiral_tag = tag;
        }
    }
    let wedged = wedging::wedge_molecule(
        &wedging::WedgeState {
            graph: state.graph,
            metadata: state.metadata.clone(),
            directions: state.directions,
            rings: state.rings,
        },
        &wedging::WedgeProperties {
            valences: state.valences,
            // Prefer copied ligands over the attachment to the original scaffold.
            attachment_points: molecule
                .ids
                .iter()
                .map(|id| retained.contains(id))
                .collect(),
        },
        Some(&wedging::Conformer {
            positions: molecule.positions,
            is_3d: false,
        }),
        false,
    )?;
    let indices: HashMap<_, _> = doc
        .bonds
        .iter()
        .enumerate()
        .map(|(i, bond)| ((bond.a, bond.b), i))
        .collect();
    let mut marks = Vec::new();
    for ((bond, edge), direction) in part
        .bonds
        .iter_mut()
        .zip(&wedged.graph.bonds)
        .zip(&wedged.directions)
    {
        let &center = molecule
            .ids
            .get(edge.a)
            .ok_or("Missing atom in the copied group")?;
        let display = match direction {
            Direction::Wedge => "wedge",
            Direction::Hash => "hash",
            _ => continue,
        };
        if !wanted.contains_key(&center)
            || bond.order != 1
            || bond.display != "plain"
            || bond.projection
            || bond.secondary_display.is_some()
            || bond.specifies_stereo()
            || (retained.contains(&bond.a) && retained.contains(&bond.b))
        {
            continue;
        }
        let &i = indices
            .get(&(bond.a, bond.b))
            .ok_or("Missing drawing bond")?;
        if bond.a != center {
            bond.reverse();
        }
        bond.display = display.into();
        marks.push((i, center, display));
    }
    // Same guard as chemistry::stereo_lint::redraw. Validate the actual ink,
    // leaving all pre-existing annotation and every other bond alone.
    let checked = prepare(&part).map_err(|e| e.to_string())?.state.metadata;
    if state
        .metadata
        .atoms
        .iter()
        .zip(&checked.atoms)
        .any(|(a, b)| a.chiral_tag != b.chiral_tag)
        || state
            .metadata
            .bonds
            .iter()
            .zip(&checked.bonds)
            .any(|(a, b)| a.stereo != b.stereo || a.stereo_atoms != b.stereo_atoms)
    {
        return Err(
            "Cannot draw the copied stereocenter without changing the configuration".into(),
        );
    }
    let mut generated = Vec::new();
    for (i, center, display) in marks {
        let bond = doc.bonds.get_mut(i).ok_or("Missing drawing bond")?;
        if bond.a != center {
            bond.reverse();
        }
        bond.display = display.into();
        generated.push(bond.clone());
    }
    Ok(generated)
}
