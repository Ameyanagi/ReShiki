//! In-place property edits over an apply snapshot.
use super::{
    budget::Budgets,
    error::{ErrorKind, OpError},
    ids,
    wire::{ObjectId, described, nullable, object_id_schema},
};
use crate::{
    atom_text::MAX_ENTERED_CHARGE,
    bonds::{BondPreset, dative_projects, is_stereo_marker},
    chemistry::isotopes::{MAX_MASS_NUMBER, nuclide_warning},
    document::{Bond, Document, MAX_ANNOTATION_TEXT, Point},
    editing::ELEMENTS,
    reaction_mapping::{MAX_MAP, validate_edited_atoms},
    typography::normalize_subscript_digits,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_TARGETS: usize = 200;

const STYLES: &[&str] = &[
    "plain",
    "wedge",
    "hash",
    "wavy",
    "bold",
    "hashed",
    "hollow_wedge",
    "dashed",
    "dotted",
    "wedge_end",
    "hash_end",
    "hollow_wedge_end",
];

pub(super) fn schema() -> Value {
    let target = json!({"$ref": "#/$defs/set_target"});
    described(
        json!({"anyOf": [
            {"type": "null"},
            target,
            {"type": "array", "minItems": 1, "maxItems": MAX_TARGETS, "items": target}
        ]}),
        "For edit set, pass one target or up to 200 distinct targets in one Undo step. Use decimal IDs from inspect. Null fields keep their values, except an element change resets charge outside crystals and isotope unless supplied. Wedge, hash and hollow_wedge use a as the narrow end. For E/Z use stereo {value, atoms: [neighbor of a, neighbor of b]}. Use any for unknown or none to clear; atoms may be null for any and must be null for none. Labels need element *; empty clears a label. Zero clears isotope or map_num. Blank text deletes its annotation.",
    )
}

pub(super) fn target_schema() -> Value {
    let id = object_id_schema();
    json!({
        "anyOf": [
            {
                "type": "object", "additionalProperties": false,
                "required": ["kind", "a", "b", "order", "style", "stereo"],
                "properties": {
                    "kind": {"const": "bond"},
                    "a": id, "b": id,
                    "order": {"type": ["integer", "null"], "minimum": 1, "maximum": 3},
                    "style": nullable(json!({"enum": STYLES})),
                    "stereo": nullable(json!({
                        "type": "object", "additionalProperties": false,
                        "required": ["value", "atoms"],
                        "properties": {
                            "value": {"enum": ["e", "z", "cis", "trans", "any", "none"]},
                            "atoms": {"type": ["array", "null"], "items": id, "minItems": 2, "maxItems": 2}
                        }
                    }))
                }
            },
            {
                "type": "object", "additionalProperties": false,
                "required": ["kind", "id", "element", "charge", "isotope", "label", "map_num"],
                "properties": {
                    "kind": {"const": "atom"}, "id": id,
                    "element": {"type": ["string", "null"], "minLength": 1, "maxLength": 2},
                    "charge": {"type": ["integer", "null"], "minimum": -MAX_ENTERED_CHARGE, "maximum": MAX_ENTERED_CHARGE},
                    "isotope": {"type": ["integer", "null"], "minimum": 0, "maximum": MAX_MASS_NUMBER},
                    "label": {"type": ["string", "null"], "maxLength": 32},
                    "map_num": {"type": ["integer", "null"], "minimum": 0, "maximum": MAX_MAP}
                }
            },
            {
                "type": "object", "additionalProperties": false,
                "required": ["kind", "id", "text"],
                "properties": {
                    "kind": {"const": "text"}, "id": id,
                    "text": {"type": "string", "maxLength": MAX_ANNOTATION_TEXT}
                }
            }
        ]
    })
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum Payload {
    Single(Target),
    Batch(Vec<Target>),
}

#[derive(Debug)]
pub(super) struct Set(Vec<Target>);

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Target {
    Bond {
        a: ObjectId,
        b: ObjectId,
        order: Option<u8>,
        style: Option<String>,
        stereo: Option<Stereo>,
    },
    Atom {
        id: ObjectId,
        element: Option<String>,
        charge: Option<i32>,
        isotope: Option<u32>,
        label: Option<String>,
        map_num: Option<u32>,
    },
    Text {
        id: ObjectId,
        text: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stereo {
    // The schema lists the supported document values. "none" clears them.
    value: String,
    #[serde(default)]
    atoms: Option<[ObjectId; 2]>,
}

impl Target {
    fn validate(&self) -> Result<(), OpError> {
        match self {
            Self::Bond {
                a,
                b,
                order,
                style,
                stereo,
                ..
            } => {
                if a == b {
                    return Err(OpError::invalid("Bond endpoints must differ").param("set.b"));
                }
                if order.is_some_and(|order| !(1..=3).contains(&order)) {
                    return Err(OpError::invalid("Bond order must be 1, 2 or 3").param("set.order"));
                }
                if style
                    .as_deref()
                    .is_some_and(|style| !STYLES.contains(&style))
                {
                    return Err(OpError::invalid("Unknown bond style").param("set.style"));
                }
                if let Some(stereo) = stereo {
                    stereo.validate()?;
                }
            }
            Self::Atom {
                element,
                charge,
                isotope,
                label,
                map_num,
                ..
            } => {
                if element
                    .as_deref()
                    .is_some_and(|e| e != "*" && !ELEMENTS.contains(&e))
                {
                    return Err(
                        OpError::invalid("Enter an element symbol or *").param("set.element")
                    );
                }
                if charge.is_some_and(|charge| {
                    !(-MAX_ENTERED_CHARGE..=MAX_ENTERED_CHARGE).contains(&charge)
                }) {
                    return Err(OpError::invalid(format!(
                        "Atom charge must be from -{MAX_ENTERED_CHARGE} to {MAX_ENTERED_CHARGE}"
                    ))
                    .param("set.charge"));
                }
                if isotope.is_some_and(|isotope| isotope > MAX_MASS_NUMBER) {
                    return Err(OpError::invalid(format!(
                        "Mass number must be from 0 to {MAX_MASS_NUMBER} (0 clears it)"
                    ))
                    .param("set.isotope"));
                }
                if label.as_deref().is_some_and(|label| {
                    !label.is_empty()
                        && (label.trim().is_empty()
                            || label.chars().count() > 32
                            || label.chars().any(char::is_control))
                }) {
                    return Err(OpError::invalid(
                        "Atom labels must contain 1–32 printable characters, or be empty to clear",
                    )
                    .param("set.label"));
                }
                if map_num.is_some_and(|n| n > MAX_MAP) {
                    return Err(OpError::invalid(crate::reaction_mapping::map_range_error())
                        .param("set.map_num"));
                }
            }
            Self::Text { text, .. } if text.len() > MAX_ANNOTATION_TEXT => {
                return Err(OpError::invalid(format!(
                    "Text may contain at most {MAX_ANNOTATION_TEXT} bytes"
                ))
                .param("set.text"));
            }
            Self::Text { text, .. }
                if text
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t') =>
            {
                return Err(OpError::invalid(
                    "Text may only contain newline and tab control characters",
                )
                .param("set.text"));
            }
            Self::Text { .. } => {}
        }
        Ok(())
    }

    /// Check all drawing references and collect edits that invalidate captured stereo.
    fn check(&self, doc: &Document, affected: &mut Vec<u64>) -> Result<(), OpError> {
        match self {
            Self::Bond {
                a,
                b,
                order,
                stereo,
                ..
            } => {
                let bond = find_bond(doc, *a, *b)?.1;
                if order.is_some_and(|order| order != bond.order) {
                    affected.extend([a.0, b.0]);
                }
                if let Some(stereo) = stereo {
                    stereo.check(doc, *a, *b, order.unwrap_or(bond.order))?;
                }
            }
            Self::Atom {
                id,
                element,
                charge,
                label,
                ..
            } => {
                let atom = doc
                    .atom(id.0)
                    .ok_or_else(|| missing("Atom", *id, "set.id"))?;
                if element.as_ref().is_some_and(|e| *e != atom.element)
                    || charge.is_some_and(|charge| charge != atom.charge)
                {
                    affected.push(id.0);
                }
                if label.as_ref().is_some_and(|s| !s.is_empty())
                    && element.as_deref().unwrap_or(&atom.element) != "*"
                {
                    return Err(
                        OpError::invalid("Atom labels require element *").param("set.label")
                    );
                }
            }
            Self::Text { id, .. } => {
                if !doc
                    .annotations
                    .iter()
                    .any(|annotation| annotation.id == id.0)
                {
                    return Err(missing("Annotation", *id, "set.id"));
                }
            }
        }
        Ok(())
    }
}

impl Payload {
    pub(super) fn validate(self, budgets: &Budgets) -> Result<Set, OpError> {
        let targets = match self {
            Self::Single(target) => vec![target],
            Self::Batch(targets) if (1..=MAX_TARGETS).contains(&targets.len()) => targets,
            Self::Batch(_) => {
                return Err(
                    OpError::invalid(format!("Set needs from 1 to {MAX_TARGETS} targets"))
                        .param("set"),
                );
            }
        };
        let mut seen = HashSet::new();
        let mut references = Vec::new();
        for target in &targets {
            target.validate()?;
            let key = match target {
                Target::Bond { a, b, stereo, .. } => {
                    references.extend([*a, *b]);
                    if let Some(atoms) = stereo.as_ref().and_then(|s| s.atoms) {
                        references.extend(atoms);
                    }
                    (a.0.min(b.0), Some(a.0.max(b.0)))
                }
                Target::Atom { id, .. } | Target::Text { id, .. } => {
                    references.push(*id);
                    (id.0, None)
                }
            };
            if !seen.insert(key) {
                return Err(OpError::invalid("Each set target must be distinct").param("set"));
            }
        }
        ids::check_count(&references, budgets).map_err(|error| error.param("set"))?;
        Ok(Set(targets))
    }
}

#[derive(Default)]
pub(super) struct Notices {
    warnings: Vec<String>,
    stereo: Vec<(u64, u64)>,
}

impl Notices {
    pub(super) fn messages(mut self, doc: &Document) -> Vec<String> {
        if self.stereo.into_iter().any(|(a, b)| {
            doc.bond_between(a, b)
                .is_some_and(|(_, bond)| disagrees_with_drawing(doc, bond))
        }) {
            self.warnings.push("E/Z disagrees with the drawing".into());
        }
        self.warnings
    }
}

impl Set {
    pub(super) fn edit(self, base: &Document) -> Result<(Document, Notices), OpError> {
        let mut affected = Vec::new();
        for target in &self.0 {
            target.check(base, &mut affected)?;
        }
        let mut doc = base.clone();
        if !affected.is_empty() {
            // Invalidate old chemistry once, before any of this batch's captured stereo is written.
            doc.invalidate_chemistry(&affected);
        }
        let mut notices = Notices::default();
        let mut mapped = Vec::new();
        let mut deleted = Vec::new();
        for target in self.0 {
            match target {
                Target::Bond {
                    a,
                    b,
                    order,
                    style,
                    stereo,
                } => {
                    let (index, existing) = find_bond(&doc, a, b)?;
                    let mut bond = existing.clone();
                    if let Some(order) = order.filter(|&order| order != bond.order) {
                        bond.order = order;
                        bond.ring_arc = false;
                        bond.projection = false;
                        bond.secondary_display = None;
                        bond.stereo = None;
                        bond.stereo_atoms.clear();
                        bond.stereo_authoritative = false;
                    }
                    if let Some(style) = style {
                        apply_style(&mut bond, a, style)?;
                    }
                    bond.validate_appearance()
                        .map_err(|error| OpError::invalid(error).param("set.style"))?;
                    if let Some(stereo) = stereo {
                        if matches!(stereo.value.as_str(), "e" | "z" | "cis" | "trans") {
                            notices.stereo.push((a.0, b.0));
                        }
                        stereo.apply(a, &mut bond);
                    }
                    if existing.a != bond.a || existing.display != bond.display {
                        // Replacing or flipping drawn stereo supersedes captured winding at its tips.
                        let previous = drawn_stereo_tip(existing);
                        let next = drawn_stereo_tip(&bond);
                        for id in previous.into_iter().chain(next) {
                            if let Some(atom) = doc.atom_mut(id) {
                                atom.stereo = None;
                            }
                        }
                    }
                    if let Some(current) = doc.bonds.get_mut(index) {
                        *current = bond;
                    }
                }
                Target::Atom {
                    id,
                    element,
                    charge,
                    isotope,
                    label,
                    map_num,
                } => {
                    let crystal = doc
                        .models
                        .iter()
                        .any(|m| m.cell.is_some() && m.contains(id.0));
                    let atom = doc
                        .atom_mut(id.0)
                        .ok_or_else(|| missing("Atom", id, "set.id"))?;
                    let element_changed = element.as_ref().is_some_and(|e| *e != atom.element);
                    let charge_changed = charge.is_some_and(|charge| charge != atom.charge);
                    if let Some(element) = element.filter(|_| element_changed) {
                        atom.element = element;
                        atom.display.set_variable(None);
                        atom.isotope = 0;
                        if !crystal {
                            atom.charge = 0;
                        }
                    }
                    if element_changed || charge_changed {
                        atom.explicit_h = 0;
                        atom.no_implicit = crystal || atom.element == "*";
                    }
                    if let Some(charge) = charge {
                        if charge_changed || element_changed {
                            atom.display.hide_charge = false;
                        }
                        atom.charge = charge;
                    }
                    if let Some(isotope) = isotope {
                        atom.isotope = isotope;
                        if let Some(warning) = nuclide_warning(&atom.element, isotope)
                            && !notices.warnings.contains(&warning)
                        {
                            notices.warnings.push(warning);
                        }
                    }
                    if let Some(label) = label {
                        let label = (!label.is_empty()).then_some(label);
                        if atom.display.variable != label {
                            atom.display.set_variable(label);
                        }
                    }
                    if let Some(number) = map_num.filter(|&number| number != atom.map_num) {
                        atom.map_num = number;
                        if number != 0 {
                            mapped.push(id.0);
                        }
                    }
                }
                Target::Text { id, mut text } => {
                    if text.trim().is_empty() {
                        deleted.push(id.0);
                        continue;
                    }
                    let annotation = doc
                        .annotations
                        .iter_mut()
                        .find(|a| a.id == id.0)
                        .ok_or_else(|| missing("Annotation", id, "set.id"))?;
                    if annotation.text != text {
                        let centre = annotation.centre();
                        annotation
                            .format
                            .edited(&annotation.text, &text, 0..annotation.text.len());
                        normalize_subscript_digits(&mut text, &mut annotation.format);
                        annotation.text = text;
                        if annotation.angle != 0. {
                            let (width, height) = annotation.size();
                            annotation.position = centre.offset(-width / 2., -height / 2.);
                        }
                    }
                }
            }
        }
        if !deleted.is_empty() {
            doc.delete(&deleted);
        }
        if !mapped.is_empty() {
            validate_edited_atoms(&doc, &mapped, base)
                .map_err(|error| OpError::invalid(error).param("set.map_num"))?;
        }
        Ok((doc, notices))
    }
}

fn find_bond(doc: &Document, a: ObjectId, b: ObjectId) -> Result<(usize, &Bond), OpError> {
    doc.bond_between(a.0, b.0).ok_or_else(|| {
        if doc.atom(a.0).is_none() {
            missing("Atom", a, "set.a")
        } else if doc.atom(b.0).is_none() {
            missing("Atom", b, "set.b")
        } else {
            OpError::new(
                ErrorKind::UnknownObject,
                format!("Bond between atoms {a} and {b} is not in the drawing"),
            )
            .param("set.b")
        }
    })
}

fn apply_style(bond: &mut Bond, a: ObjectId, style: String) -> Result<(), OpError> {
    let wedge = match style.as_str() {
        "wedge" => Some(BondPreset::Wedge),
        "hash" => Some(BondPreset::HashedWedge),
        "hollow_wedge" => Some(BondPreset::HollowWedge),
        _ => None,
    };
    if let Some(preset) = wedge {
        if !matches!(bond.order, 1 | 4 | 5) {
            return Err(
                OpError::invalid("Unsupported bond appearance for this order").param("set.style"),
            );
        }
        let narrow = if bond.narrowed_at_acceptor() {
            bond.b
        } else {
            bond.a
        };
        if bond.base_display() != style || narrow != a.0 {
            preset.apply_from(bond, a.0);
        }
    } else if style != bond.display {
        if matches!(bond.order, 4 | 5) {
            bond.projection = dative_projects(&style);
        }
        if style == "wavy" {
            bond.secondary_display = None;
        }
        bond.display = style;
    }
    Ok(())
}

fn drawn_stereo_tip(bond: &Bond) -> Option<u64> {
    (bond.order == 1 && !bond.projection && is_stereo_marker(&bond.display)).then_some(bond.a)
}

impl Stereo {
    fn validate(&self) -> Result<(), OpError> {
        match self.value.as_str() {
            "e" | "z" | "cis" | "trans" if self.atoms.is_some() => Ok(()),
            "any" => Ok(()),
            "none" if self.atoms.is_none() => Ok(()),
            _ => Err(OpError::invalid("Use e, z, cis or trans with two atom IDs, any with or without IDs, or none with atoms null").param("set.stereo")),
        }
    }

    fn check(&self, doc: &Document, a: ObjectId, b: ObjectId, order: u8) -> Result<(), OpError> {
        if self.value != "none" && order != 2 {
            return Err(
                OpError::invalid("Captured stereo requires a double bond").param("set.stereo")
            );
        }
        if let Some([left, right]) = self.atoms {
            for (endpoint, other, control) in [(a, b, left), (b, a, right)] {
                if doc.atom(control.0).is_none() {
                    return Err(missing("Atom", control, "set.stereo.atoms"));
                }
                if control == other || doc.bond_between(endpoint.0, control.0).is_none() {
                    return Err(OpError::invalid(
                        "Stereo atoms must be neighbors of their respective bond endpoints",
                    )
                    .param("set.stereo.atoms"));
                }
            }
        }
        Ok(())
    }

    fn apply(self, a: ObjectId, bond: &mut Bond) {
        bond.stereo_authoritative = self.value != "none";
        bond.stereo = bond.stereo_authoritative.then_some(self.value);
        bond.stereo_atoms = match self.atoms {
            Some([left, right]) if bond.a == a.0 => vec![left.0, right.0],
            Some([left, right]) => vec![right.0, left.0],
            None => Vec::new(),
        };
    }
}

// Captured E/Z is relative to the supplied controlling neighbors. Two
// unambiguously opposite sides of the bond axis give E/trans in the drawing.
fn disagrees_with_drawing(doc: &Document, bond: &Bond) -> bool {
    let authored_opposite = match bond.stereo.as_deref() {
        Some("e" | "trans") => true,
        Some("z" | "cis") => false,
        _ => return false,
    };
    let [left, right] = bond.stereo_atoms.as_slice() else {
        return false;
    };
    let position = |id| doc.atom(id).map(|atom| atom.position);
    let (Some(a), Some(b), Some(left), Some(right)) = (
        position(bond.a),
        position(bond.b),
        position(*left),
        position(*right),
    ) else {
        return false;
    };
    let delta = |from: Point, to: Point| {
        (
            f64::from(to.x) - f64::from(from.x),
            f64::from(to.y) - f64::from(from.y),
        )
    };
    let (dx, dy) = delta(a, b);
    let side = |end, control| {
        let (x, y) = delta(end, control);
        let cross = dx * y - dy * x;
        let threshold = 1e-6 * dx.hypot(dy) * x.hypot(y);
        (cross.abs() > threshold).then_some(cross.is_sign_positive())
    };
    side(a, left)
        .zip(side(b, right))
        .is_some_and(|(left, right)| (left != right) != authored_opposite)
}

fn missing(kind: &str, id: ObjectId, param: &'static str) -> OpError {
    OpError::new(
        ErrorKind::UnknownObject,
        format!("{kind} {id} is not in the drawing"),
    )
    .param(param)
}
