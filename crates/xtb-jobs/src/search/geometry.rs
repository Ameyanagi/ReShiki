//! Fixed-composition proposals. Lattice vectors are rows on disk and columns
//! in glam, so multiplying a fractional column by the matrix gives Å.

use super::{Rng, Structure};
use glam::{DMat3, DVec3};
use reshiki_model::editing::{ELEMENTS, covalent_radius};
use reshiki_model::materials3d::reduce_cell_minkowski;

#[path = "space_group.rs"]
mod space_group;

// A permissive overlap screen, not a target bond length.
const CONTACT: f64 = 0.72;

fn radii(numbers: &[u8]) -> Option<Vec<f64>> {
    numbers
        .iter()
        .map(|&z| {
            Some(covalent_radius(
                ELEMENTS.get(usize::from(z.checked_sub(1)?))?,
            ))
        })
        .collect()
}

struct Cell {
    matrix: DMat3,
    inverse: DMat3,
    reciprocal: DVec3,
}

impl Cell {
    fn new(matrix: DMat3, radii: &[f64]) -> Option<Self> {
        let volume = matrix.determinant();
        let lengths = matrix
            .to_cols_array_2d()
            .map(|v| DVec3::from_array(v).length());
        if !volume.is_finite() || volume <= 0.08 * lengths.iter().product::<f64>() {
            return None;
        }
        let inverse = matrix.inverse();
        let reciprocal = DVec3::from_array([0, 1, 2].map(|k| inverse.row(k).length()));
        // Keep opposing faces at least 0.5 Å apart, bounding the image search.
        if !reciprocal.is_finite() || reciprocal.max_element() > 2. {
            return None;
        }
        let cell = Self {
            matrix,
            inverse,
            reciprocal,
        };
        // Every site sees the same lattice of its own images.
        let largest = radii.iter().copied().reduce(f64::max)?;
        cell.clear(DVec3::ZERO, largest * 2., true).then_some(cell)
    }

    fn clear(&self, delta: DVec3, radius_sum: f64, own_images: bool) -> bool {
        self.contacts(delta, CONTACT * radius_sum, own_images, 1) == 0
    }

    fn contacts(&self, delta: DVec3, cutoff: f64, own_images: bool, limit: usize) -> usize {
        let mut count = 0;
        // For all images within cutoff, |(delta - n)_i| <= cutoff * |a*_i|.
        // Rounding alone can miss closer images even for a reduced basis.
        let delta = delta - delta.round();
        let reach = self.reciprocal * cutoff;
        let lo = (delta - reach).ceil().as_ivec3();
        let hi = (delta + reach).floor().as_ivec3();
        for i in lo.x..=hi.x {
            for j in lo.y..=hi.y {
                for k in lo.z..=hi.z {
                    if own_images && [i, j, k] == [0; 3] {
                        continue;
                    }
                    let d = self.matrix * (delta - DVec3::new(i as f64, j as f64, k as f64));
                    if d.length_squared() < cutoff * cutoff {
                        count += 1;
                        if count >= limit {
                            return count;
                        }
                    }
                }
            }
        }
        count
    }

    fn fits(&self, site: DVec3, radius: f64, placed: &[(DVec3, f64)]) -> bool {
        site.is_finite()
            && placed
                .iter()
                .all(|&(p, r)| self.clear(site - p, radius + r, false))
    }
}

pub(super) fn valid(s: &Structure) -> bool {
    if s.numbers.len() != s.positions_ang.len() {
        return false;
    }
    let Some(radii) = radii(&s.numbers) else {
        return false;
    };
    let Some(cell) = Cell::new(DMat3::from_cols_array_2d(&s.cell_ang), &radii) else {
        return false;
    };
    let mut placed = Vec::with_capacity(radii.len());
    for (&p, radius) in s.positions_ang.iter().zip(radii) {
        let site = (cell.inverse * DVec3::from_array(p)).rem_euclid(DVec3::ONE);
        if !cell.fits(site, radius, &placed) {
            return false;
        }
        placed.push((site, radius));
    }
    true
}

/// Approximate bond length for proposals and a generous contact cutoff in Å.
/// These are search heuristics, never constraints on the relaxed endpoint.
pub(super) fn diatomic(z: u8) -> Option<(f64, f64)> {
    match z {
        1 => Some((0.74, 1.1)),
        7 => Some((1.10, 1.6)),
        8 => Some((1.21, 1.7)),
        9 => Some((1.41, 1.9)),
        17 => Some((1.99, 2.6)),
        35 => Some((2.28, 2.9)),
        53 => Some((2.67, 3.3)),
        _ => None,
    }
}

/// Count all periodic images. Each site in an isolated pair has one short contact.
pub(super) fn paired(s: &Structure, cutoff: f64) -> bool {
    let Some(cell) = Cell::new(DMat3::from_cols_array_2d(&s.cell_ang), &[cutoff / 2.]) else {
        return false;
    };
    s.positions_ang.iter().enumerate().all(|(i, &a)| {
        let mut contacts = 0;
        for (j, &b) in s.positions_ang.iter().enumerate() {
            let delta = cell.inverse * (DVec3::from_array(a) - DVec3::from_array(b));
            contacts += cell.contacts(delta, cutoff, i == j, 2);
            if contacts > 1 {
                return false;
            }
        }
        contacts == 1
    })
}

fn uniform(rng: &mut Rng) -> DVec3 {
    DVec3::new(rng.unit(), rng.unit(), rng.unit())
}

/// The group number describes the requested starting symmetry. Relaxation is unconstrained.
pub(super) fn space_group_seed(numbers: &[u8], rng: &mut Rng) -> Option<(Structure, u16)> {
    space_group::propose(numbers, &radii(numbers)?, rng)
}

/// Sample complete symmetry orbits, preserving the sorted species list used
/// by crossover. Place the most constrained (smallest) orbits first.
pub(super) fn symmetry_seed(numbers: &[u8], rng: &mut Rng) -> Option<Structure> {
    let radii = radii(numbers)?;
    let n = numbers.len();
    if n == 0 {
        return None;
    }
    let groups = || numbers.chunk_by(|a, b| a == b);
    let screw = groups().all(|g| g.len().is_multiple_of(4));
    let inversion = !screw && groups().filter(|g| g.len() % 2 == 1).count() <= 2;
    let mut orbits = Vec::new();
    let mut start = 0;
    for group in groups() {
        let mut remaining = group.len();
        while remaining > 0 {
            let size = if screw {
                remaining.min(8)
            } else if inversion {
                remaining.min(2)
            } else {
                1
            };
            orbits.push((size, start));
            start += size;
            remaining -= size;
        }
    }
    orbits.sort_unstable();

    let diameter = 2. * radii.iter().sum::<f64>() / n as f64;
    let volume = diameter.powi(3).max(3.) * n as f64;
    let mut placed = Vec::with_capacity(n);
    let mut positions_ang = vec![[0.; 3]; n];
    for _ in 0..8 {
        placed.clear();
        let pitch = if rng.index(2) == 0 { 0.25 } else { -0.25 };
        // A rhombohedral primitive cell shifts the next triangular plane
        // by one hollow site. In this basis the vertical axis has period 3.
        let rhombohedral = inversion && rng.index(2) == 0;
        let shape = if screw {
            DMat3::from_diagonal(DVec3::new(1., 1., 0.85 + rng.unit()))
        } else {
            let a = DVec3::X;
            let b = DVec3::new(-0.5, 3_f64.sqrt() / 2., 0.);
            let mut c = DVec3::Z * (0.3 + 0.25 * rng.unit()) * n as f64;
            if rhombohedral {
                c += (2. * a + b) / 3.;
            }
            DMat3::from_cols(a, b, c)
        };
        let matrix = shape * (volume * (1. + 0.8 * rng.unit()) / shape.determinant()).cbrt();
        let Some(cell) = Cell::new(matrix, &radii) else {
            continue;
        };
        for &(size, start) in &orbits {
            let before = placed.len();
            let radius = radii[start];
            let trials = if inversion && size == 1 { 1 } else { 64 };
            for _ in 0..trials {
                placed.truncate(before);
                let mut sites = [DVec3::ZERO; 8];
                if screw {
                    // A quarter screw and a twofold rotation about [110].
                    // A point on the twofold axis has just four images.
                    let mut p = if size == 4 {
                        let x = rng.unit();
                        DVec3::new(x, x, 0.)
                    } else {
                        uniform(rng)
                    };
                    for i in 0..4 {
                        sites[i] = p;
                        sites[i + 4] = DVec3::new(p.y, p.x, -p.z);
                        p = DVec3::new(0.5 - p.y, 0.5 + p.x, p.z + pitch);
                    }
                } else if inversion && size == 1 {
                    // The two inversion centres on the threefold axis.
                    sites[0] = if before == 0 {
                        DVec3::ZERO
                    } else if rhombohedral {
                        DVec3::new(0., 0.5, 0.5)
                    } else {
                        0.5 * DVec3::Z
                    };
                } else {
                    let p = if rhombohedral {
                        DVec3::new(-2., -1., 3.) * rng.unit()
                    } else {
                        let x = rng.index(3) as f64 / 3.;
                        DVec3::new(x, -x, rng.unit())
                    };
                    sites[0] = p;
                    sites[1] = -p;
                }
                for (i, &p) in sites[..size].iter().enumerate() {
                    let p = p.rem_euclid(DVec3::ONE);
                    if !cell.fits(p, radius, &placed) {
                        break;
                    }
                    placed.push((p, radius));
                    positions_ang[start + i] = (matrix * p).to_array();
                }
                if placed.len() == before + size {
                    break;
                }
            }
            if placed.len() != before + size {
                break;
            }
        }
        if placed.len() == n {
            return Some(Structure {
                numbers: numbers.to_vec(),
                cell_ang: matrix.to_cols_array_2d(),
                positions_ang,
            });
        }
    }
    None
}

/// Explore additional crystal systems without prescribing chemical identities.
/// Odd counts use fixed sites of the selected operation. Even counts occupy
/// general pairs or four-site orbits. Generated symmetry is free to break.
pub(super) fn orbit_seed(numbers: &[u8], rng: &mut Rng) -> Option<Structure> {
    let radii = radii(numbers)?;
    let n = numbers.len();
    let diameter = 2. * radii.iter().sum::<f64>() / n as f64;
    let volume = diameter.powi(3).max(3.) * n as f64;
    let mut positions_ang = Vec::with_capacity(n);
    let mut placed = Vec::with_capacity(n);
    for _ in 0..8 {
        let family = rng.index(4);
        let axes = DVec3::splat(0.7) + uniform(rng) * 0.65;
        let mut shape = DMat3::from_diagonal(axes);
        if family == 0 {
            // Monoclinic mirror perpendicular to b.
            shape.z_axis.x = rng.unit() * 0.8 - 0.4;
        } else if family == 2 {
            // A fourfold axis through the origin.
            shape.y_axis.y = axes.x;
        } else if family == 3 {
            // Threefold rotation in the hexagonal basis.
            shape.y_axis = DVec3::new(-0.5, 3_f64.sqrt() * 0.5, 0.) * axes.x;
        }
        let matrix = shape * (volume * (0.8 + rng.unit() * 1.3) / shape.determinant()).cbrt();
        let Some(cell) = Cell::new(matrix, &radii) else {
            continue;
        };
        placed.clear();
        positions_ang.clear();
        for group in numbers.chunk_by(|a, b| a == b) {
            let mut left = group.len();
            while left > 0 {
                let before = placed.len();
                let radius = radii[before];
                let order = [2, 2, 4, 3][family];
                let size = if left >= order {
                    order
                } else if family == 2 && left >= 2 {
                    2
                } else {
                    1
                };
                for _ in 0..48 {
                    placed.truncate(before);
                    positions_ang.truncate(before);
                    let mut p = uniform(rng);
                    if size == 1 {
                        let h = rng.index(2) as f64 / 2.;
                        match family {
                            0 => p.y = h,
                            1 => {
                                p.x = h;
                                p.y = rng.index(2) as f64 / 2.;
                            }
                            2 => {
                                p.x = h;
                                p.y = h;
                            }
                            _ => {
                                p.x = rng.index(3) as f64 / 3.;
                                p.y = -p.x;
                            }
                        }
                    } else if size == 2 && family == 2 {
                        p.x = 0.;
                        p.y = 0.5;
                    }
                    for _ in 0..size {
                        p = p.rem_euclid(DVec3::ONE);
                        if !cell.fits(p, radius, &placed) {
                            break;
                        }
                        placed.push((p, radius));
                        positions_ang.push((matrix * p).to_array());
                        p = match family {
                            0 => DVec3::new(p.x, -p.y, p.z),
                            1 => DVec3::new(-p.x, -p.y, p.z),
                            2 => DVec3::new(-p.y, p.x, p.z),
                            _ => DVec3::new(-p.y, p.x - p.y, p.z),
                        };
                    }
                    if placed.len() == before + size {
                        break;
                    }
                }
                if placed.len() != before + size {
                    break;
                }
                left -= size;
            }
            if left != 0 {
                break;
            }
        }
        if placed.len() == n {
            return Some(Structure {
                numbers: numbers.to_vec(),
                cell_ang: matrix.to_cols_array_2d(),
                positions_ang,
            });
        }
    }
    None
}

pub(super) fn molecular_seed(numbers: &[u8], rng: &mut Rng) -> Option<Structure> {
    let &element = numbers.first()?;
    let (length, _) = diatomic(element)?;
    if !numbers.len().is_multiple_of(2) || numbers.iter().any(|&z| z != element) {
        return None;
    }
    // Stand diatomic molecules normal to square or triangular layers. Stagger
    // successive layers over the gaps to leave room for the molecular ends.
    let (a, b, c) = if rng.index(2) == 0 {
        let side = 3.15 + 0.3 * rng.unit();
        let a = DVec3::X * side;
        let b = DVec3::Y * side;
        (a, b, (a + b) * 0.5 + DVec3::Z * (3.15 + 0.4 * rng.unit()))
    } else {
        let side = 3.3 + 0.3 * rng.unit();
        let a = DVec3::X * side;
        let b = DVec3::new(0.5, 3_f64.sqrt() * 0.5, 0.) * side;
        (a, b, (a + b) / 3. + DVec3::Z * (3.45 + 0.4 * rng.unit()))
    };
    let molecules = numbers.len() / 2;
    let scale = 1. + (length - 1.21).max(0.) / 3.;
    let (a, b, c) = (a * scale, b * scale, c * scale);
    let half_bond = DVec3::Z * (length / 2.);
    let mut positions_ang = Vec::with_capacity(numbers.len());
    for i in 0..molecules {
        let centre = a * (i as f64 + 0.5) + (b + c) * 0.5;
        positions_ang.extend([
            (centre - half_bond).to_array(),
            (centre + half_bond).to_array(),
        ]);
    }
    Some(Structure {
        numbers: numbers.to_vec(),
        cell_ang: DMat3::from_cols(a * molecules as f64, b, c).to_cols_array_2d(),
        positions_ang,
    })
}

fn cubic_basis(family: usize) -> DMat3 {
    match family {
        0 | 1 => DMat3::from_cols(
            DVec3::ONE - DVec3::X,
            DVec3::ONE - DVec3::Y,
            DVec3::ONE - DVec3::Z,
        ),
        2 => DMat3::from_cols(
            DVec3::ONE - 2. * DVec3::X,
            DVec3::ONE - 2. * DVec3::Y,
            DVec3::ONE - 2. * DVec3::Z,
        ),
        _ => DMat3::IDENTITY,
    }
}

/// Randomly decorate a periodic parent lattice without a known prototype.
/// The integer supercell (n a, b + p a, c + q a) has index n. The sites
/// 0, a, ..., (n-1)a remain distinct when the basis is reduced.
pub(super) fn decorate(numbers: &[u8], rng: &mut Rng) -> Option<Structure> {
    let n = numbers.len();
    let radii = radii(numbers)?;
    let diameter = 2. * radii.iter().sum::<f64>() / n as f64;
    for _ in 0..6 {
        let family = rng.index(4);
        let volume = diameter.powi(3).max(3.) * (0.90 + 0.65 * rng.unit());
        let (matrix, mut sites) = if n == 4 && family == 0 {
            // The four cosets of a conventional face-centred cell are not cyclic.
            let side = (4. * volume).cbrt();
            let basis = cubic_basis(0) * (0.5 * side);
            (
                DMat3::IDENTITY * side,
                vec![DVec3::ZERO, basis.x_axis, basis.y_axis, basis.z_axis],
            )
        } else {
            let parent = cubic_basis(family);
            let parent = parent * (volume / parent.determinant()).cbrt();
            let [a, b, c] = [parent.x_axis, parent.y_axis, parent.z_axis];
            let cell = DMat3::from_cols(
                a * n as f64,
                b + a * rng.index(n) as f64,
                c + a * rng.index(n) as f64,
            );
            let matrix =
                DMat3::from_cols_array_2d(&reduce_cell_minkowski(cell.to_cols_array_2d()).0);
            let step = matrix.inverse() * a;
            let sites = (0..n)
                .map(|i| matrix * ((step * i as f64).rem_euclid(DVec3::ONE)))
                .collect();
            (matrix, sites)
        };
        for i in 1..n {
            sites.swap(i, rng.index(i + 1));
        }
        let s = Structure {
            numbers: numbers.to_vec(),
            positions_ang: sites.into_iter().map(|p| p.to_array()).collect(),
            cell_ang: matrix.to_cols_array_2d(),
        };
        if valid(&s) {
            return Some(s);
        }
    }
    None
}

pub(super) fn random(numbers: &[u8], rng: &mut Rng) -> Option<Structure> {
    let radii = radii(numbers)?;
    if radii.is_empty() {
        return None;
    }
    // Scale a sphere-packing estimate by a broad random factor. The floor
    // avoids very dense cells for compositions dominated by light atoms.
    let diameter = 2. * radii.iter().sum::<f64>() / radii.len() as f64;
    let volume = diameter.powi(3).max(3.) * (0.9 + 1.3 * rng.unit());

    // Half of starts are unconstrained triclinic. For cubic Bravais lattices,
    // sample special sites on the threefold axis and then the quarter grid.
    // Neither lattice choice nor fractional coordinates depend on identity.
    let family = rng.index(8);
    let cubic = family < 4;
    let shape = if cubic {
        cubic_basis(family)
    } else {
        let scale = 0.75 + uniform(rng) * 0.5;
        let shear = uniform(rng) - 0.5;
        DMat3::from_cols(
            DVec3::X * scale.x,
            DVec3::new(shear.x, scale.y, 0.),
            DVec3::new(shear.y, shear.z, scale.z),
        )
    };
    // Use a repeated motif only if it reproduces each species count exactly.
    let mut copies = 1;
    if cubic {
        for n in [4, 2] {
            if numbers.len() >= 2 * n
                && numbers
                    .chunk_by(|x, y| x == y)
                    .all(|g| g.len().is_multiple_of(n))
            {
                copies = n;
                break;
            }
        }
    }
    let sites = numbers.len() / copies;
    let scale = (volume * sites as f64 / shape.determinant()).cbrt();
    let matrix = shape * scale;
    let cell = Cell::new(matrix, &radii)?;
    // Four primitive face-centered cells tile the compact conventional cube.
    // The offsets 0, a, b, a+b represent its four translation classes.
    let conventional = family < 2 && copies == 4;
    let mut placed = Vec::with_capacity(sites);
    let mut positions_ang = Vec::with_capacity(numbers.len());
    for &radius in radii.iter().step_by(copies) {
        let site = (0..64).find_map(|trial| {
            let site = if placed.is_empty() {
                DVec3::ZERO
            } else if cubic && trial < 4 {
                DVec3::splat((1 + rng.index(3)) as f64 / 4.)
            } else if cubic && trial < 16 {
                (uniform(rng) * 4.).floor() / 4.
            } else {
                uniform(rng)
            };
            cell.fits(site, radius, &placed).then_some(site)
        })?;
        placed.push((site, radius));
        for i in 0..copies {
            let offset = DVec3::new((i % 2) as f64, (i / 2) as f64, 0.);
            let mut p = matrix * (site + offset);
            if conventional {
                p = p.rem_euclid(DVec3::splat(2. * scale));
            }
            positions_ang.push(p.to_array());
        }
    }
    let expanded = if conventional {
        DMat3::IDENTITY * (2. * scale)
    } else {
        let repeat = DVec3::new(copies.min(2) as f64, copies.div_ceil(2) as f64, 1.);
        matrix * DMat3::from_diagonal(repeat)
    };
    Some(Structure {
        numbers: numbers.to_vec(),
        cell_ang: expanded.to_cols_array_2d(),
        positions_ang,
    })
}

pub(super) fn mutate(parent: &Structure, rng: &mut Rng) -> Option<Structure> {
    let mut child = parent.clone();
    let n = child.numbers.len();
    match rng.index(3) {
        0 if child.numbers.first() != child.numbers.last() => {
            let i = rng.index(n);
            let others: Vec<_> = (0..n)
                .filter(|&j| child.numbers[i] != child.numbers[j])
                .collect();
            child.positions_ang.swap(i, others[rng.index(others.len())]);
        }
        1 if n > 1 => {
            let p = &mut child.positions_ang[rng.index(n)];
            *p = (DVec3::from_array(*p) + (uniform(rng) - 0.5) * 1.2).to_array();
        }
        _ => {
            // Strain both cell and atoms to conserve fractional positions.
            let stretch = DMat3::from_diagonal(0.85 + uniform(rng) * 0.3);
            let s = (uniform(rng) - 0.5) * 0.18;
            let strain = stretch
                + DMat3::from_cols(
                    DVec3::new(0., s.x, s.y),
                    DVec3::new(s.x, 0., s.z),
                    DVec3::new(s.y, s.z, 0.),
                );
            for p in child.cell_ang.iter_mut().chain(&mut child.positions_ang) {
                *p = (strain * DVec3::from_array(*p)).to_array();
            }
        }
    }
    valid(&child).then_some(child)
}

/// Perturb whole layers at once, including copies of a smaller relaxed cell.
/// Related to the periodic displacement operator of Lonie & Zurek (2011).
/// A transverse wave along a reciprocal lattice direction is periodic even
/// for oblique cells. Random phase prevents pinning sites at the origin.
pub(super) fn ripple(
    parent: &Structure,
    copies: usize,
    local: bool,
    rng: &mut Rng,
) -> Option<Structure> {
    let mut cell = DMat3::from_cols_array_2d(&parent.cell_ang);
    let mut repeats = [1_usize; 3];
    // Tile short axes first so a larger search can break primitive translations.
    let mut remaining = copies;
    while remaining > 1 {
        let factor = (2..=remaining)
            .find(|&d| remaining.is_multiple_of(d))
            .unwrap();
        let axis = (0..3)
            .min_by(|&i, &j| {
                cell.col(i)
                    .length_squared()
                    .total_cmp(&cell.col(j).length_squared())
            })
            .unwrap();
        repeats[axis] *= factor;
        *cell.col_mut(axis) *= factor as f64;
        remaining /= factor;
    }
    let inv = cell.inverse();
    let mut child = Structure {
        numbers: Vec::with_capacity(parent.numbers.len() * copies),
        cell_ang: cell.to_cols_array_2d(),
        positions_ang: Vec::with_capacity(parent.numbers.len() * copies),
    };
    let base = DMat3::from_cols_array_2d(&parent.cell_ang);
    let axis = if copies > 1 {
        (0..3).max_by_key(|&i| repeats[i]).unwrap()
    } else {
        rng.index(3)
    };
    let direction = cell.col((axis + 1 + rng.index(2)) % 3).normalize();
    let phase = rng.unit();
    let amplitude = 0.4 + 0.85 * rng.unit();
    let site = if local {
        Some(rng.index(parent.numbers.len() * copies))
    } else {
        None
    };
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for (&z, &pos) in parent.numbers.iter().zip(&parent.positions_ang) {
        for i in 0..repeats[0] {
            for j in 0..repeats[1] {
                for k in 0..repeats[2] {
                    let offset = base * DVec3::new(i as f64, j as f64, k as f64);
                    let p = DVec3::from_array(pos) + offset;
                    let displacement = if let Some(site) = site {
                        if site == child.numbers.len() {
                            0.12 + 0.18 * rng.unit()
                        } else {
                            0.
                        }
                    } else {
                        amplitude * (std::f64::consts::TAU * ((inv * p)[axis] + phase)).cos()
                    };
                    min = min.min(displacement);
                    max = max.max(displacement);
                    child.numbers.push(z);
                    child
                        .positions_ang
                        .push((p + direction * displacement).to_array());
                }
            }
        }
    }
    // Reject near-rigid translations before spending a relaxation on them.
    (max - min > if local { 0.1 } else { 0.25 } && valid(&child)).then_some(child)
}

pub(super) fn crossover(a: &Structure, b: &Structure, rng: &mut Rng) -> Option<Structure> {
    if a.numbers != b.numbers || a.numbers.len() < 2 {
        return None;
    }
    // Pair the shortest axes and put both cells in the same Cartesian frame
    // before averaging. Fractional sites must use the corresponding new bases.
    let parents = [a, b].map(|s| {
        let basis = DMat3::from_cols_array_2d(&reduce_cell_minkowski(s.cell_ang).0);
        let x = basis.x_axis.normalize();
        let z = x.cross(basis.y_axis).normalize();
        let rotation = DMat3::from_cols(x, z.cross(x), z).transpose();
        let inv = basis.inverse();
        let shift = uniform(rng);
        let sites: Vec<_> = s
            .positions_ang
            .iter()
            .map(|&p| (inv * DVec3::from_array(p) + shift).rem_euclid(DVec3::ONE))
            .collect();
        (rotation * basis, sites)
    });
    let cut = 0.3 + rng.unit() * 0.4;
    let axis = rng.index(3);
    let matrix = parents[0].0 * cut + parents[1].0 * (1. - cut);
    let mut positions_ang = Vec::with_capacity(a.numbers.len());
    let mut from_a = 0;
    for species in a.numbers.chunk_by(|x, y| x == y) {
        // Signed distance inside complementary slices. When the cut misses
        // stoichiometry, add or drop sites closest to either periodic seam.
        let start = positions_ang.len();
        let mut sites = Vec::with_capacity(species.len() * 2);
        for (i, (_, coords)) in parents.iter().enumerate() {
            for &site in &coords[start..start + species.len()] {
                let t = site[axis];
                let depth = if t < cut {
                    t.min(cut - t)
                } else {
                    -(t - cut).min(1. - t)
                };
                sites.push((if i == 0 { depth } else { -depth }, i, site));
            }
        }
        sites.sort_by(|x, y| y.0.total_cmp(&x.0));
        for (_, i, site) in sites.into_iter().take(species.len()) {
            from_a += usize::from(i == 0);
            positions_ang.push((matrix * site).to_array());
        }
    }
    if from_a == 0 || from_a == a.numbers.len() {
        return None;
    }
    let child = Structure {
        numbers: a.numbers.clone(),
        cell_ang: matrix.to_cols_array_2d(),
        positions_ang,
    };
    valid(&child).then_some(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn invariant(s: &Structure, transform: impl Fn(DVec3) -> DVec3) -> bool {
        let inverse = DMat3::from_cols_array_2d(&s.cell_ang).inverse();
        let sites: Vec<_> = s
            .positions_ang
            .iter()
            .map(|&p| inverse * DVec3::from_array(p))
            .collect();
        sites.iter().enumerate().all(|(i, &p)| {
            let image = transform(p);
            sites.iter().enumerate().any(|(j, &q)| {
                let delta = image - q;
                s.numbers[i] == s.numbers[j] && delta.abs_diff_eq(delta.round(), 1e-9)
            })
        })
    }

    #[test]
    fn decoration_handles_prime_and_composite_sizes() {
        let mut rng = Rng(120);
        for n in [2, 3, 4, 7, 12, 31, 64] {
            let mut numbers = vec![46; n];
            numbers[n - 1] = 79;
            let s = decorate(&numbers, &mut rng).unwrap();
            assert_eq!(s.numbers, numbers);
            assert!(valid(&s));
        }
    }

    #[test]
    fn oxygen_endpoint_checks_all_periodic_images() {
        let mut s = Structure {
            numbers: vec![8, 8],
            cell_ang: (DMat3::IDENTITY * 4.).to_cols_array_2d(),
            positions_ang: vec![[0.; 3], [2.77, 0., 0.]],
        };
        assert!(paired(&s, 1.7));
        s.cell_ang[0][0] = 2.5;
        s.positions_ang[1][0] = 1.25;
        assert!(!paired(&s, 1.7));
    }

    #[test]
    fn screw_orbits_share_one_handedness_and_preserve_species() {
        let numbers = [6, 6, 6, 6, 8, 8, 8, 8, 8, 8, 8, 8, 14, 14, 14, 14];
        let mut rng = Rng(42);
        let mut observed = [false; 2];
        for s in (0..32).filter_map(|_| symmetry_seed(&numbers, &mut rng)) {
            assert_eq!(s.numbers, numbers);
            assert!(valid(&s));
            assert!(invariant(&s, |p| DVec3::new(p.y, p.x, -p.z)));
            let pitches = [0.25, -0.25]
                .map(|pitch| invariant(&s, |p| DVec3::new(0.5 - p.y, 0.5 + p.x, p.z + pitch)));
            assert!(pitches[0] || pitches[1]);
            observed[0] |= pitches[0];
            observed[1] |= pitches[1];
        }
        assert_eq!(observed, [true; 2]);
    }

    #[test]
    fn layered_seeds_keep_threefold_symmetry_and_exact_counts() {
        let mut rng = Rng(24);
        assert!(symmetry_seed(&[], &mut rng).is_none());
        for numbers in [&[6, 14][..], &[6, 6, 14], &[6, 8, 14], &[6, 8, 8, 14]] {
            let s = (0..16)
                .find_map(|_| symmetry_seed(numbers, &mut rng))
                .unwrap();
            assert_eq!(s.numbers, numbers);
            assert!(valid(&s));
            let cell = DMat3::from_cols_array_2d(&s.cell_ang);
            let turn = cell.inverse() * DMat3::from_rotation_z(std::f64::consts::TAU / 3.) * cell;
            assert!(invariant(&s, |p| turn * p));
            if numbers != [6, 8, 14] {
                assert!(invariant(&s, |p| -p));
            }
        }
    }

    #[test]
    fn mixed_orbit_sizes_keep_exact_counts_and_clear_contacts() {
        let mut rng = Rng(23);
        for numbers in [
            &[8, 14][..],
            &[3, 8, 8, 13],
            &[8, 8, 8, 8, 8, 8, 14, 14, 14],
        ] {
            for _ in 0..20 {
                let s = orbit_seed(numbers, &mut rng).unwrap();
                assert_eq!(s.numbers, numbers);
                assert!(valid(&s));
            }
        }
    }

    #[test]
    fn molecular_endpoint_seeds_preserve_isolated_pairs() {
        let mut rng = Rng(872);
        for z in [1, 7, 8, 9, 17, 35, 53] {
            let (_, cutoff) = diatomic(z).unwrap();
            for _ in 0..10 {
                let mut s = molecular_seed(&[z; 4], &mut rng).unwrap();
                assert!(valid(&s) && paired(&s, cutoff), "element {z}");
                s.positions_ang.pop();
                s.numbers.pop();
                assert!(!paired(&s, cutoff));
            }
        }
    }

    #[test]
    fn molecular_seeds_pack_only_complete_oxygen_pairs() {
        let mut rng = Rng(42);
        for numbers in [&[][..], &[8], &[8, 8, 8], &[8, 16], &[6, 6]] {
            assert!(molecular_seed(numbers, &mut rng).is_none());
        }
        for count in [2, 4, 6, 64] {
            let numbers = vec![8; count];
            let first = molecular_seed(&numbers, &mut rng).unwrap();
            let second = molecular_seed(&numbers, &mut rng).unwrap();
            assert_ne!(first.cell_ang, second.cell_ang);
            for s in [first, second] {
                assert_eq!(s.numbers, numbers);
                assert!(valid(&s));
                let matrix = DMat3::from_cols_array_2d(&s.cell_ang);
                assert!((15.0..22.0).contains(&(matrix.determinant() / count as f64)));
                for pair in s.positions_ang.as_chunks::<2>().0 {
                    let bond = DVec3::from_array(pair[1]) - DVec3::from_array(pair[0]);
                    assert!((bond.length() - 1.21).abs() < 1e-10);
                }
            }
        }
    }

    #[test]
    fn checks_pairs_and_self_images_beyond_adjacent_cells() {
        let mut s = Structure {
            numbers: vec![14],
            cell_ang: [[3., 0., 0.], [6., 1.4, 0.], [0., 0., 4.]],
            positions_ang: vec![[0.; 3]],
        };
        // b - 2a is too short for Si but permitted for C.
        assert!(!valid(&s));
        s.numbers[0] = 6;
        assert!(valid(&s));
        s.numbers[0] = 14;
        s.cell_ang[1] = [10.5, 2., 0.];
        assert!(valid(&s));
        s.numbers.push(14);
        // The closest pair differs by 2a even after fractional rounding.
        s.positions_ang.push([6., 0.98, 0.]);
        assert!(!valid(&s));
        s.positions_ang[1][2] = 2.;
        assert!(valid(&s));
    }

    #[test]
    fn rejects_flat_reversed_and_nonfinite_cells_and_sites() {
        let mut s = Structure {
            numbers: vec![14],
            cell_ang: [[3., 0., 0.], [0., 3., 0.], [0., 0., 3.]],
            positions_ang: vec![[0.; 3]],
        };
        assert!(valid(&s));
        for height in [-3., 0., 1e-9, f64::NAN] {
            s.cell_ang[2][2] = height;
            assert!(!valid(&s));
        }
        s.cell_ang[2][2] = 3.;
        s.positions_ang[0][1] = f64::INFINITY;
        assert!(!valid(&s));
    }

    #[test]
    fn proposals_keep_species_order_and_allow_both_general_and_special_sites() {
        let mut rng = Rng(42);
        for numbers in [
            &[14][..],
            &[14, 14],
            &[11, 11, 17, 17],
            &[8, 8, 8, 8, 12, 12, 12, 12],
            &[8, 8, 22],
        ] {
            let mut accepted = 0;
            let mut general = false;
            let mut special = false;
            let mut conventional = false;
            for _ in 0..128 {
                let Some(s) = random(numbers, &mut rng) else {
                    continue;
                };
                assert_eq!(s.numbers, numbers);
                assert!(valid(&s));
                accepted += 1;
                let matrix = DMat3::from_cols_array_2d(&s.cell_ang);
                general |= matrix.x_axis.x > 0. && matrix.y_axis.x != 0.;
                conventional |= matrix == DMat3::IDENTITY * matrix.x_axis.x;
                if numbers == [14, 14] && matrix.x_axis.x == 0. {
                    let f = matrix.inverse() * DVec3::from_array(s.positions_ang[1]);
                    special |= (f - DVec3::splat(0.5))
                        .abs()
                        .abs_diff_eq(DVec3::splat(0.25), 1e-10);
                }
            }
            assert!(accepted > 64 && general);
            if numbers == [14, 14] {
                assert!(special);
            }
            if numbers.len() == 8 {
                assert!(conventional);
            }
        }
    }

    #[test]
    fn ripple_breaks_supercell_translations_and_wraps_periodically() {
        let mut parent = Structure {
            numbers: vec![11, 17],
            cell_ang: [[4., 0., 0.], [1., 4.2, 0.], [0., 0., 4.5]],
            positions_ang: vec![[0.; 3], [2.5, 2.1, 2.25]],
        };
        let mut rng = Rng(21);
        for copies in [1, 2, 3, 4, 6] {
            let child = (0..32)
                .find_map(|_| ripple(&parent, copies, false, &mut rng))
                .unwrap();
            assert!(valid(&child));
            assert_eq!(child.numbers, [vec![11; copies], vec![17; copies]].concat());
            assert!(!super::super::matching::equivalent(&parent, &child));
            let volume = DMat3::from_cols_array_2d(&child.cell_ang).determinant();
            assert!((volume - 4.0 * 4.2 * 4.5 * copies as f64).abs() < 1e-8);
        }
        let expanded = ripple(&parent, 2, true, &mut rng).unwrap();
        assert_eq!(expanded.numbers, [11, 11, 17, 17]);
        assert!(!super::super::matching::equivalent(&parent, &expanded));
        let a = ripple(&parent, 1, false, &mut Rng(7)).unwrap();
        parent.positions_ang[0] = parent.cell_ang[1];
        let b = ripple(&parent, 1, false, &mut Rng(7)).unwrap();
        assert!(super::super::matching::equivalent(&a, &b));
    }

    #[test]
    fn mutation_and_slice_crossover_preserve_composition() {
        let mut rng = Rng(123);
        let a = Structure {
            numbers: vec![8, 8, 12, 12],
            cell_ang: [[6., 0., 0.], [0., 6., 0.], [0., 0., 6.]],
            positions_ang: vec![[0.; 3], [3., 3., 3.], [3., 0., 0.], [0., 3., 3.]],
        };
        let mut b = a.clone();
        b.cell_ang = [[0., 5., 0.], [-5., 0., 0.], [0., 0., 5.]];
        let mut observed = [false; 3];
        for child in (0..64).filter_map(|_| mutate(&a, &mut rng)) {
            assert!(valid(&child));
            assert_eq!(child.numbers, a.numbers);
            if child.cell_ang != a.cell_ang {
                observed[0] = true;
            } else if child
                .positions_ang
                .iter()
                .all(|p| a.positions_ang.contains(p))
            {
                assert_ne!(child.positions_ang, a.positions_ang);
                observed[1] = true;
            } else {
                observed[2] = true;
            }
        }
        assert_eq!(observed, [true; 3]);
        let child = (0..64).find_map(|_| crossover(&a, &b, &mut rng)).unwrap();
        assert_eq!(child.numbers, a.numbers);
        assert!(valid(&child));
        assert!((5.0..6.0).contains(&child.cell_ang[0][0]));
        b.numbers[0] = 6;
        assert!(crossover(&a, &b, &mut rng).is_none());
    }
}
