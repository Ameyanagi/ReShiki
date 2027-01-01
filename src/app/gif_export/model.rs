//! One molecular model, painted through the same SVG renderer as its thumbnail.
use super::{Background, Options, Source, placed};
use crate::app::models3d::thumbnail::raster_animation_frame;
use reshiki::{
    document::{Document, Point},
    models3d::{self, Display},
    scene,
};
use std::collections::HashSet;
use std::f32::consts::{FRAC_PI_6, TAU};

const MODEL_SIDE: f32 = 672.;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Turntable,
    Rock,
    Morph,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    pub(super) movement: Movement,
    pub(super) seconds: usize,
    pub(super) looped: bool,
}

impl Settings {
    pub(super) const DEFAULT: Self = Self {
        movement: Movement::Turntable,
        seconds: 4,
        looped: true,
    };
}

pub(super) fn sequence(options: Options) -> Vec<usize> {
    let count = options.fps * options.model.seconds;
    if options.model.movement == Movement::Morph && options.model.looped {
        // Return through the same poses, so the encoder can reuse painted frames.
        (0..count).map(|i| i.min(count - i)).collect()
    } else {
        (0..count).collect()
    }
}

pub(super) struct Renderer {
    doc: Document,
    rotation: [f32; 4],
    options: Options,
    half: f32,
}

impl Renderer {
    pub(super) fn new(source: &Source, options: Options) -> Result<Self, String> {
        let mut model = source
            .doc
            .models
            .get(source.model)
            .ok_or("The animated 3D model is no longer available")?
            .clone();
        let morph = options.model.movement == Movement::Morph;
        if morph && model.cell.is_some() {
            return Err("Choose turntable or rock for a crystal model".into());
        }
        // Copy only this model's linked atoms and bonds. Neither an unrelated
        // model nor the spacing of a page showing both views enters the movie.
        let mut doc = placed::drawing_document(source, options.background);
        if options.background == Background::Transparent {
            doc.canvas_theme = source.doc.canvas_theme;
        }
        let ids: HashSet<_> = model.linked_ids(&source.doc).into_iter().collect();
        doc.atoms.extend(
            source
                .doc
                .atoms
                .iter()
                .filter(|a| ids.contains(&a.id))
                .cloned(),
        );
        doc.bonds.extend(
            source
                .doc
                .bonds
                .iter()
                .filter(|b| ids.contains(&b.a) && ids.contains(&b.b))
                .cloned(),
        );
        model.display = Display::ThreeD;
        model.offset = Point::default();
        model.turning = false;
        model.morph = None;
        model.overlay.clear();
        model.background = models3d::Background::None;
        // Orbital snapshots and their panels belong to the saved view.
        model.surface = None;
        model.volume = None;
        model.panels.clear();

        // Paint at movie scale even for a small model in a reaction row.
        // The flat start must scale with the model, about the same origin.
        let center = models3d::frame_origin(&doc, &model).ok_or("The model has no linked atoms")?;
        let scale = MODEL_SIDE / model.size;
        for atom in &mut doc.atoms {
            let p = atom.position;
            atom.position = Point::new((p.x - center.x) * scale, (p.y - center.y) * scale);
        }
        model.size = MODEL_SIDE;
        let rotation = model.rotation;
        let (lo, hi) = models3d::frame(&doc, &model).ok_or("The 3D model has no frame")?;
        let mut half = (hi.x - lo.x).max(hi.y - lo.y) * 0.5;
        // frame() encloses every rotation. Include the flat layout too.
        // During the morph each projected sphere edge is proportional to
        // ((1-t)x_flat + t*x_3d ± radius) / (camera - t*z_3d). The denominator
        // stays positive, so the edge moves monotonically between its endpoints.
        if morph {
            model.morph = Some(0.);
        }
        doc.models.push(model);
        if morph {
            let (lo, hi) = scene::bounds(&models3d::primitives(&doc));
            half = half.max(-lo.x).max(-lo.y).max(hi.x).max(hi.y);
        }
        if !half.is_finite() || half <= 0. {
            return Err("The animated 3D model has an invalid frame".into());
        }
        Ok(Self {
            doc,
            rotation,
            options,
            half: half * 1.07,
        })
    }

    pub(super) fn frame(&mut self, index: usize) -> Result<Vec<u8>, String> {
        let settings = self.options.model;
        let count = self.options.fps * settings.seconds;
        if count < 2 || index >= count {
            return Err("The requested model frame is outside the animation".into());
        }
        let model = self
            .doc
            .models
            .first_mut()
            .ok_or("Missing animated 3D model")?;
        match settings.movement {
            Movement::Morph => {
                let (step, end) = if settings.looped {
                    (index.min(count - index), count / 2)
                } else {
                    (index, count - 1)
                };
                // The model renderer eases this progress and fades in hydrogens.
                model.morph = (step < end).then_some(step as f32 / end as f32);
            }
            movement => {
                // Always turn the saved camera, never accumulate rotations.
                // A loop wraps at the seam without repeating the first pose.
                let end = if settings.looped { count } else { count - 1 };
                let phase = TAU * (index % end) as f32 / end as f32;
                let angle = if movement == Movement::Rock {
                    FRAC_PI_6 * phase.sin()
                } else {
                    phase
                };
                model.rotation = if angle == 0. {
                    self.rotation
                } else {
                    models3d::turn(self.rotation, angle * 100., 0., false)
                };
            }
        }
        let artwork = models3d::primitives(&self.doc);
        if artwork.is_empty() {
            return Err("The animated 3D model has no visible artwork".into());
        }
        let half = self.half;
        let background = self.options.background;
        let svg = scene::svg_part_on(
            &artwork,
            Point::new(-half, -half),
            Point::new(half, half),
            self.doc.canvas_theme,
            background.rgb(),
        );
        raster_animation_frame(
            svg,
            u32::from(self.options.size),
            2. * half,
            background == Background::Transparent,
        )
    }
}
