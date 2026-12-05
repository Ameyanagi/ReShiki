//! `calc --task orbitals --cube DIR`: chosen orbitals as Gaussian cube files. ψ comes
//! from the app's orbital field, over the box its orbital surfaces use.
use crate::models3d::surface::{orbital, volume::MAX_VALUES};
use crate::orbital_levels::columns;
use crate::qcdata::{ANGSTROM_PER_BOHR, Orbitals};
use crate::qcread::cube;

/// Grid spacing in bohr without `--spacing`.
pub(super) const SPACING: f64 = 0.25;
/// The box keeps |ψ| down to this (bohr^-3/2), a fifth of the app's default isovalue.
const CUTOFF: f32 = 0.01;

/// One orbital's cube file.
pub(super) struct Cube {
    /// `homo.cube`, or `alpha-homo.cube` and `beta-homo.cube` for an open shell.
    pub(super) file: String,
    /// "HOMO", "LUMO+1", or "MO 7" without occupations, as the app names it.
    pub(super) orbital: String,
    pub(super) spin: Option<&'static str>,
    /// 1-based MO number.
    pub(super) number: usize,
    pub(super) energy_ev: f64,
    pub(super) spacing_bohr: f64,
    pub(super) points: [usize; 3],
    pub(super) text: String,
}

/// One cube per named orbital and spin, sampled `spacing` bohr apart (default
/// [`SPACING`], coarsened until the box fits the app's cube reader).
pub(super) fn cubes(
    atoms: (&[u8], &[[f64; 3]]),
    orbitals: &Orbitals,
    names: &[String],
    spacing: Option<f64>,
    method: &str,
) -> Result<Vec<Cube>, String> {
    let points: Vec<[f32; 3]> = atoms.1.iter().map(|p| p.map(|x| x as f32)).collect();
    let mut cubes: Vec<Cube> = Vec::new();
    for name in names {
        for column in columns(orbitals) {
            let levels = column.energies_ev.len();
            let index = column
                .find(name)
                .ok_or_else(|| format!("--orbitals: {name} is not one of the {levels} orbitals"))?;
            let spin = match column.label.as_str() {
                "α" => Some("alpha"),
                "β" => Some("beta"),
                _ => None,
            };
            let orbital = column.level(index);
            let stem = orbital.to_lowercase().replace(['−', ' '], "-");
            let file = match spin {
                Some(spin) => format!("{spin}-{stem}.cube"),
                None => format!("{stem}.cube"),
            };
            // "HOMO" and its MO number name one file.
            if cubes.iter().any(|cube| cube.file == file) {
                continue;
            }
            let (basis, row) = orbitals
                .row(column.spin, index)
                .ok_or("the xTB worker returned no orbital coefficients")?;
            let field = orbital::OrbitalField::new(basis, row, atoms.1)?;
            let mut step = spacing.unwrap_or(SPACING);
            let (lattice, values) = loop {
                let angstrom = (step * ANGSTROM_PER_BOHR) as f32;
                if let Some(volume) = orbital::volume(&field, &points, CUTOFF, angstrom, MAX_VALUES)
                {
                    break volume;
                }
                if spacing.is_some() || step > 2. {
                    return Err(format!(
                        "the {orbital} cube needs more than {MAX_VALUES} points at {step} bohr; raise --spacing"
                    ));
                }
                step *= 1.25;
            };
            let energy_ev = column.energies_ev.get(index).copied().unwrap_or_default();
            let what = spin.map_or("orbital".into(), |spin| format!("{spin} orbital"));
            let text = cube::write_orbital(
                [
                    &format!("ReShiki {method} {what} {orbital} (MO {})", index + 1),
                    &format!("psi in bohr^-3/2, E = {energy_ev:.4} eV"),
                ],
                atoms,
                &lattice,
                (index + 1) as u32,
                &values,
            );
            cubes.push(Cube {
                file,
                orbital,
                spin,
                number: index + 1,
                energy_ev,
                spacing_bohr: step,
                points: lattice.size,
                text,
            });
        }
    }
    Ok(cubes)
}

#[cfg(test)]
mod tests;
