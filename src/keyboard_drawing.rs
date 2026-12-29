//! A keyboard drawing hotspot, independent of pointer hover and selection.
use crate::{
    bonds::BondPreset,
    document::{Document, Point},
    templates,
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Blank(Point),
    Atom(u64),
    Bond(u64, u64),
}

impl Target {
    pub fn point(self, doc: &Document) -> Option<Point> {
        match self {
            Self::Blank(point) => Some(point),
            Self::Atom(id) => doc.atom(id).map(|atom| atom.position),
            Self::Bond(a, b) => doc
                .bonds
                .iter()
                .any(|bond| bond.connects(a, b))
                .then(|| doc.atom(a).zip(doc.atom(b)))
                .flatten()
                .map(|(a, b)| {
                    Point::new(
                        (a.position.x + b.position.x) / 2.,
                        (a.position.y + b.position.y) / 2.,
                    )
                }),
        }
    }

    pub fn atoms(self) -> Vec<u64> {
        match self {
            Self::Blank(_) => vec![],
            Self::Atom(id) => vec![id],
            Self::Bond(a, b) => vec![a, b],
        }
    }

    fn identity(self) -> (u8, u64, u64) {
        match self {
            Self::Blank(_) => (0, 0, 0),
            Self::Atom(id) => (1, id, id),
            Self::Bond(a, b) => (2, a.min(b), a.max(b)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub fn from_delta(x: f32, y: f32) -> Option<Self> {
        if x.abs() > y.abs() {
            Some(if x < 0. { Self::Left } else { Self::Right })
        } else if y != 0. {
            Some(if y < 0. { Self::Up } else { Self::Down })
        } else {
            None
        }
    }

    fn vector(self) -> (f32, f32) {
        match self {
            Self::Left => (-1., 0.),
            Self::Right => (1., 0.),
            Self::Up => (0., -1.),
            Self::Down => (0., 1.),
        }
    }
}

fn visible_atom(doc: &Document, id: u64) -> bool {
    doc.atom(id).is_some_and(|atom| atom.centroid.is_empty())
        && !crate::models3d::hides(doc, id)
        && !doc
            .abbreviations
            .iter()
            .any(|group| group.anchor != id && group.members.contains(&id))
}

fn hotspots(doc: &Document) -> Vec<Target> {
    let hidden: HashSet<_> = doc
        .abbreviations
        .iter()
        .flat_map(|group| {
            group
                .members
                .iter()
                .copied()
                .filter(move |id| *id != group.anchor)
        })
        .collect();
    let visible: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|atom| {
            atom.centroid.is_empty()
                && !hidden.contains(&atom.id)
                && !crate::models3d::hides(doc, atom.id)
        })
        .map(|atom| atom.id)
        .collect();
    doc.atoms
        .iter()
        .filter(|atom| visible.contains(&atom.id))
        .map(|atom| Target::Atom(atom.id))
        .chain(doc.bonds.iter().filter_map(|bond| {
            (visible.contains(&bond.a) && visible.contains(&bond.b))
                .then_some(Target::Bond(bond.a.min(bond.b), bond.a.max(bond.b)))
        }))
        .collect()
}

fn position(target: Target, points: &HashMap<u64, Point>) -> Option<Point> {
    match target {
        Target::Atom(id) => points.get(&id).copied(),
        Target::Bond(a, b) => points
            .get(&a)
            .zip(points.get(&b))
            .map(|(a, b)| Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.)),
        Target::Blank(point) => Some(point),
    }
}

fn connected(current: Target, candidate: Target) -> bool {
    match (current, candidate) {
        (Target::Atom(id), Target::Bond(a, b)) | (Target::Bond(a, b), Target::Atom(id)) => {
            id == a || id == b
        }
        (Target::Bond(a, b), Target::Bond(c, d)) => a == c || a == d || b == c || b == d,
        _ => false,
    }
}

/// Arrows traverse atom → bond → atom. Shift skips the intermediate kind.
/// Connected candidates win; otherwise navigation can reach another fragment.
/// IDs break geometric ties so document storage order does not affect navigation.
pub fn navigate(
    doc: &Document,
    current: Target,
    direction: Direction,
    same_kind: bool,
) -> Option<Target> {
    let origin = current.point(doc)?;
    let (axis_x, axis_y) = direction.vector();
    let points: HashMap<_, _> = doc
        .atoms
        .iter()
        .map(|atom| (atom.id, atom.position))
        .collect();
    let neighbor_atoms: HashSet<_> = match current {
        Target::Atom(id) if same_kind => doc
            .bonds
            .iter()
            .filter_map(|bond| {
                if bond.a == id {
                    Some(bond.b)
                } else if bond.b == id {
                    Some(bond.a)
                } else {
                    None
                }
            })
            .collect(),
        _ => HashSet::new(),
    };
    let mut candidates: Vec<_> = hotspots(doc)
        .into_iter()
        .filter(|candidate| {
            if candidate.identity() == current.identity() {
                return false;
            }
            match current {
                Target::Blank(_) => matches!(candidate, Target::Atom(_)),
                Target::Atom(_) => matches!(candidate, Target::Atom(_)) == same_kind,
                Target::Bond(_, _) => matches!(candidate, Target::Bond(_, _)) == same_kind,
            }
        })
        .filter_map(|candidate| {
            let point = position(candidate, &points)?;
            let dx = point.x - origin.x;
            let dy = point.y - origin.y;
            let forward = dx * axis_x + dy * axis_y;
            if forward <= 0.001 || !forward.is_finite() {
                return None;
            }
            let sideways = (dx * axis_y - dy * axis_x).abs();
            let distance = dx.hypot(dy);
            let score = distance * (1. + 2. * sideways / forward);
            let adjacent = connected(current, candidate)
                || matches!(candidate, Target::Atom(id) if neighbor_atoms.contains(&id));
            score
                .is_finite()
                .then_some((!adjacent, score, candidate.identity(), candidate))
        })
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    candidates.first().map(|candidate| candidate.3)
}

#[derive(Debug, Clone, Copy)]
struct Snapshot {
    target: Target,
    position: Point,
    marked: Option<u64>,
    // Only uninterrupted keyboard growth may reconnect to this atom.
    chain_start: Option<u64>,
}

/// Session-only state. Its history mirrors document commits, including edits
/// made outside keyboard mode, so Undo never leaves a deleted active atom.
pub struct State {
    enabled: bool,
    suspended: bool,
    initialized: bool,
    shown: bool,
    automatic_blank: bool,
    pointer: Option<Point>,
    pointer_owned: bool,
    /// The pointer chose this target and no key has used it since. Unlike
    /// `pointer_owned`, this outlasts the pointer, as a lifted finger.
    pointed: bool,
    epoch: u64,
    current: Snapshot,
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            enabled: true,
            suspended: false,
            initialized: false,
            shown: false,
            automatic_blank: false,
            pointer: None,
            pointer_owned: false,
            pointed: false,
            epoch: 0,
            current: Snapshot {
                target: Target::Blank(Point::default()),
                position: Point::default(),
                marked: None,
                chain_start: None,
            },
            undo: VecDeque::new(),
            redo: VecDeque::new(),
        }
    }
}

impl State {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn active(&self) -> bool {
        self.enabled && !self.suspended
    }
    pub fn target(&self) -> Target {
        self.current.target
    }
    pub fn chain_start(&self, tip: u64) -> Option<u64> {
        self.current
            .chain_start
            .filter(|_| self.target() == Target::Atom(tip))
    }

    pub fn set_chain_start(&mut self, start: Option<u64>) {
        // An explicit [ mark hands closure to the user until ] or Escape.
        if self.current.marked.is_none() {
            self.current.chain_start = start;
        }
    }

    pub fn marked(&self) -> Option<u64> {
        self.current.marked
    }

    /// The active drawing point, whether or not its marker is shown yet.
    pub fn point(&self, doc: &Document) -> Option<Point> {
        self.active().then(|| {
            self.current
                .target
                .point(doc)
                .unwrap_or(self.current.position)
        })
    }

    pub fn marker_point(&self, doc: &Document) -> Option<Point> {
        self.point(doc).filter(|_| self.shown)
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn pointed(&self) -> bool {
        self.pointed
    }

    pub fn active_label(&self, doc: &Document) -> String {
        match self.current.target {
            Target::Blank(_) => "Empty drawing position".into(),
            Target::Atom(id) => doc
                .atom(id)
                .map(|atom| {
                    if let Some(group) = doc.abbreviation(id) {
                        format!("{} group at atom {id}", group.label)
                    } else {
                        format!("{} atom {id}", atom.element)
                    }
                })
                .unwrap_or_else(|| "Empty drawing position".into()),
            Target::Bond(a, b) => doc
                .bonds
                .iter()
                .find(|bond| bond.connects(a, b))
                .map(|bond| {
                    crate::bonds::BondPreset::of(bond).map_or_else(
                        || format!("Bond {a}–{b}"),
                        |preset| format!("{preset} bond {a}–{b}"),
                    )
                })
                .unwrap_or_else(|| "Empty drawing position".into()),
        }
    }

    pub fn hint() -> &'static str {
        "Mouse or arrows: choose hotspot · Shift+arrows: skip · 0: turn or long bond · 1: zigzag · comma: branch · Enter: label · [: mark · ]: connect · F8: off for arrow nudging"
    }

    fn check_epoch(&mut self, epoch: u64) {
        if self.epoch != epoch {
            let enabled = self.enabled;
            *self = Self {
                epoch,
                enabled,
                ..Self::default()
            };
        }
    }

    pub fn enter(&mut self, doc: &Document, selected: &[u64], center: Point, epoch: u64) {
        self.enabled = true;
        // Without a selection, go on from this drawing's last target.
        if !selected.is_empty() {
            self.initialized = false;
        }
        self.ensure_target(doc, selected, center, epoch);
    }

    /// Initialize newly opened documents and resume after a tool change while
    /// retaining the user's explicit F8 preference. Automatic targets stay
    /// hidden until pointer or keyboard interaction.
    pub fn ensure_target(&mut self, doc: &Document, selected: &[u64], center: Point, epoch: u64) {
        self.check_epoch(epoch);
        if self.initialized && !self.suspended && !self.automatic_blank {
            self.reconcile(doc, epoch);
            return;
        }
        self.suspended = false;
        let selected_target = match selected {
            [id] if visible_atom(doc, *id) => Some(Target::Atom(*id)),
            [a, b]
                if Target::Bond(*a, *b).point(doc).is_some()
                    && visible_atom(doc, *a)
                    && visible_atom(doc, *b) =>
            {
                Some(Target::Bond((*a).min(*b), (*a).max(*b)))
            }
            _ => None,
        };
        let shown = self.shown || selected_target.is_some();
        let target = selected_target
            .or_else(|| {
                let points: HashMap<_, _> = doc
                    .atoms
                    .iter()
                    .map(|atom| (atom.id, atom.position))
                    .collect();
                hotspots(doc).into_iter().min_by(|a, b| {
                    let distance = |target: Target| {
                        position(target, &points)
                            .map_or(f32::INFINITY, |point| point.distance(center))
                    };
                    distance(*a)
                        .total_cmp(&distance(*b))
                        .then(a.identity().cmp(&b.identity()))
                })
            })
            .unwrap_or(Target::Blank(center));
        self.set_target(target, doc);
        self.shown = shown;
        self.automatic_blank = matches!(target, Target::Blank(_));
    }

    /// Molecular keyboard shortcuts are suspended while a pointer drawing
    /// tool is in use. Returning to selection resolves a fresh target.
    pub fn suspend(&mut self) {
        self.suspended = true;
        self.initialized = false;
        self.shown = false;
        self.automatic_blank = false;
        self.current.target = Target::Blank(self.current.position);
        self.current.marked = None;
        self.current.chain_start = None;
        self.pointer = None;
        self.pointer_owned = false;
    }

    pub fn leave(&mut self) {
        self.set_enabled(false);
    }

    /// Turn drawing on or off, keeping this drawing's target and mark.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.pointer_owned = false;
        self.current.chain_start = None;
    }

    pub fn set_target(&mut self, target: Target, doc: &Document) {
        self.show_target();
        self.pointer_owned = false;
        self.initialized = true;
        self.automatic_blank = false;
        self.current.chain_start = None;
        self.current.target = target;
        if let Some(position) = target.point(doc) {
            self.current.position = position;
        }
    }

    pub fn show_target(&mut self) {
        self.shown = true;
        self.pointed = false;
    }

    /// Only new pointer coordinates transfer ownership from the keyboard.
    /// A click may force the transfer even when the pointer stayed still.
    pub fn pointer_target(
        &mut self,
        point: Point,
        target: Target,
        doc: &Document,
        clicked: bool,
    ) -> bool {
        if !clicked && self.pointer == Some(point) {
            return false;
        }
        self.pointer = Some(point);
        // Small movements within the active atom do not start a new chain.
        if !clicked && target == self.current.target && self.current.chain_start.is_some() {
            return false;
        }
        self.set_target(target, doc);
        self.pointer_owned = true;
        self.pointed = true;
        true
    }

    /// Wheel navigation changes the drawing point or picking radius beneath
    /// a stationary pointer, but cannot take a keyboard/edit-owned target.
    pub fn camera_target(&mut self, point: Point, target: Target, doc: &Document) -> bool {
        self.pointer_owned && self.pointer_target(point, target, doc, true)
    }

    /// Reproject the last physical pointer even when a keyboard-owned target
    /// stays put. A later genuine move can return to its former world point.
    /// Returns whether the camera should also retarget pointer-owned hover.
    pub fn camera_pointer(&mut self, point: Point) -> bool {
        if self.pointer.is_some() {
            self.pointer = Some(point);
        }
        self.pointer_owned
    }

    pub fn pointer_left(&mut self) {
        self.pointer = None;
        self.pointer_owned = false;
    }

    pub fn mark(&mut self, id: u64) {
        self.show_target();
        self.current.chain_start = None;
        self.current.marked = Some(id);
    }
    pub fn clear_mark(&mut self) {
        self.current.marked = None;
        self.current.chain_start = None;
    }

    pub fn move_target(&mut self, doc: &Document, direction: Direction, same_kind: bool) -> bool {
        self.show_target();
        self.pointer_owned = false;
        if let Some(target) = navigate(doc, self.current.target, direction, same_kind) {
            self.set_target(target, doc);
            true
        } else {
            false
        }
    }

    pub fn reconcile(&mut self, doc: &Document, epoch: u64) {
        self.check_epoch(epoch);
        let valid = match self.current.target {
            Target::Blank(_) => true,
            Target::Atom(id) => visible_atom(doc, id),
            Target::Bond(a, b) => {
                visible_atom(doc, a)
                    && visible_atom(doc, b)
                    && self.current.target.point(doc).is_some()
            }
        };
        if !valid {
            self.current.chain_start = None;
            self.current.target = Target::Blank(self.current.position);
        }
        if let Some(position) = self.current.target.point(doc) {
            self.current.position = position;
        }
        self.current.marked = self.current.marked.filter(|id| visible_atom(doc, *id));
    }

    pub fn record(&mut self, before: &Document, after: &Document, epoch: u64, continuing: bool) {
        self.check_epoch(epoch);
        if before == after {
            return;
        }
        self.pointer_owned = false;
        // Capture pre-edit positions while deleted or moved atoms still exist.
        if let Some(position) = self.current.target.point(before) {
            self.current.position = position;
        }
        if !continuing || self.undo.is_empty() {
            self.undo.push_back(self.current);
            if self.undo.len() > 100 {
                let _ = self.undo.pop_front();
            }
        }
        self.redo.clear();
        // The atom-key handler resumes growth after a successful step or
        // relabel. All other document changes end it.
        self.current.chain_start = None;
        self.reconcile(after, epoch);
    }

    pub fn restore(&mut self, redo: bool, doc: &Document, epoch: u64) {
        self.check_epoch(epoch);
        self.pointer_owned = false;
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some(snapshot) = source.pop_back() {
            destination.push_back(self.current);
            self.current = snapshot;
            self.automatic_blank = false;
        }
        self.reconcile(doc, epoch);
    }
}

/// Close a graph edge without moving or merging either atom. Keep chemistry
/// checks stricter than an ordinary pointer-drawn single bond.
pub fn connect_atoms(source: &Document, a: u64, b: u64) -> Result<Document, String> {
    source.validate()?;
    if a == b {
        return Err("Choose a different atom to connect".into());
    }
    if source.bonds.iter().any(|bond| bond.connects(a, b)) {
        return Err("These atoms already have a bond".into());
    }
    if [a, b]
        .iter()
        .filter_map(|id| source.atom(*id))
        .any(crate::joining::coordination_metal)
    {
        const NOTICE: &str = "Ordinary Connect adds a covalent bond. Mark the donor and use Coordinate } for a donor→metal contact with retained hydrogens and charge.";
        return Err(NOTICE.into());
    }
    for id in [a, b] {
        let atom = source
            .atom(id)
            .ok_or("The marked or active atom is no longer available")?;
        if !atom.centroid.is_empty()
            || source
                .abbreviations
                .iter()
                .any(|group| group.members.contains(&id))
        {
            return Err("Expand the group before connecting its atoms".into());
        }
        if atom.stereo.is_some()
            || atom.no_implicit
            || atom.explicit_h != 0
            || templates::valence(source, id)
                .saturating_add(2 * u32::from(atom.radical_electrons) + 2)
                > templates::capacity(atom)
        {
            return Err(
                "This atom has no available valence; edit its hydrogens or stereochemistry first"
                    .into(),
            );
        }
    }
    let start = source.atom(a).ok_or("Missing marked atom")?.position;
    let end = source.atom(b).ok_or("Missing active atom")?.position;
    if start.distance(end) < 0.001 {
        return Err("The atoms overlap; choose another endpoint".into());
    }
    let mut candidate = source.clone();
    candidate.invalidate_chemistry(&[a, b]);
    BondPreset::Single.place(&mut candidate, a, b);
    candidate.reconcile_molecule_groups();
    crate::reactions::reconcile(&mut candidate)?;
    candidate.validate()?;
    Ok(candidate)
}

#[cfg(test)]
mod tests;
