//! Scheme preview and routing for arrows with resting states.
use crate::document::Document;
use crate::reactions::{self, Participant, Reaction};

pub fn arrow_has_resting_state(doc: &Document, arrow: u64) -> bool {
    let marked = reactions::resting_states(doc);
    if marked.is_empty() {
        return false;
    }
    let reaction = preview(doc, arrow).unwrap_or_else(|_| Reaction::new(arrow));
    !path_resting_states(doc, &[reaction], marked).is_empty()
}

pub fn reaction_arrow(doc: &Document, id: u64) -> bool {
    doc.arrows.iter().any(|arrow| {
        arrow.id == id
            && arrow.purpose.is_chemistry()
            && crate::arrows::Preset::from_kind(&arrow.kind)
                .reaction_role_refusal()
                .is_none()
    })
}

/// Scheme inference treats molecules above or below the shaft as agents even
/// when they sit in its left or right half. Explicitly assigned roles win.
/// For routing and scheme paths only: the review sheet infers roles with
/// [`crate::reactions::preview`] through [`super::with_roles`].
pub fn preview(doc: &Document, arrow: u64) -> Result<Reaction, String> {
    let step = reactions::Previews::for_calculation(doc).resolve(arrow)?;
    let mut reaction = step.reaction;
    if step.transition_state.is_some()
        || doc.reactions.iter().any(|reaction| reaction.arrow == arrow)
    {
        return Ok(reaction);
    }
    let arrow = doc
        .arrows
        .iter()
        .find(|item| item.id == arrow)
        .ok_or("The reaction arrow changed")?;
    let dx = f64::from(arrow.end.x) - f64::from(arrow.start.x);
    let dy = f64::from(arrow.end.y) - f64::from(arrow.start.y);
    let length_squared = dx * dx + dy * dy;
    let agent = |participant: &Participant| {
        let (mut above, mut below) = (true, true);
        let mut visible = false;
        for atom in participant
            .atoms
            .iter()
            .filter(|id| doc.atom_visible(**id))
            .filter_map(|id| doc.atom(*id))
        {
            visible = true;
            let x = f64::from(atom.position.x) - f64::from(arrow.start.x);
            let y = f64::from(atom.position.y) - f64::from(arrow.start.y);
            let along = (x * dx + y * dy) / length_squared;
            if !(0. ..=1.).contains(&along) {
                return false;
            }
            let across = (y * dx - x * dy) / length_squared;
            above &= across < -1e-6;
            below &= across > 1e-6;
        }
        visible && (above || below)
    };
    for side in [&mut reaction.reactants, &mut reaction.products] {
        let mut participants = Vec::new();
        for participant in std::mem::take(side) {
            if agent(&participant) {
                reaction.agents.push(participant);
            } else {
                participants.push(participant);
            }
        }
        *side = participants;
    }
    Ok(reaction)
}

pub fn path_resting_states(
    doc: &Document,
    path: &[Reaction],
    marked: Vec<Vec<u64>>,
) -> Vec<Vec<u64>> {
    let contains =
        |term: &Participant, atoms: &[u64]| atoms.iter().all(|atom| term.atoms.contains(atom));
    let belongs = |reaction: &Reaction, atoms: &[u64]| {
        reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .chain(&reaction.agents)
            .any(|term| contains(term, atoms))
    };
    let previews = reactions::Previews::for_calculation(doc);
    let selected = |arrow: u64| {
        let owner = previews.canonical_arrow(arrow);
        path.iter()
            .any(|reaction| previews.canonical_arrow(reaction.arrow) == owner)
    };
    marked
        .into_iter()
        .filter(|atoms| {
            if path.iter().any(|reaction| {
                reaction
                    .reactants
                    .iter()
                    .chain(&reaction.products)
                    .any(|term| contains(term, atoms))
            }) {
                return true;
            }
            // Explicit roles are a stronger association than page coordinates.
            let mut owners = doc
                .reactions
                .iter()
                .filter(|reaction| belongs(reaction, atoms))
                .peekable();
            if owners.peek().is_some() {
                return owners.any(|reaction| selected(reaction.arrow));
            }
            let center = crate::editing::center(doc, atoms);
            doc.arrows
                .iter()
                .filter(|arrow| reaction_arrow(doc, arrow.id))
                .filter_map(|arrow| {
                    let start = arrow.start;
                    let end = arrow.end;
                    let length = start.distance(end);
                    if length == 0. {
                        return None;
                    }
                    let t = ((center.x - start.x) * (end.x - start.x)
                        + (center.y - start.y) * (end.y - start.y))
                        / length.powi(2);
                    let distance = center.distance(start.lerp(end, t.clamp(0., 1.)));
                    (distance <= (3. * length).max(6. * doc.drawing_style.bond_length_world))
                        .then_some((distance, arrow.id))
                })
                .min_by(|(a, _), (b, _)| a.total_cmp(b))
                .is_some_and(|(_, owner)| selected(owner))
        })
        .collect()
}
