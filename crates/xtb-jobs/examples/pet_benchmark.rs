//! Warm single-cell timings. See docs/crystal-campaigns.md for the protocol.
use reshiki_io::crystal::read_xyz_frame;
use reshiki_pet::{Device, Frame, Model, PET_WEIGHTS_SHA256};
use reshiki_xtb_jobs::periodic::PetConfig;
use serde_json::json;
use std::{env, fs, time::Instant};

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let usage = "usage: pet_benchmark <cpu|metal> <repeats> <input.extxyz>...";
    let device = match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("cpu") => Device::Cpu,
        Some("metal") => Device::Metal,
        _ => return Err(usage.into()),
    };
    let repeats = args
        .next()
        .and_then(|s| s.to_str()?.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .ok_or(usage)?;
    if args.len() == 0 {
        return Err(usage.into());
    }
    let path = env::var_os("RESHIKI_PET_MODEL").ok_or("Set RESHIKI_PET_MODEL to the checkpoint")?;
    let start = Instant::now();
    let mut model = Model::load(path, device)?;
    let reuse_sites = PetConfig::site_reuse_from_env()?;
    model.set_site_reuse(reuse_sites);
    let load_ms = start.elapsed().as_secs_f64() * 1000.;
    for path in args {
        let text = fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
        let input = read_xyz_frame(&text).map_err(|e| format!("{path:?}: {e}"))?;
        let numbers: Vec<_> = input.nuclei.into_iter().map(|(z, _)| z).collect();
        let first = input.frames.first().ok_or("Missing geometry")?;
        let frame = Frame {
            numbers: &numbers,
            positions: &first.positions,
            cell: first.lattice.ok_or("Expected a periodic XYZ lattice")?,
        };
        for task in ["energy", "gradient"] {
            let mut evaluate = || -> Result<f64, String> {
                if task == "energy" {
                    Ok(model.energies(&[frame])?[0])
                } else {
                    Ok(model.evaluate(frame)?.energy_ev)
                }
            };
            let energy = evaluate()?;
            let mut samples = Vec::new();
            for _ in 0..repeats {
                let start = Instant::now();
                std::hint::black_box(evaluate()?);
                samples.push(start.elapsed().as_secs_f64() * 1000.);
            }
            let mut sorted = samples.clone();
            sorted.sort_by(f64::total_cmp);
            let median = (sorted[(repeats - 1) / 2] + sorted[repeats / 2]) * 0.5;
            println!(
                "{}",
                json!({
                    "file": path.to_string_lossy(), "atoms": numbers.len(),
                    "network_sites": model.scheduled_sites(), "site_reuse": reuse_sites,
                    "device": format!("{device:?}"), "task": task, "energy_ev": energy,
                    "weights_sha256": PET_WEIGHTS_SHA256, "load_ms": load_ms,
                    "warmups": 1, "median_ms": median, "samples_ms": samples,
                })
            );
        }
    }
    Ok(())
}
