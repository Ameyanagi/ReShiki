//! Compute and place a density-mapped ESP surface from the Summary tab.

use super::palette::Shown;
use crate::app::{App, Message};
use iced::Task;
use reshiki::{
    qcdata::{Settings, XtbMethod},
    science,
};

#[cfg(not(target_arch = "wasm32"))]
use {
    iced::futures::{StreamExt, channel::mpsc, stream},
    iced::widget::{row, text},
    iced::{Alignment, Element, Length},
    reshiki::{
        models3d::surface::{
            density_volume,
            volume::{ComputedEsp, Volume, surface_esp},
        },
        qcdata::{
            ANGSTROM_PER_BOHR, Beta, CalcResult, Frame,
            esp::{Occupied, Potential, worker_count},
        },
    },
    reshiki_xtb_worker::client::Cancel,
    std::{
        path::Path,
        sync::{
            Arc, Weak,
            atomic::{AtomicU64, Ordering},
        },
    },
};

const GFN_FF_HINT: &str =
    "GFN-FF has no electron density for an ESP. Rerun with GFN2-xTB or g-xTB.";

#[cfg(not(target_arch = "wasm32"))]
const ISO: f32 = 0.001;
#[cfg(not(target_arch = "wasm32"))]
const MAX_DENSITY_SAMPLES: usize = 1_000_000;

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Toggle,
    #[cfg(not(target_arch = "wasm32"))]
    Progress(u64, Progress),
    #[cfg(not(target_arch = "wasm32"))]
    Done(u64, Result<Box<Volume>, String>),
    #[cfg(not(target_arch = "wasm32"))]
    Cancel,
}

pub(super) fn send(action: Action) -> Message {
    Message::Xtb(super::Action::Esp(action))
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Progress {
    Orbitals,
    Density,
    Potential(u8),
}

#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app) struct Active {
    serial: u64,
    epoch: u64,
    row: u64,
    result: Weak<CalcResult>,
    cancel: Cancel,
    progress: Progress,
}

#[cfg(not(target_arch = "wasm32"))]
impl Active {
    fn matches(&self, shown: &Shown<'_>, epoch: u64) -> bool {
        self.epoch == epoch
            && self.row == shown.stored.row
            && self.result.as_ptr() == Arc::as_ptr(&shown.stored.result)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.cancel();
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
        if let Some(hint) = super::unavailable() {
            return Err(hint.into());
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
        if result.orbitals.as_ref().is_none_or(|orbitals| {
            orbitals.basis.is_none() && !matches!(result.settings, Settings::Xtb(_))
        }) {
            return Err("This result has no orbital data for an ESP surface.".into());
        }
        Ok(index)
    }

    pub(super) fn xtb_esp_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Toggle => {
                if self.xtb_failed().is_some() || self.tab.busy || self.tab.optimization.is_some() {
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
                    && active.epoch == self.tab.file_epoch
                {
                    active.progress = active.progress.max(progress);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Done(serial, outcome) => {
                let Some(active) = self.tab.xtb.esp.take_if(|job| job.serial == serial) else {
                    return Task::none();
                };
                let Some(shown) = self.xtb_shown().filter(|shown| {
                    active.matches(shown, self.tab.file_epoch) && self.xtb_failed().is_none()
                }) else {
                    return Task::none();
                };
                let Ok(index) = self.xtb_esp_target(&shown) else {
                    return Task::none();
                };
                match outcome {
                    Ok(volume) => {
                        if self.place_volume(index, *volume) {
                            self.tab.history.set_last_operation("Place ESP surface");
                            self.status =
                                "Placed the ESP surface (qualitative, minimal basis)".into();
                        }
                    }
                    Err(error) => {
                        self.status = format!("Could not calculate the ESP surface: {error}");
                        self.error = true;
                    }
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Cancel => {
                if self.tab.xtb.esp.take().is_some() {
                    self.status = "ESP calculation canceled".into();
                    self.error = false;
                }
            }
        }
        Task::none()
    }

    fn xtb_esp_remove(&mut self, index: usize) {
        let before = self.tab.doc.clone();
        let Some(model) = self.tab.doc.models.get_mut(index) else {
            return;
        };
        if let Some(volume) = &mut model.volume {
            volume.remove_computed();
            if volume.fields.is_empty() {
                model.volume = None;
            }
        }
        self.changed(before);
        if !self.error {
            self.tab.history.set_last_operation("Remove ESP surface");
            self.status = "Removed the ESP surface".into();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_esp_begin(
        &mut self,
        row: u64,
        result: Arc<CalcResult>,
        frame: Arc<Frame>,
    ) -> Task<Message> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let cancel = Cancel::default();
        self.tab.xtb.esp = Some(Active {
            serial,
            epoch: self.tab.file_epoch,
            row,
            result: Arc::downgrade(&result),
            cancel: cancel.clone(),
            progress: Progress::Orbitals,
        });
        let events = stream::once(async move {
            let (tx, rx) = mpsc::unbounded();
            let failed = tx.clone();
            let spawned = std::thread::Builder::new()
                .name("xtb-esp".into())
                .spawn(move || {
                    let outcome = std::env::current_exe()
                        .map_err(|error| error.to_string())
                        .and_then(|worker| {
                            calculate(&worker, &result, &frame, &cancel, &|progress| {
                                if tx
                                    .unbounded_send(Action::Progress(serial, progress))
                                    .is_err()
                                {
                                    cancel.cancel();
                                }
                            })
                        });
                    let _ = tx.unbounded_send(Action::Done(serial, outcome.map(Box::new)));
                });
            if let Err(error) = spawned {
                let _ = failed.unbounded_send(Action::Done(serial, Err(error.to_string())));
            }
            rx
        });
        Task::run(events.flatten(), send)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app) fn xtb_esp_sync(&mut self) {
        if let Some(active) = &self.tab.xtb.esp
            && !self.xtb_shown().is_some_and(|shown| {
                active.matches(&shown, self.tab.file_epoch)
                    && self.xtb_esp_target(&shown).is_ok()
                    && self.xtb_failed().is_none()
            })
        {
            self.tab.xtb.esp = None;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn xtb_esp_progress(&self) -> Option<Element<'_, Message>> {
        let progress = self.tab.xtb.esp.as_ref()?.progress;
        let message = match progress {
            Progress::Orbitals => "Computing orbitals…".into(),
            Progress::Density => "Electron density…".into(),
            Progress::Potential(percent) => format!("Electrostatic potential… {percent}%"),
        };
        Some(
            row![
                text(message).size(12).width(Length::Fill),
                crate::app::workspace::accessible_command(
                    "xtb-esp-cancel",
                    "Cancel ESP calculation",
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

#[cfg(not(target_arch = "wasm32"))]
fn calculate(
    worker: &Path,
    result: &CalcResult,
    frame: &Arc<Frame>,
    cancel: &Cancel,
    report: &(dyn Fn(Progress) + Sync),
) -> Result<Volume, String> {
    if cancel.is_cancelled() {
        return Err("ESP calculation canceled".into());
    }
    let stored = result
        .orbitals
        .as_ref()
        .ok_or("This result has no orbital levels")?;
    let recomputed;
    let orbitals = match Occupied::new(frame, stored) {
        Ok(_) => stored,
        Err(error) if !matches!(result.settings, Settings::Xtb(_)) => return Err(error.to_string()),
        Err(_) => {
            let beta = match &stored.beta {
                Beta::Restricted => &[][..],
                Beta::SameOrbitals { occupations } => occupations,
                Beta::Unrestricted(set) => &set.occupations,
            };
            let rows = (0..stored.alpha.occupations.len().max(beta.len()))
                .filter(|&i| {
                    stored.alpha.occupations.get(i).is_some_and(|&n| n > 0.)
                        || beta.get(i).is_some_and(|&n| n > 0.)
                })
                .map(|i| i as u32)
                .collect();
            recomputed = reshiki_xtb_jobs::orbitals::recompute_with_worker(
                worker, result, frame, rows, cancel,
            )?;
            &recomputed
        }
    };
    report(Progress::Density);
    let workers = worker_count(usize::MAX).saturating_sub(1).max(1);
    let flag = cancel.flag();
    let mut step = (0.25 * ANGSTROM_PER_BOHR) as f32;
    for _ in 0..5 {
        if let Some((lattice, density)) = density_volume(
            frame,
            orbitals,
            ISO,
            step,
            MAX_DENSITY_SAMPLES,
            workers,
            flag,
        )? {
            report(Progress::Potential(0));
            let potential = Potential::new(frame, orbitals, flag).map_err(|e| e.to_string())?;
            let (fields, placed) =
                surface_esp(lattice, density, ISO, &potential, workers, flag, &|n| {
                    report(Progress::Potential(n));
                })?;
            return Ok(Volume {
                geometry: Arc::clone(frame),
                fields: fields.into(),
                placed: Some(placed),
                snapshot: None,
                panels: vec![],
                computed: Some(ComputedEsp {
                    result: science::result_key(result),
                    iso: ISO,
                    density: 0,
                    potential: 1,
                }),
            });
        }
        step *= 1.25;
    }
    Err("The molecule is too large for the ESP grid.".into())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
