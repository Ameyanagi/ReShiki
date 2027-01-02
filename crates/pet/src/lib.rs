//! Native, conservative PET-OAM-L v0.1.1 inference. See NOTICE for
//! provenance and the upstream BSD-3-Clause license.

#![cfg(feature = "engine")]

mod graph;
mod weights;
pub use graph::{CUTOFF as CUTOFF_ANG, component_sizes};
pub use weights::PET_WEIGHTS_SHA256;

mod blas;
mod cpu;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod gpu;
mod input;
mod program;

use input::{Composition, Input, Readback};
use program::Program;
use std::path::Path;
use weights::{WEIGHT_WORDS, Weights};

/// Device for conservative, single-precision inference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Metal,
}

/// A neutral crystal. All three row lattice vectors and Cartesian positions
/// are in Å. Positions may be unwrapped.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub numbers: &'a [u8],
    pub positions: &'a [[f64; 3]],
    pub cell: [[f64; 3]; 3],
}

/// The energy and its conservative derivatives. Positive stress is tensile.
#[derive(Debug)]
pub struct Point {
    pub energy_ev: f64,
    pub forces_ev_per_ang: Vec<[f64; 3]>,
    pub stress_gpa: [[f64; 3]; 3],
}

/// Keep a model alive across the trajectory. Its scratch space is reused
/// between evaluations, even when the composition or cell changes.
pub struct Model {
    composition: Composition,
    backend: Backend,
    program: Option<(Shape, Program)>,
    reuse_sites: bool,
}

#[derive(PartialEq, Eq)]
struct Shape {
    atoms: usize,
    edges: usize,
    scores: usize,
    gradients: bool,
}

enum Backend {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    Metal(gpu::Gpu),
    Cpu(cpu::Cpu),
}

impl Backend {
    fn run<'a>(
        &'a mut self,
        data: &Input,
        cache: &mut Option<(Shape, Program)>,
        gradients: bool,
        reuse_sites: bool,
    ) -> Result<Readback<'a>, String> {
        let reduced = if reuse_sites {
            data.repeated_sites()
        } else {
            None
        };
        let data = reduced.as_ref().map_or(data, |r| &r.input);
        // Only the operation schedule depends on shape. Rebuild the graph
        // and upload every input even when these dimensions are unchanged.
        let shape = Shape {
            atoms: data.nodes.len(),
            edges: data.edges.len(),
            scores: data.scores,
            gradients,
        };
        let (metal, limit) = match self {
            Self::Cpu(cpu) => (false, cpu.max_words),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::Metal(gpu) => (true, gpu.upload(data)?),
        };
        let program = match cache {
            Some((previous, program))
                if *previous == shape && program.sizes.iter().sum::<usize>() <= limit =>
            {
                program
            }
            _ => {
                let compiled = Program::new(&shape, metal, limit)?;
                &mut cache.insert((shape, compiled)).1
            }
        };
        let result = match self {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Self::Metal(gpu) => gpu.run(data, program, limit),
            Self::Cpu(cpu) => cpu.run(data, program),
        }?;
        Ok(match reduced {
            Some(reduced) => reduced.expand(result),
            None => result,
        })
    }
}

impl Model {
    /// Load the publisher's original PET-OAM-L v0.1.1 checkpoint.
    pub fn load(path: impl AsRef<Path>, device: Device) -> Result<Self, String> {
        let file = Weights::open(path.as_ref())?;
        let mut backend = match device {
            Device::Cpu => Backend::Cpu(cpu::Cpu {
                weights: vec![0.; WEIGHT_WORDS],
                buffers: vec![],
                max_words: program::DEFAULT_WORDS,
            }),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Device::Metal => Backend::Metal(gpu::Gpu::new(WEIGHT_WORDS)?),
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
            Device::Metal => return Err("PET Metal requires Apple Silicon".into()),
        };
        let storage = match &mut backend {
            Backend::Cpu(cpu) => cpu.weights.as_mut_slice(),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Backend::Metal(gpu) => gpu.weight_storage(),
        };
        let mut weights = Weights::read(file, storage)?;
        weights.fold_edge_inputs();
        weights.fold_first_center();
        weights.fold_node_head();
        weights.fold_pair_inputs();
        let composition = Composition {
            baseline: weights.baseline,
            scale: weights.scale,
            species: weights.species,
        };
        Ok(Self {
            composition,
            backend,
            program: None,
            reuse_sites: true,
        })
    }

    /// Share work across exactly repeated neighborhoods in a periodic cell.
    /// Enabled by default. Disable it to time or validate a full-cell pass.
    pub fn set_site_reuse(&mut self, enabled: bool) {
        self.reuse_sites = enabled;
    }

    /// Number of centers in the last scheduled network pass. The public
    /// result always contains one force vector for every original atom.
    pub fn scheduled_sites(&self) -> usize {
        self.program.as_ref().map_or(0, |(shape, _)| shape.atoms)
    }

    /// Set the activation budget, excluding weights and input/output data.
    /// Large gradient calculations can trade extra projections for memory.
    /// The device working-set limit still applies on Metal.
    pub fn limit_workspace(&mut self, bytes: usize) {
        let words = (bytes / size_of::<f32>()).min(program::MAX_WORDS);
        match &mut self.backend {
            Backend::Cpu(cpu) => {
                cpu.max_words = words;
                if cpu.buffers.iter().map(Vec::capacity).sum::<usize>() > cpu.max_words {
                    cpu.buffers.clear();
                }
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            Backend::Metal(gpu) => gpu.limit_workspace(words),
        }
        self.program = None;
    }

    /// Whether this checkpoint has an embedding for the atomic number.
    pub fn supports(&self, number: u8) -> bool {
        self.composition
            .species
            .get(number as usize)
            .is_some_and(|&id| id >= 0)
    }

    /// Evaluate the energy, forces and stress together.
    pub fn evaluate(&mut self, frame: Frame<'_>) -> Result<Point, String> {
        Ok(self
            .evaluate_batch(&[frame])?
            .pop()
            .expect("one input frame"))
    }

    /// Evaluate independent periodic cells in a single forward and reverse
    /// pass. Each result has its own force array and cell stress, in input
    /// order. Keep batches small enough to fit all intermediate activations.
    pub fn evaluate_batch(&mut self, frames: &[Frame<'_>]) -> Result<Vec<Point>, String> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        let input = Input::new(frames, &self.composition)?;
        let result = self
            .backend
            .run(&input, &mut self.program, true, self.reuse_sites)?;
        input.points(&self.composition, &result)
    }

    /// Evaluate independent structures together without running the reverse
    /// pass. Energies are returned in input order, in eV.
    pub fn energies(&mut self, frames: &[Frame<'_>]) -> Result<Vec<f64>, String> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        let input = Input::new(frames, &self.composition)?;
        let result = self
            .backend
            .run(&input, &mut self.program, false, self.reuse_sites)?;
        input.energies(&self.composition, &result)
    }
}
