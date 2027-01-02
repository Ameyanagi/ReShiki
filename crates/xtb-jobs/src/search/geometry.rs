//! Fixed-composition proposals. Lattice vectors are rows on disk and columns
//! in glam, so multiplying a fractional column by the matrix gives Å.

use super::{Rng, Structure};
use glam::{DMat3, DVec3};
use reshiki_model::editing::{ELEMENTS, covalent_radius};
use reshiki_model::materials3d::reduce_cell_minkowski;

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
        let cutoff = CONTACT * radius_sum;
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
                        return false;
                    }
                }
            }
        }
        true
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

fn uniform(rng: &mut Rng) -> DVec3 {
    DVec3::new(rng.unit(), rng.unit(), rng.unit())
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
    let shape = match family {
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
        3 => DMat3::IDENTITY,
        _ => {
            let scale = 0.75 + uniform(rng) * 0.5;
            let shear = uniform(rng) - 0.5;
            DMat3::from_cols(
                DVec3::X * scale.x,
                DVec3::new(shear.x, scale.y, 0.),
                DVec3::new(shear.y, shear.z, scale.z),
            )
        }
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
