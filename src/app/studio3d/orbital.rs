//! A tab-local GFN2 single point and transient isosurfaces. These are
//! separate from the working structure, trajectory and document history.
mod field;

use super::{
    Action, App, BackendFamily, ComputeConfig, ComputeTask, InspectorPage, Message, RenderStyle,
    Studio, XtbMethod, compute, jobs, structure::Structure,
};
use crate::app::xtb::orbitals::{ISO, Meshes, PRESETS};
use iced::Task;
use reshiki::models3d::surface::{Figure, OrbitalRef};
use reshiki::orbital_levels::{Column, columns};
use reshiki::qcdata::{Orbitals, Spin};
use reshiki_xtb_jobs::run::{Properties, run_with_spin};
use reshiki_xtb_worker::{client::Cancel, protocol::OrbitalOutput};
use std::{path::Path, sync::Arc};

pub(super) struct OrbitalSurface {
    pub id: u64,
    pub figure: Figure,
    pub meshes: Meshes,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Source {
    geometry: u64,
    preview: Option<(u64, usize)>,
}

struct Spectrum {
    positions: Vec<[f64; 3]>,
    orbitals: Orbitals,
    columns: Vec<Column>,
    warning: Option<String>,
}

type Pick = (usize, usize);

// Column::spin identifies the coefficient rows. For a shared set of
// orbitals both columns read alpha rows, but their occupations differ.
fn displayed_spin(column: usize) -> Spin {
    if column == 1 { Spin::Beta } else { Spin::Alpha }
}

pub struct Preview {
    spectrum: Arc<Spectrum>,
    pick: Pick,
    // Keep the spectrum selectable even if one level has no visible lobe.
    meshes: Result<Meshes, String>,
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orbital preview")
            .field("pick", &self.pick)
            .field("meshes", &self.meshes)
            .finish()
    }
}

#[derive(Default)]
pub(super) struct State {
    job: jobs::Job,
    source: Option<Source>,
    spectrum: Option<Arc<Spectrum>>,
    pick: Option<Pick>,
    iso: Option<f32>,
    surface: Option<OrbitalSurface>,
    // Keep one alternate for comparisons such as HOMO → LUMO → HOMO.
    previous: Option<OrbitalSurface>,
    hidden: bool,
    error: Option<String>,
}

impl State {
    fn begin(&mut self, source: Source, pick: Option<Pick>) -> (u64, Cancel) {
        let cancel = self.job.start().xtb;
        self.source = Some(source);
        self.pick = pick;
        if let Some(surface) = self.surface.take() {
            self.previous = Some(surface);
        }
        self.error = None;
        self.hidden = false;
        (self.job.id, cancel)
    }

    pub(super) fn clear(&mut self) {
        self.job.cancel();
        // Keep the job counter monotonic across edits and undo.
        self.source = None;
        self.spectrum = None;
        self.pick = None;
        self.iso = None;
        self.surface = None;
        self.previous = None;
        self.error = None;
        self.hidden = false;
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

impl Spectrum {
    fn compute(
        exe: &Path,
        structure: &Structure,
        config: &ComputeConfig,
        cancel: &Cancel,
    ) -> Result<Self, String> {
        let (mut job, _, _) = compute::native_job(structure, config)?;
        let frame = structure
            .to_qc_frame(job.charge, job.uhf + 1)
            .ok_or("Invalid atom coordinates, charge or spin for a GFN2-xTB single point.")?;
        job.properties = Some(Properties {
            gradient: false,
            bond_orders: false,
            orbitals: OrbitalOutput::All,
        });
        let (report, warning) =
            run_with_spin(exe, job, cancel, |_| {}).map_err(|e| e.to_string())?;
        let orbitals = report
            .computed
            .orbitals
            .ok_or("GFN2-xTB did not return orbitals.")?;
        orbitals.validate(&frame).map_err(|e| e.to_string())?;
        let columns = columns(&orbitals);
        Ok(Self {
            positions: frame.positions_angstrom,
            orbitals,
            columns,
            warning,
        })
    }

    fn preview(
        self: Arc<Self>,
        pick: Option<Pick>,
        iso: f32,
        cancel: &Cancel,
    ) -> Result<Arc<Preview>, String> {
        let (column, level) = match pick {
            Some(pick) => pick,
            None => {
                let first = self
                    .columns
                    .first()
                    .ok_or("No orbital levels were returned.")?;
                (0, first.homo().or_else(|| first.lumo()).unwrap_or(0))
            }
        };
        let spin = self
            .columns
            .get(column)
            .filter(|c| level < c.energies_ev.len())
            .ok_or("This orbital level is unavailable.")?
            .spin;
        let meshes = field::build(&self.orbitals, spin, level, &self.positions, iso, cancel);
        Ok(Arc::new(Preview {
            spectrum: self,
            pick: (column, level),
            meshes,
        }))
    }
}

impl Studio {
    fn orbital_frame(&self) -> Option<(u64, usize)> {
        self.compute_result
            .as_ref()
            .filter(|r| r.current_frame().is_some())
            .map(|r| (self.compute_result_rev, r.active_frame))
    }

    fn orbital_source(&self) -> Source {
        Source {
            geometry: self.geometry_state_id,
            preview: if self.page == InspectorPage::Compute {
                self.orbital_frame()
            } else {
                None
            },
        }
    }

    // Compare against the calculation's frame even off Compute. Navigating
    // away only hides it. A first result supersedes a working-geometry job.
    pub(super) fn discard_stale_orbitals(&mut self) {
        let Some(source) = self.orbitals.source else {
            return;
        };
        // Keep one finished surface while browsing this trajectory. current_orbitals
        // still requires the exact image. Work in progress belongs to the active frame.
        let valid_frame = match source.preview {
            Some((revision, index)) => {
                revision == self.compute_result_rev
                    && self.compute_result.as_ref().is_some_and(|result| {
                        index < result.frames.len()
                            && (index == result.active_frame || self.orbitals.surface.is_some())
                    })
            }
            None => self.orbital_frame().is_none(),
        };
        if source.geometry != self.geometry_state_id || !valid_frame {
            self.orbitals.clear();
        }
    }

    fn current_orbitals(&self) -> Option<&State> {
        (self.orbitals.source == Some(self.orbital_source())).then_some(&self.orbitals)
    }

    pub(super) fn orbital_columns(&self) -> &[Column] {
        self.current_orbitals()
            .and_then(|s| s.spectrum.as_ref())
            .map_or(&[], |s| s.columns.as_slice())
    }
    // Retain the layout while browsing, without exposing another image's
    // levels as the active calculation or letting it paint on this frame.
    pub(super) fn orbitals_on_other_frame(&self) -> Option<(usize, &[Column])> {
        let (revision, index) = self.orbitals.source?.preview?;
        let (current, frame) = self.orbital_frame()?;
        if revision != current || index == frame || self.orbitals.surface.is_none() {
            return None;
        }
        Some((index, &self.orbitals.spectrum.as_ref()?.columns))
    }

    pub(super) fn selected_orbital(&self) -> Option<Pick> {
        self.current_orbitals()?.pick
    }
    pub(super) fn orbital_isovalue(&self) -> f32 {
        self.current_orbitals().and_then(|s| s.iso).unwrap_or(ISO)
    }
    pub(super) fn orbital_running(&self) -> bool {
        self.current_orbitals().is_some_and(|s| s.job.running())
    }
    pub(super) fn orbital_error(&self) -> Option<&str> {
        self.current_orbitals()?.error.as_deref()
    }
    pub(super) fn orbital_warning(&self) -> Option<&str> {
        self.current_orbitals()?
            .spectrum
            .as_ref()?
            .warning
            .as_deref()
    }
    pub(super) fn visible_orbital(&self) -> Option<&OrbitalSurface> {
        let s = self.current_orbitals()?;
        if s.hidden || self.orbital_geometry_issue().is_some() {
            return None;
        }
        s.surface.as_ref()
    }

    fn orbital_geometry_issue(&self) -> Option<&'static str> {
        if self.structure.atoms.is_empty() {
            return Some("Build or import a molecule first.");
        }
        if self.structure.cell.is_some() {
            return Some("GFN2-xTB orbitals require a nonperiodic molecule.");
        }
        if self.render_style == RenderStyle::Wireframe {
            return Some("Switch from Wireframe to a solid atom style to show orbitals.");
        }
        if self.page == InspectorPage::Compute
            && let Some(result) = &self.compute_result
        {
            if self.mode_animating
                || (self.mode_phase != 0. && result.modes.get(self.active_mode).is_some())
            {
                return Some("Stop the animation and reselect a mode to reset its displacement.");
            }
            if let Some(frame) = result.current_frame() {
                let structure = self.pre_apply_structure.as_ref().unwrap_or(&self.structure);
                if frame.cell.is_some() || structure.cell.is_some() {
                    return Some("GFN2-xTB orbitals require a nonperiodic molecule.");
                }
                if frame.coords.len() != structure.atoms.len() {
                    return Some("The displayed frame does not match the atoms.");
                }
            }
        }
        None
    }

    pub(super) fn orbital_unavailable(&self) -> Option<&'static str> {
        if self.dragging_snapshot.is_some() {
            return Some("Finish moving atoms first.");
        }
        self.orbital_geometry_issue()
            .or_else(|| XtbMethod::Gfn2Xtb.input_unavailability(self.engine_input()))
            .or_else(|| BackendFamily::Xtb.unavailability(false))
    }

    fn orbital_structure(&self) -> Result<Structure, String> {
        if let Some(reason) = self.orbital_geometry_issue() {
            return Err(reason.into());
        }
        // Match view::viewport exactly, including the original atom order in
        // previews after Apply. Never take the final frame unconditionally.
        if self.page == InspectorPage::Compute
            && let Some(frame) = self.compute_result.as_ref().and_then(|r| r.current_frame())
        {
            let mut structure = self
                .pre_apply_structure
                .as_ref()
                .unwrap_or(&self.structure)
                .clone();
            for (atom, &pos) in structure.atoms.iter_mut().zip(&frame.coords) {
                atom.xyz = pos;
            }
            return Ok(structure);
        }
        Ok(self.structure.clone())
    }

    pub(super) fn finish_orbital(&mut self, id: u64, result: Result<Arc<Preview>, String>) {
        if !self.orbitals.job.finish(id) {
            return;
        }
        self.discard_stale_orbitals();
        if self.orbitals.source.is_none() {
            return;
        }
        let state = &mut self.orbitals;
        let ready = match result {
            Ok(ready) => ready,
            Err(reason) => {
                state.error = Some(reason);
                return;
            }
        };
        state.spectrum = Some(ready.spectrum.clone());
        state.pick = Some(ready.pick);
        let (column, level) = ready.pick;
        let meshes = match &ready.meshes {
            Ok(meshes) => meshes.clone(),
            Err(reason) => {
                state.error = Some(reason.clone());
                return;
            }
        };
        state.surface = Some(OrbitalSurface {
            id,
            meshes,
            figure: Figure {
                orbital: OrbitalRef {
                    result: format!("studio-gfn2-{id}"),
                    spin: displayed_spin(column),
                    index: level as u32,
                    localized: false,
                },
                iso: state.iso.unwrap_or(ISO),
                look: Default::default(),
                snapshot: None,
            },
        });
    }

    pub(super) fn toggle_orbital(&mut self) {
        if self.current_orbitals().is_some_and(|s| s.surface.is_some()) {
            self.orbitals.hidden = !self.orbitals.hidden;
        }
    }

    pub(super) fn suspend_move_orbitals(&mut self) -> Option<State> {
        self.orbitals.spectrum.as_ref()?;
        self.cancel_orbital();
        let held = std::mem::take(&mut self.orbitals);
        // A committed move drops the held state. Never reuse its worker ID.
        self.orbitals.job.id = held.job.id;
        Some(held)
    }

    pub(super) fn restore_move_orbitals(&mut self, mut held: State) {
        // The exact same trajectory now has a fresh display revision.
        if let Some(Source {
            preview: Some((revision, _)),
            ..
        }) = &mut held.source
        {
            *revision = self.compute_result_rev;
        }
        self.orbitals = held;
        self.discard_stale_orbitals();
    }

    pub(super) fn cancel_orbital(&mut self) {
        if self.orbitals.job.cancel() {
            self.orbitals.error = Some(if self.orbitals.pick.is_some() {
                "Surface build canceled. Select a level or isovalue to retry.".into()
            } else {
                "Orbital calculation canceled.".into()
            });
        }
    }
}

impl App {
    pub(super) fn studio_orbital(&mut self, action: Action) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if let Some(reason) = studio.orbital_unavailable() {
            studio.status = reason.into();
            return Task::none();
        }
        if studio.orbital_running() {
            return Task::none();
        }
        let (pick, iso) = match action {
            Action::RunOrbitals => (None, studio.orbital_isovalue()),
            Action::SelectOrbital(column, level) => {
                (Some((column, level)), studio.orbital_isovalue())
            }
            Action::SetOrbitalIsovalue(index) => {
                let (Some(pick), Some(&iso)) = (studio.selected_orbital(), PRESETS.get(index))
                else {
                    return Task::none();
                };
                (Some(pick), iso)
            }
            _ => return Task::none(),
        };
        let source = studio.orbital_source();
        let tab = self.tab.id;
        let state = &mut studio.orbitals;
        let request = if let Some((column, level)) = pick {
            let Some(spectrum) = state.spectrum.as_ref().filter(|s| {
                state.source == Some(source)
                    && s.columns
                        .get(column)
                        .is_some_and(|c| level < c.energies_ev.len())
            }) else {
                return Task::none();
            };
            // The spectrum already belongs to this geometry and frame. Reuse
            // both mesh resolutions only for the exact spin, row and contour.
            let matches = |s: &OrbitalSurface| {
                let orbital = &s.figure.orbital;
                orbital.spin == displayed_spin(column)
                    && orbital.index as usize == level
                    && s.figure.iso == iso
            };
            if state.previous.as_ref().is_some_and(matches) {
                std::mem::swap(&mut state.surface, &mut state.previous);
            }
            if state.surface.as_ref().is_some_and(matches) {
                state.pick = pick;
                state.iso = Some(iso);
                state.error = None;
                state.hidden = false;
                return Task::none();
            }
            Request::Select(spectrum.clone(), (column, level))
        } else {
            state.clear();
            let structure = match studio.orbital_structure() {
                Ok(s) => s,
                Err(reason) => {
                    studio.status = reason;
                    return Task::none();
                }
            };
            let config = ComputeConfig {
                family: BackendFamily::Xtb,
                xtb_method: XtbMethod::Gfn2Xtb,
                task: ComputeTask::SinglePoint,
                threads: self.xtb.settings.threads(),
                ..studio.compute.clone()
            };
            Request::Compute(Box::new((structure, config)))
        };
        // Keep the requested isovalue even when this level has no surface.
        studio.orbitals.iso = Some(iso);
        let (id, cancel) = studio.orbitals.begin(source, pick);
        let future = jobs::background("GFN2-xTB orbitals", move || match request {
            Request::Select(spectrum, pick) => spectrum.preview(Some(pick), iso, &cancel),
            Request::Compute(input) => {
                #[cfg(not(test))]
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                // The test harness cannot act as an xTB worker.
                #[cfg(test)]
                let exe = std::env::var_os("RESHIKI_XTB_EXECUTABLE")
                    .map(std::path::PathBuf::from)
                    .ok_or("Set RESHIKI_XTB_EXECUTABLE to an xTB-enabled ReShiki binary.")?;
                let spectrum = Spectrum::compute(&exe, &input.0, &input.1, &cancel)?;
                Arc::new(spectrum).preview(None, iso, &cancel)
            }
        });
        Task::perform(future, move |result| {
            Message::Tab(
                tab,
                Box::new(Message::Studio3d(Action::OrbitalFinished(tab, id, result))),
            )
        })
    }
}

enum Request {
    Compute(Box<(Structure, ComputeConfig)>),
    Select(Arc<Spectrum>, Pick),
}

#[cfg(test)]
mod tests;
