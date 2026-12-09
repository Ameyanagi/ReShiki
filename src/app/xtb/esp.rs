//! Compute and place a density-mapped ESP surface from the Summary tab.

use super::palette::Shown;
use crate::app::{App, Message};
use iced::{
    Alignment, Element, Length, Task,
    widget::{row, text},
};
use reshiki::{
    models3d::surface::volume::{ComputedEsp, Field, Volume},
    qcdata::{CalcResult, Frame, Orbitals, Settings, XtbMethod, esp::occupied_rows},
    science,
};
use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering},
};

#[cfg(target_arch = "wasm32")]
use reshiki::browser_worker::Cancel;
#[cfg(not(target_arch = "wasm32"))]
use {
    iced::futures::{StreamExt, channel::mpsc, stream},
    reshiki::qcdata::{ANGSTROM_PER_BOHR, Beta, OrbitalSet, esp::Occupied},
    reshiki_xtb_worker::client::Cancel,
    std::{collections::BTreeMap, path::Path},
};

const GFN_FF_HINT: &str =
    "GFN-FF has no electron density for an ESP. Rerun with GFN2-xTB or g-xTB.";
const MISSING_RESULT: &str = "The ESP can't be rebuilt because its calculation is gone.";
const MISSING_ROWS: &str = "The ESP can't be rebuilt because occupied orbitals are missing.";

#[cfg(not(target_arch = "wasm32"))]
const ISO: f32 = 0.001;

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Toggle,
    #[cfg(not(target_arch = "wasm32"))]
    Progress(u64, Progress),
    Done(u64, Result<Output, String>),
    Cancel,
}

#[derive(Clone, Debug)]
pub(crate) enum Output {
    #[cfg(not(target_arch = "wasm32"))]
    Place(Box<(Volume, Option<Orbitals>)>),
    Rebuild([Arc<Field>; 2]),
}

pub(super) fn send(action: Action) -> Message {
    Message::Xtb(super::Action::Esp(action))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Progress {
    Orbitals,
    Density,
    Potential(u8),
}

pub(in crate::app) struct Active {
    serial: u64,
    epoch: u64,
    row: u64,
    result: Weak<CalcResult>,
    rebuild: Option<Rebuild>,
    cancel: Cancel,
    progress: Progress,
}

#[derive(Clone)]
pub(in crate::app) struct Rebuild {
    model: usize,
    geometry: Arc<Frame>,
    recipe: ComputedEsp,
}

impl Rebuild {
    fn matches(&self, model: usize, volume: &Volume) -> bool {
        self.model == model
            && Arc::ptr_eq(&self.geometry, &volume.geometry)
            && volume.computed.as_ref() == Some(&self.recipe)
            && volume.needs_esp_fields()
    }

    fn volume<'a>(&self, app: &'a App) -> Option<&'a Volume> {
        let volume = app.tab.doc.models.get(self.model)?.volume.as_ref()?;
        self.matches(self.model, volume).then_some(volume)
    }
}

impl Active {
    fn entry<'a>(&self, app: &'a App) -> Option<(usize, &'a science::Stored)> {
        if self.epoch != app.tab.file_epoch {
            return None;
        }
        app.tab
            .doc
            .science
            .results
            .iter()
            .enumerate()
            .find(|(_, stored)| {
                self.row == stored.row && self.result.as_ptr() == Arc::as_ptr(&stored.result)
            })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn target(&self, app: &App) -> Option<(usize, usize, bool)> {
        let entry = self.entry(app)?;
        let shown = app.xtb_result(entry)?;
        Some((
            app.xtb_esp_target(&shown).ok()?,
            shown.index,
            matches!(shown.stored.result.settings, Settings::Xtb(_)),
        ))
    }

    fn matches(&self, app: &App) -> bool {
        if let Some(rebuild) = &self.rebuild {
            return rebuild.volume(app).is_some() && self.entry(app).is_some();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.target(app).is_some()
        }
        #[cfg(target_arch = "wasm32")]
        false
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.cancel.cancel();
        #[cfg(target_arch = "wasm32")]
        self.cancel.stop();
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Reply {
    serial: u64,
    tx: mpsc::UnboundedSender<Action>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Reply {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.tx.unbounded_send(Action::Done(
                self.serial,
                Err("The calculation stopped unexpectedly".into()),
            ));
        }
    }
}

impl App {
    fn xtb_esp_model(&self, shown: &Shown<'_>) -> Option<usize> {
        self.xtb_model(*shown.atoms.iter().flatten().next()?)
    }

    pub(super) fn xtb_esp_placed(&self, shown: &Shown<'_>) -> Option<usize> {
        let index = self.xtb_esp_model(shown)?;
        let computed = self
            .tab
            .doc
            .models
            .get(index)?
            .volume
            .as_ref()?
            .computed
            .as_ref()?;
        (computed.result == science::result_key(&shown.stored.result)).then_some(index)
    }

    pub(in crate::app) fn xtb_esp_controls_index(&self) -> Option<usize> {
        self.xtb_view_visible(super::View::Summary).then_some(())?;
        self.xtb_esp_placed(&self.xtb_shown()?)
    }

    pub(super) fn xtb_esp_target(&self, shown: &Shown<'_>) -> Result<usize, String> {
        let result = &shown.stored.result;
        if matches!(&result.settings, Settings::Xtb(settings) if settings.method == XtbMethod::GfnFf)
        {
            return Err(GFN_FF_HINT.into());
        }
        if shown.stale {
            return Err(
                "The molecule changed after this calculation. Recalculate to show ESP.".into(),
            );
        }
        if let Some(bytes) = result.omitted_bytes {
            return Err(format!(
                "Not saved in the file ({}). Reopen the original file to show ESP.",
                super::results::size(bytes),
            ));
        }
        if cfg!(target_arch = "wasm32") {
            return Err("ESP surfaces are calculated in the desktop app.".into());
        }
        let index = self
            .xtb_esp_model(shown)
            .ok_or("The molecule has no current 3D model to show ESP on.")?;
        let model = self
            .tab
            .doc
            .models
            .get(index)
            .ok_or("The 3D model is unavailable.")?;
        if !super::model_matches(model, shown.atoms, &shown.frame.positions_angstrom) {
            return Err(
                "The 3D model shows another geometry than this result. Use the result's geometry in Steps to show ESP."
                    .into(),
            );
        }
        let Some(orbitals) = &result.orbitals else {
            return Err("This result has no orbital data for an ESP surface.".into());
        };
        if orbitals.basis.is_none() && !matches!(result.settings, Settings::Xtb(_)) {
            return Err("This result has no orbital data for an ESP surface.".into());
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(result.settings, Settings::Xtb(_))
            && let Some(hint) = super::unavailable()
            && needs_worker(orbitals)
        {
            return Err(hint.into());
        }
        Ok(index)
    }

    pub(super) fn xtb_esp_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Toggle => {
                if self.xtb_failed().is_some() || !self.xtb_drawing_idle() {
                    return Task::none();
                }
                let Some(shown) = self.xtb_shown() else {
                    return Task::none();
                };
                if let Some(index) = self.xtb_esp_placed(&shown) {
                    self.xtb_esp_remove(index);
                    return Task::none();
                }
                #[cfg(not(target_arch = "wasm32"))]
                if self.tab.xtb.esp.is_none() && self.xtb_esp_target(&shown).is_ok() {
                    return self.xtb_esp_begin(
                        shown.stored.row,
                        Arc::clone(&shown.stored.result),
                        Arc::clone(shown.frame),
                    );
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Progress(serial, progress) => {
                if let Some(active) = &mut self.tab.xtb.esp
                    && active.serial == serial
                {
                    active.progress = active.progress.max(progress);
                }
            }
            Action::Done(serial, outcome) => {
                let Some(active) = self.tab.xtb.esp.take_if(|job| job.serial == serial) else {
                    return Task::none();
                };
                if let Some(rebuild) = &active.rebuild {
                    if active.matches(self) {
                        self.xtb_esp_install(rebuild, outcome);
                    }
                } else {
                    #[cfg(not(target_arch = "wasm32"))]
                    if !self.xtb_drawing_idle() {
                        self.status = "Finish the current edit, then show the ESP surface.".into();
                        self.error = false;
                    } else if let Some((index, result, minimal_basis)) = active.target(self) {
                        self.xtb_esp_place(index, result, minimal_basis, outcome);
                    } else {
                        self.status = "ESP calculation canceled".into();
                        self.error = false;
                    }
                }
            }
            Action::Cancel => {
                if let Some(active) = self.tab.xtb.esp.take() {
                    if let Some(rebuild) = &active.rebuild {
                        self.tab
                            .xtb
                            .esp_notes
                            .push((rebuild.clone(), "ESP rebuild canceled.".into()));
                    } else {
                        self.status = "ESP calculation canceled".into();
                        self.error = false;
                    }
                }
            }
        }
        Task::none()
    }

    pub(in crate::app) fn xtb_esp_remove(&mut self, index: usize) {
        if !self.xtb_drawing_idle() {
            return;
        }
        let before = self.tab.doc.clone();
        let Some(model) = self.tab.doc.models.get_mut(index) else {
            return;
        };
        let Some(volume) = model
            .volume
            .as_mut()
            .filter(|volume| volume.computed.is_some())
        else {
            return;
        };
        volume.remove_computed();
        if volume.fields.is_empty() {
            model.volume = None;
        }
        self.changed(before);
        if !self.error {
            self.tab.history.set_last_operation("Remove ESP surface");
            self.status = "Removed the ESP surface".into();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_esp_place(
        &mut self,
        index: usize,
        result: usize,
        minimal_basis: bool,
        outcome: Result<Output, String>,
    ) {
        match outcome {
            Ok(Output::Place(placement)) => {
                let (volume, orbitals) = *placement;
                let before = self.tab.doc.clone();
                if self.attach_volume(index, volume) {
                    if let Some(orbitals) = orbitals
                        && let Some(stored) = self.tab.doc.science.results.get_mut(result)
                    {
                        Arc::make_mut(&mut stored.result).orbitals = Some(orbitals);
                    }
                    self.changed(before);
                    if !self.error {
                        self.tab.history.set_last_operation("Place ESP surface");
                        self.status = if minimal_basis {
                            "Placed the ESP surface · qualitative (minimal basis)"
                        } else {
                            "Placed the ESP surface"
                        }
                        .into();
                    }
                }
            }
            Err(error) => {
                self.status = format!("Could not calculate the ESP surface: {error}");
                self.error = true;
            }
            Ok(Output::Rebuild(_)) => {}
        }
    }

    fn xtb_esp_install(&mut self, rebuild: &Rebuild, outcome: Result<Output, String>) {
        let error = match outcome {
            Ok(Output::Rebuild(fields)) => {
                if let Some(volume) = self
                    .tab
                    .doc
                    .models
                    .get_mut(rebuild.model)
                    .and_then(|model| model.volume.as_mut())
                {
                    volume.fields = fields.into();
                }
                match reshiki::models3d::validate(&self.tab.doc) {
                    Ok(()) => {
                        self.invalidate_cube_sync();
                        return;
                    }
                    Err(error) => {
                        if let Some(volume) = self
                            .tab
                            .doc
                            .models
                            .get_mut(rebuild.model)
                            .and_then(|model| model.volume.as_mut())
                        {
                            volume.fields.clear();
                        }
                        error
                    }
                }
            }
            Err(error) => error,
            #[cfg(not(target_arch = "wasm32"))]
            Ok(Output::Place(..)) => return,
        };
        self.tab.xtb.esp_notes.push((
            rebuild.clone(),
            format!("Could not rebuild the ESP surface ({error})"),
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_esp_begin(
        &mut self,
        row: u64,
        result: Arc<CalcResult>,
        frame: Arc<Frame>,
    ) -> Task<Message> {
        self.xtb_esp_start(row, result, frame, None)
    }

    fn xtb_esp_start(
        &mut self,
        row: u64,
        result: Arc<CalcResult>,
        frame: Arc<Frame>,
        rebuild: Option<Rebuild>,
    ) -> Task<Message> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let cancel = Cancel::default();
        self.tab.xtb.esp = Some(Active {
            serial,
            epoch: self.tab.file_epoch,
            row,
            result: Arc::downgrade(&result),
            progress: if rebuild.is_some() {
                Progress::Density
            } else {
                Progress::Orbitals
            },
            rebuild: rebuild.clone(),
            cancel: cancel.clone(),
        });
        #[cfg(target_arch = "wasm32")]
        {
            Task::perform(
                async move {
                    let rebuild = rebuild.ok_or("The saved ESP recipe is missing")?;
                    let orbitals = result.orbitals.as_ref().ok_or(MISSING_ROWS)?;
                    reshiki::browser_render::cube::esp_fields(
                        &frame,
                        orbitals,
                        &rebuild.recipe,
                        &cancel,
                    )
                    .await
                    .map(Output::Rebuild)
                },
                move |outcome| send(Action::Done(serial, outcome)),
            )
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let events = stream::once(async move {
                let (tx, rx) = mpsc::unbounded();
                let failed = tx.clone();
                let spawned = std::thread::Builder::new()
                    .name("xtb-esp".into())
                    .spawn(move || {
                        let reply = Reply { serial, tx };
                        let report = |progress| {
                            if reply
                                .tx
                                .unbounded_send(Action::Progress(serial, progress))
                                .is_err()
                            {
                                cancel.cancel();
                            }
                        };
                        let outcome = if let Some(rebuild) = rebuild {
                            rebuild_fields(&frame, &result, &rebuild.recipe, &cancel, &report)
                                .map(Output::Rebuild)
                        } else {
                            std::env::current_exe()
                                .map_err(|error| error.to_string())
                                .and_then(|worker| {
                                    calculate(&worker, &result, &frame, &cancel, &report)
                                })
                                .map(|placement| Output::Place(Box::new(placement)))
                        };
                        let _ = reply.tx.unbounded_send(Action::Done(serial, outcome));
                    });
                if let Err(error) = spawned {
                    let _ = failed.unbounded_send(Action::Done(serial, Err(error.to_string())));
                }
                rx
            });
            Task::run(events.flatten(), send)
        }
    }

    pub(in crate::app) fn xtb_esp_cancel(&mut self) {
        if let Some(active) = self.tab.xtb.esp.take()
            && active.rebuild.is_none()
        {
            self.status = "ESP calculation canceled".into();
            self.error = false;
        }
    }

    pub(in crate::app) fn xtb_esp_sync(&mut self) -> Task<Message> {
        if let Some(active) = &self.tab.xtb.esp {
            if active.matches(self) {
                return Task::none();
            }
            self.xtb_esp_cancel();
        }
        let next = self
            .tab
            .doc
            .models
            .iter()
            .enumerate()
            .find_map(|(model, entry)| {
                let volume = entry.volume.as_ref().filter(|v| v.needs_esp_fields())?;
                let recipe = volume.computed.as_ref()?;
                if self.esp_rebuild_note(model, volume).is_some() {
                    return None;
                }
                let stored = self.esp_rebuild_result(volume, recipe).ok()?;
                Some((
                    stored.row,
                    Arc::clone(&stored.result),
                    Rebuild {
                        model,
                        geometry: Arc::clone(&volume.geometry),
                        recipe: recipe.clone(),
                    },
                ))
            });
        if let Some((row, result, rebuild)) = next {
            self.xtb_esp_start(row, result, Arc::clone(&rebuild.geometry), Some(rebuild))
        } else {
            Task::none()
        }
    }

    fn esp_rebuild_result(
        &self,
        volume: &Volume,
        recipe: &ComputedEsp,
    ) -> Result<&science::Stored, &'static str> {
        let mut error = MISSING_RESULT;
        let frame = volume.geometry.hash();
        for stored in self.tab.doc.science.results.iter().rev() {
            if stored.result.frame != frame || science::result_key(&stored.result) != recipe.result
            {
                continue;
            }
            if stored.result.orbitals.as_ref().is_some_and(complete_rows) {
                return Ok(stored);
            }
            error = MISSING_ROWS;
        }
        Err(error)
    }

    fn esp_rebuild_note(&self, index: usize, volume: &Volume) -> Option<&str> {
        self.tab
            .xtb
            .esp_notes
            .iter()
            .find(|(rebuild, _)| rebuild.matches(index, volume))
            .map(|(_, note)| note.as_str())
    }

    pub(in crate::app) fn xtb_esp_rebuild_controls(
        &self,
        index: usize,
    ) -> Option<Element<'_, Message>> {
        let volume = self.tab.doc.models.get(index)?.volume.as_ref()?;
        if self
            .tab
            .xtb
            .esp
            .as_ref()
            .and_then(|job| job.rebuild.as_ref())
            .is_some_and(|rebuild| rebuild.matches(index, volume))
        {
            return self.esp_progress_line();
        }
        let note = self
            .esp_rebuild_note(index, volume)
            .or_else(|| {
                self.esp_rebuild_result(volume, volume.computed.as_ref()?)
                    .err()
            })
            .unwrap_or("Waiting to rebuild the ESP surface…");
        Some(
            text(note)
                .size(12)
                .style(crate::app::workspace::muted_text)
                .into(),
        )
    }

    pub(super) fn xtb_esp_progress(&self) -> Option<Element<'_, Message>> {
        self.tab.xtb.esp.as_ref()?.rebuild.is_none().then_some(())?;
        self.esp_progress_line()
    }

    fn esp_progress_line(&self) -> Option<Element<'_, Message>> {
        let active = self.tab.xtb.esp.as_ref()?;
        let message = match active.progress {
            Progress::Orbitals => "Computing orbitals…".into(),
            Progress::Density if cfg!(target_arch = "wasm32") => "Rebuilding ESP surface…".into(),
            Progress::Density => "Electron density…".into(),
            Progress::Potential(percent) => format!("Electrostatic potential… {percent}%"),
        };
        Some(
            row![
                text(message).size(12).width(Length::Fill),
                crate::app::workspace::accessible_command(
                    "xtb-esp-cancel",
                    if active.rebuild.is_some() {
                        "Cancel ESP rebuild"
                    } else {
                        "Cancel ESP calculation"
                    },
                    "Cancel"
                )
                .on_press(send(Action::Cancel)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        )
    }
}

fn complete_rows(orbitals: &Orbitals) -> bool {
    let available = |spin, index| {
        let set = match (&orbitals.beta, spin) {
            (reshiki::qcdata::Beta::Unrestricted(beta), reshiki::qcdata::Spin::Beta) => beta,
            _ => &orbitals.alpha,
        };
        set.rows.binary_search(&index).is_ok()
    };
    let mut rows = occupied_rows(orbitals).peekable();
    orbitals.basis.is_some()
        && rows.peek().is_some()
        && rows.all(|(spin, index)| available(spin, index))
}

#[cfg(not(target_arch = "wasm32"))]
fn rebuild_fields(
    frame: &Frame,
    result: &CalcResult,
    recipe: &ComputedEsp,
    cancel: &Cancel,
    report: &(dyn Fn(Progress) + Sync),
) -> Result<[Arc<Field>; 2], String> {
    let orbitals = result.orbitals.as_ref().ok_or(MISSING_ROWS)?;
    recipe
        .sample(frame, orbitals, cancel.flag(), &|n| {
            report(Progress::Potential(n))
        })?
        .map(|(fields, _)| fields)
        .ok_or_else(|| "The saved ESP grid is too large".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn needs_worker(orbitals: &Orbitals) -> bool {
    let missing = |set: &OrbitalSet, occupations: &[f64]| {
        (!set.energies_hartree.is_empty() && occupations.is_empty())
            || occupations
                .iter()
                .enumerate()
                .any(|(i, &n)| n > 0. && set.rows.binary_search(&(i as u32)).is_err())
    };
    orbitals.basis.is_none()
        || missing(&orbitals.alpha, &orbitals.alpha.occupations)
        || match &orbitals.beta {
            Beta::Restricted => false,
            Beta::SameOrbitals { occupations } => missing(&orbitals.alpha, occupations),
            Beta::Unrestricted(beta) => missing(beta, &beta.occupations),
        }
}

#[cfg(not(target_arch = "wasm32"))]
fn calculate(
    worker: &Path,
    result: &CalcResult,
    frame: &Arc<Frame>,
    cancel: &Cancel,
    report: &(dyn Fn(Progress) + Sync),
) -> Result<(Volume, Option<Orbitals>), String> {
    if cancel.is_cancelled() {
        return Err("ESP calculation canceled".into());
    }
    let stored = result
        .orbitals
        .as_ref()
        .ok_or("This result has no orbital levels")?;
    let updated = match Occupied::new(frame, stored) {
        Ok(_) => None,
        Err(error) if !matches!(result.settings, Settings::Xtb(_)) => return Err(error.to_string()),
        Err(_) => {
            let mut rows: Vec<_> = occupied_rows(stored).map(|(_, row)| row).collect();
            rows.sort_unstable();
            rows.dedup();
            let recomputed = reshiki_xtb_jobs::orbitals::recompute_with_worker(
                worker, result, frame, rows, cancel,
            )?;
            Some(merge_rows(stored, recomputed)?)
        }
    };
    // Sample with the same precision the native file keeps for coefficients.
    let mut orbitals = updated.as_ref().unwrap_or(stored).clone();
    let beta = match &mut orbitals.beta {
        Beta::Unrestricted(beta) => Some(beta),
        _ => None,
    };
    for set in std::iter::once(&mut orbitals.alpha).chain(beta) {
        for value in &mut set.coefficients {
            *value = f64::from(*value as f32);
        }
    }
    report(Progress::Density);
    let mut recipe = ComputedEsp {
        result: science::result_key(result),
        iso: ISO,
        step: (0.25 * ANGSTROM_PER_BOHR) as f32,
        density: 0,
        potential: 1,
    };
    for _ in 0..5 {
        if let Some((fields, placed)) = recipe.sample(frame, &orbitals, cancel.flag(), &|n| {
            report(Progress::Potential(n));
        })? {
            return Ok((
                Volume {
                    geometry: Arc::clone(frame),
                    fields: fields.into(),
                    placed: Some(placed),
                    snapshot: None,
                    panels: vec![],
                    computed: Some(recipe),
                },
                updated,
            ));
        }
        recipe.step *= 1.25;
    }
    Err("The molecule is too large for the ESP grid.".into())
}

#[cfg(not(target_arch = "wasm32"))]
fn merge_rows(stored: &Orbitals, recomputed: Orbitals) -> Result<Orbitals, String> {
    let basis = recomputed
        .basis
        .ok_or("The xTB worker returned no orbital basis")?;
    if stored.basis.as_ref().is_some_and(|stored| stored != &basis)
        || std::mem::discriminant(&stored.beta) != std::mem::discriminant(&recomputed.beta)
    {
        return Err("The recomputed orbitals differ from the stored basis or spin channels".into());
    }
    let mut orbitals = stored.clone();
    let aos = basis
        .shells
        .iter()
        .map(reshiki::qcdata::Shell::n_functions)
        .sum();
    let merge = |stored: &mut OrbitalSet, recomputed: OrbitalSet| {
        let rows: BTreeMap<_, _> = recomputed
            .rows
            .into_iter()
            .zip(recomputed.coefficients.chunks_exact(aos))
            .chain(
                stored
                    .rows
                    .iter()
                    .copied()
                    .zip(stored.coefficients.chunks_exact(aos)),
            )
            .collect();
        let (indices, coefficients) = rows.into_iter().unzip::<_, _, Vec<_>, Vec<_>>();
        stored.rows = indices;
        stored.coefficients = coefficients.into_iter().flatten().copied().collect();
    };
    merge(&mut orbitals.alpha, recomputed.alpha);
    if let (Beta::Unrestricted(stored), Beta::Unrestricted(recomputed)) =
        (&mut orbitals.beta, recomputed.beta)
    {
        merge(stored, recomputed);
    }
    orbitals.basis = Some(basis);
    orbitals.core_electrons = recomputed.core_electrons;
    Ok(orbitals)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
