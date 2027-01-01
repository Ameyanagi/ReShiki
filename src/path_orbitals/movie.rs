//! Fixed-camera reaction films. A movie and its three posters use the same
//! geometry, phase-aligned orbital meshes and rasterizer as a placed path.
use super::{Plot, export, localized, report};
use crate::{
    canvas_theme::CanvasTheme,
    document::{Document, Point},
    graphics::{EnergyProfileGeometry, Graphic, PathAnimation, PathOrbital, path_animation},
    models3d::{
        self,
        surface::{Figure, Look, draw, mesh::Mesh},
    },
    qcdata::{IrcEndpoint, IrcPath, KCAL_PER_HARTREE},
    scene,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

mod layout;
mod legend;

use super::{MovieSettings as Settings, MovieTrack as Track};

impl Track {
    fn select(&self, plot: &Plot, numbers: &[u8]) -> Result<(PathOrbital, String), String> {
        let normalize = |s: &str| s.trim().replace('−', "-");
        match self {
            Self::Canonical(name) => {
                let value = normalize(name);
                let frontier = value.to_ascii_uppercase();
                if let Some(rank) = (0..plot.levels())
                    .find(|&rank| normalize(&plot.frontier_name(plot.ts, rank)) == frontier)
                    && let Some(track) = plot.track_at(plot.ts, rank)
                {
                    return Ok((
                        PathOrbital::Canonical(track),
                        format!("TS {}", plot.frontier_name(plot.ts, rank)),
                    ));
                }
                let mut matches = plot.tracks().filter_map(|(id, _)| {
                    let label = plot.track_name(id);
                    (normalize(&label) == value).then_some((PathOrbital::Canonical(id), label))
                });
                let first = matches.next().ok_or_else(|| format!(
                    "No orbital '{name}'. Use a TS frontier level such as HOMO-1 or a track name from path-orbitals."
                ))?;
                if matches.next().is_some() {
                    return Err(format!(
                        "Several tracks are named '{name}'. Choose a TS frontier level."
                    ));
                }
                Ok(first)
            }
            Self::Localized(name) => {
                let names = report::names(numbers);
                let value = normalize(name);
                let rank = value.parse::<usize>().ok();
                let mut matches =
                    plot.diagram
                        .ibos
                        .iter()
                        .enumerate()
                        .filter_map(|(index, track)| {
                            let label = localized::label(track, &names);
                            (rank == Some(index + 1)
                                || normalize(&label) == value
                                || label
                                    .split_once(" · ")
                                    .is_some_and(|(text, _)| normalize(text) == value))
                            .then_some((PathOrbital::Localized(index), label))
                        });
                let first = matches.next().ok_or_else(|| format!(
                    "No localized orbital '{name}'. Use the label or one-based rank in path-orbitals ibos.tracks."
                ))?;
                if matches.next().is_some() {
                    return Err(format!(
                        "Several localized tracks are named '{name}'. Choose a rank."
                    ));
                }
                Ok(first)
            }
        }
    }
}

// Keep both endpoints and the saddle in the movie even when subsampling a
// long trajectory. The hold is included in the requested total duration.
fn timeline(len: usize, ts: usize, count: usize, pause: usize) -> Vec<usize> {
    let moving = count - pause;
    let left = ((moving * ts + (len - 1) / 2) / (len - 1)).clamp(1, moving - 1);
    let right = moving - left;
    let last = len - 1;
    (0..left)
        .map(|i| i * ts / left)
        .chain(std::iter::repeat_n(ts, pause))
        .chain((0..right).rev().map(|i| last - i * (last - ts) / right))
        .collect()
}

// Give every reacting bond equal weight regardless of its length. Midpoints
// distinguish two parallel forming bonds in a cycloaddition. Translation of
// the entire system must have no effect on this view.
fn fit(path: &IrcPath, pairs: &[[usize; 2]]) -> Result<[f32; 4], String> {
    let mut vectors = Vec::new();
    let mut push = |v: [f64; 3]| {
        let length = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if length > 1e-6 {
            vectors.push(v.map(|x| (x / length) as f32));
        }
    };
    for index in 0..path.steps() {
        let frame = path.frame(index).ok_or("Missing IRC frame")?;
        let mut first = None;
        let point = |i: usize| {
            frame
                .positions_angstrom
                .get(i)
                .ok_or("Unknown atom in bond change")
        };
        for &[a, b] in pairs {
            let ([x, y, z], [u, v, w]) = (*point(a)?, *point(b)?);
            let mid = [(x + u) * 0.5, (y + v) * 0.5, (z + w) * 0.5];
            push([x - u, y - v, z - w]);
            let [a, b, c] = *first.get_or_insert(mid);
            push([mid[0] - a, mid[1] - b, mid[2] - c]);
        }
    }
    if vectors.is_empty() {
        let frame = path.frame(path.ts_index).ok_or("Missing saddle geometry")?;
        let points: Vec<_> = frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|v| v as f32))
            .collect();
        return Ok(models3d::initial_rotation(&points));
    }
    Ok(models3d::plane_rotation(&vectors))
}

type Surface = (Figure, Arc<[Mesh; 2]>);

struct Sample {
    geometry: EnergyProfileGeometry,
    surfaces: Vec<Surface>,
}

pub(crate) struct Movie {
    pub sequence: Vec<usize>,
    pub ts: usize,
    pub labels: Vec<String>,
    pub energies: Vec<f64>,
    samples: BTreeMap<usize, Sample>,
    graphic: Graphic,
    size: [u16; 2],
}

impl Movie {
    pub(crate) fn new(
        path: &IrcPath,
        reactant_hartree: f64,
        changes: &[[usize; 2]],
        settings: &Settings,
    ) -> Result<Self, String> {
        let n = path.steps();
        let reversed = match path.reached {
            [IrcEndpoint::Reactant, IrcEndpoint::Product] => false,
            [IrcEndpoint::Product, IrcEndpoint::Reactant] => true,
            _ => {
                return Err(
                    "A labelled movie needs IRC branches that reach both reactant and product."
                        .into(),
                );
            }
        };
        if path.ts_index == 0 || path.ts_index + 1 >= n {
            return Err("The movie needs a frame on both sides of the saddle.".into());
        }
        let ordered = |index| if reversed { n - 1 - index } else { index };
        let ts = ordered(path.ts_index);
        let fps = f64::from(settings.fps);
        let sequence = timeline(
            n,
            ts,
            (settings.duration * fps).round() as usize,
            ((settings.hold * fps).round() as usize).max(1),
        );
        let mut energies: Vec<_> = path
            .trajectory
            .energies_hartree
            .iter()
            .map(|v| (v - reactant_hartree) * KCAL_PER_HARTREE)
            .collect();
        if reversed {
            energies.reverse();
        }
        let rotation = match settings.rotation {
            Some(q) => q,
            None => fit(path, changes)?,
        };
        let mut samples = BTreeMap::new();
        let mut reach = 0_f32;
        for &i in &sequence {
            if samples.contains_key(&i) {
                continue;
            }
            let mut frame = path.frame(ordered(i)).ok_or("Missing path geometry")?;
            frame.drawing_atoms.clear();
            let geometry = EnergyProfileGeometry {
                bonds: crate::reaction_profile::bonds(&frame)
                    .ok_or("Could not perceive path bonds")?,
                frame,
                forming: vec![],
                breaking: vec![],
            };
            reach = reach.max(
                path_animation::frame_reach(&geometry, Default::default())
                    .ok_or("Could not fit the path geometry")?,
            );
            samples.insert(
                i,
                Sample {
                    geometry,
                    surfaces: vec![],
                },
            );
        }
        let mut labels = Vec::new();
        if !settings.tracks.is_empty() {
            let plot = Plot::new(path).ok_or("This IRC has no orbital tracks")?;
            let tracks = settings
                .tracks
                .iter()
                .map(|t| t.select(&plot, &path.trajectory.numbers))
                .collect::<Result<Vec<_>, _>>()?;
            let mut seen = std::collections::HashSet::new();
            for (orbital, label) in tracks {
                if !seen.insert(orbital) {
                    return Err(format!("Orbital '{label}' was selected twice."));
                }
                let mut cache = HashMap::new();
                for (&i, sample) in &mut samples {
                    let surface = export::export_figure(
                        path,
                        &plot,
                        orbital,
                        ordered(i),
                        (settings.iso, Look::default()),
                        &mut cache,
                    )?;
                    reach = reach.max(export::orbital_reach(&sample.geometry, &surface.1)?);
                    sample.surfaces.push(surface);
                }
                labels.push(label);
            }
        } else {
            labels.push(String::new());
        }
        let still = samples.get(&ts).ok_or("Missing TS frame")?.geometry.clone();
        let mut animation = PathAnimation::for_rendering(
            still,
            ts,
            [IrcEndpoint::Reactant, IrcEndpoint::Product],
            reach,
            None,
        );
        animation.rotation = rotation;
        animation.reach /= path_animation::style_growth(&animation);
        let graphic = Graphic::path_animation(1, Point::new(360., 360.), 720., 720., animation);
        Ok(Self {
            sequence,
            ts,
            labels,
            energies,
            samples,
            graphic,
            size: settings.size,
        })
    }

    pub(crate) fn raster(&self, index: usize) -> Result<resvg::tiny_skia::Pixmap, String> {
        let sample = self.samples.get(&index).ok_or("Unknown movie frame")?;
        let animation = self
            .graphic
            .path_animation
            .as_deref()
            .ok_or("Missing animation")?;
        let doc = Document {
            canvas_theme: CanvasTheme::Light,
            ..Document::default()
        };
        let mut panels = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            let draw = |surface| {
                path_animation::frame_primitives(
                    &self.graphic,
                    animation,
                    &sample.geometry,
                    animation.rotation,
                    surface,
                    false,
                    &doc,
                )
            };
            let ink = match sample.surfaces.get(i) {
                Some((figure, meshes)) => {
                    draw::with_export_meshes(meshes.clone(), || draw(Some(figure)))
                }
                None => draw(None),
            };
            if ink.is_empty() {
                return Err("The path frame has no visible artwork.".into());
            }
            let (lo, hi) = self.graphic.frame_box();
            let svg = scene::svg_part_on(&ink, lo, hi, CanvasTheme::Light, Some([255; 3]));
            panels.push((
                label.clone(),
                scene::inline_ids(&svg, Some(&format!("panel{i}"))),
            ));
        }
        let svg = layout::frame(self.size, &panels, &self.energies, self.ts, index)?;
        let tree = reshiki_io::export::parse_svg(svg)?;
        let [w, h] = self.size.map(u32::from);
        let mut pixmap =
            resvg::tiny_skia::Pixmap::new(w, h).ok_or("Could not allocate the movie frame")?;
        pixmap.fill(resvg::tiny_skia::Color::WHITE);
        resvg::render(&tree, Default::default(), &mut pixmap.as_mut());
        Ok(pixmap)
    }
}

#[cfg(test)]
mod tests;
