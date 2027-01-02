//! Complete periodic image pairs for row-vector lattices.
#![forbid(unsafe_code)]

// Bound the whole computation on pathological inputs. A successful graph always
// contains the complete neighbor list, even for atoms with many periodic images.
const MAX_PAIRS: usize = 2_097_152;
const MAX_WORK: usize = 64_000_000;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Rows of the inverse transpose, without the reciprocal-space 2π factor.
/// Dot a Cartesian vector with each row to get its fractional coordinates.
pub fn dual_basis(cell: [[f64; 3]; 3]) -> Result<[[f64; 3]; 3], String> {
    let mut dual = [[0.; 3]; 3];
    for k in 0..3 {
        let [x, y, z] = cell[(k + 1) % 3];
        let [u, v, w] = cell[(k + 2) % 3];
        dual[k] = [y * w - z * v, z * u - x * w, x * v - y * u];
    }
    let volume = dot(cell[0], dual[0]);
    if volume == 0.0 || !volume.is_finite() {
        return Err("expected a finite, nonsingular periodic cell".into());
    }
    Ok(dual.map(|row| row.map(|x| x / volume)))
}

/// Visit each undirected bond strictly within `cutoff` once, including
/// self-images. `delta` points from site `i` to an image of `j` in Cartesian
/// coordinates. Indices need not be ordered. Keep all images of the same pair.
/// Positions, lattice rows and cutoff must use the same length unit.
///
/// Discard partial output on error. Work and pair counts are bounded even
/// for a singular, heavily skewed or excessively dense cell.
pub fn for_each_pair(
    positions: &[[f64; 3]],
    cell: [[f64; 3]; 3],
    cutoff: f64,
    mut emit: impl FnMut(usize, usize, [f64; 3]),
) -> Result<(), String> {
    if !cutoff.is_finite() || cutoff <= 0. {
        return Err("expected a finite positive neighbor cutoff".into());
    }
    let n = positions.len();
    if n > 1_000_000 {
        return Err("too many atoms for the periodic graph".into());
    }

    // Project onto each face normal. A vector shorter than the cutoff
    // spans at most cutoff * |dual[k]| in fractional coordinate k.
    let dual = dual_basis(cell)?;
    let reach = dual.map(|r| (cutoff + 1e-9) * dot(r, r).sqrt());
    if reach.iter().any(|x| !x.is_finite() || *x > MAX_WORK as f64) {
        return Err("invalid or excessively thin periodic cell".into());
    }

    // Bins are at least one cutoff wide, except for axes where the
    // whole cell is narrower. Limit storage also for sparse vacuum cells.
    let mut bins = reach.map(|r| ((1.0 / r) as usize).clamp(1, n.max(1)));
    while bins.iter().copied().fold(1usize, usize::saturating_mul) > 4 * n.max(1) {
        let k = (0..3).max_by_key(|&k| bins[k]).unwrap();
        bins[k] /= 2;
    }
    let dims = bins.map(|b| b as i32);
    let index = |[x, y, z]: [i32; 3]| ((x * dims[1] + y) * dims[2] + z) as usize;
    let [rx, ry, rz] = reach.map(|r| r.ceil() as i32);
    let mut work = n;
    for r in [rx, ry, rz] {
        work = work.saturating_mul(2 * r as usize + 1);
    }
    if work > MAX_WORK {
        return Err("too many periodic images to search".into());
    }

    let mut buckets = vec![Vec::new(); bins.iter().product()];
    let mut origins = Vec::with_capacity(n);
    for (i, &p) in positions.iter().enumerate() {
        let frac = dual.map(|d| dot(p, d));
        if frac.iter().any(|f| !f.is_finite()) {
            return Err("invalid Cartesian or fractional coordinates".into());
        }
        let origin = frac.map(f64::floor);
        let bin = std::array::from_fn(|k| {
            (((frac[k] - origin[k]) * bins[k] as f64) as i32).min(dims[k] - 1)
        });
        origins.push(origin);
        buckets[index(bin)].push(i);
    }

    // Visit only the positive half of the infinite bin stencil. Different
    // offsets may reach the same bucket with different lattice shifts.
    let mut pair_count = 0;
    for (b, centers) in buckets.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
        let b = b as i32;
        let [x, y, z] = [b / dims[2] / dims[1], b / dims[2] % dims[1], b % dims[2]];
        for dx in 0..=rx {
            for dy in -ry..=ry {
                for dz in -rz..=rz {
                    if [dx, dy, dz] < [0; 3] {
                        continue;
                    }
                    let target = [x + dx, y + dy, z + dz];
                    let bin = std::array::from_fn(|k| target[k].rem_euclid(dims[k]));
                    let neighbors = &buckets[index(bin)];
                    work = work.saturating_add(centers.len().saturating_mul(neighbors.len()));
                    if work > MAX_WORK {
                        return Err("periodic neighbor search exceeds the work limit".into());
                    }
                    let shift: [f64; 3] =
                        std::array::from_fn(|k| target[k].div_euclid(dims[k]) as f64);
                    for &i in centers {
                        for &j in neighbors {
                            if [dx, dy, dz] == [0; 3] && j <= i {
                                continue;
                            }
                            // Retain the original Cartesian positions for
                            // the strict cutoff test, even across a face.
                            let [a, b, c]: [f64; 3] =
                                std::array::from_fn(|k| (origins[i][k] - origins[j][k]) + shift[k]);
                            let v = std::array::from_fn(|k| {
                                (positions[j][k] - positions[i][k])
                                    + (a * cell[0][k] + b * cell[1][k] + c * cell[2][k])
                            });
                            if dot(v, v) < cutoff * cutoff {
                                if pair_count == MAX_PAIRS {
                                    return Err(
                                        "periodic neighbor graph exceeds the memory limit".into()
                                    );
                                }
                                emit(i, j, v);
                                pair_count += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_explicit_images_for_unwrapped_sites_and_skew_rows() {
        let cell = [[3.5, 0., 0.], [1.5, 2.5, 0.], [-1., 1.25, 4.]];
        let sites = [[-3.25, 0., 0.], [1., 2., 0.25], [2.5, 1.25, 4.]];
        for radius in [1.1, 2.5, 4.5, 6.3] {
            let mut actual = Vec::new();
            for_each_pair(&sites, cell, radius, |i, j, v| {
                actual.push((i, j, v));
                actual.push((j, i, v.map(|x| -x)));
            })
            .unwrap();
            let mut expected = Vec::new();
            for (i, a) in sites.iter().enumerate() {
                for (j, b) in sites.iter().enumerate() {
                    for x in -6..=6 {
                        for y in -6..=6 {
                            for z in -6..=6 {
                                if i == j && [x, y, z] == [0; 3] {
                                    continue;
                                }
                                let v = std::array::from_fn(|k| {
                                    b[k] - a[k]
                                        + f64::from(x) * cell[0][k]
                                        + f64::from(y) * cell[1][k]
                                        + f64::from(z) * cell[2][k]
                                });
                                if dot(v, v) < radius * radius {
                                    expected.push((i, j, v));
                                }
                            }
                        }
                    }
                }
            }
            // Dyadic inputs make this comparison exact.
            actual.sort_by(|a, b| a.partial_cmp(b).unwrap());
            expected.sort_by(|a, b| a.partial_cmp(b).unwrap());
            assert_eq!(actual, expected, "cutoff {radius}");
        }
    }

    #[test]
    fn invalid_cutoff_emits_nothing() {
        for radius in [0., -1., f64::NAN, f64::INFINITY] {
            assert!(for_each_pair(&[], [[0.; 3]; 3], radius, |_, _, _| unreachable!()).is_err());
        }
    }
}
