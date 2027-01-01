//! `calc --task orbitals --cube DIR`: chosen orbitals as Gaussian cube files. ψ comes
//! from the app's orbital field, over the box its orbital surfaces use. With `--esp`,
//! the density and its electrostatic potential share one lattice.
use super::args::CubeRequest;
use crate::models3d::surface::{
    density_volume,
    mesh::MAX_FIXED_SAMPLES,
    orbital,
    volume::{MAX_VALUES, crop_density},
};
use crate::orbital_levels::columns;
use crate::qcdata::{ANGSTROM_PER_BOHR, Frame, Orbitals, esp::Potential};
use crate::qcread::cube;
use std::{
    io::{self, Write},
    path::Path,
    sync::{atomic::AtomicBool, mpsc},
};

/// Grid spacing in bohr without `--spacing`.
pub(super) const SPACING: f64 = 0.25;
/// The box keeps |ψ| down to this (bohr^-3/2), a fifth of the app's default isovalue.
const CUTOFF: f32 = 0.01;
/// Points per axis some cube readers accept at most.
const MAX_AXIS: usize = 1024;
/// The smallest margin the box keeps around the atoms, in Å.
const MARGIN: f64 = 3.;

/// `--esp` file names.
pub(super) const DENSITY_FILE: &str = "density.cube";
pub(super) const ESP_FILE: &str = "esp.cube";
/// The `--esp` box ends one node past the last density at or above this (bohr⁻³). It
/// drops about 3e-6 of the electrons (8e-5 of benzene's 30), a tenth of what a
/// 0.25 bohr grid misses anyway.
const DENSITY_FLOOR: f32 = 1e-6;
/// Lowest supported density (bohr⁻³) for sampling the exact band of `esp.cube`.
pub(super) const EXACT_DENSITY: f64 = 5e-4;
/// Above this spacing (bohr), even the outer stencil can reach steep potential
/// near a nucleus. The smaller grids are cheap enough to evaluate directly.
const MAX_FILL_SPACING: f64 = 0.3;

/// The lattice `density.cube` and `esp.cube` share.
pub(super) struct EspGrid {
    pub(super) spacing_bohr: f64,
    pub(super) points: [usize; 3],
    /// Nodes evaluated directly, including the entire grid at coarse spacing.
    pub(super) exact_nodes: usize,
}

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
    esp: bool,
    positions: &[[f64; 3]],
    open_shell: bool,
) -> Result<usize, String> {
    let orbital_files = names
        .iter()
        .filter(|name| name.parse::<u32>().is_err())
        .flat_map(|name| {
            let stem = name.to_ascii_lowercase();
            if open_shell {
                vec![format!("alpha-{stem}.cube"), format!("beta-{stem}.cube")]
            } else {
                vec![format!("{stem}.cube")]
            }
        });
    let esp_files = esp.then_some([DENSITY_FILE, ESP_FILE].map(String::from));
    for file in orbital_files.chain(esp_files.into_iter().flatten()) {
        let path = dir.join(file);
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(format!("{} already exists", path.display()));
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
    let files = names.len() * if open_shell { 2 } else { 1 } + if esp { 2 } else { 0 };
    // Twelve characters per value, six values to a line.
    Ok(files * points * 73 / 6)
}

/// Writes one cube per named orbital and spin into `dir`, sampled `spacing` bohr
/// apart. Without `spacing`, [`SPACING`] coarsens until the app's reader opens the
/// cube at full resolution and no axis passes [`MAX_AXIS`]. With `--esp`, [`esp_cubes`]
/// adds the density and its potential on up to `threads` threads. Each cube goes to a
/// staging folder in `dir` as it is made; all are published at the end by [`publish`].
pub(super) fn write(
    request: &CubeRequest,
    frame: &Frame,
    orbitals: &Orbitals,
    threads: usize,
    method: &str,
    err: &mut dyn Write,
) -> Result<(Vec<Cube>, Option<EspGrid>), String> {
    let dir = request.dir.as_path();
    // A folder this run creates goes again when the run fails.
    let created = std::fs::symlink_metadata(dir).is_err();
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let written = stage_and_publish(request, frame, orbitals, threads, method, err);
    if written.is_err() && created {
        std::fs::remove_dir(dir).ok();
    }
    written
}

/// [`write`] once `dir` exists; the staging folder goes when this returns.
fn stage_and_publish(
    request: &CubeRequest,
    frame: &Frame,
    orbitals: &Orbitals,
    threads: usize,
    method: &str,
    err: &mut dyn Write,
) -> Result<(Vec<Cube>, Option<EspGrid>), String> {
    let CubeRequest {
        dir,
        orbitals: names,
        spacing,
        esp,
    } = request;
    let (dir, spacing) = (dir.as_path(), *spacing);
    let atoms = (
        frame.numbers.as_slice(),
        frame.positions_angstrom.as_slice(),
    );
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
    let grid = esp
        .then(|| {
            let spacing = spacing.unwrap_or(SPACING);
            let (lattice, density, potential, exact_nodes) =
                esp_cubes(frame, orbitals, spacing, threads, err)?;
            // The second line must not say "density" in esp.cube: readers name the
            // field from it first.
            for (file, what, unit, values) in [
                (DENSITY_FILE, "electron density", "bohr^-3", density),
                (
                    ESP_FILE,
                    "electrostatic potential",
                    "hartree/e from the nuclei and",
                    potential,
                ),
            ] {
                let note = if file == ESP_FILE && exact_nodes == values.len() {
                    "; ESP exact at every node"
                } else if file == ESP_FILE {
                    "; ESP exact where rho >= 0.0005 bohr^-3, interpolated elsewhere"
                } else {
                    ""
                };
                let text = cube::write_scalar(
                    [
                        &format!("ReShiki {method} {what}"),
                        &format!("{unit} spin-summed valence electrons{note}"),
                    ],
                    atoms,
                    &lattice,
                    &values,
                );
                std::fs::write(staging.path().join(file), text)
                    .map_err(|error| format!("cannot write {file}: {error}"))?;
            }
            Ok::<_, String>(EspGrid {
                spacing_bohr: spacing,
                points: lattice.size,
                exact_nodes,
            })
        })
        .transpose()?;
    let files: Vec<&str> = (cubes.iter().map(|cube| cube.file.as_str()))
        .chain(grid.iter().flat_map(|_| [DENSITY_FILE, ESP_FILE]))
        .collect();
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
    Ok((cubes, grid))
}

/// The spin-summed density and its electrostatic potential on one lattice,
/// `spacing` bohr apart, over the box where the density reaches [`DENSITY_FLOOR`],
/// and the number of nodes calculated exactly. The potential is exact around
/// [`EXACT_DENSITY`] and above; elsewhere, outside the molecule where it is smooth,
/// every second node per axis is exact and the rest interpolate between them.
/// Progress goes to `err` in tenths.
#[allow(clippy::indexing_slicing)] // Node indices come from the lattice size.
fn esp_cubes(
    frame: &Frame,
    orbitals: &Orbitals,
    spacing: f64,
    workers: usize,
    err: &mut dyn Write,
) -> Result<
    (
        crate::models3d::surface::volume::Lattice,
        Vec<f32>,
        Vec<f32>,
        usize,
    ),
    String,
> {
    let canceled = AtomicBool::new(false);
    let step = (spacing * ANGSTROM_PER_BOHR) as f32;
    let (lattice, density) = density_volume(
        frame,
        orbitals,
        DENSITY_FLOOR,
        step,
        MAX_VALUES,
        workers,
        &canceled,
    )?
    .ok_or_else(|| {
        format!("the density box needs more than {MAX_FIXED_SAMPLES} points before cropping at {spacing} bohr; raise --spacing")
    })?;
    // The sampled box is generous (about 1e-12 at its faces); crop it to the floor.
    let (lattice, density) = crop_density(lattice, density, DENSITY_FLOOR)?;
    let potential =
        Potential::new(frame, orbitals, &canceled).map_err(|error| error.to_string())?;
    let [nx, ny, nz] = lattice.size;
    let node = |i: usize| [i % nx, i / nx % ny, i / (nx * ny)];
    let exact: Vec<usize> = if spacing > MAX_FILL_SPACING {
        (0..density.len()).collect()
    } else {
        let near = near_dense(lattice.size, &density);
        (0..density.len())
            .filter(|&i| near[i] || (0..3).all(|axis| coarse(node(i)[axis], lattice.size[axis])))
            .collect()
    };
    let points: Vec<[f64; 3]> = exact
        .iter()
        .map(|&i| {
            lattice
                .point(node(i).map(|n| n as f64))
                .map(|v| v / ANGSTROM_PER_BOHR)
        })
        .collect();
    let _ = writeln!(
        err,
        "reshiki: electrostatic potential at {} of {} points ({nx}×{ny}×{nz}); \
         the rest interpolated",
        points.len(),
        density.len()
    );
    // Workers report out of order from their own threads; this thread prints.
    let (sender, receiver) = mpsc::channel();
    let values = std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            let sender = sender;
            potential.values(&points, workers, &canceled, &|percent| {
                let _ = sender.send(percent);
            })
        });
        let mut shown = 0;
        for percent in receiver {
            if percent / 10 > shown / 10 {
                shown = percent;
                let _ = writeln!(
                    err,
                    "reshiki: electrostatic potential {}%",
                    percent / 10 * 10
                );
            }
        }
        job.join()
    })
    .map_err(|_| "the electrostatic potential calculation stopped unexpectedly".to_string())?
    .map_err(|error| error.to_string())?;
    if values.iter().any(|value| !value.is_finite()) {
        return Err(
            "a grid node falls on a nucleus, where the potential is infinite; try a slightly different --spacing"
                .into(),
        );
    }
    let mut potential = vec![f64::NAN; density.len()];
    for (&i, value) in exact.iter().zip(values) {
        potential[i] = value;
    }
    for i in 0..potential.len() {
        if potential[i].is_nan() {
            let [x, y, z] = node(i);
            let mut sum = 0.;
            for &(dz, wz) in fill_weights(z, nz) {
                for &(dy, wy) in fill_weights(y, ny) {
                    for &(dx, wx) in fill_weights(x, nx) {
                        let offset = dx + nx as isize * (dy + ny as isize * dz);
                        sum += wx * wy * wz * potential[(i as isize + offset) as usize];
                    }
                }
            }
            potential[i] = sum;
        }
    }
    Ok((
        lattice,
        density,
        potential.into_iter().map(|v| v as f32).collect(),
        exact.len(),
    ))
}

/// Whether lattice coordinate `c` of `n` is on the coarse lattice the fill reads:
/// even, or the last, so every filled node has both neighbours.
fn coarse(c: usize, n: usize) -> bool {
    c.is_multiple_of(2) || c + 1 == n
}

/// Lagrange weights at the midpoint between coarse nodes. Six centred samples
/// resolve the curvature just outside the exact band. Near a face, use a cubic
/// through the closest four instead of extrapolating the wider stencil. Every
/// sample is exact, so the result is independent of traversal order.
fn fill_weights(c: usize, n: usize) -> &'static [(isize, f64)] {
    if coarse(c, n) {
        &[(0, 1.)]
    } else if c >= 5 && c + 5 < n {
        &[
            (-5, 3. / 256.),
            (-3, -25. / 256.),
            (-1, 150. / 256.),
            (1, 150. / 256.),
            (3, -25. / 256.),
            (5, 3. / 256.),
        ]
    } else if c >= 3 && c + 3 < n {
        &[
            (-3, -1. / 16.),
            (-1, 9. / 16.),
            (1, 9. / 16.),
            (3, -1. / 16.),
        ]
    } else if c + 5 < n {
        &[
            (-1, 5. / 16.),
            (1, 15. / 16.),
            (3, -5. / 16.),
            (5, 1. / 16.),
        ]
    } else if c >= 5 {
        &[
            (-5, 1. / 16.),
            (-3, -5. / 16.),
            (-1, 15. / 16.),
            (1, 5. / 16.),
        ]
    } else {
        // Fewer than four evenly spaced samples on this axis.
        &[(-1, 0.5), (1, 0.5)]
    }
}

/// Cover the cell touching [`EXACT_DENSITY`], a neighbouring cell for vertices
/// displaced by mesh simplification, and the extra node a cubic sample reads.
/// The seed allows for the six digits the cube keeps.
#[allow(clippy::indexing_slicing)] // Node indices come from the lattice size.
fn near_dense(size: [usize; 3], density: &[f32]) -> Vec<bool> {
    let seed = EXACT_DENSITY * (1. - 1e-5);
    let mut near: Vec<bool> = density.iter().map(|&v| f64::from(v) >= seed).collect();
    let stride = [1, size[0], size[0] * size[1]];
    for axis in (0..3).flat_map(|axis| [axis; 3]) {
        let before = near.clone();
        for (i, near) in near.iter_mut().enumerate() {
            let c = i / stride[axis] % size[axis];
            *near = before[i]
                || (c > 0 && before[i - stride[axis]])
                || (c + 1 < size[axis] && before[i + stride[axis]]);
        }
    }
    near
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
