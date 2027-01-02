//! Direct MACE-MP-0b3 inference. Each run owns its Metal workspace.
use super::{Cancel, Failure, GPA_PER_EV_PER_ANG3, Mat3, Point, canceled};
use llmlip::{
    Cell, LlmlipModel, Mp0bRadialMode, Mp0bRadialPath, PredictionComputeDtype, PredictionOptions,
    PreparedPredictionWorkspace, Structure,
};
use reshiki_model::chemistry::ELEMENTS;
use sha2::{Digest, Sha256};
use std::{env, fs, path::Path, process::Command};

// llmlip tools/reference/mp0b_mac/check_fast_path.py, MODEL_FILES.
// LlmlipModel::load verifies each of the 64 tensor digests in this manifest.
const MODEL_FILES: [(&str, &str); 3] = [
    (
        "manifest.toml",
        "66a8f8cbe307253008c970b4ed7535d6e7917c19b276c42305b4b6a792087e61",
    ),
    (
        "mace_lite.json",
        "e16f3b0094af40fae28099d64744c2b3dfb560f36c935e57c0ce73a12e514973",
    ),
    (
        "upstream_state_dict_inventory.json",
        "7e1bd177277576c5c6d183387b2da7cabe55996c4327054da041cdbc7f0c13dc",
    ),
];

// llmlip 1929f8a, check_fast_path.configure_smoke_runtime(True, 4, False, False).
const GPU55: &[(&str, &str)] = &[
    ("LLMLIP_MP0B_PROFILE", "auto1044"),
    ("LLMLIP_CPU_POOL_ENTRY", "on"),
    ("LLMLIP_DYNAMIC_SKIN", "1"),
    ("LLMLIP_MACE_METAL", "0"),
    ("LLMLIP_MACE_MP0B_METAL", "1"),
    ("LLMLIP_MP0B_FRESH_METAL", "1"),
    ("LLMLIP_MP0B_RESIDENT_SKIN", "1"),
    ("LLMLIP_MP0B_DEVICE_SHELL", "checked"),
    ("LLMLIP_MP0B_REVERSE_TILE", "both"),
    ("LLMLIP_MP0B_SMALL_VJP", "1"),
    ("LLMLIP_MP0B_PRODUCT_TILE", "unroll"),
    ("LLMLIP_MP0B_SCALAR_TILE", "unroll"),
    ("LLMLIP_MP0B_VALUE_TILE", "unroll"),
    ("LLMLIP_MP0B_LOCAL_HEAD", "1"),
    ("LLMLIP_MP0B_PAIR_OVERLAP", "0"),
    ("LLMLIP_TRIAL_RECEIVER_VECTOR", "1"),
    ("LLMLIP_DYNAMIC_EDGE_ADJOINT", "1"),
    ("LLMLIP_DYNAMIC_LATE_CARTESIAN", "off"),
    ("LLMLIP_DYNAMIC_RECEIVER_SCRATCH", "1"),
    ("LLMLIP_MP0B_REQUIRE_METAL", "1"),
];

// This revision reads its Metal policy from the environment and caches parts
// of it on first use. Set only llmlip's variables, before any prediction.
fn configured() -> bool {
    GPU55
        .iter()
        .all(|&(key, value)| env::var_os(key).is_some_and(|v| v == value))
}

fn configured_command() -> std::io::Result<Command> {
    let mut command = Command::new(env::current_exe()?);
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"LLMLIP_") {
            command.env_remove(key);
        }
    }
    command.envs(GPU55.iter().copied());
    Ok(command)
}

/// At startup, replace the process image once if necessary. This keeps the PID
/// and arguments, avoids mutating a live process environment, and never starts
/// a child process. Other CLI commands and worker modes skip this entirely.
pub fn prepare_mace_metal() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    if !configured() {
        return Err(configured_command()?.args(env::args_os().skip(1)).exec());
    }
    Ok(())
}

pub(super) struct Mace {
    model: LlmlipModel,
    structure: Structure,
    workspace: PreparedPredictionWorkspace,
    pool: rayon::ThreadPool,
}

fn failure(error: impl std::fmt::Display) -> Failure {
    Failure::Other(format!("MACE Metal: {error}"))
}

impl Mace {
    fn structure(numbers: &[u8], cell: Mat3) -> Result<Structure, Failure> {
        let species = numbers
            .iter()
            .map(|&z| {
                ELEMENTS
                    .get(usize::from(z))
                    .filter(|_| z != 0)
                    .map(|e| e.symbol.to_owned())
                    .ok_or_else(|| failure(format!("invalid atomic number {z}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Structure::new(species, Vec::with_capacity(numbers.len()))
            .with_cell(Cell::new(cell), [true; 3]))
    }

    pub(super) fn new(
        dir: &Path,
        numbers: &[u8],
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Self, Failure> {
        if !configured() {
            return Err(failure(
                "restart ReShiki after installing the model to initialize the Metal profile",
            ));
        }
        let structure = Self::structure(numbers, cell)?;
        for (name, digest) in MODEL_FILES {
            let bytes = fs::read(dir.join(name)).map_err(failure)?;
            if format!("{:x}", Sha256::digest(bytes)) != digest {
                return Err(failure(format!(
                    "MACE-MP-0b3 Medium SHA-256 mismatch for {name}"
                )));
            }
        }
        // The resident Metal skin needs a supported thread count. Leave the
        // application's global Rayon pool and other calculation engines alone.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .map_err(failure)?;
        let model = pool.install(|| LlmlipModel::load(dir)).map_err(failure)?;
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        Ok(Self {
            model,
            structure,
            workspace: PreparedPredictionWorkspace::new(),
            pool,
        })
    }

    /// Reset the graph for each independent structure, so even two
    /// nearby starts cannot share a neighbor skin depending on worker order.
    pub(super) fn reset_structure(&mut self, numbers: &[u8], cell: Mat3) -> Result<(), Failure> {
        self.structure = Self::structure(numbers, cell)?;
        self.workspace = PreparedPredictionWorkspace::new();
        Ok(())
    }

    pub(super) fn evaluate_cell(
        &mut self,
        positions: &[[f64; 3]],
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        // llmlip's checked Metal shell expires on cell changes. DynamicNeighbors
        // rebuilds or certifies the deformed shell and updates image translations.
        self.structure.cell = Some(Cell::new(cell));
        self.evaluate(positions, cancel)
    }

    pub(super) fn evaluate(
        &mut self,
        positions: &[[f64; 3]],
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        positions.clone_into(&mut self.structure.positions);
        let options = PredictionOptions {
            compute_energy: true,
            compute_forces: true,
            compute_stress: true,
            ..PredictionOptions::default()
        };
        let (prediction, path) = self
            .pool
            .install(|| {
                self.model.predict_with_radial_mode(
                    &self.structure,
                    &options,
                    PredictionComputeDtype::Float32,
                    Some(&mut self.workspace),
                    Mp0bRadialMode::Hermite,
                )
            })
            .map_err(|error| match &error {
                // The pinned llmlip returns this Metal error only for a graph
                // edge shorter than 0.01 Å, including periodic images.
                llmlip::ModelError::MaceLite(llmlip::MaceLiteError::Metal(reason))
                    if reason == "strict Metal: graph has distances outside the Hermite domain" =>
                {
                    Failure::AtomOverlap(format!("MACE Metal: atoms closer than 0.01 Å ({error})"))
                }
                _ => failure(error),
            })?;
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        if !matches!(
            path,
            Some(Mp0bRadialPath::Hermite1024 | Mp0bRadialPath::NoEdges)
        ) {
            return Err(failure("unexpected MACE radial path"));
        }
        // Strict Metal verifies device completion, shape and finiteness.
        let stress = prediction.stress.ok_or_else(|| failure("missing stress"))?;
        Ok(Point {
            energy_ev: prediction.energy.ok_or_else(|| failure("missing energy"))?,
            forces_ev_per_ang: prediction.forces.ok_or_else(|| failure("missing forces"))?,
            // ASE stress is positive in tension, in eV/Å³.
            stress_gpa: Some(stress.map(|row| row.map(|x| x * GPA_PER_EV_PER_ANG3))),
        })
    }
}

#[cfg(test)]
fn configured_test(name: &str) -> bool {
    // The test harness already has other threads. Only configure this test.
    if configured() {
        return true;
    }
    let status = configured_command()
        .unwrap()
        .args(["--ignored", "--exact", &format!("periodic::mace::{name}")])
        .status()
        .unwrap();
    assert!(status.success());
    false
}

#[test]
#[ignore = "requires Apple Silicon and RESHIKI_MACE_MODEL"]
fn mace_metal_resident_silicon() {
    if !configured_test("mace_metal_resident_silicon") {
        return;
    }
    // Independent llmlip FP32 Hermite results for the two-atom primitive
    // cell, followed by a 0.03 Å displacement along x.
    let cell = [
        [0., 2.7155, 2.7155],
        [2.7155, 0., 2.7155],
        [2.7155, 2.7155, 0.],
    ];
    let mut positions = [[0.; 3], [1.35775; 3]];
    let cancel = Cancel::default();
    let model = env::var_os("RESHIKI_MACE_MODEL").unwrap();
    let mut mace = Mace::new(Path::new(&model), &[14, 14], cell, &cancel).unwrap();
    let first = mace.evaluate(&positions, &cancel).unwrap();
    assert!((first.energy_ev + 10.76206331).abs() < 1e-5);
    assert!((first.stress_gpa.unwrap()[0][0] + 1.84551).abs() < 1e-3);
    positions[0][0] = 0.03;
    let second = mace.evaluate(&positions, &cancel).unwrap();
    assert!((second.energy_ev + 10.75637787).abs() < 1e-5);
    assert!((second.forces_ev_per_ang[0][0] + 0.37870556).abs() < 1e-4);
    assert!((second.stress_gpa.unwrap()[1][2] + 1.047).abs() < 1e-3);
    cancel.cancel();
    assert!(
        matches!(mace.evaluate(&positions, &cancel), Err(Failure::Other(message)) if message == "Calculation canceled")
    );
}

#[test]
#[ignore = "requires Apple Silicon and RESHIKI_MACE_MODEL"]
fn mace_metal_changing_cells_and_strain() {
    if !configured_test("mace_metal_changing_cells_and_strain") {
        return;
    }
    let model = env::var_os("RESHIKI_MACE_MODEL").unwrap();
    let cancel = Cancel::default();
    let open = |cell| Mace::new(Path::new(&model), &[14, 14], cell, &cancel).unwrap();
    let a = [
        [0., 2.7155, 2.7155],
        [2.7155, 0., 2.7155],
        [2.7155, 2.7155, 0.],
    ];
    let b = [[3.3, 0., 0.], [0.4, 3.7, 0.], [0., 0., 3.6]];
    let positions = [[0.03, 0., 0.], [1.35775; 3]];
    let mut resident = open(a);
    let overlap = [[0.; 3], [0.005, 2.7155, 2.7155]];
    assert!(matches!(
        resident.evaluate_cell(&overlap, a, &cancel),
        Err(Failure::AtomOverlap(_))
    ));
    // Hold Cartesian coordinates still so only the lattice invalidates the skin.
    for cell in [a, b, a] {
        let expected = open(cell).evaluate(&positions, &cancel).unwrap();
        let actual = resident.evaluate_cell(&positions, cell, &cancel).unwrap();
        assert!((actual.energy_ev - expected.energy_ev).abs() < 1e-5);
        for (f, g) in actual
            .forces_ev_per_ang
            .iter()
            .flatten()
            .zip(expected.forces_ev_per_ang.iter().flatten())
        {
            assert!((f - g).abs() < 1e-4);
        }
        for (s, t) in actual
            .stress_gpa
            .unwrap()
            .into_iter()
            .flatten()
            .zip(expected.stress_gpa.unwrap().into_iter().flatten())
        {
            assert!((s - t).abs() < 1e-3);
        }
    }
    let stress = resident
        .evaluate_cell(&positions, a, &cancel)
        .unwrap()
        .stress_gpa
        .unwrap();
    // At fixed fractional coordinates dE/dε_xx = V σ_xx. A small strain also
    // exercises the path where llmlip can reuse a certified neighbor shell.
    let mut energy = |strain: f64| {
        let deform = |[x, y, z]: [f64; 3]| [x * (1. + strain), y, z];
        resident
            .evaluate_cell(&positions.map(deform), a.map(deform), &cancel)
            .unwrap()
            .energy_ev
    };
    let h = 0.001;
    let numerical = (energy(h) - energy(-h)) / (2. * h * super::volume(a)) * GPA_PER_EV_PER_ANG3;
    assert!(
        (numerical - stress[0][0]).abs() < 0.02,
        "{numerical} vs {stress:?}"
    );
}

#[cfg(test)]
fn independent_structures() -> [crate::search::Structure; 4] {
    use crate::search::Structure as Start;
    let a = Start {
        numbers: vec![14, 14],
        positions_ang: vec![[0.03, 0., 0.], [1.35775; 3]],
        cell_ang: [
            [0., 2.7155, 2.7155],
            [2.7155, 0., 2.7155],
            [2.7155, 2.7155, 0.],
        ],
    };
    let b = Start {
        numbers: vec![6, 14],
        ..a.clone()
    };
    let c = Start {
        numbers: vec![79],
        positions_ang: vec![[0.; 3]],
        cell_ang: [[0., 2., 2.], [2., 0., 2.], [2., 2., 0.]],
    };
    // Change species with the same shape, shrink the graph, then restore it.
    [a.clone(), b, c, a]
}

#[test]
#[ignore = "requires Apple Silicon and RESHIKI_MACE_MODEL"]
fn mace_metal_batch_matches_fresh_single_points() {
    if !configured_test("mace_metal_batch_matches_fresh_single_points") {
        return;
    }
    let path = env::var_os("RESHIKI_MACE_MODEL").unwrap();
    let model = super::FixedModel::MaceMetal(path.clone().into());
    let cancel = Cancel::default();
    let structures = independent_structures();
    let energies = model.batch_energies(&structures, &cancel).unwrap();
    assert_eq!(energies.len(), structures.len());
    for (frame, actual) in structures.iter().zip(energies) {
        let mut fresh =
            Mace::new(Path::new(&path), &frame.numbers, frame.cell_ang, &cancel).unwrap();
        let expected = fresh.evaluate(&frame.positions_ang, &cancel).unwrap();
        assert!((actual - expected.energy_ev).abs() < 1e-5);
    }
}

#[test]
#[ignore = "requires Apple Silicon and RESHIKI_MACE_MODEL"]
fn mace_metal_search_reuses_weights_across_compositions() {
    use crate::search::SearchModel;

    if !configured_test("mace_metal_search_reuses_weights_across_compositions") {
        return;
    }
    let model = SearchModel::MaceMetal(env::var_os("RESHIKI_MACE_MODEL").unwrap().into());
    let cancel = Cancel::default();
    let structures = independent_structures();
    let opts = super::CellOptOptions {
        max_steps: 2,
        ..Default::default()
    };
    let open =
        |s| super::SearchWorker::open(Path::new(""), s, model.clone(), 2, 4, &cancel).unwrap();
    let mut resident = open(&structures[0]);
    for initial in &structures {
        let mut fresh = open(initial);
        let expected = fresh
            .relax(initial.clone(), &opts, &cancel, || false)
            .unwrap();
        let actual = resident
            .relax(initial.clone(), &opts, &cancel, || false)
            .unwrap();
        assert_eq!(actual.stop, expected.stop);
        assert_eq!(actual.evaluations, expected.evaluations);
        assert!((actual.input.stress_max_gpa - expected.input.stress_max_gpa).abs() < 1e-3);
        let (actual, expected) = (actual.frame, expected.frame);
        assert_eq!(actual.step, expected.step);
        assert!((actual.energy_ev - expected.energy_ev).abs() < 1e-5);
        assert!((actual.fmax_ev_per_ang - expected.fmax_ev_per_ang).abs() < 1e-4);
        assert!((actual.stress_max_gpa - expected.stress_max_gpa).abs() < 1e-3);
    }
    cancel.cancel();
    assert!(matches!(
        resident.relax(structures[0].clone(), &opts, &cancel, ||false),
        Err(Failure::Other(message)) if message == "Calculation canceled"
    ));
}
