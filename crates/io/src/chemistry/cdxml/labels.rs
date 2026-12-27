//! Detached label/indicator patches from reference/engine/labels_exchange.py::read_labels.
use super::{
    Error,
    association::{self, ImportPoint, ObjectMapEntry, PreparedAtoms, invalid, numbers},
    presentation::{Attributes, NativeText, NativeTextStyle},
    tree::{Element, Tree},
};
use crate::{
    atom_labels::{Carbons, HydrogenPosition, Settings},
    typography::Script,
};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, thiserror::Error)]
pub enum LabelsError<E> {
    #[error(transparent)]
    Xml(#[from] Error),
    #[error("{0}")]
    Text(E),
}
#[derive(Clone, Debug, Serialize)]
pub struct NativeNumber {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<ImportPoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<NativeTextStyle>,
}
#[derive(Clone, Debug, Serialize)]
pub struct NativeStereo {
    pub show: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<ImportPoint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<NativeTextStyle>,
}
impl NativeStereo {
    fn new(show: bool) -> Self {
        Self {
            show,
            offset: None,
            style: None,
        }
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct NativeAtomDisplay {
    pub carbons: Carbons,
    pub hydrogens: bool,
    pub stereo: NativeStereo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stereo_group: Option<NativeStereo>,
    pub hydrogen_position: HydrogenPosition,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<NativeNumber>,
}
#[derive(Clone, Debug, Serialize)]
pub struct AtomLabel {
    pub id: u64,
    pub display: NativeAtomDisplay,
}
#[derive(Clone, Debug, Serialize)]
pub struct BondIndicator {
    /// Index in the caller's original base bond list, preserving first-match
    /// behavior for duplicate endpoint pairs and either bond orientation.
    pub index: usize,
    pub indicator: NativeStereo,
}
#[derive(Clone, Debug, Serialize)]
pub struct Labels {
    pub atom_labels: Settings,
    /// First atom encounter order. Replace display on the first base atom with
    /// the ID, creating it at the end if absent. Keep all unrelated fields.
    pub atoms: Vec<AtomLabel>,
    /// First source bond encounter order; replace the indicator at this index.
    pub bonds: Vec<BondIndicator>,
    pub objects: Vec<ObjectMapEntry>,
}

enum Owner {
    Atom(usize),
    Bond(usize),
}
impl Owner {
    fn stereo<'a>(&self, output: &'a mut Labels) -> super::Result<&'a mut NativeStereo> {
        match *self {
            Self::Atom(i) => output.atoms.get_mut(i).map(|a| &mut a.display.stereo),
            Self::Bond(i) => output.bonds.get_mut(i).map(|b| &mut b.indicator),
        }
        .ok_or_else(|| invalid("Missing label output owner"))
    }
}
fn yes(attrs: &Attributes, name: &str) -> super::Result<bool> {
    match attrs.get(name).map(String::as_str) {
        None | Some("no") => Ok(false),
        Some("yes") => Ok(true),
        _ => Err(invalid(&format!("Invalid CDXML label setting: {name}"))),
    }
}
fn carbons(attrs: &Attributes) -> super::Result<Carbons> {
    Ok(
        match (
            yes(attrs, "ShowTerminalCarbonLabels")?,
            yes(attrs, "ShowNonTerminalCarbonLabels")?,
        ) {
            (false, false) => Carbons::Skeletal,
            (true, false) => Carbons::Terminal,
            (false, true) => Carbons::Internal,
            (true, true) => Carbons::All,
        },
    )
}
fn inherited(tree: &Tree, element: usize) -> super::Result<Attributes> {
    let mut chain = Vec::new();
    let mut current = Some(element);
    while let Some(index) = current {
        chain.push(index);
        current = tree.node(index)?.parent;
    }
    let mut attrs = Attributes::new();
    for index in chain.into_iter().rev() {
        for (key, value) in &tree.node(index)?.attributes {
            tree.spend(key.len().saturating_add(value.len()))?;
            attrs.insert(key.clone(), value.clone());
        }
    }
    Ok(attrs)
}
/// Whether an element atom's label text puts its hydrogens before the
/// element, as in H2O or H3C.
pub(super) fn hydrogens_first(tree: &Tree, atom: &Element) -> super::Result<bool> {
    if !matches!(atom.attr("NodeType"), None | Some("Element")) {
        return Ok(false);
    }
    let mut text = String::new();
    for &child in &atom.children {
        let label = tree.node(child)?;
        if label.tag == "t" {
            for &run in &label.children {
                text.push_str(&tree.node(run)?.text);
            }
        }
    }
    let Some(rest) = text.strip_prefix('H') else {
        return Ok(false);
    };
    // The element symbol, then at most a charge, as in H3O+.
    let symbol = rest
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '\u{2212}'));
    let mut letters = symbol.chars();
    Ok(letters.next().is_some_and(|c| c.is_ascii_uppercase())
        && letters.all(|c| c.is_ascii_lowercase())
        && symbol.len() <= 2
        && symbol != "H")
}
fn pair(a: u64, b: u64) -> (u64, u64) {
    (a.min(b), a.max(b))
}
/// Accept the generated upright D/L prefix and optional upright parentheses.
/// Indicator text controls appearance only; D/L never supplies configuration.
fn roman_stereo_parentheses(value: &NativeText) -> Option<bool> {
    let [span] = value.format.spans.as_slice() else {
        return None;
    };
    let (text, prefix) = if let Some(text) = value
        .text
        .strip_prefix("D ")
        .or_else(|| value.text.strip_prefix("L "))
    {
        if !matches!(text, "(R)" | "(S)") {
            return None;
        }
        (text, 2)
    } else {
        (value.text.as_str(), 0)
    };
    let mut descriptor = value.format.style.clone();
    descriptor.italic = true;
    if value.format.style.italic
        || !text.starts_with('(')
        || !text.ends_with(')')
        || span.style != descriptor
    {
        return None;
    }
    if span.start == prefix + 1 && span.end == value.text.len() - 1 {
        Some(true)
    } else if prefix != 0 && span.start == prefix && span.end == value.text.len() {
        Some(false)
    } else {
        None
    }
}

/// Read appearance using prepared atoms and positions AFTER conformer scaling.
/// `bond_endpoints` is the existing drawing's bond list in its original order.
/// The text callback is lazy and called in the original all-atoms-then-all-bonds
/// order, even for hidden indicators. It receives the text element's document
/// ordinal and inherited OWNER attributes; use TextReader::read(node,Some(attrs),false).
/// Source XML, chemistry, and an existing drawing are never modified. Imported
/// stereo text controls appearance only and is never stored as chemical truth.
pub fn read_labels<E, F>(
    xml: &str,
    prepared: &PreparedAtoms<'_>,
    bond_endpoints: &[[u64; 2]],
    source_scale: f64,
    mut read_text: F,
) -> std::result::Result<Labels, LabelsError<E>>
where
    F: FnMut(usize, &Attributes) -> std::result::Result<NativeText, E>,
{
    association::scale(source_scale)?;
    if bond_endpoints.len() > 200_000 {
        return Err(Error::Limit.into());
    }
    let tree = Tree::parse_import(xml)?;
    let order = tree.descendants(0)?;
    let ordinals: HashMap<_, _> = order
        .iter()
        .copied()
        .enumerate()
        .map(|(ordinal, node)| (node, ordinal))
        .collect();
    let root_attrs: Attributes = tree.node(0)?.attributes.iter().cloned().collect();
    let mut output = Labels {
        atom_labels: Settings {
            carbons: carbons(&root_attrs)?,
            hydrogens: !yes(&root_attrs, "HideImplicitHydrogens")?,
            stereo: yes(&root_attrs, "ShowAtomStereo")?,
            stereo_groups: root_attrs
                .get("ShowAtomEnhancedStereo")
                .is_none_or(|value| value != "no"),
            ..Default::default()
        },
        atoms: Vec::new(),
        bonds: Vec::new(),
        objects: Vec::new(),
    };
    let mut nodes = HashMap::new();
    let mut positions = HashMap::new();
    let mut entries = HashMap::new();
    let mut source_atoms = Vec::new();
    let mut source_bonds = Vec::new();
    for &index in &order {
        let node = tree.node(index)?;
        if node.tag == "b" {
            source_bonds.push(index);
        }
        if node.tag != "n" {
            continue;
        }
        source_atoms.push(index);
        let values = numbers(
            node.attr("p").unwrap_or(""),
            "Invalid atom label coordinates",
        )?;
        let [x, y] = values.as_slice() else {
            return Err(invalid("Invalid atom label coordinates").into());
        };
        let point = ImportPoint {
            x: x * source_scale,
            y: y * source_scale,
        };
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(invalid("Invalid atom label coordinates").into());
        }
        let id = prepared.identify(
            &tree,
            index,
            point,
            "Could not safely associate atom labels with their atom",
        )?;
        nodes.insert(node.attr("id"), id);
        positions.insert(id, point);
        let attrs = inherited(&tree, index)?;
        let mut display = NativeAtomDisplay {
            carbons: carbons(&attrs)?,
            hydrogens: !yes(&attrs, "HideImplicitHydrogens")?,
            stereo: NativeStereo::new(yes(&attrs, "ShowAtomStereo")?),
            // Only a value that differs from the drawing's setting is an
            // override; ChemDraw repeats the document value on every atom.
            stereo_group: attrs
                .get("ShowAtomEnhancedStereo")
                .map(|_| yes(&attrs, "ShowAtomEnhancedStereo"))
                .transpose()?
                .filter(|&show| show != output.atom_labels.stereo_groups)
                .map(NativeStereo::new),
            hydrogen_position: HydrogenPosition::Auto,
            number: None,
        };
        display.hydrogen_position = match attrs
            .get("LabelDisplay")
            .map(String::as_str)
            .unwrap_or("Auto")
        {
            // ChemDraw's Centered free-text labels; hydrogens have no center.
            "Auto" | "Best" | "Center" => HydrogenPosition::Auto,
            "Left" => HydrogenPosition::Left,
            "Right" => HydrogenPosition::Right,
            "Above" => HydrogenPosition::Above,
            "Below" => HydrogenPosition::Below,
            _ => return Err(invalid("This atom-label alignment is not supported yet").into()),
        };
        // A label written hydrogens first, such as H2O, keeps them on the left.
        if display.hydrogen_position == HydrogenPosition::Auto && hydrogens_first(&tree, node)? {
            display.hydrogen_position = HydrogenPosition::Left;
        }
        if yes(&attrs, "ShowAtomNumber")?
            && let Some(value) = node.attr("AtomNumber").filter(|v| !v.is_empty())
        {
            display.number = Some(NativeNumber {
                text: value.into(),
                offset: None,
                style: None,
            });
        }
        let entry = *entries.entry(id).or_insert_with(|| output.atoms.len());
        if entry == output.atoms.len() {
            output.atoms.push(AtomLabel { id, display });
        } else {
            output
                .atoms
                .get_mut(entry)
                .ok_or_else(|| invalid("Missing label output atom"))?
                .display = display;
        }
        output.objects.push(ObjectMapEntry {
            source: *ordinals
                .get(&index)
                .ok_or_else(|| invalid("Missing source object ordinal"))?,
            atoms: vec![id],
        });
    }
    let mut bonds = HashMap::new();
    for (index, &[a, b]) in bond_endpoints.iter().enumerate() {
        bonds.entry(pair(a, b)).or_insert(index);
    }
    let mut bond_entries = HashMap::new();
    for index in source_atoms.into_iter().chain(source_bonds) {
        let element = tree.node(index)?;
        let attrs = inherited(&tree, index)?;
        let (owner, anchor, show_number) = if element.tag == "n" {
            let id = *nodes
                .get(&element.attr("id"))
                .ok_or_else(|| invalid("Missing label source atom"))?;
            let entry = *entries
                .get(&id)
                .ok_or_else(|| invalid("Missing label output atom"))?;
            (
                Owner::Atom(entry),
                *positions
                    .get(&id)
                    .ok_or_else(|| invalid("Missing label atom position"))?,
                yes(&attrs, "ShowAtomNumber")?,
            )
        } else {
            let missing = || invalid("A stereochemistry indicator refers to a missing bond");
            let a = *nodes.get(&element.attr("B")).ok_or_else(missing)?;
            let b = *nodes.get(&element.attr("E")).ok_or_else(missing)?;
            let bond = *bonds.get(&pair(a, b)).ok_or_else(missing)?;
            let indicator = NativeStereo::new(yes(&attrs, "ShowBondStereo")?);
            let entry = *bond_entries
                .entry(bond)
                .or_insert_with(|| output.bonds.len());
            if entry == output.bonds.len() {
                output.bonds.push(BondIndicator {
                    index: bond,
                    indicator,
                });
            } else {
                output.bonds.get_mut(entry).ok_or_else(missing)?.indicator = indicator;
            }
            let a = positions.get(&a).ok_or_else(missing)?;
            let b = positions.get(&b).ok_or_else(missing)?;
            (
                Owner::Bond(entry),
                ImportPoint {
                    x: (a.x + b.x) / 2.,
                    y: (a.y + b.y) / 2.,
                },
                false,
            )
        };
        let (mut number_seen, mut stereo_seen, mut marker_seen) = (false, false, false);
        for tag in tree.children(index, "objecttag")? {
            let marker = tree.node(tag)?;
            let name = marker.attr("Name");
            let seen = match name {
                // CDX assigns its own object id. No label, children or other
                // annotation data may be silently consumed as a style marker.
                Some(
                    crate::exchange::SOLID_DATIVE_TAG | crate::exchange::UNSPECIFIED_STEREO_TAG,
                ) if !marker_seen
                    && element.tag == "b"
                    && match name {
                        Some(crate::exchange::SOLID_DATIVE_TAG) => {
                            element.attr("Order") == Some("dative")
                        }
                        _ => element.attr("Order") == Some("2") && element.attr("BS").is_none(),
                    }
                    && element.attr("Display") == Some("Solid")
                    && element.attr("Display2").is_none()
                    && marker.children.is_empty()
                    && marker.text.trim().is_empty()
                    && marker
                        .attributes
                        .iter()
                        .all(|(k, _)| matches!(k.as_str(), "Name" | "id")) =>
                {
                    marker_seen = true;
                    continue;
                }
                Some("number") if element.tag == "n" => &mut number_seen,
                Some("stereo") => &mut stereo_seen,
                _ => return Err(invalid("Unsupported or duplicate atom/bond object tag").into()),
            };
            if std::mem::replace(seen, true) {
                return Err(invalid("Unsupported or duplicate atom/bond object tag").into());
            }
            let texts = tree.children(tag, "t")?;
            let [text] = texts.as_slice() else {
                return Err(invalid("An atom indicator must contain one text object").into());
            };
            let source = *ordinals
                .get(text)
                .ok_or_else(|| invalid("Missing source text ordinal"))?;
            let mut value = read_text(source, &attrs).map_err(LabelsError::Text)?;
            if name == Some("stereo")
                && let Some(roman) = roman_stereo_parentheses(&value)
            {
                output.atom_labels.roman_stereo_parentheses |= roman;
                value.format.spans.clear();
                value.format.style.italic = true;
            }
            if !value.format.spans.is_empty() || value.format.style.script != Script::Normal {
                return Err(
                    invalid("Mixed formatting in atom indicators is not supported yet").into(),
                );
            }
            if value.text.is_empty()
                || value.text.chars().count() > 32
                || value.text.chars().any(|c| u32::from(c) < 32)
            {
                return Err(invalid("Invalid atom indicator text").into());
            }
            if (name == Some("number") && !show_number)
                || (name == Some("stereo") && !owner.stereo(&mut output)?.show)
            {
                continue;
            }
            tree.spend(value.format.style.family.len())?;
            let bounds = numbers(
                tree.node(*text)?.attr("BoundingBox").unwrap_or(""),
                "Invalid atom indicator bounds",
            )?;
            let offset = if bounds.is_empty() {
                None
            } else {
                let [x1, y1, x2, y2] = bounds.as_slice() else {
                    return Err(invalid("Invalid atom indicator bounds").into());
                };
                let (x1, y1, x2, y2) = (
                    x1 * source_scale,
                    y1 * source_scale,
                    x2 * source_scale,
                    y2 * source_scale,
                );
                if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
                    return Err(invalid("Invalid atom indicator bounds").into());
                }
                Some(ImportPoint {
                    x: (x1 + x2) / 2. - anchor.x,
                    y: (y1 + y2) / 2. - anchor.y,
                })
            };
            if name == Some("number") {
                let Owner::Atom(entry) = owner else {
                    return Err(invalid("Missing number owner").into());
                };
                output
                    .atoms
                    .get_mut(entry)
                    .ok_or_else(|| invalid("Missing label output atom"))?
                    .display
                    .number = Some(NativeNumber {
                    text: value.text,
                    offset,
                    style: Some(value.format.style),
                });
            } else {
                let stereo = owner.stereo(&mut output)?;
                stereo.style = Some(value.format.style);
                if offset.is_some() {
                    stereo.offset = offset;
                }
            }
        }
    }
    for &index in &order {
        let element = tree.node(index)?;
        if element.tag == "objecttag" && super::graphics::tlc::is_rf_tag(&tree, index)? {
            continue;
        }
        if element.tag == "objecttag"
            && !matches!(
                element
                    .parent
                    .map(|i| tree.node(i))
                    .transpose()?
                    .map(|n| n.tag.as_str()),
                Some("n" | "b")
            )
        {
            return Err(invalid("Unattached object tags are not supported yet").into());
        }
    }
    Ok(output)
}
