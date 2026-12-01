//! Detached original CDXML scene assembly and checked drawing reconstruction.
mod circles;
mod ellipses;
mod finish;
mod properties;
mod ring_fills;
#[cfg(test)]
mod tests;
use super::{
    ImportPoint, NativeArrow, NativeAtomDisplay, NativeMark, NativeStereo, ObjectMapEntry,
    PreparedAtoms, PreparedCdxml,
    bonds::{self, NativeBond},
    graphics::{self, NativeGraphic},
    presentation::{
        self, Attributes, NativeDrawingStyle, NativeFormat, NativeText, NativeTextStyle, TextReader,
    },
    tree::Tree,
};
use crate::{
    chemistry::{self, document::Molecule},
    document::{self, Document, Point},
    typography::{Script, ScriptRun},
};
pub use finish::import_cdxml;
use roxmltree::Node;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error(transparent)]
    Preparation(#[from] super::PreparationError),
    #[error(transparent)]
    Xml(#[from] super::Error),
    #[error(transparent)]
    Presentation(#[from] presentation::Error),
    #[error(transparent)]
    Numeric(#[from] presentation::NumericError),
    #[error(transparent)]
    Labels(#[from] super::LabelsError<presentation::Error>),
    #[error(transparent)]
    Arrow(#[from] super::ArrowError),
    #[error(transparent)]
    Graphics(#[from] graphics::Error),
    #[error(transparent)]
    Bonds(#[from] bonds::Error),
    #[error(transparent)]
    Drawing(#[from] chemistry::document::Error),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("'{0}'")]
    Missing(&'static str),
    #[error("CDXML scene exceeds its ID, object, or work limit")]
    Limit,
}
type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Debug, Serialize)]
pub struct NativeCaption {
    pub id: u64,
    pub position: ImportPoint,
    pub text: String,
    pub format: NativeFormat,
    /// Clockwise turn in degrees, about `centre`, or without one about
    /// `position`, as ChemDraw turns text about its anchor.
    #[serde(skip_serializing_if = "is_upright")]
    pub angle: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre: Option<ImportPoint>,
}
fn is_upright(angle: &f32) -> bool {
    *angle == 0.
}
#[derive(Clone, Debug, Serialize)]
pub struct SceneAtom {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_style: Option<NativeTextStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hydrogen_color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub color_override: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<NativeMark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<NativeAtomDisplay>,
}
#[derive(Clone, Debug, Serialize)]
pub struct SceneBond {
    #[serde(flatten)]
    pub bond: NativeBond,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indicator: Option<NativeStereo>,
}
#[derive(Clone, Debug, Serialize)]
pub struct NativeScene {
    pub drawing_style: NativeDrawingStyle,
    pub atoms: Vec<SceneAtom>,
    pub bonds: Vec<SceneBond>,
    pub annotations: Vec<NativeCaption>,
    pub arrows: Vec<NativeArrow>,
    pub atom_labels: crate::atom_labels::Settings,
    pub graphics: Vec<NativeGraphic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<crate::graphics::Graphic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ring_fills: Vec<crate::ring_fills::RingFill>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub property_captions: Vec<crate::linked_properties::PropertyCaption>,
    pub groups: Vec<crate::grouping::Group>,
    pub abbreviations: Vec<crate::abbreviations::Abbreviation>,
}
#[derive(Clone, Debug, Serialize)]
pub struct CdxmlScene {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
    #[serde(skip_serializing_if = "crate::generic::Generic::is_empty")]
    pub generic: crate::generic::Generic,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub generic_labels: Vec<(u64, String)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attachments::Attachment>,
    pub molecule: Molecule,
    #[serde(skip)]
    pub singlets: Vec<bool>,
    pub conformer_3d: Option<bool>,
    pub base: NativeScene,
    /// Object identities remain ordinals in PreparedCdxml::expanded_xml, even
    /// after owned circles are excluded from subsequent readers.
    pub objects: Vec<ObjectMapEntry>,
    pub removed_sources: Vec<usize>,
    #[serde(skip)]
    pub(crate) map_origins: Vec<(u64, crate::document::MapOrigin)>,
    /// Purposes ReShiki wrote, with the atom or arrow each applies to.
    #[serde(skip)]
    pub purposes: Vec<(crate::purpose::Purpose, u64)>,
}
#[derive(Clone, Debug)]
pub struct ImportedCdxml {
    pub molecule: Molecule,
    pub document: Document,
    pub notices: Vec<String>,
}

pub const HIDDEN_DRAWING_NOTICE: &str = "Hidden drawing objects were omitted. Keep the original ChemDraw file to preserve their visibility settings.";

fn point(text: &str, scale: f64) -> Result<ImportPoint> {
    let mut xy = [0.0; 2];
    let mut count = 0usize;
    for text in text.split_whitespace() {
        let value = super::numeric::float(text)?;
        if !value.is_finite() {
            return Err(SceneError::Invalid("Invalid CDXML coordinates"));
        }
        if let Some(slot) = xy.get_mut(count) {
            *slot = value;
        }
        count += 1;
    }
    if count < 2 {
        return Err(SceneError::Invalid("Invalid CDXML coordinates"));
    }
    Ok(ImportPoint {
        x: xy[0] * scale,
        y: xy[1] * scale,
    })
}
fn attributes(node: Node<'_, '_>) -> Attributes {
    node.attributes()
        .map(|a| (a.name().into(), a.value().into()))
        .collect()
}
fn plain(mut style: NativeTextStyle) -> NativeTextStyle {
    style.script = Script::Normal;
    style.formula = false;
    style
}
fn default_style() -> NativeTextStyle {
    NativeTextStyle {
        family: "Arial".into(),
        size_pt: 10.0,
        bold: false,
        italic: false,
        underline: false,
        color: presentation::NativeColor([0.0; 3]),
        script: Script::Normal,
        formula: false,
    }
}
fn label_presentation(text: NativeText) -> Result<(NativeTextStyle, Option<[u8; 3]>)> {
    let style = plain(text.format.style.clone());
    // Only the attached H/count may carry a second color. It remains part
    // of one chemical atom label, with unchanged geometry and chemistry.
    let isotope = text.text.bytes().take_while(u8::is_ascii_digit).count();
    let core = text.text.get(isotope..).unwrap_or_default();
    let core_len = 1 + core
        .bytes()
        .skip(1)
        .take_while(u8::is_ascii_lowercase)
        .count();
    let h_start = isotope + core_len;
    let h_range = text
        .text
        .get(h_start..)
        .filter(|s| s.starts_with('H'))
        .map(|s| h_start..h_start + 1 + s.bytes().skip(1).take_while(u8::is_ascii_digit).count());
    let mut hydrogen_color = None;
    for span in &text.format.spans {
        let mut run = plain(span.style.clone());
        if run == style {
            continue;
        }
        let color = run.color;
        run.color = style.color;
        if run != style
            || !h_range
                .as_ref()
                .is_some_and(|r| r.start <= span.start && span.end <= r.end)
        {
            return Err(SceneError::Invalid(
                "Mixed fonts within a CDXML atom label are not supported yet",
            ));
        }
        if hydrogen_color.is_some_and(|previous| previous != color) {
            return Err(SceneError::Invalid(
                "Mixed colors within attached hydrogen text are not supported",
            ));
        }
        hydrogen_color = Some(color);
    }
    if let (Some(color), Some(range)) = (hydrogen_color, h_range) {
        for index in range {
            let actual = text
                .format
                .spans
                .iter()
                .find(|s| s.start <= index && index < s.end)
                .map_or(style.color, |s| s.style.color);
            if actual != color {
                return Err(SceneError::Invalid(
                    "Mixed colors within attached hydrogen text are not supported",
                ));
            }
        }
    }
    let hydrogen_color = hydrogen_color.map(|c| c.into_document()).transpose()?;
    Ok((style, hydrogen_color))
}

pub(super) const MANUAL_LABEL_SCRIPTS: &str = "ReShiki manual label scripts";

/// Preserve scripts on drawing labels without treating ChemDraw's Formula
/// face as a manual baseline override; beside explicit scripts it resolves to
/// the counts and charge it draws. Automatic ReShiki exports already use
/// explicit faces, so identical runs need their provenance name to stay manual.
pub(super) fn imported_label_scripts(text: &NativeText, manual: bool) -> Result<Vec<ScriptRun>> {
    const INVALID: SceneError = SceneError::Invalid("Invalid CDXML label script range");
    let mut styles: Vec<(usize, usize, &NativeTextStyle)> = Vec::new();
    let mut end = 0;
    for span in &text.format.spans {
        if !(end <= span.start && span.start < span.end && span.end <= text.text.len()) {
            return Err(INVALID);
        }
        styles.push((end, span.start, &text.format.style));
        styles.push((span.start, span.end, &span.style));
        end = span.end;
    }
    styles.push((end, text.text.len(), &text.format.style));
    let formula = styles
        .iter()
        .any(|(start, end, style)| start < end && style.formula);
    let scripted = styles
        .iter()
        .any(|(start, end, style)| start < end && style.script != Script::Normal);
    // Formula-face text beside explicit scripts keeps ChemDraw's formula look
    // (SO4 in Formula, then a raised 2-), as typography::layout draws it.
    let mut runs: Vec<ScriptRun> = Vec::new();
    let (mut previous, mut lowered) = (' ', false);
    for (start, end, style) in styles {
        for (offset, c) in text.text.get(start..end).ok_or(INVALID)?.char_indices() {
            let mut script = style.script;
            if style.formula && script == Script::Normal {
                script = crate::typography::formula_script(previous, c, lowered);
                lowered = script == Script::Subscript;
            }
            previous = c;
            let start = start + offset;
            let end = start + c.len_utf8();
            match runs.last_mut() {
                Some(last) if last.end == start && last.script == script => last.end = end,
                _ => runs.push(ScriptRun { start, end, script }),
            }
        }
    }
    if !scripted && (!manual || formula) {
        return Ok(Vec::new());
    }
    if !manual
        && runs
            .iter()
            .map(|run| (run.start..run.end, run.script))
            .eq(crate::typography::label_runs(&text.text))
    {
        return Ok(Vec::new());
    }
    crate::typography::normalize_label_scripts(&text.text, &runs).map_err(|_| INVALID)
}

fn atom_slot(
    atoms: &mut Vec<SceneAtom>,
    slots: &mut HashMap<u64, usize>,
    id: u64,
) -> Result<usize> {
    if let Some(&slot) = slots.get(&id) {
        return Ok(slot);
    }
    if atoms.len() >= 100_000 {
        return Err(SceneError::Limit);
    }
    let slot = atoms.len();
    atoms.push(SceneAtom {
        id,
        highlight: None,
        text_style: None,
        hydrogen_color: None,
        color_override: false,
        marks: Vec::new(),
        display: None,
    });
    slots.insert(id, slot);
    Ok(slot)
}
struct Objects {
    entries: Vec<ObjectMapEntry>,
    slots: HashMap<usize, usize>,
    members: usize,
}
impl Objects {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            slots: HashMap::new(),
            members: 0,
        }
    }
    fn put(&mut self, source: usize, atoms: Vec<u64>) -> Result<()> {
        let previous = self
            .slots
            .get(&source)
            .and_then(|&i| self.entries.get(i))
            .map_or(0, |p| p.atoms.len());
        self.members = self
            .members
            .checked_sub(previous)
            .and_then(|n| n.checked_add(atoms.len()))
            .filter(|n| *n <= 1_000_000)
            .ok_or(SceneError::Limit)?;
        if let Some(&slot) = self.slots.get(&source) {
            self.entries.get_mut(slot).ok_or(SceneError::Limit)?.atoms = atoms;
        } else {
            if self.entries.len() >= 100_000 {
                return Err(SceneError::Limit);
            }
            self.slots.insert(source, self.entries.len());
            self.entries.push(ObjectMapEntry { source, atoms });
        }
        Ok(())
    }
    fn get(&self, source: usize) -> Option<&[u64]> {
        self.slots
            .get(&source)
            .and_then(|&i| self.entries.get(i))
            .map(|e| e.atoms.as_slice())
    }
}

impl CdxmlScene {
    /// The drawing objects each file object became, by the file's object ID.
    pub fn file_objects(&self, prepared: &PreparedCdxml) -> Result<HashMap<u64, Vec<u64>>> {
        let source = presentation::parse(&prepared.expanded_xml)?;
        let nodes: Vec<_> = source.descendants().filter(Node::is_element).collect();
        let mut out: HashMap<u64, Vec<u64>> = HashMap::new();
        let atoms: HashSet<_> = prepared.molecule.ids.iter().copied().collect();
        for entry in &self.objects {
            let Some(node) = nodes.get(entry.source) else {
                continue;
            };
            if let Some(id) = node.attribute("id").and_then(|id| id.parse().ok()) {
                out.entry(id).or_default().extend(&entry.atoms);
            }
            // A step may name a group of captions or other objects. Atoms
            // join a group only through their fragments below, so a charge
            // mark in the group does not bring in its owner atom.
            for group in node.ancestors().skip(1).filter(|n| n.has_tag_name("group")) {
                if let Some(id) = group.attribute("id").and_then(|id| id.parse().ok()) {
                    let objects = entry.atoms.iter().filter(|id| !atoms.contains(id));
                    out.entry(id).or_default().extend(objects);
                }
            }
        }
        let atom_sources = prepared.fragments.iter().flat_map(|f| &f.atom_ids);
        for (&file, &drawing) in atom_sources.zip(&prepared.molecule.ids) {
            out.entry(u64::from(file)).or_default().push(drawing);
        }
        for fragment in &prepared.fragment_bindings {
            if let Some(node) = nodes.get(fragment.source) {
                for group in node.ancestors().filter(|n| n.has_tag_name("group")) {
                    if let Some(id) = group.attribute("id").and_then(|id| id.parse().ok()) {
                        out.entry(id).or_default().extend(&fragment.atoms);
                    }
                }
            }
        }
        for ids in out.values_mut() {
            ids.sort_unstable();
            ids.dedup();
        }
        Ok(out)
    }
}

/// Assemble native helper values without narrowing numbers or changing the
/// prepared snapshot. All source identities refer to its expanded XML.
pub fn assemble_cdxml(prepared: &PreparedCdxml) -> Result<CdxmlScene> {
    check_scene_limits(prepared)?;
    let source = presentation::parse(&prepared.expanded_xml)?;
    let nodes = source
        .descendants()
        .filter(Node::is_element)
        .collect::<Vec<_>>();
    let ordinals: HashMap<_, _> = nodes.iter().enumerate().map(|(i, n)| (n.id(), i)).collect();
    let root = source.root_element();
    let reader = TextReader::new(root)?;
    let next_id = first_scene_id(prepared)?;
    let mut objects = seed_objects(prepared, &nodes)?;
    let hidden = hidden_drawing_sources(&nodes, &ordinals)?;
    for &source in &hidden {
        // An explicit empty mapping also stops logical groups from descending
        // into omitted objects and accidentally claiming their children.
        objects.put(source, Vec::new())?;
    }
    let mut base = base_scene(prepared);
    let next_id = read_captions_and_arrows(
        prepared,
        &nodes,
        &ordinals,
        &reader,
        &mut base,
        &mut objects,
        next_id,
    )?;
    let association = PreparedAtoms::new(
        &prepared.molecule.state.graph.atoms,
        &prepared.molecule.positions,
    )?;
    let mut tree = Tree::parse_import(&prepared.expanded_xml)?;
    let order = tree.descendants(0)?;
    let source_by_index: HashMap<_, _> = order
        .iter()
        .copied()
        .enumerate()
        .map(|(ordinal, index)| (index, ordinal))
        .collect();
    let mut slots = styled_label_atoms(
        prepared,
        &nodes,
        &reader,
        &association,
        &tree,
        &order,
        &mut base,
    )?;
    highlighted_atoms(
        prepared,
        &nodes,
        &association,
        &tree,
        &order,
        &mut base,
        &mut slots,
    )?;
    mark_patches(prepared, &association, &mut base, &mut slots, &mut objects)?;
    label_patches(
        prepared,
        &nodes,
        &reader,
        &association,
        &mut base,
        &mut slots,
        &mut objects,
    )?;
    let mut purposes = Vec::new();
    for (ordinal, node) in nodes.iter().enumerate() {
        let Some(text) = node.attribute(crate::exchange::PURPOSE) else {
            continue;
        };
        let Some(purpose) = crate::purpose::Purpose::ALL
            .into_iter()
            .find(|p| p.label() == text)
        else {
            continue;
        };
        if node.has_tag_name("n") {
            let p = point(
                node.attribute("p").ok_or(SceneError::Missing("p"))?,
                prepared.source_scale,
            )?;
            let index = *order.get(ordinal).ok_or(SceneError::Limit)?;
            // The purpose goes to the atom's whole molecule.
            if let Ok(id) = association.identify(&tree, index, p, "") {
                purposes.push((purpose, id));
            }
        } else if let Some(ids) = objects.get(ordinal) {
            purposes.extend(ids.iter().map(|id| (purpose, *id)));
        }
    }
    let Remap {
        removed,
        old_to_new,
        new_to_old,
        filtered,
    } = remove_owned_circles(&mut tree, prepared, &source_by_index)?;
    let filtered_source = presentation::parse(&filtered)?;
    for (source, fill) in ring_fills::read(&nodes, &order, &tree, prepared, &association)? {
        if hidden.contains(&source) {
            continue;
        }
        objects.put(source, fill.atoms.clone())?;
        base.ring_fills.push(fill);
    }
    base.property_captions =
        properties::read(&nodes, &order, &tree, prepared, &association, &objects)?;
    graphic_objects(
        &filtered_source,
        prepared,
        next_id,
        &old_to_new,
        &new_to_old,
        &mut base,
        &mut objects,
    )?;
    extend_fragment_objects(&nodes, &order, &tree, &source_by_index, &mut objects)?;
    let tables = super::tables::read(
        root,
        prepared.source_scale,
        &objects.entries,
        next_id
            .checked_add(base.graphics.len() as u64)
            .ok_or(SceneError::Limit)?,
    )?;
    for (source, id) in tables.bindings {
        objects.put(source, vec![id])?;
    }
    base.tables = tables.graphics;
    groups_and_abbreviations(
        prepared,
        &filtered,
        &objects,
        &old_to_new,
        next_id,
        &mut base,
    )?;
    restore_abbreviation_presentations(prepared, root, &reader, &mut base)?;
    let mut scene = scene_result(prepared, base, objects, removed, &source_by_index)?;
    scene.purposes = purposes;
    let marked: HashMap<_, _> = nodes
        .iter()
        .filter(|n| n.has_tag_name("n"))
        .filter_map(|n| {
            use crate::document::MapOrigin;
            let origin = match n.attribute(crate::exchange::MAP_ORIGIN)? {
                "automatic" => MapOrigin::Automatic,
                "user" => MapOrigin::User,
                "imported" => MapOrigin::Imported,
                "unspecified" => MapOrigin::Unspecified,
                _ => return None,
            };
            Some((n.attribute("id")?.parse::<u32>().ok()?, origin))
        })
        .collect();
    scene.map_origins = prepared
        .fragments
        .iter()
        .flat_map(|f| &f.atom_ids)
        .zip(&prepared.molecule.ids)
        .filter_map(|(file, &id)| Some((id, *marked.get(file)?)))
        .collect();
    if !hidden.is_empty() {
        scene.notices.push(HIDDEN_DRAWING_NOTICE.into());
    }
    if root
        .children()
        .filter(|node| node.has_tag_name("page"))
        .count()
        > 1
    {
        scene.notices.push(super::pages::NOTICE.into());
    }
    Ok(scene)
}
fn hidden_drawing_sources(
    nodes: &[Node<'_, '_>],
    ordinals: &HashMap<roxmltree::NodeId, usize>,
) -> Result<BTreeSet<usize>> {
    let mut hidden = BTreeSet::new();
    for node in nodes
        .iter()
        .filter(|node| node.attribute("Visible") == Some("no"))
    {
        // Unspecified wildcard anchors already stay as invisible editor
        // markers in the native model, including their connected bonds.
        if node.has_tag_name("n")
            && node.attribute("NodeType") == Some("Unspecified")
            && node.attribute("Element") == Some("0")
            && node
                .children()
                .filter(|n| n.has_tag_name("t"))
                .flat_map(|n| n.children().filter(|s| s.has_tag_name("s")))
                .filter_map(|s| s.text())
                .collect::<String>()
                == "*"
        {
            continue;
        }
        let represented: Vec<_> = node
            .children()
            .filter(|n| n.has_tag_name("represent"))
            .collect();
        // Attached charge marks already have a native hidden-charge setting.
        // Other chemical objects cannot be dropped as presentation artwork.
        if node.has_tag_name("graphic")
            && !represented.is_empty()
            && represented
                .iter()
                .all(|n| n.attribute("attribute") == Some("Charge"))
        {
            continue;
        }
        if !matches!(
            node.tag_name().name(),
            "t" | "arrow" | "curve" | "graphic" | "embeddedobject" | "tlcplate"
        ) || !represented.is_empty()
            || node.attribute("ChemicallySignificant") == Some("yes")
            || node.attribute("ObjectID").is_some_and(|id| !id.is_empty())
            || node.has_tag_name("t") && node.parent_element().is_some_and(|n| n.has_tag_name("n"))
            || node
                .descendants()
                .any(|n| n.is_element() && matches!(n.tag_name().name(), "n" | "b" | "fragment"))
        {
            return Err(SceneError::Invalid(
                "Hidden chemical objects are not supported",
            ));
        }
        for child in node.descendants().filter(Node::is_element) {
            hidden.insert(*ordinals.get(&child.id()).ok_or(SceneError::Limit)?);
        }
    }
    Ok(hidden)
}
fn check_scene_limits(prepared: &PreparedCdxml) -> Result<()> {
    let members = prepared
        .fragment_bindings
        .iter()
        .try_fold(0usize, |total, entry| {
            total
                .checked_add(entry.atoms.len())
                .filter(|n| *n <= 1_000_000)
        });
    if prepared.molecule.ids.len() > 100_000
        || prepared.bonds.len() > 300_000
        || prepared.fragment_bindings.len() > 100_000
        || members.is_none()
    {
        return Err(SceneError::Limit);
    }
    Ok(())
}
fn first_scene_id(prepared: &PreparedCdxml) -> Result<u64> {
    let next_id = u64::try_from(prepared.molecule.ids.len())
        .map_err(|_| SceneError::Limit)?
        .checked_add(1)
        .ok_or(SceneError::Limit)?;
    if prepared
        .molecule
        .ids
        .iter()
        .enumerate()
        .any(|(i, id)| u64::try_from(i + 1).ok() != Some(*id))
    {
        return Err(SceneError::Invalid("Prepared CDXML atom IDs changed"));
    }
    Ok(next_id)
}
fn seed_objects(prepared: &PreparedCdxml, nodes: &[Node<'_, '_>]) -> Result<Objects> {
    let mut objects = Objects::new();
    for binding in &prepared.fragment_bindings {
        if binding.source >= nodes.len() {
            return Err(SceneError::Limit);
        }
        objects.put(binding.source, binding.atoms.clone())?;
    }
    Ok(objects)
}
fn base_scene(prepared: &PreparedCdxml) -> NativeScene {
    NativeScene {
        drawing_style: prepared.drawing_style.clone(),
        atoms: Vec::new(),
        bonds: prepared
            .bonds
            .iter()
            .cloned()
            .map(|bond| SceneBond {
                bond,
                indicator: None,
            })
            .collect(),
        annotations: Vec::new(),
        arrows: Vec::new(),
        atom_labels: Default::default(),
        graphics: Vec::new(),
        tables: Vec::new(),
        ring_fills: Vec::new(),
        property_captions: Vec::new(),
        groups: Vec::new(),
        abbreviations: Vec::new(),
    }
}
fn read_captions_and_arrows(
    prepared: &PreparedCdxml,
    nodes: &[Node<'_, '_>],
    ordinals: &HashMap<roxmltree::NodeId, usize>,
    reader: &TextReader<'_, '_>,
    base: &mut NativeScene,
    objects: &mut Objects,
    mut next_id: u64,
) -> Result<u64> {
    let arrows = super::ArrowReader::new(&prepared.expanded_xml)?;
    let stepped = stepped_arrows(nodes);
    // The graphics reader reads the pages of a CDXML document; on a lone
    // page a line stays an arrow, as before.
    let document = nodes.first().is_some_and(|root| root.has_tag_name("CDXML"));
    let panels: HashSet<_> = nodes
        .iter()
        .filter(|n| graphics::panel_record(**n).is_some())
        .map(|n| n.id())
        .collect();
    for page in nodes.iter().filter(|n| n.has_tag_name("page")) {
        let mut defaults = Attributes::new();
        let ancestors: Vec<_> = page
            .ancestors()
            .filter(|n| n.has_tag_name("page"))
            .collect();
        for ancestor in ancestors.into_iter().rev() {
            defaults.extend(attributes(ancestor));
        }
        for node in page.descendants().filter(Node::is_element) {
            // A native cell is itself a page. Its text and arrows are read
            // once, with that nearest page's defaults.
            if node.ancestors().skip(1).find(|n| n.has_tag_name("page")) != Some(*page) {
                continue;
            }
            let ordinal = *ordinals.get(&node.id()).ok_or(SceneError::Limit)?;
            if matches!(objects.get(ordinal), Some([])) {
                continue;
            }
            // A panel's titles come back with the panel.
            if node.ancestors().any(|a| panels.contains(&a.id())) {
                continue;
            }
            if node.has_tag_name("t")
                && node
                    .parent_element()
                    .is_none_or(|p| !matches!(p.tag_name().name(), "n" | "objecttag"))
            {
                let text = reader.read(node, Some(&defaults), false)?;
                let corner = node
                    .attribute("BoundingBox")
                    .or_else(|| node.attribute("p"))
                    .unwrap_or("0 0");
                let position = point(corner, prepared.source_scale)?;
                // Degrees in 16.16 fixed point.
                let angle = (super::numeric::float(node.attribute("RotationAngle").unwrap_or("0"))?
                    / 65536.)
                    .rem_euclid(360.) as f32;
                // A broken angle reads as upright text.
                let angle = if angle.is_finite() { angle } else { 0. };
                // A turned caption's box surrounds the turned text, so its
                // centre is the text's centre.
                let centre = match node.attribute("BoundingBox") {
                    Some(bounds) if angle != 0. => {
                        let far: Vec<_> = bounds.split_whitespace().skip(2).collect();
                        let far = point(&far.join(" "), prepared.source_scale)?;
                        Some(ImportPoint {
                            x: (position.x + far.x) / 2.,
                            y: (position.y + far.y) / 2.,
                        })
                    }
                    _ => None,
                };
                base.annotations.push(NativeCaption {
                    id: next_id,
                    position,
                    text: text.text,
                    format: text.format,
                    angle,
                    centre,
                });
            } else if node.has_tag_name("arrow")
                && !(document
                    && graphics::bare_stroke(node)
                    && !node.attribute("id").is_some_and(|id| stepped.contains(id)))
                || node.has_tag_name("curve")
                    && ["ArrowheadHead", "ArrowheadTail"].iter().any(|key| {
                        !matches!(
                            node.attribute(*key).unwrap_or("None"),
                            "None" | "Unspecified"
                        )
                    })
                    && arrows.legacy_curve(ordinal, prepared.source_scale)?
            {
                base.arrows.push(arrows.read_drawing(
                    ordinal,
                    prepared.source_scale,
                    &prepared.palette.colors,
                    next_id,
                )?);
            } else {
                continue;
            }
            objects.put(ordinal, vec![next_id])?;
            next_id = next_id.checked_add(1).ok_or(SceneError::Limit)?;
        }
    }
    Ok(next_id)
}
/// The IDs of the arrows ChemDraw's reaction steps list, directly or by the
/// older graphic that an arrow supersedes.
fn stepped_arrows<'a>(nodes: &[Node<'a, '_>]) -> HashSet<&'a str> {
    let listed: HashSet<_> = nodes
        .iter()
        .filter(|n| n.has_tag_name("step"))
        .filter_map(|n| n.attribute("ReactionStepArrows"))
        .flat_map(str::split_whitespace)
        .collect();
    let superseding = nodes
        .iter()
        .filter(|n| n.attribute("id").is_some_and(|id| listed.contains(id)))
        .filter_map(|n| n.attribute("SupersededBy"));
    superseding.chain(listed.iter().copied()).collect()
}
fn styled_label_atoms(
    prepared: &PreparedCdxml,
    nodes: &[Node<'_, '_>],
    reader: &TextReader<'_, '_>,
    association: &PreparedAtoms<'_>,
    tree: &Tree,
    order: &[usize],
    base: &mut NativeScene,
) -> Result<HashMap<u64, usize>> {
    let synthetic = presentation::parse("<t><s/></t>")?;
    // DrawingStyle already carries the document font family and size. Only
    // inherited face/color needs an extra patch on otherwise unlabelled atoms.
    // Inspect declared defaults without reading a synthetic style: an unused
    // palette need not even contain the default text-color index. The reader
    // validates resolved styles below only when an atom actually uses them.
    let root = nodes.first().ok_or(SceneError::Limit)?;
    let inherited_face = root
        .attribute("LabelFace")
        .is_some_and(|face| !matches!(super::numeric::integer(face), Ok(Some(0 | 32 | 64 | 96))));
    let inherited_color = root.attribute("LabelColor").is_some_and(|color| {
        super::numeric::integer(color)
            .ok()
            .flatten()
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| reader.palette().colors.get(index))
            .is_none_or(|color| *color != presentation::NativeColor([0.; 3]))
    });
    let inherited_presentation = inherited_face || inherited_color;
    let mut slots = HashMap::new();
    for (ordinal, node) in nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.has_tag_name("n"))
    {
        let label = node.children().find(|n| n.has_tag_name("t"));
        if label.is_none()
            && !inherited_presentation
            && !["LabelFont", "LabelSize", "LabelFace", "LabelColor"]
                .iter()
                .any(|key| node.attribute(*key).is_some())
        {
            continue;
        }
        let text = reader.read(
            label.unwrap_or(synthetic.root_element()),
            Some(&attributes(*node)),
            true,
        )?;
        let (style, hydrogen_color) = label_presentation(text)?;
        if style == default_style() && hydrogen_color.is_none() {
            continue;
        }
        let p = point(
            node.attribute("p").ok_or(SceneError::Missing("p"))?,
            prepared.source_scale,
        )?;
        let id = association.identify_with_tolerance(
            tree,
            *order.get(ordinal).ok_or(SceneError::Limit)?,
            p,
            0.01,
            "Could not safely associate CDXML text style with its atom",
        )?;
        // Native appends styled patches; later marks/labels alter the FIRST
        // patch with this ID, while reconstruction takes the LAST patch.
        if base.atoms.len() >= 100_000 {
            return Err(SceneError::Limit);
        }
        slots.entry(id).or_insert(base.atoms.len());
        base.atoms.push(SceneAtom {
            id,
            highlight: None,
            text_style: Some(style),
            hydrogen_color,
            color_override: false,
            marks: Vec::new(),
            display: None,
        });
    }
    Ok(slots)
}
fn highlighted_atoms(
    prepared: &PreparedCdxml,
    nodes: &[Node<'_, '_>],
    association: &PreparedAtoms<'_>,
    tree: &Tree,
    order: &[usize],
    base: &mut NativeScene,
    slots: &mut HashMap<u64, usize>,
) -> Result<()> {
    // Use the same checked coordinate/element association as text and marks.
    // A highlighted skeletal carbon has no label, so this cannot be folded
    // into the styled-label loop above.
    for (ordinal, node) in nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.has_tag_name("n"))
    {
        let Some(color) =
            presentation::highlight(node.attribute("highlightColor"), &prepared.palette.colors)?
        else {
            continue;
        };
        let position = point(
            node.attribute("p").ok_or(SceneError::Missing("p"))?,
            prepared.source_scale,
        )?;
        let id = association.identify_with_tolerance(
            tree,
            *order.get(ordinal).ok_or(SceneError::Limit)?,
            position,
            0.01,
            "Could not safely associate CDXML highlight with its atom",
        )?;
        let slot = atom_slot(&mut base.atoms, slots, id)?;
        base.atoms.get_mut(slot).ok_or(SceneError::Limit)?.highlight = Some(color.into_document()?);
    }
    Ok(())
}
fn mark_patches(
    prepared: &PreparedCdxml,
    association: &PreparedAtoms<'_>,
    base: &mut NativeScene,
    slots: &mut HashMap<u64, usize>,
    objects: &mut Objects,
) -> Result<()> {
    let marks = super::read_marks(&prepared.expanded_xml, association, prepared.source_scale)?;
    for patch in marks.atoms {
        let slot = atom_slot(&mut base.atoms, slots, patch.id)?;
        base.atoms
            .get_mut(slot)
            .ok_or(SceneError::Limit)?
            .marks
            .extend(patch.marks);
    }
    for patch in marks.objects {
        objects.put(patch.source, patch.atoms)?;
    }
    Ok(())
}
fn label_patches(
    prepared: &PreparedCdxml,
    nodes: &[Node<'_, '_>],
    reader: &TextReader<'_, '_>,
    association: &PreparedAtoms<'_>,
    base: &mut NativeScene,
    slots: &mut HashMap<u64, usize>,
    objects: &mut Objects,
) -> Result<()> {
    let endpoints = base
        .bonds
        .iter()
        .map(|b| [b.bond.a, b.bond.b])
        .collect::<Vec<_>>();
    let labels = super::read_labels(
        &prepared.expanded_xml,
        association,
        &endpoints,
        prepared.source_scale,
        |ordinal, attrs| {
            reader.read(
                *nodes.get(ordinal).ok_or(presentation::Error::Limit)?,
                Some(attrs),
                false,
            )
        },
    )?;
    base.atom_labels = labels.atom_labels;
    for patch in labels.atoms {
        let slot = atom_slot(&mut base.atoms, slots, patch.id)?;
        base.atoms.get_mut(slot).ok_or(SceneError::Limit)?.display = Some(patch.display);
    }
    for patch in labels.bonds {
        base.bonds
            .get_mut(patch.index)
            .ok_or(SceneError::Limit)?
            .indicator = Some(patch.indicator);
    }
    for patch in labels.objects {
        objects.put(patch.source, patch.atoms)?;
    }
    Ok(())
}
struct Remap {
    removed: Vec<usize>,
    old_to_new: HashMap<usize, usize>,
    new_to_old: Vec<usize>,
    filtered: String,
}
fn remove_owned_circles(
    tree: &mut Tree,
    prepared: &PreparedCdxml,
    source_by_index: &HashMap<usize, usize>,
) -> Result<Remap> {
    let removed = circles::remove(tree, prepared)?;
    let remaining = tree.descendants(0)?;
    let old_to_new: HashMap<_, _> = remaining
        .iter()
        .enumerate()
        .map(|(new, index)| {
            source_by_index
                .get(index)
                .copied()
                .map(|old| (old, new))
                .ok_or(SceneError::Limit)
        })
        .collect::<Result<_>>()?;
    let new_to_old = remaining
        .iter()
        .map(|index| source_by_index.get(index).copied().ok_or(SceneError::Limit))
        .collect::<Result<Vec<_>>>()?;
    let filtered = tree.serialize()?;
    Ok(Remap {
        removed,
        old_to_new,
        new_to_old,
        filtered,
    })
}
fn graphic_objects(
    filtered_source: &roxmltree::Document<'_>,
    prepared: &PreparedCdxml,
    next_id: u64,
    old_to_new: &HashMap<usize, usize>,
    new_to_old: &[usize],
    base: &mut NativeScene,
    objects: &mut Objects,
) -> Result<()> {
    let claimed: BTreeSet<_> = objects
        .entries
        .iter()
        .filter_map(|p| old_to_new.get(&p.source).copied())
        .collect();
    let graphics = graphics::read(
        filtered_source.root_element(),
        prepared.source_scale,
        next_id,
        &claimed,
    )?;
    for (source, id) in graphics.bindings {
        objects.put(*new_to_old.get(source).ok_or(SceneError::Limit)?, vec![id])?;
    }
    base.graphics = graphics.graphics;
    Ok(())
}
fn extend_fragment_objects(
    nodes: &[Node<'_, '_>],
    order: &[usize],
    tree: &Tree,
    source_by_index: &HashMap<usize, usize>,
    objects: &mut Objects,
) -> Result<()> {
    // Extend only original fragment bindings, in native dict insertion order.
    let fragments = objects
        .entries
        .iter()
        .filter_map(|p| {
            nodes
                .get(p.source)
                .filter(|n| n.has_tag_name("fragment"))
                .map(|_| p.source)
        })
        .collect::<Vec<_>>();
    for ordinal in fragments {
        let index = *order.get(ordinal).ok_or(SceneError::Limit)?;
        let mut ids = objects.get(ordinal).ok_or(SceneError::Limit)?.to_vec();
        for child in &tree.node(index)?.children {
            if let Some(mapped) = source_by_index
                .get(child)
                .and_then(|source| objects.get(*source))
            {
                tree.spend(mapped.len())?;
                ids.extend_from_slice(mapped);
            }
        }
        objects.put(ordinal, ids)?;
    }
    Ok(())
}
fn groups_and_abbreviations(
    prepared: &PreparedCdxml,
    filtered: &str,
    objects: &Objects,
    old_to_new: &HashMap<usize, usize>,
    next_id: u64,
    base: &mut NativeScene,
) -> Result<()> {
    let translated = objects
        .entries
        .iter()
        .filter_map(|p| {
            old_to_new.get(&p.source).map(|&source| ObjectMapEntry {
                source,
                atoms: p.atoms.clone(),
            })
        })
        .collect::<Vec<_>>();
    let group_id = next_id
        .checked_add(u64::try_from(base.graphics.len()).map_err(|_| SceneError::Limit)?)
        .and_then(|id| id.checked_add(base.tables.len() as u64))
        .ok_or(SceneError::Limit)?;
    base.groups = super::read_groups(filtered, &translated, group_id)?;
    base.abbreviations = super::read_abbreviations(
        &prepared.abbreviations,
        filtered,
        &prepared.fragments,
        &prepared.molecule.positions,
        prepared.source_scale,
    )?;
    Ok(())
}
fn restore_abbreviation_presentations(
    prepared: &PreparedCdxml,
    root: Node<'_, '_>,
    reader: &TextReader<'_, '_>,
    base: &mut NativeScene,
) -> Result<()> {
    // Chemistry still uses the original flattened XML and checked atom IDs.
    // Restore independent presentations only after that association succeeds.
    // Equal automatic presentations keep the legacy anchor-style fallback.
    // Explicit foregrounds must retain their override even when colors match.
    let mut latest: HashMap<_, _> = base
        .atoms
        .iter()
        .enumerate()
        .map(|(i, atom)| (atom.id, i))
        .collect();
    for (record, group) in prepared.abbreviations.iter().zip(&mut base.abbreviations) {
        let Some(presentation) = &record.presentation else {
            continue;
        };
        let read = |part: &super::AtomPresentation| -> Result<_> {
            let xml = presentation::parse(part.text.as_deref().unwrap_or("<t><s/></t>"))?;
            let text = xml.root_element();
            if !text.has_tag_name("t") {
                return Err(SceneError::Invalid(
                    "Invalid abbreviation text presentation",
                ));
            }
            let explicit = root.attribute("LabelColor").is_some()
                || part.attributes.contains_key("LabelColor")
                || text.attribute("LabelColor").is_some()
                || text
                    .children()
                    .filter(|n| n.has_tag_name("s"))
                    .any(|n| n.attribute("color").is_some());
            let (style, hydrogen) =
                label_presentation(reader.read(text, Some(&part.attributes), true)?)?;
            Ok((style, hydrogen, explicit))
        };
        let (label_style, label_hydrogen, label_explicit) = read(&presentation.label)?;
        let (anchor_style, anchor_hydrogen, anchor_explicit) = read(&presentation.anchor)?;
        if label_style == anchor_style
            && label_hydrogen == anchor_hydrogen
            && !label_explicit
            && !anchor_explicit
        {
            continue;
        }
        group.label_style = Some(label_style.into_document()?);
        group.label_color_override = label_explicit;
        let slot = atom_slot(&mut base.atoms, &mut latest, group.anchor)?;
        let atom = base.atoms.get_mut(slot).ok_or(SceneError::Limit)?;
        atom.text_style = Some(anchor_style);
        atom.hydrogen_color = anchor_hydrogen;
        atom.color_override = anchor_explicit;
    }
    Ok(())
}
fn scene_result(
    prepared: &PreparedCdxml,
    base: NativeScene,
    objects: Objects,
    removed: Vec<usize>,
    source_by_index: &HashMap<usize, usize>,
) -> Result<CdxmlScene> {
    if prepared.molecule.ids.is_empty()
        && base.annotations.is_empty()
        && base.arrows.is_empty()
        && base.graphics.is_empty()
        && base.tables.is_empty()
    {
        return Err(SceneError::Invalid("No supported drawing objects found"));
    }
    let (generic, generic_labels) = prepared.generic.restore(
        &prepared.expanded_xml,
        &prepared.fragments,
        &objects.entries,
    )?;
    let mut molecule = prepared.molecule.clone();
    // Each fragment contributes distinct collections, even when their local
    // numbers collide. Assign drawing-wide numbers only on this scene copy,
    // keeping every disconnected member of a collection together.
    let numbered: HashSet<_> = molecule
        .state
        .metadata
        .groups
        .iter()
        .filter(|group| group.kind != 0 && group.read_id != 0)
        .map(|group| (group.kind, group.read_id))
        .collect();
    let mut taken = HashSet::new();
    let mut next = HashMap::new();
    for group in &mut molecule.state.metadata.groups {
        if group.kind != 0 && (group.read_id == 0 || !taken.insert((group.kind, group.read_id))) {
            let number = next.entry(group.kind).or_insert(1u32);
            while numbered.contains(&(group.kind, *number)) || !taken.insert((group.kind, *number))
            {
                *number = number.checked_add(1).ok_or(SceneError::Limit)?;
            }
            group.read_id = *number;
        }
    }
    Ok(CdxmlScene {
        notices: Vec::new(),
        generic,
        generic_labels,
        attachments: prepared.attachments.clone(),
        molecule,
        singlets: prepared
            .fragments
            .iter()
            .flat_map(|part| &part.singlets)
            .copied()
            .collect(),
        conformer_3d: prepared.conformer_3d,
        base,
        objects: objects.entries,
        removed_sources: removed
            .into_iter()
            .map(|index| {
                source_by_index
                    .get(&index)
                    .copied()
                    .ok_or(SceneError::Limit)
            })
            .collect::<Result<_>>()?,
        map_origins: Vec::new(),
        purposes: Vec::new(),
    })
}
