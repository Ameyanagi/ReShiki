//! IBO-style localized orbitals of one geometry, and each occupied MO's
//! makeup from them.
use super::super::{OrbitalFrame, WalshDiagram, overlap};
use super::{IboCharacter, channels, occupied_rows};
use crate::{Error, Spin};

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
    let mut makeup = vec![];
    for (spin, spectrum, occupations) in channels(frame)? {
        let electrons = if spin.is_some() { 1. } else { 2. };
        for mo in occupied_rows(occupations, electrons, 0)? {
            let c = &spectrum.coefficients[mo * n..(mo + 1) * n];
            // S·C_mo once, then one dot product per localized orbital.
            let sc: Vec<f64> = (0..n)
                .map(|k| (0..n).map(|l| s[k * n + l] * f64::from(c[l])).sum())
                .collect();
            let weights = (orbitals.iter())
                .map(|o| match o.spin == spin {
                    true => {
                        let u: f64 = (o.coefficients.iter().zip(&sc))
                            .map(|(&a, b)| f64::from(a) * b)
                            .sum();
                        u * u
                    }
                    false => 0.,
                })
                .collect();
            makeup.push(MoMakeup { spin, mo, weights });
        }
    }
    Ok(Localized { orbitals, makeup })
}
