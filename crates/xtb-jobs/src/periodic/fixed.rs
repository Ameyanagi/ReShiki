//! Direct periodic evaluators for single points, relaxation and dynamics.
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
use super::mace;
use super::{
    ANGSTROM_PER_BOHR, Cancel, CellMethod, CellOptOptions, CellOptReport, CellStop, Engine,
    Failure, HARTREE_TO_EV, Job, Mat3, PetConfig, PetOptimizer, Point, canceled, cell_frame,
    check_fixed, minimize_cell, pet, point_stress, polymer, volume,
};
use reshiki_optimize::{
    Acceleration, Accuracy, EvalError, Level, Method, Options, Potential, Rebuild, Status, optimize,
};
use std::{cell::Cell, ops::ControlFlow};

#[derive(Debug, Clone)]
pub enum FixedModel {
    Polymer,
    MaceMetal(std::path::PathBuf),
    Pet(PetConfig),
}

pub(super) enum Evaluator {
    Polymer(Box<polymer::Polymer>),
    Pet(Box<pet::Pet>),
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
    MaceMetal(Box<mace::Mace>),
}

impl FixedModel {
    pub fn backend(&self) -> &'static str {
        match self {
            Self::Polymer => "Polymer FF (experimental) · CPU",
            Self::MaceMetal(_) => "Metal FP32 · Hermite 1024",
            Self::Pet(config) => config.backend(),
        }
    }

    pub fn engine(&self) -> Engine {
        match self {
            Self::Pet(config) => config.engine(),
            Self::Polymer => Engine {
                name: "reshiki-polymer-ff".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                license: "MIT OR Apache-2.0".into(),
                source: "https://github.com/Ameyanagi/ReShiki".into(),
                rev: "polymer-ff-v1".into(),
            },
            Self::MaceMetal(_) => Engine {
                name: "llmlip.rs".into(),
                version: "1929f8ab".into(),
                license: "(MIT OR Apache-2.0) AND Apache-2.0 AND BSD-3-Clause AND Zlib".into(),
                source: "https://github.com/mizukami-group/llmlip.rs".into(),
                rev: "1929f8ab256257331092467f6bf90ebf1e22ba75".into(),
            },
        }
    }

    pub fn single_point(&self, job: &Job, cell: Mat3, cancel: &Cancel) -> Result<Point, Failure> {
        self.single_point_with_sites(job, cell, true, cancel)
            .map(|(point, _)| point)
    }

    /// PET can skip the reverse pass for an energy-only request. Report
    /// the number of network centers separately from the physical atom count.
    pub fn single_point_with_sites(
        &self,
        job: &Job,
        cell: Mat3,
        gradients: bool,
        cancel: &Cancel,
    ) -> Result<(Point, Option<usize>), Failure> {
        let mut evaluator = self.open(job, cell, cancel)?;
        #[cfg(feature = "pet-native")]
        if let Evaluator::Pet(pet) = &mut evaluator {
            let (point, sites) = pet.single_point(&job.positions, gradients, cancel)?;
            return Ok((point, Some(sites)));
        }
        #[cfg(not(feature = "pet-native"))]
        let _ = gradients;
        Ok((evaluator.evaluate(&job.positions, cancel)?, None))
    }

    /// Ordered independent neutral single points in eV. Errors identify the
    /// one-based input frame. MACE and PET reuse the loaded model.
    pub fn batch_energies(
        &self,
        structures: &[crate::search::Structure],
        cancel: &Cancel,
    ) -> Result<Vec<f64>, (usize, Failure)> {
        if let Self::Pet(config) = self {
            for (index, frame) in structures.iter().enumerate() {
                check_structure(&frame.numbers, &frame.positions_ang, frame.cell_ang)
                    .map_err(|e| (index + 1, e))?;
            }
            return pet::batch_energies(config, structures, cancel);
        }
        let mut previous = None;
        let mut energies = Vec::with_capacity(structures.len());
        for (index, structure) in structures.iter().enumerate() {
            let at_frame = |error| (index + 1, error);
            if cancel.is_cancelled() {
                return Err(at_frame(canceled()));
            }
            let mut evaluator = self
                .prepare(
                    &structure.numbers,
                    &structure.positions_ang,
                    structure.cell_ang,
                    previous,
                    cancel,
                )
                .map_err(at_frame)?;
            let point = evaluator
                .evaluate(&structure.positions_ang, cancel)
                .map_err(at_frame)?;
            if !point.energy_ev.is_finite() {
                return Err(at_frame(Failure::Other("Nonfinite energy".into())));
            }
            energies.push(point.energy_ev);
            previous = Some(evaluator);
        }
        Ok(energies)
    }

    /// Fixed-cell minimizer shared by direct jobs and the optimizer benchmark.
    /// The supplied row lattice is in Å.
    pub fn ion_options(&self, atoms: usize, cell: Mat3) -> Options {
        let mut options = Options {
            method: Method::for_system(atoms, true),
            periodic: true,
            ..Options::default()
        };
        if !matches!(self, Self::Polymer) {
            super::configure_crystal_ions(&mut options, cell);
        }
        if let Self::Pet(config) = self {
            options.rebuild = match config.optimizer.resolve(atoms) {
                PetOptimizer::Anc => Rebuild::AncOnly,
                PetOptimizer::Fixed30 => Rebuild::SwitchToLbfgs(30),
                PetOptimizer::Adaptive => Rebuild::AdaptiveLbfgs,
                PetOptimizer::Lbfgs => return options,
                PetOptimizer::Auto => unreachable!("resolved PET optimizer"),
            };
            options.method = Method::AncRfo;
            options.curvature_floor = 0.03;
            options.acceleration = Acceleration::Gdiis;
        }
        options
    }

    /// Relax atoms at fixed lattice, or relax both atoms and lattice when
    /// supplied with cell optimization options.
    pub fn relax(
        &self,
        job: Job,
        cell: Mat3,
        cell_options: Option<CellOptOptions>,
        cancel: &Cancel,
    ) -> Result<CellOptReport, Failure> {
        check_fixed(&job)?;
        let mut evaluator = self.open(&job, cell, cancel)?;
        let mut evaluations = 0;
        let mut lbfgs_start = None;
        let (converged, frames) = if let Some(options) = cell_options {
            let mut frames = Vec::new();
            let stop = minimize_cell(
                job.positions,
                cell,
                &job.fixed,
                &options,
                CellMethod::CrystalLbfgs,
                cancel,
                |frame| frames.push(frame),
                |positions, cell| {
                    evaluations += 1;
                    match &mut evaluator {
                        Evaluator::Polymer(_) => {
                            Err(Failure::Other("Polymer FF requires a fixed cell".into()))
                        }
                        Evaluator::Pet(model) => model.evaluate_cell(positions, cell, cancel),
                        #[cfg(all(
                            target_os = "macos",
                            target_arch = "aarch64",
                            feature = "mace-metal"
                        ))]
                        Evaluator::MaceMetal(model) => model.evaluate_cell(positions, cell, cancel),
                    }
                },
            )?;
            (stop == CellStop::Converged, frames)
        } else {
            // Only accepted trials enter the trajectory. Preserve the standard
            // periodic convergence criteria and the caller's frozen atoms.
            let free: Vec<_> = (0..job.numbers.len())
                .map(|i| !job.fixed.contains(&i))
                .collect();
            let mut options = self.ion_options(job.numbers.len(), cell);
            if job.tight {
                options.level = Level::Tight;
            }
            options.fixed_atoms = job.fixed;
            if let Some(max_steps) = job.max_steps {
                options.max_steps = max_steps;
            }
            let coordinates = job
                .positions
                .as_flattened()
                .iter()
                .map(|x| x / ANGSTROM_PER_BOHR)
                .collect::<Vec<_>>();
            let sample = Cell::new(None);
            let mut potential = AtomicPotential {
                evaluator,
                cancel,
                sample: &sample,
            };
            let mut frames = Vec::new();
            let result = optimize(
                &mut potential,
                &job.numbers,
                &coordinates,
                &options,
                |step| {
                    let (positions, point, stress) = sample.take().expect("evaluated geometry");
                    let mut frame = cell_frame(
                        step.index,
                        &point,
                        stress,
                        step.delta_energy * HARTREE_TO_EV,
                        &positions,
                        cell,
                        &free,
                        &[[false; 3]; 3],
                        None,
                    );
                    frame.max_gradient_ev_per_ang =
                        Some(step.max_gradient * HARTREE_TO_EV / ANGSTROM_PER_BOHR);
                    frames.push(frame);
                    ControlFlow::Continue(())
                },
            );
            evaluations = result.evaluations;
            lbfgs_start = result.lbfgs_start;
            let converged = match result.status {
                Status::Converged => true,
                Status::MaxSteps => false,
                Status::Cancelled => return Err(canceled()),
                Status::Failed(message) | Status::ScfFailure(message) => {
                    return Err(Failure::Other(message));
                }
            };
            (converged, frames)
        };
        #[cfg(feature = "pet-native")]
        let pet_component_sizes = match (self, frames.last()) {
            (Self::Pet(_), Some(frame)) => {
                reshiki_pet::component_sizes(&frame.positions_ang, frame.cell_ang).ok()
            }
            _ => None,
        };
        #[cfg(not(feature = "pet-native"))]
        let pet_component_sizes = None;
        Ok(CellOptReport {
            engine: self.engine(),
            backend_label: self.backend().into(),
            uhf: job.uhf,
            evaluations,
            lbfgs_start,
            pet_component_sizes,
            converged,
            frames,
        })
    }

    pub(super) fn open(
        &self,
        job: &Job,
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Evaluator, Failure> {
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        if job.charge != 0 || job.uhf != 0 {
            return Err(Failure::Other(
                "This periodic model requires a neutral system with zero unpaired electrons."
                    .into(),
            ));
        }
        self.prepare(&job.numbers, &job.positions, cell, None, cancel)
    }

    fn prepare(
        &self,
        numbers: &[u8],
        positions: &[[f64; 3]],
        cell: Mat3,
        _previous: Option<Evaluator>,
        cancel: &Cancel,
    ) -> Result<Evaluator, Failure> {
        check_structure(numbers, positions, cell)?;
        match self {
            Self::Polymer => Ok(Evaluator::Polymer(Box::new(polymer::Polymer::new(
                numbers, positions, cell,
            )?))),
            Self::Pet(config) => Ok(Evaluator::Pet(Box::new(pet::Pet::new(
                config, numbers, cell, cancel,
            )?))),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            Self::MaceMetal(dir) => {
                let model = if let Some(Evaluator::MaceMetal(mut model)) = _previous {
                    model.reset_structure(numbers, cell)?;
                    model
                } else {
                    Box::new(mace::Mace::new(dir, numbers, cell, cancel)?)
                };
                Ok(Evaluator::MaceMetal(model))
            }
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal")))]
            Self::MaceMetal(_) => Err(Failure::Other(
                "MACE Metal requires an Apple Silicon build with mlip or xtb enabled.".into(),
            )),
        }
    }
}

fn check_structure(numbers: &[u8], positions: &[[f64; 3]], cell: Mat3) -> Result<(), Failure> {
    let v = volume(cell);
    if !v.is_finite()
        || v < 1e-8
        || positions.len() != numbers.len()
        || positions.is_empty()
        || !positions.iter().flatten().all(|v| v.is_finite())
    {
        return Err(Failure::Other(
            "Expected finite atomic positions and a nondegenerate periodic cell.".into(),
        ));
    }
    Ok(())
}

// The optimizer calls back immediately after accepting a trial. Retain the
// corresponding stress and unprojected forces without a second prediction.
type AtomicSample = (Vec<[f64; 3]>, Point, Mat3);

struct AtomicPotential<'a> {
    evaluator: Evaluator,
    cancel: &'a Cancel,
    sample: &'a Cell<Option<AtomicSample>>,
}

impl Potential for AtomicPotential<'_> {
    fn evaluate(
        &mut self,
        coordinates: &[f64],
        gradient: &mut [f64],
        _: Accuracy,
    ) -> Result<f64, EvalError> {
        if self.cancel.is_cancelled() {
            return Err(EvalError::Cancelled);
        }
        let positions = coordinates
            .as_chunks::<3>()
            .0
            .iter()
            .map(|row| row.map(|x| x * ANGSTROM_PER_BOHR))
            .collect::<Vec<_>>();
        let evaluated = self.evaluator.evaluate(&positions, self.cancel);
        if self.cancel.is_cancelled() {
            return Err(EvalError::Cancelled);
        }
        let point = evaluated.map_err(|err| EvalError::Failed(err.to_string()))?;
        let stress = point_stress(&point).map_err(|err| EvalError::Failed(err.to_string()))?;
        for (g, f) in gradient
            .iter_mut()
            .zip(point.forces_ev_per_ang.as_flattened())
        {
            *g = -f * ANGSTROM_PER_BOHR / HARTREE_TO_EV;
        }
        let energy = point.energy_ev / HARTREE_TO_EV;
        self.sample.set(Some((positions, point, stress)));
        Ok(energy)
    }
}

impl Evaluator {
    pub(super) fn evaluate(
        &mut self,
        positions: &[[f64; 3]],
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        match self {
            Self::Polymer(model) => model.evaluate(positions),
            Self::Pet(model) => model.evaluate(positions, cancel),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            Self::MaceMetal(model) => model.evaluate(positions, cancel),
        }
    }
}

#[cfg(test)]
fn polymer_job() -> (Job, Mat3) {
    let mut xyz = reshiki_io::crystal::read_xyz_frame(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/examples/polymers/pe.extxyz"
    )))
    .unwrap();
    let input = xyz.frames.pop().unwrap();
    let mut job = crate::run::tests::job();
    job.numbers = xyz.nuclei.into_iter().map(|(z, _)| z).collect();
    job.positions = input.positions;
    job.positions[0][0] += 0.01;
    // With all but one atom fixed the projection keeps exactly its three components.
    job.fixed = (1..job.numbers.len()).collect();
    job.max_steps = Some(1);
    (job, input.lattice.unwrap())
}

#[test]
fn fixed_relaxation_checks_cancellation_after_model_open() {
    let (job, cell) = polymer_job();
    let cancel = Cancel::default();
    let sample = Cell::new(None);
    let mut potential = AtomicPotential {
        evaluator: FixedModel::Polymer.open(&job, cell, &cancel).unwrap(),
        cancel: &cancel,
        sample: &sample,
    };
    let coordinates: Vec<_> = job
        .positions
        .as_flattened()
        .iter()
        .map(|x| x / ANGSTROM_PER_BOHR)
        .collect();
    let mut gradient = vec![0.; coordinates.len()];
    cancel.cancel();
    assert_eq!(
        potential.evaluate(&coordinates, &mut gradient, Accuracy::Normal),
        Err(EvalError::Cancelled)
    );
    assert!(sample.take().is_none());
}

#[test]
fn fixed_relaxation_reports_projected_gradient_in_ev_per_angstrom() {
    let (job, cell) = polymer_job();
    let report = FixedModel::Polymer
        .relax(job, cell, None, &Cancel::default())
        .unwrap();
    let first = &report.frames[0];
    let expected = first.forces_ev_per_ang[0]
        .map(f64::abs)
        .into_iter()
        .fold(0., f64::max);
    assert!(expected > 0.);
    assert!((first.max_gradient_ev_per_ang.unwrap() - expected).abs() < 1e-10);
    assert!(first.fmax_ev_per_ang > expected);
}
