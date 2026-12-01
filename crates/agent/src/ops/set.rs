//! In-place property edits over an apply snapshot.
use super::{
    error::{ErrorKind, OpError},
    wire::{ObjectId, described, nullable, object_id_schema},
};
use crate::{
    bonds::{dative_projects, is_stereo_marker},
    document::{Bond, Document, MAX_ANNOTATION_TEXT},
    editing::ELEMENTS,
    reaction_mapping::{MAX_MAP, set_map},
    typography::normalize_subscript_digits,
};
use serde::Deserialize;
use serde_json::{Value, json};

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
    let id = object_id_schema();
    described(
        json!({
            "anyOf": [
                {"type": "null"},
                {
                    "type": "object", "additionalProperties": false,
                    "required": ["kind", "a", "b", "order", "style", "stereo"],
                    "properties": {
                        "kind": {"const": "bond"},
                        "a": id, "b": id,
                        "order": {"type": ["integer", "null"], "minimum": 0, "maximum": 7},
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
                        "charge": {"type": ["integer", "null"], "minimum": i32::MIN, "maximum": i32::MAX},
                        "isotope": {"type": ["integer", "null"], "minimum": 0, "maximum": u32::MAX},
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
        }),
        "Null except for edit set. Use {kind: bond, a, b, order, style, stereo}, {kind: atom, id, element, charge, isotope, label, map_num}, or {kind: text, id, text}. Null properties stay as they are. Use decimal IDs from inspect. Bond style (e.g. plain, wedge, hash, wavy) uses the stored direction. For explicit double-bond stereo send {value: e, z, cis, trans, any or none, atoms: [neighbor of a, neighbor of b]}. atoms can be null for any and must be null for none. Atom labels need element *; an empty label clears it. Use 0 to clear isotope or map_num.",
    )
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Set {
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

impl Set {
    pub(super) fn validate(&self) -> Result<(), OpError> {
        match self {
            Self::Bond {
                order,
                style,
                stereo,
                ..
            } => {
                if order.is_some_and(|order| order > 7) {
                    return Err(
                        OpError::invalid("Bond order must be from 0 to 7").param("set.order")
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
            Self::Text { .. } => {}
        }
        Ok(())
    }

    pub(super) fn apply(self, doc: &mut Document) -> Result<(), OpError> {
        match self {
            Self::Bond {
                a,
                b,
                order,
                style,
                stereo,
            } => {
                let (index, existing) = doc.bond_between(a.0, b.0).ok_or_else(|| {
                    OpError::new(
                        ErrorKind::UnknownObject,
                        format!("Bond between atoms {a} and {b} is not in the drawing"),
                    )
                    .param("set")
                })?;
                let mut bond = existing.clone();
                let order_changed = order.is_some_and(|order| order != bond.order);
                if let Some(order) = order.filter(|_| order_changed) {
                    bond.order = order;
                    bond.ring_arc = false;
                    bond.projection = false;
                    bond.secondary_display = None;
                    bond.stereo = None;
                    bond.stereo_atoms.clear();
                    bond.stereo_authoritative = false;
                }
                let style_changed = style.as_ref().is_some_and(|style| *style != bond.display);
                if let Some(style) = style {
                    if matches!(bond.order, 4 | 5) && (style_changed || order_changed) {
                        bond.projection = dative_projects(&style);
                    }
                    if style == "wavy" && style_changed {
                        bond.secondary_display = None;
                    }
                    bond.display = style;
                }
                if let Some(stereo) = stereo {
                    stereo.apply(doc, a, b, &mut bond)?;
                }
                bond.validate_appearance()
                    .map_err(|error| OpError::invalid(error).param("set"))?;
                if order_changed {
                    doc.invalidate_chemistry(&[a.0, b.0]);
                } else if style_changed
                    && bond.order == 1
                    && (is_stereo_marker(&existing.display) || is_stereo_marker(&bond.display))
                    && !bond.projection
                    && let Some(atom) = doc.atom_mut(bond.a)
                {
                    // A newly drawn wedge takes precedence over imported winding.
                    atom.stereo = None;
                }
                if let Some(existing) = doc.bonds.get_mut(index) {
                    *existing = bond;
                }
            }
            Self::Atom {
                id,
                element,
                charge,
                isotope,
                label,
                map_num,
            } => {
                let existing = doc
                    .atom(id.0)
                    .ok_or_else(|| missing("Atom", id, "set.id"))?;
                let element_changed = element.as_ref().is_some_and(|e| *e != existing.element);
                let charge_changed = charge.is_some_and(|c| c != existing.charge);
                let map_changed = map_num.is_some_and(|n| n != existing.map_num);
                let crystal = (element_changed || charge_changed)
                    && doc
                        .models
                        .iter()
                        .any(|m| m.cell.is_some() && m.contains(id.0));
                if element_changed || charge_changed {
                    doc.invalidate_chemistry(&[id.0]);
                }
                let atom = doc
                    .atom_mut(id.0)
                    .ok_or_else(|| missing("Atom", id, "set.id"))?;
                if let Some(element) = element.filter(|_| element_changed) {
                    atom.element = element;
                    if atom.element != "*" {
                        atom.display.set_variable(None);
                    }
                }
                if element_changed || charge_changed {
                    atom.explicit_h = 0;
                    atom.no_implicit = crystal || atom.element == "*";
                }
                if let Some(charge) = charge.filter(|_| charge_changed) {
                    atom.charge = charge;
                    atom.display.hide_charge = false;
                }
                if let Some(isotope) = isotope {
                    atom.isotope = isotope;
                }
                if let Some(label) = label {
                    let label = (!label.is_empty()).then_some(label);
                    if label.is_some() && atom.element != "*" {
                        return Err(
                            OpError::invalid("Atom labels require element *").param("set.label")
                        );
                    }
                    if atom.display.variable != label {
                        atom.display.set_variable(label);
                    }
                }
                if let Some(number) = map_num.filter(|_| map_changed) {
                    *doc = set_map(doc, id.0, number)
                        .map_err(|error| OpError::invalid(error).param("set.map_num"))?;
                }
            }
            Self::Text { id, mut text } => {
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
        Ok(())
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

    fn apply(
        self,
        doc: &Document,
        a: ObjectId,
        b: ObjectId,
        bond: &mut Bond,
    ) -> Result<(), OpError> {
        if self.value != "none" && bond.order != 2 {
            return Err(
                OpError::invalid("Captured stereo requires a double bond").param("set.stereo")
            );
        }
        let mut atoms = Vec::new();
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
            atoms = if bond.a == a.0 {
                vec![left.0, right.0]
            } else {
                vec![right.0, left.0]
            };
        }
        bond.stereo_authoritative = self.value != "none";
        bond.stereo = bond.stereo_authoritative.then_some(self.value);
        bond.stereo_atoms = atoms;
        Ok(())
    }
}

fn missing(kind: &str, id: ObjectId, param: &'static str) -> OpError {
    OpError::new(
        ErrorKind::UnknownObject,
        format!("{kind} {id} is not in the drawing"),
    )
    .param(param)
}
