//! Transactional chemistry edits shared by contextual drawing shortcuts.
mod ligands;
use crate::{
    atom_text::{self, Mode},
    bonds::BondPreset,
    document::{Document, Point},
    editing, templates,
};

/// Case is significant: lower-case letters and Shift-letter have different meanings.
pub fn atom_label(key: &str) -> Option<(&'static str, Mode)> {
    let element = match key {
        "b" => "Br",
        "B" => "B",
        "c" => "C",
        "C" | "l" => "Cl",
        "f" => "F",
        "h" => "H",
        "i" => "I",
        "L" => "Li",
        "n" | "w" => "N",
        "o" | "q" => "O",
        "p" => "P",
        "s" => "S",
        "S" => "Si",
        _ => "",
    };
    if !element.is_empty() {
        return Some((element, Mode::Auto));
    }
    let group = match key {
        "A" => "Ac",
        "e" => "Et",
        "E" => "CO2Me",
        "F" => "CF3",
        "H" => "Cbz",
        "m" => "Me",
        "M" => "MgBr",
        "Z" => "N3",
        "N" => "NO2",
        "O" => "OMe",
        "P" => "Ph",
        "Q" => "Fmoc",
        "y" => "Boc",
        _ => "",
    };
    if !group.is_empty() {
        return Some((group, Mode::Group));
    }
    match key {
        "r" => Some(("R", Mode::Text)),
        "x" => Some(("X", Mode::Text)),
        _ => None,
    }
}

pub fn bond_preset(key: &str) -> Option<BondPreset> {
    use BondPreset::*;
    Some(match key {
        "1" => Single,
        "2" => Double,
        "3" => Triple,
        "d" => Dashed,
        "D" => DashedDouble,
        "b" => Bold,
        "B" => BoldDouble,
        "w" => Wedge,
        "h" | "W" => HashedWedge,
        "H" => Hashed,
        "y" => Wavy,
        _ => return None,
    })
}

/// Change a bond as one transaction, straightening acyclic alkyne substituents.
pub fn bond_edit(doc: &Document, a: u64, b: u64, preset: BondPreset) -> Result<Document, String> {
    doc.validate()?;
    if doc
        .abbreviations
        .iter()
        .any(|g| g.members.contains(&a) || g.members.contains(&b))
    {
        return Err("Expand the abbreviation before changing its bonds".into());
    }
    let mut result = doc.clone();
    let original = doc
        .bonds
        .iter()
        .find(|e| (e.a == a && e.b == b) || (e.a == b && e.b == a))
        .ok_or("The bond is no longer available")?;
    if !preset.preserves_chemistry(original) {
        result.invalidate_chemistry(&[a, b]);
    }
    let bond = result
        .bonds
        .iter_mut()
        .find(|e| (e.a == a && e.b == b) || (e.a == b && e.b == a))
        .ok_or("The bond is no longer available")?;
    preset.apply(bond);
    if preset == BondPreset::Triple {
        crate::bonds::finish_triple_edit(&mut result, a, b)?;
    }
    // A bond across a hydrogen bond joins its molecules' reaction participants.
    crate::reactions::reconcile(&mut result)?;
    result.validate()?;
    Ok(result)
}

/// Label an atom as an element hotkey or group hotkey does; an element shows
/// its hydrogens.
pub fn label_edit(
    doc: &Document,
    id: u64,
    label: &str,
    mode: Mode,
) -> Result<(Document, u64), String> {
    atom_text::apply(doc, id, label, mode).map(|mut candidate| {
        if mode == Mode::Auto
            && let Some(atom) = candidate.atom_mut(id)
        {
            if editing::ELEMENTS.contains(&label)
                && doc
                    .models
                    .iter()
                    .any(|m| m.cell.is_some() && m.contains(id))
                && let Some(source) = doc.atom(id)
            {
                atom.charge = source.charge;
            }
            atom.display.hydrogens = Some(true);
        }
        (candidate, id)
    })
}

/// Returns None for an unassigned key. Errors leave the source unchanged.
pub fn atom_edit(
    doc: &Document,
    id: u64,
    key: &str,
    length: f32,
) -> Option<Result<(Document, u64), String>> {
    atom_edit_from(doc, id, key, length, None)
}

/// Only the active keyboard chain may close automatically. One-off edits
/// (including gallery examples) have no chain start.
pub fn atom_edit_from(
    doc: &Document,
    id: u64,
    key: &str,
    length: f32,
    chain_start: Option<u64>,
) -> Option<Result<(Document, u64), String>> {
    if matches!(key, "j" | "J") {
        return Some(ligands::add(
            doc,
            id,
            if key == "j" { 5 } else { 6 },
            length,
        ));
    }
    if let Some((label, mode)) = atom_label(key) {
        if mode == Mode::Group
            && doc.abbreviation_containing(id).is_none()
            && doc.bonds.iter().filter(|b| b.a == id || b.b == id).count() > 1
        {
            let free_h = doc.atom(id).is_some_and(|atom| {
                !atom.no_implicit
                    && atom.explicit_h == 0
                    && templates::valence(doc, id) + 2 * u32::from(atom.radical_electrons) + 2
                        <= templates::capacity(atom)
            });
            if !free_h {
                return Some(Err(
                    "Group keys replace an endpoint or attach at an atom with a free H".into(),
                ));
            }
            // Grow the same bond as `1`, then replace its endpoint. Only the
            // final document reaches the caller's undo transaction.
            return atom_edit(doc, id, "1", length).map(|result| {
                let (candidate, focus) = result?;
                label_edit(&candidate, focus, label, mode)
            });
        }
        return Some(
            label_edit(doc, id, label, mode).map(|(mut candidate, focus)| {
                if key == "c"
                    && doc.atom(id).is_some_and(|atom| atom.element != "C")
                    && let Some(atom) = candidate.atom_mut(id)
                {
                    atom.display.carbons = None;
                    atom.display.hydrogens = None;
                }
                (candidate, focus)
            }),
        );
    }
    if ![
        "d", "+", "-", ",", "0", "1", "2", "4", "5", "8", "9", "z", "K", "k",
    ]
    .contains(&key)
    {
        return None;
    }
    Some((|| {
        doc.validate()?;
        if !length.is_finite() || length <= 0. {
            return Err("Invalid bond length".into());
        }
        let source = doc.atom(id).ok_or("The atom is no longer available")?;
        if doc.abbreviations.iter().any(|g| g.members.contains(&id)) || !source.centroid.is_empty()
        {
            return Err("Expand this group before changing its atoms or bonds".into());
        }
        // A zigzag step can finish a ring too (the final 1 in 0o11 × 6).
        // Check the intended endpoint before bond_extension steers away
        // from occupied space. Never snap to an arbitrary nearby atom.
        let mut cyclic_angle = None;
        if matches!(key, "0" | "1")
            && let Some(angle) = chain_angle(doc, id, key == "0")
        {
            if let Some(start) = chain_start {
                let next = source
                    .position
                    .offset(length * angle.cos(), length * angle.sin());
                if doc
                    .atom(start)
                    .is_some_and(|a| a.position.distance(next) < length * 0.05)
                {
                    let closed = crate::keyboard_drawing::connect_atoms(doc, id, start)?;
                    return Ok((closed, start));
                }
            }
            if key == "0" {
                cyclic_angle = Some(angle);
            }
        }
        let mut result = doc.clone();
        let mut focus = id;
        match key {
            "d" => {
                result = atom_text::apply(doc, id, "H", Mode::Auto)?;
                result.atom_mut(id).ok_or("Missing isotope atom")?.isotope = 2;
            }
            "+" | "-" => {
                let atom = result.atom_mut(id).ok_or("Missing atom")?;
                atom.charge = atom
                    .charge
                    .checked_add(if key == "+" { 1 } else { -1 })
                    .filter(|charge| {
                        (-atom_text::MAX_ENTERED_CHARGE..=atom_text::MAX_ENTERED_CHARGE)
                            .contains(charge)
                    })
                    .ok_or("Charge limit reached")?;
                // An entered charge is shown, even where a shortcut hid one.
                atom.display.hide_charge = false;
            }
            "2" => {
                // Secondary carbon becomes a ketone. A terminal carbon becomes
                // acetyl; crowded/aromatic targets receive an acetyl substituent.
                let crowded =
                    source.element != "C" || source.aromatic || templates::valence(doc, id) > 4;
                let center = if crowded {
                    sprout(&mut result, id, "C", BondPreset::Single, length, false)?
                } else {
                    id
                };
                // Reserve the normal zigzag continuation for carbon. Placing
                // oxygen first would put it in that slot and grow methyl out
                // of the other side. An internal ketone needs no new carbon.
                focus = if templates::valence(&result, center) == 2 {
                    sprout(&mut result, center, "C", BondPreset::Single, length, false)?
                } else {
                    center
                };
                sprout(&mut result, center, "O", BondPreset::Double, length, false)?;
            }
            "9" | "K" => {
                let valence = templates::valence(&result, id);
                // Dimethyl grows directly on a labeled atom when it has room
                // for two bonds. A new carbon would change N,N-dimethyl into
                // N-isopropyl. Keep carbon's documented crowded-site fallback
                // and tert-butyl's carbon center, but reject unavailable
                // heteroatom valence instead of changing the intended group.
                let center = if key == "9" && source.element != "C" {
                    if valence.saturating_add(4) > templates::capacity(source) {
                        return Err(
                            "This atom has no available valence for two methyl groups".into()
                        );
                    }
                    id
                } else if source.element == "C"
                    && ((key == "9" && valence <= 4) || (key == "K" && valence <= 2))
                {
                    id
                } else {
                    sprout(&mut result, id, "C", BondPreset::Single, length, false)?
                };
                let count = if key == "K" { 3 } else { 2 };
                for angle in branch_angles(&result, center, count)? {
                    sprout_at(
                        &mut result,
                        center,
                        "C",
                        BondPreset::Single,
                        length,
                        false,
                        Some(angle),
                    )?;
                }
                focus = center;
            }
            "k" => {
                // Replace a suitable chain carbon, retaining its C-S-C framework.
                // Terminal sites receive the second substituent before the oxo pair.
                let center = if source.element == "C"
                    && !source.aromatic
                    && templates::valence(doc, id) <= 4
                    && doc
                        .bonds
                        .iter()
                        .filter(|b| b.a == id || b.b == id)
                        .all(|b| b.order == 1)
                {
                    if source.no_implicit || source.explicit_h != 0 || source.stereo.is_some() {
                        return Err(
                            "Edit explicit hydrogens or stereochemistry before replacing this atom"
                                .into(),
                        );
                    }
                    result = atom_text::apply(doc, id, "S", Mode::Auto)?;
                    id
                } else {
                    sprout(&mut result, id, "S", BondPreset::Single, length, false)?
                };
                while result
                    .bonds
                    .iter()
                    .filter(|b| b.a == center || b.b == center)
                    .count()
                    < 2
                {
                    sprout(&mut result, center, "C", BondPreset::Single, length, false)?;
                }
                for angle in branch_angles(&result, center, 2)? {
                    sprout_at(
                        &mut result,
                        center,
                        "O",
                        BondPreset::Double,
                        length,
                        false,
                        Some(angle),
                    )?;
                }
                focus = center;
            }
            _ => {
                let preset = match key {
                    "4" => BondPreset::Wedge,
                    "5" => BondPreset::HashedWedge,
                    "8" => BondPreset::Double,
                    "z" => BondPreset::Triple,
                    _ => BondPreset::Single,
                };
                // Leave extra drawing space for substituents at secondary
                // and tertiary carbon. Only this one new bond is longer.
                let extended = key == "0"
                    && source.element == "C"
                    && doc
                        .bonds
                        .iter()
                        .filter(|b| matches!(b.order, 1..=4))
                        .filter_map(|b| {
                            if b.a == id {
                                Some(b.b)
                            } else if b.b == id {
                                Some(b.a)
                            } else {
                                None
                            }
                        })
                        .filter(|&other| doc.atom(other).is_some_and(|a| a.element == "C"))
                        .nth(1)
                        .is_some();
                focus = sprout_at(
                    &mut result,
                    id,
                    "C",
                    preset,
                    if extended { length * 1.75 } else { length },
                    key == ",",
                    cyclic_angle,
                )?;
            }
        }
        let inserted: Vec<_> = result.object_ids().collect();
        crate::graphics::table::inherit_attachment(doc, &mut result, &inserted, &[id])?;
        result.invalidate_chemistry(&[id, focus]);
        // The new atoms join the grown molecule's reaction participant.
        crate::reactions::reconcile(&mut result)?;
        result.validate()?;
        Ok((result, focus))
    })())
}

/// Derive the turn from the last two bonds so relabelling the endpoint
/// and undoing an edit both preserve the direction. Leave ambiguous starts,
/// substituted sites and linear junctions to the normal placement rules.
fn chain_angle(doc: &Document, tip: u64, cyclic: bool) -> Option<f32> {
    let predecessor = |id, skip| {
        let mut neighbors = doc.bonds.iter().filter_map(|b| {
            let other = if b.a == id {
                b.b
            } else if b.b == id {
                b.a
            } else {
                return None;
            };
            (Some(other) != skip).then_some((other, b.order))
        });
        let (other, order) = neighbors.next()?;
        (neighbors.next().is_none() && matches!(order, 1 | 2)).then_some(other)
    };
    let parent = predecessor(tip, None)?;
    let a = doc.atom(predecessor(parent, Some(tip))?)?.position;
    let b = doc.atom(parent)?.position;
    let c = doc.atom(tip)?.position;
    let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
    if cross.abs() <= 0.001 * a.distance(b) * b.distance(c) {
        return None;
    }
    let turn = cross.signum() * std::f32::consts::FRAC_PI_3;
    Some((c.y - b.y).atan2(c.x - b.x) + if cyclic { turn } else { -turn })
}

fn sprout(
    doc: &mut Document,
    id: u64,
    element: &str,
    preset: BondPreset,
    length: f32,
    keep_center: bool,
) -> Result<u64, String> {
    sprout_at(doc, id, element, preset, length, keep_center, None)
}

fn branch_angles(doc: &Document, id: u64, count: usize) -> Result<Vec<f32>, String> {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_6, PI};
    let origin = doc.atom(id).ok_or("Missing branch atom")?.position;
    let neighbors: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            let id = if b.a == id {
                b.b
            } else if b.b == id {
                b.a
            } else {
                return None;
            };
            doc.atom(id).map(|a| a.position)
        })
        .collect();
    let direction = editing::open_angle(origin, &neighbors);
    Ok(match (count, neighbors.len()) {
        (2, 2) => vec![direction - FRAC_PI_6, direction + FRAC_PI_6],
        (2, _) => vec![direction - PI / 3., direction + PI / 3.],
        (3, 1) => vec![direction - FRAC_PI_2, direction, direction + FRAC_PI_2],
        (3, _) => vec![
            direction,
            direction + 2. * PI / 3.,
            direction - 2. * PI / 3.,
        ],
        _ => return Err("Unsupported branch count".into()),
    })
}

fn sprout_at(
    doc: &mut Document,
    id: u64,
    element: &str,
    preset: BondPreset,
    length: f32,
    keep_center: bool,
    angle: Option<f32>,
) -> Result<u64, String> {
    let atom = doc.atom(id).ok_or("Missing growth atom")?;
    let order = match preset {
        BondPreset::Double => 2,
        BondPreset::Triple => 3,
        _ => 1,
    };
    let capacity = if atom.element == "S" && atom.charge == 0 {
        12
    } else {
        templates::capacity(atom)
    };
    let replacing_h = crate::projection::growth::replaces_hydrogen(doc, id, preset);
    if atom.stereo.is_some()
        || !replacing_h
            && (atom.no_implicit
                || atom.explicit_h != 0
                || templates::valence(doc, id) + 2 * u32::from(atom.radical_electrons) + order * 2
                    > capacity)
    {
        return Err(
            "This atom has no available valence; edit its hydrogens or stereochemistry first"
                .into(),
        );
    }
    doc.next_id()
        .checked_add(1)
        .ok_or("Object ID limit exceeded")?;
    if doc.atoms.len() >= 100_000 {
        return Err("Atom limit exceeded".into());
    }
    let start = atom.position;
    let depth = atom.depth;
    if let Some(plane) = crate::projection::growth::Plane::at(doc, id) {
        let end = if let Some(angle) = angle {
            plane.endpoint(
                start.offset(length * angle.cos(), length * angle.sin()),
                crate::chains::BondDrawing {
                    length,
                    fixed_angles: false,
                    fixed_length: true,
                },
            )
        } else {
            plane.outward(length)
        }
        .ok_or("Cannot place a bond in the ring plane")?;
        if doc.nearest(end.position, length * 0.15).is_some() {
            return Err(
                "The new atom would overlap another atom; choose a different direction".into(),
            );
        }
        let (drawing, end) = crate::projection::growth::place(doc, id, end, element, preset)?;
        *doc = drawing;
        return Ok(if keep_center { id } else { end });
    }
    let position = angle
        .map(|angle| start.offset(length * angle.cos(), length * angle.sin()))
        .unwrap_or_else(|| {
            editing::bond_extension_at_length(doc, start, Some(id), order as u8, length)
        });
    if doc.nearest(position, length * 0.15).is_some() {
        return Err("The new atom would overlap another atom. To connect them, use [ then ] with keyboard drawing on.".into());
    }
    let end = doc.add_atom(element, position);
    doc.atom_mut(end).ok_or("Missing new atom")?.depth = depth;
    preset.place(doc, id, end);
    Ok(if keep_center { id } else { end })
}

/// Ring insertion uses the same valence checks and fusion rules as the template tool.
pub fn ring_edit(
    doc: &Document,
    atom: Option<u64>,
    bond: Option<(u64, u64)>,
    key: &str,
    length: f32,
) -> Option<Result<(Document, Vec<u64>), String>> {
    let size = match (atom.is_some(), key) {
        (true, "3" | "a") | (false, "a") => 6,
        (true, "6") => 6,
        (true, "7") => 5,
        (_, "v") => 3,
        (true, "u") => 4,
        (false, "4") => 4,
        (false, "5") => 5,
        (false, "6") => 6,
        (false, "7") => 7,
        (false, "8") => 8,
        (false, "9" | "0" | "z") => 0,
        _ => return None,
    };
    Some((|| {
        let aromatic = key == "a" || atom.is_some() && key == "3";
        let mut part = if size == 0 {
            match key {
                "9" => crate::rings::Preset::ChairUp,
                "0" => crate::rings::Preset::ChairDown,
                _ => crate::rings::Preset::Cyclopentadiene,
            }
            .document(length, false)
        } else {
            let mut part = Document::default();
            let radius = length / (2. * (std::f32::consts::PI / size as f32).sin());
            let ids: Vec<_> = (0..size)
                .map(|i| {
                    let theta = i as f32 * std::f32::consts::TAU / size as f32;
                    part.add_atom("C", Point::new(radius * theta.cos(), radius * theta.sin()))
                })
                .collect();
            for (index, (&a, &b)) in ids
                .iter()
                .zip(ids.iter().cycle().skip(1))
                .take(ids.len())
                .enumerate()
            {
                part.add_bond(
                    a,
                    b,
                    if aromatic && index % 2 == 0 { 2 } else { 1 },
                    "plain",
                );
            }
            part
        };
        let mut anchor = templates::Anchor::Auto;
        let (point, mode) = if let Some(id) = atom {
            let target = doc.atom(id).ok_or("Missing ring target")?;
            let capacity = templates::capacity(target);
            let share = templates::valence(doc, id).saturating_add(if aromatic { 6 } else { 4 })
                <= capacity;
            if share && target.element != "C" {
                // The hotspot remains the ring vertex, including a nitrogen
                // in a saturated ring. Give the temporary source anchor the
                // same identity so the existing template compatibility and
                // valence checks can share it without relaxing their rules.
                let source = part.atoms.first_mut().ok_or("Missing source ring atom")?;
                source.element = target.element.clone();
                source.charge = target.charge;
                source.isotope = target.isotope;
                anchor = templates::Anchor::Atom(source.id);
            }
            (
                target.position,
                if share {
                    templates::Connection::ShareAtom
                } else {
                    templates::Connection::Connect
                },
            )
        } else if let Some((a, b)) = bond {
            let a = doc.atom(a).ok_or("Missing bond endpoint")?.position;
            let b = doc.atom(b).ok_or("Missing bond endpoint")?.position;
            (
                Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.),
                templates::Connection::FuseBond,
            )
        } else {
            return Err("Point to an atom or bond to attach a ring".into());
        };
        templates::place_with_mode(doc, &part, point, None, length * 0.1, anchor, mode)
            .map_err(str::to_owned)
    })())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ring_angle_tests;

#[cfg(test)]
mod drawing_quality_tests;

#[cfg(test)]
mod group_tests;
