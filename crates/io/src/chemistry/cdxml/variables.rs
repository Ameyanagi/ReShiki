//! Drawing-only labels on unspecified atoms; query chemistry remains unsupported.
use super::{
    PreparedCdxml, Result,
    presentation::{self, Attributes, NativeSpan, NativeText, TextReader},
    scene::{MANUAL_LABEL_SCRIPTS, imported_label_scripts},
    tree::Tree,
};
use crate::typography::ScriptRun;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Variable {
    text: String,
    isotope: u16,
    scripts: Vec<ScriptRun>,
    attachment: crate::atom_labels::LabelAttachment,
}
pub(crate) struct Variables {
    labels: HashMap<u32, Variable>,
    only_any_atoms: bool,
}

fn scripts(
    node: roxmltree::Node<'_, '_>,
    reader: &TextReader<'_, '_>,
    expected: &str,
) -> Result<Vec<ScriptRun>> {
    let defaults: Attributes = node
        .attributes()
        .map(|attribute| (attribute.name().into(), attribute.value().into()))
        .collect();
    let mut label: Option<NativeText> = None;
    let mut manual = false;
    for node in node.children().filter(|node| node.has_tag_name("t")) {
        manual |= node.attribute("Name") == Some(MANUAL_LABEL_SCRIPTS);
        let text = reader
            .read(node, Some(&defaults), true)
            .map_err(|error| super::Error::Invalid(error.to_string()))?;
        let Some(label) = &mut label else {
            label = Some(text);
            continue;
        };
        // Unspecified labels may contain several text objects. Carry their
        // scripts into the same concatenated source bytes as the legacy reader.
        let offset = label.text.len();
        let mut end = 0;
        for span in &text.format.spans {
            if end < span.start {
                label.format.spans.push(NativeSpan {
                    start: offset + end,
                    end: offset + span.start,
                    style: text.format.style.clone(),
                });
            }
            label.format.spans.push(NativeSpan {
                start: offset + span.start,
                end: offset + span.end,
                style: span.style.clone(),
            });
            end = span.end;
        }
        if end < text.text.len() {
            label.format.spans.push(NativeSpan {
                start: offset + end,
                end: offset + text.text.len(),
                style: text.format.style,
            });
        }
        label.text.push_str(&text.text);
    }
    // A nickname's displayed text can differ from the query. Its byte ranges
    // only apply if the drawing retains exactly that text.
    let Some(label) = label.filter(|text| text.text == expected) else {
        return Ok(Vec::new());
    };
    imported_label_scripts(&label, manual).map_err(|error| super::Error::Invalid(error.to_string()))
}

pub(crate) fn drawing_variables(xml: &str) -> Result<(String, Variables)> {
    let mut tree = Tree::parse_import(xml)?;
    let mut labels = HashMap::new();
    let mut only_any_atoms = true;
    for index in tree.descendants(0)? {
        let node = tree.node(index)?;
        if node.tag != "n" {
            continue;
        }
        let missing_element =
            node.attr("Element").is_none() && tree.children(index, "fragment")?.is_empty();
        if node.attr("NodeType") == Some("Unspecified")
            && (node.attr("Element") == Some("0") || missing_element)
        {
            let mut label = String::new();
            for text in tree.children(index, "t")? {
                for run in tree.children(text, "s")? {
                    label.push_str(&tree.node(run)?.text);
                }
            }
            if !label.trim().is_empty() && label != "*" {
                if label.chars().count() > 32 || label.chars().any(char::is_control) {
                    return Err(super::Error::Invalid(
                        "Unsupported unspecified atom label".into(),
                    ));
                }
                if let Some(id) = node.attr("id").and_then(|s| s.parse::<u32>().ok()) {
                    only_any_atoms = false;
                    labels.insert(
                        id,
                        Variable {
                            text: label,
                            ..Default::default()
                        },
                    );
                    if missing_element {
                        // ChemDraw can omit zero for an unspecified label.
                        // A nested fragment is a molecular definition instead;
                        // do not reinterpret those wrappers as free text.
                        tree.node_mut(index)?.set("Element", "0".into());
                    }
                }
            }
            continue;
        }
        // Leave repeat counts intact for the link-node reader.
        if node.attr("NodeType") != Some("GenericNickname")
            || node.attr("LinkCountLow").is_some()
            || node.attr("LinkCountHigh").is_some()
        {
            continue;
        }
        let label = node.attr("GenericNickname").unwrap_or("");
        let is_any_atom = matches!(label, "A" | "a");
        // As with free text, keep the label within the drawing's 32-character limit.
        let numbered_r = label.len() <= 32
            && label
                .strip_prefix('R')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let variable = matches!(label, "R" | "X" | "Q" | "M" | "MH") || numbered_r;
        if !is_any_atom
            && (!variable
                || !tree.children(index, "fragment")?.is_empty()
                || node.attr("Radical").is_some_and(|v| v != "None")
                || ["Element", "Charge", "Isotope", "NumHydrogens"]
                    .iter()
                    .any(|key| node.attr(key).is_some_and(|v| v != "0")))
        {
            continue;
        }
        let Some(id) = node.attr("id").and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        only_any_atoms &= is_any_atom;
        let label = label.to_owned();
        let node = tree.node_mut(index)?;
        node.set("NodeType", "Unspecified".into());
        node.set("Element", "0".into());
        node.set("NumHydrogens", "0".into());
        node.attributes.retain(|(key, _)| key != "GenericNickname");
        labels.insert(
            id,
            Variable {
                text: label,
                ..Default::default()
            },
        );
    }
    if !labels.is_empty() {
        let native =
            presentation::parse(xml).map_err(|error| super::Error::Invalid(error.to_string()))?;
        let reader = TextReader::new(native.root_element())
            .map_err(|error| super::Error::Invalid(error.to_string()))?;
        for node in native.descendants().filter(|node| node.has_tag_name("n")) {
            if let Some(label) = node
                .attribute("id")
                .and_then(|id| id.parse::<u32>().ok())
                .and_then(|id| labels.get_mut(&id))
            {
                let text = node
                    .children()
                    .find(|child| child.has_tag_name("t"))
                    .unwrap_or(node);
                label.attachment = text
                    .ancestors()
                    .find_map(|owner| owner.attribute("LabelJustification"))
                    .map(crate::atom_labels::LabelAttachment::from_cdxml)
                    .unwrap_or_default();
                label.scripts = scripts(node, &reader, &label.text)?;
                // The molecular reader interprets R numbers as isotopes. A
                // drawing keeps only the isotope specified on the node.
                if let Some(value) = node.attribute("Isotope") {
                    label.isotope = value
                        .trim()
                        .parse()
                        .map_err(|_| super::Error::Invalid("Invalid isotope".into()))?;
                }
            }
        }
    }
    Ok((
        if labels.is_empty() {
            xml.into()
        } else {
            tree.serialize()?
        },
        Variables {
            labels,
            only_any_atoms,
        },
    ))
}

impl Variables {
    pub(crate) fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }

    pub(crate) fn notice(&self) -> &'static str {
        if self.only_any_atoms {
            "Drawing imported with A/a as labelled dummy atoms; only the labels are kept, not their any-atom (non-hydrogen) query meaning. Molecular properties are unavailable"
        } else {
            "Drawing imported with variable labels as uninterpreted atom text; query semantics and molecular properties are unavailable"
        }
    }

    pub(crate) fn restore(
        &self,
        prepared: &PreparedCdxml,
        document: &mut crate::document::Document,
    ) -> Result<()> {
        let sources = prepared.fragments.iter().flat_map(|f| &f.atom_ids);
        for (&source, &id) in sources.zip(&prepared.molecule.ids) {
            if let Some(label) = self.labels.get(&source) {
                let atom = document.atom_mut(id).ok_or(super::Error::Limit)?;
                atom.display.set_variable(Some(label.text.clone()));
                atom.display.label_scripts = label.scripts.clone();
                atom.display.label_attachment = label.attachment;
                // ChemDraw's LabelDisplay on free text is its flush choice,
                // not a side for hydrogens this label does not have.
                atom.display.hydrogen_position = crate::atom_labels::HydrogenPosition::Auto;
                atom.element = "*".into();
                atom.isotope = u32::from(label.isotope);
                atom.no_implicit = true;
                atom.label_h = 0;
            }
        }
        Ok(())
    }
}
