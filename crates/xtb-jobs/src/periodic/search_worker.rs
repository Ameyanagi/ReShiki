//! Keep weights resident across cells, reopening Orb when the ordered nuclei change.
use super::*;
use crate::search::{SearchModel, Structure};
use reshiki_xtb_worker::protocol::{Conventions, MlipOpen, Open};

struct OrbWorker {
    session: Session,
    open: Open,
}

impl OrbWorker {
    fn start(
        exe: &Path,
        model: MlipOpen,
        steps: usize,
        threads: u32,
        cancel: &Cancel,
    ) -> Result<(Self, Engine), Failure> {
        let limits = Limits::for_trajectory(threads, steps);
        let (session, hello) = Session::start(exe, limits, cancel).map_err(worker_failure)?;
        let engine = hello
            .engine_for(Method::Mlip)
            .ok_or_else(|| worker_failure(Error::Unavailable))?;
        let open = Open {
            numbers: Vec::new(),
            positions: Vec::new(),
            charge: 0,
            // Recalculate the neutral electron parity on every new atom list.
            uhf: None,
            units: Units::Angstrom,
            method: Method::Mlip,
            conventions: Conventions::Axtb,
            scf: Default::default(),
            solvent: None,
            threads,
            gfnff: None,
            mlip: Some(model),
            heap_bytes: limits.heap_bytes,
        };
        Ok((Self { session, open }, engine))
    }

    fn bind(&mut self, frame: &Structure, cancel: &Cancel) -> Result<(), Failure> {
        if self.open.numbers != frame.numbers {
            self.open.numbers.clone_from(&frame.numbers);
            self.open.positions.clone_from(&frame.positions_ang);
            self.open.mlip.as_mut().unwrap().cell_ang = Some(frame.cell_ang);
            self.session
                .open(&self.open, cancel)
                .map_err(worker_failure)?;
        }
        Ok(())
    }
}

pub struct OrbBatch {
    pub energies_ev: Vec<f64>,
    pub engine: Engine,
    pub backend: String,
}

/// Evaluate neutral periodic frames in order. Errors carry a one-based frame index.
pub fn orb_batch_energies(
    exe: &Path,
    model: MlipOpen,
    frames: &[Structure],
    threads: u32,
    cancel: &Cancel,
) -> Result<OrbBatch, (usize, Failure)> {
    let (mut worker, engine) =
        OrbWorker::start(exe, model, frames.len(), threads, cancel).map_err(|e| (1, e))?;
    let mut energies_ev = Vec::with_capacity(frames.len());
    let mut labels = std::collections::BTreeSet::new();
    for (i, frame) in frames.iter().enumerate() {
        worker.bind(frame, cancel).map_err(|e| (i + 1, e))?;
        let request = Compute {
            positions: Some(frame.positions_ang.clone()),
            units: Units::Angstrom,
            cell_ang: Some(frame.cell_ang),
            gradient: false,
            ..Default::default()
        };
        let result = worker
            .session
            .compute(&request, cancel)
            .map_err(|e| (i + 1, worker_failure(e)))?;
        labels.insert(result.backend_label().to_owned());
        energies_ev.push(result.energy * HARTREE_TO_EV);
    }
    worker
        .session
        .close(cancel)
        .map_err(|e| (frames.len(), worker_failure(e)))?;
    Ok(OrbBatch {
        energies_ev,
        engine,
        backend: labels.into_iter().collect::<Vec<_>>().join(" / "),
    })
}

enum Evaluator {
    Orb(Box<OrbWorker>),
    Pet(Box<pet::Pet>),
    #[cfg(feature = "pet-native")]
    PetBatch(PetBatch),
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
    Mace(Box<mace::Mace>),
}

pub(crate) struct SearchWorker {
    evaluator: Evaluator,
    backend: String,
}

/// The ranking model's response before any relaxation changes the proposal.
#[derive(Debug, serde::Serialize)]
pub(crate) struct InputResponse {
    #[serde(rename = "input_energy_ev_per_atom")]
    pub energy_ev_per_atom: f64,
    #[serde(rename = "input_fmax_ev_per_ang")]
    pub fmax_ev_per_ang: f64,
    #[serde(rename = "input_stress_max_gpa")]
    pub stress_max_gpa: f64,
}

pub(crate) struct Relaxed {
    pub stop: CellStop,
    pub input: InputResponse,
    pub frame: CellOptFrame,
    pub evaluations: usize,
    pub backend: String,
}

impl SearchWorker {
    #[cfg(feature = "pet-native")]
    pub(crate) fn batched_pet(batch: PetBatch) -> Self {
        Self {
            backend: batch.backend.into(),
            evaluator: Evaluator::PetBatch(batch),
        }
    }

    pub fn open(
        exe: &Path,
        initial: &Structure,
        model: SearchModel,
        steps: usize,
        threads: u32,
        cancel: &Cancel,
    ) -> Result<Self, Failure> {
        let (evaluator, backend) = match model {
            SearchModel::Orb(open) => {
                let (worker, _) = OrbWorker::start(exe, open, steps, threads, cancel)?;
                (Evaluator::Orb(Box::new(worker)), String::new())
            }
            SearchModel::Pet(config) => {
                let pet = pet::Pet::new(&config, &initial.numbers, initial.cell_ang, cancel)?;
                (Evaluator::Pet(Box::new(pet)), config.backend().into())
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            SearchModel::MaceMetal(dir) => {
                let mace = mace::Mace::new(&dir, &initial.numbers, initial.cell_ang, cancel)?;
                (
                    Evaluator::Mace(Box::new(mace)),
                    FixedModel::MaceMetal(dir).backend().into(),
                )
            }
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal")))]
            SearchModel::MaceMetal(_) => {
                return Err(Failure::Other(
                    "MACE Metal requires an Apple Silicon build with mlip or xtb enabled.".into(),
                ));
            }
        };
        Ok(Self { evaluator, backend })
    }

    pub fn relax(
        &mut self,
        start: Structure,
        opts: &CellOptOptions,
        cancel: &Cancel,
        aborted: impl Fn() -> bool,
    ) -> Result<Relaxed, Failure> {
        match &mut self.evaluator {
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            Evaluator::Mace(mace) => mace.reset_structure(&start.numbers, start.cell_ang)?,
            Evaluator::Pet(pet) => pet.reset_structure(&start.numbers, start.cell_ang)?,
            #[cfg(feature = "pet-native")]
            Evaluator::PetBatch(_) => (),
            Evaluator::Orb(worker) => worker.bind(&start, cancel)?,
        }
        let mut input = None;
        let mut last = None;
        let mut evaluations = 0;
        let stop = minimize_cell(
            start.positions_ang,
            start.cell_ang,
            &[],
            opts,
            CellMethod::SearchLbfgs,
            cancel,
            |frame| {
                if frame.step == 0 {
                    input = Some(InputResponse {
                        energy_ev_per_atom: frame.energy_ev / start.numbers.len() as f64,
                        fmax_ev_per_ang: frame.fmax_ev_per_ang,
                        stress_max_gpa: frame.stress_max_gpa,
                    });
                }
                last = Some(frame);
            },
            |positions, cell| {
                if aborted() {
                    return Err(crate::run::canceled());
                }
                evaluations += 1;
                match &mut self.evaluator {
                    #[cfg(all(
                        target_os = "macos",
                        target_arch = "aarch64",
                        feature = "mace-metal"
                    ))]
                    Evaluator::Mace(mace) => mace.evaluate_cell(positions, cell, cancel),
                    Evaluator::Pet(pet) => pet.evaluate_cell(positions, cell, cancel),
                    #[cfg(feature = "pet-native")]
                    Evaluator::PetBatch(batch) => {
                        batch.evaluate(&start.numbers, positions, cell, cancel)
                    }
                    Evaluator::Orb(worker) => evaluate(
                        &mut worker.session,
                        &mut self.backend,
                        positions,
                        Some(cell),
                        false,
                        cancel,
                    ),
                }
            },
        )?;
        Ok(Relaxed {
            stop,
            input: input.expect("minimize_cell emits step zero"),
            frame: last.expect("minimize_cell emits the initial frame"),
            evaluations,
            backend: self.backend.clone(),
        })
    }

    pub fn close(self, cancel: &Cancel) -> Result<(), Failure> {
        match self.evaluator {
            Evaluator::Orb(worker) => worker.session.close(cancel).map_err(worker_failure),
            Evaluator::Pet(_) => Ok(()),
            #[cfg(feature = "pet-native")]
            Evaluator::PetBatch(_) => Ok(()),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            Evaluator::Mace(_) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_xtb_worker::protocol::{MlipDevice, MlipOpen};

    #[test]
    #[ignore = "needs RESHIKI_XTB_EXECUTABLE and RESHIKI_MLIP_TEST_WEIGHTS for Orb-v3 OMat"]
    fn alternating_cells_match_fresh_sessions() {
        let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
        let model = SearchModel::Orb(MlipOpen {
            weights_path: std::env::var("RESHIKI_MLIP_TEST_WEIGHTS").unwrap(),
            model_id: "orb-v3-conservative-20-omat".into(),
            model_name: "Orb-v3 OMat".into(),
            weights_sha256: None,
            device: MlipDevice::Cpu,
            low_memory: false,
            electronic_properties: None,
            cell_ang: None,
        });
        compare_with_fresh_sessions(&exe, model);
    }

    #[cfg(feature = "pet-native")]
    #[test]
    #[ignore = "requires the official PET-OAM-L v0.1.1 checkpoint"]
    fn pet_reuses_a_worker_across_cells_and_compositions() {
        let config = PetConfig::from_env(None).unwrap();
        let model = SearchModel::Pet(config);
        assert_eq!(model.identity(), ("pet-oam-l", Some(PET_WEIGHTS_SHA256)));
        compare_with_fresh_sessions(Path::new(""), model);
    }

    fn compare_with_fresh_sessions(exe: &Path, model: SearchModel) {
        let cancel = Cancel::default();
        let a = Structure {
            numbers: vec![14, 14],
            cell_ang: [[0., 2.6, 2.6], [2.6, 0., 2.6], [2.6, 2.6, 0.]],
            positions_ang: vec![[0.; 3], [1.3; 3]],
        };
        let b = Structure {
            numbers: vec![14, 14],
            cell_ang: [[3.3, 0., 0.], [0.4, 3.7, 0.], [0., 0., 3.6]],
            positions_ang: vec![[0.; 3], [1.85, 1.8, 1.75]],
        };
        let opts = CellOptOptions {
            max_steps: 4,
            ..Default::default()
        };
        let mut resident = SearchWorker::open(exe, &a, model.clone(), 20, 2, &cancel).unwrap();
        let gold = Structure {
            numbers: vec![79],
            cell_ang: [[0., 2.05, 2.05], [2.05, 0., 2.05], [2.05, 2.05, 0.]],
            positions_ang: vec![[0.; 3]],
        };
        let mut alloy = b.clone();
        alloy.numbers = vec![46, 79];
        for initial in [&a, &b, &alloy, &gold, &a] {
            let mut fresh = SearchWorker::open(exe, initial, model.clone(), 5, 2, &cancel).unwrap();
            let expected = fresh
                .relax(initial.clone(), &opts, &cancel, || false)
                .unwrap();
            fresh.close(&cancel).unwrap();
            let actual = resident
                .relax(initial.clone(), &opts, &cancel, || false)
                .unwrap();
            assert_eq!(actual.stop, expected.stop);
            assert_eq!(actual.evaluations, expected.evaluations);
            assert_eq!(actual.backend, expected.backend);
            assert!(
                (actual.input.energy_ev_per_atom - expected.input.energy_ev_per_atom).abs() < 1e-5
            );
            let (actual, expected) = (actual.frame, expected.frame);
            assert_eq!(actual.step, expected.step);
            assert!((actual.energy_ev - expected.energy_ev).abs() < 1e-5);
            assert!((actual.fmax_ev_per_ang - expected.fmax_ev_per_ang).abs() < 1e-4);
            assert!((actual.stress_max_gpa - expected.stress_max_gpa).abs() < 1e-3);
        }
        resident.close(&cancel).unwrap();
    }
}
