//! Assemble imported participants without changing their chemistry or conformers.
use super::{Error, Imported, document, invalid, molfile};
use std::collections::BTreeSet;

use crate::{
    atom_labels::HydrogenPosition,
    chemistry::{electronic::Hybridization, stereo_lint},
    document::{Annotation, Arrow, Document, Point},
    reactions::{Participant, Reaction, Role},
};

#[derive(Debug, Clone, Copy)]
struct Position {
    x: f64,
    y: f64,
}
impl Position {
    fn point(self) -> Point {
        Point::new(self.x as f32, self.y as f32)
    }
    fn shift(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
    }
}

#[derive(Debug)]
struct Part {
    drawing: document::Drawing,
    file: molfile::FileAnnotations,
    positions: Vec<Position>,
    import_participant: Option<(Role, usize)>,
}

/// Detached reaction scene awaiting full CIP labels for each participant.
/// Nothing is published until every participant and the complete scene validate.
#[derive(Debug)]
pub struct Drawing {
    parts: Vec<Part>,
    separators: Vec<(u64, Position)>,
    reaction: Reaction,
    arrow: Arrow,
    independent_stereo_groups: bool,
}
impl Drawing {
    /// Participants follow canvas order: reactants, agents, then products.
    pub fn participants(
        &self,
    ) -> impl ExactSizeIterator<Item = (&document::Molecule, &molfile::FileAnnotations)> {
        self.parts.iter().map(|p| (p.drawing.molecule(), &p.file))
    }

    /// Compute each participant's complete CIP labels before publishing a scene.
    pub fn labels(&self) -> Result<Vec<document::Labels>, Error> {
        self.parts
            .iter()
            .map(|part| part.drawing.labels().map_err(Error::from))
            .collect()
    }

    pub fn finish(self, labels: Vec<document::Labels>) -> Result<Document, Error> {
        self.finish_with_notices(labels)
            .map(|(document, _)| document)
    }

    pub fn finish_with_notices(
        self,
        labels: Vec<document::Labels>,
    ) -> Result<(Document, Vec<String>), Error> {
        if labels.len() != self.parts.len() {
            return Err(invalid("Reaction label participant count changed"));
        }
        let mut doc = Document::default();
        let mut notices = Vec::new();
        for (part, labels) in self.parts.into_iter().zip(labels) {
            if let Some(warning) = labels.warning
                && !notices.iter().any(|s| s == warning)
            {
                notices.push(warning.to_owned());
            }
            let source = part.drawing.molecule().clone();
            let positions: Vec<_> = part.positions.into_iter().map(Position::point).collect();
            let mut drawing = part.drawing.finish_at(labels, &positions)?;
            notices.extend(crate::chemistry::drop_added_axis_wedges(
                &mut drawing,
                &source,
            ));
            if let Some((role, number)) = part.import_participant {
                recover_axes(&mut drawing, &source, role, number, &mut notices)?;
            }
            notices.extend(part.file.notices);
            if source
                .state
                .metadata
                .groups
                .iter()
                .any(|group| !group.bonds.is_empty())
                && !notices
                    .iter()
                    .any(|notice| notice == crate::chemistry::STEREO_GROUP_BONDS_NOTICE)
            {
                notices.push(crate::chemistry::STEREO_GROUP_BONDS_NOTICE.into());
            }
            if let [atom] = drawing.atoms.as_mut_slice()
                && atom.element == "O"
                && atom.label_h == 2
            {
                atom.display.hydrogen_position = HydrogenPosition::Left;
            }
            if self.independent_stereo_groups {
                crate::stereo_groups::renumber_incoming(&doc, &mut drawing.atoms);
            }
            doc.atoms.extend(drawing.atoms);
            doc.bonds.extend(drawing.bonds);
        }
        doc.annotations = self
            .separators
            .into_iter()
            .map(|(id, position)| Annotation {
                background: None,
                angle: 0.,
                id,
                position: position.point(),
                text: "+".into(),
                format: Default::default(),
            })
            .collect();
        doc.arrows.push(self.arrow);
        doc.reactions.push(self.reaction);
        layout_ink(&mut doc);
        doc.validate().map_err(invalid)?;
        Ok((doc, notices))
    }
}

/// Reversing the stored bond endpoints preserves the axial winding (6/7).
fn axes(molecule: &document::Molecule) -> BTreeSet<(u64, u64, u8)> {
    let state = &molecule.state;
    state
        .graph
        .bonds
        .iter()
        .zip(&state.metadata.bonds)
        .filter(|(_, metadata)| matches!(metadata.stereo, 6 | 7))
        .filter_map(|(bond, metadata)| {
            let a = *molecule.ids.get(bond.a)?;
            let b = *molecule.ids.get(bond.b)?;
            Some((a.min(b), a.max(b), metadata.stereo))
        })
        .collect()
}

/// Inspect the projected participant after placement and all file wedge edits.
/// The source tags are still needed for group notices and for comparison.
fn recover_axes(
    drawing: &mut Document,
    source: &document::Molecule,
    role: Role,
    number: usize,
    notices: &mut Vec<String>,
) -> Result<(), Error> {
    let read = axes(source);
    // An extra axis requires a wedge at an sp2 end. This includes a file
    // wedge on a ring double bond that became single during kekulization.
    if read.is_empty()
        && !drawing.bonds.iter().any(|bond| {
            stereo_lint::stereobond(bond)
                && source
                    .ids
                    .binary_search(&bond.a)
                    .is_ok_and(|i| source.state.hybridizations.get(i) == Some(&Hybridization::Sp2))
        })
    {
        return Ok(());
    }
    let mut visible = drawing.clone();
    for atom in &mut visible.atoms {
        if atom
            .stereo
            .as_ref()
            .and_then(|s| s.coordination())
            .is_none()
        {
            atom.stereo = None;
        }
    }
    let mut corrected = document::prepare(&visible)?;
    let mut kept = axes(&corrected);
    if kept == read {
        return Ok(());
    }
    // A wedge can mask an adjacent axis. Every retry removes at least one
    // mark permanently. Remember valid axes even if revealed partway through.
    let mut shown = BTreeSet::new();
    loop {
        shown.extend(kept.iter().copied());
        let ends: BTreeSet<_> = kept
            .symmetric_difference(&read)
            .flat_map(|&(a, b, _)| [a, b])
            .collect();
        let mut cleared = false;
        for bond in &mut visible.bonds {
            if ends.contains(&bond.a) && stereo_lint::stereobond(bond) {
                bond.display = "plain".into();
                cleared = true;
            }
        }
        if !cleared {
            break;
        }
        corrected = document::prepare(&visible)?;
        kept = axes(&corrected);
    }
    // Stored atom windings must never conceal a centre lost with its wedge.
    if !kept.is_subset(&read)
        || !shown.intersection(&read).all(|axis| kept.contains(axis))
        || source
            .state
            .metadata
            .atoms
            .iter()
            .zip(&corrected.state.metadata.atoms)
            .any(|(a, b)| {
                a.chiral_tag != b.chiral_tag || a.chiral_permutation != b.chiral_permutation
            })
    {
        return Err(invalid(
            "The drawing cannot keep this reaction's stereochemistry",
        ));
    }
    let name = |id| stereo_lint::atom_name(&visible, id);
    let mut reported = BTreeSet::new();
    for &(a, b, _) in read.difference(&kept) {
        reported.insert((a, b));
        notices.push(format!(
            "{role:?} {number} lost the atropisomer axis {}–{} in the 2D drawing. Check its configuration before export.",
            name(a), name(b)
        ));
    }
    for &(a, b, _) in shown.difference(&read) {
        // A reversed axis is one lost configuration, not a second new axis.
        if reported.insert((a, b)) {
            notices.push(format!(
                "Removed a stereo mark in {role:?} {number} that would have introduced an incorrect atropisomer axis at {}–{}.",
                name(a), name(b)
            ));
        }
    }
    // Refresh descriptors without applying a new set of generated wedges.
    let refresh = document::for_drawing(&corrected, &visible)?;
    let labels = refresh.labels()?;
    if let Some(warning) = labels.warning
        && !notices.iter().any(|s| s == warning)
    {
        notices.push(warning.into());
    }
    drawing.bonds = visible.bonds;
    *drawing = refresh.finish_preserving(labels, drawing)?;
    Ok(())
}

/// Labels exist only after participant chemistry finishes. Arrange the final
/// rows from their visible extents, then fit the arrow to the agent row.
fn layout_ink(doc: &mut Document) {
    let Some(reaction) = doc.reactions.first().cloned() else {
        return;
    };
    let mut separators = reaction.annotations.iter().copied();
    let mut row = |doc: &mut Document, parts: &[Participant], mut x: f32| {
        for (index, part) in parts.iter().enumerate() {
            if index > 0
                && let Some(id) = separators.next()
                && let Some(sign) = doc.annotations.iter_mut().find(|a| a.id == id)
            {
                let layout = crate::typography::layout(&sign.text, &sign.format);
                // Keep a fixed gap on both sides of the visible + glyph.
                let gap = doc.drawing_style.world(6.);
                sign.position.x = x + gap;
                x += gap * 2. + layout.width;
            }
            let (lo, hi) = participant_bounds(doc, part);
            let dx = x - lo.x;
            for atom in doc.atoms.iter_mut().filter(|a| part.atoms.contains(&a.id)) {
                atom.position.x += dx;
            }
            x += hi.x - lo.x;
        }
        x
    };
    let reactant_end = row(doc, &reaction.reactants, 0.);
    let agent_width = row(doc, &reaction.agents, 0.);
    let start = reactant_end + 42.;
    let width = 140_f32.max(agent_width + 42.);
    let agent_shift = start + (width - agent_width) * 0.5;
    for atom in doc
        .atoms
        .iter_mut()
        .filter(|a| reaction.agents.iter().any(|p| p.atoms.contains(&a.id)))
    {
        atom.position.x += agent_shift;
    }
    let first_agent_sign = reaction.reactants.len().saturating_sub(1);
    for id in reaction
        .annotations
        .iter()
        .skip(first_agent_sign)
        .take(reaction.agents.len().saturating_sub(1))
    {
        if let Some(sign) = doc.annotations.iter_mut().find(|a| a.id == *id) {
            sign.position.x += agent_shift;
        }
    }
    row(doc, &reaction.products, start + width + 42.);
    if let Some(arrow) = doc.arrows.iter_mut().find(|a| a.id == reaction.arrow) {
        arrow.start.x = start;
        arrow.end.x = start + width;
    }
}

fn participant_bounds(doc: &Document, part: &Participant) -> (Point, Point) {
    let positions = part
        .atoms
        .iter()
        .filter_map(|id| doc.atom(*id))
        .map(|atom| atom.position);
    let labels = crate::scene::participant_label_ink_boxes(doc, &part.atoms)
        .into_iter()
        .flat_map(|(lo, hi)| [lo, hi]);
    positions.chain(labels).fold(
        (
            Point::new(f32::INFINITY, f32::INFINITY),
            Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
        ),
        |(lo, hi), p| {
            (
                Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                Point::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        },
    )
}

#[derive(Default)]
struct Builder<'a> {
    parts: Vec<Part>,
    separators: Vec<(u64, Position)>,
    next_id: u64,
    attachments: Option<&'a [Vec<bool>]>,
    recover_axes: bool,
}
impl Builder<'_> {
    fn id(&mut self) -> Result<u64, Error> {
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or(Error::Limit)?;
        Ok(id)
    }

    fn row(
        &mut self,
        sources: &[molfile::Imported],
        reaction: &mut Reaction,
        role: Role,
        mut x: f64,
    ) -> Result<f64, Error> {
        for (index, source) in sources.iter().enumerate() {
            let mut molecule = source.molecule.clone();
            molecule.ids = (0..molecule.state.graph.atoms.len())
                .map(|_| self.id())
                .collect::<Result<_, _>>()?;
            let attachments = if let Some(attachments) = self.attachments {
                attachments
                    .get(self.parts.len())
                    .ok_or_else(|| invalid("Missing reaction attachment markers"))?
                    .clone()
            } else {
                vec![false; molecule.ids.len()]
            };
            let drawing = document::for_import_with_attachments(
                &molecule,
                source.annotations.is_3d,
                &source.annotations.dummy_labels,
                attachments,
            )?
            .with_singlets(&source.annotations.singlets)?;
            let mut positions: Vec<_> = molecule
                .positions
                .iter()
                .map(|p| Position {
                    x: p.x * 28.,
                    y: -p.y * 28.,
                })
                .collect();
            let first = positions
                .first()
                .ok_or_else(|| invalid("Empty reaction participant"))?;
            if positions
                .iter()
                .any(|p| !p.x.is_finite() || !p.y.is_finite())
            {
                return Err(invalid("Nonfinite reaction coordinates"));
            }
            let (lo, hi, bottom, top) = positions.iter().fold(
                (first.x - 36., first.x + 36., first.y, first.y),
                |(lo, hi, bottom, top), p| {
                    (
                        lo.min(p.x - 36.),
                        hi.max(p.x + 36.),
                        bottom.min(p.y),
                        top.max(p.y),
                    )
                },
            );
            let cy = (bottom + top) / 2.;
            if index > 0 {
                let id = self.id()?;
                self.separators.push((
                    id,
                    Position {
                        x: x + 12.,
                        y: -15.,
                    },
                ));
                reaction.annotations.push(id);
                x += 70.;
            }
            for p in &mut positions {
                p.shift(x - lo, -cy);
            }
            // The strict reader has no notice channel. Import can check and
            // repair the actual drawing after the final participant shifts.
            if !self.recover_axes {
                let read = axes(drawing.molecule());
                if !read.is_empty() {
                    let points: Vec<_> = positions.iter().map(|p| p.point()).collect();
                    let finished = drawing.clone().finish_at(drawing.labels()?, &points)?;
                    if axes(&document::prepare(&finished)?) != read {
                        return Err(invalid(
                            "The drawing cannot keep this reaction's atropisomer axes",
                        ));
                    }
                }
            }
            reaction.participants_mut(role).push(Participant {
                atoms: molecule.ids,
                coefficient: 1,
            });
            self.parts.push(Part {
                drawing,
                file: source.annotations.clone(),
                positions,
                import_participant: self.recover_axes.then_some((role, index + 1)),
            });
            x += hi - lo;
        }
        Ok(x)
    }
}

fn height(parts: &[Part]) -> f64 {
    parts
        .iter()
        .flat_map(|p| &p.positions)
        .map(|p| p.y.abs())
        .fold(0., f64::max)
}

impl Imported {
    pub fn drawing(&self) -> Result<Drawing, Error> {
        self.drawing_with_attachments(None, false)
    }

    /// Only the interactive and CLI import path reports partial losses.
    pub(crate) fn drawing_for_import(&self) -> Result<Drawing, Error> {
        self.drawing_with_attachments(None, true)
    }

    pub(super) fn drawing_with_attachments(
        &self,
        attachments: Option<&[Vec<bool>]>,
        recover_axes: bool,
    ) -> Result<Drawing, Error> {
        if attachments.is_some_and(|items| {
            items.len() != self.reactants.len() + self.agents.len() + self.products.len()
        }) {
            return Err(invalid("Reaction attachment participant count changed"));
        }
        if self.reactants.is_empty() || self.products.is_empty() {
            return Err(invalid(
                "A reaction needs at least one reactant and one product",
            ));
        }
        let mut atoms = 0usize;
        for part in self
            .reactants
            .iter()
            .chain(&self.products)
            .chain(&self.agents)
        {
            let count = part.molecule.state.graph.atoms.len();
            if count == 0 {
                return Err(invalid("Empty reaction participant"));
            }
            atoms = atoms.checked_add(count).ok_or(Error::Limit)?;
            if atoms > 10_000 {
                return Err(Error::Limit);
            }
        }
        let mut builder = Builder {
            next_id: 1,
            attachments,
            recover_axes,
            ..Default::default()
        };
        let mut reaction = Reaction::new(0);
        let x = builder.row(&self.reactants, &mut reaction, Role::Reactant, 0.)? + 42.;
        let reactant_height = height(&builder.parts);
        let agent_start = builder.parts.len();
        let notes_start = builder.separators.len();
        let agent_width = builder.row(&self.agents, &mut reaction, Role::Agent, 0.)?;
        let width = 140f64.max(agent_width + 42.);
        let agents = builder
            .parts
            .get_mut(agent_start..)
            .ok_or_else(|| invalid("Missing reagent row"))?;
        let dx = x + (width - agent_width) / 2.;
        let dy = -(reactant_height + height(agents) + 100.);
        for position in agents.iter_mut().flat_map(|p| &mut p.positions) {
            position.shift(dx, dy);
        }
        for (_, position) in builder.separators.iter_mut().skip(notes_start) {
            position.shift(dx, dy);
        }
        reaction.arrow = builder.id()?;
        let arrow = Arrow {
            arc: None,
            start_anchor: None,
            end_anchor: None,
            id: reaction.arrow,
            start: Point::new(x as f32, 0.),
            end: Point::new((x + width) as f32, 0.),
            kind: "forward".into(),
            control: None,
            cubic: None,
            nodes: Vec::new(),
            style: None,
            purpose: Default::default(),
        };
        builder.row(
            &self.products,
            &mut reaction,
            Role::Product,
            x + width + 42.,
        )?;
        Ok(Drawing {
            parts: builder.parts,
            separators: builder.separators,
            reaction,
            arrow,
            // RXN files number groups per participant. CX attachment lists
            // accompany reaction SMILES, whose group numbers are global.
            independent_stereo_groups: attachments.is_none(),
        })
    }
}

#[test]
fn rxn_axis_winding_is_independent_of_bond_endpoint_order() -> anyhow::Result<()> {
    let mut doc = crate::chemistry::axial_tests::binol("wedge");
    let original = axes(&document::prepare(&doc)?);
    assert_eq!(original.len(), 1);
    let axis = doc
        .bonds
        .iter_mut()
        .find(|bond| (bond.a, bond.b) == (1, 11))
        .unwrap();
    std::mem::swap(&mut axis.a, &mut axis.b);
    assert_eq!(axes(&document::prepare(&doc)?), original);
    Ok(())
}

#[test]
fn rxn_axis_repair_checks_unmarked_centres_and_reports_a_reversal_once() -> anyhow::Result<()> {
    let mut doc = crate::chemistry::axial_tests::binol("wedge");
    let centre = doc.add_atom("C", Point::new(300., 128.));
    for (element, x, y, mark) in [
        ("F", 300., 100., "wedge"),
        ("Cl", 275., 142., "plain"),
        ("Br", 325., 142., "plain"),
    ] {
        let id = doc.add_atom(element, Point::new(x, y));
        doc.add_bond(centre, id, 1, mark);
    }
    let source = document::prepare(&doc)?;
    let staged = document::for_drawing(&source, &doc)?;
    let labels = staged.labels()?;
    let mut doc = staged.finish(labels)?;
    assert!(
        doc.atoms
            .iter()
            .any(|a| a.id == centre && a.stereo.is_some())
    );
    doc.bonds[0].display = "hash".into();
    let mut missing = doc.clone();
    missing
        .bonds
        .iter_mut()
        .find(|bond| bond.a == centre)
        .unwrap()
        .display = "plain".into();
    // The stored atom winding survives even though the wedge disappeared.
    assert!(recover_axes(&mut missing, &source, Role::Reactant, 1, &mut Vec::new()).is_err());
    let mut notices = Vec::new();
    recover_axes(&mut doc, &source, Role::Reactant, 1, &mut notices)?;
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains("lost the atropisomer axis"));
    for atom in &mut doc.atoms {
        atom.stereo = None;
    }
    let read = document::prepare(&doc)?;
    assert!(axes(&read).is_empty());
    assert_eq!(
        read.state.metadata.atoms[22].chiral_tag,
        source.state.metadata.atoms[22].chiral_tag
    );
    Ok(())
}

#[test]
fn reaction_axis_repair_keeps_independent_coordination_stereo() -> anyhow::Result<()> {
    let mut doc = crate::chemistry::axial_tests::binol("wedge");
    let pt = doc.add_atom("Pt", Point::new(300., 100.));
    let mut neighbors = Vec::new();
    for (element, x, y) in [
        ("F", 300., 70.),
        ("Cl", 330., 100.),
        ("Br", 300., 130.),
        ("I", 270., 100.),
    ] {
        let id = doc.add_atom(element, Point::new(x, y));
        doc.add_bond(pt, id, 1, "plain");
        neighbors.push(id);
    }
    doc.atom_mut(pt).unwrap().stereo = Some(crate::document::AtomStereo {
        winding: "SP1".into(),
        neighbors,
    });
    let source = document::prepare(&doc)?;
    doc.bonds[0].display = "hash".into();
    let mut notices = Vec::new();
    recover_axes(&mut doc, &source, Role::Reactant, 1, &mut notices)?;
    assert_eq!(notices.len(), 1);
    assert_eq!(
        doc.atom(pt).unwrap().stereo.as_ref().unwrap().winding,
        "SP1"
    );
    Ok(())
}
