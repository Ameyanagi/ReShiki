//! Sampled xTB valence spectra on an ordered intrinsic reaction coordinate.
use crate::{BasisSet, Beta, Error, Frame, IrcPath, OrbitalSet, Orbitals, Shell};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};

mod character;
pub use character::{
    AtomPopulation, OrbitalCharacter, OrbitalKind, OrbitalLabel, PairPopulation, TrackPoint,
};
mod ibo;
pub use ibo::{
    IboChange, IboCharacter, IboKind, IboPoint, IboStatus, IboTrack, LocalOrbital, Localized,
    MoMakeup, TrackMakeup, localize_geometry, localize_orbitals,
};
pub(crate) mod overlap;
pub mod symmetry;
mod tracking;
pub use tracking::{
    CARRIED, CONFIRMED, CharacterTrack, Crossing, CrossingKind, STEEP_EV, carries_over,
};

pub const MAX_SAMPLES: usize = 30;

/// Shared by the live path, its scheme step and document snapshots. A complete
/// calculation is published atomically; a canceled retry keeps the old diagram.
#[derive(Clone, Debug, Default)]
pub struct OrbitalCache(Arc<RwLock<CacheEntry>>);

#[derive(Debug, Default)]
struct CacheEntry {
    diagram: Option<Arc<WalshDiagram>>,
    warning: Option<String>,
}

impl Serialize for OrbitalCache {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.get().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OrbitalCache {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Consume the optional field completely even when a compact row or its
        // schema is corrupt. Other calculation fields must still be decoded.
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(
            match serde_json::from_value::<Option<WalshDiagram>>(value) {
                Ok(Some(mut diagram)) => {
                    diagram.restore_crossing_ids();
                    let cache = Self::default();
                    cache.publish(Arc::new(diagram));
                    cache
                }
                Ok(None) => Self::default(),
                Err(error) => {
                    Self::discarded(format!("Discarded invalid path orbital diagram: {error}"))
                }
            },
        )
    }
}

impl PartialEq for OrbitalCache {
    fn eq(&self, other: &Self) -> bool {
        self.shares(other)
            || match (self.get(), other.get()) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(&a, &b),
                _ => false,
            }
    }
}

impl OrbitalCache {
    /// Record a reader diagnostic without saving it as part of the diagram.
    pub fn discarded(warning: String) -> Self {
        Self(Arc::new(RwLock::new(CacheEntry {
            diagram: None,
            warning: Some(warning),
        })))
    }
    pub fn get(&self) -> Option<Arc<WalshDiagram>> {
        self.0.read().expect("orbital cache lock").diagram.clone()
    }
    pub fn warning(&self) -> Option<String> {
        self.0.read().expect("orbital cache lock").warning.clone()
    }
    pub fn shares(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn is_empty(&self) -> bool {
        self.get().is_none()
    }
    pub fn publish(&self, diagram: Arc<WalshDiagram>) {
        *self.0.write().expect("orbital cache lock") = CacheEntry {
            diagram: Some(diagram),
            warning: None,
        };
    }
    pub(crate) fn validate_for(&self, path: &IrcPath) {
        if let Some(d) = self.get()
            && let Err(error) = d.validate(path)
        {
            let mut entry = self.0.write().expect("orbital cache lock");
            if entry.diagram.as_ref().is_some_and(|v| Arc::ptr_eq(v, &d)) {
                entry.diagram = None;
                entry.warning = Some(format!("Discarded invalid path orbital diagram: {error}"));
            }
        }
    }

    pub(crate) fn light(&self) -> Self {
        let cache = Self::default();
        if let Some(diagram) = self.get() {
            cache.publish(Arc::new(diagram.light()));
        }
        cache
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WalshDiagram {
    pub frames: Vec<OrbitalFrame>,
    /// Mirror expectations on canonical tracks, present for forming-distance scans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<symmetry::ScanSymmetry>,
    #[serde(default)]
    pub tracks: Vec<CharacterTrack>,
    #[serde(default)]
    pub crossings: Vec<Crossing>,
    /// IBO-style localized xTB orbitals, ranked by the largest change in each orbital’s atomic population (e).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ibos: Vec<IboTrack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    /// Unavailability reason or an endpoint diagnostic accompanying valid tracks.
    pub ibo_warning: Option<String>,
    /// A completed calculation with zero occupied orbitals. Older canonical-only
    /// records lack this flag; populated older IBO caches imply completion.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ibo_empty: bool,
    /// The SCF's primitive-pair overlap screening, so the localization metric
    /// is the overlap the MOs are normalized in ([`localize_geometry`]).
    /// Paths leave it unset and screen at `overlap::UNSCREENED`.
    #[serde(skip)]
    primitive_cutoff: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrbitalFrame {
    pub path_index: usize,
    /// Abscissa in the units of the owning path (Å for a forming-distance scan).
    pub coordinate: f64,
    /// Per-frame basis, since g-xTB contractions may depend on the geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<BasisSet>,
    /// One spatial channel for restricted/shared orbitals, alpha then beta for UHF.
    pub channels: Vec<Spectrum>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spectrum {
    #[serde(with = "crate::compact::f32")]
    pub energies_hartree: Vec<f64>,
    #[serde(with = "crate::compact::f32")]
    pub occupations: Vec<f64>,
    /// Separate beta occupations when both spins use the same spatial orbitals.
    #[serde(
        default,
        with = "crate::compact::f32",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub shared_beta: Vec<f64>,
    /// Energy-ordered MO rows in canonical AO order. Near-degenerate rows
    /// share an aligned subspace basis while the energies keep their xTB order.
    #[serde(
        default,
        with = "crate::compact::single",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub coefficients: Vec<f32>,
}

impl OrbitalFrame {
    pub fn from_worker(
        path_index: usize,
        coordinate: f64,
        frame: &Frame,
        orbitals: Orbitals,
    ) -> Result<Self, Error> {
        orbitals.validate(frame)?;
        let basis = orbitals
            .basis
            .ok_or_else(|| Error::Invalid("Missing path orbital basis".into()))?;
        let n: usize = basis.shells.iter().map(Shell::n_functions).sum();
        let spectrum = |set: OrbitalSet| {
            if set.rows.len() != n || set.energies_hartree.len() != n || set.occupations.len() != n
            {
                return Err(Error::Invalid("Incomplete path orbital spectrum".into()));
            }
            Ok(Spectrum {
                energies_hartree: set.energies_hartree,
                occupations: set.occupations,
                shared_beta: Vec::new(),
                coefficients: set.coefficients.into_iter().map(|c| c as f32).collect(),
            })
        };
        let mut alpha = spectrum(orbitals.alpha)?;
        let channels = match orbitals.beta {
            Beta::Restricted => vec![alpha],
            Beta::SameOrbitals { occupations } => {
                if occupations.len() != n {
                    return Err(Error::Invalid("Missing shared-spin occupations".into()));
                }
                alpha.shared_beta = occupations;
                vec![alpha]
            }
            Beta::Unrestricted(set) => vec![alpha, spectrum(set)?],
        };
        Ok(Self {
            path_index,
            coordinate,
            basis: Some(basis),
            channels,
        })
    }
}

impl WalshDiagram {
    pub fn has_coefficients(&self) -> bool {
        self.frames.first().is_some_and(|f| f.basis.is_some())
    }

    pub fn light(&self) -> Self {
        Self {
            symmetry: self.symmetry.clone(),
            ibos: self.ibos.iter().map(IboTrack::light).collect(),
            ibo_warning: self.ibo_warning.clone(),
            ibo_empty: self.ibo_empty,
            primitive_cutoff: self.primitive_cutoff,
            tracks: self.tracks.clone(),
            crossings: self.crossings.clone(),
            frames: self
                .frames
                .iter()
                .map(|f| OrbitalFrame {
                    path_index: f.path_index,
                    coordinate: f.coordinate,
                    basis: None,
                    channels: f
                        .channels
                        .iter()
                        .map(|s| Spectrum {
                            energies_hartree: s.energies_hartree.clone(),
                            occupations: s.occupations.clone(),
                            shared_beta: s.shared_beta.clone(),
                            coefficients: Vec::new(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    pub(crate) fn validate(&self, path: &IrcPath) -> Result<(), Error> {
        let invalid = || Error::Invalid("Invalid path orbital spectrum".into());
        let first = self.frames.first().ok_or_else(invalid)?;
        if first.path_index != 0
            || self
                .frames
                .last()
                .is_none_or(|f| Some(f.path_index) != path.steps().checked_sub(1))
            || !self.frames.iter().any(|f| {
                f.path_index == path.ts_index
                    && (!path.forming_distances_angstrom.is_empty() || f.coordinate == 0.)
            })
            || self.symmetry.is_some() == path.forming_distances_angstrom.is_empty()
            || (!path.orbital_geometries.is_empty()
                && !self
                    .frames
                    .iter()
                    .map(|f| f.path_index)
                    .eq(path.orbital_geometries.iter().map(|g| g.path_index)))
            || (path.forming_distances_angstrom.is_empty()
                && self
                    .frames
                    .windows(2)
                    .any(|w| w[0].coordinate > w[1].coordinate))
            || self
                .symmetry
                .as_ref()
                .is_some_and(|s| !s.valid_for(self, path))
            || self
                .frames
                .windows(2)
                .any(|w| w[0].path_index >= w[1].path_index)
        {
            return Err(invalid());
        }
        for sample in &self.frames {
            if sample.path_index >= path.steps()
                || (!path.forming_distances_angstrom.is_empty()
                    && sample.coordinate != path.forming_distances_angstrom[sample.path_index])
                || !sample.coordinate.is_finite()
                || sample.channels.len() != first.channels.len()
                || !(1..=2).contains(&sample.channels.len())
                || sample.basis.is_some() != first.basis.is_some()
            {
                return Err(invalid());
            }
            let mut nao = 0;
            if let Some(b) = &sample.basis {
                for shell in &b.shells {
                    shell.validate(path.trajectory.numbers.len())?;
                    nao += shell.n_functions();
                }
            }
            for (s, reference) in sample.channels.iter().zip(&first.channels) {
                let n = s.energies_hartree.len();
                let max_occupation = if sample.channels.len() == 2 || !s.shared_beta.is_empty() {
                    1.
                } else {
                    2.
                };
                if n == 0
                    || n > crate::MAX_BASIS_FUNCTIONS
                    || n != reference.energies_hartree.len()
                    || n != s.occupations.len()
                    || (!s.shared_beta.is_empty() && n != s.shared_beta.len())
                    || (sample.basis.is_some() && n != nao)
                    || s.coefficients.len() != n * nao
                    || s.coefficients.iter().any(|c| !c.is_finite())
                    || s.energies_hartree.windows(2).any(|w| w[0] > w[1])
                    || s.energies_hartree.iter().any(|e| !e.is_finite())
                    || s.occupations
                        .iter()
                        .chain(&s.shared_beta)
                        .any(|o| !(-1e-6..=max_occupation + 1e-6).contains(o))
                {
                    return Err(invalid());
                }
            }
        }
        for track in &self.tracks {
            if !track.steps.is_empty()
                && (track.steps.len() != track.levels.len()
                    || track.steps.iter().any(|s| !(0.0..=1.01).contains(s)))
            {
                return Err(invalid());
            }
            let count = path.trajectory.numbers.len();
            for label in track
                .start_character
                .iter()
                .chain(track.character.iter().map(|c| &c.label))
                .chain(&track.end_character)
            {
                if label.atoms.is_empty()
                    || label.atoms.len() > 3
                    || label
                        .atoms
                        .iter()
                        .any(|a| a.atom >= count || !a.population.is_finite())
                    || label.pair.is_some_and(|p| {
                        p.atoms[0] >= p.atoms[1] || p.atoms[1] >= count || !p.population.is_finite()
                    })
                {
                    return Err(invalid());
                }
            }
            if let Some(c) = &track.character
                && (!(0.0..=1.0).contains(&c.reacting_weight)
                    || !c.energy_span_hartree.is_finite()
                    || c.energy_span_hartree < 0.
                    || !c.score_hartree.is_finite()
                    || c.score_hartree < 0.)
            {
                return Err(invalid());
            }
            if track.levels.len() != self.frames.len()
                || (0..self.frames.len()).any(|i| self.spectrum(track, i).is_none())
            {
                return Err(invalid());
            }
        }
        ibo::validate(self, path.trajectory.numbers.len())?;
        for event in &self.crossings {
            let Some(channel) = first.channels.get(event.channel) else {
                return Err(invalid());
            };
            if self
                .frames
                .get(event.sample)
                .is_none_or(|f| f.path_index != event.frame_index)
                || event.tracks[0] >= event.tracks[1]
                || event.tracks.iter().any(|&id| {
                    self.tracks
                        .get(id)
                        .is_none_or(|t| t.channel != event.channel)
                })
                || !event.gap_hartree.is_finite()
                || event.gap_hartree < 0.
                || event.lower_level as usize >= channel.energies_hartree.len().saturating_sub(1)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn restore_crossing_ids(&mut self) {
        for e in &mut self.crossings {
            if e.sample == usize::MAX
                && e.tracks == [usize::MAX; 2]
                && let Some(k) = self
                    .frames
                    .iter()
                    .position(|f| f.path_index == e.frame_index)
                && let Some(upper) = e.lower_level.checked_add(1)
            {
                let ids = [e.lower_level, upper].map(|rank| {
                    self.tracks
                        .iter()
                        .position(|t| t.channel == e.channel && t.levels.get(k) == Some(&rank))
                });
                if let [Some(a), Some(b)] = ids {
                    e.sample = k;
                    e.tracks = [a.min(b), a.max(b)];
                }
            }
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.symmetry
            .as_ref()
            .map_or(0, symmetry::ScanSymmetry::heap_bytes)
            + self.ibos.iter().map(IboTrack::heap_bytes).sum::<usize>()
            + self.ibo_warning.as_ref().map_or(0, String::len)
            + size_of_val(self.crossings.as_slice())
            + self
                .tracks
                .iter()
                .map(|t| {
                    size_of_val(t)
                        + size_of_val(t.levels.as_slice())
                        + size_of_val(t.steps.as_slice())
                        + t.start_character
                            .iter()
                            .chain(t.character.iter().map(|c| &c.label))
                            .chain(&t.end_character)
                            .map(|label| label.name.len() + size_of_val(label.atoms.as_slice()))
                            .sum::<usize>()
                })
                .sum::<usize>()
            + self
                .frames
                .iter()
                .map(|f| {
                    size_of::<OrbitalFrame>()
                        + f.basis.as_ref().map_or(0, |b| {
                            b.shells
                                .iter()
                                .map(|s| {
                                    size_of::<Shell>()
                                        + 8 * (s.coefficients.len() + s.exponents_per_bohr2.len())
                                })
                                .sum()
                        })
                        + f.channels
                            .iter()
                            .map(|s| {
                                size_of::<Spectrum>()
                                    + 8 * (s.energies_hartree.len()
                                        + s.occupations.len()
                                        + s.shared_beta.len())
                                    + 4 * s.coefficients.len()
                            })
                            .sum::<usize>()
                })
                .sum::<usize>()
    }
}

/// Sampled geometries kept in light saves for subsequent single points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SampleGeometry {
    pub path_index: usize,
    #[serde(with = "crate::compact::f32")]
    pub positions_angstrom: Vec<f64>,
}

impl IrcPath {
    /// Keep both ends and the saddle. Choose evenly spaced targets on each
    /// branch with a mild power-law bias toward the saddle. Reserve one unique
    /// trace frame per remaining target even across repeated arc lengths.
    pub fn orbital_sample_indices(&self) -> Vec<usize> {
        if !self.orbital_geometries.is_empty() {
            return self
                .orbital_geometries
                .iter()
                .map(|s| s.path_index)
                .collect();
        }
        if let Some(diagram) = self.orbitals.get() {
            return diagram
                .frames
                .iter()
                .map(|frame| frame.path_index)
                .collect();
        }
        let arc = &self.arc_lengths_sqrt_amu_bohr;
        if arc.len() <= MAX_SAMPLES {
            return (0..arc.len()).collect();
        }
        let ts = self.ts_index;
        let last = arc.len() - 1;
        let intervals = MAX_SAMPLES - 1;
        let total = arc[last] - arc[0];
        let fraction = if total > 0. {
            -arc[0] / total
        } else {
            ts as f64 / last as f64
        };
        let left = ((intervals as f64 * fraction).round() as usize).clamp(
            intervals.saturating_sub(last - ts).max(usize::from(ts > 0)),
            ts.min(intervals - usize::from(ts < last)),
        );
        let branch = |end: usize, count: usize| {
            let mut chosen = Vec::with_capacity(count);
            let length = end.abs_diff(ts);
            let index = |d| if end < ts { ts - d } else { ts + d };
            let mut prev = 0;
            for k in 1..=count {
                let target = arc[end] * (k as f64 / count as f64).powf(1.35);
                let offset = if k == count {
                    length
                } else {
                    (prev + 1..=length - (count - k))
                        .min_by(|&a, &b| {
                            (arc[index(a)] - target)
                                .abs()
                                .total_cmp(&(arc[index(b)] - target).abs())
                        })
                        .unwrap()
                };
                chosen.push(index(offset));
                prev = offset;
            }
            chosen
        };
        let mut sample = branch(0, left);
        sample.reverse();
        sample.push(ts);
        sample.extend(branch(last, intervals - left));
        sample
    }

    /// Geometry for a sampled single point, including after a light save.
    pub fn orbital_frame(&self, index: usize) -> Option<Frame> {
        self.frame(index).or_else(|| {
            let i = self
                .orbital_geometries
                .binary_search_by_key(&index, |s| s.path_index)
                .ok()?;
            let t = &self.trajectory;
            Some(Frame {
                numbers: t.numbers.clone(),
                isotopes: t.isotopes.clone(),
                masses_amu: t.masses_amu.clone(),
                positions_angstrom: self.orbital_geometries[i]
                    .positions_angstrom
                    .as_chunks::<3>()
                    .0
                    .to_vec(),
                charge: t.charge,
                multiplicity: t.multiplicity,
                drawing_atoms: Vec::new(),
            })
        })
    }
}
