//! Immutable input for exporting placed paths and selected orbitals on a worker thread.
use super::*;
use crate::app::gif_export::{Motion, OrbitalPanel, Source};
use crate::appearance::EnergyUnit;
use reshiki::{document::Document, qcdata::IrcEndpoint};

pub(in crate::app) struct PathSource {
    pub(in crate::app) animation: PathAnimation,
    unit: EnergyUnit,
    orbital: Option<(Arc<CalcResult>, super::super::orbital_diagram::Plot)>,
    appearance: (f32, reshiki::models3d::surface::Look),
}

impl App {
    /// The checked Path dock tracks, frozen without placing an object or
    /// changing the drawing. Every panel shares the same saved frame array.
    pub(in crate::app) fn orbital_export_source(&self) -> Result<Source, &'static str> {
        let shown = self
            .xtb_shown()
            .filter(|shown| !shown.stale)
            .ok_or("Select a current reaction path to export.")?;
        let result = shown.stored.result.clone();
        let attachment = shown.stored.attachment;
        let path = irc::saved(&result)
            .filter(|path| path.has_frames() && path.steps() > 0)
            .ok_or("This path has no saved frames to animate.")?;
        let plot = super::super::orbital_diagram::Plot::new(path)
            .ok_or("Compute path orbitals before exporting an animation.")?;
        let selected = self.xtb_orbital_export_selection(&result, path, &plot);
        if selected.is_empty() {
            return Err("Select one or more orbitals to export.");
        }
        if !plot.diagram.has_coefficients()
            || plot
                .diagram
                .frames
                .iter()
                .enumerate()
                .any(|(sample, frame)| {
                    path.orbital_frame(frame.path_index).is_none()
                        || selected.iter().any(|&(orbital, _)| {
                            super::super::orbital_diagram::surfaces::row(
                                &plot.diagram,
                                orbital,
                                sample,
                            )
                            .is_none()
                        })
                })
        {
            return Err("Orbital animations need full results. Compute path orbitals again.");
        }
        if path.trajectory.positions_angstrom.len() > PathFrames::MAX_VALUES {
            return Err(reshiki::graphics::path_animation::TOO_LARGE);
        }
        let frames = path_frames(path, super::super::optimized_reactant_energy(&result))
            .ok_or("The path frames could not be read.")?;
        let ts = path.ts_index.min(path.steps() - 1);
        // Only the saddle needs perceived bonds before the worker starts.
        let still = frames
            .frame(ts)
            .and_then(geometry)
            .ok_or("The transition-state frame could not be read.")?;
        let view = self
            .xtb_irc_export_view(shown.stored.row)
            .unwrap_or_else(|| irc::viewer::initial_view(self.xtb_irc_model(), &still));
        let style = match view.style {
            // These styles intentionally hide surfaces in the dock. An
            // orbital export needs its selected surfaces to remain visible.
            Style::Wireframe | Style::Ellipsoids => Style::BallStick,
            style => style,
        };
        let reach = stored_reach(&frames, &still, &self.tab.doc)
            .ok_or("The path frames could not be drawn.")?;
        if reach <= 0. {
            return Err("The path frames could not be drawn.");
        }
        let animation = PathAnimation {
            link: OrbitalPathLink {
                result: reshiki::science::result_key(&result),
                attachment,
            },
            source: frames.fingerprint(),
            path: frames,
            ts,
            ends: path.reached,
            reach,
            still: StillFrame::Ts,
            still_geometry: still,
            rotation: view.rotation,
            style,
            orbital: None,
            orbital_label: String::new(),
            surface: None,
            panels: vec![],
            include_structure: false,
            show_labels: true,
            card: false,
            turn: false,
            still_only: false,
            repaired: false,
        };
        let panels = selected
            .into_iter()
            .map(|(orbital, label)| OrbitalPanel {
                label,
                path: PathSource {
                    animation: PathAnimation {
                        orbital: Some(orbital),
                        ..animation.clone()
                    },
                    unit: self.appearance.energy_unit,
                    orbital: Some((result.clone(), plot.clone())),
                    appearance: self.tab.xtb.orbitals.appearance(),
                },
            })
            .collect();
        let doc = &self.tab.doc;
        let title = self.xtb_saved_reaction_title(&result, shown.arrow);
        Ok(Source {
            subject: format!("{title} · orbitals along the path"),
            name: format!("{title} orbitals"),
            zoom: view.zoom,
            doc: Document {
                canvas_theme: doc.canvas_theme,
                color_theme: doc.color_theme,
                custom_theme: doc.custom_theme.clone(),
                drawing_style: doc.drawing_style.clone(),
                ..Document::default()
            },
            model: 0,
            motion: Motion::Orbitals(panels),
            speed: self.appearance.playback_speed.factor(),
            mode: self.appearance.playback_mode,
        })
    }

    pub(in crate::app) fn placed_export_source(&self, id: u64) -> Result<Source, &'static str> {
        let (_, animation) = self
            .path_animation_of(id)
            .ok_or("Select a reaction path to export.")?;
        if let Some(reason) = self.path_animation_unavailable(animation) {
            return Err(reason);
        }
        let doc = &self.tab.doc;
        let export_doc = Document {
            canvas_theme: doc.canvas_theme,
            color_theme: doc.color_theme,
            custom_theme: doc.custom_theme.clone(),
            drawing_style: doc.drawing_style.clone(),
            ..Document::default()
        };
        if animation.is_multi_orbital() {
            let result = self
                .path_animation_result(&animation.link)
                .ok_or("Missing saved reaction path.")?;
            let path = irc::saved(&result).ok_or("Missing saved orbital samples.")?;
            let plot = super::super::orbital_diagram::Plot::new(path)
                .filter(|p| p.diagram.has_coefficients())
                .ok_or("Orbital animations need full results. Compute path orbitals again.")?;
            let style = match animation.style {
                Style::Wireframe | Style::Ellipsoids => Style::BallStick,
                style => style,
            };
            let base = PathAnimation {
                style,
                orbital: None,
                orbital_label: String::new(),
                surface: None,
                panels: vec![],
                include_structure: false,
                card: false,
                ..animation.clone()
            };
            let appearance = self.path_animation_look(animation);
            let mut panels = Vec::with_capacity(animation.cell_count());
            if animation.include_structure {
                panels.push(OrbitalPanel {
                    label: if animation.show_labels {
                        "Structure".into()
                    } else {
                        String::new()
                    },
                    path: PathSource {
                        animation: base.clone(),
                        unit: self.appearance.energy_unit,
                        orbital: None,
                        appearance,
                    },
                });
            }
            for panel in &animation.panels {
                panels.push(OrbitalPanel {
                    label: if animation.show_labels {
                        panel.label.clone()
                    } else {
                        String::new()
                    },
                    path: PathSource {
                        animation: PathAnimation {
                            orbital: Some(panel.orbital),
                            ..base.clone()
                        },
                        unit: self.appearance.energy_unit,
                        orbital: Some((result.clone(), plot.clone())),
                        appearance,
                    },
                });
            }
            let title = self.xtb_saved_reaction_title(&result, None);
            return Ok(Source {
                subject: format!("{title} · orbitals along the path"),
                name: format!("{title} orbitals"),
                doc: export_doc,
                zoom: 1.,
                model: 0,
                motion: Motion::Orbitals(panels),
                speed: self.appearance.playback_speed.factor(),
                mode: self.appearance.playback_mode,
            });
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
        let subject = (self.path_animation_result(&animation.link)).map_or_else(
            || "Reaction path".into(),
            |result| {
                format!(
                    "{} · path animation",
                    self.xtb_saved_reaction_title(&result, None)
                )
            },
        );
        Ok(Source {
            subject,
            name: "Reaction path".into(),
            // Frame drawing uses only these document preferences.
            doc: export_doc,
            zoom: 1.,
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

/// Fit the immutable xyz array without perceiving every frame's bonds or
/// making a scratch drawing for each one. PathAnimation stores the widest
/// ball-and-stick radius about the 3D renderer's heavy-atom centre.
fn stored_reach(frames: &PathFrames, still: &EnergyProfileGeometry, doc: &Document) -> Option<f32> {
    let atoms = frames.numbers.len();
    let width = atoms.checked_mul(3).filter(|&width| width > 0)?;
    if frames.is_empty() || !frames.positions.len().is_multiple_of(width) {
        return None;
    }
    let solids = reshiki::graphics::path_animation::frame_solids(
        still,
        doc,
        Style::BallStick,
        [1., 0., 0., 0.],
    )
    .ok()?;
    let radii: Vec<_> = solids.balls.iter().map(|ball| ball.radius).collect();
    if radii.len() != atoms {
        return None;
    }
    frames
        .positions
        .chunks_exact(width)
        .try_fold(0_f32, |reach, positions| {
            Some(reach.max(xyz_reach(&frames.numbers, positions, &radii)?))
        })
        .map(|reach| reach.max(0.1))
}

fn xyz_reach(numbers: &[u8], positions: &[f32], radii: &[f32]) -> Option<f32> {
    let atoms = numbers.len();
    let (points, remainder) = positions.as_chunks::<3>();
    if atoms == 0 || !remainder.is_empty() || points.len() != atoms || radii.len() != atoms {
        return None;
    }
    let heavy = numbers.iter().filter(|&&z| z != 1).count();
    let count = if heavy == 0 { atoms } else { heavy } as f32;
    let mut center = [0.; 3];
    for (&z, point) in numbers.iter().zip(points) {
        if z != 1 || heavy == 0 {
            for (component, coordinate) in center.iter_mut().zip(point) {
                *component += coordinate / count;
            }
        }
    }
    points
        .iter()
        .zip(radii)
        .try_fold(0_f32, |maximum, (point, radius)| {
            let distance = point
                .iter()
                .zip(center)
                .map(|(coordinate, component)| (coordinate - component).powi(2))
                .sum::<f32>()
                .sqrt();
            let reach = distance + radius;
            reach.is_finite().then_some(maximum.max(reach))
        })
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
