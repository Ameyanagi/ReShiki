//! Resolve the original scheme records before the editor projects them onto
//! single-arrow reactions. Keep file references distinct from drawing IDs.
use super::*;
use crate::{
    arrows::Preset,
    chemistry::cdxml,
    exchange::{self, cycles},
};
use roxmltree::Node;

#[cfg(test)]
mod tests;

fn id(node: Node<'_, '_>) -> Option<u64> {
    node.attribute("id")?
        .parse::<u32>()
        .ok()
        .filter(|&n| n != 0)
        .map(u64::from)
}

fn page<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    node.ancestors().find(|n| n.has_tag_name("page"))
}

fn arrow(node: Node<'_, '_>) -> bool {
    match node.tag_name().name() {
        "arrow" => true,
        "curve" => ["ArrowheadHead", "ArrowheadTail"].iter().any(|name| {
            matches!(
                node.attribute(*name),
                Some("Full" | "HalfLeft" | "HalfRight")
            )
        }),
        "graphic" => {
            matches!(node.attribute("GraphicType"), Some("Line" | "Arc"))
                && matches!(
                    node.attribute("ArrowType").unwrap_or("NoHead"),
                    "NoHead"
                        | "HalfHead"
                        | "FullHead"
                        | "Resonance"
                        | "Equilibrium"
                        | "Hollow"
                        | "RetroSynthetic"
                        | "NoGo"
                        | "Dipole"
                )
        }
        _ => false,
    }
}

fn caption(node: Node<'_, '_>) -> Option<String> {
    if !node.has_tag_name("t")
        || !node
            .parent_element()
            .is_some_and(|n| matches!(n.tag_name().name(), "page" | "group"))
    {
        return None;
    }
    // Only this caption's runs count. Object tags can contain their own text.
    let mut runs = node.children().filter(|n| n.has_tag_name("s")).peekable();
    if runs.peek().is_none() {
        return Some(
            node.children()
                .filter(Node::is_text)
                .filter_map(|n| n.text())
                .collect(),
        );
    }
    Some(
        runs.flat_map(|run| run.children().take_while(|n| !n.is_element()))
            .filter(Node::is_text)
            .filter_map(|n| n.text())
            .collect(),
    )
}

struct Drawing {
    document: Document,
    objects: HashMap<u64, Vec<u64>>,
    atoms: HashSet<u64>,
    arrows: HashMap<u64, Preset>,
}

fn drawing(xml: &str) -> Result<Drawing, String> {
    // The notice mixes style changes with chemistry losses. Track skipped
    // properties by object on the original tree before this rewrite.
    let (xml, _) = cdxml::approximate(xml);
    let (xml, variables) = cdxml::drawing_variables(&xml).map_err(|e| e.to_string())?;
    // As in Open, keep the drawing on a sanitization error. Each participant
    // must still pass molecular preparation independently before getting SMILES.
    let checked = if variables.is_empty() {
        match cdxml::prepare_chemical_drawing(&xml) {
            Ok(prepared) => Some(prepared),
            Err(e) if matches!(e.cause, cdxml::PreparationCause::Sanitization(_)) => None,
            Err(e) => return Err(e.to_string()),
        }
    } else {
        None
    };
    let unchecked = checked.is_none();
    let prepared = match checked {
        Some(value) => value,
        None => cdxml::prepare_drawing(&xml).map_err(|e| e.to_string())?,
    };
    let scene = cdxml::assemble_cdxml(&prepared).map_err(|e| e.to_string())?;
    let objects = scene.file_objects(&prepared).map_err(|e| e.to_string())?;
    let document = if unchecked {
        let mut doc = scene.into_unchecked_drawing().map_err(|e| e.to_string())?;
        variables
            .restore(&prepared, &mut doc)
            .map_err(|e| e.to_string())?;
        doc
    } else {
        scene.into_document().map_err(|e| e.to_string())?.document
    };
    let atoms = document.atoms.iter().map(|a| a.id).collect();
    let arrows = document
        .arrows
        .iter()
        .filter(|a| a.purpose.is_chemistry())
        .map(|a| (a.id, Preset::from_kind(&a.kind)))
        .collect();
    Ok(Drawing {
        document,
        objects,
        atoms,
        arrows,
    })
}

type Entries<'a, 'i> = HashMap<u64, Option<Node<'a, 'i>>>;

struct Records<'a, 'i> {
    entries: Entries<'a, 'i>,
    drawing: Drawing,
    skipped: HashMap<roxmltree::NodeId, u64>,
    incomplete_groups: HashMap<u64, Resolution>,
    structures: HashMap<u64, Result<String, String>>,
    remaining: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Reactant,
    Product,
    Arrow,
    Plus,
    Condition(Side),
    Atom,
}

fn target<'a, 'i>(
    entries: &Entries<'a, 'i>,
    owner: Node<'a, 'i>,
    mut object: u64,
    field: Field,
) -> Result<Node<'a, 'i>, Resolution> {
    let mut replaced = HashSet::new();
    loop {
        let node = entries
            .get(&object)
            .ok_or(Resolution::Missing)?
            .ok_or(Resolution::Ambiguous)?;
        if field != Field::Arrow || page(node) != Some(owner) {
            return Ok(node);
        }
        if !arrow(node) {
            return Err(Resolution::Unsupported);
        }
        let Some(alias) = node.attribute("SupersededBy") else {
            return Ok(node);
        };
        if !replaced.insert(object) {
            return Err(Resolution::Ambiguous);
        }
        object = alias.parse().map_err(|_| Resolution::Missing)?;
    }
}

impl<'a, 'i> Records<'a, 'i> {
    fn resolve(
        &self,
        owner: Node<'a, 'i>,
        object: u64,
        field: Field,
    ) -> (Source, Option<Node<'a, 'i>>) {
        let mut source = Source {
            page_id: id(owner),
            object_id: Some(object),
            drawing_ids: vec![],
            resolution: Resolution::Resolved,
        };
        let node = match target(&self.entries, owner, object, field) {
            Ok(node) if page(node) != Some(owner) => {
                source.resolution = Resolution::CrossPage;
                source.page_id = page(node).and_then(id);
                return (source, None);
            }
            Ok(node) => node,
            Err(reason) => {
                source.resolution = reason;
                return (source, None);
            }
        };
        let file = id(node).unwrap_or(object);
        source.drawing_ids = self.drawing.objects.get(&file).cloned().unwrap_or_default();
        let tag = node.tag_name().name();
        let supported = match field {
            Field::Arrow => {
                matches!(source.drawing_ids.as_slice(), [id] if self.drawing.arrows.contains_key(id))
            }
            Field::Plus => {
                (tag == "graphic"
                    && node.attribute("GraphicType") == Some("Symbol")
                    && node.attribute("SymbolType") == Some("Plus"))
                    || caption(node).is_some_and(|s| s.trim() == "+")
            }
            Field::Atom => {
                tag == "n"
                    && source
                        .drawing_ids
                        .iter()
                        .any(|id| self.drawing.atoms.contains(id))
            }
            Field::Reactant | Field::Product | Field::Condition(_) => {
                matches!(tag, "fragment" | "group")
                    || (tag == "t"
                        && node
                            .parent_element()
                            .is_some_and(|n| matches!(n.tag_name().name(), "page" | "group")))
            }
        };
        if !supported {
            source.resolution = Resolution::Unsupported;
            return (source, None);
        }
        (source, Some(node))
    }

    fn step(&mut self, node: Node<'a, 'i>) -> Result<Step, String> {
        use Field::*;
        let owner = page(node).ok_or("ChemDraw step outside a page.")?;
        let mut row = Step::new(id(node).ok_or("Missing ChemDraw step ID.")?);
        row.scheme_id = node.parent_element().and_then(id);
        row.page_id = id(owner);
        let aggregate = node.has_attribute("ReactionStepAtomMap");
        let fields = [
            ("ReactionStepReactants", Reactant),
            ("ReactionStepProducts", Product),
            ("ReactionStepArrows", Arrow),
            ("ReactionStepPlusses", Plus),
            ("ReactionStepObjectsAboveArrow", Condition(Side::Above)),
            ("ReactionStepObjectsBelowArrow", Condition(Side::Below)),
            ("ReactionStepAtomMap", Atom),
            ("ReactionStepAtomMapManual", Atom),
            ("ReactionStepAtomMapAuto", Atom),
        ];
        for attr in node.attributes() {
            if attr.name() != "id" && !fields.iter().any(|(key, _)| *key == attr.name()) {
                return Err(format!(
                    "Unsupported ChemDraw step property {}.",
                    attr.name()
                ));
            }
        }
        // A group on one side may contain a caption explicitly listed on the other.
        let explicit: HashSet<u64> = fields
            .iter()
            .filter(|(_, field)| matches!(field, Condition(_)))
            .filter_map(|(key, _)| node.attribute(*key))
            .flat_map(str::split_whitespace)
            .take(self.remaining)
            .filter_map(|value| value.parse().ok())
            .collect();
        for (key, field) in fields {
            let Some(values) = node.attribute(key) else {
                continue;
            };
            if field == Atom && aggregate && key != "ReactionStepAtomMap" {
                continue;
            }
            let offset = row.atom_map.len();
            for reference in values.split_whitespace() {
                self.remaining = self
                    .remaining
                    .checked_sub(1)
                    .ok_or("Too many ChemDraw step references.")?;
                let object = u64::from(
                    reference
                        .parse::<u32>()
                        .map_err(|_| format!("Invalid reference in {key} on step {}.", row.id))?,
                );
                let (name, index) = match field {
                    Reactant => ("reactants", row.reactants.len()),
                    Product => ("products", row.products.len()),
                    Atom => ("atom_map", row.atom_map.len()),
                    Arrow => ("arrows", row.arrows.len()),
                    Plus => ("plusses", row.plusses.len()),
                    Condition(_) => ("conditions", row.conditions.len()),
                };
                let path = format!("{name}[{index}]");
                let (mut source, target) = self.resolve(owner, object, field);
                if target.is_none() {
                    let issue = match source.resolution {
                        Resolution::Missing => "is missing",
                        Resolution::Ambiguous => "is ambiguous",
                        Resolution::CrossPage => "belongs to another page",
                        _ => "has an unsupported object type or mapping",
                    };
                    row.problem(&path, format!("ChemDraw reference {object} {issue}."));
                } else if let Some(&count) = target.and_then(|n| self.skipped.get(&n.id())) {
                    let noun = if count == 1 { "setting" } else { "settings" };
                    row.problem(
                        &path,
                        format!("Skipped {count} unknown atom or bond {noun} in ChemDraw object {object}."),
                    );
                }
                match field {
                    Arrow => {
                        if let Some(reason) = source
                            .drawing_ids
                            .first()
                            .and_then(|id| self.drawing.arrows.get(id))
                            .and_then(|preset| preset.reaction_role_refusal())
                        {
                            row.problem(&path, reason);
                        }
                        row.arrows.push(source);
                        continue;
                    }
                    Plus => {
                        row.plusses.push(source);
                        continue;
                    }
                    Atom => {
                        row.atom_map.push(source);
                        continue;
                    }
                    _ => {}
                }
                let text = target.and_then(caption);
                let mut structure = None;
                let mut captions = vec![];
                if let Some(n) = target
                    && text.is_none()
                {
                    source
                        .drawing_ids
                        .retain(|id| self.drawing.atoms.contains(id));
                    if n.has_tag_name("group")
                        && let Condition(side) = field
                    {
                        let mut explicit_caption = false;
                        for member in n.descendants().filter(|n| n.has_tag_name("t")) {
                            let Some(label) = caption(member) else {
                                continue;
                            };
                            let member_id = id(member);
                            if member_id.is_some_and(|file| explicit.contains(&file)) {
                                explicit_caption = true;
                                continue;
                            }
                            self.remaining = self
                                .remaining
                                .checked_sub(1)
                                .ok_or("Too many ChemDraw condition captions.")?;
                            let drawing_ids = member_id
                                .and_then(|key| self.drawing.objects.get(&key))
                                .cloned()
                                .unwrap_or_default();
                            captions.push(super::Condition {
                                source: Source {
                                    page_id: row.page_id,
                                    object_id: Some(object),
                                    resolution: Resolution::Resolved,
                                    drawing_ids,
                                },
                                member_id,
                                side,
                                text: Some(label),
                                smiles: None,
                            });
                        }
                        if source.drawing_ids.is_empty()
                            && !self.incomplete_groups.contains_key(&object)
                            && (explicit_caption || !captions.is_empty())
                        {
                            row.conditions.extend(captions);
                            continue;
                        }
                    }
                    if let Some(&issue) = self.incomplete_groups.get(&object) {
                        source.resolution = issue;
                        source.drawing_ids.clear();
                        row.problem(
                            &path,
                            format!(
                                "ChemDraw group {object} has an unmapped or ambiguous fragment."
                            ),
                        );
                    } else if source.drawing_ids.is_empty() {
                        source.resolution = Resolution::Unsupported;
                        row.problem(
                            &path,
                            format!("ChemDraw object {object} has no mapped molecule."),
                        );
                    } else {
                        let result = self
                            .structures
                            .entry(object)
                            .or_insert_with(|| smiles(&self.drawing.document, &source.drawing_ids));
                        match result {
                            Ok(value) => structure = Some(value.clone()),
                            Err(reason) => row.problem(format!("{path}.smiles"), reason.clone()),
                        }
                    }
                }
                if let Condition(side) = field {
                    row.conditions.push(super::Condition {
                        source,
                        member_id: None,
                        side,
                        text,
                        smiles: structure,
                    });
                    row.conditions.extend(captions);
                } else {
                    if text.is_some() {
                        row.problem(
                            format!("{path}.smiles"),
                            format!("Caption {object} is a text-only participant."),
                        );
                    }
                    let term = Participant {
                        source,
                        smiles: structure,
                        text,
                        coefficient: Coefficient::Unknown,
                    };
                    if field == Reactant {
                        row.reactants.push(term);
                    } else {
                        row.products.push(term);
                    }
                }
            }
            if field == Atom && !(row.atom_map.len() - offset).is_multiple_of(2) {
                row.problem("atom_map", format!("{key} has an unpaired reference."));
            }
        }
        if row.arrows.is_empty() {
            row.problem("arrows", "No arrow was recorded.");
        }
        Ok(row)
    }
}

/// Extract recorded ChemDraw steps, keeping original IDs and explicit role lists.
/// No layout-based matching is performed.
pub fn read_chem_draw(bytes: &[u8], format: Format) -> Result<Notebook, String> {
    if bytes.len() > exchange::LIMIT {
        return Err("ChemDraw file exceeds the size limit.".into());
    }
    let xml = match format {
        Format::Cdx => exchange::from_cdx_tolerant(&cycles::take_cdx(bytes).0)?,
        Format::Cdxml => cycles::take_cdxml(std::str::from_utf8(bytes).map_err(|e| e.to_string())?)
            .0
            .into_owned(),
        Format::Rsk => return Err("Expected a CDX or CDXML file.".into()),
    };
    let xml = cdxml::symbol_text_to_unicode(&xml);
    let tree = cdxml::presentation::parse(&xml).map_err(|e| e.to_string())?;
    if !tree.root_element().has_tag_name("CDXML")
        || !tree.descendants().any(|n| n.has_tag_name("page"))
    {
        return Err("Expected a ChemDraw document with a page.".into());
    }
    let mut entries = HashMap::new();
    let mut skipped = HashMap::new();
    let mut metadata = vec![];
    for node in tree.descendants().filter(Node::is_element) {
        if node.has_tag_name("font") {
            continue;
        }
        if node
            .attribute("id")
            .is_some_and(|s| s.parse::<u32>().is_err())
        {
            return Err("Invalid ChemDraw object ID.".into());
        }
        if let Some(key) = id(node) {
            entries
                .entry(key)
                .and_modify(|n| *n = None)
                .or_insert(Some(node));
        }
        if let Some(count) = node.attribute(exchange::SKIPPED)
            && matches!(node.tag_name().name(), "n" | "b" | "fragment")
        {
            let count = u64::from(count.parse::<u32>().unwrap_or(1));
            for owner in node
                .ancestors()
                .filter(|n| matches!(n.tag_name().name(), "n" | "fragment" | "group"))
            {
                *skipped.entry(owner.id()).or_default() += count;
            }
        }
        if matches!(node.tag_name().name(), "scheme" | "step") {
            metadata.push(node);
        }
    }
    for &node in &metadata {
        let parent = node.parent_element().map(|n| n.tag_name().name());
        let valid = if node.has_tag_name("scheme") {
            matches!(parent, Some("page" | "group"))
                && node
                    .children()
                    .filter(Node::is_element)
                    .all(|n| n.has_tag_name("step"))
        } else {
            parent == Some("scheme") && !node.children().any(|n| n.is_element())
        };
        if !valid || !id(node).is_some_and(|key| entries.get(&key) == Some(&Some(node))) {
            return Err("Malformed ChemDraw scheme or step, or non-unique record ID.".into());
        }
    }
    // The bond reader indexes fragments by ID. Give unidentifiable fragments
    // distinct IDs only in the drawing copy, so they cannot borrow another
    // fragment's bonds. The original tree still determines every resolution.
    let mut edits = Vec::new();
    let mut available = (1..=u64::from(u32::MAX)).filter(|key| !entries.contains_key(key));
    for fragment in tree.descendants().filter(|n| {
        n.has_tag_name("fragment")
            && n.parent_element()
                .is_some_and(|p| matches!(p.tag_name().name(), "page" | "group"))
    }) {
        if id(fragment).is_some_and(|key| entries.get(&key) == Some(&Some(fragment))) {
            continue;
        }
        let key = available
            .next()
            .ok_or("No available ChemDraw fragment ID.")?;
        let range = if let Some(attr) = fragment.attribute_node("id") {
            attr.range()
        } else {
            let start = fragment.range().start + "<fragment".len();
            start..start
        };
        edits.push((range, format!(r#" id="{key}""#)));
    }
    // Open is intentionally strict. On a broken scheme keep the valid arrow
    // references in the drawing copy: a listed headless arrow would otherwise
    // be read as a graphic line. Resolve all roles from the original tree.
    if cdxml::schemes::validate(&xml).is_err() {
        for scheme in metadata.iter().filter(|n| n.has_tag_name("scheme")) {
            let owner = page(*scheme).ok_or("ChemDraw scheme outside a page.")?;
            let scheme_id = id(*scheme).ok_or("Missing ChemDraw scheme ID.")?;
            let mut projected = format!(r#"<scheme id="{scheme_id}">"#);
            for step in scheme.children().filter(|n| n.has_tag_name("step")) {
                let step_id = id(step).ok_or("Missing ChemDraw step ID.")?;
                let arrows = step
                    .attribute("ReactionStepArrows")
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|value| value.parse().ok())
                    .filter_map(|object| target(&entries, owner, object, Field::Arrow).ok())
                    .filter(|n| page(*n) == Some(owner) && n.has_tag_name("arrow"))
                    .filter_map(|n| n.attribute("id"))
                    .collect::<Vec<_>>()
                    .join(" ");
                projected.push_str(&format!(
                    r#"<step id="{step_id}" ReactionStepArrows="{arrows}"/>"#
                ));
            }
            projected.push_str("</scheme>");
            edits.push((scheme.range(), projected));
        }
    }
    let drawing = if edits.is_empty() {
        drawing(&xml)?
    } else {
        edits.sort_unstable_by_key(|(range, _)| range.start);
        let mut projected = String::with_capacity(xml.len());
        let mut end = 0;
        for (range, replacement) in edits {
            projected.push_str(
                xml.get(end..range.start)
                    .ok_or("Invalid ChemDraw object range.")?,
            );
            projected.push_str(&replacement);
            end = range.end;
        }
        projected.push_str(xml.get(end..).ok_or("Invalid ChemDraw object range.")?);
        drawing(&projected)?
    };
    // Scene bindings are keyed by fragment ID. A missing or repeated ID
    // can leave a group mapped to just one of its molecules.
    let mut incomplete_groups = HashMap::new();
    for fragment in tree.descendants().filter(|n| {
        n.has_tag_name("fragment") && n.parent_element().is_some_and(|p| p.has_tag_name("group"))
    }) {
        let issue = match id(fragment) {
            None => Resolution::Missing,
            Some(file) if entries.get(&file) == Some(&None) => Resolution::Ambiguous,
            Some(file)
                if drawing
                    .objects
                    .get(&file)
                    .is_some_and(|ids| ids.iter().any(|id| drawing.atoms.contains(id))) =>
            {
                continue;
            }
            Some(_) => Resolution::Unsupported,
        };
        for group in fragment
            .ancestors()
            .filter(|n| n.has_tag_name("group"))
            .filter_map(id)
        {
            incomplete_groups.insert(group, issue);
        }
    }
    let mut records = Records {
        entries,
        drawing,
        skipped,
        incomplete_groups,
        structures: HashMap::new(),
        remaining: 100_000,
    };
    let mut steps = vec![];
    for node in metadata.into_iter().filter(|n| n.has_tag_name("step")) {
        steps.push(records.step(node)?);
    }
    let mut candidates: std::collections::BTreeSet<_> = records
        .drawing
        .arrows
        .iter()
        .filter(|(_, preset)| preset.reaction_role_refusal().is_none())
        .map(|(&id, _)| id)
        .collect();
    for source in steps.iter().flat_map(|step| &step.arrows) {
        for id in &source.drawing_ids {
            candidates.remove(id);
        }
    }
    let mut unassigned = vec![];
    for node in tree.descendants().filter(|n| arrow(*n)) {
        let Some(object) = id(node) else { continue };
        let Some(ids) = records.drawing.objects.get(&object) else {
            continue;
        };
        let drawing_ids: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| candidates.remove(id))
            .collect();
        if !node.has_attribute("SupersededBy") && !drawing_ids.is_empty() {
            unassigned.push(Source {
                page_id: page(node).and_then(id),
                object_id: Some(object),
                drawing_ids,
                resolution: if matches!(records.entries.get(&object), Some(None)) {
                    Resolution::Ambiguous
                } else {
                    Resolution::Resolved
                },
            });
        }
    }
    // A candidate with no file ID can still be highlighted by its drawing ID.
    if !candidates.is_empty() {
        let mut pages = tree.descendants().filter(|n| n.has_tag_name("page"));
        let page_id = pages.next().and_then(id).filter(|_| pages.next().is_none());
        unassigned.extend(candidates.into_iter().map(|drawing_id| Source {
            page_id,
            object_id: None,
            drawing_ids: vec![drawing_id],
            resolution: Resolution::Resolved,
        }));
    }
    Ok(finish(format, steps, unassigned))
}
