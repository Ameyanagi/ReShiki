//! Explicit reaction membership, independent of where a scheme is drawn.
use crate::document::{Arrow, Document, Point};
use serde::{Deserialize, Serialize};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
};
#[cfg(test)]
mod copy_tests;
mod hints;
pub mod review;
#[cfg(test)]
mod tests;
mod transition_state;
pub mod ts_plan;
pub use hints::{ArrowSemanticsHint, ArrowSemanticsHintKind, arrow_semantics_hints};
pub use transition_state::{DrawnTransitionState, ResolvedStep, transition_state_charge};

/// Shared orientation-independent end-side geometry for reaction inference and hints.
struct EndSides {
    dx: f64,
    dy: f64,
    mx: f64,
    my: f64,
    tolerance: f64,
}
impl EndSides {
    fn new(arrow: &Arrow) -> Result<Self, &'static str> {
        let (dx, dy) = (
            f64::from(arrow.end.x) - f64::from(arrow.start.x),
            f64::from(arrow.end.y) - f64::from(arrow.start.y),
        );
        let length_squared = dx * dx + dy * dy;
        if length_squared == 0. {
            return Err("The reaction arrow needs distinct start and end points.");
        }
        Ok(Self {
            dx,
            dy,
            mx: (f64::from(arrow.start.x) + f64::from(arrow.end.x)) * 0.5,
            my: (f64::from(arrow.start.y) + f64::from(arrow.end.y)) * 0.5,
            // Scale-relative tolerance for ties, independent of orientation and zoom.
            tolerance: length_squared * 1e-6,
        })
    }
    fn role(&self, positions: impl Iterator<Item = Point>) -> Result<Role, &'static str> {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for point in positions {
            let side =
                (f64::from(point.x) - self.mx) * self.dx + (f64::from(point.y) - self.my) * self.dy;
            lo = lo.min(side);
            hi = hi.max(side);
        }
        if !lo.is_finite() {
            Err("A molecule has no visible position; assign reaction roles explicitly.")
        } else if hi < -self.tolerance {
            Ok(Role::Reactant)
        } else if lo > self.tolerance {
            Ok(Role::Product)
        } else {
            Err("A molecule overlaps the arrow midpoint; assign reaction roles explicitly.")
        }
    }

    fn bounds(&self, points: impl Iterator<Item = Point>) -> (f64, f64, f64, f64) {
        let (mut lo, mut hi, mut below, mut above) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for point in points {
            let (along, across) = self.project(point);
            (lo, hi) = (lo.min(along), hi.max(along));
            (below, above) = (below.min(across), above.max(across));
        }
        (lo, hi, below, above)
    }

    /// Coordinates along and across the shaft in arrow lengths from its midpoint.
    fn project(&self, point: Point) -> (f64, f64) {
        let length_squared = self.dx * self.dx + self.dy * self.dy;
        let (x, y) = (f64::from(point.x) - self.mx, f64::from(point.y) - self.my);
        (
            (x * self.dx + y * self.dy) / length_squared,
            (y * self.dx - x * self.dy) / length_squared,
        )
    }
}

/// Resonance, retrosynthesis and no-reaction arrows separate structures
/// even though they cannot take reaction roles. Electron flow and dipoles
/// mark individual structures and leave the row intact.
fn row_arrows(doc: &Document) -> impl Iterator<Item = &Arrow> {
    use crate::arrows::Preset;
    doc.arrows.iter().filter(|arrow| {
        arrow.purpose.is_chemistry()
            && !matches!(
                Preset::from_kind(&arrow.kind),
                Preset::Curved | Preset::Fishhook | Preset::Dipole
            )
    })
}

/// Horizontal offsets that keep a detached fragment on its source's side
/// of the chemistry arrows in the same row. Use the same shaft projection
/// as reaction inference, including for reversed and sloping arrows.
pub fn same_side_shifts(
    doc: &Document,
    source: (Point, Point),
    fragment: (Point, Point),
) -> (f32, f32) {
    let corners = |(a, b): (Point, Point)| [a, Point::new(a.x, b.y), b, Point::new(b.x, a.y)];
    let (mut min, mut max) = (f64::NEG_INFINITY, f64::INFINITY);
    for arrow in row_arrows(doc) {
        let Ok(mut axis) = EndSides::new(arrow) else {
            continue;
        };
        if axis.dx == 0. {
            continue;
        }
        // A horizontal search only needs left and right, independent of
        // whether the source is a reactant or product.
        if axis.dx < 0. {
            axis.dx = -axis.dx;
            axis.dy = -axis.dy;
        }
        let (lo, hi, below, above) = axis.bounds(corners(source).into_iter());
        if below > 0.5 || above < -0.5 {
            continue;
        }
        let (left, right, _, _) = axis.bounds(corners(fragment).into_iter());
        // Moving by dx shifts the along-shaft coordinate by dx / scale.
        let length_sq = axis.dx * axis.dx + axis.dy * axis.dy;
        let scale = length_sq / axis.dx;
        let tolerance = axis.tolerance / length_sq;
        if hi < -tolerance {
            max = max.min((-tolerance - right) * scale);
        } else if lo > tolerance {
            min = min.max((tolerance - left) * scale);
        }
    }
    (min as f32, max as f32)
}

/// The molecules in an arrow's scheme row, by index into `parts`: the band
/// half an arrow length either side of the arrow. The next arrow in the row
/// ends this arrow's sides (A → B → C).
struct Row {
    /// Molecules before and after the arrow midpoint.
    ends: [Vec<usize>; 2],
    /// Molecules above or below the shaft at its midpoint.
    agents: Vec<usize>,
    /// A molecule crosses the shaft at its midpoint.
    ambiguous: bool,
}
impl Row {
    fn new(
        arrow: &Arrow,
        arrows: &[&Arrow],
        parts: &[Vec<u64>],
        positions: &HashMap<u64, Point>,
        resting: &HashSet<&[u64]>,
    ) -> Option<Self> {
        let sides = EndSides::new(arrow).ok()?;
        let tolerance = sides.tolerance / (sides.dx * sides.dx + sides.dy * sides.dy);
        let (mut first, mut last) = (f64::NEG_INFINITY, f64::INFINITY);
        let (mut previous, mut next) = (None, None);
        for other in arrows.iter().filter(|other| other.id != arrow.id) {
            let (along, across) = sides.project(Point::new(
                (other.start.x + other.end.x) * 0.5,
                (other.start.y + other.end.y) * 0.5,
            ));
            if across.abs() <= 0.5 {
                // Arrows at the same midpoint do not delimit each other's
                // row. Both remain candidates for an ambiguous transition.
                if along < -tolerance && along > first {
                    first = along;
                    previous = EndSides::new(other).ok();
                } else if along > tolerance && along < last {
                    last = along;
                    next = EndSides::new(other).ok();
                }
            }
        }
        let mut row = Self {
            ends: [Vec::new(), Vec::new()],
            agents: Vec::new(),
            ambiguous: false,
        };
        let bounds = |axis: &EndSides, members: &[u64]| {
            axis.bounds(members.iter().filter_map(|id| positions.get(id).copied()))
        };
        for (index, members) in parts.iter().enumerate() {
            let (lo, hi, below, above) = bounds(&sides, members);
            if below > 0.5 || above < -0.5 || hi < first || lo > last {
                continue;
            }
            // A reagent above the previous or next shaft belongs to that
            // arrow. An intermediate between the shafts still belongs to both.
            let reagent = |axis: &EndSides| {
                let (lo, hi, below, above) = bounds(axis, members);
                lo <= tolerance
                    && hi >= -tolerance
                    && below <= 0.5
                    && above >= -0.5
                    && (below > tolerance || above < -tolerance)
            };
            if (hi < -tolerance && previous.as_ref().is_some_and(reagent))
                || (lo > tolerance && next.as_ref().is_some_and(reagent))
            {
                continue;
            }
            // A labelled minimum beside the scheme is a reference structure.
            // A labelled molecule in the reaction row keeps its inferred role.
            if resting.contains(members.as_slice()) && (below > 0.15 || above < -0.15) {
                row.agents.push(index);
                continue;
            }
            if hi < -tolerance {
                row.ends[0].push(index);
            } else if lo > tolerance {
                row.ends[1].push(index);
            } else if below > tolerance || above < -tolerance {
                row.agents.push(index);
            } else {
                row.ambiguous = true;
            }
        }
        Some(row)
    }
}

/// Use explicit roles or the Chemistry molecules in this arrow's row. The
/// two arrows around a drawn transition state select one net reaction.
/// Use [`Previews::raw`] to read either half as drawn.
pub fn preview(doc: &Document, arrow: u64) -> Result<Reaction, &'static str> {
    Previews::new(doc).preview(arrow)
}

/// Keep a marked molecule beside the scheme out of its calculation endpoints.
pub fn calculation_preview(doc: &Document, arrow: u64) -> Result<Reaction, &'static str> {
    Previews::for_calculation(doc).preview(arrow)
}

/// Reuse the drawing's geometry when perceiving several steps.
pub struct Previews<'a> {
    doc: &'a Document,
    calculation: bool,
    geometry: OnceCell<PreviewGeometry<'a>>,
    transitions: OnceCell<HashMap<u64, Result<ResolvedStep, &'static str>>>,
}

struct PreviewGeometry<'a> {
    parts: Vec<Vec<u64>>,
    positions: HashMap<u64, Point>,
    arrows: Vec<&'a Arrow>,
}

impl<'a> Previews<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Self {
            doc,
            calculation: false,
            geometry: OnceCell::new(),
            transitions: OnceCell::new(),
        }
    }

    fn for_calculation(doc: &'a Document) -> Self {
        Self {
            calculation: true,
            ..Self::new(doc)
        }
    }

    pub fn preview(&self, arrow: u64) -> Result<Reaction, &'static str> {
        self.resolve(arrow).map(|step| step.reaction)
    }

    /// One drawn arrow, before joining the two halves of a transition state.
    pub fn raw(&self, arrow: u64) -> Result<Reaction, &'static str> {
        let doc = self.doc;
        let Some(target) = doc.arrows.iter().find(|a| a.id == arrow) else {
            return Err("Select a reaction arrow first.");
        };
        if !target.purpose.is_chemistry() {
            return Err("This arrow is not Chemistry, so it has no reaction.");
        }
        // Retrosynthesis, resonance and mechanism arrows take no reaction roles.
        if crate::arrows::Preset::from_kind(&target.kind)
            .reaction_role_refusal()
            .is_some()
        {
            return Err("This kind of arrow has no reaction roles.");
        }
        let labels = crate::arrow_labels::of(doc, arrow).map(|label| label.annotation);
        if let Some(reaction) = doc.reactions.iter().find(|r| r.arrow == arrow) {
            let mut reaction = reaction.clone();
            // A color legend is not a condition.
            let legend = reaction.colors.as_ref().and_then(|c| c.legend);
            reaction.annotations.retain(|id| Some(*id) != legend);
            for label in labels {
                if !reaction.annotations.contains(&label) {
                    reaction.annotations.push(label);
                }
            }
            return Ok(reaction);
        }
        let (geometry, row) = self
            .row(target, self.calculation)
            .ok_or("The reaction arrow needs distinct start and end points.")?;
        if row.ambiguous {
            return Err("A molecule crosses the arrow; assign roles instead.");
        }
        let mut reaction = Reaction::new(target.id);
        let [before, after] = &row.ends;
        for (role, ends) in [
            (Role::Reactant, before),
            (Role::Product, after),
            (Role::Agent, &row.agents),
        ] {
            for index in ends {
                if let Some(atoms) = geometry.parts.get(*index) {
                    reaction.participants_mut(role).push(Participant {
                        atoms: atoms.clone(),
                        coefficient: 1,
                    });
                }
            }
        }
        if !reaction.ready() {
            return Err("No starting material or product sits beside this arrow.");
        }
        reaction.annotations = labels.collect();
        Ok(reaction)
    }

    fn geometry(&self) -> &PreviewGeometry<'a> {
        let doc = self.doc;
        self.geometry.get_or_init(|| {
            // A catalytic cycle's parts belong to its own steps.
            let cycled = crate::cycles::part_ids(doc);
            let ids: Vec<_> = doc
                .atoms
                .iter()
                .filter(|a| a.purpose.is_chemistry() && !cycled.contains(&a.id))
                .map(|a| a.id)
                .collect();
            PreviewGeometry {
                parts: molecules(doc, &ids),
                positions: doc
                    .atoms
                    .iter()
                    .filter(|a| doc.atom_visible(a.id))
                    .map(|a| (a.id, a.position))
                    .collect(),
                arrows: row_arrows(doc).collect(),
            }
        })
    }

    fn row(&self, target: &Arrow, calculation: bool) -> Option<(&PreviewGeometry<'a>, Row)> {
        let geometry = self.geometry();
        let resting = if calculation {
            resting_states_in(self.doc, &geometry.parts)
        } else {
            HashSet::new()
        };
        let row = Row::new(
            target,
            &geometry.arrows,
            &geometry.parts,
            &geometry.positions,
            &resting,
        )?;
        Some((geometry, row))
    }
}

/// Older reaction drawings recorded both molecule captions and conditions in
/// the same annotation list. A caption sits just below its own species,
/// outside the arrow's condition slots.
pub fn legacy_species_caption(
    doc: &Document,
    reaction: &Reaction,
    atoms: &[u64],
) -> Option<String> {
    if reaction.annotations.is_empty() {
        return None;
    }
    let arrow = doc.arrows.iter().find(|arrow| arrow.id == reaction.arrow)?;
    let area = SpeciesCaptionArea::of(doc, atoms)?;
    let bond = doc.drawing_style.bond_length_world;
    doc.annotations
        .iter()
        .filter_map(|text| {
            if !reaction.annotations.contains(&text.id)
                || crate::molecule_names::is_caption(doc, text.id)
                || doc
                    .arrow_labels
                    .iter()
                    .any(|link| link.annotation == text.id)
                || crate::arrow_labels::slot(doc, arrow, text).is_some()
            {
                return None;
            }
            let (horizontal, gap) = area.distance(text, bond)?;
            let label = text
                .text
                .lines()
                .map(species_caption_line)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!label.is_empty()).then_some((horizontal, gap, label))
        })
        .min_by(|(left_x, left_y, _), (right_x, right_y, _)| {
            left_x
                .total_cmp(right_x)
                .then_with(|| left_y.total_cmp(right_y))
        })
        .map(|(_, _, label)| label)
}

struct SpeciesCaptionArea {
    left: f32,
    right: f32,
    bottom: f32,
}

impl SpeciesCaptionArea {
    fn of(doc: &Document, atoms: &[u64]) -> Option<Self> {
        let mut points = atoms
            .iter()
            .filter_map(|&id| doc.atom(id).map(|atom| atom.position));
        let first = points.next()?;
        let (left, right, bottom) = points.fold(
            (first.x, first.x, first.y),
            |(left, right, bottom), point| {
                (left.min(point.x), right.max(point.x), bottom.max(point.y))
            },
        );
        Some(Self {
            left,
            right,
            bottom,
        })
    }

    /// A caption sits just below the species, centred on it or overlapping
    /// its width, as a wide name set off to one side does.
    fn distance(&self, text: &crate::document::Annotation, bond: f32) -> Option<(f32, f32)> {
        let gap = text.position.y - self.bottom;
        if !(0.0..=2. * bond).contains(&gap) {
            return None;
        }
        let (top_left, bottom_right) = text.bounds();
        let overlaps = top_left.x <= self.right && bottom_right.x >= self.left;
        let horizontal = (text.centre().x - (self.left + self.right) / 2.).abs();
        (horizontal <= bond || overlaps).then_some((horizontal, gap))
    }
}

fn species_caption_line(line: &str) -> String {
    let mut without_notes = String::new();
    let mut kept_from = 0;
    let mut depth = 0;
    let mut group_start = 0;
    for (position, parenthesis) in line.match_indices(['(', ')']) {
        if parenthesis == "(" {
            if depth == 0 {
                group_start = position;
            }
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
            if depth == 0
                && line[group_start + 1..position]
                    .split([',', ';'])
                    .all(reaction_note)
            {
                without_notes.push_str(&line[kept_from..group_start]);
                kept_from = position + 1;
            }
        }
    }
    without_notes.push_str(&line[kept_from..]);

    let mut name = String::new();
    let mut separator = None;
    for part in without_notes.split_inclusive([',', ';']) {
        let label = part.trim_end_matches([',', ';']).trim();
        if label.is_empty() || label == "+" || reaction_note(label) {
            continue;
        }
        let label = label
            .split_once(':')
            .filter(|(_, note)| reaction_note(note))
            .map_or(label, |(name, _)| name.trim_end());
        if let Some(separator) = separator {
            name.push(separator);
            if part.starts_with(char::is_whitespace) {
                name.push(' ');
            }
        }
        name.push_str(label);
        separator = part.chars().last().filter(|&c| matches!(c, ',' | ';'));
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn reaction_note(label: &str) -> bool {
    let lower = label
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase()
        .replace('−', "-");
    let part = lower.as_str();
    if matches!(
        part,
        "yield"
            | "quant"
            | "quantitative"
            | "trace"
            | "rt"
            | "r.t"
            | "room temperature"
            | "room temp"
            | "reflux"
            | "heat"
            | "overnight"
            | "dr"
            | "d.r"
            | "er"
            | "e.r"
    ) || [
        "yield:", "yield ", "dr:", "dr ", "d.r.:", "d.r. ", "er:", "er ", "e.r.:", "e.r. ",
    ]
    .iter()
    .any(|prefix| part.starts_with(prefix))
    {
        return true;
    }
    if let Some(ratio) = part
        .strip_suffix(" er")
        .or_else(|| part.strip_suffix(" e.r"))
        && let Some((left, right)) = ratio.split_once(':')
        && left.trim().parse::<f64>().is_ok()
        && right.trim().parse::<f64>().is_ok()
    {
        return true;
    }
    let part = part
        .trim_start_matches(['<', '>', '≥', '≤', '~'])
        .trim_start();
    let part = part.strip_suffix(" yield").unwrap_or(part);
    let Some(unit_start) =
        part.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-')))
    else {
        return false;
    };
    let (number, unit) = part.split_at(unit_start);
    if number.parse::<f64>().is_err() {
        return false;
    }
    let units = unit.trim();
    if units.starts_with("mol% ") || units.starts_with("mol % ") {
        return true;
    }
    match units {
        "%" | "% ee" | "%ee" | "% de" | "%de" | "mol%" | "mol %" | "eq" | "equiv"
        | "equivalent" | "equivalents" | "mol" | "mmol" | "µmol" | "μmol" | "umol" | "kg"
        | "mg" | "µg" | "μg" | "ug" | "ng" | "ml" | "µl" | "μl" | "ul" | "mm" | "°c" | "sec"
        | "min" | "hr" | "°c to rt" | "atm" | "bar" | "psi" | "day" | "days" | "step" | "steps" => {
            true
        }
        // A bare number followed by one letter, such as 3g, can be a compound ID.
        "g" | "l" | "m" | "c" | "k" | "s" | "h" | "d" => unit.starts_with(char::is_whitespace),
        _ => false,
    }
}

/// Conditions shown beside reaction results. Legacy annotations around a
/// species may be its caption or measurements even if linked to the reaction.
pub fn condition_text<'a>(
    doc: &'a Document,
    reaction: &'a Reaction,
) -> impl Iterator<Item = &'a str> {
    let caption_areas: Vec<_> = reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .flat_map(|species| molecules(doc, &species.atoms))
        .filter_map(|atoms| SpeciesCaptionArea::of(doc, &atoms))
        .collect();
    let arrow = doc.arrows.iter().find(|arrow| arrow.id == reaction.arrow);
    let bond = doc.drawing_style.bond_length_world;
    condition_annotations(doc, reaction)
        .filter(move |text| {
            text.text.trim() == "+"
                || doc
                    .arrow_labels
                    .iter()
                    .any(|label| label.annotation == text.id)
                || arrow.is_some_and(|arrow| crate::arrow_labels::slot(doc, arrow, text).is_some())
                || !caption_areas
                    .iter()
                    .any(|area| area.distance(text, bond).is_some())
        })
        .map(|text| text.text.as_str())
}

/// Conditions supplied to a calculation. A linked condition remains an
/// input wherever it is placed in the drawing.
pub fn calculation_condition_text<'a>(
    doc: &'a Document,
    reaction: &'a Reaction,
) -> impl Iterator<Item = &'a str> {
    condition_annotations(doc, reaction).map(|text| text.text.as_str())
}

/// Annotations interpreted as calculation conditions, including arrow labels.
pub fn condition_annotations<'a>(
    doc: &'a Document,
    reaction: &'a Reaction,
) -> impl Iterator<Item = &'a crate::document::Annotation> {
    let mut arrows = row_arrows(doc);
    let single = arrows
        .next()
        .filter(|arrow| arrow.id == reaction.arrow && arrows.next().is_none());
    let legend = reaction.colors.as_ref().and_then(|colors| colors.legend);
    doc.annotations.iter().filter(move |text| {
        Some(text.id) != legend
            && !crate::molecule_names::is_caption(doc, text.id)
            && !doc
                .compound_numbers
                .iter()
                .any(|number| number.annotation == text.id)
            && (reaction.annotations.contains(&text.id)
                || crate::arrow_labels::of(doc, reaction.arrow)
                    .any(|label| label.annotation == text.id)
                || single.is_some_and(|arrow| {
                    doc.arrow_labels
                        .iter()
                        .all(|label| label.annotation != text.id)
                        && matches!(
                            crate::arrow_labels::slot(doc, arrow, text),
                            Some((crate::arrow_labels::Side::Above, _))
                        )
                }))
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Participant {
    pub atoms: Vec<u64>,
    #[serde(default = "one")]
    pub coefficient: u16,
}
fn one() -> u16 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reaction {
    pub arrow: u64,
    #[serde(default)]
    pub reactants: Vec<Participant>,
    #[serde(default)]
    pub products: Vec<Participant>,
    #[serde(default)]
    pub agents: Vec<Participant>,
    /// Captions and conditions selected with the reaction, not chemical participants.
    #[serde(default)]
    pub annotations: Vec<u64>,
    /// Color by origin settings, kept so a rerun repaints the reaction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<crate::reaction_colors::Colors>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Reactant,
    Product,
    Agent,
}
impl Role {
    pub const ALL: [Self; 3] = [Self::Reactant, Self::Product, Self::Agent];
    pub fn label(self) -> &'static str {
        match self {
            Self::Reactant => "Reactants",
            Self::Product => "Products",
            Self::Agent => "Reagents / catalysts",
        }
    }
}
impl Reaction {
    pub fn new(arrow: u64) -> Self {
        Self {
            arrow,
            reactants: vec![],
            products: vec![],
            agents: vec![],
            annotations: vec![],
            colors: None,
        }
    }
    pub fn participants(&self, role: Role) -> &[Participant] {
        match role {
            Role::Reactant => &self.reactants,
            Role::Product => &self.products,
            Role::Agent => &self.agents,
        }
    }
    pub fn participants_mut(&mut self, role: Role) -> &mut Vec<Participant> {
        match role {
            Role::Reactant => &mut self.reactants,
            Role::Product => &mut self.products,
            Role::Agent => &mut self.agents,
        }
    }
    pub fn ids(&self) -> Vec<u64> {
        std::iter::once(self.arrow)
            .chain(self.annotations.iter().copied())
            .chain(Role::ALL.into_iter().flat_map(|role| {
                self.participants(role)
                    .iter()
                    .flat_map(|p| p.atoms.iter().copied())
            }))
            .collect()
    }
    pub fn ready(&self) -> bool {
        !self.reactants.is_empty() && !self.products.is_empty()
    }
    pub fn remap(&mut self, mapping: &HashMap<u64, u64>) -> Option<()> {
        self.arrow = *mapping.get(&self.arrow)?;
        for id in &mut self.annotations {
            *id = *mapping.get(id)?;
        }
        // The legend is one of the annotations, already required above.
        if let Some(colors) = &mut self.colors {
            colors.legend = colors.legend.and_then(|id| mapping.get(&id).copied());
        }
        for role in Role::ALL {
            for participant in self.participants_mut(role) {
                for id in &mut participant.atoms {
                    *id = *mapping.get(id)?;
                }
            }
        }
        Some(())
    }
}

/// Whether this annotation belongs to an explicitly tracked reaction.
pub fn includes_text(doc: &Document, id: u64) -> bool {
    doc.reactions
        .iter()
        .any(|reaction| reaction.annotations.contains(&id))
}

/// Whether the molecule has an explicitly assigned resting-state role.
pub fn resting_state_role(doc: &Document, atoms: &[u64]) -> bool {
    atoms
        .iter()
        .any(|id| doc.atom(*id).is_some_and(|a| a.resting_state))
}

/// Set the role on a complete chemistry molecule.
pub fn set_resting_state(doc: &mut Document, atoms: &[u64], marked: bool) {
    if let [molecule] = molecules(doc, atoms).as_slice()
        && molecule.iter().all(|id| {
            doc.atom(*id)
                .is_some_and(|atom| atom.purpose.is_chemistry())
        })
    {
        for id in molecule {
            if let Some(atom) = doc.atom_mut(*id) {
                atom.resting_state = marked && Some(id) == molecule.first();
            }
        }
    }
}

fn resting_caption(text: &str) -> bool {
    let mut words = text
        .trim()
        .trim_end_matches('.')
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '‑'))
        .filter(|word| !word.is_empty());
    words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("resting"))
        && words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("state"))
        && words.next().is_none()
}

fn resting_states_in<'a>(doc: &Document, molecules: &'a [Vec<u64>]) -> HashSet<&'a [u64]> {
    let captions: HashSet<_> = doc
        .annotations
        .iter()
        .filter(|text| resting_caption(&text.text))
        .map(|text| text.id)
        .collect();
    let linked: Vec<_> = doc
        .molecule_names
        .iter()
        .filter(|name| captions.contains(&name.annotation))
        .map(|name| &name.atoms)
        .chain(
            doc.property_captions
                .iter()
                .filter(|caption| caption.annotation.is_some_and(|id| captions.contains(&id)))
                .map(|caption| &caption.atoms),
        )
        .collect();
    let marked: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|atom| atom.resting_state)
        .map(|atom| atom.id)
        .collect();
    molecules
        .iter()
        .filter(|atoms| {
            atoms.iter().any(|id| marked.contains(id))
                || linked.iter().any(|link| {
                    link.len() == atoms.len()
                        && link.iter().all(|id| atoms.binary_search(id).is_ok())
                })
        })
        .map(Vec::as_slice)
        .collect()
}

/// Marked free chemistry molecules in drawing order. A cycle's molecules
/// become free when the cycle is materialized for calculation.
pub fn resting_states(doc: &Document) -> Vec<Vec<u64>> {
    if !doc.atoms.iter().any(|atom| atom.resting_state)
        && !doc
            .annotations
            .iter()
            .any(|text| resting_caption(&text.text))
    {
        return Vec::new();
    }
    let cycled = crate::cycles::part_ids(doc);
    let ids: Vec<_> = doc
        .atoms
        .iter()
        .filter(|atom| atom.purpose.is_chemistry() && !cycled.contains(&atom.id))
        .map(|atom| atom.id)
        .collect();
    let molecules = molecules(doc, &ids);
    let marked = resting_states_in(doc, &molecules);
    molecules
        .iter()
        .filter(|atoms| marked.contains(atoms.as_slice()))
        .cloned()
        .collect()
}

/// What holds a molecule together: bonds of nonzero order and the targets of
/// attachment points.
pub(crate) fn links(doc: &Document) -> impl Iterator<Item = (u64, u64)> + '_ {
    doc.bonds
        .iter()
        .filter(|b| b.order != 0)
        .map(|b| (b.a, b.b))
        .chain(
            doc.atoms
                .iter()
                .filter(|a| a.attachment.is_some())
                .flat_map(|a| a.centroid.iter().map(move |id| (a.id, *id))),
        )
}

/// Whether every molecule that `selected` touches is selected whole. These
/// are the molecules [`molecules`] returns, without building them.
pub fn whole_molecules(doc: &Document, selected: &HashSet<u64>) -> bool {
    !links(doc).any(|(a, b)| selected.contains(&a) != selected.contains(&b))
}

/// Includes complete connected molecules, including atoms hidden by abbreviations.
pub fn molecules(doc: &Document, selected: &[u64]) -> Vec<Vec<u64>> {
    if selected.is_empty() {
        return vec![];
    }
    let atoms: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
    let mut remaining: HashSet<_> = selected
        .iter()
        .copied()
        .filter(|id| atoms.contains(id))
        .collect();
    let mut adjacent = HashMap::<u64, Vec<u64>>::new();
    for (a, b) in links(doc) {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let mut result = Vec::new();
    for atom in &doc.atoms {
        if !remaining.contains(&atom.id) {
            continue;
        }
        let mut component = HashSet::from([atom.id]);
        let mut pending = vec![atom.id];
        while let Some(id) = pending.pop() {
            for other in adjacent.get(&id).into_iter().flatten() {
                if component.insert(*other) {
                    pending.push(*other);
                }
            }
        }
        for id in &component {
            remaining.remove(id);
        }
        let mut ids: Vec<_> = component.into_iter().collect();
        ids.sort_unstable();
        result.push(ids);
    }
    result
}

/// Reaction membership for chemical copy only; neither input is changed.
/// Original explicit roles take precedence, even when selection pruned them.
pub fn copy_reaction(
    source: &Document,
    snapshot: &Document,
) -> Result<Option<Reaction>, &'static str> {
    // Reference and Illustration objects never take part, wherever they sit.
    let snapshot = &*crate::purpose::only(snapshot, crate::purpose::Purpose::is_chemistry);
    if snapshot.arrows.is_empty() {
        let selected: HashSet<_> = snapshot.atoms.iter().map(|a| a.id).collect();
        let mut participants = source
            .reactions
            .iter()
            .flat_map(|reaction| {
                Role::ALL
                    .into_iter()
                    .flat_map(move |role| reaction.participants(role))
            })
            .filter(|participant| participant.atoms.iter().any(|id| selected.contains(id)));
        if let Some(participant) = participants.next()
            && (participants.next().is_some()
                || participant.atoms.len() != selected.len()
                || participant.atoms.iter().any(|id| !selected.contains(id)))
        {
            return Err(
                "Select one complete reaction participant, or the complete reaction with its arrow.",
            );
        }
        return Ok(None);
    }
    let [arrow] = snapshot.arrows.as_slice() else {
        return Err("Select one reaction arrow before copying.");
    };
    source.validate().map_err(|_| "Invalid source drawing.")?;
    snapshot
        .validate()
        .map_err(|_| "Invalid copied selection.")?;
    if !source.arrows.iter().any(|a| a.id == arrow.id) {
        return Err("The copied arrow is missing from the source drawing.");
    }
    let atoms: HashMap<_, _> = snapshot.atoms.iter().map(|a| (a.id, a)).collect();
    let selected: Vec<_> = snapshot.atoms.iter().map(|a| a.id).collect();
    let parts = molecules(source, &selected);
    if parts.iter().map(Vec::len).sum::<usize>() != atoms.len()
        || parts.iter().flatten().any(|id| !atoms.contains_key(id))
    {
        return Err("Select complete molecules and the reaction arrow before copying.");
    }
    if let Some(reaction) = source.reactions.iter().find(|r| r.arrow == arrow.id) {
        let selected: HashSet<_> = snapshot.all_ids().into_iter().collect();
        // A color legend explains the paint; the reaction copies without it.
        let legend = reaction
            .colors
            .as_ref()
            .and_then(|c| c.legend)
            .filter(|id| !selected.contains(id));
        if !reaction.ready()
            || reaction
                .ids()
                .iter()
                .any(|id| Some(*id) != legend && !selected.contains(id))
        {
            return Err("Select the complete defined reaction before copying.");
        }
        if Role::ALL
            .into_iter()
            .flat_map(|role| reaction.participants(role))
            .map(|participant| participant.atoms.len())
            .sum::<usize>()
            != atoms.len()
        {
            return Err("Select only the defined reaction, including all its participants.");
        }
        let mut reaction = reaction.clone();
        if let Some(legend) = legend {
            reaction.annotations.retain(|id| *id != legend);
            if let Some(colors) = &mut reaction.colors {
                colors.legend = None;
            }
        }
        return Ok(Some(reaction));
    }
    let style = arrow.appearance();
    if arrow.kind != "forward"
        || arrow.control.is_some()
        || arrow.cubic.is_some()
        || style.head != crate::arrows::Head::Full
        || style.tail != crate::arrows::Head::None
        || style.no_go != crate::arrows::NoGo::None
        || style.dipole
    {
        return Err("Automatic reaction copy needs one straight forward arrow.");
    }
    let sides = EndSides::new(arrow)?;
    // A catalytic cycle's parts belong to its own steps.
    let cycled = crate::cycles::part_ids(source);
    let parts: Vec<_> = parts
        .into_iter()
        .filter(|members| !members.iter().any(|id| cycled.contains(id)))
        .collect();
    if source.reactions.iter().any(|reaction| {
        Role::ALL
            .into_iter()
            .flat_map(|role| reaction.participants(role))
            .any(|participant| {
                participant
                    .atoms
                    .iter()
                    .any(|id| parts.iter().any(|m| m.contains(id)))
            })
    }) {
        return Err(
            "Copied molecules have roles on another arrow; select that complete reaction or unassigned molecules.",
        );
    }
    let mut reaction = Reaction::new(arrow.id);
    for members in parts {
        let role = sides.role(
            members
                .iter()
                .filter(|id| snapshot.atom_visible(**id))
                .filter_map(|id| atoms.get(id).map(|atom| atom.position)),
        )?;
        reaction.participants_mut(role).push(Participant {
            atoms: members,
            coefficient: 1,
        });
    }
    if !reaction.ready() {
        return Err("Select starting materials at the arrow start and products at its end.");
    }
    reaction.annotations = snapshot
        .annotations
        .iter()
        .map(|a| a.id)
        .filter(|id| !cycled.contains(id))
        .collect();
    Ok(Some(reaction))
}

pub fn assign(doc: &mut Document, arrow: u64, selected: &[u64], role: Role) -> Result<(), String> {
    let Some(target) = doc.arrows.iter().find(|a| a.id == arrow) else {
        return Err("Select a reaction arrow first".into());
    };
    if let Some(reason) = crate::arrows::Preset::from_kind(&target.kind).reaction_role_refusal() {
        return Err(reason.into());
    }
    let parts = molecules(doc, selected);
    if parts.is_empty() {
        return Err("Select a molecule on the canvas first".into());
    }
    let assigned: HashSet<_> = parts.iter().flatten().copied().collect();
    let mut reaction = doc
        .reactions
        .iter()
        .find(|r| r.arrow == arrow)
        .cloned()
        .unwrap_or_else(|| Reaction::new(arrow));
    // Moving a participant between roles keeps its coefficient and salt components.
    let mut moved = Vec::new();
    for old_role in Role::ALL {
        for participant in reaction.participants(old_role) {
            if participant.atoms.iter().any(|id| assigned.contains(id)) {
                moved.push(participant.clone());
            }
        }
        reaction
            .participants_mut(old_role)
            .retain(|p| !p.atoms.iter().any(|id| assigned.contains(id)));
    }
    for atoms in parts {
        if moved
            .iter()
            .any(|p| atoms.iter().any(|id| p.atoms.contains(id)))
        {
            continue;
        }
        moved.push(Participant {
            atoms,
            coefficient: 1,
        });
    }
    reaction.participants_mut(role).extend(moved);
    let mut candidate = doc.clone();
    // Assigning a role is an explicit choice to treat these as chemistry.
    let chosen: Vec<_> = assigned.iter().copied().chain([arrow]).collect();
    crate::purpose::set(&mut candidate, &chosen, crate::purpose::Purpose::Chemistry);
    candidate.reactions.retain(|r| r.arrow != arrow);
    candidate.reactions.push(reaction);
    reconcile(&mut candidate)?;
    candidate.require_version(crate::document::REACTIONS);
    candidate.validate()?;
    *doc = candidate;
    Ok(())
}

/// Drop membership of deleted objects, and of molecules and arrows whose
/// purpose is not Chemistry.
pub fn prune(doc: &mut Document) {
    let atoms: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| a.purpose.is_chemistry())
        .map(|a| a.id)
        .collect();
    let arrows: HashSet<_> = doc
        .arrows
        .iter()
        .filter(|a| a.purpose.is_chemistry())
        .map(|a| a.id)
        .collect();
    let annotations: HashSet<_> = doc.annotations.iter().map(|a| a.id).collect();
    doc.reactions.retain(|r| arrows.contains(&r.arrow));
    for reaction in &mut doc.reactions {
        reaction.annotations.retain(|id| annotations.contains(id));
        if let Some(colors) = &mut reaction.colors {
            colors.legend = colors.legend.filter(|id| reaction.annotations.contains(id));
        }
        for role in Role::ALL {
            for participant in reaction.participants_mut(role) {
                participant.atoms.retain(|id| atoms.contains(id));
            }
            reaction
                .participants_mut(role)
                .retain(|p| !p.atoms.is_empty());
        }
    }
}

/// Grow membership with a molecule. Joining different participants must be explicit.
pub fn reconcile(doc: &mut Document) -> Result<(), String> {
    prune(doc);
    let mut reactions = doc.reactions.clone();
    for reaction in &mut reactions {
        let mut assigned = HashSet::new();
        for role in Role::ALL {
            for participant in reaction.participants_mut(role) {
                let mut atoms: Vec<_> = molecules(doc, &participant.atoms)
                    .into_iter()
                    .flatten()
                    .collect();
                atoms.sort_unstable();
                atoms.dedup();
                if atoms.iter().any(|id| !assigned.insert(*id)) {
                    return Err("This joins separate reaction participants. Clear their reaction roles before joining them.".into());
                }
                participant.atoms = atoms;
            }
        }
    }
    doc.reactions = reactions;
    Ok(())
}

pub fn validate(doc: &Document) -> Result<(), String> {
    let mut arrows = HashSet::new();
    for reaction in &doc.reactions {
        if !arrows.insert(reaction.arrow) || !doc.arrows.iter().any(|a| a.id == reaction.arrow) {
            return Err("Invalid or duplicate reaction arrow".into());
        }
        let mut notes = HashSet::new();
        if reaction
            .annotations
            .iter()
            .any(|id| !notes.insert(id) || !doc.annotations.iter().any(|a| a.id == *id))
        {
            return Err("Invalid reaction annotation".into());
        }
        let mut assigned = HashSet::new();
        for role in Role::ALL {
            for participant in reaction.participants(role) {
                if participant.atoms.is_empty()
                    || !(1..=99).contains(&participant.coefficient)
                    || participant
                        .atoms
                        .iter()
                        .any(|id| doc.atom(*id).is_none() || !assigned.insert(*id))
                {
                    return Err("Invalid, duplicate, or empty reaction participant".into());
                }
                if doc.bonds.iter().any(|b| {
                    b.order != 0
                        && participant.atoms.contains(&b.a) != participant.atoms.contains(&b.b)
                }) {
                    return Err("Assign complete molecules to reaction roles".into());
                }
            }
        }
    }
    Ok(())
}
