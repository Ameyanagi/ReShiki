//! Fixed-cell evaluators shared by single points and the MD integrator.
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
use super::mace;
use super::{Cancel, Engine, Failure, Job, Mat3, Point, canceled, polymer, volume};

#[derive(Debug, Clone)]
pub enum FixedModel {
    Polymer,
    MaceMetal(std::path::PathBuf),
}

pub(super) enum Evaluator {
    Polymer(Box<polymer::Polymer>),
    #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
    MaceMetal(Box<mace::Mace>),
}

impl FixedModel {
    pub fn backend(&self) -> &'static str {
        match self {
            Self::Polymer => "Polymer FF (experimental) · CPU",
            Self::MaceMetal(_) => "Metal FP32 · Hermite 1024",
        }
    }

    pub fn engine(&self) -> Engine {
        match self {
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
        self.open(job, cell, cancel)?
            .evaluate(&job.positions, cancel)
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
        let v = volume(cell);
        if !v.is_finite()
            || v < 1e-8
            || job.positions.len() != job.numbers.len()
            || job.positions.is_empty()
            || !job.positions.iter().flatten().all(|v| v.is_finite())
        {
            return Err(Failure::Other(
                "Expected finite atomic positions and a nondegenerate periodic cell.".into(),
            ));
        }
        match self {
            Self::Polymer => Ok(Evaluator::Polymer(Box::new(polymer::Polymer::new(
                &job.numbers,
                &job.positions,
                cell,
            )?))),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            Self::MaceMetal(dir) => Ok(Evaluator::MaceMetal(Box::new(mace::Mace::new(
                dir,
                &job.numbers,
                cell,
                cancel,
            )?))),
            #[cfg(not(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal")))]
            Self::MaceMetal(_) => Err(Failure::Other(
                "MACE Metal requires an Apple Silicon build with mlip or xtb enabled.".into(),
            )),
        }
    }
}

impl Evaluator {
    pub(super) fn evaluate(
        &mut self,
        positions: &[[f64; 3]],
        _cancel: &Cancel,
    ) -> Result<Point, Failure> {
        match self {
            Self::Polymer(model) => model.evaluate(positions),
            #[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
            Self::MaceMetal(model) => model.evaluate(positions, _cancel),
        }
    }
}
