//! Built-in molecules and attachment geometry, shared by preview and placement.
mod aromatic;
mod coordination;
mod layouts;
mod nucleosides;
#[cfg(test)]
mod placement_parity_tests;
mod porphine;
mod steroids;
use crate::document::{Atom, Document, Point};
use crate::editing::{self, PlacementHost};
pub(crate) use aromatic::show_circles;
pub use layouts::GROUP as FIGURE_LAYOUTS;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    #[serde(default)]
    pub id: String,
    pub group: String,
    pub name: String,
    #[serde(default)]
    pub smiles: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// Informal search aliases never receive exact-name or symbol priority.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub low_rank_keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Parent-ring numbering for the source preview, keyed by document atom ID.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub locants: HashMap<u64, String>,
    pub document: Document,
    #[serde(default)]
    pub anchor: Anchor,
}
impl Template {
    /// A built-in figure layout: placed free, once, never attached to an
    /// atom. A saved template keeps its own placement in any collection.
    pub fn is_layout(&self) -> bool {
        self.group == layouts::GROUP && self.id.starts_with("builtin:")
    }
    /// Places the template centered on `point`, joined to nothing.
    pub fn place_layout(
        &self,
        doc: &Document,
        point: Point,
    ) -> Result<(Document, Vec<u64>), &'static str> {
        let host = check_connect_inputs(doc, &self.document, point, None, 1., Anchor::Auto)?;
        place_free(
            host,
            &self.document,
            point,
            None,
            0.,
            Anchor::Auto,
            self.free_scale(doc),
        )
    }
    /// Built-in free placements follow the journal size; saved artwork keeps its size.
    fn free_scale(&self, doc: &Document) -> f32 {
        if self.id.starts_with("builtin:") {
            doc.drawing_style.bond_length_pt / self.document.drawing_style.bond_length_pt
        } else {
            1.
        }
    }
    /// Built-in free placements follow the journal size; saved artwork keeps its size.
    pub fn place(
        &self,
        doc: &Document,
        point: Point,
        direction: Option<Point>,
        radius: f32,
        anchor: Anchor,
        mode: Connection,
    ) -> Result<(Document, Vec<u64>), &'static str> {
        place_with_mode_scaled(
            doc,
            (&self.document, self.free_scale(doc)),
            point,
            direction,
            radius,
            anchor,
            mode,
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Anchor {
    #[default]
    Auto,
    Atom(u64),
    Bond(u64, u64),
}
impl Anchor {
    pub fn valid(self, doc: &Document) -> bool {
        match self {
            Self::Auto => true,
            Self::Atom(id) => doc.atom(id).is_some(),
            Self::Bond(a, b) => doc
                .bonds
                .iter()
                .any(|e| (e.a == a && e.b == b) || (e.a == b && e.b == a)),
        }
    }
    pub fn point(self, doc: &Document) -> Option<Point> {
        match self {
            Self::Atom(id) => doc.atom(id).map(|a| a.position),
            Self::Bond(a, b) => Some(midpoint(doc.atom(a)?.position, doc.atom(b)?.position)),
            Self::Auto => Some(editing::center(doc, &doc.all_ids())),
        }
    }
}
impl std::fmt::Display for Anchor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => write!(f, "Automatic attachment"),
            Self::Atom(id) => write!(f, "Atom {id}"),
            Self::Bond(a, b) => write!(f, "Bond {a}–{b}"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Connection {
    /// Retained for callers that choose attachment from the destination alone.
    Auto,
    #[default]
    Connect,
    ShareAtom,
    FuseBond,
    /// Directed donor-to-metal connection between existing atoms, without movement.
    Coordinate,
}
impl std::fmt::Display for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Auto => "Automatic attachment",
            Self::Connect => "Connect with a bond",
            Self::ShareAtom => "Share an atom",
            Self::FuseBond => "Fuse along a bond",
            Self::Coordinate => "Coordinate in place (donor → metal)",
        })
    }
}
impl Connection {
    pub fn hint(self) -> &'static str {
        match self {
            Self::Auto => "Choose a destination atom or bond.",
            Self::Connect => {
                "Choose a template atom, then a drawing atom. A new single bond joins them. Drag to set direction. Shift/Ctrl snaps to 15°; Alt frees the angle."
            }
            Self::ShareAtom => {
                "Choose one atom in each structure. They become a single shared atom."
            }
            Self::FuseBond => {
                "Choose one bond in each structure. Their two atoms become a shared edge. Drag to choose the side."
            }
            Self::Coordinate => {
                "Choose an existing donor atom, then a metal atom. A directed dative contact joins them without moving either atom."
            }
        }
    }
}

/// Explicit attachment intent, used identically by the hover preview and commit.
pub fn place_with_mode(
    doc: &Document,
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
    mode: Connection,
) -> Result<(Document, Vec<u64>), &'static str> {
    place_with_mode_scaled(doc, (part, 1.), point, direction, radius, anchor, mode)
}

fn place_with_mode_scaled(
    doc: &Document,
    source: (&Document, f32),
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
    mode: Connection,
) -> Result<(Document, Vec<u64>), &'static str> {
    let (part, free_scale) = source;
    let host = check_connect_inputs(doc, part, point, direction, radius, anchor)?;
    if mode == Connection::Coordinate {
        return Err(
            "Coordinate in place requires existing atoms; select a donor in the drawing first.",
        );
    }
    let target = doc.nearest(point, radius);
    let bond = target.is_none() && editing::nearest_bond(doc, point, radius).is_some();
    if mode == Connection::Auto || (target.is_none() && !bond) {
        return place_anchored_scaled(host, part, point, direction, radius, anchor, free_scale);
    }
    match mode {
        Connection::ShareAtom if target.is_none() => {
            return Err("Share an atom: point to a drawing atom.");
        }
        Connection::FuseBond if !bond => return Err("Fuse along a bond: point to a drawing bond."),
        Connection::Connect if bond || matches!(anchor, Anchor::Bond(..)) => {
            return Err("Connect with a bond: choose a template atom and point to a drawing atom.");
        }
        Connection::ShareAtom | Connection::FuseBond => {
            return place_anchored_scaled(host, part, point, direction, radius, anchor, 1.);
        }
        _ => {}
    }
    let id = target.ok_or("Choose a drawing atom to connect.")?;
    reject_generic_join(doc, part, &[id])?;
    let target = doc.atom(id).ok_or("The drawing atom is unavailable.")?;
    if !eligible(doc, target) {
        if crate::joining::coordination_metal(target) {
            const NOTICE: &str = "Connect with a bond adds a covalent bond. For a donor→metal contact, choose Coordinate in place to retain donor hydrogens and metal charge.";
            return Err(NOTICE);
        }
        return Err(
            "This atom has no available valence, or needs its abbreviation/stereochemistry expanded first.",
        );
    }
    // `_lengths` lives to the end of the placement, as it did inline, so
    // peak heap use is unchanged.
    let (_lengths, length) = connection_length(doc, part, id, target);
    let (angle, dest) = connection_destination(doc, target, id, direction, radius, length);
    let best = best_connection(doc, part, anchor, id, length, angle, dest);
    best.map(|(_, doc, ids)| (doc, ids))
        .ok_or("The chosen template atom has no available valence for a new bond.")
}

fn check_connect_inputs<'a>(
    doc: &'a Document,
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
) -> Result<PlacementHost<'a>, &'static str> {
    let host = PlacementHost::new(doc).map_err(|_| "Invalid template or attachment geometry.")?;
    if part.validate().is_err()
        || !point.x.is_finite()
        || !point.y.is_finite()
        || !radius.is_finite()
        || radius <= 0.
        || direction.is_some_and(|p| !p.x.is_finite() || !p.y.is_finite())
        || !anchor.valid(part)
    {
        return Err("Invalid template or attachment geometry.");
    }
    Ok(host)
}

fn eligible(d: &Document, a: &Atom) -> bool {
    blocked(d, a).is_none()
}

fn connection_length(doc: &Document, part: &Document, id: u64, target: &Atom) -> (Vec<f32>, f32) {
    let lengths: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            let other = if b.a == id {
                b.b
            } else if b.b == id {
                b.a
            } else {
                return None;
            };
            let length = doc.atom(other)?.position.distance(target.position);
            (length > 0.001).then_some(length)
        })
        .collect();
    let length = if lengths.is_empty() {
        part.bonds
            .iter()
            .find_map(|b| {
                let length = part.atom(b.a)?.position.distance(part.atom(b.b)?.position);
                (length > 0.001).then_some(length)
            })
            .unwrap_or(doc.drawing_style.bond_length_world)
    } else {
        lengths.iter().sum::<f32>() / lengths.len() as f32
    };
    (lengths, length)
}

fn connection_destination(
    doc: &Document,
    target: &Atom,
    id: u64,
    direction: Option<Point>,
    radius: f32,
    length: f32,
) -> (f32, Point) {
    let end = direction
        .filter(|p| p.distance(target.position) > radius)
        .unwrap_or_else(|| editing::bond_extension(doc, target.position, Some(id), 1));
    let angle = (end.y - target.position.y).atan2(end.x - target.position.x);
    let dest = target
        .position
        .offset(length * angle.cos(), length * angle.sin());
    (angle, dest)
}

fn best_connection(
    doc: &Document,
    part: &Document,
    anchor: Anchor,
    id: u64,
    length: f32,
    angle: f32,
    dest: Point,
) -> Option<(f32, Document, Vec<u64>)> {
    let mut best: Option<(f32, Document, Vec<u64>)> = None;
    for source in &part.atoms {
        if matches!(anchor, Anchor::Atom(chosen) if chosen != source.id) || !eligible(part, source)
        {
            continue;
        }
        let source_length = part
            .bonds
            .iter()
            .filter(|b| b.a == source.id || b.b == source.id)
            .find_map(|b| Some(part.atom(b.a)?.position.distance(part.atom(b.b)?.position)))
            .filter(|n| *n > 0.001)
            .unwrap_or(length);
        // Align the source's open valence with the new bond exactly. Steric
        // scoring chooses among chemically reasonable directions, never arbitrary
        // rotations that distort the angles at the template end of the bond.
        for outward in connection_directions(part, source) {
            let rotation = (angle + std::f32::consts::PI - outward).to_degrees();
            let mut positioned = part.clone();
            let all = positioned.all_ids();
            editing::transform_about(
                &mut positioned,
                &all,
                source.position,
                length / source_length,
                rotation,
            );
            positioned.translate(&all, dest.x - source.position.x, dest.y - source.position.y);
            let score = connection_score(doc, &positioned, length);
            if best.as_ref().is_some_and(|(old, _, _)| score >= *old) {
                continue;
            }
            let mut result = doc.clone();
            let ids = editing::append(&mut result, &positioned, Point::default());
            if ids.len() != all.len() {
                continue;
            }
            let Some(added) = all
                .iter()
                .zip(&ids)
                .find_map(|(a, b)| (*a == source.id).then_some(*b))
            else {
                continue;
            };
            result.add_bond(id, added, 1, "plain");
            if crate::graphics::table::inherit_attachment(doc, &mut result, &ids, &[id]).is_err() {
                continue;
            }
            result.reconcile_molecule_groups();
            if crate::reactions::reconcile(&mut result).is_ok() && result.validate().is_ok() {
                best = Some((score, result, ids));
            }
        }
    }
    best
}

fn connection_score(doc: &Document, positioned: &Document, length: f32) -> f32 {
    let mut score = 0.;
    for a in &positioned.atoms {
        for b in &doc.atoms {
            let distance = a.position.distance(b.position) / length;
            score += (0.85 - distance).max(0.).powi(2) * 1000. + 0.05 / (distance + 0.1).powi(2);
        }
    }
    score
}

fn bond_directions(doc: &Document, source: &Atom) -> Vec<(f32, u8)> {
    doc.bonds
        .iter()
        .filter_map(|b| {
            let other = if b.a == source.id {
                b.b
            } else if b.b == source.id {
                b.a
            } else {
                return None;
            };
            let point = doc.atom(other)?.position;
            (point.distance(source.position) > 0.001).then_some((
                (point.y - source.position.y)
                    .atan2(point.x - source.position.x)
                    .rem_euclid(std::f32::consts::TAU),
                b.order,
            ))
        })
        .collect()
}

/// Bisectors of the widest angular gaps between `source`'s bonds (world radians).
pub fn connection_directions(doc: &Document, source: &Atom) -> Vec<f32> {
    use std::f32::consts::{PI, TAU};
    let neighbors = bond_directions(doc, source);
    match neighbors.as_slice() {
        [] => vec![0.],
        &[(angle, 3 | 6)] => vec![angle + PI],
        &[(angle, _)] => vec![angle + 2. * PI / 3., angle - 2. * PI / 3.],
        _ => {
            let mut angles: Vec<_> = neighbors.iter().map(|(a, _)| *a).collect();
            angles.sort_by(f32::total_cmp);
            let gaps: Vec<_> = angles
                .iter()
                .zip(angles.iter().cycle().skip(1))
                .take(angles.len())
                .enumerate()
                .map(|(i, (&a, &b))| {
                    let gap = b + if i + 1 == angles.len() { TAU } else { 0. } - a;
                    (a + gap / 2., gap)
                })
                .collect();
            let largest = gaps.iter().map(|(_, g)| *g).fold(0., f32::max);
            gaps.into_iter()
                .filter(|(_, g)| largest - g < 0.0001)
                .map(|(a, _)| a)
                .collect()
        }
    }
}

/// Align a shared atom's open valences before scoring collisions. Sampling
/// arbitrary rotations can turn a 120-degree junction into 105/135 degrees.
fn shared_atom_rotations(
    doc: &Document,
    target: &Atom,
    part: &Document,
    source: &Atom,
) -> Vec<f32> {
    use std::f32::consts::PI;
    let source_bonds = bond_directions(part, source);
    let target_bonds = bond_directions(doc, target);
    match (source_bonds.as_slice(), target_bonds.as_slice()) {
        ([], _) | (_, []) => vec![0.],
        (&[(a, source_order)], &[(b, target_order)])
            if matches!(source_order, 3 | 6)
                || matches!(target_order, 3 | 6)
                || source_order == 2 && target_order == 2 =>
        {
            vec![b + PI - a]
        }
        (_, &[(angle, _)]) => connection_directions(part, source)
            .into_iter()
            .map(|outward| angle - outward)
            .collect(),
        (&[(angle, _)], _) => connection_directions(doc, target)
            .into_iter()
            .map(|outward| outward - angle)
            .collect(),
        _ => connection_directions(doc, target)
            .into_iter()
            .flat_map(|target_outward| {
                connection_directions(part, source)
                    .into_iter()
                    .map(move |source_outward| target_outward + PI - source_outward)
            })
            .collect(),
    }
}

/// `assets/templates.json`, deflated by `build.rs`.
const BUNDLED_JSON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/templates.json.deflate"));
static BUNDLED: LazyLock<Result<Vec<Template>, String>> = LazyLock::new(|| {
    let json = miniz_oxide::inflate::decompress_to_vec(BUNDLED_JSON)
        .map_err(|e| format!("Bundled templates could not be read: {e}"))?;
    let mut templates: Vec<Template> = serde_json::from_slice(&json)
        .map_err(|e| format!("Bundled templates could not be read: {e}"))?;
    templates.extend(crate::haworth::templates()?);
    templates.extend(crate::fischer::templates()?);
    templates.push(porphine::template()?);
    templates.extend(nucleosides::templates(&templates)?);
    templates.extend(steroids::templates()?);
    templates.extend(coordination::templates()?);
    templates.extend(layouts::templates()?);
    Ok(templates)
});
pub fn builtin_error() -> Option<&'static str> {
    BUNDLED.as_ref().err().map(String::as_str)
}
pub static LIBRARY: LazyLock<Vec<Template>> = LazyLock::new(|| {
    let mut templates = BUNDLED.as_ref().cloned().unwrap_or_default();
    for preset in [
        crate::rings::Preset::ChairUp,
        crate::rings::Preset::ChairDown,
    ] {
        templates.push(Template {
            id: String::new(),
            group: "Conformers".into(),
            name: format!("Cyclohexane · {preset}"),
            smiles: "C1CCCCC1".into(),
            keywords: vec!["chair".into(),"cyclohexane".into()],
            low_rank_keywords: Vec::new(),
            note: "Chair projection with equal bond lengths. It does not assign 3D geometry or stereochemistry.".into(),
            locants: HashMap::new(),
            document: preset.document(crate::style::DEFAULT.bond_length_world, false),
            anchor: Anchor::Auto,
        });
    }
    for t in &mut templates {
        if t.id.is_empty() {
            t.id = format!("builtin:{}/{}", t.group, t.name);
        }
    }
    templates
});

fn midpoint(a: Point, b: Point) -> Point {
    Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5)
}

/// Whether two atoms can become one shared atom: same element and charge, and
/// no isotope, radical, mark, map, stereo or fixed-hydrogen state to lose.
pub fn compatible(a: &Atom, b: &Atom) -> bool {
    a.element == b.element
        && a.charge == b.charge
        && a.radical_electrons == 0
        && b.radical_electrons == 0
        && a.marks.is_empty()
        && b.marks.is_empty()
        && a.isotope == b.isotope
        && a.explicit_h == 0
        && b.explicit_h == 0
        && !a.no_implicit
        && !b.no_implicit
        && a.stereo.is_none()
        && b.stereo.is_none()
        && a.stereo_group.is_none()
        && b.stereo_group.is_none()
        && a.map_num == 0
        && b.map_num == 0
}

pub fn valence(doc: &Document, id: u64) -> u32 {
    doc.bonds
        .iter()
        .filter(|b| b.a == id || b.b == id)
        .map(|b| match b.order {
            0 => 0,
            4 | 7 => 3,
            5 => {
                if b.b == id {
                    2
                } else {
                    0
                }
            }
            6 => 8,
            n => 2 * n as u32,
        })
        .sum()
}

/// Why `atom` cannot take a new single bond from a template, as a short
/// label shown beside the pointer.
pub(crate) fn blocked(doc: &Document, atom: &Atom) -> Option<String> {
    let reason = if atom.stereo.is_some() {
        "has stereochemistry"
    } else if atom.radical_electrons != 0 {
        "has a radical"
    } else if atom.explicit_h != 0 || atom.no_implicit {
        "has fixed hydrogens"
    } else if doc.abbreviation(atom.id).is_some() {
        return Some("Expand the abbreviation first".into());
    } else if valence(doc, atom.id).saturating_add(2) > capacity(atom) {
        return Some(valence_label(
            &atom.element,
            capacity(atom),
            valence(doc, atom.id).saturating_add(2),
        ));
    } else {
        return None;
    };
    Some(format!("{} {reason}", atom.element))
}

/// A short label for an atom whose bonds would exceed its `capacity`, both
/// counted like `valence`.
pub(crate) fn valence_label(element: &str, capacity: u32, valence: u32) -> String {
    if capacity == 0 {
        format!("{element} can't take another bond here")
    } else {
        format!("{element} would have {} bonds", valence.div_ceil(2))
    }
}

pub fn capacity(atom: &Atom) -> u32 {
    match (atom.element.as_str(), atom.charge) {
        ("C" | "Si" | "Ge", 0) | ("B", -1) => 8,
        ("N" | "B", 0) => 6,
        ("N", 1) => 8,
        ("O" | "S" | "Se" | "Te", 0) => 4,
        _ => 0,
    }
}

/// Pure operation: incompatible targets return an error without changing the drawing.
/// Bond attachment shares an edge; aromatic fusion also maps other coincident
/// vertices before validation. Eligible aromatic regions may be re-Kekulized;
/// other bond orders, atom identity, and existing coordinates are retained.
pub fn place(
    doc: &Document,
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
) -> Result<(Document, Vec<u64>), &'static str> {
    place_anchored(doc, part, point, direction, radius, Anchor::Auto)
}

pub fn place_anchored(
    doc: &Document,
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
) -> Result<(Document, Vec<u64>), &'static str> {
    let host = PlacementHost::new(doc).map_err(|_| "The drawing or template is invalid.")?;
    place_anchored_scaled(host, part, point, direction, radius, anchor, 1.)
}

pub(crate) fn place_anchored_scaled(
    host: PlacementHost<'_>,
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
    free_scale: f32,
) -> Result<(Document, Vec<u64>), &'static str> {
    check_attachment(part, point, direction, radius, anchor)?;
    let doc = host.document();
    let (atom, bond) = attachment_target(doc, part, point, radius);
    if atom.is_none() && bond.is_none() {
        return place_free(host, part, point, direction, radius, anchor, free_scale);
    }
    let mut targets: Vec<_> = atom.into_iter().collect();
    if let Some(index) = bond {
        let bond = doc
            .bonds
            .get(index)
            .ok_or("The target bond is unavailable")?;
        targets.extend([bond.a, bond.b]);
    }
    reject_generic_join(doc, part, &targets)?;
    if (atom.is_some() && matches!(anchor, Anchor::Bond(..)))
        || (bond.is_some() && matches!(anchor, Anchor::Atom(..)))
    {
        return Err("Match the chosen source atom to an atom, or source bond to a bond.");
    }

    // Aromatic placement uses the same geometry and atom mapping as every other
    // template. Only eligible source edges opt into final-graph reassignment.
    let aromatic = aromatic::Fusion::new(doc, part);
    let ctx = Attachment {
        doc,
        part,
        aromatic: &aromatic,
        direction,
        radius,
    };
    let mut best: Option<(f32, Document, Vec<u64>)> = None;
    let mut consider =
        |source: &[u64], target: &[u64], origin: Point, dest: Point, scale: f32, angle: f32| {
            // `_all` lives to the end of the candidate, as it did inline, so
            // peak heap use is unchanged.
            let Some((positioned, _all, shared, fuse)) =
                ctx.pose(source, target, origin, dest, scale, angle)
            else {
                return;
            };
            let score = ctx.score(&positioned, &shared, dest, scale);
            if best
                .as_ref()
                .is_some_and(|(previous, _, _)| score >= *previous)
            {
                return;
            }
            let Some((result, ids)) = ctx.merge(&positioned, &shared, fuse, source) else {
                return;
            };
            best = Some((score, result, ids));
        };

    if let Some(index) = bond {
        ctx.bond_candidates(anchor, index, &mut consider)?;
    } else if let Some(id) = atom {
        ctx.atom_candidates(anchor, id, point, &mut consider)?;
    }
    best.map(|(_, doc, ids)| (doc, ids)).ok_or(
        "No compatible attachment: match elements and an eligible bond, with room for the new bonds.",
    )
}

// A whole source fragment is copied/remapped, while only the actual host ports
// can be shared or rewired. Unrelated host definitions do not block plain joins.
fn reject_generic_join(
    doc: &Document,
    part: &Document,
    targets: &[u64],
) -> Result<(), &'static str> {
    // The fragment keeps its direct check; generic::touches would add a component scan.
    if crate::generic::intersects(part, &part.all_ids()) || crate::generic::touches(doc, targets) {
        return Err(crate::generic::JOIN_NOTICE);
    }
    Ok(())
}

fn check_attachment(
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
) -> Result<(), &'static str> {
    if part.validate().is_err() {
        return Err("The drawing or template is invalid.");
    }
    if !point.x.is_finite()
        || !point.y.is_finite()
        || !radius.is_finite()
        || radius <= 0.
        || direction.is_some_and(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return Err("Invalid attachment geometry.");
    }
    if !anchor.valid(part) || part.all_ids().is_empty() {
        return Err("Choose an attachment point in a nonempty template.");
    }
    Ok(())
}

pub(crate) fn attachment_target(
    doc: &Document,
    part: &Document,
    point: Point,
    radius: f32,
) -> (Option<u64>, Option<usize>) {
    let atom = (!part.atoms.is_empty())
        .then(|| doc.nearest(point, radius))
        .flatten();
    let bond = atom
        .is_none()
        .then(|| {
            (!part.atoms.is_empty())
                .then(|| editing::nearest_bond(doc, point, radius))
                .flatten()
        })
        .flatten();
    (atom, bond)
}

fn place_free(
    host: PlacementHost<'_>,
    part: &Document,
    point: Point,
    direction: Option<Point>,
    radius: f32,
    anchor: Anchor,
    free_scale: f32,
) -> Result<(Document, Vec<u64>), &'static str> {
    let center = anchor
        .point(part)
        .ok_or("The source attachment point is unavailable")?;
    let mut positioned = part.clone();
    let direction = direction.filter(|p| p.distance(point) > radius);
    if free_scale != 1. || direction.is_some() {
        let angle = direction
            .map(|direction| {
                (direction.y - point.y)
                    .atan2(direction.x - point.x)
                    .to_degrees()
            })
            .unwrap_or(0.);
        let ids = positioned.all_ids();
        editing::transform_about(&mut positioned, &ids, center, free_scale, angle);
    }
    let (result, ids) = host.append(
        &positioned,
        Point::new(point.x - center.x, point.y - center.y),
    );
    if ids.len() != part.all_ids().len() {
        return Err("The template could not be inserted.");
    }
    Ok((result, ids))
}

/// A posed copy of the template, its IDs, the shared-atom map and whether the
/// candidate fuses an aromatic edge.
type Pose = (Document, Vec<u64>, HashMap<u64, u64>, bool);

/// Read-only inputs shared by every candidate of one attachment.
#[derive(Clone, Copy)]
struct Attachment<'a> {
    doc: &'a Document,
    part: &'a Document,
    aromatic: &'a aromatic::Fusion,
    direction: Option<Point>,
    radius: f32,
}
impl Attachment<'_> {
    fn pose(
        &self,
        source: &[u64],
        target: &[u64],
        origin: Point,
        dest: Point,
        scale: f32,
        angle: f32,
    ) -> Option<Pose> {
        let Attachment {
            doc,
            part,
            aromatic,
            direction,
            radius,
        } = *self;
        let mut positioned = part.clone();
        let all = positioned.all_ids();
        editing::transform_about(&mut positioned, &all, origin, scale, angle.to_degrees());
        positioned.translate(&all, dest.x - origin.x, dest.y - origin.y);
        let fuse = matches!(source, [a,b] if aromatic.source_edge(*a,*b));
        if fuse && let Some(aim) = direction.filter(|p| p.distance(dest) > radius) {
            let ([seed, _], [ta, tb]) = (source, target) else {
                return None;
            };
            let a = doc.atom(*ta)?;
            let b = doc.atom(*tb)?;
            let center = aromatic.center(&positioned, *seed);
            let cross = |p: Point| {
                (b.position.x - a.position.x) * (p.y - dest.y)
                    - (b.position.y - a.position.y) * (p.x - dest.x)
            };
            if cross(aim).abs() > radius * a.position.distance(b.position)
                && cross(aim) * cross(center) < 0.
            {
                return None;
            }
        }
        let mut shared: HashMap<_, _> =
            source.iter().copied().zip(target.iter().copied()).collect();
        if fuse && !aromatic.map_vertices(doc, &positioned, source, target, &mut shared) {
            return None;
        }
        Some((positioned, all, shared, fuse))
    }

    fn score(
        &self,
        positioned: &Document,
        shared: &HashMap<u64, u64>,
        dest: Point,
        scale: f32,
    ) -> f32 {
        let Attachment {
            doc,
            direction,
            radius,
            ..
        } = *self;
        let length = crate::style::DEFAULT.bond_length_world * scale;
        let mut score = 0.0;
        let mut center = Point::default();
        let mut count = 0;
        for a in &positioned.atoms {
            if shared.contains_key(&a.id) {
                continue;
            }
            center = center.offset(a.position.x, a.position.y);
            count += 1;
            for other in &doc.atoms {
                let distance = a.position.distance(other.position) / length;
                score += (0.75 - distance).max(0.0).powi(2) * 1000.0;
                score += 0.05 / (distance + 0.1).powi(2);
            }
        }
        // A single atom or edge can be shared too. Existing-fragment joining
        // then removes the duplicate while retaining its captions and groups.
        if count == 0 {
            center = dest;
        } else {
            center.x /= count as f32;
            center.y /= count as f32;
        }
        if let Some(direction) = direction.filter(|p| p.distance(dest) > radius) {
            let aim = (direction.y - dest.y).atan2(direction.x - dest.x);
            let actual = (center.y - dest.y).atan2(center.x - dest.x);
            score += (1.0 - (aim - actual).cos()) * 10000.0;
        }
        score
    }

    fn merge(
        &self,
        positioned: &Document,
        shared: &HashMap<u64, u64>,
        fuse: bool,
        source: &[u64],
    ) -> Option<(Document, Vec<u64>)> {
        let Attachment {
            doc,
            part,
            aromatic,
            ..
        } = *self;
        let mut result = doc.clone();
        let ids = editing::append(&mut result, positioned, Point::default());
        if ids.len() != part.all_ids().len() {
            return None;
        }
        // The incoming captions are already posed and have their new IDs,
        // but still need the original component anchor before fusion.
        let numbered = (!result.compound_numbers.is_empty()).then(|| result.clone());
        let added: HashMap<_, _> = part
            .all_ids()
            .into_iter()
            .zip(ids.iter().copied())
            .collect();
        let mapping: HashMap<_, _> = shared
            .iter()
            .filter_map(|(a, b)| added.get(a).map(|id| (*id, *b)))
            .collect();
        let mapped = |id: u64| mapping.get(&id).copied().unwrap_or(id);
        let endpoint_atoms = result.atoms.clone();
        let endpoint_mapping: HashMap<_, _> = endpoint_atoms
            .iter()
            .map(|atom| (atom.id, mapped(atom.id)))
            .collect();
        let mut affected: Vec<_> = shared.values().copied().collect();
        affected.extend(mapping.keys());
        crate::highlights::inherit_merged(&mut result, &mapping);
        result.invalidate_chemistry(&affected);
        // Every field is named, so a new collection does not compile until its
        // references to the removed atoms are handled or dismissed here.
        let Document {
            // Joins that touch a generic definition are refused before a pose.
            generic: _,
            canvas_theme: _,
            color_theme: _,
            custom_theme: _,
            drawing_style: _,
            page_layout: _,
            abbreviations,
            atom_labels: _,
            ring_fills,
            highlight_style: _,
            depth_appearance,
            version: _,
            atoms,
            bonds,
            annotations,
            molecule_names,
            property_captions,
            compound_numbers,
            // Their anchors follow in `remap_for_join` below.
            arrows: _,
            arrow_labels: _,
            graphics: _,
            groups,
            // Reconciled below, which drops the removed atoms.
            reactions: _,
            // A removed atom leaves its model when the edit is reconciled.
            models: _,
            recent_colors: _,
            piece_definitions: _,
            on_other_canvas: _,
            seats: _,
            // A removed atom leaves its attachments when the edit is reconciled.
            science: _,
            calc_level: _,
        } = &mut result;
        atoms.retain(|a| !mapping.contains_key(&a.id));
        // A multi-edge fusion may map both endpoints of a genuinely new
        // edge. Remove only duplicate edges, not every mapped-to-mapped edge.
        bonds.retain(|b| {
            !(mapping.contains_key(&b.a)
                && mapping.contains_key(&b.b)
                && doc.bonds.iter().any(|old| {
                    (old.a == mapped(b.a) && old.b == mapped(b.b))
                        || (old.b == mapped(b.a) && old.a == mapped(b.b))
                }))
        });
        for b in bonds {
            b.a = mapped(b.a);
            b.b = mapped(b.b);
            for id in &mut b.stereo_atoms {
                *id = mapped(*id);
            }
        }
        // The templates contain no stereo at attachment sites. Retain remote stereo.
        for a in atoms {
            for member in &mut a.centroid {
                *member = mapped(*member);
            }
            if let Some(stereo) = &mut a.stereo {
                for id in &mut stereo.neighbors {
                    *id = mapped(*id);
                }
            }
        }
        for fill in ring_fills {
            for id in &mut fill.atoms {
                *id = mapped(*id);
            }
        }
        for group in groups {
            for id in &mut group.members {
                *id = mapped(*id);
            }
            group.members.sort_unstable();
            group.members.dedup();
        }
        for group in abbreviations {
            group.anchor = mapped(group.anchor);
            group.exit = group.exit.map(mapped);
            for id in &mut group.members {
                *id = mapped(*id);
            }
            group.members.sort_unstable();
            group.members.dedup();
        }
        // At a shared atom the host keeps its name and depth scope; the incoming
        // molecule's membership there is dropped, so neither claims it twice.
        let named: HashSet<_> = doc.molecule_names.iter().flat_map(|n| &n.atoms).collect();
        let painted: HashSet<_> = doc.depth_appearance.iter().flat_map(|s| &s.atoms).collect();
        let host_keeps = |owned: &HashSet<&u64>, id: u64| {
            mapping.get(&id).is_some_and(|host| owned.contains(host))
        };
        for name in molecule_names.iter_mut() {
            name.atoms.retain(|id| !host_keeps(&named, *id));
            for id in &mut name.atoms {
                *id = mapped(*id);
            }
        }
        molecule_names.retain(|name| !name.atoms.is_empty());
        // Property captions follow the same rule. An incoming caption left
        // with no atoms repeats the host's, so it goes; the commit updates the rest.
        let linked: HashSet<_> = doc
            .property_captions
            .iter()
            .flat_map(|n| &n.atoms)
            .collect();
        for link in property_captions.iter_mut() {
            link.atoms.retain(|id| !host_keeps(&linked, *id));
            for id in &mut link.atoms {
                *id = mapped(*id);
            }
            link.atoms.sort_unstable();
            link.atoms.dedup();
        }
        let repeated: Vec<_> = property_captions
            .iter()
            .filter(|link| link.atoms.is_empty())
            .filter_map(|link| link.annotation)
            .collect();
        annotations.retain(|a| !repeated.contains(&a.id));
        property_captions.retain(|link| !link.atoms.is_empty());
        // Preserve number ownership through fusion. Reconciliation below
        // chooses a fixed number first, otherwise the older annotation.
        for link in compound_numbers.iter_mut() {
            for id in &mut link.atoms {
                *id = mapped(*id);
            }
            link.atoms.sort_unstable();
            link.atoms.dedup();
        }
        for scope in depth_appearance.iter_mut() {
            scope.retain_members(|id| !host_keeps(&painted, id));
        }
        *depth_appearance = crate::depth_appearance::remap(depth_appearance, &endpoint_mapping);
        if fuse {
            let source_ids: HashMap<_, _> = added.iter().map(|(a, b)| (*a, mapped(*b))).collect();
            if !aromatic.assign(doc, part, &mut result, &source_ids, source) {
                return None;
            }
        }
        crate::arrow_anchors::remap_for_join(&mut result, &endpoint_atoms, &endpoint_mapping);
        crate::arrow_anchors::reconcile(&mut result);
        if let Some(before) = numbered {
            crate::compound_numbers::reconcile(&mut result, &before);
        }
        result.reconcile_molecule_groups();
        let inserted: Vec<_> = ids.iter().copied().map(mapped).collect();
        let targets: Vec<_> = shared.values().copied().collect();
        crate::graphics::table::inherit_attachment(doc, &mut result, &inserted, &targets).ok()?;
        if crate::reactions::reconcile(&mut result).is_err() || result.validate().is_err() {
            return None;
        }
        Some((result, ids.into_iter().map(mapped).collect()))
    }

    fn bond_candidates(
        &self,
        anchor: Anchor,
        index: usize,
        consider: &mut impl FnMut(&[u64], &[u64], Point, Point, f32, f32),
    ) -> Result<(), &'static str> {
        let Attachment {
            doc,
            part,
            aromatic,
            ..
        } = *self;
        let target = doc
            .bonds
            .get(index)
            .ok_or("The target bond is unavailable")?;
        if target.display != "plain"
            || target.stereo.is_some()
            || !(matches!(target.order, 1 | 2)
                || (target.order == 4 && aromatic.target_edge(target.a, target.b)))
        {
            return Err("Choose a plain single/double bond or a compatible aromatic ring edge.");
        }
        let saturated = part
            .bonds
            .iter()
            .all(|b| b.order == 1 && b.display == "plain");
        let ta = doc
            .atom(target.a)
            .ok_or("The target bond has a missing atom")?;
        let tb = doc
            .atom(target.b)
            .ok_or("The target bond has a missing atom")?;
        for source in &part.bonds {
            if let Anchor::Bond(a, b) = anchor
                && !((source.a == a && source.b == b) || (source.a == b && source.b == a))
            {
                continue;
            }
            // A saturated ring may inherit an existing double edge, creating a
            // cycloalkene. Unsaturated fragments require the same source order
            // to avoid silently adding/removing unsaturation elsewhere.
            let fuse = aromatic.source_edge(source.a, source.b);
            if (!fuse && source.order != target.order && !(saturated && target.order == 2))
                || source.display != "plain"
                || source.stereo.is_some()
            {
                continue;
            }
            for (a, b) in [(source.a, source.b), (source.b, source.a)] {
                let sa = part.atom(a).ok_or("The template bond has a missing atom")?;
                let sb = part.atom(b).ok_or("The template bond has a missing atom")?;
                let shared = 2 * source.order as u32;
                if !compatible(sa, ta)
                    || !compatible(sb, tb)
                    || (!fuse
                        && (valence(part, a) + valence(doc, ta.id) - shared > capacity(ta)
                            || valence(part, b) + valence(doc, tb.id) - shared > capacity(tb)))
                {
                    continue;
                }
                let source_length = sa.position.distance(sb.position);
                let target_length = ta.position.distance(tb.position);
                if source_length < 0.001 || target_length < 0.001 {
                    continue;
                }
                let angle = (tb.position.y - ta.position.y).atan2(tb.position.x - ta.position.x)
                    - (sb.position.y - sa.position.y).atan2(sb.position.x - sa.position.x);
                consider(
                    &[a, b],
                    &[ta.id, tb.id],
                    midpoint(sa.position, sb.position),
                    midpoint(ta.position, tb.position),
                    target_length / source_length,
                    angle,
                );
            }
        }
        Ok(())
    }

    fn atom_candidates(
        &self,
        anchor: Anchor,
        id: u64,
        point: Point,
        consider: &mut impl FnMut(&[u64], &[u64], Point, Point, f32, f32),
    ) -> Result<(), &'static str> {
        let Attachment {
            doc,
            part,
            direction,
            radius,
            ..
        } = *self;
        let target = doc.atom(id).ok_or("The attachment atom is unavailable")?;
        let neighbors: Vec<_> = doc
            .bonds
            .iter()
            .filter_map(|b| {
                if b.a == id {
                    doc.atom(b.b)
                } else if b.b == id {
                    doc.atom(b.a)
                } else {
                    None
                }
            })
            .collect();
        let length = (!neighbors.is_empty()).then(|| {
            neighbors
                .iter()
                .map(|a| a.position.distance(target.position))
                .sum::<f32>()
                / neighbors.len() as f32
        });
        if length.is_some_and(|length| length < 0.001) {
            return Err("Choose an atom with nonzero bond lengths.");
        }
        for source in &part.atoms {
            if let Anchor::Atom(id) = anchor
                && source.id != id
            {
                continue;
            }
            // A coordination frame's metal adopts the drawing metal's identity.
            let shareable = if crate::joining::coordination_metal(source)
                && crate::joining::coordination_metal(target)
            {
                source.stereo.is_none()
                    && target.stereo.is_none()
                    && source.stereo_group.is_none()
                    && target.stereo_group.is_none()
                    && part.abbreviation(source.id).is_none()
                    && doc.abbreviation(id).is_none()
            } else {
                compatible(source, target)
                    && valence(part, source.id) + valence(doc, id) <= capacity(target)
            };
            if !shareable {
                continue;
            }
            let anchor_bond = part
                .bonds
                .iter()
                .find(|b| b.a == source.id || b.b == source.id);
            let Some(b) = anchor_bond else {
                consider(
                    &[source.id],
                    &[id],
                    source.position,
                    target.position,
                    1.,
                    0.,
                );
                continue;
            };
            let source_length = part
                .atom(b.a)
                .ok_or("The template bond has a missing atom")?
                .position
                .distance(
                    part.atom(b.b)
                        .ok_or("The template bond has a missing atom")?
                        .position,
                );
            if source_length < 0.001 {
                continue;
            }
            let rotations = if let Some(aim) = direction.filter(|p| p.distance(point) > radius) {
                // 15° steps, plus the rotation aiming the template exactly at
                // the pointer so a free drag is not quantized.
                let others = part.atoms.iter().filter(|a| a.id != source.id);
                let count = others.clone().count().max(1) as f32;
                let (x, y) = others.fold((0., 0.), |(x, y), a| {
                    (
                        x + a.position.x - source.position.x,
                        y + a.position.y - source.position.y,
                    )
                });
                let exact = (aim.y - target.position.y).atan2(aim.x - target.position.x)
                    - (y / count).atan2(x / count);
                (0..24)
                    .map(|step| step as f32 * std::f32::consts::TAU / 24.)
                    .chain([exact])
                    .collect()
            } else {
                shared_atom_rotations(doc, target, part, source)
            };
            for rotation in rotations {
                consider(
                    &[source.id],
                    &[id],
                    source.position,
                    target.position,
                    length.unwrap_or(source_length) / source_length,
                    rotation,
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod embedded_tests {
    #[test]
    fn the_embedded_templates_are_the_source_at_a_twentieth_of_its_size() {
        let source = include_bytes!("../../../assets/templates.json");
        let embedded = miniz_oxide::inflate::decompress_to_vec(super::BUNDLED_JSON).unwrap();
        assert!(embedded == source);
        assert!(super::BUNDLED_JSON.len() * 20 < source.len());
    }
}
