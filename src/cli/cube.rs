//! `calc --task orbitals --cube DIR`: chosen orbitals as Gaussian cube files. ψ comes
//! from the app's orbital field, over the box its orbital surfaces use.
use crate::models3d::surface::{mesh::MAX_FIXED_SAMPLES, orbital, volume::MAX_VALUES};
use crate::orbital_levels::columns;
use crate::qcdata::{ANGSTROM_PER_BOHR, Orbitals};
use crate::qcread::cube;
use std::{
    io::{self, Write},
    path::Path,
};

/// Grid spacing in bohr without `--spacing`.
pub(super) const SPACING: f64 = 0.25;
/// The box keeps |ψ| down to this (bohr^-3/2), a fifth of the app's default isovalue.
const CUTOFF: f32 = 0.01;
/// Points per axis some cube readers accept at most.
const MAX_AXIS: usize = 1024;
/// The smallest margin the box keeps around the atoms, in Å.
const MARGIN: f64 = 3.;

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
}

/// Before the calculation: refuse files that already exist under the names known
/// now (a file for an MO number is named only after it), and return about how
/// many bytes the cubes take. The box can grow past [`MARGIN`] for diffuse orbitals.
pub(super) fn preflight(
    dir: &Path,
    names: &[String],
    spacing: Option<f64>,
    positions: &[[f64; 3]],
    open_shell: bool,
) -> Result<usize, String> {
    for name in names.iter().filter(|name| name.parse::<u32>().is_err()) {
        let stem = name.to_ascii_lowercase();
        let files = if open_shell {
            vec![format!("alpha-{stem}.cube"), format!("beta-{stem}.cube")]
        } else {
            vec![format!("{stem}.cube")]
        };
        for file in files {
            let path = dir.join(file);
            if std::fs::symlink_metadata(&path).is_ok() {
                return Err(format!("{} already exists", path.display()));
            }
        }
    }
    let step = spacing.unwrap_or(SPACING) * ANGSTROM_PER_BOHR;
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in positions {
        for ((low, high), &x) in lo.iter_mut().zip(&mut hi).zip(p) {
            *low = low.min(x);
            *high = high.max(x);
        }
    }
    let points = lo
        .iter()
        .zip(&hi)
        .map(|(lo, hi)| 1. + ((hi - lo + 2. * MARGIN) / step).ceil())
        .product::<f64>()
        .min(MAX_VALUES as f64) as usize;
    let files = names.len() * if open_shell { 2 } else { 1 };
    // Twelve characters per value, six values to a line.
    Ok(files * points * 73 / 6)
}

/// Writes one cube per named orbital and spin into `dir`, sampled `spacing` bohr
/// apart. Without `spacing`, [`SPACING`] coarsens until the app's reader opens the
/// cube at full resolution and no axis passes [`MAX_AXIS`]. Each cube goes to a
/// staging folder in `dir` as it is made; all are published at the end by [`publish`].
pub(super) fn write(
    dir: &Path,
    atoms: (&[u8], &[[f64; 3]]),
    orbitals: &Orbitals,
    names: &[String],
    spacing: Option<f64>,
    method: &str,
    err: &mut dyn Write,
) -> Result<Vec<Cube>, String> {
    // A folder this run creates goes again when the run fails.
    let created = std::fs::symlink_metadata(dir).is_err();
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let written = stage_and_publish(dir, atoms, orbitals, names, spacing, method, err);
    if written.is_err() && created {
        std::fs::remove_dir(dir).ok();
    }
    written
}

/// [`write`] once `dir` exists; the staging folder goes when this returns.
fn stage_and_publish(
    dir: &Path,
    atoms: (&[u8], &[[f64; 3]]),
    orbitals: &Orbitals,
    names: &[String],
    spacing: Option<f64>,
    method: &str,
    err: &mut dyn Write,
) -> Result<Vec<Cube>, String> {
    let staging = tempfile::Builder::new()
        .prefix(".reshiki-cubes-")
        .tempdir_in(dir)
        .map_err(|error| format!("cannot write in {}: {error}", dir.display()))?;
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
            let opens = |size: [usize; 3]| {
                size.iter().all(|&n| n <= MAX_AXIS)
                    && size.iter().map(|n| n + 2).product::<usize>() <= MAX_FIXED_SAMPLES
            };
            // Without --spacing, a box over the reader's budget is refused before sampling.
            let max = if spacing.is_some() {
                MAX_VALUES
            } else {
                MAX_FIXED_SAMPLES
            };
            let mut step = spacing.unwrap_or(SPACING);
            let (lattice, values) = loop {
                let angstrom = (step * ANGSTROM_PER_BOHR) as f32;
                if let Some(volume) = orbital::volume(&field, &points, CUTOFF, angstrom, max)
                    && (spacing.is_some() || opens(volume.0.size))
                {
                    break volume;
                }
                if spacing.is_some_and(|spacing| spacing < 1.) {
                    return Err(format!(
                        "the {orbital} cube needs more than {max} points at {step} bohr; raise --spacing"
                    ));
                }
                if spacing.is_some() {
                    return Err(format!(
                        "the molecule is too large for a {orbital} cube even at 1 bohr, the coarsest --spacing"
                    ));
                }
                if step > 2. {
                    return Err(format!(
                        "the molecule is too large for a readable {orbital} cube, even at {step:.2} bohr"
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
            std::fs::write(staging.path().join(&file), text)
                .map_err(|error| format!("cannot write {file}: {error}"))?;
            cubes.push(Cube {
                file,
                orbital,
                spin,
                number: index + 1,
                energy_ev,
                spacing_bohr: step,
                points: lattice.size,
            });
        }
    }
    let files: Vec<&str> = cubes.iter().map(|cube| cube.file.as_str()).collect();
    if publish(staging.path(), dir, &files, |from, to| {
        std::fs::hard_link(from, to)
    })? {
        let _ = writeln!(
            err,
            "reshiki: warning: {} has no hard links, so the cubes were moved in after a check \
             and a run writing the same names at the same moment could replace them",
            dir.display()
        );
    }
    Ok(cubes)
}

/// Puts the staged `files` into `dir` without replacing a file. `link` fails where a
/// file exists, so another run's cube stays; where the file system has no hard
/// links (FAT, exFAT, some network shares), each is moved in after a check instead,
/// and the result is true. If one cannot go in, those already in are removed.
fn publish(
    staging: &Path,
    dir: &Path,
    files: &[&str],
    link: fn(&Path, &Path) -> io::Result<()>,
) -> Result<bool, String> {
    let mut moved = false;
    for (done, file) in files.iter().enumerate() {
        let (from, to) = (staging.join(file), dir.join(file));
        let result = match link(&from, &to) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
                moved = true;
                match std::fs::symlink_metadata(&to) {
                    Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                    Err(_) => std::fs::rename(&from, &to),
                }
            }
            result => result,
        };
        if let Err(error) = result {
            for file in files.iter().take(done) {
                std::fs::remove_file(dir.join(file)).ok();
            }
            return Err(match error.kind() {
                io::ErrorKind::AlreadyExists => format!("{} already exists", to.display()),
                _ => format!("cannot write {file} into {}: {error}", dir.display()),
            });
        }
    }
    Ok(moved)
}

#[cfg(test)]
mod tests;
