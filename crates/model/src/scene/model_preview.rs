//! Keep the drawing's expensive bond and label scene while a molecular model moves.
use super::{Document, Point, Primitive, Resolve, SceneGraphics, primitives_with_tables};
use std::{ops::Range, rc::Rc};

/// An independent canvas drag. Orbital pictures must be laid out against the
/// original document, even when only their plot moves.
#[derive(Clone, PartialEq)]
pub enum FigureTarget<'a> {
    Artwork(std::borrow::Cow<'a, [u64]>),
    ModelView(u64),
}

impl FigureTarget<'_> {
    pub fn into_owned(self) -> FigureTarget<'static> {
        match self {
            Self::Artwork(ids) => FigureTarget::Artwork(ids.into_owned().into()),
            Self::ModelView(id) => FigureTarget::ModelView(id),
        }
    }

    /// Split the ordinary scene at its paint sites, preserving order and source
    /// context within both bands. The canvas proves that they remain disjoint.
    /// The layout cache also serves the gesture's ordered fallback.
    pub fn layers(
        &self,
        raw: &Document,
        plots: &PlotLayouts,
    ) -> Option<(Vec<Primitive>, Vec<Primitive>)> {
        let moving = std::cell::RefCell::default();
        let range = std::cell::Cell::default();
        let options = match self {
            Self::Artwork(ids) => SceneGraphics {
                figure: Some((ids, &moving)),
                ..Default::default()
            },
            Self::ModelView(id) => {
                // Translation follows the linked atom. An ambiguous link
                // cannot identify a single independent frame.
                let mut linked = raw.models.iter().filter(|model| model.contains(*id));
                if linked.next()?.display != crate::models3d::Display::Both
                    || linked.next().is_some()
                {
                    return None;
                }
                SceneGraphics {
                    model_view: Some((*id, &range)),
                    ..Default::default()
                }
            }
        };
        let mut rest = drag_primitives(
            raw,
            raw,
            SceneGraphics {
                plots: Some(plots),
                ..options
            },
        );
        let (start, end) = range.get();
        let mut moving = moving.into_inner();
        moving.extend(rest.drain(start..end));
        (!moving.is_empty()).then_some((rest, moving))
    }
}

/// Scientific layouts and saved profile pictures shared across one pointer
/// gesture, including ordered full-scene fallbacks at contact.
#[derive(Default)]
pub struct PlotLayouts {
    pub(super) mo: std::cell::RefCell<
        std::collections::HashMap<u64, crate::graphics::mo_diagram::CachedLayout>,
    >,
    pub(super) profiles: std::cell::RefCell<
        std::collections::HashMap<u64, crate::graphics::energy_profile::CachedLayout>,
    >,
}

impl PlotLayouts {
    pub fn irc_profile_hover(
        &self,
        doc: &Document,
        point: Point,
        tolerance: f32,
    ) -> Option<String> {
        use crate::graphics::energy_profile::CachedLayout;
        let mut cells = None;
        for graphic in doc.graphics.iter().rev() {
            let Some(profile) = graphic.energy_profile.as_deref().filter(|profile| {
                profile
                    .steps
                    .iter()
                    .any(|step| step.transition.is_some() && !step.irc.is_empty())
            }) else {
                continue;
            };
            let (lo, hi) = graphic.shape_bounds();
            if point.x < lo.x - tolerance
                || point.x > hi.x + tolerance
                || point.y < lo.y - tolerance
                || point.y > hi.y + tolerance
            {
                continue;
            }
            let cells = cells.get_or_insert_with(|| super::table::Layout::new(doc));
            if !cells.contains(graphic.id, point) {
                continue;
            }
            if let Some(name) = CachedLayout::hover_text(
                &mut self.profiles.borrow_mut(),
                profile,
                graphic,
                doc,
                point,
                tolerance,
                cells,
            ) {
                return Some(name);
            }
        }
        None
    }

    pub fn scene(&self, doc: &Document) -> Vec<Primitive> {
        drag_primitives(
            doc,
            doc,
            SceneGraphics {
                plots: Some(self),
                ..Default::default()
            },
        )
    }
}

pub fn irc_profile_descriptions(
    doc: &Document,
) -> impl Iterator<Item = (u64, (Point, Point), String)> + '_ {
    let mut cells = None;
    doc.graphics.iter().filter_map(move |graphic| {
        let profile = graphic.energy_profile.as_deref()?;
        let name = profile.irc_description()?;
        let cells = cells.get_or_insert_with(|| super::table::Layout::new(doc));
        let corners = graphic.frame_corners();
        if corners.iter().all(|&p| cells.contains(graphic.id, p)) {
            return Some((graphic.id, graphic.shape_bounds(), name));
        }
        let clipped = cells.polygon(graphic.id, &corners);
        let (&first, rest) = clipped.split_first()?;
        let bounds = rest.iter().fold((first, first), |(lo, hi), p| {
            (
                Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                Point::new(hi.x.max(p.x), hi.y.max(p.y)),
            )
        });
        Some((
            graphic.id,
            bounds,
            profile.irc_description_in_cell(graphic, doc, cells)?,
        ))
    })
}

/// Paint a complete selected component with its original plot sources and the
/// drawing-wide shading budget. The canvas checks independence and clearance.
pub fn drag_component(source: &Document, part: &Document) -> Option<Vec<Primitive>> {
    // Cells have their own shading budgets, independent of the outer scene.
    let cells = crate::graphics::table::Membership::new(source).ok()?;
    let shaded = super::shading_count(
        source
            .graphics
            .iter()
            .filter(|g| cells.cell_of(g.id).is_none()),
    );
    Some(drag_primitives(
        source,
        part,
        SceneGraphics {
            shaded: Some(shaded),
            ..Default::default()
        },
    ))
}

fn drag_primitives(
    source: &Document,
    raw: &Document,
    options: SceneGraphics<'_>,
) -> Vec<Primitive> {
    if raw.graphics.iter().any(|g| g.table.is_some()) {
        super::table::primitives_with_options(source, raw, false, options)
    } else {
        let flat = crate::models3d::drawn(raw);
        let paint = crate::rear_opacity::Paint::new(&flat);
        primitives_with_tables(source, raw, &flat, &paint, options, Resolve::Scene, false)
    }
}

/// The exact paint bands before and after the 3D models. Coordinate-only
/// updates replace the model band without laying out the unchanged drawing.
/// Tables, crystals and molecular diagrams keep the complete scene path: their
/// clipped scopes, 2D cell ink and orbital pictures also depend on models.
pub struct ModelScene {
    scene: Rc<[Primitive]>,
    models: Range<usize>,
}

impl ModelScene {
    /// Prepare a complete ordinary scene, sharing its storage with the retained
    /// paint bands rather than making another copy of the static primitives.
    /// `flat` and `opacity` have the same contract as [`super::primitives_with_opacity`].
    pub fn new(
        raw: &Document,
        flat: &Document,
        opacity: &crate::rear_opacity::Paint,
    ) -> Option<(Self, Rc<[Primitive]>)> {
        if !raw
            .models
            .iter()
            .any(|model| model.display != crate::models3d::Display::TwoD)
            || raw.models.iter().any(|model| model.cell.is_some())
            || raw.graphics.iter().any(|graphic| {
                graphic.table.is_some() || graphic.mo.is_some() || graphic.energy_profile.is_some()
            })
        {
            return None;
        }
        let range = std::cell::Cell::new((0, 0));
        let scene = primitives_with_tables(
            raw,
            raw,
            flat,
            opacity,
            SceneGraphics {
                model_range: Some(&range),
                ..Default::default()
            },
            Resolve::Scene,
            false,
        );
        let (start, end) = range.get();
        let scene: Rc<[_]> = scene.into();
        Some((
            Self {
                scene: scene.clone(),
                models: start..end,
            },
            scene,
        ))
    }

    /// Recompose only when every change is XYZ of an already shown molecular
    /// model. On success, update the caller's document snapshot too; on refusal,
    /// leave it untouched. Comparing complete documents/model settings keeps new
    /// style, topology, links, view, science and layout fields in the cache key.
    pub fn update(&self, previous: &mut Document, current: &Document) -> Option<Vec<Primitive>> {
        let before_ink = self.scene.get(..self.models.start)?;
        let after_ink = self.scene.get(self.models.end..)?;
        if previous.models == current.models || previous.models.len() != current.models.len() {
            return None;
        }
        for (before, after) in previous.models.iter().zip(&current.models) {
            if before == after {
                continue;
            }
            if before.display == crate::models3d::Display::TwoD {
                return None;
            }
            let mut normalized = after.clone();
            for (atom, original) in normalized.atoms.iter_mut().zip(&before.atoms) {
                atom.xyz = original.xyz;
            }
            for (hydrogen, original) in normalized.hydrogens.iter_mut().zip(&before.hydrogens) {
                hydrogen.xyz = original.xyz;
            }
            if &normalized != before {
                return None;
            }
        }
        let original = std::mem::replace(&mut previous.models, current.models.clone());
        if &*previous != current {
            previous.models = original;
            return None;
        }
        let models = crate::models3d::primitives(current);
        let mut scene = Vec::with_capacity(before_ink.len() + models.len() + after_ink.len());
        scene.extend_from_slice(before_ink);
        scene.extend(models);
        scene.extend_from_slice(after_ink);
        Some(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        canvas_theme::CanvasTheme,
        document::{Annotation, Arrow},
        graphics::{Graphic, GraphicKind},
        models3d::{self, Display, Style},
    };

    fn drawing() -> Document {
        let mut doc = Document::from_json(include_bytes!(
            "../../../../tests/fixtures/models3d/controls/caffeine.rsk"
        ))
        .unwrap();
        let center = models3d::frame_origin(&doc, &doc.models[0]).unwrap();
        let a = doc.add_atom("N", center.offset(-15., -10.));
        let b = doc.add_atom("O", center.offset(25., 10.));
        doc.add_bond(a, b, 2, "plain");
        doc.annotations.push(Annotation {
            background: None,
            id: doc.next_id(),
            position: center,
            text: "Over the model".into(),
            format: Default::default(),
            angle: 0.,
        });
        doc.arrows.push(Arrow::new(
            doc.next_id(),
            center.offset(-70., 20.),
            center.offset(70., -20.),
            crate::arrows::Preset::Forward,
            Default::default(),
        ));
        for layer in [-1, 1] {
            let mut graphic = Graphic::dragged(
                doc.next_id(),
                GraphicKind::Rectangle,
                center.offset(-40., -40.),
                center.offset(40., 40.),
                Default::default(),
                Default::default(),
                false,
            );
            graphic.layer = layer;
            doc.graphics.push(graphic);
        }
        doc
    }

    fn prepare(doc: &Document) -> Option<(ModelScene, Rc<[Primitive]>)> {
        let flat = models3d::drawn(doc);
        let paint = crate::rear_opacity::Paint::new(&flat);
        ModelScene::new(doc, &flat, &paint)
    }

    #[test]
    fn a_model_view_drag_requires_one_unambiguous_link_to_a_both_frame() {
        let mut doc = drawing();
        let target = FigureTarget::ModelView(doc.models[0].linked_atoms[0]);
        let plots = PlotLayouts::default();
        for display in [Display::TwoD, Display::ThreeD] {
            doc.models[0].display = display;
            assert!(target.layers(&doc, &plots).is_none());
        }
        doc.models[0].display = Display::Both;
        assert!(target.layers(&doc, &plots).is_some());
        doc.models.push(doc.models[0].clone());
        assert!(target.layers(&doc, &plots).is_none());
    }

    #[test]
    fn moving_model_scene_matches_complete_scene_with_overlapping_ink() {
        for display in [Display::ThreeD, Display::Both] {
            for theme in CanvasTheme::ALL {
                for style in [Style::BallStick, Style::Stick, Style::SpaceFilling] {
                    let mut previous = drawing();
                    previous.models[0].display = display;
                    previous.models[0].style = style;
                    previous.canvas_theme = theme;
                    let (cache, initial) = prepare(&previous).unwrap();
                    assert!(Rc::ptr_eq(&cache.scene, &initial));
                    assert_eq!(
                        format!("{initial:?}"),
                        format!("{:?}", super::super::primitives(&previous))
                    );
                    assert!(cache.models.start > 0 && cache.models.end < cache.scene.len());
                    let mut current = previous.clone();
                    for frame in 1..=3 {
                        current.models[0].atoms[0].xyz[2] += frame as f32 * 0.03;
                        current.models[0].hydrogens[0].xyz[0] += frame as f32 * 0.02;
                        let updated = cache.update(&mut previous, &current).unwrap();
                        assert_eq!(previous, current);
                        assert_eq!(
                            format!("{updated:?}"),
                            format!("{:?}", super::super::primitives(&current))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn model_scene_rejects_other_document_and_model_changes_without_updating_snapshot() {
        let original = drawing();
        let (cache, _) = prepare(&original).unwrap();
        let changed: [fn(&mut Document); 8] = [
            |doc| doc.models[0].display = Display::Both,
            |doc| doc.models[0].rotation = models3d::turn(doc.models[0].rotation, 5., 3., false),
            |doc| doc.models[0].size += 5.,
            |doc| doc.models[0].atoms[0].id += 1,
            |doc| doc.atoms[0].position.x += 3.,
            |doc| doc.annotations[0].text.push('!'),
            |doc| doc.canvas_theme = doc.canvas_theme.toggled(),
            |doc| doc.bonds[0].order = if doc.bonds[0].order == 1 { 2 } else { 1 },
        ];
        for change in changed {
            let mut previous = original.clone();
            let mut current = original.clone();
            current.models[0].atoms[0].xyz[2] += 0.1;
            change(&mut current);
            assert!(cache.update(&mut previous, &current).is_none());
            assert_eq!(previous, original);
        }
    }

    #[test]
    fn model_scene_keeps_tables_crystals_and_model_linked_diagrams_on_full_path() {
        let mut doc = drawing();
        doc.models[0].display = Display::TwoD;
        assert!(prepare(&doc).is_none());
        doc.models[0].display = Display::ThreeD;
        doc.models[0].cell = Some(models3d::Cell {
            vectors: [[8., 0., 0.], [0., 7., 0.], [0., 0., 6.]],
            crossing: vec![],
        });
        assert!(prepare(&doc).is_none());
        doc.models[0].cell = None;
        doc.graphics[0].table = Some(Box::new(crate::graphics::table::Table { cells: vec![] }));
        assert!(prepare(&doc).is_none());
        doc.graphics[0].table = None;
        doc.graphics[0].mo = Some(Box::new(crate::graphics::mo_diagram::MoDiagram::new(
            doc.atoms[0].id,
            String::new(),
            vec![],
        )));
        assert!(prepare(&doc).is_none());
    }
}
