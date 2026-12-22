//! In-place property edits over an apply snapshot.
use super::{
    budget::Budgets,
    error::{ErrorKind, OpError},
    ids,
    wire::{ObjectId, described, nullable, object_id_schema},
};
use crate::{
    atom_text::{MAX_ENTERED_CHARGE, charge_kept_status, invalidate_ligand_edits},
    bonds::{BondPreset, dative_projects, finish_triple_edit},
    chemistry::isotopes::{MAX_MASS_NUMBER, nuclide_warning},
    document::{Annotation, Atom, Bond, Document, Point},
    editing::ELEMENTS,
    reaction_mapping::{MAX_MAP, assign_user_map, validate_edited_atoms},
    typography::normalize_subscript_digits,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
mod mechanism;

const MAX_TARGETS: usize = 200;

const ORDERS: &[u8] = &[1, 2, 3, 7];
const STYLES: &[&str] = &[
    "plain",
    "wedge",
    "hash",
    "wavy",
    "bold",
    "hashed",
    "hollow_wedge",
    "dashed",
];

pub(super) fn schema() -> Value {
    let target = json!({"$ref": "#/$defs/set_target"});
    described(
        json!({"anyOf": [
            {"type": "null"},
            target,
            {"type": "array", "minItems": 1, "maxItems": MAX_TARGETS, "items": target}
        ]}),
        "Use inspect IDs. Null keeps values. Element changes reset unset isotope and noncrystal charge. Wedges narrow at a. E/Z atoms are neighbors of a then b. any means unknown and allows null atoms. none clears with null atoms. Labels need element *. Empty clears. Zero clears isotope or map_num. Blank text deletes annotations.",
    )
}

pub(super) fn target_schema() -> Value {
    let id = object_id_schema();
    let side = json!({"$ref":"#/$defs/side"});
    let anchor = json!({"$ref":"#/$defs/anchor"});
    json!({
        "anyOf": [
            {
                "type": "object", "additionalProperties": false,
                "required": ["kind", "a", "b", "order", "style", "stereo"],
                "properties": {
                    "kind": {"const": "bond"},
                    "a": id, "b": id,
                    "order": nullable(json!({"enum": ORDERS})),
                    "style": described(
                        nullable(json!({"enum": STYLES})),
                        "Order 1 allows plain, wedge, hash, wavy, bold, hashed, hollow_wedge. \
                         Order 2 allows plain, wavy, bold, dashed. Order 3 allows plain. \
                         Order 7 (partial) allows plain, dashed.",
                    ),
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
                    "text": {"type": "string"}
                }
            },
            {
                "type":"object", "additionalProperties":false,
                "required":["kind","id","lone_pairs","partial","show_carbon"],
                "properties":{
                    "kind":{"const":"marks"}, "id":id,
                    "lone_pairs":{"anyOf":[{"type":"null"},{"type":"integer","minimum":0,"maximum":4},
                        {"type":"array","items":side,"maxItems":4}]},
                    "partial":{"enum":[null,"+","-","none"]},
                    "show_carbon":{"type":["boolean","null"]}
                }
            },
            {
                "type":"object", "additionalProperties":false,
                "required":["kind","style","from","to"],
                "properties":{"kind":{"const":"flow"},"style":{"enum":["curved","fishhook"]},
                    "from":anchor,"to":anchor}
            },
            {
                "type":"object", "additionalProperties":false,
                "required":["kind","around","superscript"],
                "properties":{"kind":{"const":"bracket"},"around":{"anyOf":[
                    {"type":"array","items":id,"minItems":1},
                    {"type":"object","additionalProperties":false,"required":["rect"],
                     "properties":{"rect":{"type":"array","items":{"type":"number"},"minItems":4,"maxItems":4}}}
                ]},"superscript":{"type":"string","minLength":1,"maxLength":16}}
            }
        ]
    })
}

#[derive(Debug)]
pub(super) struct Set {
    targets: Vec<Target>,
    additions: Vec<mechanism::Addition>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Target {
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
struct Stereo {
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
                if order.is_some_and(|order| !ORDERS.contains(&order)) {
                    return Err(
                        OpError::invalid("Bond order must be 1, 2, 3 or 7").param("set.order")
                    );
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

    /// Resolve each target's index and collect bonds whose edit invalidates stereo.
    fn check(&self, doc: &Document, bond_changes: &mut Vec<u64>) -> Result<usize, OpError> {
        match self {
            Self::Bond {
                a,
                b,
                order,
                style,
                stereo,
            } => {
                bond_atom(doc, *a, "set.a")?;
                bond_atom(doc, *b, "set.b")?;
                let (index, bond) = doc.bond_between(a.0, b.0).ok_or_else(|| {
                    OpError::new(
                        ErrorKind::UnknownObject,
                        format!("Bond between atoms {a} and {b} is not in the drawing"),
                    )
                    .param("set.b")
                })?;
                let changes_chemistry = order.is_some_and(|order| order != bond.order)
                    || style.as_deref().is_some_and(|style| {
                        style_changes(bond, *a, style)
                            && !BondPreset::ALL.into_iter().any(|preset| {
                                preset.parts().1 == style && preset.preserves_chemistry(bond)
                            })
                    });
                if changes_chemistry {
                    bond_changes.extend([a.0, b.0]);
                }
                if let Some(stereo) = stereo {
                    stereo.check(doc, *a, *b, order.unwrap_or(bond.order))?;
                }
                Ok(index)
            }
            Self::Atom {
                id, element, label, ..
            } => {
                let (index, atom) = editable_atom(doc, *id, "set.id")?;
                if label.as_ref().is_some_and(|s| !s.is_empty())
                    && element.as_deref().unwrap_or(&atom.element) != "*"
                {
                    return Err(
                        OpError::invalid("Atom labels require element *").param("set.label")
                    );
                }
                Ok(index)
            }
            Self::Text { id, text } => {
                let index = doc
                    .annotations
                    .iter()
                    .position(|annotation| annotation.id == id.0)
                    .ok_or_else(|| missing("Annotation", *id, "set.id"))?;
                // Check the shared text budget before allocating styles or laying out text.
                Annotation::validate_text(text)
                    .map_err(|error| OpError::new(ErrorKind::Rejected, error).param("set.text"))?;
                Ok(index)
            }
        }
    }
}

/// Like GUI `bond_edit`: attachment-point bonds stay editable.
fn bond_atom(doc: &Document, id: ObjectId, param: &'static str) -> Result<(), OpError> {
    if doc.atom(id.0).is_none() {
        return Err(missing("Atom", id, param));
    }
    if doc.abbreviation_containing(id.0).is_some() {
        return Err(
            OpError::invalid("Expand the abbreviation before changing its bonds").param(param),
        );
    }
    Ok(())
}

fn editable_atom<'a>(
    doc: &'a Document,
    id: ObjectId,
    param: &'static str,
) -> Result<(usize, &'a Atom), OpError> {
    let found = doc
        .atoms
        .iter()
        .enumerate()
        .find(|(_, atom)| atom.id == id.0)
        .ok_or_else(|| missing("Atom", id, param))?;
    if doc.abbreviation_containing(id.0).is_some() || !found.1.centroid.is_empty() {
        return Err(
            OpError::invalid("Expand this group before changing its atoms or bonds").param(param),
        );
    }
    Ok(found)
}

pub(super) fn decode(payload: Value, budgets: &Budgets) -> Result<Set, OpError> {
    let items = match payload {
        Value::Array(items) => items,
        item => vec![item],
    };
    if !(1..=MAX_TARGETS).contains(&items.len()) {
        return Err(
            OpError::invalid(format!("Set needs from 1 to {MAX_TARGETS} targets")).param("set"),
        );
    }
    let mut seen = HashSet::new();
    let mut references = Vec::new();
    let mut targets: Vec<Target> = Vec::new();
    let mut additions: Vec<mechanism::Addition> = Vec::new();
    let invalid = |error: serde_json::Error| OpError::invalid(error.to_string()).param("set");
    for item in items {
        match item.get("kind").and_then(Value::as_str) {
            Some("marks" | "flow" | "bracket") => {
                additions.push(serde_json::from_value(item).map_err(invalid)?)
            }
            _ => targets.push(serde_json::from_value(item).map_err(invalid)?),
        }
    }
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
    mechanism::references(&additions, &mut references)?;
    ids::check_count(&references, budgets).map_err(|error| error.param("set"))?;
    Ok(Set { targets, additions })
}

#[derive(Default)]
pub(super) struct Notices {
    warnings: Vec<String>,
    stereo: Vec<(u64, u64)>,
    pub(super) inserted: Vec<ObjectId>,
}

impl Notices {
    fn warn(&mut self, message: String) {
        if !self.warnings.contains(&message) {
            self.warnings.push(message);
        }
    }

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
        let mut bond_changes = Vec::new();
        let indices = self
            .targets
            .iter()
            .map(|target| target.check(base, &mut bond_changes))
            .collect::<Result<Vec<_>, _>>()?;
        let mut doc = base.clone();
        if !bond_changes.is_empty() {
            doc.invalidate_chemistry(&bond_changes);
        }
        let mut notices = Notices::default();
        let mut atom_changes = Vec::new();
        let mut mapped = Vec::new();
        let mut deleted = Vec::new();
        let mut triples = Vec::new();
        let mut stereos = Vec::new();
        // The checked indices remain stable while editing the draft. Deletion runs last.
        for (target, index) in self.targets.into_iter().zip(indices) {
            match target {
                Target::Bond {
                    a,
                    b,
                    order,
                    style,
                    stereo,
                } => {
                    let bond = doc.bonds.get_mut(index).ok_or_else(missing_draft_target)?;
                    if let Some(order) = order.filter(|&order| order != bond.order) {
                        bond.order = order;
                        bond.ring_arc = false;
                        bond.projection = false;
                        bond.secondary_display = None;
                        if style.is_none() {
                            bond.display = "plain".into();
                        }
                        if order == 3 {
                            triples.push((a.0, b.0));
                        }
                    }
                    if let Some(style) = style {
                        apply_style(bond, a, style);
                    }
                    // Order 7 has two rails. A plain first rail still needs a
                    // dashed second rail, just as it does in a sketch.
                    if bond.order == 7 {
                        bond.secondary_display = match bond.display.as_str() {
                            "plain" => BondPreset::DashedDouble.parts().2.map(str::to_owned),
                            _ => None,
                        };
                    }
                    bond.validate_appearance().map_err(|error| {
                        let allowed = STYLES
                            .iter()
                            .copied()
                            .filter(|&style| {
                                let mut candidate = bond.clone();
                                apply_style(&mut candidate, a, style.to_owned());
                                candidate.validate_appearance().is_ok()
                            })
                            .collect::<Vec<_>>();
                        let mut message = if allowed.is_empty() {
                            error
                        } else {
                            format!(
                                "{error}. Bond order {} supports {}.",
                                bond.order,
                                allowed.join(", ")
                            )
                        };
                        if bond.order == 1 && bond.display == "dashed" {
                            message.push_str(" For a partial bond, set order to 7.");
                        }
                        OpError::invalid(message).param("set.style")
                    })?;
                    if let Some(stereo) = stereo {
                        stereos.push((a, b, stereo));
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
                    let atom = doc.atoms.get_mut(index).ok_or_else(missing_draft_target)?;
                    let element_changed = element.as_ref().is_some_and(|e| *e != atom.element);
                    let charge_changed = charge.is_some_and(|charge| charge != atom.charge);
                    if let Some(element) = element.filter(|_| element_changed) {
                        atom.element = element;
                        atom.display.set_variable(None);
                        atom.isotope = 0;
                        atom.radical_electrons = 0;
                        atom.singlet = false;
                        if !crystal {
                            atom.charge = 0;
                        } else if charge.is_none() && atom.charge != 0 {
                            notices.warn(charge_kept_status(&atom.element, atom.charge));
                        }
                    }
                    if element_changed || charge_changed {
                        atom_changes.push(id.0);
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
                        if let Some(warning) = nuclide_warning(&atom.element, isotope) {
                            notices.warn(warning);
                        }
                    }
                    if let Some(label) = label {
                        let label = (!label.is_empty()).then_some(label);
                        if atom.display.variable != label {
                            atom.display.set_variable(label);
                        }
                    }
                    if let Some(number) = map_num {
                        assign_user_map(atom, number);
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
                        .get_mut(index)
                        .ok_or_else(missing_draft_target)?;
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
        for (a, b) in triples {
            finish_triple_edit(&mut doc, a, b)
                .map_err(|error| OpError::invalid(error).param("set.order"))?;
        }
        if !atom_changes.is_empty() {
            invalidate_ligand_edits(base, &mut doc, &atom_changes)
                .map_err(|error| OpError::invalid(error).param("set"))?;
        }
        // Bond geometry and ligand edits can invalidate stereo. Apply the
        // explicitly requested configurations after both are finished.
        for (a, b, stereo) in stereos {
            let bond = doc
                .bonds
                .iter_mut()
                .find(|bond| bond.connects(a.0, b.0))
                .ok_or_else(missing_draft_target)?;
            if matches!(stereo.value.as_str(), "e" | "z" | "cis" | "trans") {
                notices.stereo.push((a.0, b.0));
            }
            stereo.apply(a, bond);
        }
        if !mapped.is_empty() {
            validate_edited_atoms(&doc, &mapped, base)
                .map_err(|error| OpError::invalid(error).param("set.map_num"))?;
        }
        notices.inserted = mechanism::draw(&mut doc, self.additions)?;
        Ok((doc, notices))
    }
}

fn wedge_preset(style: &str) -> Option<BondPreset> {
    match style {
        "wedge" => Some(BondPreset::Wedge),
        "hash" => Some(BondPreset::HashedWedge),
        "hollow_wedge" => Some(BondPreset::HollowWedge),
        _ => None,
    }
}

fn style_changes(bond: &Bond, a: ObjectId, style: &str) -> bool {
    if wedge_preset(style).is_some() {
        let (display, narrow) = if bond.narrowed_at_acceptor() {
            (bond.base_display(), bond.b)
        } else {
            (bond.display.as_str(), bond.a)
        };
        style != display || narrow != a.0
    } else {
        style != bond.display
    }
}

fn missing_draft_target() -> OpError {
    OpError::failed("A checked set target is missing from the edit draft")
}

fn apply_style(bond: &mut Bond, a: ObjectId, style: String) {
    if !style_changes(bond, a, &style) {
        return;
    }
    if let Some(preset) = wedge_preset(&style) {
        // A style request never changes order. validate_appearance checks the
        // combined order and style after the directional preset is applied.
        let order = bond.order;
        preset.apply_from(bond, a.0);
        bond.order = order;
    } else {
        if matches!(bond.order, 4 | 5) {
            bond.projection = dative_projects(&style);
        }
        if style == "wavy" {
            bond.secondary_display = None;
        }
        bond.display = style;
    }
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
