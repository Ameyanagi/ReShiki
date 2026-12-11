#![cfg(feature = "engine")]

use std::path::PathBuf;
use std::time::Instant;

use reshiki_mlip::{
    Backend, ComputeDevice, MemoryMode, OrbModel, OrbWeights, detect_hardware, inspect_safetensors,
};

fn test_weights_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RESHIKI_MLIP_TEST_WEIGHTS") {
        let path = PathBuf::from(path);
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn aspirin_geometry() -> (Vec<u8>, Vec<[f64; 3]>) {
    // 21-atom aspirin geometry (Å)
    let numbers = vec![
        6, 6, 6, 6, 6, 6, 6, 8, 8, 8, 6, 8, 6, 1, 1, 1, 1, 1, 1, 1, 1,
    ];
    let pos = vec![
        [-0.786, -0.587, 0.002],
        [-2.177, -0.684, -0.025],
        [-2.944, 0.478, -0.036],
        [-2.326, 1.725, -0.017],
        [-0.935, 1.825, 0.011],
        [-0.151, 0.668, 0.021],
        [1.335, 0.806, 0.056],
        [1.922, 1.874, 0.148],
        [2.012, -0.351, -0.024],
        [-0.030, -1.737, 0.012],
        [0.491, -2.195, -1.169],
        [0.299, -1.653, -2.238],
        [1.300, -3.445, -0.974],
        [-2.648, -1.663, -0.039],
        [-4.028, 0.405, -0.059],
        [-2.927, 2.629, -0.024],
        [-0.440, 2.792, 0.026],
        [2.956, -0.141, 0.001],
        [1.693, -3.816, -1.922],
        [0.687, -4.222, -0.506],
        [2.132, -3.226, -0.300],
    ];
    (numbers, pos)
}

#[test]
fn hardware_probe_runs_cleanly() {
    let hw = detect_hardware();
    assert!(!hw.summary.is_empty());
    assert!(!hw.cpu_label.is_empty());
}

#[test]
fn wgpu_matches_cpu_and_metal_fp32() {
    let Some(path) = test_weights_path() else {
        eprintln!("skipping parity test: set RESHIKI_MLIP_TEST_WEIGHTS to a safetensors file");
        return;
    };

    let summary = inspect_safetensors(&path).expect("inspect header");
    assert!(summary.config.conservative);
    assert!(summary.config.has_charge_spin_cond);

    let weights = OrbWeights::load(&path).expect("load weights");
    let (z, pos) = aspirin_geometry();

    let cpu =
        OrbModel::with_memory_mode(weights.clone(), Backend::default_cpu(), 4, MemoryMode::Fast);
    let out_cpu = cpu.evaluate(&z, &pos, 0.0, 1.0).expect("cpu eval");

    // Verify wgpu FP32 Fast AND Checkpoint modes!
    #[cfg(feature = "wgpu")]
    {
        let wgpu_fast =
            OrbModel::with_memory_mode(weights.clone(), Backend::WgpuFp32, 4, MemoryMode::Fast);
        wgpu_fast.init_backend().expect("wgpu init");
        let t0 = Instant::now();
        let out_wgpu = wgpu_fast
            .evaluate(&z, &pos, 0.0, 1.0)
            .expect("wgpu fast eval");
        let dt_fast = t0.elapsed();
        // Steady state: re-evaluating the same graph creates no new bind groups.
        let warm_bind_groups = wgpu_fast.wgpu_bind_groups_created();
        for _ in 0..2 {
            wgpu_fast
                .evaluate(&z, &pos, 0.0, 1.0)
                .expect("wgpu fast re-eval");
        }
        assert!(warm_bind_groups.is_some_and(|n| n > 0));
        assert_eq!(
            wgpu_fast.wgpu_bind_groups_created(),
            warm_bind_groups,
            "steady-state wgpu evaluations must reuse cached bind groups"
        );

        let wgpu_ckpt = OrbModel::with_memory_mode(
            weights.clone(),
            Backend::WgpuFp32,
            4,
            MemoryMode::Checkpoint,
        );
        wgpu_ckpt.init_backend().expect("wgpu ckpt init");
        let out_ckpt = wgpu_ckpt
            .evaluate(&z, &pos, 0.0, 1.0)
            .expect("wgpu ckpt eval");

        let de = (out_wgpu.energy_ev - out_cpu.energy_ev).abs();
        let df = out_wgpu
            .forces_ev_per_ang
            .iter()
            .zip(&out_cpu.forces_ev_per_ang)
            .flat_map(|(a, b)| [0, 1, 2].map(|k| (a[k] - b[k]).abs()))
            .fold(0.0_f64, f64::max);
        let df_ckpt = out_wgpu
            .forces_ev_per_ang
            .iter()
            .zip(&out_ckpt.forces_ev_per_ang)
            .flat_map(|(a, b)| [0, 1, 2].map(|k| (a[k] - b[k]).abs()))
            .fold(0.0_f64, f64::max);

        eprintln!(
            "wgpu ({}) vs CPU ({}): |dE|={de:.2e} eV, |dF|_max={df:.2e} eV/A, Fast-vs-Ckpt={df_ckpt:.2e}, eval={:.2} ms",
            wgpu_fast.device_description(),
            cpu.device_description(),
            dt_fast.as_secs_f64() * 1e3
        );
        assert!(de < 2e-5, "wgpu energy mismatch: {de}");
        assert!(df < 5e-5, "wgpu force mismatch: {df}");
        assert!(
            df_ckpt < 1e-6,
            "wgpu fast vs checkpoint mismatch: {df_ckpt}"
        );
    }

    // Verify ComputeDevice::Auto works cleanly
    let auto_model =
        OrbModel::from_device(weights.clone(), ComputeDevice::Auto, 4, MemoryMode::Fast);
    let out_auto = auto_model.evaluate(&z, &pos, 0.0, 1.0).expect("auto eval");
    assert!((out_auto.energy_ev - out_cpu.energy_ev).abs() < 2e-5);

    // Verify harmonic vibrational analysis + thermochemistry on relaxed H2O
    let h2o_z = [8u8, 1, 1];
    let h2o_pos = [[0.0, 0.0, 0.0], [0.757, 0.586, 0.0], [-0.757, 0.586, 0.0]];
    let hess_ev = cpu
        .hessian_batched(&h2o_z, &h2o_pos, 0.0, 1.0, 5e-3, 16)
        .expect("hess");
    let scale = (reshiki_qcdata::ANGSTROM_PER_BOHR * reshiki_qcdata::ANGSTROM_PER_BOHR)
        / reshiki_qcdata::HARTREE_TO_EV;
    let hess_eh: Vec<f64> = hess_ev.iter().map(|&v| v * scale).collect();
    let vib = reshiki_mlip::vibrational::analyze_hessian(
        &h2o_z,
        &h2o_pos,
        &hess_eh,
        None,
        Default::default(),
    )
    .expect("H2O harmonic analysis");
    assert_eq!(vib.frequencies_cm1.len(), 3);
    assert!(!vib.linear);
    eprintln!(
        "H2O OrbMol-v2 harmonic freqs: {:?} cm^-1, ZPE={:.5} Eh, G_corr={:.5} Eh",
        vib.frequencies_cm1,
        vib.thermo.zero_point_energy_hartree,
        vib.thermo.gibbs_correction_hartree
    );
    assert!(vib.frequencies_cm1[0] > 1400.0 && vib.frequencies_cm1[0] < 1800.0);
    assert!(vib.frequencies_cm1[2] > 3500.0 && vib.frequencies_cm1[2] < 4100.0);

    // Verify slightly bent CO2 (~1e-4 Å FP32 bend noise) is still detected as linear (3N-5 = 4 modes)
    let co2_z = [6u8, 8, 8];
    let co2_pos = [[0.0, 1e-4, 0.0], [-1.16, 0.0, 0.0], [1.16, 0.0, 0.0]];
    let co2_hess = vec![0.0_f64; 81];
    let co2_vib = reshiki_mlip::vibrational::analyze_hessian(
        &co2_z,
        &co2_pos,
        &co2_hess,
        None,
        Default::default(),
    )
    .expect("CO2 linearity check");
    assert!(
        co2_vib.linear,
        "slightly bent CO2 must be classified as linear"
    );
    assert_eq!(
        co2_vib.frequencies_cm1.len(),
        4,
        "linear triatomic must have 3N-5 = 4 modes"
    );

    // Verify end-to-end transition state search (HCN <-> HNC) with OrbPotential + reshiki_optimize::ts::search
    let hcn_z = [1u8, 6, 7];
    let hcn_masses = [1.00794, 12.0107, 14.0067];
    let ang_to_bohr = 1.0 / reshiki_qcdata::ANGSTROM_PER_BOHR;
    // Slightly bent HCN and HNC starts (avoid collinear singularity)
    let reactant_bohr = [
        -1.06 * ang_to_bohr,
        0.05 * ang_to_bohr,
        0.0,
        0.0,
        0.0,
        0.0,
        1.15 * ang_to_bohr,
        0.0,
        0.0,
    ];
    let product_bohr = [
        2.15 * ang_to_bohr,
        0.05 * ang_to_bohr,
        0.0,
        0.0,
        0.0,
        0.0,
        1.17 * ang_to_bohr,
        0.0,
        0.0,
    ];
    let mut pots = [reshiki_mlip::OrbPotential::new(
        &cpu,
        hcn_z.to_vec(),
        0.0,
        1.0,
    )];
    let ts_opts = reshiki_optimize::ts::TsOptions {
        images: 7,
        ..Default::default()
    };
    let search = reshiki_optimize::ts::Search {
        numbers: &hcn_z,
        masses_amu: &hcn_masses,
        reactant: &reactant_bohr,
        product: &product_bohr,
        options: &ts_opts,
    };
    let ts_res =
        reshiki_optimize::ts::search(&mut pots, &search, |_| std::ops::ControlFlow::Continue(()))
            .expect("OrbMol-v2 HCN<->HNC TS search");
    let imag_cm1 = ts_res.frequencies_cm1.first().copied().unwrap_or(0.0);
    let barrier = ts_res.forward_barrier_kcal();
    eprintln!(
        "OrbMol-v2 HCN<->HNC TS: converged={}, barrier={barrier:.2} kcal/mol, imag_count={}, lowest_freq={imag_cm1:.1} cm^-1, connects={}",
        ts_res.saddle_converged, ts_res.imaginary, ts_res.connects,
    );
    assert!(ts_res.saddle_converged, "saddle should converge");
    assert_eq!(ts_res.imaginary, 1, "expected 1 imaginary mode");
    assert!(
        imag_cm1 < -500.0,
        "expected strong imaginary mode, got {imag_cm1}"
    );
    assert!(
        barrier > 30.0 && barrier < 60.0,
        "unexpected barrier: {barrier}"
    );
    assert!(ts_res.connects, "IRC should connect HCN and HNC");
}

fn load_xyz(path: &str) -> Option<(Vec<u8>, Vec<[f64; 3]>)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let n: usize = lines.next()?.trim().parse().ok()?;
    let _comment = lines.next()?;
    let mut z = Vec::with_capacity(n);
    let mut pos = Vec::with_capacity(n);
    for line in lines.take(n) {
        let mut it = line.split_whitespace();
        let sym = it.next()?;
        let x: f64 = it.next()?.parse().ok()?;
        let y: f64 = it.next()?.parse().ok()?;
        let zv: f64 = it.next()?.parse().ok()?;
        let num = match sym {
            "H" => 1,
            "C" => 6,
            "N" => 7,
            "O" => 8,
            "F" => 9,
            "P" => 15,
            "S" => 16,
            "Cl" => 17,
            "Fe" => 26,
            "Ni" => 28,
            "Ru" => 44,
            "Pd" => 46,
            "Pt" => 78,
            "Ti" => 22,
            "Cr" => 24,
            _ => return None,
        };
        z.push(num);
        pos.push([x, y, zv]);
    }
    Some((z, pos))
}

#[test]
#[ignore = "benchmark comparing Metal, wgpu, Accelerate, and faer"]
fn benchmark_cross_platform_backends() {
    let Some(path) = test_weights_path() else {
        eprintln!("weights not found (set RESHIKI_MLIP_TEST_WEIGHTS)");
        return;
    };
    let weights = OrbWeights::load(&path).expect("load weights");

    type BenchSystem = (&'static str, Vec<u8>, Vec<[f64; 3]>, f32, f32);
    let mut systems: Vec<BenchSystem> = vec![(
        "Water (3 atoms)",
        vec![8, 1, 1],
        vec![[0.0, 0.0, 0.0], [0.757, 0.586, 0.0], [-0.757, 0.586, 0.0]],
        0.0,
        1.0,
    )];
    let (az, apos) = aspirin_geometry();
    systems.push(("Aspirin (21 atoms)", az, apos, 0.0, 1.0));
    if let Some(bench_dir) = std::env::var_os("RESHIKI_MLIP_BENCH_DIR").map(PathBuf::from) {
        if let Some((fz, fpos)) = load_xyz(&bench_dir.join("ferrocene.xyz").to_string_lossy()) {
            systems.push(("Ferrocenium+ (21 atoms, q=+1 s=2)", fz, fpos, 1.0, 2.0));
        }
        if let Some((rz, rpos)) = load_xyz(&bench_dir.join("ritonavir.xyz").to_string_lossy()) {
            systems.push(("Ritonavir (98 atoms)", rz, rpos, 0.0, 1.0));
        }
    }

    let backends: Vec<(&str, Backend)> = vec![
        #[cfg(all(target_os = "macos", feature = "metal"))]
        ("Metal FP32", Backend::MetalFp32),
        #[cfg(feature = "wgpu")]
        ("wgpu FP32", Backend::WgpuFp32),
        #[cfg(all(target_os = "macos", feature = "accelerate"))]
        ("Accelerate AMX", Backend::Accelerate),
        ("faer CPU (4T)", Backend::Faer),
    ];

    for (bname, backend) in backends {
        let model = OrbModel::with_memory_mode(weights.clone(), backend, 4, MemoryMode::Fast);
        model.init_backend().expect("init backend");
        for (sname, z, pos, q, s) in &systems {
            // Warmup
            let out = model.evaluate(z, pos, *q, *s).expect("warmup");
            let iters = if z.len() > 50 { 5 } else { 15 };
            let t0 = Instant::now();
            for _ in 0..iters {
                let _ = model.evaluate(z, pos, *q, *s).expect("eval");
            }
            let ms = t0.elapsed().as_secs_f64() * 1e3 / (iters as f64);
            eprintln!(
                "BENCH | {bname:16} | {sname:34} | E={:.6} eV | edges={:4} | {ms:6.2} ms/eval",
                out.energy_ev, out.n_edges
            );
        }
    }
}

#[test]
#[ignore = "requires OrbMol weights and a release build"]
fn benchmark_cpu_relaxation() {
    benchmark_relaxation(Backend::Faer);
}

#[cfg(feature = "wgpu")]
#[test]
#[ignore = "requires OrbMol weights, a GPU and a release build"]
fn benchmark_wgpu_relaxation() {
    benchmark_relaxation(Backend::WgpuFp32);
}

// Run each backend in a separate test process for cold startup measurements.
// RESHIKI_MLIP_BENCH_DUMP adds full-precision inputs to parity comparisons
// (energy and forces, then final energy, positions and gradient) outside the timers.
fn benchmark_relaxation(backend: Backend) {
    use reshiki_mlip::{EV_PER_HARTREE, OrbPotential, gpu_probe::default_auto_threads};
    use reshiki_optimize::{ANGSTROM_PER_BOHR, Options, Status, optimize};

    let dump = std::env::var_os("RESHIKI_MLIP_BENCH_DUMP").is_some();
    let fixture = |name: &str| load_xyz(&format!("../../tests/fixtures/xtb/{name}.xyz")).unwrap();
    let systems = [
        ("aspirin", aspirin_geometry()),
        ("water", fixture("water")),
        (
            "butanol",
            fixture("conformers-desktop-butanol-uff-macos-arm64"),
        ),
        ("caffeine", fixture("caffeine")),
        ("Ru2", fixture("diruthenium_tetrahydride_gfn2")),
    ];
    let path = test_weights_path().expect("set RESHIKI_MLIP_TEST_WEIGHTS");
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    let weights = OrbWeights::load(&path).unwrap();
    let load = ms(start);
    let threads = default_auto_threads();
    let model = OrbModel::new(weights, backend, threads);
    model.init_backend().unwrap();
    let ready = ms(start);
    let (z, pos) = &systems[0].1;
    model.evaluate(z, pos, 0.0, 1.0).unwrap();
    let cold = ms(start);
    println!(
        "OPEN {} threads={threads} load={load:.2} init={:.2} cold_aspirin={cold:.2} ms",
        model.device_description(),
        ready - load
    );
    for (name, (z, pos)) in systems {
        let out = model.evaluate(&z, &pos, 0.0, 1.0).unwrap();
        let mut times = [0.0; 15];
        for dt in &mut times {
            let t = Instant::now();
            std::hint::black_box(model.evaluate(&z, &pos, 0.0, 1.0).unwrap());
            *dt = ms(t);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "EVAL {name} n={} edges={} median={:.3} ms E={:.10} eV",
            z.len(),
            out.n_edges,
            times[times.len() / 2],
            out.energy_ev
        );
        if dump {
            println!(
                "DATA {name} {}",
                serde_json::to_string(&(out.energy_ev, &out.forces_ev_per_ang)).unwrap()
            );
        }
        if !matches!(name, "aspirin" | "butanol" | "caffeine") {
            continue;
        }
        let initial: Vec<_> = pos
            .iter()
            .flatten()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect();
        let mut potential = OrbPotential::new(&model, z.clone(), 0.0, 1.0);
        let t = Instant::now();
        let result = optimize(&mut potential, &z, &initial, &Options::default(), |_| {
            std::ops::ControlFlow::Continue(())
        });
        let elapsed = ms(t);
        let gmax = result.gradient.iter().map(|x| x.abs()).fold(0.0, f64::max);
        println!(
            "OPT {name} {:?} {:?} steps={} evals={} total={elapsed:.2} ms E={:.10} eV gmax={gmax:.3e} Eh/bohr",
            result.method,
            result.status,
            result.steps,
            potential.eval_count,
            result.energy * EV_PER_HARTREE
        );
        if dump {
            println!(
                "END {name} {}",
                serde_json::to_string(&(
                    result.energy * EV_PER_HARTREE,
                    &result.positions,
                    &result.gradient
                ))
                .unwrap()
            );
        }
        assert_eq!(result.status, Status::Converged);
    }
    assert_eq!(model.active_backend(), backend);
}
