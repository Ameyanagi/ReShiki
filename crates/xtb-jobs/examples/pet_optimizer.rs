//! Compare fixed-cell PET optimizers on identical input geometries. See
//! docs/crystal-campaigns.md for the convergence and timing protocol.
use reshiki_io::crystal::read_xyz_frame;
use reshiki_optimize::{
    ANGSTROM_PER_BOHR as BOHR, Accuracy, EvalError, Level, Potential, Status, optimize,
};
use reshiki_pet::{Device, Frame, Model, PET_WEIGHTS_SHA256};
use reshiki_qcdata::HARTREE_TO_EV as EH;
use reshiki_xtb_jobs::periodic::{FixedModel, PetConfig, PetOptimizer};
use serde_json::json;
use std::{
    env, fs,
    ops::ControlFlow,
    time::{Duration, Instant},
};

struct Pet<'a> {
    model: &'a mut Model,
    input: Frame<'a>,
    inference: Duration,
}

impl Potential for Pet<'_> {
    fn evaluate(&mut self, x: &[f64], g: &mut [f64], _: Accuracy) -> Result<f64, EvalError> {
        let positions = x
            .as_chunks::<3>()
            .0
            .iter()
            .map(|a| a.map(|v| v * BOHR))
            .collect::<Vec<_>>();
        let start = Instant::now();
        let result = self.model.evaluate(Frame {
            positions: &positions,
            ..self.input
        });
        self.inference += start.elapsed();
        let point = result.map_err(EvalError::Failed)?;
        for (gradient, force) in g.iter_mut().zip(point.forces_ev_per_ang.as_flattened()) {
            *gradient = -force * BOHR / EH;
        }
        Ok(point.energy_ev / EH)
    }
}

fn main() -> Result<(), String> {
    let usage =
        "usage: pet_optimizer <cpu|metal> <normal|tight> <repeats> <max_steps> <input.extxyz>...";
    let mut args = env::args_os().skip(1);
    let device = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("cpu") => Device::Cpu,
        Some("metal") => Device::Metal,
        _ => return Err(usage.into()),
    };
    let level = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("normal") => Level::Normal,
        Some("tight") => Level::Tight,
        _ => return Err(usage.into()),
    };
    let mut count = || {
        args.next()
            .and_then(|s| s.to_str()?.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .ok_or(usage)
    };
    let repeats = count()?;
    let max_steps = count()?;
    if args.len() == 0 {
        return Err(usage.into());
    }
    let checkpoint =
        env::var_os("RESHIKI_PET_MODEL").ok_or("Set RESHIKI_PET_MODEL to the checkpoint")?;
    let mut config = PetConfig::from_env(Some(device == Device::Metal))?;
    let mut model = Model::load(checkpoint, device)?;
    let reuse = PetConfig::site_reuse_from_env()?;
    model.set_site_reuse(reuse);
    let mut order = [
        PetOptimizer::Anc,
        PetOptimizer::Fixed30,
        PetOptimizer::Adaptive,
        PetOptimizer::Lbfgs,
    ];
    for path in args {
        let text = fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
        let input = read_xyz_frame(&text).map_err(|e| format!("{path:?}: {e}"))?;
        let numbers: Vec<_> = input.nuclei.into_iter().map(|(z, _)| z).collect();
        if numbers.len() >= 64 {
            return Err(format!(
                "{path:?}: the small-cell comparison requires fewer than 64 atoms"
            ));
        }
        let first = input.frames.first().ok_or("Missing geometry")?;
        let frame = Frame {
            numbers: &numbers,
            positions: &first.positions,
            cell: first.lattice.ok_or("Expected a periodic XYZ lattice")?,
        };
        let positions = first
            .positions
            .as_flattened()
            .iter()
            .map(|x| x / BOHR)
            .collect::<Vec<_>>();
        model.evaluate(frame)?; // Untimed warm-up. Every policy pays for its own input.
        let mut pet = Pet {
            model: &mut model,
            input: frame,
            inference: Duration::ZERO,
        };
        for repeat in 0..repeats {
            for (slot, policy) in order.iter().copied().enumerate() {
                config.optimizer = policy;
                let mut options =
                    FixedModel::Pet(config.clone()).ion_options(numbers.len(), frame.cell);
                options.level = level;
                options.max_steps = max_steps;
                let mut last = None;
                pet.inference = Duration::ZERO;
                let start = Instant::now();
                let result = optimize(&mut pet, &numbers, &positions, &options, |s| {
                    last = Some((
                        s.max_gradient,
                        s.rms_gradient,
                        s.max_step,
                        s.rms_step,
                        s.delta_energy,
                    ));
                    ControlFlow::Continue(())
                });
                let elapsed = start.elapsed();
                let positions_ang: Vec<_> = result
                    .positions
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|r| r.map(|x| x * BOHR))
                    .collect();
                let fmax = result
                    .gradient
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|g| g.iter().map(|x| x * x).sum::<f64>().sqrt() * EH / BOHR)
                    .reduce(f64::max);
                let metrics = last.map(|(max_g, rms_g, max_dx, rms_dx, de)| {
                    json!({
                        "max_gradient_ev_per_ang": max_g * EH / BOHR,
                        "rms_gradient_ev_per_ang": rms_g * EH / BOHR,
                        "max_step_ang": max_dx * BOHR, "rms_step_ang": rms_dx * BOHR,
                        "delta_energy_ev": de * EH
                    })
                });
                println!(
                    "{}",
                    json!({
                        "file": path.to_string_lossy(), "method": policy, "repeat": repeat, "slot": slot,
                        "atoms": numbers.len(), "numbers": numbers, "cell_ang": frame.cell,
                        "device": if device == Device::Metal { "metal" } else { "cpu" },
                        "level": if level == Level::Normal { "normal" } else { "tight" },
                        "weights_sha256": PET_WEIGHTS_SHA256, "site_reuse": reuse,
                        "max_steps": max_steps, "status": format!("{:?}", result.status),
                        "converged": result.status == Status::Converged,
                        "methods": result.methods, "lbfgs_start": result.lbfgs_start,
                        "steps": result.steps, "evaluations": result.evaluations,
                        "extra_evaluations": result.evaluations.saturating_sub(result.steps + 1),
                        "elapsed_seconds": elapsed.as_secs_f64(), "native_seconds": pet.inference.as_secs_f64(),
                        "initial_energy_ev": result.energies.first().map(|e| e * EH),
                        "initial_positions_ang": first.positions,
                        "energy_ev": last.map(|_| result.energy * EH), "positions_ang": positions_ang,
                        "fmax_ev_per_ang": fmax, "last": metrics,
                    })
                );
            }
            order.rotate_left(1);
        }
        if repeats.is_multiple_of(order.len()) {
            order.rotate_left(1);
        }
    }
    Ok(())
}
