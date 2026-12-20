//! Temporary MS measurements live on the paper, outside the document and
//! its edit history. Pointer geometry stays in world space across pan and zoom.
use super::{
    Camera, Document, MoleculeCanvas, State, World, hit,
    isotope_envelope::Signal,
    layered::Frame,
    pick::{DRAG_SLOP_PX, HANDLE_PICK_PX, PICK_RADIUS_PX},
};
#[cfg(test)]
use iced::Point;
use iced::{Rectangle, mouse};
use reshiki::{palette::Color as Paint, scene::Primitive};
use reshiki_chemistry::{AtomFacts, isotopes::Ion};
use reshiki_model::ms_scissors::{self, Fragment, Molecule};
use std::{collections::HashMap, rc::Rc, sync::Arc};

const COLORS: [[u8; 3]; 6] = [
    [23, 102, 175],
    [183, 79, 22],
    [0, 126, 96],
    [127, 74, 175],
    [162, 55, 106],
    [118, 103, 10],
];

mod cards;
#[cfg(test)]
mod tests;

/// A finished measurement independent of the temporary canvas overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct FragmentReadout {
    pub ids: Vec<u64>,
    pub formula: String,
    pub kind: String,
    pub exact_mass: f64,
    /// Keep the radical mass and composition independent of the chosen adduct.
    pub atoms: Arc<[AtomFacts]>,
    pub signal: Result<Signal, String>,
}

#[derive(Clone, Copy, PartialEq)]
struct Line {
    a: World,
    b: World,
}

impl Line {
    /// A bond must cross the finite stroke. Passing through an atom alone
    /// shouldn't cut all of its incident bonds.
    fn crossing(self, bond: Self) -> Option<World> {
        let side =
            |a: World, b: World, p: World| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        let a = side(self.a, self.b, bond.a);
        let b = side(self.a, self.b, bond.b);
        if a * b >= 0. || side(bond.a, bond.b, self.a) * side(bond.a, bond.b, self.b) > 0. {
            return None;
        }
        Some(bond.a.lerp(bond.b, a / (a - b)))
    }

    fn across_bond(
        doc: &Document,
        p: World,
        camera: Camera,
        cache: &mut Option<Box<Analysis>>,
    ) -> Option<Self> {
        let index = hit::nearest_bond(doc, p, camera.world_len(PICK_RADIUS_PX))?;
        let bond = doc.bonds.get(index)?;
        let pair = (bond.a, bond.b);
        let analysis = cache.get_or_insert_with(|| Box::new(Analysis::new(doc)));
        let &(_, Self { a, b }) = analysis.bonds.iter().find(|(ids, _)| *ids == pair)?;
        let length = a.distance(b);
        if length == 0. {
            return None;
        }
        let mid = a.lerp(b, 0.5);
        let scale = (camera.world_len(23.) / length).min(0.65);
        let (dx, dy) = ((b.y - a.y) * scale, (a.x - b.x) * scale);
        // A click chooses one bond at any zoom. Stop each arm before the
        // next bond, leaving a full drag free to cut several at once.
        let trim = |end| {
            let mut half = Self { a: mid, b: end };
            for &(other, line) in &analysis.bonds {
                if other != pair
                    && let Some(at) = half.crossing(line)
                {
                    half.b = mid.lerp(at, 0.7);
                }
            }
            half.b
        };
        Some(Self {
            a: trim(mid.offset(dx, dy)),
            b: trim(mid.offset(-dx, -dy)),
        })
    }
}

struct Drag {
    before: Vec<Line>,
    press: World,
    adjusting: bool,
}

#[derive(Default)]
pub(super) struct Session {
    lines: Vec<Line>,
    drag: Option<Drag>,
    history: Vec<Vec<Line>>,
    redo: Vec<Vec<Line>>,
}

impl Session {
    pub(super) fn describe(
        &self,
        scene: &super::cache::SceneCache,
        paper: Rectangle,
        mut describe: impl FnMut(String, String, Rectangle),
    ) {
        use std::fmt::Write;
        if self.lines.is_empty() {
            return;
        }
        let Some(data) = &scene.scissors else { return };
        for card in &data.cards {
            let Some(piece) = data.pieces.get(card.index) else {
                continue;
            };
            let number = card.index + 1;
            let mut name = format!(
                "Fragment {number}, {}, {}, {:.6} Da.",
                piece.fragment.formula,
                piece.kind(),
                piece.fragment.exact_mass
            );
            match &piece.signal {
                Ok(signal) => {
                    if signal.ion != Ion::AsDrawn {
                        let _ = write!(name, " {} m/z {:.6}.", signal.ion, signal.mass);
                    }
                    name.push_str(" Isotope envelope.");
                    for peak in &*signal.peaks {
                        let _ = write!(
                            name,
                            " {} at {:.3}%.",
                            signal.value(peak.mass),
                            peak.relative
                        );
                    }
                }
                Err(problem) => {
                    let _ = write!(name, " {problem}");
                }
            }
            let area = card.rect + iced::Vector::new(paper.x, paper.y);
            describe(format!("ms-fragment-{number}"), name, area);
        }
    }

    fn handle(&self, point: World, camera: Camera) -> Option<(usize, World)> {
        self.lines.iter().enumerate().rev().find_map(|(i, line)| {
            let tolerance = camera.world_len(HANDLE_PICK_PX);
            if line.a.distance(point) <= tolerance {
                Some((i, line.b))
            } else if line.b.distance(point) <= tolerance {
                Some((i, line.a))
            } else {
                None
            }
        })
    }

    pub(super) fn cursor(&self, point: World, camera: Camera) -> mouse::Interaction {
        if self.drag.as_ref().is_some_and(|d| d.adjusting) {
            mouse::Interaction::Grabbing
        } else if !self.dragging() && self.handle(point, camera).is_some() {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::Crosshair
        }
    }

    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(super) fn start(&mut self, point: World, camera: Camera, add: bool) {
        let before = self.lines.clone();
        let handle = self.handle(point, camera).filter(|_| !add);
        let a = if let Some((index, fixed)) = handle {
            self.lines.remove(index);
            fixed
        } else {
            if !add {
                self.lines.clear();
            }
            point
        };
        self.lines.push(Line { a, b: point });
        self.drag = Some(Drag {
            before,
            press: point,
            adjusting: handle.is_some(),
        });
    }

    pub(super) fn track(&mut self, end: World) {
        if let Some(line) = self.lines.last_mut() {
            line.b = end;
        }
    }

    pub(super) fn finish(
        &mut self,
        doc: &Document,
        camera: Camera,
        point: Option<World>,
        cache: &mut Option<Box<Analysis>>,
    ) -> bool {
        let Some(end) = point else {
            self.cancel();
            return false;
        };
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if drag.press.distance(end) < camera.world_len(DRAG_SLOP_PX) {
            if drag.adjusting {
                self.lines = drag.before;
                return false;
            }
            self.lines.pop();
            self.lines
                .extend(Line::across_bond(doc, end, camera, cache));
        } else {
            self.track(end);
        }
        if self.lines != drag.before {
            self.history.push(drag.before);
            self.redo.clear();
        }
        true
    }

    pub(super) fn cancel(&mut self) {
        if let Some(drag) = self.drag.take() {
            self.lines = drag.before;
        }
    }

    pub(super) fn clear(&mut self) {
        self.cancel();
        if !self.lines.is_empty() {
            self.history.push(std::mem::take(&mut self.lines));
            self.redo.clear();
        }
    }

    pub(super) fn step_history(&mut self, redo: bool) -> bool {
        if self.dragging() {
            self.cancel();
            return false;
        }
        let (from, to) = if redo {
            (&mut self.redo, &mut self.history)
        } else {
            (&mut self.history, &mut self.redo)
        };
        let Some(next) = from.pop() else { return false };
        to.push(std::mem::replace(&mut self.lines, next));
        true
    }

    pub(super) fn readouts(
        &self,
        doc: &Document,
        cache: &mut Option<Box<Analysis>>,
        ion: Ion,
    ) -> Vec<FragmentReadout> {
        if self.lines.is_empty() {
            return vec![];
        }
        // Button-up can change the final endpoint before the next redraw.
        let analysis = cache.get_or_insert_with(|| Box::new(Analysis::new(doc)));
        analysis.refresh(doc, &self.lines, ion);
        analysis
            .pieces
            .iter()
            .map(|piece| FragmentReadout {
                ids: piece.fragment.ids.clone(),
                formula: piece.fragment.formula.clone(),
                kind: piece.kind(),
                exact_mass: piece.fragment.exact_mass,
                atoms: piece.fragment.atoms.clone().into(),
                signal: piece.signal.clone(),
            })
            .collect()
    }
}

type Bond = (u64, u64);

struct Piece {
    fragment: Fragment,
    signal: Result<Signal, String>,
    points: Vec<World>,
    bonds: Vec<Line>,
}

impl Piece {
    fn kind(&self) -> String {
        match (self.fragment.radicals, self.fragment.charge) {
            (0, 0) => "Neutral".to_owned(),
            (0, _) => "Ion".to_owned(),
            (1, 0) => "Radical".to_owned(),
            (1, _) => "Radical ion".to_owned(),
            (2, 0) => "Diradical".to_owned(),
            (2, _) => "Diradical ion".to_owned(),
            (n, _) => format!("{n} radical e⁻"),
        }
    }
}

/// Rebuilt along with the scene when the drawing changes. Moving the
/// pointer within one set of cuts never repeats the chemistry calculation.
pub(super) struct Analysis {
    points: HashMap<u64, World>,
    obstacles: Vec<(World, World)>,
    bonds: Vec<(Bond, Line)>,
    molecules: Vec<Molecule>,
    cuts: Vec<Bond>,
    ion: Ion,
    hits: Vec<World>,
    ink: Option<Rc<[Primitive]>>,
    cards: Vec<cards::Card>,
    pieces: Vec<Piece>,
    notices: Vec<String>,
}

impl Analysis {
    fn new(doc: &Document) -> Self {
        let drawn = doc.abbreviation_render_copy();
        let cells = reshiki::scene::table::Layout::new(&drawn);
        let points: HashMap<_, _> = drawn
            .atoms
            .iter()
            .filter(|a| drawn.atom_drawn(a.id))
            .map(|a| (a.id, a.position))
            .collect();
        let bonds = drawn
            .bonds
            .iter()
            .zip(&doc.bonds)
            .filter_map(|(bond, original)| {
                if !drawn.bond_drawn(bond.a, bond.b) {
                    return None;
                }
                let a = points.get(&bond.a)?;
                let b = points.get(&bond.b)?;
                let (a, b) = cells.segment(bond.a, *a, *b)?;
                // A condensed group's exit is drawn at its anchor. The cut
                // still belongs to the actual chemical bond at the exit.
                Some(((original.a, original.b), Line { a, b }))
            })
            .collect();
        let ids: Vec<_> = drawn
            .atoms
            .iter()
            .filter(|a| points.contains_key(&a.id))
            .map(|a| vec![a.id])
            .chain(drawn.annotations.iter().map(|a| vec![a.id]))
            .collect();
        let obstacles = reshiki::scene::selections_bounds(&drawn, &ids)
            .into_iter()
            .flatten()
            .collect();
        Self {
            points,
            obstacles,
            bonds,
            molecules: vec![],
            cuts: vec![],
            ion: Ion::AsDrawn,
            hits: vec![],
            ink: None,
            cards: vec![],
            pieces: vec![],
            notices: vec![],
        }
    }

    fn refresh(&mut self, doc: &Document, lines: &[Line], ion: Ion) {
        let (cuts, hits): (Vec<_>, Vec<_>) = self
            .bonds
            .iter()
            .filter_map(|&(pair, bond)| {
                let at = lines.iter().find_map(|line| line.crossing(bond))?;
                Some((pair, at))
            })
            .unzip();
        self.hits = hits;
        if cuts == self.cuts && ion == self.ion {
            return;
        }
        self.ion = ion;
        self.cuts = cuts;
        self.cards.clear();
        self.ink = None;
        self.pieces.clear();
        self.notices.clear();
        // Only molecules actually crossed by a line contribute results.
        let mut groups = Vec::<(usize, Vec<Bond>)>::new();
        for &(a, b) in &self.cuts {
            let index = if let Some(i) = self.molecules.iter().position(|m| m.ids().contains(&a)) {
                i
            } else {
                match ms_scissors::prepare(doc, a) {
                    Ok(m) => {
                        self.molecules.push(m);
                        self.molecules.len() - 1
                    }
                    Err(error) => {
                        if !self.notices.contains(&error) {
                            self.notices.push(error);
                        }
                        continue;
                    }
                }
            };
            if let Some((_, pairs)) = groups.iter_mut().find(|(i, _)| *i == index) {
                pairs.push((a, b));
            } else {
                groups.push((index, vec![(a, b)]));
            }
        }
        for (index, pairs) in groups {
            let Some(parent) = self.molecules.get(index) else {
                continue;
            };
            if let Some(notice) = parent.notice()
                && !self.notices.iter().any(|s| s == notice)
            {
                self.notices.push(notice.to_owned());
            }
            match parent.fragments(&pairs) {
                Ok(parts) => self.pieces.extend(parts.into_iter().map(|fragment| {
                    Piece {
                        points: fragment
                            .ids
                            .iter()
                            .filter_map(|id| self.points.get(id).copied())
                            .collect(),
                        bonds: vec![],
                        signal: Signal::measure(ion, &fragment.atoms, fragment.exact_mass),
                        fragment,
                    }
                })),
                Err(error) => self.notices.push(error),
            }
        }
        if self.pieces.is_empty() {
            return;
        }

        // Reuse the editor's own bond and label geometry. Only this temporary
        // scene gets the card colours, so exports and the document stay intact.
        let owners: HashMap<_, _> = self
            .pieces
            .iter()
            .enumerate()
            .flat_map(|(index, p)| p.fragment.ids.iter().map(move |&id| (id, index)))
            .collect();
        let mut preview = doc.clone();
        let tints: Vec<_> = COLORS
            .iter()
            .cycle()
            .take(self.pieces.len())
            .map(|&rgb| Paint::Custom(doc.canvas_theme.color(rgb)))
            .collect();
        let tint = |id| owners.get(&id).and_then(|&i| tints.get(i)).copied();
        let text = doc.drawing_style.text_style();
        for atom in &mut preview.atoms {
            if let Some(color) = tint(atom.id) {
                atom.text_style.get_or_insert_with(|| text.clone()).color = color;
                atom.display.color_override = true;
            }
        }
        for group in &mut preview.abbreviations {
            if let Some(color) = tint(group.anchor) {
                group.label_style.get_or_insert_with(|| text.clone()).color = color;
                group.label_color_override = true;
            }
        }
        for bond in &mut preview.bonds {
            if let Some(color) = tint(bond.a)
                && owners.get(&bond.a) == owners.get(&bond.b)
                && !self.cuts.contains(&(bond.a, bond.b))
            {
                bond.color = color;
            }
        }
        for &((a, b), line) in &self.bonds {
            if let Some(&i) = owners.get(&a)
                && owners.get(&b) == Some(&i)
                && !self.cuts.contains(&(a, b))
                && let Some(piece) = self.pieces.get_mut(i)
            {
                piece.bonds.push(line);
            }
        }
        self.ink = Some(reshiki::scene::primitives(&preview).into());
    }
}

impl MoleculeCanvas<'_> {
    pub(super) fn scissors_preview(&self, state: &State) -> Option<Rc<[Primitive]>> {
        if self.tool != super::Tool::MsScissors || state.scissors.lines.is_empty() {
            return None;
        }
        let mut scene = state.scene.borrow_mut();
        let analysis = scene
            .scissors
            .get_or_insert_with(|| Box::new(Analysis::new(self.doc)));
        analysis.refresh(self.doc, &state.scissors.lines, self.ms_ion);
        analysis.ink.clone()
    }

    pub(super) fn draw_scissors(
        &self,
        state: &State,
        frame: &mut Frame<'_>,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) {
        let session = &state.scissors;
        if session.lines.is_empty() {
            return;
        }
        let mut scene = state.scene.borrow_mut();
        let Some(analysis) = scene.scissors.as_mut() else {
            return;
        };
        let screen = |at| self.camera.screen(at, bounds);
        // Only the callouts move when the inspector covers part of the paper.
        let mut visible = bounds.size();
        visible.width = (visible.width - self.inspector_overlay_width).max(0.);
        analysis.cards = cards::draw(
            frame,
            analysis,
            &session.lines,
            screen,
            visible,
            cursor.position_in(bounds),
            self.ms_label_threshold,
        );
    }
}
