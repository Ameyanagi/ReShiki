//! A ChemDraw model is one group of ordinary shapes in projection order.
//! The source drawing retains the chemical graph and the rotatable model.
use super::*;
use crate::{
    graphics::table::{CellRef, Membership},
    models3d::{self, Display, Look, Style},
    palette::Color,
    scene::Primitive,
};
use std::borrow::Cow;

pub(crate) fn model_export_notice(document: &Document) -> Option<String> {
    if document.models.iter().all(|m| m.display == Display::TwoD) {
        return None;
    }
    let mut notice = String::from(
        "CDXML/CDX exports each visible 3D model as a fixed group of editable shapes. Show both views to include the 2D chemical structure. Save a .rsk file to keep the rotatable model.",
    );
    if document
        .graphics
        .iter()
        .any(|g| has_hidden_cycle_part(document, g))
    {
        notice.push_str(" A catalytic cycle containing a 3D-only structure retains its drawing but loses its reaction steps and cycle links.");
    }
    Some(notice)
}

pub(super) fn has_hidden_cycle_part(source: &Document, graphic: &crate::graphics::Graphic) -> bool {
    graphic.cycle.as_ref().is_some_and(|cycle| {
        cycle
            .parts()
            .any(|(_, ids)| ids.iter().any(|&id| models3d::hides(source, id)))
    })
}

/// The scene hides the 2D source only for models shown in their molecule's place.
pub(super) fn drawing(source: &Document) -> Result<Cow<'_, Document>> {
    if !source.models.iter().any(|m| m.display == Display::ThreeD) {
        return Ok(Cow::Borrowed(source));
    }
    source.validate().map_err(invalid)?;
    let mut visible = models3d::drawn(source);
    if let Cow::Owned(flat) = &mut visible {
        let objects: HashSet<_> = flat.object_ids().collect();
        if crate::attachments::edges(source)
            .any(|(a, b)| objects.contains(&a) != objects.contains(&b))
        {
            return Err(Error::Unsupported(
                "A bond or attachment connects a 3D-only model to the 2D drawing. Show both views before CDXML/CDX export to keep the complete structure.".into(),
            ));
        }
        // The painter suppresses crystal charge labels and detaches all
        // captions. Editable chemistry retains the original values and links.
        for (atom, original) in flat
            .atoms
            .iter_mut()
            .zip(source.atoms.iter().filter(|a| objects.contains(&a.id)))
        {
            atom.charge = original.charge;
        }
        flat.property_captions = source
            .property_captions
            .iter()
            .filter(|link| link.atoms.iter().all(|id| objects.contains(id)))
            .cloned()
            .collect();
        for table in flat.graphics.iter_mut().filter_map(|g| g.table.as_mut()) {
            for cell in &mut table.cells {
                cell.members.retain(|id| objects.contains(id));
            }
        }
        flat.prune_groups();
        crate::leaders::reconcile(flat);
    }
    Ok(visible)
}

const UNSUPPORTED: &str = "CDXML/CDX supports simple ball-and-stick, stick, wireframe and space-filling views. Use SVG or PDF for this 3D appearance, or save a .rsk file to keep the model.";

impl Writer<'_> {
    pub(super) fn model_views(
        &mut self,
        source: &Document,
        middle: usize,
    ) -> Result<HashMap<Key, CellRef>> {
        let mut cells = HashMap::new();
        if source.models.iter().all(|m| m.display == Display::TwoD) {
            return Ok(cells);
        }
        // Models have no independent drawing ID. Resolve their owner before
        // their atoms disappear and before materialization can reuse an ID.
        let ownership = source
            .graphics
            .iter()
            .any(|g| g.table.is_some())
            .then(|| Membership::new(source))
            .transpose()
            .map_err(invalid)?;
        let mut primitives = Vec::new();
        let mut ranges = Vec::new();
        models3d::push_models(source, &mut primitives, |model, start, end| {
            let owner = ownership
                .as_ref()
                .and_then(|cells| model.linked_atoms.iter().find_map(|&id| cells.cell_of(id)));
            ranges.push((model.style, model.look, start..end, owner));
        });
        self.spend(primitives.len())?;

        // Reserve the band above the molecular drawing and below arrows,
        // captions and foreground graphics, as in the canvas scene.
        let old = self.tree.descendants(self.page)?;
        let mut z = middle;
        for (style, look, range, owner) in ranges {
            if style == Style::Ellipsoids || range.is_empty() {
                return Err(Error::Unsupported(UNSUPPORTED.into()));
            }
            let id = self.id()?;
            z += 1;
            let group =
                self.tree
                    .add(Some(self.page), "group", [("id", id), ("Z", z.to_string())])?;
            if let Some(owner) = owner {
                cells.insert(group, owner);
            }
            for primitive in primitives.get(range).ok_or(Error::Limit)? {
                // A stick contour is a rim under the same painted polygons.
                if matches!(primitive, Primitive::Contour { .. }) {
                    continue;
                }
                z += 1;
                match primitive {
                    Primitive::Sphere {
                        center,
                        radius,
                        stops,
                        ..
                    } => {
                        // The penultimate stop is the unlit, depth-faded
                        // element colour in both flat and glossy shading.
                        let (_, rgb) = stops
                            .iter()
                            .rev()
                            .nth(1)
                            .ok_or_else(|| invalid("Missing sphere colour"))?;
                        let color = self.raw_color(*rgb)?;
                        let id = self.id()?;
                        let center = P::from(*center);
                        let major = self.position(center.add(real(*radius), 0.));
                        let minor = self.position(center.add(0., real(*radius)));
                        let center = self.position(center);
                        self.tree.add(
                            Some(group),
                            "graphic",
                            [
                                ("id", id),
                                ("Z", z.to_string()),
                                ("color", color),
                                ("GraphicType", "Oval".into()),
                                ("OvalType", "Circle Shaded".into()),
                                ("LineWidth", "0".into()),
                                ("BoundingBox", format!("{major} {center}")),
                                ("Center3D", format!("{center} 0")),
                                ("MajorAxisEnd3D", format!("{major} 0")),
                                ("MinorAxisEnd3D", format!("{minor} 0")),
                            ],
                        )?;
                    }
                    Primitive::Wire {
                        from,
                        to,
                        width,
                        color,
                        dash,
                    } => {
                        let id = self.id()?;
                        let color = self.raw_color(*color)?;
                        self.tree.add(
                            Some(group),
                            "graphic",
                            [
                                ("id", id),
                                ("Z", z.to_string()),
                                ("color", color),
                                ("GraphicType", "Line".into()),
                                (
                                    "LineType",
                                    if *dash > 0. { "Dashed" } else { "Solid" }.into(),
                                ),
                                ("LineWidth", number(real(*width) * self.scale)),
                                (
                                    "BoundingBox",
                                    format!("{} {}", self.position(*from), self.position(*to)),
                                ),
                            ],
                        )?;
                    }
                    Primitive::ShadedQuad {
                        corners,
                        cap,
                        stops,
                        ..
                    } => {
                        self.model_bond(group, z, corners.iter().chain(cap), stops, look)?;
                    }
                    Primitive::ShadedPolygon { points, stops, .. } => {
                        self.model_bond(group, z, points.iter(), stops, look)?;
                    }
                    _ => return Err(Error::Unsupported(UNSUPPORTED.into())),
                }
            }
        }
        let over: HashSet<_> = self
            .doc
            .annotations
            .iter()
            .map(|a| a.id)
            .chain(self.doc.arrows.iter().map(|a| a.id))
            .collect();
        let over: HashSet<_> = self
            .objects
            .iter()
            .filter_map(|(id, key)| over.contains(id).then_some(*key))
            .collect();
        for key in old {
            if let Some(layer) = self.z(key)?
                && (layer > middle || over.contains(&key))
            {
                self.tree
                    .set(key, "Z", (layer + z - middle + 1).to_string())?;
            }
        }
        Ok(cells)
    }

    fn model_bond<'p>(
        &mut self,
        group: Key,
        z: usize,
        outline: impl Iterator<Item = &'p Point>,
        stops: &[(f32, [u8; 3])],
        look: Look,
    ) -> Result<()> {
        // Unlike a sphere, a cylinder has no unlit colour stop. Remove
        // the dark edge's lighting to within one RGB step, retaining depth fade.
        let (_, edge) = stops
            .first()
            .ok_or_else(|| invalid("Missing bond colour"))?;
        let lighting = if look == Look::Glossy { 0.6 } else { 0.8 };
        let color = Color::Custom(edge.map(|c| (f32::from(c) / lighting).round() as u8));
        // CDX stores incoming control, anchor and outgoing control at each vertex.
        let points: Vec<_> = outline.flat_map(|p| [P::from(*p); 3]).collect();
        self.spend(points.len())?;
        self.curve(group, &points, true, color, true, 0., false, z)?;
        Ok(())
    }
}
