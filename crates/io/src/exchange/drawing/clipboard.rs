//! Explicitly lossy presentation conversion for an external clipboard copy.
//! File export stays strict; the native clipboard keeps the complete original.
use super::*;
use std::borrow::Cow;

pub fn write(original: &Document) -> Result<(String, Vec<String>)> {
    let visible = models::drawing(original)?;
    if matches!(visible, Cow::Borrowed(_)) {
        original.validate().map_err(invalid)?;
    }
    let source = visible.as_ref();
    // Plain projected crosses carry stereochemistry. The external clipboard
    // must not flatten them; the native clipboard retains the source exactly.
    if !crate::fischer::marked_centers(source).is_empty() {
        return Err(invalid(FISCHER_EXPORT_ADVICE));
    }
    let haworth = crate::haworth::interchange::export_bonds(source).map_err(invalid)?;
    let opacity = crate::rear_opacity::present(source);
    let mut document = source.clone();
    for scope in &mut document.depth_appearance {
        scope.clear_rear_opacity();
    }
    let mut charges = 0;
    let hidden = super::ligands::hidden_charges(source);
    let mut variables = 0;
    let mut curves = 0;
    let mut perspective = 0;
    for atom in &mut document.atoms {
        if atom.charge != 0 && atom.display.hide_charge && !hidden.contains(&atom.id) {
            atom.display.hide_charge = false;
            charges += 1;
        }
        if atom.display.variable.is_some() && !source.generic.owns_label(atom.id) {
            variables += 1;
        }
    }
    let frame_bond = crate::coordination_geometry::frame_bonds(source);
    for (i, bond) in document.bonds.iter_mut().enumerate() {
        if bond.ring_arc {
            bond.ring_arc = false;
            curves += 1;
        }
        if bond.projection
            && bond.display != "plain"
            && bond.order != 5
            && !frame_bond(bond)
            && !haworth.contains(&i)
            && !(bond.order == 4 && matches!(bond.display.as_str(), "bold" | "wedge"))
            && !(bond.order == 2 && bond.display == "bold")
        {
            if [bond.a, bond.b]
                .iter()
                .any(|id| source.atom(*id).is_some_and(|a| a.stereo.is_some()))
            {
                return Err(invalid(
                    "Cannot simplify a projected bond at an assigned stereocenter",
                ));
            }
            bond.display = "plain".into();
            perspective += 1;
        }
    }
    let mut notices: Vec<_> = crate::arrow_anchors::export_notice(original)
        .into_iter()
        .chain(crate::graphics::export_notice(source))
        .chain(mo_diagram_export_notice(source))
        .chain(energy_profile_export_notice(source))
        .chain(model_export_notice(original))
        .collect();
    if matches!(visible, Cow::Owned(_)) && has_unwritten_reactions(original) {
        notices.push(crate::engine::export_notices::REACTION_ROLES_NOTICE.into());
    }
    if opacity {
        notices.push(crate::rear_opacity::EXPORT_NOTICE.into());
    }
    crate::engine::export_notices::coordination_notices(source, source, "cdx", &mut notices);
    if charges != 0 {
        notices.push(format!("Editable CDX copy shows {charges} hidden charge label(s); chemical charges are unchanged"));
    }
    if variables != 0 {
        notices.push(format!("Editable CDX copy keeps {variables} variable label(s) as uninterpreted atom text, without query semantics"));
    }
    if curves != 0 {
        notices.push(
            "Editable CDX copy omits partial inner-ring curves; bond orders are unchanged".into(),
        );
    }
    if perspective != 0 {
        notices.push(format!("Editable CDX copy uses plain lines for {perspective} perspective-emphasis bond(s); ordinary stereochemical wedges are unchanged"));
    }
    let request = Request::molecule("export", document);
    let snapshot = request
        .document
        .as_ref()
        .ok_or_else(|| invalid("Missing clipboard snapshot"))?;
    // The request sets a light exchange canvas. Use that same canvas for
    // models rendered from the source geometry omitted from the snapshot.
    let mut full = match visible {
        Cow::Borrowed(_) => Cow::Borrowed(snapshot),
        Cow::Owned(_) => Cow::Borrowed(original),
    };
    if full.canvas_theme != snapshot.canvas_theme {
        full.to_mut().canvas_theme = snapshot.canvas_theme;
    }
    let xml = write_visible(&full, snapshot, (&request).into(), true, true)?;
    Ok((xml, notices))
}
