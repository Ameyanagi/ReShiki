//! Native conservative PET-OAM-L evaluation. Each job or crystal search
//! owns one model and its reusable inference buffers.
#[cfg(feature = "pet-native")]
use super::canceled;
use super::{Cancel, Engine, Failure, Mat3, Point};
use crate::search::Structure;
#[cfg(feature = "pet-native")]
pub use reshiki_pet::PET_WEIGHTS_SHA256;
#[cfg(feature = "pet-native")]
use reshiki_pet::{Device, Frame, Model};
#[cfg(feature = "pet-native")]
use std::{env, ffi::OsStr, path::PathBuf};

#[cfg(feature = "pet-native")]
mod batch;
#[cfg(feature = "pet-native")]
pub(crate) use batch::PetBatch;
const BATCH_ATOMS: usize = 128;

#[cfg(not(feature = "pet-native"))]
pub const PET_WEIGHTS_SHA256: &str =
    "d0323ca9e4ad3feee8710017b81d50ea3c454f5a59031e39a374d32607658c86";
#[cfg(not(feature = "pet-native"))]
const UNAVAILABLE: &str = "PET-OAM-L requires a build with native PET support (pet-native).";

/// PET fixed-lattice relaxation. Joint cell relaxation has a separate solver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PetOptimizer {
    #[default]
    Auto,
    Anc,
    Fixed30,
    Adaptive,
    Lbfgs,
}

impl PetOptimizer {
    pub fn resolve(self, atoms: usize) -> Self {
        match self {
            Self::Auto if atoms < 64 => Self::Adaptive,
            Self::Auto => Self::Lbfgs,
            method => method,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PetConfig {
    pub optimizer: PetOptimizer,
    #[cfg(feature = "pet-native")]
    checkpoint: PathBuf,
    #[cfg(feature = "pet-native")]
    reuse_sites: bool,
    metal: bool,
}

#[cfg(feature = "pet-native")]
fn select_metal(gpu: Option<bool>, requested: Option<&OsStr>) -> Result<bool, String> {
    let available = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    let metal = match (gpu, requested) {
        (Some(gpu), _) => gpu,
        (None, None) => available,
        (None, Some(value)) if value.is_empty() => available,
        (None, Some(value)) if value == "cpu" => false,
        (None, Some(value)) if value == "metal" || value == "mps" => true,
        _ => return Err("RESHIKI_PET_DEVICE must be cpu or metal".into()),
    };
    if metal && !available {
        return Err("PET Metal requires Apple Silicon. Select CPU.".into());
    }
    Ok(metal)
}

impl PetConfig {
    /// Use the same site policy for CLI runs and the warm timing example.
    #[cfg(feature = "pet-native")]
    pub fn site_reuse_from_env() -> Result<bool, String> {
        match env::var_os("RESHIKI_PET_SITE_REUSE").as_deref() {
            None => Ok(true),
            Some(v) if v.is_empty() || v == "1" => Ok(true),
            Some(v) if v == "0" => Ok(false),
            _ => Err("RESHIKI_PET_SITE_REUSE must be 0 or 1".into()),
        }
    }

    /// Concurrent optimizers can share one Metal batch. The CPU kernels
    /// already use parallel BLAS and Rayon for each individual structure.
    pub fn search_workers(&self, max_atoms: usize) -> usize {
        if self.metal {
            (BATCH_ATOMS / max_atoms.max(1)).clamp(1, 8)
        } else {
            1
        }
    }

    /// Resolve the local checkpoint. Model::load verifies the bytes before use.
    #[cfg(feature = "pet-native")]
    pub fn from_env(gpu: Option<bool>) -> Result<Self, String> {
        let metal = select_metal(gpu, env::var_os("RESHIKI_PET_DEVICE").as_deref())?;
        let checkpoint = if let Some(path) =
            env::var_os("RESHIKI_PET_MODEL").filter(|x| !x.is_empty())
        {
            let path = PathBuf::from(path);
            if !path.is_file() {
                return Err("RESHIKI_PET_MODEL does not point to a file. Correct the path or unset it to use the installed checkpoint.".into());
            }
            path
        } else {
            directories_next::ProjectDirs::from("org", "reshiki", "ReShiki")
                .map(|d| d.data_local_dir().join("mlip-models/pet-oam-l-v0.1.1.ckpt"))
                .filter(|p| p.is_file())
                .ok_or("Run reshiki --cli download-model pet-oam-l or set RESHIKI_PET_MODEL to the local checkpoint.")?
        };
        Ok(Self {
            optimizer: PetOptimizer::Auto,
            checkpoint: std::path::absolute(checkpoint).map_err(|e| e.to_string())?,
            metal,
            reuse_sites: Self::site_reuse_from_env()?,
        })
    }

    #[cfg(not(feature = "pet-native"))]
    pub fn from_env(_: Option<bool>) -> Result<Self, String> {
        Err(UNAVAILABLE.into())
    }

    pub fn backend(&self) -> &'static str {
        if self.metal {
            "Rust · Metal FP32"
        } else if cfg!(target_os = "macos") {
            "Rust · Accelerate FP32"
        } else {
            "Rust · faer FP32"
        }
    }

    pub fn engine(&self) -> Engine {
        Engine {
            name: "reshiki-pet".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            license: "MIT OR Apache-2.0".into(),
            source: "https://github.com/Ameyanagi/ReShiki".into(),
            rev: "pet-oam-l-v0.1.1".into(),
        }
    }

    #[cfg(feature = "pet-native")]
    fn load(&self, cancel: &Cancel) -> Result<Model, Failure> {
        let device = if self.metal {
            Device::Metal
        } else {
            Device::Cpu
        };
        let mut model = run(cancel, || Model::load(&self.checkpoint, device))?;
        model.set_site_reuse(self.reuse_sites);
        if !self.metal
            && let Some(bytes) = reshiki_process_heap::remaining_bytes()
        {
            // Weights are already charged. Leave room for neighbor lists,
            // BLAS temporaries, the optimizer and trajectory output.
            // On x86, faer's packed panels can hold two ~32 MiB blocks
            // during growth. Accelerate allocates outside the Rust heap.
            let reserve_mib = if cfg!(all(target_arch = "x86_64", not(target_os = "macos"))) {
                128
            } else {
                64
            };
            model.limit_workspace(bytes.saturating_sub(reserve_mib * 1024 * 1024));
        } else if let Some(available) =
            reshiki_process_heap::policy::Capabilities::memory_headroom()
        {
            // Metal allocates outside the Rust heap. Account for other apps
            // and already resident jobs, leaving a fifth of the headroom free.
            let bytes = usize::try_from(available).unwrap_or(usize::MAX);
            model.limit_workspace(bytes - bytes / 5);
        }
        Ok(model)
    }
}

#[cfg(feature = "pet-native")]
fn run<T>(cancel: &Cancel, operation: impl FnOnce() -> Result<T, String>) -> Result<T, Failure> {
    if cancel.is_cancelled() {
        return Err(canceled());
    }
    let result = operation();
    if cancel.is_cancelled() {
        return Err(canceled());
    }
    result.map_err(|error| {
        if error == "PET requires distinct atomic positions" {
            Failure::AtomOverlap(error)
        } else {
            Failure::Other(format!("PET-OAM-L: {error}"))
        }
    })
}

#[cfg(feature = "pet-native")]
fn check_elements(model: &Model, numbers: &[u8]) -> Result<(), Failure> {
    if let Some(&z) = numbers.iter().find(|&&z| !model.supports(z)) {
        return Err(Failure::Other(format!(
            "PET-OAM-L: unsupported atomic number {z}"
        )));
    }
    Ok(())
}

#[cfg(feature = "pet-native")]
fn frame(structure: &Structure) -> Frame<'_> {
    Frame {
        numbers: &structure.numbers,
        positions: &structure.positions_ang,
        cell: structure.cell_ang,
    }
}

#[cfg(feature = "pet-native")]
impl From<reshiki_pet::Point> for Point {
    fn from(point: reshiki_pet::Point) -> Self {
        Self {
            energy_ev: point.energy_ev,
            forces_ev_per_ang: point.forces_ev_per_ang,
            stress_gpa: Some(point.stress_gpa),
        }
    }
}

pub(super) struct Pet {
    #[cfg(feature = "pet-native")]
    model: Model,
    numbers: Vec<u8>,
    cell: Mat3,
}

impl Pet {
    #[cfg(feature = "pet-native")]
    pub(super) fn single_point(
        &mut self,
        positions: &[[f64; 3]],
        gradients: bool,
        cancel: &Cancel,
    ) -> Result<(Point, usize), Failure> {
        let point = if gradients {
            self.evaluate(positions, cancel)?
        } else {
            let frame = Frame {
                numbers: &self.numbers,
                positions,
                cell: self.cell,
            };
            let energy_ev = run(cancel, || self.model.energies(&[frame]))?
                .pop()
                .ok_or_else(|| Failure::Other("PET returned no energy".into()))?;
            Point {
                energy_ev,
                forces_ev_per_ang: Vec::new(),
                stress_gpa: None,
            }
        };
        Ok((point, self.model.scheduled_sites()))
    }

    #[cfg(feature = "pet-native")]
    pub(super) fn new(
        config: &PetConfig,
        numbers: &[u8],
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Self, Failure> {
        let model = config.load(cancel)?;
        check_elements(&model, numbers)?;
        Ok(Self {
            model,
            numbers: numbers.to_vec(),
            cell,
        })
    }

    #[cfg(not(feature = "pet-native"))]
    pub(super) fn new(_: &PetConfig, _: &[u8], _: Mat3, _: &Cancel) -> Result<Self, Failure> {
        Err(Failure::Other(UNAVAILABLE.into()))
    }

    pub(super) fn reset_structure(&mut self, numbers: &[u8], cell: Mat3) -> Result<(), Failure> {
        numbers.clone_into(&mut self.numbers);
        self.cell = cell;
        Ok(())
    }

    pub(super) fn evaluate_cell(
        &mut self,
        positions: &[[f64; 3]],
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        self.cell = cell;
        self.evaluate(positions, cancel)
    }

    #[cfg(feature = "pet-native")]
    pub(super) fn evaluate(
        &mut self,
        positions: &[[f64; 3]],
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        let frame = Frame {
            numbers: &self.numbers,
            positions,
            cell: self.cell,
        };
        run(cancel, || self.model.evaluate(frame)).map(Point::from)
    }

    #[cfg(not(feature = "pet-native"))]
    pub(super) fn evaluate(&mut self, _: &[[f64; 3]], _: &Cancel) -> Result<Point, Failure> {
        Err(Failure::Other(UNAVAILABLE.into()))
    }
}

#[cfg(not(feature = "pet-native"))]
pub(super) fn batch_energies(
    _: &PetConfig,
    _: &[Structure],
    _: &Cancel,
) -> Result<Vec<f64>, (usize, Failure)> {
    Err((1, Failure::Other(UNAVAILABLE.into())))
}

/// Keep each cell intact. A single large frame may exceed the soft atom target.
#[cfg(feature = "pet-native")]
fn batch_len(frames: &[Frame<'_>]) -> usize {
    let mut atoms = 0;
    for (i, frame) in frames.iter().enumerate() {
        atoms += frame.numbers.len();
        if i > 0 && atoms > BATCH_ATOMS {
            return i;
        }
    }
    frames.len()
}

/// Evaluate disjoint periodic graphs in input order without the reverse pass.
#[cfg(feature = "pet-native")]
pub(super) fn batch_energies(
    config: &PetConfig,
    frames: &[Structure],
    cancel: &Cancel,
) -> Result<Vec<f64>, (usize, Failure)> {
    if frames.is_empty() {
        return Err((1, Failure::Other("PET-OAM-L: empty batch".into())));
    }
    let mut model = config.load(cancel).map_err(|e| (1, e))?;
    let mut rows = Vec::with_capacity(frames.len());
    for (i, structure) in frames.iter().enumerate() {
        check_elements(&model, &structure.numbers).map_err(|e| (i + 1, e))?;
        rows.push(frame(structure));
    }

    let mut energies = Vec::with_capacity(rows.len());
    let mut remaining = rows.as_slice();
    while !remaining.is_empty() {
        let (batch, rest) = remaining.split_at(batch_len(remaining));
        let offset = energies.len() + 1;
        match run(cancel, || model.energies(batch)) {
            Ok(values) => energies.extend(values),
            Err(error) => {
                // Only retry failed batches to locate a malformed input. A
                // batch-wide device or resource failure must still propagate.
                if batch.len() > 1 && !cancel.is_cancelled() {
                    for (i, frame) in batch.iter().enumerate() {
                        run(cancel, || model.energies(std::slice::from_ref(frame)))
                            .map_err(|e| (offset + i, e))?;
                    }
                }
                return Err((offset, error));
            }
        }
        remaining = rest;
    }
    Ok(energies)
}

#[cfg(not(feature = "pet-native"))]
#[test]
fn unavailable_without_native_support() {
    for gpu in [None, Some(false), Some(true)] {
        assert_eq!(PetConfig::from_env(gpu).unwrap_err(), UNAVAILABLE);
    }
}

#[cfg(all(test, feature = "pet-native"))]
mod tests {
    use super::*;

    #[test]
    fn fixed_cell_defaults_keep_dense_anc_off_large_cells() {
        use crate::periodic::FixedModel;
        use reshiki_optimize::{Acceleration, LineSearch, Method, Rebuild};
        let pet = FixedModel::Pet(PetConfig {
            optimizer: PetOptimizer::Auto,
            checkpoint: PathBuf::new(),
            metal: false,
            reuse_sites: true,
        });
        let cell = [[5., 0., 0.], [0., 6., 0.], [0., 0., 7.]];
        let small = pet.ion_options(63, cell);
        assert_eq!(small.method, Method::AncRfo);
        assert_eq!(small.acceleration, Acceleration::Gdiis);
        assert_eq!(small.rebuild, Rebuild::AdaptiveLbfgs);
        let large = pet.ion_options(64, cell);
        assert_eq!(large.method, Method::Lbfgs);
        assert_eq!(large.line_search, LineSearch::Float32);
        assert!(large.preconditioner_cell_bohr.is_some());
        assert_eq!(
            small.preconditioner_cell_bohr,
            large.preconditioner_cell_bohr
        );
        let polymer = FixedModel::Polymer.ion_options(64, cell);
        assert_eq!(polymer.line_search, LineSearch::Armijo);
        assert!(polymer.preconditioner_cell_bohr.is_none());
    }

    #[test]
    fn metal_workers_fit_the_largest_requested_cell_in_one_batch() {
        let config = PetConfig {
            optimizer: PetOptimizer::Auto,
            checkpoint: PathBuf::new(),
            metal: true,
            reuse_sites: true,
        };
        for (n, workers) in [(4, 8), (16, 8), (32, 4), (64, 2), (65, 1), (256, 1)] {
            assert_eq!(config.search_workers(n), workers);
        }
        assert_eq!(
            PetConfig {
                metal: false,
                ..config
            }
            .search_workers(4),
            1
        );
    }

    #[test]
    fn explicit_device_overrides_environment_and_metal_is_never_emulated() {
        let metal = cfg!(all(target_os = "macos", target_arch = "aarch64"));
        assert_eq!(select_metal(None, None), Ok(metal));
        assert_eq!(select_metal(None, Some(OsStr::new("cpu"))), Ok(false));
        assert_eq!(
            select_metal(Some(false), Some(OsStr::new("metal"))),
            Ok(false)
        );
        assert!(select_metal(None, Some(OsStr::new("cuda"))).is_err());
        for selection in [
            select_metal(Some(true), Some(OsStr::new("cpu"))),
            select_metal(None, Some(OsStr::new("metal"))),
            select_metal(None, Some(OsStr::new("mps"))),
        ] {
            if metal {
                assert_eq!(selection, Ok(true));
            } else {
                assert!(selection.unwrap_err().contains("Apple Silicon"));
            }
        }
    }

    #[test]
    fn cancellation_is_checked_before_and_after_native_work() {
        let cancel = Cancel::default();
        let result = run(&cancel, || {
            cancel.cancel();
            Ok(())
        });
        assert!(matches!(result, Err(Failure::Other(msg)) if msg == "Calculation canceled"));
        let result = run::<()>(&cancel, || panic!("should not start native work"));
        assert!(matches!(result, Err(Failure::Other(msg)) if msg == "Calculation canceled"));
    }

    #[test]
    fn only_the_coincident_site_error_is_a_recoverable_overlap() {
        let fail = |message: &str| run::<()>(&Cancel::default(), || Err(message.into()));
        assert!(matches!(
            fail("PET requires distinct atomic positions"),
            Err(Failure::AtomOverlap(_))
        ));
        assert!(matches!(
            fail("non-finite PET energy"),
            Err(Failure::Other(_))
        ));
    }

    #[test]
    fn batch_limit_counts_atoms_and_does_not_split_a_large_cell() {
        let numbers = [14; 129];
        let positions = [[0.; 3]; 129];
        let frame = |n: usize| Frame {
            numbers: &numbers[..n],
            positions: &positions[..n],
            cell: [[0.; 3]; 3],
        };
        let frames = [frame(32), frame(96), frame(1), frame(129), frame(2)];
        assert_eq!(batch_len(&frames), 2);
        assert_eq!(batch_len(&frames[2..]), 1);
        assert_eq!(batch_len(&frames[3..]), 1);
        assert_eq!(batch_len(&frames[4..]), 1);
    }

    #[test]
    #[ignore = "requires the official PET-OAM-L v0.1.1 checkpoint"]
    fn pet_energy_batches_preserve_order_and_report_the_failing_frame() {
        let config = PetConfig::from_env(None).unwrap();
        let cancel = Cancel::default();
        let oxygen = Structure {
            numbers: vec![8, 8],
            positions_ang: vec![[0.; 3], [1.235, 0., 0.]],
            cell_ang: [[16., 0., 0.], [0., 17., 0.], [0., 0., 18.]],
        };
        let gold = Structure {
            numbers: vec![79],
            positions_ang: vec![[8.; 3]],
            cell_ang: oxygen.cell_ang,
        };
        let mut frames = vec![oxygen.clone(); 64];
        frames.extend([gold, oxygen]);
        let energies = batch_energies(&config, &frames, &cancel).unwrap();
        assert_eq!(energies.len(), frames.len());
        // Independent conservative ASE reference values from crates/pet/tests/reference.json.
        for (i, energy) in energies.into_iter().enumerate() {
            let expected = if i == 64 { -1.06559062 } else { -9.70569611 };
            assert!(
                (energy - expected).abs() < 1e-4,
                "frame {}: {energy}",
                i + 1
            );
        }
        frames[65].positions_ang[1] = frames[65].cell_ang[0];
        let failure = batch_energies(&config, &frames, &cancel).unwrap_err();
        assert!(matches!(failure, (66, Failure::AtomOverlap(_))));
        frames[65].numbers[0] = 118;
        let failure = batch_energies(&config, &frames, &cancel).unwrap_err();
        assert!(matches!(failure, (66, Failure::Other(msg)) if msg.contains("118")));
    }
}
