// SPDX-License-Identifier: MIT OR Apache-2.0
//! Density analysis and imported magnetic response for the current 3D geometry.
//! The numerical work runs off the UI thread. Only Place changes a drawing.

mod current;
mod figure;
#[cfg(test)]
mod tests;
mod view;

use super::{App, Message, files};
use iced::Task;
use reshiki::{
    document::Document,
    models3d::{
        self,
        surface::{
            Fill, Look, draw, mesh,
            volume::{self, Field, Kind, Volume, nci, topology},
        },
    },
    qc_input::CurrentPreset,
    qcdata::{CalcResult, Frame},
    science,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Method {
    #[default]
    Rdg,
    Igm,
    Topology,
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Atoms,
    Orbitals,
    Grid(usize),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Output {
    Input,
    Svg,
    Tsv,
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Open(usize, Option<u64>),
    Close,
    Method(Method),
    Source(Source),
    Axis(current::Axis),
    Iso(String),
    Rebuild,
    Preset(CurrentPreset),
    CopyTable,
    Fine(bool),
    Run,
    Stop,
    Ready(Arc<AtomicBool>, Result<Option<Arc<Data>>, String>),
    Select(usize),
    Turn(f32, f32),
    Plot(bool),
    Place,
    Save(Output),
    Saved(Result<Option<std::path::PathBuf>, String>),
}

/// Keep the native volume and both levels of its mesh together. Restore
/// the cache on demand if another view has displaced this surface.
pub(crate) struct Surface {
    volume: Volume,
    key: u64,
    meshes: Arc<[mesh::Mesh; 2]>,
}

impl Surface {
    fn new(
        frame: &Frame,
        field: Arc<Field>,
        iso: f32,
        signed: Option<Arc<Field>>,
    ) -> Result<Self, String> {
        let mut fields = vec![field];
        let esp = signed.map(|field| {
            fields.push(field);
            volume::Esp {
                field: 1,
                limit: Some(figure::LIMIT),
            }
        });
        let volume = Volume {
            geometry: Arc::new(frame.clone()),
            fields,
            placed: Some(volume::Placement {
                field: 0,
                iso,
                look: Look::new(Fill::Shaded, false, 85)?,
                esp,
            }),
            snapshot: None,
            panels: vec![],
            computed: None,
        };
        volume.validate()?;
        let build = volume.build().ok_or("Invalid analysis surface.")?;
        let key = draw::volume_key(&build);
        let meshes = build.meshes(frame.numbers.len())?;
        if meshes.first().is_none_or(|mesh| mesh.triangles.is_empty()) {
            return Err("No surface at this level. Try another isovalue or a finer grid.".into());
        }
        Ok(Self {
            volume,
            key,
            meshes,
        })
    }

    fn placed(&self) -> Volume {
        if draw::registered(self.key).is_none() {
            draw::register(self.key, Arc::clone(&self.meshes));
        }
        self.volume.clone()
    }
}

pub(crate) enum Data {
    Contacts {
        surface: Surface,
        scatter: Vec<[f32; 2]>,
        igm: bool,
        source: String,
    },
    Topology {
        points: Vec<topology::CriticalPoint>,
        source: String,
    },
    Current {
        surface: Option<Surface>,
        data: current::Data,
        iso: f32,
    },
}

impl std::fmt::Debug for Data {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Contacts { .. } => "Interaction surface",
            Self::Topology { .. } => "Critical points",
            Self::Current { .. } => "Induced current",
        })
    }
}

struct Input {
    frame: Arc<Frame>,
    result: Option<Arc<CalcResult>>,
    fields: Vec<Arc<Field>>,
}

pub(super) struct State {
    model: usize,
    row: Option<u64>,
    epoch: u64,
    revision: u64,
    input: Arc<Input>,
    source: Source,
    method: Method,
    axis: current::Axis,
    iso: String,
    preset: CurrentPreset,
    fine: bool,
    running: Option<Arc<AtomicBool>>,
    error: Option<String>,
    data: Option<Arc<Data>>,
    selected: Option<usize>,
    rotation: [f32; 4],
    plot: bool,
    preview: Option<view::Preview>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.stop();
    }
}

impl State {
    fn stop(&mut self) {
        if let Some(token) = self.running.take() {
            token.store(true, Ordering::Relaxed);
        }
    }

    fn clear(&mut self) {
        self.stop();
        self.error = None;
        self.data = None;
        self.selected = None;
        self.preview = None;
        self.plot = false;
    }

    fn table(&self) -> Result<String, String> {
        use std::fmt::Write;
        let Some(Data::Topology { source, points }) = self.data.as_deref() else {
            return Err("Find critical points first.".into());
        };
        let mut table = String::from(
            "Point\tType\tX (Å)\tY (Å)\tZ (Å)\tρ (e/bohr³)\tLaplacian (e/bohr⁵)\tEllipticity\tG (Eh/bohr³)\tV (Eh/bohr³)\tH (Eh/bohr³)\tDensity source\n",
        );
        let source = source.replace(['\t', '\n', '\r'], " ");
        for (i, cp) in points.iter().enumerate() {
            let [x, y, z] = cp.position;
            let _ = write!(
                table,
                "{}\t{:?}\t{x:.8}\t{y:.8}\t{z:.8}\t{:.9e}\t{:.9e}",
                i + 1,
                cp.kind,
                cp.density,
                cp.laplacian
            );
            for value in [
                cp.ellipticity,
                cp.energy.as_ref().map(|e| e.g),
                cp.energy.as_ref().map(|e| e.v),
                cp.energy.as_ref().map(|e| e.h),
            ] {
                table.push('\t');
                if let Some(number) = value {
                    let _ = write!(table, "{number:.9e}");
                }
            }
            let _ = writeln!(table, "\t{source}");
        }
        Ok(table)
    }

    fn refresh(&mut self, drawing: &Document) -> Result<(), String> {
        self.preview = None;
        let Some(data) = self.data.as_deref() else {
            return Ok(());
        };
        let doc = if self.plot {
            figure::plot(data, drawing)?
        } else {
            figure::diagram(self.model, self.rotation, data, self.selected, drawing)?
        };
        doc.validate()?;
        self.preview = Some(view::Preview::new(doc));
        Ok(())
    }

    fn open(
        tab: &super::document_tab::DocumentTab,
        index: usize,
        row: Option<u64>,
    ) -> Result<Self, String> {
        let doc = &tab.doc;
        let model = doc.models.get(index).ok_or("Select a current 3D model.")?;
        let atom = *model
            .linked_atoms
            .first()
            .ok_or("The model has no atoms.")?;
        let (charge, mult) = science::model_state(doc, atom);
        let result = row
            .and_then(|r| doc.science.results.iter().find(|s| s.row == r))
            .map(|s| Arc::clone(&s.result));
        let frame = if let Some(calc) = &result {
            Arc::clone(
                doc.science
                    .frame(&calc.frame)
                    .ok_or("This calculation has no geometry.")?,
            )
        } else if let Some(volume) = &model.volume {
            Arc::clone(&volume.geometry)
        } else {
            science::launch_model(doc, atom, charge, mult)
                .map_err(|e| e.to_string())?
                .frame
        };
        if model.is_stale(doc) || model.cell.is_some() || !models3d_match(doc, model, &frame) {
            return Err(
                "Use the matching nonperiodic 3D geometry before analyzing this model.".into(),
            );
        }
        let fields = model
            .volume
            .as_ref()
            .filter(|v| Volume::same_geometry(&v.geometry, &frame))
            .map(|v| v.fields.clone())
            .unwrap_or_default();
        let input = Arc::new(Input {
            frame,
            fields,
            result,
        });
        let source = input.sources().next().unwrap_or(Source::Atoms);
        Ok(Self {
            model: index,
            row,
            epoch: tab.file_epoch,
            revision: tab.revision,
            input,
            source,
            method: Method::Rdg,
            axis: current::Axis::Z,
            iso: "0.05".into(),
            preset: CurrentPreset::default(),
            fine: false,
            running: None,
            error: None,
            data: None,
            selected: None,
            rotation: model.rotation,
            plot: false,
            preview: None,
        })
    }

    fn start(&mut self, rebuild: bool) -> Result<Task<Message>, String> {
        let input = Arc::clone(&self.input);
        let method = self.method;
        let source = self.source;
        let step = if self.fine { 0.08 } else { 0.125 };
        let axis = self.axis;
        let iso = self
            .iso
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.);
        if method == Method::Current && iso.is_none() {
            return Err("Enter a positive ACID isovalue.".into());
        }
        // Keep the last successful import through edits, failed contours and
        // cancelled file dialogs. Rebuilding uses the shared scalar grid.
        let cached = if rebuild {
            let Some(Data::Current { data, .. }) = self.data.as_deref() else {
                return Err("Import a scalar ACID cube first.".into());
            };
            Some(data.clone())
        } else {
            None
        };
        self.stop();
        self.error = None;
        let token = Arc::new(AtomicBool::new(false));
        self.running = Some(Arc::clone(&token));
        let cancel = Arc::clone(&token);
        Ok(Task::perform(
            async move {
                let files = if method == Method::Current && cached.is_none() {
                    let chosen = files::pick(
                        "Choose ACID, current components or GIMIC jvec.txt",
                        Some(("Current grids", &["cube", "cub", "txt"])),
                        true,
                        |_| reshiki::qcread::cube::MAX_FILE_BYTES as u64,
                    )
                    .await?;
                    if chosen.is_empty() {
                        return Ok(None);
                    }
                    chosen
                } else {
                    vec![]
                };
                reshiki::task::spawn_blocking(move || {
                    let data = if let Some(data) = cached {
                        current_surface(&input.frame, data, iso.unwrap_or_default())?
                    } else if method == Method::Current {
                        currents(&input.frame, files, axis, iso.unwrap_or_default())?
                    } else {
                        input.calculate(method, source, step, &cancel)?
                    };
                    Ok(Some(Arc::new(data)))
                })
                .await
                .map_err(|e| format!("Analysis worker stopped: {e}"))?
            },
            move |output| Message::Analysis(Action::Ready(Arc::clone(&token), output)),
        ))
    }
}

fn models3d_match(doc: &Document, model: &models3d::Model3d, frame: &Frame) -> bool {
    let Some(points) = model.points(doc) else {
        return false;
    };
    Volume::frame_matches(frame, &model.in_frame_order(points))
}

impl Input {
    fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        self.result
            .as_ref()
            .and_then(|r| r.orbitals.as_ref())
            .filter(|o| o.basis.is_some())
            .map(|_| Source::Orbitals)
            .into_iter()
            .chain(
                self.fields
                    .iter()
                    .enumerate()
                    .filter(|(_, field)| field.data().kind == Kind::Density)
                    .map(|(i, _)| Source::Grid(i)),
            )
            .chain([Source::Atoms])
    }

    fn calculate(
        &self,
        method: Method,
        source: Source,
        step: f32,
        cancel: &AtomicBool,
    ) -> Result<Data, String> {
        if method == Method::Igm {
            let ids = nci::fragments(&self.frame);
            let count = ids.iter().max().map_or(0, |i| i + 1);
            let pair = nci::igm(&self.frame, &ids, step, cancel)?;
            return contacts(
                &self.frame,
                pair,
                true,
                format!("Promolecular · {count} distance-based fragments"),
            );
        }
        let orbitals = self
            .result
            .as_ref()
            .and_then(|result| result.orbitals.as_ref());
        let density = match source {
            Source::Atoms => Arc::new(nci::promolecular(&self.frame, step, cancel)?),
            Source::Grid(i) => Arc::clone(self.fields.get(i).ok_or("Missing density grid")?),
            Source::Orbitals => {
                let orbitals = orbitals.ok_or("Missing occupied orbitals")?;
                if method == Method::Rdg {
                    let pair = nci::wavefunction_rdg(&self.frame, orbitals, step, 0.05, cancel)?;
                    return contacts(
                        &self.frame,
                        pair,
                        false,
                        nci::wavefunction_label(orbitals).into(),
                    );
                }
                Arc::new(nci::wavefunction(&self.frame, orbitals, step, cancel)?)
            }
        };
        let name = density.data().label.clone();
        if method == Method::Topology {
            let points = if let (Source::Orbitals, Some(orbitals)) = (source, orbitals) {
                let mut points =
                    topology::analyze_wavefunction(&density, &self.frame, orbitals, cancel)?;
                // A calculated xTB result may have no omitted core (e.g. H₂)
                // but is still not an all-electron ab initio wavefunction.
                if self.result.as_ref().is_some_and(|r| {
                    matches!(
                        r.provenance.source,
                        reshiki::qcdata::Source::Calculated { .. }
                    )
                }) {
                    for cp in &mut points {
                        cp.energy = None;
                    }
                }
                points
            } else {
                topology::analyze_with_cancel(&density, cancel)?
            };
            if points.is_empty() {
                return Err("No resolved critical points. Try a finer density grid.".into());
            }
            Ok(Data::Topology {
                points,
                source: name,
            })
        } else {
            contacts(&self.frame, nci::rdg(&density, 0.05, cancel)?, false, name)
        }
    }
}

fn contacts(
    frame: &Frame,
    [gradient, signed]: [Arc<Field>; 2],
    igm: bool,
    source: String,
) -> Result<Data, String> {
    let g = &gradient.data().values;
    // One representative per plot pixel bin keeps rare low-gradient contacts
    // visible even when most of the grid samples are in diffuse tails.
    let top = if igm { 0.1 } else { 2. };
    let mut bins = [None; 64 * 48];
    for (&v, &rho) in g.iter().zip(&signed.data().values) {
        if v > top || rho.abs() > 0.05 || (igm && v <= 0.) {
            continue;
        }
        let x = (((rho + 0.05) * 640.) as usize).min(63);
        let y = ((v * 48. / top) as usize).min(47);
        if let Some(bin) = bins.get_mut(x + 64 * y) {
            bin.get_or_insert([rho, v]);
        }
    }
    let scatter = bins.into_iter().flatten().collect();
    let (field, iso) = if igm {
        (gradient, 0.005)
    } else {
        // Low RDG is inside the surface. Reverse its sign around s=0.5
        // without clipping steep edges. The mapped mesh keeps only the positive phase.
        let field = volume::FieldData {
            kind: Kind::Gradient,
            label: "Low reduced gradient".into(),
            lattice: gradient.data().lattice,
            values: g.iter().map(|&v| 1. - v).collect(),
        };
        (Arc::new(Field::try_from(field)?), 0.5)
    };
    let surface = Surface::new(frame, field, iso, Some(signed))?;
    Ok(Data::Contacts {
        surface,
        scatter,
        igm,
        source,
    })
}

fn currents(
    frame: &Frame,
    files: Vec<files::Picked>,
    axis: current::Axis,
    iso: f32,
) -> Result<Data, String> {
    let mut fields = Vec::new();
    let mut vectors = None;
    for file in files {
        let name = super::import::name(&file.path);
        if name.to_ascii_lowercase().ends_with(".txt") {
            if vectors.is_some() {
                return Err("Select only one GIMIC vector file.".into());
            }
            vectors = Some(current::jvec(&file.contents)?);
            continue;
        }
        let cube = reshiki::qcread::cube::read(&name, &file.contents).map_err(|e| e.to_string())?;
        if !Volume::same_geometry(&cube.geometry, frame) {
            return Err(format!(
                "{name} does not match the model geometry. Open a matching cube first."
            ));
        }
        if let Some(warning) = cube.warning {
            return Err(format!("{name} · {warning}. Use an unmodified grid."));
        }
        fields.extend(cube.fields);
    }
    let data = if let Some(arrows) = vectors {
        let scalar = if fields.is_empty() {
            None
        } else {
            let cubes = current::prepare(&fields, axis)?;
            if fields.len() != 1 || cubes.scalar.is_none() {
                return Err("Use jvec.txt or Jx/Jy/Jz cubes for currents, not both.".into());
            }
            cubes.scalar
        };
        current::Data {
            scalar,
            arrows,
            axis,
        }
    } else {
        current::prepare(&fields, axis)?
    };
    current_surface(frame, data, iso)
}

fn current_surface(frame: &Frame, data: current::Data, iso: f32) -> Result<Data, String> {
    let surface = data
        .scalar
        .as_ref()
        .map(|s| Surface::new(frame, Arc::clone(s), iso, None))
        .transpose()?;
    Ok(Data::Current { surface, data, iso })
}

impl App {
    pub(super) fn analysis_action(&mut self, action: Action) -> Task<Message> {
        match self.try_analysis(action) {
            Ok(task) => task,
            Err(error) => {
                if let Some(state) = &mut self.tab.density_analysis {
                    state.error = Some(error.clone())
                }
                self.error = true;
                self.status = error;
                Task::none()
            }
        }
    }

    fn try_analysis(&mut self, action: Action) -> Result<Task<Message>, String> {
        match action {
            Action::Open(index, row) => {
                self.tab.density_analysis = None;
                self.tab.density_analysis = Some(State::open(&self.tab, index, row)?);
                return Ok(Task::none());
            }
            Action::Close => {
                self.tab.density_analysis = None;
                return Ok(Task::none());
            }
            Action::Saved(result) => {
                if let Some(path) = result? {
                    self.status = format!("Saved {}", path.display())
                }
                return Ok(Task::none());
            }
            _ => {}
        }
        let Some(s) = self.tab.density_analysis.as_mut() else {
            return Ok(Task::none());
        };
        if s.epoch != self.tab.file_epoch || s.revision != self.tab.revision {
            self.tab.density_analysis = None;
            return Ok(Task::none());
        }
        match action {
            Action::Method(method) => {
                s.clear();
                s.method = method
            }
            Action::Source(source) => {
                s.clear();
                s.source = source
            }
            Action::Axis(axis) => s.axis = axis,
            Action::Iso(iso) => {
                s.error = None;
                s.iso = iso
            }
            Action::Fine(fine) => {
                s.clear();
                s.fine = fine
            }
            Action::Preset(preset) => s.preset = preset,
            Action::Run | Action::Rebuild => return s.start(matches!(action, Action::Rebuild)),
            Action::Stop => s.stop(),
            Action::Ready(token, result) => {
                if s.running.as_ref().is_some_and(|t| Arc::ptr_eq(t, &token)) {
                    s.running = None;
                    let Some(data) = result? else {
                        return Ok(Task::none());
                    };
                    s.selected = None;
                    s.plot = false;
                    s.data = Some(data);
                    s.refresh(&self.tab.doc)?;
                }
            }
            Action::Turn(dx, dy) => {
                s.rotation = models3d::turn(s.rotation, dx, dy, false);
                s.refresh(&self.tab.doc)?;
            }
            Action::Select(i) => {
                s.selected = (s.selected != Some(i)).then_some(i);
                s.refresh(&self.tab.doc)?
            }
            Action::Plot(show) => {
                s.plot = show;
                s.refresh(&self.tab.doc)?
            }
            Action::Place => {
                let Some(preview) = &s.preview else {
                    return Ok(Task::none());
                };
                use super::engine_jobs::InsertPlacement::BesideDrawing;
                let mut part = preview.doc.clone();
                part.group_selection(&part.all_ids())?;
                part.validate()?;
                let before = self.tab.doc.clone();
                let ids = self
                    .insert_structure(&part, BesideDrawing)
                    .ok_or("Cannot place this figure.")?;
                self.commit_structure_insert(before, ids, BesideDrawing);
                if !self.error {
                    self.tab.history.set_last_operation("Place analysis figure");
                    self.tool = crate::canvas::Tool::Select;
                    self.status = "Placed editable analysis figure · Ungroup to edit parts".into();
                    if let Some(s) = self.tab.density_analysis.as_mut() {
                        s.revision = self.tab.revision
                    }
                }
            }
            Action::CopyTable => {
                let text = s.table()?;
                self.status = "Copied critical points as tab-separated values".into();
                return Ok(iced::clipboard::write(text));
            }
            Action::Save(output) => {
                let (name, ext, bytes) = match output {
                    Output::Input => (
                        s.preset.filename(),
                        s.preset.extension(),
                        s.preset
                            .deck(&s.input.frame, &s.axis.to_string())?
                            .into_bytes(),
                    ),
                    Output::Svg => {
                        let Some(preview) = &s.preview else {
                            return Ok(Task::none());
                        };
                        (
                            "analysis.svg",
                            "svg",
                            reshiki::scene::svg_with_background(&preview.doc).into_bytes(),
                        )
                    }
                    Output::Tsv => ("critical-points.tsv", "tsv", s.table()?.into_bytes()),
                };
                return Ok(Task::perform(
                    async move { files::save_bytes("Save analysis", name, ext, &bytes, None).await },
                    |r| Message::Analysis(Action::Saved(r)),
                ));
            }
            Action::Open(..) | Action::Close | Action::Saved(..) => {}
        }
        Ok(Task::none())
    }
}
