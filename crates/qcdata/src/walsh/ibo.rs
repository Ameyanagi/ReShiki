//! IBO-style localized orbitals from Löwdin populations of the xTB valence basis.
use super::{OrbitalFrame, Spectrum, WalshDiagram};
use crate::{Error, Spin};
use serde::{Deserialize, Serialize};

mod character;
pub(super) mod dense;
mod localize;
mod pairs;
mod path;
mod single;
pub use single::{
    LocalOrbital, Localized, MoMakeup, TrackMakeup, localize_geometry, localize_orbitals,
};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IboKind {
    LonePair,
    Sigma,
    Pi,
    Delocalized,
    DelocalizedPi,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IboCharacter {
    pub kind: IboKind,
    /// Zero-based centers in atom order. Delocalized labels show up to three.
    pub atoms: Vec<usize>,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IboChange {
    /// Actual IRC frame at which this character first appears in a run.
    pub frame: usize,
    pub character: IboCharacter,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IboTrack {
    /// Restricted electron pairs have no spin tag. Open shells are localized
    /// separately even when the worker supplies shared spatial orbitals.
    pub spin: Option<Spin>,
    /// Includes the initial character, followed by every change of label.
    pub changes: Vec<IboChange>,
    /// Largest change in this orbital’s atomic population (e), measured as the
    /// half-L1 distance between any two sampled distributions.
    pub transferred_charge: f32,
    /// IRC frame indices of the two distributions attaining that distance.
    pub transfer_frames: [usize; 2],
    /// Sample-major electron populations in trajectory atom order.
    #[serde(with = "crate::compact::single")]
    pub charges: Vec<f32>,
    /// Phase-aligned sample-major AO rows. Omitted in light saves.
    #[serde(
        default,
        with = "crate::compact::single",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub coefficients: Vec<f32>,
}

/// One tracked orbital at a sampled geometry. Charges and character are also
/// available after reopening a light save.
pub struct IboPoint<'a> {
    pub path_index: usize,
    pub coordinate: f64,
    pub character: &'a IboCharacter,
    pub charges: &'a [f32],
    pub coefficients: Option<&'a [f32]>,
    pub basis: Option<&'a crate::BasisSet>,
}

/// Availability of IBO-style xTB populations in this cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IboStatus {
    NotRun,
    Unavailable,
    Complete,
}

impl WalshDiagram {
    pub fn ibo_status(&self) -> IboStatus {
        if self.ibo_empty || !self.ibos.is_empty() {
            IboStatus::Complete
        } else if self.ibo_warning.is_some() {
            IboStatus::Unavailable
        } else {
            IboStatus::NotRun
        }
    }

    /// Candidate electron-flow arrow for this ranked track, including in a light save.
    pub fn curly_arrow(&self, rank: usize) -> Option<(&IboCharacter, &IboCharacter)> {
        let track = self.ibos.get(rank)?;
        track.curly_arrow(track.charges.len().checked_div(self.frames.len())?)
    }

    pub fn ibo_point(&self, rank: usize, sample: usize) -> Option<IboPoint<'_>> {
        let track = self.ibos.get(rank)?;
        let frame = self.frames.get(sample)?;
        let atoms = track.charges.len().checked_div(self.frames.len())?;
        let nao = frame.channels.first()?.energies_hartree.len();
        let run = track
            .changes
            .partition_point(|c| c.frame <= frame.path_index)
            .checked_sub(1)?;
        Some(IboPoint {
            path_index: frame.path_index,
            coordinate: frame.coordinate,
            character: &track.changes[run].character,
            charges: track.charges.get(sample * atoms..(sample + 1) * atoms)?,
            coefficients: track.coefficients.get(sample * nao..(sample + 1) * nao),
            basis: frame.basis.as_ref(),
        })
    }
}

impl IboTrack {
    pub fn electrons(&self) -> f32 {
        if self.spin.is_some() { 1. } else { 2. }
    }

    /// Candidate electron-flow arrow. Require different endpoint character
    /// and ≥25% of the orbital's charge redistributed *between the ends*.
    /// An excursion that returns to the starting distribution still ranks
    /// by its path-wide transfer, but does not imply a net arrow.
    fn curly_arrow(&self, atoms: usize) -> Option<(&IboCharacter, &IboCharacter)> {
        let from = &self.changes.first()?.character;
        let to = &self.changes.last()?.character;
        let first = self.charges.get(..atoms)?;
        let last = self.charges.get(self.charges.len().checked_sub(atoms)?..)?;
        (from != to && transfer(first, last) >= 0.25 * self.electrons()).then_some((from, to))
    }

    fn record(
        &mut self,
        label: IboCharacter,
        charges: &[f32],
        frame: usize,
        frames: &[OrbitalFrame],
    ) {
        if self
            .changes
            .last()
            .is_none_or(|last| last.character != label)
        {
            self.changes.push(IboChange {
                frame,
                character: label,
            });
        }
        for (k, past) in self.charges.chunks_exact(charges.len()).enumerate() {
            let value = transfer(past, charges);
            if value > self.transferred_charge {
                self.transferred_charge = value;
                self.transfer_frames = [frames[k].path_index, frame];
            }
        }
        self.charges.extend_from_slice(charges);
    }

    pub(super) fn light(&self) -> Self {
        Self {
            spin: self.spin,
            changes: self.changes.clone(),
            transferred_charge: self.transferred_charge,
            transfer_frames: self.transfer_frames,
            charges: self.charges.clone(),
            coefficients: Vec::new(),
        }
    }
    pub(super) fn heap_bytes(&self) -> usize {
        size_of_val(self)
            + size_of_val(self.charges.as_slice())
            + size_of_val(self.coefficients.as_slice())
            + size_of_val(self.changes.as_slice())
            + self
                .changes
                .iter()
                .map(|c| size_of_val(c.character.atoms.as_slice()) + c.character.name.len())
                .sum::<usize>()
    }
}

fn transfer(a: &[f32], b: &[f32]) -> f32 {
    0.5 * a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum::<f32>()
}

fn invalid() -> Error {
    Error::Invalid("Incomplete data for IBO-style xTB localized orbitals".into())
}

type Channel<'a> = (Option<Spin>, &'a Spectrum, &'a [f64]);
fn channels(frame: &OrbitalFrame) -> Result<Vec<Channel<'_>>, Error> {
    Ok(match frame.channels.as_slice() {
        [a] if a.shared_beta.is_empty() => vec![(None, a, &a.occupations)],
        [a] => vec![
            (Some(Spin::Alpha), a, &a.occupations),
            (Some(Spin::Beta), a, &a.shared_beta),
        ],
        [a, b] if a.shared_beta.is_empty() && b.shared_beta.is_empty() => vec![
            (Some(Spin::Alpha), a, &a.occupations),
            (Some(Spin::Beta), b, &b.occupations),
        ],
        _ => return Err(invalid()),
    })
}

fn occupied_rows(occupations: &[f64], electrons: f64, frame: usize) -> Result<Vec<usize>, Error> {
    let mut rows = vec![];
    for (i, &q) in occupations.iter().enumerate() {
        // The localization is a rotation of equally occupied orbitals.
        // Ignore only thermal/SCF tails at the integer occupation limits.
        if (q - electrons).abs() <= 1e-4 {
            rows.push(i);
        } else if q.abs() > 1e-4 || !q.is_finite() {
            return Err(Error::Unsupported(format!(
                "IBOs unavailable: fractional occupations at frame {frame}"
            )));
        }
    }
    Ok(rows)
}

pub(super) fn validate(d: &WalshDiagram, atoms: usize) -> Result<(), Error> {
    if d.ibos.is_empty() && !d.ibo_empty {
        return Ok(());
    }
    if atoms == 0 || (d.ibo_empty && !d.ibos.is_empty()) {
        return Err(invalid());
    }
    let first = &d.frames[0];
    let n = first.channels[0].energies_hartree.len();
    let has_frame = |index| {
        d.frames
            .binary_search_by_key(&index, |f| f.path_index)
            .is_ok()
    };
    for f in &d.frames {
        let ch = channels(f)?;
        let mut expected = 0;
        for (spin, _, occ) in ch {
            let count =
                occupied_rows(occ, if spin.is_some() { 1. } else { 2. }, f.path_index)?.len();
            if d.ibos.iter().filter(|t| t.spin == spin).count() != count {
                return Err(invalid());
            }
            expected += count;
        }
        if expected != d.ibos.len() {
            return Err(invalid());
        }
    }
    for t in &d.ibos {
        let q = t.electrons();
        if t.charges.len() != d.frames.len() * atoms
            || t.charges.iter().any(|v| !v.is_finite() || *v < 0.)
            || t.charges
                .chunks_exact(atoms)
                .any(|c| (c.iter().sum::<f32>() - q).abs() > 1e-4)
            || t.coefficients.len()
                != if first.basis.is_some() {
                    d.frames.len() * n
                } else {
                    0
                }
            || t.coefficients.iter().any(|x| !x.is_finite())
            || !(0. ..=q + 1e-4).contains(&t.transferred_charge)
            || t.transfer_frames[0] > t.transfer_frames[1]
            || !t.transfer_frames.into_iter().all(has_frame)
            || t.changes
                .first()
                .is_none_or(|c| c.frame != first.path_index)
            || t.changes.windows(2).any(|w| w[0].frame >= w[1].frame)
            || t.changes.iter().any(|c| {
                let a = &c.character.atoms;
                let valid_count = match c.character.kind {
                    IboKind::LonePair => a.len() == 1,
                    IboKind::Sigma | IboKind::Pi => a.len() == 2,
                    _ => (2..=3).contains(&a.len()),
                };
                !has_frame(c.frame)
                    || !valid_count
                    || a.iter().any(|&i| i >= atoms)
                    || a.windows(2).any(|w| w[0] >= w[1])
            })
        {
            return Err(invalid());
        }
    }
    if d.ibos
        .windows(2)
        .any(|w| w[0].transferred_charge < w[1].transferred_charge)
    {
        return Err(invalid());
    }
    Ok(())
}
