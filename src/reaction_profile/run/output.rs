//! Place a linked figure and describe the same calculation in host-neutral JSON.
use super::{Output, Plan, Report, Term, figure_below, path};
use crate::{
    document::{Document, Point},
    graphics::{EnergyProfile, EnergyUnit, Graphic, GraphicStyle},
    reaction_profile::source_reactions,
    xtb_data::arrow::scheme_preview,
};
use serde_json::{Value, json};

pub(super) fn finish(
    original: &Document,
    mut doc: Document,
    plan: &Plan,
    report: &Report,
    unit: EnergyUnit,
    free: bool,
) -> Result<Output, String> {
    let gibbs =
        path::default_gibbs(plan, report, free).ok_or("No complete set of endpoint energies")?;
    let fresh = path::build(&doc, plan, report, gibbs, unit)
        .ok_or("Could not construct a profile from the scheme energies")?;
    if fresh.states.len() > EnergyProfile::MAX_STATES {
        return Err(format!(
            "A placed energy profile fits up to {} states",
            EnergyProfile::MAX_STATES
        ));
    }
    let mut notes = plan.notes.clone();
    let existing = doc.graphics.iter().position(|graphic| {
        graphic.energy_profile.as_deref().is_some_and(|profile| {
            profile.linked
                && profile.energy_kind == fresh.energy_kind
                && profile.source == fresh.source
                // Accepting a map can change the key of an existing linked figure.
                && source_reactions(original, profile).is_some_and(|steps| plan.follows_steps(&steps))
        })
    });
    let id = if let Some(graphic) = existing.and_then(|i| doc.graphics.get_mut(i)) {
        let profile = graphic
            .energy_profile
            .as_deref_mut()
            .ok_or("The energy profile changed")?;
        if profile.relink(fresh) {
            notes.push("The profile energy zero was reset.".into());
        }
        graphic.id
    } else {
        let ids: Vec<_> = plan
            .arrows
            .iter()
            .filter_map(|&arrow| scheme_preview(&doc, arrow).ok())
            .flat_map(|reaction| reaction.ids())
            .collect();
        let (width, height) = fresh.natural_size(&doc.drawing_style);
        let size = Point::new(width, height);
        let origin =
            figure_below(&doc, &ids, size).ok_or("Could not locate the reaction scheme")?;
        let id = doc.next_id();
        let style = GraphicStyle {
            width_pt: doc.drawing_style.line_width_pt,
            ..Default::default()
        };
        doc.graphics
            .push(Graphic::energy_profile(id, origin, size, fresh, style));
        id
    };
    doc.validate()?;
    let profile = doc
        .graphics
        .iter()
        .find(|g| g.id == id)
        .and_then(|g| g.energy_profile.as_deref())
        .ok_or("The energy profile is missing")?;
    let display = |energy| unit.convert_kcal(energy);
    let terms = |side: &[Term]| {
        side.iter()
            .map(|term| json!({"species": term.species, "coefficient": term.coefficient}))
            .collect::<Vec<_>>()
    };
    let mut complete = !free || gibbs;
    let mut steps = Vec::new();
    for (step, value) in plan.steps.iter().zip(&report.steps) {
        let value = value.as_ref().ok_or("Missing step energies")?;
        complete &= value.error.is_none();
        let discovered = value.discovered.as_ref().map(|path| {
            let legs = profile.steps.iter().filter(|s| s.source.or(profile.source) == Some(step.arrow))
                .map(|s| json!({"from":s.from, "to":s.to, "transition":s.transition, "unresolved":s.unresolved}))
                .collect::<Vec<_>>();
            json!({"legs":legs, "gaps":path.gaps.iter().map(|g| &g.reason).collect::<Vec<_>>(),
                "diagnostics":path.diagnostics})
        });
        steps.push(json!({
            "arrow": step.arrow.to_string(), "reactants": terms(&step.reactants), "products": terms(&step.products),
            "energy": value.energy.map(display), "gibbs": value.gibbs.map(display),
            "barrier": value.barrier.map(display), "free_barrier": value.free_barrier.map(display),
            "barrier_requested": value.transition_state_requested,
            "error": value.error, "discovered": discovered, "notes": step.notes,
        }));
    }
    let species: Vec<Value> = plan.species.iter().map(|s| {
        let instances: Vec<Vec<String>> = s.instances.iter().map(|atoms| atoms.iter().map(u64::to_string).collect()).collect();
        json!({"label":s.label, "formula":s.formula, "charge":s.charge, "multiplicity":s.multiplicity, "instances":instances})
    }).collect();
    let states: Vec<_> = profile
        .states
        .iter()
        .map(|s| {
            json!({
                "label": s.label, "kind": s.kind, "energy": display(s.energy_kcal)
            })
        })
        .collect();
    let summary = json!({
        "version":1, "complete":complete, "profile_id":id.to_string(), "level":profile.method,
        "unit":unit.label(), "profile_kind":profile.energy_kind, "reference":profile.reference.as_ref().map(|r| &r.label),
        "energy":path::overall(plan, report, false).map(display),
        "gibbs":path::overall(plan, report, true).map(display),
        "states":states, "species":species, "steps":steps, "notes":notes,
    });
    Ok(Output {
        document: doc,
        summary,
        complete,
    })
}
