//! Mechanism annotations use the same mark placement and arrow anchors as the editor.
use super::Sketch;
use crate::{
    arrow_anchors::{self, Pick},
    arrows::{ArrowStyle, Preset},
    atom_labels::Carbons,
    document::{Document, Point},
    graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle},
    scientific::{AtomMark, Drawing, MarkKind, SymbolKind},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

mod schema;
pub use schema::mechanism_schema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    fn at(Point { x, y }: Point) -> Self {
        // At a diagonal snap, choose the next side clockwise.
        if x >= -y && x > y {
            Self::Right
        } else if y >= x && y > -x {
            Self::Bottom
        } else if x <= -y && x < y {
            Self::Left
        } else {
            Self::Top
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LonePairs {
    Count(u8),
    Sides(Vec<Side>),
}

impl LonePairs {
    pub(crate) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Count(0..=4) => Ok(()),
            Self::Sides(sides)
                if sides.len() <= 4
                    && sides.iter().collect::<HashSet<_>>().len() == sides.len() =>
            {
                Ok(())
            }
            _ => Err("Use 0–4 lone pairs or a list of distinct sides".into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartialCharge {
    #[serde(rename = "+")]
    Positive,
    #[serde(rename = "-")]
    Negative,
    #[serde(rename = "none")]
    Clear,
}

fn is_pair(mark: &AtomMark) -> bool {
    matches!(mark.kind, MarkKind::LonePair | MarkKind::LonePairBar)
}

/// Update the specified marks on a candidate drawing. Keep the IDs of retained
/// pairs so their arrows stay attached. Zero pairs or an empty list clears them.
pub(crate) fn place_marks(
    doc: &mut Document,
    atom: u64,
    lone_pairs: Option<&LonePairs>,
    partial: Option<PartialCharge>,
    show_carbon: Option<bool>,
) -> Result<(), String> {
    let owner = doc.atom_mut(atom).ok_or("Unknown mark atom")?;
    let carbons = owner.display.carbons;
    let mark_count = owner.marks.len();
    if let Some(show) = show_carbon {
        if show && owner.element != "C" {
            return Err("show_carbon requires a carbon atom".into());
        }
        owner.display.carbons = show.then_some(Carbons::All);
    }
    let start = owner.position;
    let mut missing = match lone_pairs {
        Some(LonePairs::Count(n)) => vec![None; usize::from(*n)],
        Some(LonePairs::Sides(sides)) => sides.iter().copied().map(Some).collect(),
        None => Vec::new(),
    };
    let mut missing_partial = partial.filter(|p| *p != PartialCharge::Clear);
    owner.marks.retain(|mark| {
        if lone_pairs.is_some() && is_pair(mark) {
            let Some(index) = missing
                .iter()
                .position(|side| side.is_none_or(|s| s == Side::at(mark.offset)))
            else {
                return false;
            };
            missing.remove(index);
        }
        if partial.is_some() {
            // Keep the first matching mark, including its manually placed offset.
            let sign = match mark.kind {
                MarkKind::PartialPositive => PartialCharge::Positive,
                MarkKind::PartialNegative => PartialCharge::Negative,
                _ => return true,
            };
            return missing_partial.take_if(|p| *p == sign).is_some();
        }
        true
    });
    if owner.marks.len() == mark_count
        && owner.display.carbons == carbons
        && missing.is_empty()
        && missing_partial.is_none()
    {
        return Ok(());
    }

    let mut place = |kind, side| {
        // A click uses the automatic placement. Drag in the requested
        // direction for an explicit side and let the editor fit the offset.
        let end = match side {
            None => start,
            Some(Side::Top) => start.offset(0., -5.),
            Some(Side::Right) => start.offset(5., 0.),
            Some(Side::Bottom) => start.offset(0., 5.),
            Some(Side::Left) => start.offset(-5., 0.),
        };
        let drawing = Drawing {
            kind: GraphicKind::Symbol(kind),
            style: Default::default(),
            phase: Default::default(),
            flipped: false,
            attach: true,
            snap_orbitals: false,
        };
        if drawing.place(doc, start, end, false, 1.)? != atom {
            return Err("A mark needs a visible, unambiguous atom position".to_owned());
        }
        if let Some(side) = side {
            lone_pair_pick(doc, atom, side)?;
        }
        Ok(())
    };
    for side in missing {
        place(SymbolKind::LonePair, side)?;
    }
    match missing_partial {
        Some(PartialCharge::Positive) => place(SymbolKind::PartialPositive, None)?,
        Some(PartialCharge::Negative) => place(SymbolKind::PartialNegative, None)?,
        _ => {}
    }
    if !doc.arrows.is_empty() {
        arrow_anchors::reconcile(doc);
    }
    Ok(())
}

pub(crate) fn lone_pair_pick(doc: &Document, atom: u64, side: Side) -> Result<Pick, String> {
    let mut matches = doc
        .atom(atom)
        .ok_or("Unknown lone pair atom")?
        .marks
        .iter()
        .filter(|mark| is_pair(mark) && side == Side::at(mark.offset));
    let mark = matches.next().ok_or("No lone pair on the requested side")?;
    if matches.next().is_some() {
        return Err("More than one lone pair on the requested side".into());
    }
    Ok(Pick::LonePair {
        atom,
        mark: mark.clone(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MechanismKind {
    Curved,
    Fishhook,
}

pub(crate) fn add_mechanism_arrow(
    doc: &mut Document,
    kind: MechanismKind,
    from: Pick,
    to: Pick,
) -> Result<u64, String> {
    let preset = match kind {
        MechanismKind::Curved => Preset::Curved,
        MechanismKind::Fishhook => Preset::Fishhook,
    };
    let style = ArrowStyle {
        width_pt: doc.drawing_style.line_width_pt,
        ..ArrowStyle::preset(preset)
    };
    arrow_anchors::create(doc, &from, &to, preset, style)
}

/// References are indices into the authored arrays, never generated objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Endpoint {
    Atom(usize),
    Bond(usize),
    LonePair { atom: usize, side: Side },
}

impl Endpoint {
    fn validate(self, sketch: &Sketch) -> Result<(), String> {
        match self {
            Self::Atom(i) if i < sketch.atoms.len() => Ok(()),
            Self::Bond(i) if i < sketch.bonds.len() => Ok(()),
            Self::LonePair { atom, side } => {
                match sketch.atoms.get(atom).and_then(|a| a.lone_pairs.as_ref()) {
                    Some(LonePairs::Count(n)) if *n > 0 => Ok(()),
                    Some(LonePairs::Sides(sides)) if sides.contains(&side) => Ok(()),
                    _ => Err("Declare the arrow's lone pair on its atom".into()),
                }
            }
            _ => Err("Unknown diagram arrow atom or bond index".into()),
        }
    }

    fn pick(self, doc: &Document) -> Result<Pick, String> {
        match self {
            Self::Atom(i) => Ok(Pick::Atom(i as u64 + 1)),
            Self::Bond(i) => {
                let bond = doc.bonds.get(i).ok_or("Unknown diagram arrow bond")?;
                Ok(Pick::Bond {
                    a: bond.a.min(bond.b),
                    b: bond.a.max(bond.b),
                    fraction: 0.5,
                })
            }
            Self::LonePair { atom, side } => lone_pair_pick(doc, atom as u64 + 1, side),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Arrow {
    Forward {
        start: Point,
        end: Point,
    },
    Mechanism {
        kind: MechanismKind,
        from: Endpoint,
        to: Endpoint,
    },
}

fn bounded(p: Point) -> bool {
    p.x.abs() <= 50. && p.y.abs() <= 50.
}

impl Arrow {
    pub(super) fn validate(&self, sketch: &Sketch) -> Result<(), String> {
        match *self {
            Self::Forward { start, end } => {
                if !bounded(start) || !bounded(end) || start.distance(end) < 0.5 {
                    return Err("Invalid diagram reaction arrow".into());
                }
            }
            Self::Mechanism { from, to, .. } => {
                from.validate(sketch)?;
                to.validate(sketch)?;
                if from == to {
                    return Err("Choose different arrow endpoints".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn append(
        &self,
        doc: &mut Document,
        point: impl Fn(Point) -> Point,
    ) -> Result<(), String> {
        match *self {
            Self::Forward { start, end } => doc.arrows.push(crate::document::Arrow {
                style: None,
                ..crate::document::Arrow::new(
                    doc.next_id(),
                    point(start),
                    point(end),
                    Preset::Forward,
                    ArrowStyle::default(),
                )
            }),
            Self::Mechanism { kind, from, to } => {
                let (from, to) = (from.pick(doc)?, to.pick(doc)?);
                add_mechanism_arrow(doc, kind, from, to)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Bracket {
    Atoms {
        atoms: Vec<usize>,
        superscript: String,
    },
    Rectangle {
        start: Point,
        end: Point,
        superscript: String,
    },
}

pub(crate) fn validate_superscript(text: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.chars().count() > 16 || text.chars().any(char::is_control) {
        return Err("Use a bracket superscript of 1–16 printable characters".into());
    }
    Ok(())
}

impl Bracket {
    pub(super) fn validate(&self, count: usize) -> Result<(), String> {
        match self {
            Self::Atoms { atoms, superscript } => {
                if atoms.is_empty()
                    || atoms.len() > count
                    || atoms.iter().any(|&i| i >= count)
                    || atoms.iter().collect::<HashSet<_>>().len() != atoms.len()
                {
                    return Err("Choose distinct diagram atoms for a bracket".into());
                }
                validate_superscript(superscript)
            }
            Self::Rectangle {
                start,
                end,
                superscript,
            } => {
                if !bounded(*start) || !bounded(*end) || start.x >= end.x || start.y >= end.y {
                    return Err("Use the top left and bottom right of the bracket rectangle".into());
                }
                validate_superscript(superscript)
            }
        }
    }

    pub(super) fn append(
        &self,
        doc: &mut Document,
        point: impl Fn(Point) -> Point,
    ) -> Result<(), String> {
        match self {
            Self::Atoms { atoms, superscript } => {
                let ids: Vec<_> = atoms.iter().map(|&i| i as u64 + 1).collect();
                bracket_atoms(doc, &ids, superscript)?;
            }
            Self::Rectangle {
                start,
                end,
                superscript,
            } => {
                bracket_rect(doc, point(*start), point(*end), superscript)?;
            }
        }
        Ok(())
    }
}

/// Fit a bracket to the displayed atoms, with the same clearance as Add Frame.
pub(crate) fn bracket_atoms(
    doc: &mut Document,
    atoms: &[u64],
    superscript: &str,
) -> Result<u64, String> {
    if atoms.is_empty()
        || atoms.iter().collect::<HashSet<_>>().len() != atoms.len()
        || atoms.iter().any(|&id| doc.atom(id).is_none())
    {
        return Err("Choose distinct atoms for a bracket".into());
    }
    let (lo, hi) =
        crate::scene::selection_bounds(doc, atoms).ok_or("No visible atoms for the bracket")?;
    let padding = crate::style::DEFAULT.world(6.);
    bracket_rect(
        doc,
        lo.offset(-padding, -padding),
        hi.offset(padding, padding),
        superscript,
    )
}

/// The rectangle is in document coordinates, from top left to bottom right.
pub(crate) fn bracket_rect(
    doc: &mut Document,
    start: Point,
    end: Point,
    superscript: &str,
) -> Result<u64, String> {
    if !start.is_finite() || !end.is_finite() || start.x >= end.x || start.y >= end.y {
        return Err("Use the top left and bottom right of the bracket rectangle".into());
    }
    let id = doc.next_id();
    let mut bracket = Graphic::dragged(
        id,
        GraphicKind::Brackets,
        start,
        end,
        GraphicStyle {
            width_pt: doc.drawing_style.line_width_pt,
            ..Default::default()
        },
        BracketSides::Both,
        false,
    );
    bracket.superscript = Some(superscript.into());
    doc.graphics.push(bracket);
    Ok(id)
}
