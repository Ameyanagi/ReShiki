//! Keep model weights resident across independent relaxations with the same nuclei.
use super::*;
use crate::search::Structure;
use reshiki_xtb_worker::protocol::{Conventions, MlipOpen};

pub(crate) struct SearchWorker {
    session: Session,
    pub backend: String,
    pub evaluations: usize,
}

impl SearchWorker {
    pub fn open(
        exe: &Path,
        initial: &Structure,
        mut model: MlipOpen,
        steps: usize,
        cancel: &Cancel,
    ) -> Result<Self, Failure> {
        model.cell_ang = Some(initial.cell_ang);
        let electrons: u32 = initial.numbers.iter().map(|&z| u32::from(z)).sum();
        let job = Job {
            optimize: false,
            frequencies: false,
            masses: None,
            isotope_labels: vec![],
            numbers: initial.numbers.clone(),
            positions: initial.positions_ang.clone(),
            charge: 0,
            uhf: electrons % 2,
            method: Method::Mlip,
            conventions: Conventions::Axtb,
            scf: Default::default(),
            solvent: None,
            threads: crate::threads(0),
            fixed: vec![],
            tight: false,
            topology: None,
            mlip: Some(model),
            max_steps: None,
            properties: None,
            thermo: Default::default(),
        };
        let (session, _, backend, _) = start(exe, &job, steps, cancel)?;
        Ok(Self {
            session,
            backend,
            evaluations: 0,
        })
    }

    pub fn relax(
        &mut self,
        start: Structure,
        opts: &CellOptOptions,
        cancel: &Cancel,
    ) -> Result<(bool, CellOptFrame), Failure> {
        let mut last = None;
        let converged = minimize_cell(
            start.positions_ang,
            start.cell_ang,
            &[],
            opts,
            cancel,
            |frame| last = Some(frame),
            |positions, cell| {
                self.evaluations += 1;
                evaluate(
                    &mut self.session,
                    &mut self.backend,
                    positions,
                    Some(cell),
                    false,
                    cancel,
                )
            },
        )?;
        Ok((
            converged,
            last.expect("minimize_cell emits the initial frame"),
        ))
    }

    pub fn close(self, cancel: &Cancel) -> Result<(), Failure> {
        self.session.close(cancel).map_err(worker_failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_xtb_worker::protocol::MlipDevice;

    #[test]
    #[ignore = "needs RESHIKI_XTB_EXECUTABLE and RESHIKI_MLIP_TEST_WEIGHTS for Orb-v3 OMat"]
    fn alternating_cells_match_fresh_sessions() {
        let exe = std::path::PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
        let model = MlipOpen {
            weights_path: std::env::var("RESHIKI_MLIP_TEST_WEIGHTS").unwrap(),
            model_id: "orb-v3-conservative-20-omat".into(),
            model_name: "Orb-v3 OMat".into(),
            weights_sha256: None,
            device: MlipDevice::Cpu,
            low_memory: false,
            electronic_properties: None,
            cell_ang: None,
        };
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
        let mut resident = SearchWorker::open(&exe, &a, model.clone(), 20, &cancel).unwrap();
        for initial in [&a, &b, &a] {
            let mut fresh = SearchWorker::open(&exe, initial, model.clone(), 5, &cancel).unwrap();
            let (_, expected) = fresh.relax(initial.clone(), &opts, &cancel).unwrap();
            fresh.close(&cancel).unwrap();
            let (_, actual) = resident.relax(initial.clone(), &opts, &cancel).unwrap();
            assert_eq!(actual.step, expected.step);
            assert!((actual.energy_ev - expected.energy_ev).abs() < 1e-5);
            assert!((actual.fmax_ev_per_ang - expected.fmax_ev_per_ang).abs() < 1e-4);
            assert!((actual.stress_max_gpa - expected.stress_max_gpa).abs() < 1e-3);
        }
        resident.close(&cancel).unwrap();
    }
}
