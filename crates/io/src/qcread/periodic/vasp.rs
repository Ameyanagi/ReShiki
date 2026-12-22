use super::{Atom, Error, Frames, atom_count, cartesian, element, partial_vector, vector};
use quick_xml::{Reader, events::Event};

fn species(name: &str) -> Result<Atom, Error> {
    let symbol = name.trim().split(['_', '/']).next().unwrap_or_default();
    element(symbol).ok_or_else(|| Error::Invalid(format!("Unknown VASP element '{name}'")))
}

pub(super) fn outcar(text: &str, frames: &mut Frames) -> Result<(), Error> {
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|row| !row.is_empty())
        .peekable();
    let mut symbols = Vec::new();
    let mut potentials = Vec::new();
    let mut titles = Vec::new();
    let mut counts = Vec::new();
    let mut atoms = Vec::new();
    let mut cell = None;
    while let Some(row) = lines.next() {
        if let Some(names) = row.strip_prefix("POTCAR:") {
            if let Some(name) = names.split_whitespace().nth(1) {
                potentials.push(name);
            }
        } else if let Some((key, value)) = row.split_once('=') {
            match key.trim() {
                "VRHFIN" => symbols.push(value.split(':').next().unwrap_or_default().trim()),
                "TITEL" => {
                    if let Some(name) = value.split_whitespace().nth(1) {
                        titles.push(name);
                    }
                }
                "ions per type" => {
                    if !counts.is_empty() {
                        return Err(Error::Unsupported(
                            "Open one VASP calculation at a time".into(),
                        ));
                    }
                    counts = value
                        .split_whitespace()
                        .map(|n| {
                            n.parse::<usize>()
                                .ok()
                                .filter(|n| *n > 0)
                                .ok_or_else(|| Error::Invalid("Invalid VASP ions per type".into()))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                }
                _ => {}
            }
        } else if row.starts_with("direct lattice vectors") {
            frames.partial = true;
            let mut basis = [[0.; 3]; 3];
            for axis in &mut basis {
                let Some(row) = lines.next() else {
                    return Ok(());
                };
                if lines.peek().is_none() && partial_vector(row) {
                    return Ok(());
                }
                *axis = vector(row.split_whitespace())
                    .ok_or_else(|| Error::Invalid("Invalid OUTCAR direct lattice vector".into()))?;
            }
            cell = Some(basis);
        } else if row.starts_with("POSITION") && row.contains("TOTAL-FORCE") {
            if atoms.is_empty() {
                // POTCAR entries in the preamble often repeat the complete species list.
                let labels = if !symbols.is_empty() {
                    &symbols
                } else if !titles.is_empty() {
                    &titles
                } else {
                    &potentials
                };
                if counts.is_empty()
                    || labels.len() < counts.len()
                    || labels
                        .chunks(counts.len())
                        .any(|group| !group.iter().eq(labels.iter().take(counts.len())))
                {
                    return Err(Error::Invalid(
                        "VASP element names do not match ions per type".into(),
                    ));
                }
                if !titles.is_empty()
                    && !symbols.is_empty()
                    && titles
                        .iter()
                        .zip(&symbols)
                        .any(|(title, symbol)| species(title) != species(symbol))
                {
                    return Err(Error::Invalid(
                        "Conflicting VASP TITEL and VRHFIN elements".into(),
                    ));
                }
                for (&name, &n) in labels.iter().zip(&counts) {
                    atom_count(atoms.len().saturating_add(n))?;
                    atoms.extend(std::iter::repeat_n(species(name)?, n));
                }
            }
            let basis = cell.ok_or_else(|| {
                Error::Invalid("No direct lattice vectors before the VASP positions".into())
            })?;
            frames.partial = true;
            lines.next_if(|row| row.starts_with("---"));
            let mut positions = Vec::with_capacity(atoms.len());
            for _ in &atoms {
                let Some(row) = lines.next() else {
                    return Ok(());
                };
                let Some(p) = vector(row.split_whitespace()) else {
                    if lines.peek().is_none() && partial_vector(row) {
                        return Ok(());
                    }
                    return Err(Error::Invalid(
                        "Invalid or incomplete OUTCAR position".into(),
                    ));
                };
                positions.push(p);
            }
            if lines
                .peek()
                .is_some_and(|row| vector(row.split_whitespace()).is_some())
            {
                return Err(Error::Invalid(
                    "More OUTCAR positions than ions per type".into(),
                ));
            }
            frames.keep(&atoms, positions, basis)?;
        }
    }
    Ok(())
}

// Scan past large results arrays. Parse only atominfo and one structure at a
// time so a truncated final structure never borrows a previous step's cell.
pub(super) fn xml(text: &str, frames: &mut Frames) -> Result<(), Error> {
    let mut reader = Reader::from_str(text);
    let mut atoms = Vec::new();
    let mut ionic_steps = 0;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|e| Error::Invalid(e.to_string()))?;
        let tag = match event {
            Event::Start(tag) if matches!(tag.name().as_ref(), b"atominfo" | b"structure") => tag,
            Event::Empty(tag) if tag.name().as_ref() == b"structure" => {
                return Err(Error::Invalid("Empty VASP structure".into()));
            }
            Event::Eof => break,
            _ => continue,
        };
        if let Err(error) = reader.read_to_end(tag.name()) {
            if matches!(
                error,
                quick_xml::Error::IllFormed(quick_xml::errors::IllFormedError::MissingEndTag(_))
                    | quick_xml::Error::Syntax(quick_xml::errors::SyntaxError::UnclosedTag)
            ) {
                frames.partial = true;
                break;
            }
            return Err(Error::Invalid(error.to_string()));
        }
        let block = text
            .get(start..reader.buffer_position() as usize)
            .ok_or_else(|| Error::Invalid("Invalid VASP XML section".into()))?;
        let doc = roxmltree::Document::parse_with_options(
            block,
            roxmltree::ParsingOptions {
                nodes_limit: 300_000,
                ..Default::default()
            },
        )
        .map_err(|e| Error::Invalid(e.to_string()))?;
        let root = doc.root_element();
        if root.has_tag_name("atominfo") {
            if !atoms.is_empty() {
                return Err(Error::Unsupported(
                    "Open one VASP calculation at a time".into(),
                ));
            }
            let array = root
                .children()
                .find(|n| n.has_tag_name("array") && n.attribute("name") == Some("atoms"))
                .ok_or_else(|| Error::Invalid("Missing VASP atoms array".into()))?;
            for row in array.descendants().filter(|n| n.has_tag_name("rc")) {
                atom_count(atoms.len() + 1)?;
                atoms.push(species(
                    row.first_element_child()
                        .and_then(|c| c.text())
                        .unwrap_or_default(),
                )?);
            }
            if let Some(count) = root.children().find(|n| n.has_tag_name("atoms"))
                && count.text().and_then(|s| s.trim().parse().ok()) != Some(atoms.len())
            {
                return Err(Error::Invalid(
                    "The VASP atom count disagrees with the atoms array".into(),
                ));
            }
            continue;
        }
        // The symmetry analysis can precede atominfo and describe a smaller
        // primitive cell. Its sites do not correspond to the run's atom list.
        let name = root.attribute("name");
        if name == Some("primitive_cell") {
            continue;
        }
        let vectors = |name: &str| {
            let array = root
                .descendants()
                .find(|n| n.has_tag_name("varray") && n.attribute("name") == Some(name))
                .ok_or_else(|| Error::Invalid(format!("Missing VASP {name} array")))?;
            array
                .children()
                .filter(|n| n.has_tag_name("v"))
                .map(|n| vector(n.text()?.split_whitespace()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| Error::Invalid(format!("Invalid VASP {name} vector")))
        };
        let cell = vectors("basis")?
            .try_into()
            .map_err(|_| Error::Invalid("Expected three VASP basis vectors".into()))?;
        let positions = vectors("positions")?
            .into_iter()
            .map(|p| cartesian(cell, p))
            .collect();
        frames.keep(&atoms, positions, cell)?;
        if !matches!(name, Some("initialpos" | "finalpos")) {
            ionic_steps += 1;
        }
    }
    // The boundary snapshots also occur in files with no ionic steps.
    // Keep the final geometry either way, but count each calculation once.
    if ionic_steps > 0 {
        frames.count = ionic_steps;
    }
    Ok(())
}
