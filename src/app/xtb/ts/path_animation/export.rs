//! Immutable input for exporting a placed reaction path on a worker thread.
use super::*;
use crate::app::gif_export::{Motion, Source};
use crate::appearance::EnergyUnit;
use reshiki::{document::Document, qcdata::IrcEndpoint};

pub(in crate::app) struct PathSource {
    pub(in crate::app) animation: PathAnimation,
    unit: EnergyUnit,
    orbital: Option<(Arc<CalcResult>, super::super::orbital_diagram::Plot)>,
    appearance: (f32, reshiki::models3d::surface::Look),
}

impl App {
    pub(in crate::app) fn placed_export_source(&self, id: u64) -> Result<Source, &'static str> {
        let (_, animation) = self
            .path_animation_of(id)
            .ok_or("Select a reaction path to export.")?;
        if let Some(reason) = self.path_animation_unavailable(animation) {
            return Err(reason);
        }
        let orbital = animation.orbital.and_then(|_| {
            if !matches!(
                animation.style,
                Style::BallStick | Style::Stick | Style::SpaceFilling
            ) {
                return None;
            }
            let result = self.path_animation_result(&animation.link)?;
            let plot = super::super::orbital_diagram::Plot::new(irc::saved(&result)?)?;
            plot.diagram.has_coefficients().then_some((result, plot))
        });
        let doc = &self.tab.doc;
        Ok(Source {
            name: "Reaction path".into(),
            // Frame drawing uses only these document preferences.
            doc: Document {
                color_theme: doc.color_theme,
                custom_theme: doc.custom_theme.clone(),
                drawing_style: doc.drawing_style.clone(),
                ..Document::default()
            },
            model: 0,
            motion: Motion::Path(Box::new(PathSource {
                animation: animation.clone(),
                unit: self.appearance.energy_unit,
                orbital,
                appearance: self.path_animation_look(animation),
            })),
            speed: self.appearance.playback_speed.factor(),
            mode: self.appearance.playback_mode,
        })
    }
}

pub(in crate::app) type Meshes = Arc<[reshiki::models3d::surface::mesh::Mesh; 2]>;

impl PathSource {
    pub(in crate::app) fn has_orbital(&self) -> bool {
        self.orbital.is_some()
    }

    pub(in crate::app) fn orbital_samples(&self) -> usize {
        self.orbital.as_ref().map_or(0, |(_, plot)| plot.samples())
    }

    /// In the movie, a known reactant comes first and a known product last.
    pub(in crate::app) fn reversed(&self) -> bool {
        self.animation.ends[0] == IrcEndpoint::Product
            || self.animation.ends[1] == IrcEndpoint::Reactant
    }

    pub(in crate::app) fn route(&self) -> String {
        let mut ends = self.animation.end_frames();
        if self.reversed() {
            ends.reverse();
        }
        let [(first, from), (last, to)] = ends;
        let mut route = vec![];
        if first != self.animation.ts {
            route.push(PathAnimation::end_label(from));
        }
        route.push("TS‡");
        if last != self.animation.ts {
            route.push(PathAnimation::end_label(to));
        }
        route.join(" → ")
    }

    pub(in crate::app) fn has_energy(&self) -> bool {
        !self.animation.path.samples.is_empty()
    }

    pub(in crate::app) fn geometry(&self, frame: usize) -> Result<EnergyProfileGeometry, String> {
        self.animation
            .path
            .frame(frame)
            .and_then(geometry)
            .ok_or_else(|| "Missing saved path geometry.".into())
    }

    pub(in crate::app) fn readout(&self, frame: usize) -> Option<String> {
        let a = &self.animation;
        let sample = PathSample::saved(*a.path.samples.get(frame)?, frame, a.ts, a.ends);
        Some(sample.readout(self.unit, frame, a.frames()))
    }

    pub(in crate::app) fn orbital(
        &self,
        frame: usize,
        cache: &mut std::collections::HashMap<usize, Meshes>,
    ) -> Result<(Figure, Meshes), String> {
        let (result, plot) = self
            .orbital
            .as_ref()
            .ok_or("Missing saved orbital coefficients.")?;
        let path = irc::saved(result).ok_or("Missing saved orbital samples.")?;
        super::super::orbital_diagram::surfaces::export_figure(
            path,
            plot,
            self.animation
                .orbital
                .ok_or("Select an orbital to export.")?,
            frame,
            self.appearance,
            cache,
        )
    }
}
