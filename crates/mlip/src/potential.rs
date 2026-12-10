//! Bridge connecting `OrbModel` to ReShiki's `reshiki_optimize::Potential` trait,
//! including batched central-difference Cartesian Hessians for `Task::Hessian` and
//! `Task::TransitionState` (`reshiki_optimize::ts`).

use reshiki_optimize::{ANGSTROM_PER_BOHR, Accuracy, EvalError, Potential};

use crate::model::OrbModel;

/// CODATA 2018 / ASE eV per Hartree.
pub const EV_PER_HARTREE: f64 = 27.211_386_245_988;
pub const KCAL_PER_EV: f64 = 23.060_547_830_619_03;

pub struct OrbPotential<'a> {
    pub model: &'a OrbModel,
    pub atomic_numbers: Vec<u8>,
    pub total_charge: f32,
    pub spin_multiplicity: f32,
    pub cell_ang: Option<[[f64; 3]; 3]>,
    pub eval_count: usize,
    pub hessian_count: usize,
    pub last_energy_ev: f64,
    pub last_forces_ev_per_ang: Vec<[f64; 3]>,
    /// Enable batched numerical Cartesian Hessian (6N gradient evals packed into batches).
    pub enable_fd_hessian: bool,
    /// Number of displaced geometries packed per `evaluate_batch` call during Hessian calculation.
    pub hessian_batch_size: usize,
}

impl<'a> OrbPotential<'a> {
    pub fn new(
        model: &'a OrbModel,
        atomic_numbers: Vec<u8>,
        total_charge: f32,
        spin_multiplicity: f32,
    ) -> Self {
        let n = atomic_numbers.len();
        Self {
            model,
            atomic_numbers,
            total_charge,
            spin_multiplicity,
            cell_ang: None,
            eval_count: 0,
            hessian_count: 0,
            last_energy_ev: 0.0,
            last_forces_ev_per_ang: vec![[0.0; 3]; n],
            enable_fd_hessian: false,
            hessian_batch_size: 16,
        }
    }
}

impl Potential for OrbPotential<'_> {
    fn evaluate(
        &mut self,
        positions_bohr: &[f64],
        gradient_eh_per_bohr: &mut [f64],
        _accuracy: Accuracy,
    ) -> Result<f64, EvalError> {
        let n = self.atomic_numbers.len();
        if positions_bohr.len() != n * 3 || gradient_eh_per_bohr.len() != n * 3 {
            return Err(EvalError::Failed(
                "position/gradient length mismatch".into(),
            ));
        }

        let mut pos_ang = Vec::with_capacity(n);
        for chunk in positions_bohr.as_chunks::<3>().0 {
            pos_ang.push([
                chunk[0] * ANGSTROM_PER_BOHR,
                chunk[1] * ANGSTROM_PER_BOHR,
                chunk[2] * ANGSTROM_PER_BOHR,
            ]);
        }

        let out = if let Some(cell_ang) = self.cell_ang {
            self.model.evaluate_periodic(
                &self.atomic_numbers,
                &pos_ang,
                cell_ang,
                self.total_charge,
                self.spin_multiplicity,
            )
        } else {
            self.model.evaluate(
                &self.atomic_numbers,
                &pos_ang,
                self.total_charge,
                self.spin_multiplicity,
            )
        }
        .map_err(|e| EvalError::Failed(e.to_string()))?;
        self.eval_count += 1;
        self.last_energy_ev = out.energy_ev;

        if !out.energy_ev.is_finite() {
            return Err(EvalError::Failed("non-finite energy from OrbModel".into()));
        }

        let force_to_grad = -ANGSTROM_PER_BOHR / EV_PER_HARTREE;
        for i in 0..n {
            let f = out.forces_ev_per_ang[i];
            if !f[0].is_finite() || !f[1].is_finite() || !f[2].is_finite() {
                return Err(EvalError::Failed("non-finite force from OrbModel".into()));
            }
            gradient_eh_per_bohr[3 * i] = f[0] * force_to_grad;
            gradient_eh_per_bohr[3 * i + 1] = f[1] * force_to_grad;
            gradient_eh_per_bohr[3 * i + 2] = f[2] * force_to_grad;
        }
        self.last_forces_ev_per_ang = out.forces_ev_per_ang;

        Ok(out.energy_ev / EV_PER_HARTREE)
    }

    fn hessian(
        &mut self,
        positions_bohr: &[f64],
        hessian_out: &mut [f64],
    ) -> Option<Result<(), EvalError>> {
        if !self.enable_fd_hessian {
            return None;
        }
        let n = self.atomic_numbers.len();
        let dim = 3 * n;
        if positions_bohr.len() != dim || hessian_out.len() != dim * dim {
            return Some(Err(EvalError::Failed(
                "hessian buffer size mismatch".into(),
            )));
        }

        let mut pos_ang = Vec::with_capacity(n);
        for chunk in positions_bohr.as_chunks::<3>().0 {
            pos_ang.push([
                chunk[0] * ANGSTROM_PER_BOHR,
                chunk[1] * ANGSTROM_PER_BOHR,
                chunk[2] * ANGSTROM_PER_BOHR,
            ]);
        }

        let step_ang = 5e-3_f64;
        let hess_ev_ang2 = match self.model.hessian_batched(
            &self.atomic_numbers,
            &pos_ang,
            self.total_charge,
            self.spin_multiplicity,
            step_ang,
            self.hessian_batch_size,
        ) {
            Ok(h) => h,
            Err(e) => return Some(Err(EvalError::Failed(e.to_string()))),
        };
        self.eval_count += 2 * dim;
        self.hessian_count += 1;

        let scale = (ANGSTROM_PER_BOHR * ANGSTROM_PER_BOHR) / EV_PER_HARTREE;
        for (dst, &src) in hessian_out.iter_mut().zip(&hess_ev_ang2) {
            *dst = src * scale;
        }
        Some(Ok(()))
    }
}
