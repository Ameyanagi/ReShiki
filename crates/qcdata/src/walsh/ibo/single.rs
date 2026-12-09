//! IBO-style localized orbitals of one geometry, and the makeup of each
//! occupied MO, or path frame's occupied track, from the localized orbitals.
use super::super::{OrbitalFrame, WalshDiagram, overlap};
use super::{IboCharacter, channels, occupied_rows};
use crate::{Beta, Error, Frame, OrbitalSet, Orbitals, Spin};

/// One localized orbital: its spin (none for a restricted pair), electrons,
/// character, per-atom electron populations and AO coefficients in the
/// canonical AO order of the basis.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalOrbital {
    pub spin: Option<Spin>,
    pub occupation: f64,
    pub character: IboCharacter,
    pub populations: Vec<f32>,
    pub coefficients: Vec<f32>,
}

/// An occupied canonical MO as a mix of the localized orbitals:
/// `weights[j] = (C_jᵀ S C_mo)²` for each orbital `j` of [`Localized::orbitals`],
/// zero for the other spin. Over one spin's orbitals they sum to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct MoMakeup {
    pub spin: Option<Spin>,
    /// The MO's zero-based index in its spin's spectrum.
    pub mo: usize,
    pub weights: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Localized {
    pub orbitals: Vec<LocalOrbital>,
    pub makeup: Vec<MoMakeup>,
}

/// [`localize_geometry`] of a stored or recomputed result at its own geometry.
/// `orbitals` may keep only some rows but needs every occupied one; the rest
/// are left at zero, since only occupied rows are localized or weighed.
pub fn localize_orbitals(
    frame: &Frame,
    orbitals: &Orbitals,
    symbols: &[&str],
    primitive_cutoff: f64,
) -> Result<Localized, Error> {
    let n = (orbitals.basis.as_ref())
        .ok_or_else(super::invalid)?
        .shells
        .iter()
        .map(crate::Shell::n_functions)
        .sum::<usize>();
    let full = |set: &OrbitalSet| {
        let mut coefficients = vec![0.; n * n];
        for (k, &row) in set.rows.iter().enumerate() {
            let row = row as usize;
            (coefficients.get_mut(row * n..(row + 1) * n))
                .zip(set.coefficients.get(k * n..(k + 1) * n))
                .ok_or_else(super::invalid)
                .map(|(to, from)| to.copy_from_slice(from))?;
        }
        let missing = (set.occupations.iter().enumerate())
            .any(|(i, &q)| q > 1e-4 && set.rows.binary_search(&(i as u32)).is_err());
        if missing {
            return Err(Error::Invalid(
                "Localizing needs every occupied orbital".into(),
            ));
        }
        Ok(OrbitalSet {
            rows: (0..n as u32).collect(),
            coefficients,
            ..set.clone()
        })
    };
    let mut whole = orbitals.clone();
    whole.alpha = full(&orbitals.alpha)?;
    if let Beta::Unrestricted(beta) = &orbitals.beta {
        whole.beta = Beta::Unrestricted(full(beta)?);
    }
    let xyz = &frame.positions_angstrom;
    localize_geometry(
        OrbitalFrame::from_worker(0, 0., frame, whole)?,
        xyz,
        symbols,
        primitive_cutoff,
    )
}

/// Localize the occupied space of `frame` at `xyz` (Å), as the path IBOs do at
/// each frame, ordered by spin, then character kind, then atoms.
/// `primitive_cutoff` is the SCF's overlap screening (the worker's
/// `ScfSettings::primitive_cutoff`): with any other overlap the MOs are not
/// normalized and their weights do not sum to 1.
pub fn localize_geometry(
    frame: OrbitalFrame,
    xyz: &[[f64; 3]],
    symbols: &[&str],
    primitive_cutoff: f64,
) -> Result<Localized, Error> {
    let mut diagram = WalshDiagram::new(vec![frame]);
    diagram.primitive_cutoff = Some(primitive_cutoff);
    diagram.localize(|_| Some(xyz.to_vec()), symbols, || false)?;
    let rank = |spin: Option<Spin>| spin == Some(Spin::Beta);
    let mut orbitals: Vec<_> = (diagram.ibos.into_iter())
        .filter_map(|t| {
            let character = t.changes.into_iter().next()?.character;
            Some(LocalOrbital {
                spin: t.spin,
                occupation: if t.spin.is_some() { 1. } else { 2. },
                character,
                populations: t.charges,
                coefficients: t.coefficients,
            })
        })
        .collect();
    orbitals.sort_by(|a, b| {
        (rank(a.spin), a.character.kind as u8, &a.character.atoms).cmp(&(
            rank(b.spin),
            b.character.kind as u8,
            &b.character.atoms,
        ))
    });
    let frame = &diagram.frames[0];
    let basis = frame.basis.as_ref().ok_or_else(super::invalid)?;
    let s = overlap::screened(basis, xyz, basis, xyz, primitive_cutoff, &|| false)?;
    let n = basis.shells.iter().map(|s| s.n_functions()).sum::<usize>();
    let ibos: Vec<_> = (orbitals.iter())
        .map(|o| (o.spin, o.coefficients.as_slice()))
        .collect();
    let mut makeup = vec![];
    for (spin, spectrum, occupations) in channels(frame)? {
        let electrons = if spin.is_some() { 1. } else { 2. };
        for mo in occupied_rows(occupations, electrons, 0)? {
            let c = &spectrum.coefficients[mo * n..(mo + 1) * n];
            let weights = weights(&s, c, &ibos, spin);
            makeup.push(MoMakeup { spin, mo, weights });
        }
    }
    Ok(Localized { orbitals, makeup })
}

/// `(C_jᵀ S c)²` for each localized orbital `j` of `spin`, zero for the other
/// spin: S·c once, then one dot product per localized orbital.
fn weights(s: &[f64], c: &[f32], ibos: &[(Option<Spin>, &[f32])], spin: Option<Spin>) -> Vec<f64> {
    let n = c.len();
    let sc: Vec<f64> = (0..n)
        .map(|k| (0..n).map(|l| s[k * n + l] * f64::from(c[l])).sum())
        .collect();
    (ibos.iter())
        .map(|&(other, coefficients)| match other == spin {
            true => {
                let u: f64 = (coefficients.iter().zip(&sc))
                    .map(|(&a, b)| f64::from(a) * b)
                    .sum();
                u * u
            }
            false => 0.,
        })
        .collect()
}

/// An occupied canonical track at one path frame as a mix of the IBO tracks
/// there: `weights[rank]` over [`WalshDiagram::ibos`], as in [`MoMakeup`].
/// Shared open-shell orbitals have one row per occupied spin.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackMakeup {
    /// Index in [`WalshDiagram::tracks`].
    pub track: usize,
    pub spin: Option<Spin>,
    pub weights: Vec<f64>,
}

impl WalshDiagram {
    /// The makeup of each occupied canonical track at `sample` (geometry `xyz`,
    /// Å) from the IBO tracks, in the metric the localization used. `None`
    /// unless the path is both localized and followed, and without orbital or
    /// IBO coefficients, as in light saves. Rows are not normalized: the IBOs
    /// span the worker's occupied space, and canonical tracking may mix
    /// occupied and virtual parts within one level.
    pub fn ibo_makeup(
        &self,
        sample: usize,
        xyz: &[[f64; 3]],
    ) -> Result<Option<Vec<TrackMakeup>>, Error> {
        if self.ibos.is_empty() || self.tracks.is_empty() {
            return Ok(None);
        }
        let frame = self.frames.get(sample).ok_or_else(super::invalid)?;
        let Some(basis) = &frame.basis else {
            return Ok(None);
        };
        let Some(ibos) = (0..self.ibos.len())
            .map(|rank| {
                let point = self.ibo_point(rank, sample)?;
                Some((self.ibos[rank].spin, point.coefficients?))
            })
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let cutoff = self.primitive_cutoff.unwrap_or(overlap::UNSCREENED);
        let s = overlap::screened(basis, xyz, basis, xyz, cutoff, &|| false)?;
        let mut occupied = vec![];
        for (spin, spectrum, occupations) in channels(frame)? {
            let electrons = if spin.is_some() { 1. } else { 2. };
            occupied.push((
                spin,
                spectrum,
                occupied_rows(occupations, electrons, frame.path_index)?,
            ));
        }
        let mut rows = vec![];
        for (track, t) in self.tracks.iter().enumerate() {
            let Some((spectrum, level)) = self.spectrum(t, sample) else {
                continue;
            };
            let c = self.coefficients(t, sample).ok_or_else(super::invalid)?;
            for (spin, _, _) in (occupied.iter()).filter(|(_, channel, rows)| {
                std::ptr::eq(*channel, spectrum) && rows.contains(&level)
            }) {
                let weights = weights(&s, c, &ibos, *spin);
                rows.push(TrackMakeup {
                    track,
                    spin: *spin,
                    weights,
                });
            }
        }
        Ok(Some(rows))
    }
}
