//! Collapsed labels are a view of real atoms, never a replacement for chemistry.
use crate::document::{Document, Point};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Abbreviation {
    /// Typography for the contracted label, independent of its internal atoms.
    /// Older drawings fall back to the anchor's style when this is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_style: Option<crate::typography::TextStyle>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub label_color_override: bool,
    /// Paint behind the contracted label, separate from its internal atoms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<crate::palette::Color>,
    /// An imported label highlight's style; absent uses the drawing's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight_style: Option<crate::highlights::HighlightStyle>,
    pub label: String,
    #[serde(default)]
    pub reverse_label: String,
    pub anchor: u64,
    /// Second attachment of a two-sided group. Its outside bonds meet the label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<u64>,
    pub members: Vec<u64>,
    #[serde(default, skip_serializing_if = "LabelAlignment::is_auto")]
    pub alignment: LabelAlignment,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelAlignment {
    #[default]
    Auto,
    Left,
    Center,
    Right,
    Above,
}
impl LabelAlignment {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Left,
        Self::Center,
        Self::Right,
        Self::Above,
    ];
    pub fn is_auto(&self) -> bool {
        *self == Self::Auto
    }
    pub fn cdxml(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
            Self::Above => "Above",
        }
    }
    pub fn from_cdxml(value: &str) -> Result<Self, String> {
        match value {
            "Auto" | "Best" => Ok(Self::Auto),
            "Left" => Ok(Self::Left),
            "Center" => Ok(Self::Center),
            "Right" => Ok(Self::Right),
            "Above" => Ok(Self::Above),
            _ => Err("Unsupported abbreviation label alignment".into()),
        }
    }
}
impl std::fmt::Display for LabelAlignment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "Automatic",
            Self::Left => "Flush left",
            Self::Center => "Centered",
            Self::Right => "Flush right",
            Self::Above => "Stacked above",
        })
    }
}

/// Whether typing this text on an endpoint creates a real chemical group: a
/// catalog label or alias, or one of the separately built common groups.
pub fn is_group_label(text: &str) -> bool {
    crate::common_groups::LABELS.contains(&text)
        || crate::chemistry::abbreviations::lookup(text)
            .ok()
            .flatten()
            .is_some()
}

/// A group label whose bundled definition generic alternatives may use.
/// Alternatives store only the label, so they never depend on a user's
/// own catalog and mean the same chemistry on every computer.
pub fn is_bundled_group_label(text: &str) -> bool {
    crate::common_groups::LABELS.contains(&text)
        || crate::chemistry::abbreviations::lookup_bundled(text)
            .ok()
            .flatten()
            .is_some()
}

/// Every typed spelling that creates a chemical group, catalog order first.
pub fn group_labels() -> Vec<String> {
    groups()
        .flat_map(|group| std::iter::once(group.label).chain(group.aliases))
        .collect()
}

/// Labels of the groups whose full name or search term is this text, ignoring
/// case (`acetyl` names both Ac and COMe). Names are never typed as labels.
pub fn named(text: &str) -> Vec<String> {
    let text = text.trim().to_lowercase();
    // Searched by reference: the editor asks on every redraw.
    let catalog = crate::chemistry::abbreviations::presets().unwrap_or_else(|_| Vec::new().into());
    let presets = catalog.iter().flat_map(|preset| {
        preset
            .names
            .iter()
            .map(|name| (preset.label.as_str(), name.as_str()))
    });
    let built = BUILT_IN.iter().map(|(label, _, name, ..)| (*label, *name));
    let mut labels: Vec<String> = Vec::new();
    for (label, name) in presets.chain(built) {
        if name.to_lowercase() == text && !labels.iter().any(|l| l == label) {
            labels.push(label.to_owned());
        }
    }
    labels
}

/// One insertable chemical group, for menus and the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInfo {
    pub label: String,
    pub reverse_label: String,
    /// Other typed spellings that create the same group.
    pub aliases: Vec<String>,
    /// Full names and search terms, such as "tert-butyldimethylsilyl".
    pub names: Vec<String>,
    pub category: String,
    /// Hill formula of the substituent, without the attachment.
    pub formula: String,
    /// Defined in the user's own catalog file.
    pub user: bool,
}

/// Groups built into ReShiki rather than its catalog: label, reverse label,
/// name, category and formula.
const BUILT_IN: [(&str, &str, &str, &str, &str); 2] = [
    ("N3", "", "azido", "nitrogen", "N3"),
    ("MgBr", "BrMg", "bromomagnesio", "metal", "BrMg"),
];
/// The active group catalog (bundled plus user groups) followed by the
/// separately built groups. Typing any `label` or alias on an endpoint, or
/// passing it to `atom_text::apply`, creates that group.
pub fn groups() -> impl Iterator<Item = GroupInfo> {
    let catalog = crate::chemistry::abbreviations::presets().unwrap_or_else(|_| Vec::new().into());
    let presets = catalog
        .iter()
        .map(|preset| GroupInfo {
            label: preset.label.clone(),
            reverse_label: preset.reverse_label.clone(),
            aliases: preset.aliases.clone(),
            names: preset.names.clone(),
            category: preset.category.clone(),
            formula: preset.formula.clone(),
            user: preset.user,
        })
        .collect::<Vec<_>>();
    let built = BUILT_IN
        .into_iter()
        .map(|(label, reverse, name, category, formula)| GroupInfo {
            label: label.into(),
            reverse_label: reverse.into(),
            aliases: Vec::new(),
            names: vec![name.into()],
            category: category.into(),
            formula: formula.into(),
            user: false,
        });
    presets.into_iter().chain(built)
}

// Build connectivity once for a batch of abbreviations. Only member adjacency
// is visited by each check; unrelated page content is not rescanned per atom.
struct Connectivity {
    atoms: HashSet<u64>,
    adjacent: HashMap<u64, Vec<u64>>,
}
impl Connectivity {
    fn new(doc: &Document) -> Self {
        let mut adjacent = HashMap::<u64, Vec<u64>>::new();
        for (a, b) in crate::attachments::edges(doc) {
            adjacent.entry(a).or_default().push(b);
            adjacent.entry(b).or_default().push(a);
        }
        Self {
            atoms: doc.atoms.iter().map(|a| a.id).collect(),
            adjacent,
        }
    }
}

impl Abbreviation {
    pub fn text_style(&self, doc: &Document) -> crate::typography::TextStyle {
        self.label_style
            .clone()
            .or_else(|| {
                doc.atom(self.anchor)
                    .and_then(|atom| atom.text_style.clone())
            })
            .unwrap_or_else(|| doc.drawing_style.text_style())
    }

    pub fn color_override(&self, doc: &Document) -> bool {
        if self.label_style.is_some() {
            self.label_color_override
        } else {
            doc.atom(self.anchor)
                .is_some_and(|atom| atom.display.color_override)
        }
    }

    pub fn validate(&self, doc: &Document) -> Result<(), String> {
        self.validate_with(&Connectivity::new(doc))
    }

    fn validate_with(&self, connectivity: &Connectivity) -> Result<(), String> {
        if let Some(style) = &self.label_style {
            style.validate()?;
        } else if self.label_color_override {
            return Err("An explicit abbreviation color needs a label style".into());
        }
        for label in [&self.label, &self.reverse_label] {
            if label.chars().count() > 32 || label.chars().any(char::is_control) {
                return Err(
                    "Abbreviation labels must contain at most 32 printable characters".into(),
                );
            }
        }
        if self.label.trim().is_empty() || self.members.is_empty() {
            return Err("An abbreviation needs a label and a connected fragment".into());
        }
        let members: HashSet<_> = self.members.iter().copied().collect();
        if members.len() != self.members.len()
            || !members.contains(&self.anchor)
            || self
                .exit
                .is_some_and(|id| id == self.anchor || !members.contains(&id))
            || members.iter().any(|id| !connectivity.atoms.contains(id))
        {
            return Err("Invalid abbreviation atoms or attachment".into());
        }
        for id in &members {
            if *id != self.anchor
                && Some(*id) != self.exit
                && connectivity
                    .adjacent
                    .get(id)
                    .into_iter()
                    .flatten()
                    .any(|other| !members.contains(other))
            {
                return Err(
                    "Only the abbreviation's attachment atom can connect outside it".into(),
                );
            }
        }
        let mut reached = HashSet::from([self.anchor]);
        let mut pending = vec![self.anchor];
        while let Some(id) = pending.pop() {
            for other in connectivity.adjacent.get(&id).into_iter().flatten() {
                if members.contains(other) && reached.insert(*other) {
                    pending.push(*other);
                }
            }
        }
        if reached.len() != members.len() {
            return Err("Select a connected fragment to abbreviate".into());
        }
        Ok(())
    }

    pub fn faces_left(&self, doc: &Document) -> bool {
        self.faces_left_in(doc, None)
    }

    /// [`Self::faces_left`]; a pass over every label lends its `graph`
    /// instead of scanning every atom and bond.
    pub(crate) fn faces_left_in(
        &self,
        doc: &Document,
        graph: Option<&crate::scene::graph::Graph<'_>>,
    ) -> bool {
        match self.alignment {
            LabelAlignment::Left => return false,
            LabelAlignment::Right => return true,
            _ => {}
        }
        if self.exit.is_some() {
            return false;
        }
        let atom = |id| match graph {
            Some(graph) => graph.atom(id),
            None => doc.atom(id),
        };
        let Some(anchor) = atom(self.anchor) else {
            return false;
        };
        let outside = |b: &crate::document::Bond| {
            let other = if b.a == self.anchor {
                b.b
            } else if b.b == self.anchor {
                b.a
            } else {
                return None;
            };
            (!self.members.contains(&other))
                .then(|| atom(other))
                .flatten()
        };
        match graph {
            Some(graph) => graph.bonds(self.anchor).find_map(|(_, b)| outside(b)),
            None => doc.bonds.iter().find_map(outside),
        }
        .is_some_and(|a| a.position.x > anchor.position.x + 0.1)
    }

    pub fn text<'a>(&'a self, doc: &Document) -> &'a str {
        self.text_in(doc, None)
    }

    pub(crate) fn text_in<'a>(
        &'a self,
        doc: &Document,
        graph: Option<&crate::scene::graph::Graph<'_>>,
    ) -> &'a str {
        if self.faces_left_in(doc, graph) && !self.reverse_label.trim().is_empty() {
            &self.reverse_label
        } else {
            &self.label
        }
    }
}

/// Substituent nicknames inside a label. They never take the bond, even when
/// they spell an element symbol (Ac, Pr, Ts, Ar).
pub const NICKNAMES: &[&str] = &[
    "Ac", "All", "Ar", "Bn", "Boc", "Bu", "But", "Bz", "Bzl", "Cbz", "Cy", "Et", "Fmoc", "iBu",
    "iPr", "Me", "MEM", "Mes", "MOM", "Ms", "nBu", "nPr", "Ns", "Ph", "Piv", "PMB", "Pr", "sBu",
    "SEM", "TBDPS", "TBS", "tBu", "TES", "Tf", "THP", "TIPS", "TMS", "Tol", "Tr", "Ts",
];

/// Guidance for naming a contracted fragment without conflicting with element
/// symbols or bundled labels, including the Bz/Bn convention.
pub const CONTRACT_LABEL_HINT: &str = "Avoid element symbols and bundled labels with another meaning. Bz means benzoyl here; spell it out or use Bn for benzyl.";

/// Canonicalize just the selected fragment, replacing each outside neighbor
/// with an attachment dummy. Display labels never affect this comparison.
fn fragment_smiles(doc: &Document, selection: &[u64]) -> Option<String> {
    use crate::chemistry::{document, smiles};

    let members: HashSet<_> = doc
        .expand_abbreviation_selection(selection)
        .into_iter()
        .filter(|id| doc.atom(*id).is_some())
        .collect();
    if members.is_empty() {
        return None;
    }
    let mut part = Document {
        atoms: doc
            .atoms
            .iter()
            .filter(|atom| members.contains(&atom.id))
            .map(|atom| {
                let mut atom = atom.clone();
                atom.map_num = 0;
                atom
            })
            .collect(),
        ..Default::default()
    };
    for bond in &doc.bonds {
        if !members.contains(&bond.a) && !members.contains(&bond.b) {
            continue;
        }
        for id in [bond.a, bond.b] {
            if part.atom(id).is_none() {
                let dummy = part.add_atom("*", doc.atom(id)?.position);
                part.atom_mut(dummy)?.id = id;
            }
        }
        part.bonds.push(bond.clone());
    }
    let molecule = document::prepare(&part).ok()?;
    let options = smiles::write::Options {
        ignore_maps: true,
        ..Default::default()
    };
    let written = smiles::write::write(&molecule.state, options).ok()?;
    // Catalog SMILES fold ordinary drawn H atoms into their neighbor's count.
    let prepared = smiles::prepare(&written.text).ok()?;
    smiles::write::write(&prepared.state, options)
        .ok()
        .map(|written| written.text)
}

/// Element glyphs a bond can meet, in reading order: nicknames, H, counts,
/// brackets, charge signs and a charge separator space are skipped. None when the text is not a formula.
fn atom_glyphs(text: &str) -> Option<Vec<std::ops::Range<usize>>> {
    let mut atoms = Vec::new();
    let mut i = 0;
    while let Some(rest) = text.get(i..).filter(|rest| !rest.is_empty()) {
        let c = rest.chars().next()?;
        if c.is_ascii_digit() || ('₀'..='₉').contains(&c) || "()[]+-−⁺⁻ ".contains(c) {
            i += c.len_utf8();
            continue;
        }
        let nickname = NICKNAMES
            .iter()
            .filter(|n| rest.starts_with(**n))
            .map(|n| n.len())
            .max()
            .unwrap_or(0);
        let element = [2, 1]
            .into_iter()
            .find(|&n| {
                c.is_ascii_uppercase()
                    && rest
                        .get(..n)
                        .is_some_and(|s| crate::editing::ELEMENTS.contains(&s))
            })
            .unwrap_or(0);
        if element > nickname {
            if rest.get(..element) != Some("H") {
                atoms.push(i..i + element);
            }
            i += element;
        } else if nickname > 0 {
            i += nickname;
        } else {
            return None;
        }
    }
    Some(atoms)
}

/// The attachment atom's glyph, never a following subscript or a nickname
/// (O in MeO, S in AcS). `left` labels read toward a bond on their right, so
/// the last atom attaches. None when the text names no atom (Boc, Ar, M).
pub(crate) fn atom_anchor(text: &str, left: bool) -> Option<std::ops::Range<usize>> {
    let atoms = atom_glyphs(text)?;
    if left { atoms.last() } else { atoms.first() }.cloned()
}

/// The bond belongs to an element glyph, never to a following subscript.
/// Text without an atom keeps its edge-character alignment.
pub(crate) fn anchor_range(text: &str, left: bool) -> std::ops::Range<usize> {
    if let Some(range) = atom_anchor(text, left) {
        return range;
    }
    // A reversed charged label (Me3N+) attaches through its atom, not the sign.
    let character = if left {
        text.char_indices()
            .rev()
            .find(|(_, c)| !matches!(c, '+' | '-' | '−'))
            .or_else(|| text.char_indices().next_back())
    } else {
        text.char_indices().next()
    };
    character.map(|(i, c)| i..i + c.len_utf8()).unwrap_or(0..0)
}

/// A drawing as it is painted and picked: bonds leaving a two-attachment
/// abbreviation end at its label. Without such a bond this is the document
/// itself.
pub enum Drawn<'d> {
    Unchanged(&'d Document),
    Remapped(std::rc::Rc<Document>),
}

impl std::ops::Deref for Drawn<'_> {
    type Target = Document;
    fn deref(&self) -> &Document {
        match self {
            Self::Unchanged(doc) => doc,
            Self::Remapped(doc) => doc,
        }
    }
}

impl AsRef<Document> for Drawn<'_> {
    fn as_ref(&self) -> &Document {
        self
    }
}

thread_local! {
    /// The last remapped drawing, with its document's own bonds. Drawing,
    /// label layout and picking each ask for it, often several times per
    /// pointer move; while the document stays the same they share one copy.
    static DRAWN: std::cell::RefCell<Option<(Vec<crate::document::Bond>, std::rc::Rc<Document>)>> =
        const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
thread_local! {
    static COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// How often this thread copied a drawing for [`Document::abbreviation_render_copy`].
#[cfg(test)]
pub(crate) fn render_copy_count() -> usize {
    COPIES.with(std::cell::Cell::get)
}

/// Whether two documents agree in everything but their bonds. Listing every
/// field keeps a new one from being left out.
fn same_except_bonds(a: &Document, b: &Document) -> bool {
    let Document {
        generic,
        canvas_theme,
        color_theme,
        custom_theme,
        drawing_style,
        page_layout,
        abbreviations,
        atom_labels,
        ring_fills,
        highlight_style,
        depth_appearance,
        version,
        atoms,
        bonds: _,
        annotations,
        molecule_names,
        arrows,
        arrow_labels,
        graphics,
        groups,
        reactions,
        models,
        recent_colors,
        piece_definitions,
        on_other_canvas: _,
        seats,
        property_captions,
        compound_numbers,
        science,
        calc_level,
    } = a;
    *atoms == b.atoms
        && *abbreviations == b.abbreviations
        && *annotations == b.annotations
        && *arrows == b.arrows
        && *graphics == b.graphics
        && *generic == b.generic
        && *canvas_theme == b.canvas_theme
        && *highlight_style == b.highlight_style
        && *color_theme == b.color_theme
        && *custom_theme == b.custom_theme
        && *drawing_style == b.drawing_style
        && *page_layout == b.page_layout
        && *atom_labels == b.atom_labels
        && *ring_fills == b.ring_fills
        && *depth_appearance == b.depth_appearance
        && *version == b.version
        && *molecule_names == b.molecule_names
        && *arrow_labels == b.arrow_labels
        && *groups == b.groups
        && *reactions == b.reactions
        && *models == b.models
        && *recent_colors == b.recent_colors
        && *piece_definitions == b.piece_definitions
        && *seats == b.seats
        && *property_captions == b.property_captions
        && *compound_numbers == b.compound_numbers
        && *science == b.science
        && *calc_level == b.calc_level
}

/// The abbreviations holding each atom, built once for a pass over the whole
/// drawing. [`Document::atom_visible`] and [`Document::bond_visible`] scan
/// every abbreviation, which is fine for one atom or bond but not for all.
pub(crate) struct Membership<'d>(HashMap<u64, Vec<&'d Abbreviation>>);

impl<'d> Membership<'d> {
    pub(crate) fn new(doc: &'d Document) -> Self {
        let mut groups: HashMap<u64, Vec<&Abbreviation>> = HashMap::new();
        for group in &doc.abbreviations {
            for id in &group.members {
                groups.entry(*id).or_default().push(group);
            }
        }
        Self(groups)
    }
    pub(crate) fn of(&self, id: u64) -> &[&'d Abbreviation] {
        self.0.get(&id).map_or(&[], Vec::as_slice)
    }
    /// [`Document::atom_visible`].
    pub(crate) fn atom_visible(&self, id: u64) -> bool {
        !self.of(id).iter().any(|g| g.anchor != id)
    }
    /// [`Document::bond_visible`].
    pub(crate) fn bond_visible(&self, a: u64, b: u64) -> bool {
        let shared = |g: &Abbreviation| self.of(b).iter().any(|h| std::ptr::eq(*h, g));
        !(self
            .of(a)
            .iter()
            .any(|g| shared(g) || g.anchor != a && g.exit != Some(a))
            || self
                .of(b)
                .iter()
                .any(|g| g.anchor != b && g.exit != Some(b)))
    }
}

impl Document {
    pub fn abbreviation(&self, anchor: u64) -> Option<&Abbreviation> {
        self.abbreviations.iter().find(|a| a.anchor == anchor)
    }
    /// Returns the first abbreviation containing the atom as a member.
    pub fn abbreviation_containing(&self, id: u64) -> Option<&Abbreviation> {
        self.abbreviations.iter().find(|a| a.members.contains(&id))
    }
    pub fn atom_visible(&self, id: u64) -> bool {
        !self
            .abbreviations
            .iter()
            .any(|a| a.anchor != id && a.members.contains(&id))
    }
    /// Outside bonds at either attachment remain visible; internal bonds hide.
    pub fn bond_visible(&self, a: u64, b: u64) -> bool {
        !self.abbreviations.iter().any(|g| {
            let (has_a, has_b) = (g.members.contains(&a), g.members.contains(&b));
            has_a && (has_b || g.anchor != a && g.exit != Some(a))
                || has_b && g.anchor != b && g.exit != Some(b)
        })
    }
    /// A visible bond's endpoint at the label, retaining real atom IDs elsewhere.
    pub fn abbreviation_endpoint(&self, id: u64, other: u64) -> u64 {
        self.abbreviations
            .iter()
            .find(|group| group.exit == Some(id) && !group.members.contains(&other))
            .map_or(id, |group| group.anchor)
    }

    /// Shared view for label layout, drawing and picking. Only external bond
    /// endpoints change; member atoms and the chemical graph stay in the document.
    /// Repeated calls on an unchanged document share one copy.
    pub fn abbreviation_render_copy(&self) -> Drawn<'_> {
        let exits: std::collections::HashMap<_, _> = self
            .abbreviations
            .iter()
            .filter_map(|group| group.exit.map(|exit| (exit, group)))
            .collect();
        if exits.is_empty() {
            return Drawn::Unchanged(self);
        }
        let endpoint = |id, other| {
            exits
                .get(&id)
                .filter(|group| !group.members.contains(&other))
                .map_or(id, |group| group.anchor)
        };
        if !self
            .bonds
            .iter()
            .any(|bond| (endpoint(bond.a, bond.b), endpoint(bond.b, bond.a)) != (bond.a, bond.b))
        {
            return Drawn::Unchanged(self);
        }
        DRAWN.with_borrow_mut(|last| {
            if let Some((bonds, drawn)) = last
                && *bonds == self.bonds
                && same_except_bonds(self, drawn)
            {
                return Drawn::Remapped(drawn.clone());
            }
            #[cfg(test)]
            COPIES.with(|count| count.set(count.get() + 1));
            let mut drawn = self.clone();
            for bond in &mut drawn.bonds {
                (bond.a, bond.b) = (endpoint(bond.a, bond.b), endpoint(bond.b, bond.a));
            }
            let drawn = std::rc::Rc::new(drawn);
            *last = Some((self.bonds.clone(), drawn.clone()));
            Drawn::Remapped(drawn)
        })
    }
    /// Any selected member pulls in the whole abbreviation. The result is in
    /// [`Document::all_ids`] order.
    pub fn expand_abbreviation_selection(&self, ids: &[u64]) -> Vec<u64> {
        let selected = self.abbreviation_selection_set(ids);
        self.object_ids()
            .filter(|id| selected.contains(id))
            .collect()
    }

    /// For operations that already visit objects in drawing order.
    pub(crate) fn abbreviation_selection_set(&self, ids: &[u64]) -> HashSet<u64> {
        let mut selected: HashSet<_> = ids.iter().copied().collect();
        for group in &self.abbreviations {
            if group.members.iter().any(|id| selected.contains(id)) {
                selected.extend(&group.members);
            }
        }
        selected
    }
    pub fn validate_abbreviations(&self) -> Result<(), String> {
        if self.version < crate::document::ABBREVIATIONS && !self.abbreviations.is_empty() {
            return Err("Abbreviations require document version 10".into());
        }
        if self.abbreviations.is_empty() {
            return Ok(());
        }
        let connectivity = Connectivity::new(self);
        let mut used = HashSet::new();
        for abbreviation in &self.abbreviations {
            if abbreviation.exit.is_some() && self.version < crate::document::RESIDUE_GROUPS {
                return Err("Two-sided abbreviations require document version 34".into());
            }
            abbreviation.validate_with(&connectivity)?;
            if abbreviation.members.iter().any(|id| !used.insert(*id)) {
                return Err("Abbreviations cannot overlap".into());
            }
        }
        Ok(())
    }

    /// Non-blocking naming advice for a proposed contraction. This never
    /// changes the drawing or the validation rules for existing documents.
    pub fn contract_label_warnings(
        &self,
        ids: &[u64],
        label: &str,
        reverse_label: &str,
    ) -> Vec<String> {
        let mut warnings = Vec::new();
        let labels = [label.trim(), reverse_label.trim()];
        let mut bundled = Vec::new();
        for (index, text) in labels.into_iter().enumerate() {
            if text.is_empty() || index > 0 && text == label.trim() {
                continue;
            }
            if crate::editing::ELEMENTS.contains(&text)
                && !["Ac", "Cm", "Nb", "Np", "Pr", "Ts"].contains(&text)
            {
                warnings.push(format!(
                    "{text} is an element symbol; choose a different abbreviation label."
                ));
            }
            if let Ok(Some((preset, _))) = crate::chemistry::abbreviations::lookup_bundled(text) {
                bundled.push((text, preset));
            }
            if let Some(residue) = crate::chemistry::abbreviations::residue(text)
                && crate::chemistry::abbreviations::residue_matches_selection(self, ids, text)
                    .is_ok_and(|matches| !matches)
            {
                warnings.push(format!(
                    "{text} means the {} residue in the bundled catalog, which differs from the selected fragment.",
                    residue.name
                ));
            }
        }
        if !bundled.is_empty()
            && let Some(fragment) = fragment_smiles(self, ids)
        {
            for (text, preset) in bundled {
                if preset
                    .canonical_smiles()
                    .is_ok_and(|expected| expected != fragment)
                {
                    if text == "Bz" {
                        warnings.push(
                            "Bz means benzoyl here; spell it out or use Bn for benzyl".into(),
                        );
                        continue;
                    }
                    let name = preset
                        .names
                        .first()
                        .map_or(preset.label.as_str(), String::as_str);
                    warnings.push(format!(
                        "{text} means {name} in the bundled catalog, which differs from the selected fragment."
                    ));
                }
            }
        }
        warnings
    }

    pub fn contract(
        &mut self,
        ids: &[u64],
        label: &str,
        reverse_label: &str,
    ) -> Result<(), String> {
        let members: Vec<_> = self
            .expand_abbreviation_selection(ids)
            .into_iter()
            .filter(|id| self.atom(*id).is_some())
            .collect();
        let mut boundary = Vec::new();
        for (a, b) in crate::attachments::edges(self) {
            if members.contains(&a) == members.contains(&b) {
                continue;
            }
            let (inside, outside) = if members.contains(&a) { (a, b) } else { (b, a) };
            let x = self
                .atom(outside)
                .ok_or("Missing attachment atom")?
                .position
                .x;
            if let Some((_, leftmost)) = boundary.iter_mut().find(|(id, _)| *id == inside) {
                *leftmost = f32::min(*leftmost, x);
            } else {
                boundary.push((inside, x));
            }
        }
        if boundary.len() > 2 {
            return Err("A group connects through at most two atoms".into());
        }
        boundary.sort_by(|(_, a), (_, b)| a.total_cmp(b));
        let (anchor, exit) = if let Some((anchor, exit)) =
            crate::chemistry::abbreviations::residue_selection_attachments(
                self,
                &members,
                label.trim(),
            )
            .ok()
            .flatten()
        {
            (anchor, Some(exit))
        } else {
            let anchor = boundary
                .first()
                .map(|(id, _)| *id)
                .or_else(|| members.first().copied())
                .ok_or("Select atoms to abbreviate")?;
            (anchor, boundary.get(1).map(|(id, _)| *id))
        };
        let abbreviation = Abbreviation {
            label_style: None,
            label_color_override: false,
            highlight: None,
            highlight_style: None,
            alignment: Default::default(),
            label: label.trim().into(),
            reverse_label: reverse_label.trim().into(),
            anchor,
            exit,
            members,
        };
        abbreviation.validate(self)?;
        self.abbreviations
            .retain(|a| !a.members.iter().any(|id| abbreviation.members.contains(id)));
        self.abbreviations.push(abbreviation);
        self.require_version(if exit.is_some() {
            crate::document::RESIDUE_GROUPS
        } else {
            crate::document::ABBREVIATION_EDITING
        });
        Ok(())
    }
    pub fn expand_abbreviations(&mut self, ids: &[u64]) -> usize {
        let before = self.abbreviations.len();
        self.abbreviations
            .retain(|a| !a.members.iter().any(|id| ids.contains(id)));
        before - self.abbreviations.len()
    }
    /// Topology/element changes reveal affected groups so labels never conceal
    /// an edit to their original chemical definition. Geometry/styles stay collapsed.
    pub fn reconcile_abbreviations(&mut self, before: &Document) {
        if self.abbreviations.is_empty() {
            return;
        }
        let connectivity = Connectivity::new(self);
        // Index member atoms and their bonds once so each group only looks at
        // its own members instead of rescanning the whole drawing.
        let members: HashSet<u64> = self
            .abbreviations
            .iter()
            .flat_map(|g| g.members.iter().copied())
            .collect();
        let index = |d| index_members(d, &members);
        let (atoms, incident) = index(self);
        let (before_atoms, before_incident) = index(before);
        let bonds = |d: &Document, incident: &HashMap<u64, Vec<usize>>, g: &Abbreviation| {
            let mut indices: Vec<_> = g
                .members
                .iter()
                .flat_map(|id| incident.get(id).into_iter().flatten().copied())
                .collect();
            indices.sort_unstable();
            indices.dedup();
            let mut bonds: Vec<_> = indices
                .into_iter()
                .filter_map(|i| d.bonds.get(i))
                .map(|b| (b.a.min(b.b), b.a.max(b.b), b.order))
                .collect();
            bonds.sort_unstable();
            bonds
        };
        let keep: Vec<_> = self
            .abbreviations
            .iter()
            .filter(|g| {
                if g.validate_with(&connectivity).is_err() {
                    return false;
                }
                if !before
                    .abbreviations
                    .iter()
                    .any(|b| b.anchor == g.anchor && b == *g)
                {
                    return true;
                }
                // Atom maps label atoms for a reaction; they leave the
                // fragment's chemistry, and so the group, unchanged.
                let atoms_unchanged = g.members.iter().all(|id| {
                    atoms
                        .get(id)
                        .zip(before_atoms.get(id))
                        .is_some_and(|(a, b)| {
                            (
                                &a.element,
                                a.charge,
                                a.isotope,
                                a.explicit_h,
                                a.no_implicit,
                                a.radical_electrons,
                                a.attachment,
                                &a.centroid,
                            ) == (
                                &b.element,
                                b.charge,
                                b.isotope,
                                b.explicit_h,
                                b.no_implicit,
                                b.radical_electrons,
                                b.attachment,
                                &b.centroid,
                            )
                        })
                });
                atoms_unchanged && bonds(self, &incident, g) == bonds(before, &before_incident, g)
            })
            .cloned()
            .collect();
        self.abbreviations = keep;
    }
}

/// Member atoms by ID, the first one for a duplicate ID like
/// [`Document::atom`], and the indices of the bonds touching each member.
type MemberIndex<'a> = (
    HashMap<u64, &'a crate::document::Atom>,
    HashMap<u64, Vec<usize>>,
);
fn index_members<'a>(doc: &'a Document, members: &HashSet<u64>) -> MemberIndex<'a> {
    let atoms = doc
        .atoms
        .iter()
        .rev()
        .filter(|a| members.contains(&a.id))
        .map(|a| (a.id, a))
        .collect();
    let mut incident = HashMap::<u64, Vec<usize>>::new();
    for (i, b) in doc.bonds.iter().enumerate() {
        for id in [b.a, b.b] {
            if members.contains(&id) {
                incident.entry(id).or_default().push(i);
            }
        }
    }
    (atoms, incident)
}

pub fn label_hit(doc: &Document, point: Point, radius: f32) -> Option<u64> {
    crate::scene::abbreviation_label_hit(doc, point, radius)
}

/// Like [`label_hit`], retaining lower visible labels when a scope clips the
/// otherwise winning candidate.
pub fn label_hit_where(
    doc: &Document,
    point: Point,
    radius: f32,
    allowed: impl Fn(u64) -> bool,
) -> Option<u64> {
    crate::scene::abbreviation_label_hit_where(doc, point, radius, allowed)
}

pub fn label_hit_in(
    doc: &Document,
    point: Point,
    radius: f32,
    bounds: impl Fn(u64, Point, Point) -> bool,
) -> Option<u64> {
    crate::scene::abbreviation_label_hit_in(doc, point, radius, bounds)
}

#[cfg(test)]
mod tests;
