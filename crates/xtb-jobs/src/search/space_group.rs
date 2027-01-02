//! Sample primitive space-group orbits without prescribing structures.
//! Probe two rational grids for special positions, then vary the parameters
//! allowed by each site's stabilizer. This is not an exhaustive Wyckoff list.

use super::{Cell, DMat3, DVec3, Rng, Structure, uniform};
use std::sync::OnceLock;

// Primitive basis columns in sixths, followed by rotations (column-major)
// and translations in 24ths. See scripts/crystal_search/generate_space_groups.py.
static TABLE: [([i8; 9], &[[i8; 12]]); 230] = include!("space_groups.in");

struct Operation {
    rotation: DMat3,
    shift24: DVec3,
}

struct Orbit {
    site: DVec3,
    projector: DMat3,
    // One operation per distinct image. Primitive groups have at most 48.
    images: u64,
}

impl Orbit {
    fn size(&self) -> usize {
        self.images.count_ones() as usize
    }
}

struct Group {
    basis: DMat3,
    operations: Vec<Operation>,
    orbits: Vec<Orbit>,
}

fn group(number: u16) -> &'static Group {
    static CACHE: [OnceLock<Group>; 230] = [const { OnceLock::new() }; 230];
    let index = usize::from(number - 1);
    CACHE[index].get_or_init(|| {
        let (basis, raw) = TABLE[index];
        let operations: Vec<_> = raw
            .iter()
            .map(|op| {
                let values = op.map(f64::from);
                Operation {
                    rotation: DMat3::from_cols_slice(&values),
                    shift24: DVec3::from_slice(&values[9..]),
                }
            })
            .collect();

        // Grid coordinates and their images are exact integers in [0, 24).
        // Mark the whole orbit so the two probes never duplicate a fixed site.
        let key = |p: DVec3| (576. * p.x + 24. * p.y + p.z) as usize;
        let mut visited = [false; 24 * 24 * 24];
        let mut orbits = Vec::new();
        for d in [6, 8] {
            for k in 0..d * d * d {
                let p = DVec3::new((k % d) as f64, (k / d % d) as f64, (k / d / d) as f64)
                    * (24 / d) as f64;
                if visited[key(p)] {
                    continue;
                }
                let mut images = 0;
                let mut stabilizer = DMat3::ZERO;
                let mut order = 0;
                for (i, op) in operations.iter().enumerate() {
                    let q = (op.rotation * p + op.shift24).rem_euclid(DVec3::splat(24.));
                    if !visited[key(q)] {
                        visited[key(q)] = true;
                        images |= 1 << i;
                    }
                    if q == p {
                        stabilizer += op.rotation;
                        order += 1;
                    }
                }
                // Every stabilizer operation fixes this projected displacement,
                // so the same image representatives remain valid after jitter.
                orbits.push(Orbit {
                    site: p / 24.,
                    projector: stabilizer * (1. / order as f64),
                    images,
                });
            }
        }
        orbits.sort_by_key(Orbit::size);
        Group {
            basis: DMat3::from_cols_array(&basis.map(f64::from)) * (1. / 6.),
            operations,
            orbits,
        }
    })
}

impl Group {
    fn lattice(&self, rng: &mut Rng, volume: f64) -> DMat3 {
        let mut axes = DMat3::from_diagonal(0.7 + uniform(rng) * 0.65);
        axes.y_axis.x = 0.7 * rng.unit() - 0.35;
        axes.z_axis.x = 0.7 * rng.unit() - 0.35;
        axes.z_axis.y = 0.7 * rng.unit() - 0.35;
        // Group-average the metric in the primitive basis so Rᵀ G R = G.
        let primitive = axes * self.basis;
        let mut metric = DMat3::ZERO;
        for op in &self.operations {
            let image = primitive * op.rotation;
            metric += image.transpose() * image;
        }
        metric *= 1. / self.operations.len() as f64;

        // Upper triangular Cholesky factor, with lattice vectors as columns.
        let a = metric.x_axis.x.sqrt();
        let bx = metric.y_axis.x / a;
        let by = (metric.y_axis.y - bx * bx).sqrt();
        let cx = metric.z_axis.x / a;
        let cy = (metric.z_axis.y - bx * cx) / by;
        let cz = (metric.z_axis.z - cx * cx - cy * cy).sqrt();
        let cell = DMat3::from_cols(DVec3::X * a, DVec3::new(bx, by, 0.), DVec3::new(cx, cy, cz));
        cell * (volume / cell.determinant()).cbrt()
    }
}

// Counts reachable using only orbits with free parameters cost nothing.
// Otherwise spend one fixed orbit and check all remaining species jointly.
// The 230 groups have at most eight such sites and 48 operations each.
fn can_fill(
    mut left: usize,
    mut rest: &[(usize, usize)],
    reusable: &[bool],
    mut fixed: [u8; 49],
) -> bool {
    while reusable[left] {
        let Some((&(count, _), tail)) = rest.split_first() else {
            return true;
        };
        left = count;
        rest = tail;
    }
    for size in 1..=left.min(48) {
        if fixed[size] > 0 {
            fixed[size] -= 1;
            if can_fill(left - size, rest, reusable, fixed) {
                return true;
            }
            fixed[size] += 1;
        }
    }
    false
}

pub(super) fn propose(numbers: &[u8], radii: &[f64], rng: &mut Rng) -> Option<(Structure, u16)> {
    // Reserve the scarce low-multiplicity sites for smaller species counts.
    let mut species = Vec::new();
    let mut offset = 0;
    for atoms in numbers.chunk_by(|a, b| a == b) {
        species.push((atoms.len(), offset));
        offset += atoms.len();
    }
    species.sort_unstable();
    let largest = species.last()?.0;
    let nominal: f64 = radii.iter().map(|r| (2. * r).powi(3).max(6.5)).sum();
    let mut positions_ang = vec![[0.; 3]; numbers.len()];
    let mut placed = Vec::with_capacity(numbers.len());
    let mut groups = std::array::from_fn::<_, 229, _>(|i| i as u16 + 2);
    // Draw without replacement. The caller can fall back to random packing.
    'groups: for i in 0..20 {
        let j = i + rng.index(groups.len() - i);
        groups.swap(i, j);
        let number = groups[i];
        let group = group(number);
        let mut reusable = vec![false; largest + 1];
        reusable[0] = true;
        let mut fixed = [0; 49];
        let mut available = Vec::new();
        for orbits in group.orbits.chunk_by(|a, b| a.size() == b.size()) {
            let size = orbits[0].size();
            if size > largest {
                break;
            }
            // A reusable orbit of the same size removes the capacity limit.
            if orbits.iter().any(|o| o.projector != DMat3::ZERO) {
                for k in size..=largest {
                    reusable[k] |= reusable[k - size];
                }
            } else {
                fixed[size] = orbits.len() as u8;
            }
            available.push((size, orbits.iter().collect::<Vec<_>>()));
        }
        if !can_fill(0, &species, &reusable, fixed) {
            continue;
        }

        let volume = nominal * (0.8 + 0.65 * rng.unit());
        let Some(cell) = Cell::new(group.lattice(rng, volume), radii) else {
            continue;
        };
        let mut choices = Vec::new();
        placed.clear();
        for (i, &(count, start)) in species.iter().enumerate() {
            let radius = radii[start];
            let mut left = count;
            'place: while left > 0 {
                choices.clear();
                for (k, &(size, ref sites)) in available.iter().enumerate() {
                    if size > left || sites.is_empty() {
                        continue;
                    }
                    let mut after = fixed;
                    after[size] = after[size].saturating_sub(1);
                    if can_fill(left - size, &species[i + 1..], &reusable, after) {
                        choices.push((k, after));
                    }
                }
                let Some(&largest) = choices.last() else {
                    continue 'groups;
                };
                let before = placed.len();
                for _ in 0..8 {
                    // Sample multiplicities before sites. A large number of
                    // general-position probes should not drown out small orbits.
                    let (k, after) = if rng.unit() < 0.7 {
                        largest
                    } else {
                        choices[rng.index(choices.len())]
                    };
                    let sites = &mut available[k].1;
                    let index = rng.index(sites.len());
                    let orbit = sites[index];
                    let site = orbit.site + orbit.projector * (uniform(rng) - 0.5);
                    let mut images = orbit.images;
                    while images != 0 {
                        let op = &group.operations[images.trailing_zeros() as usize];
                        images &= images - 1;
                        let p = (op.rotation * site + op.shift24 / 24.).rem_euclid(DVec3::ONE);
                        if !cell.fits(p, radius, &placed) {
                            break;
                        }
                        positions_ang[start + count - left + (placed.len() - before)] =
                            (cell.matrix * p).to_array();
                        placed.push((p, radius));
                    }
                    if placed.len() == before + orbit.size() {
                        left -= orbit.size();
                        fixed = after;
                        if orbit.projector == DMat3::ZERO {
                            sites.swap_remove(index);
                        }
                        continue 'place;
                    }
                    placed.truncate(before);
                }
                continue 'groups;
            }
        }
        return Some((
            Structure {
                numbers: numbers.to_vec(),
                cell_ang: cell.matrix.to_cols_array_2d(),
                positions_ang,
            },
            number,
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{space_group_seed, tests::invariant, valid};
    use super::*;

    #[test]
    fn primitive_operations_are_closed_and_preserve_the_metric() {
        let mut rng = Rng(51);
        for number in 1..=230 {
            let g = group(number);
            let cell = g.lattice(&mut rng, 123.);
            assert!((cell.determinant() - 123.).abs() < 1e-9);
            let metric = cell.transpose() * cell;
            for op in &g.operations {
                let rotated = op.rotation.transpose() * metric * op.rotation;
                assert!(rotated.abs_diff_eq(metric, 1e-9), "group {number}");
                for other in &g.operations {
                    let rotation = op.rotation * other.rotation;
                    let shift =
                        (op.rotation * other.shift24 + op.shift24).rem_euclid(DVec3::splat(24.));
                    assert!(
                        g.operations
                            .iter()
                            .any(|x| x.rotation == rotation && x.shift24 == shift),
                        "group {number}"
                    );
                }
            }
        }
    }

    #[test]
    fn centering_copies_do_not_inflate_primitive_multiplicities() {
        // A, C, R, F and I centering and a primitive screw group.
        for (number, copies, min) in [
            (38, 2, 1),
            (5, 2, 1),
            (166, 3, 1),
            (225, 4, 1),
            (227, 4, 2),
            (229, 2, 1),
            (194, 1, 2),
        ] {
            let g = group(number);
            assert!((g.basis.determinant() * copies as f64 - 1.).abs() < 1e-9);
            assert_eq!(g.orbits[0].size(), min, "group {number}");
        }
    }

    #[test]
    fn sampled_orbits_preserve_species_and_allow_continuous_sites() {
        let mut rng = Rng(73);
        assert!(space_group_seed(&[], &mut rng).is_none());
        let mut groups = std::collections::BTreeSet::new();
        let mut free = false;
        for numbers in [
            vec![6],
            vec![6, 6, 14],
            vec![6, 8, 8, 14],
            [vec![6; 4], vec![8; 8], vec![14; 4]].concat(),
            vec![14; 32],
        ] {
            let mut accepted = 0;
            for _ in 0..16 {
                let Some((s, number)) = space_group_seed(&numbers, &mut rng) else {
                    continue;
                };
                accepted += 1;
                groups.insert(number);
                assert_eq!(s.numbers, numbers);
                assert!(valid(&s));
                for op in &group(number).operations {
                    assert!(
                        invariant(&s, |p| op.rotation * p + op.shift24 / 24.),
                        "group {number}"
                    );
                }
                let inv = DMat3::from_cols_array_2d(&s.cell_ang).inverse();
                free |= s.positions_ang.iter().any(|&p| {
                    let probe = inv * DVec3::from_array(p) * 24.;
                    !probe.abs_diff_eq(probe.round(), 1e-8)
                });
            }
            assert!(
                accepted > 8,
                "only {accepted} starts for {} atoms",
                numbers.len()
            );
        }
        assert!(free);
        assert!(groups.len() > 20);
    }

    #[test]
    fn seeded_generation_is_reproducible_up_to_the_atom_limit() {
        let numbers = [6; 256];
        let generate = || {
            let mut rng = Rng(97);
            (0..16)
                .find_map(|_| space_group_seed(&numbers, &mut rng))
                .unwrap()
        };
        let (a, group_a) = generate();
        let (b, group_b) = generate();
        assert_eq!(group_a, group_b);
        assert_eq!(a.numbers, numbers);
        assert_eq!(a.cell_ang, b.cell_ang);
        assert_eq!(a.positions_ang, b.positions_ang);
        assert!(valid(&a));
    }

    #[test]
    fn fixed_sites_are_shared_across_species_and_spent_once() {
        // Group 225 has two singletons, one fixed pair and no smaller
        // reusable orbit. Reserving either singleton rules out [1,1,2].
        let mut fixed = [0; 49];
        let mut reusable = [false; 3];
        reusable[0] = true;
        for orbit in group(225).orbits.iter().filter(|o| o.size() <= 2) {
            assert_eq!(orbit.projector, DMat3::ZERO);
            fixed[orbit.size()] += 1;
        }
        assert!(can_fill(1, &[(1, 1), (2, 2)], &reusable, fixed));
        assert!(!can_fill(1, &[(1, 1), (1, 2)], &reusable, fixed));
        fixed[1] -= 1;
        assert!(!can_fill(1, &[(1, 1), (2, 2)], &reusable, fixed));
        fixed[2] -= 1;
        assert!(!can_fill(2, &[], &reusable, fixed));
    }

    #[test]
    fn general_probes_do_not_crowd_out_special_orbit_sizes() {
        // In group 2 the last two atoms can form one inversion pair
        // or occupy two separate inversion centres. Count both outcomes.
        let mut together = 0;
        let mut separate = 0;
        for seed in 0..2048 {
            let Some((s, 2)) = space_group_seed(&[6, 8, 14, 14], &mut Rng(seed)) else {
                continue;
            };
            let inv = DMat3::from_cols_array_2d(&s.cell_ang).inverse();
            let twice = 2. * (inv * DVec3::from_array(s.positions_ang[2]));
            if twice.abs_diff_eq(twice.round(), 1e-8) {
                separate += 1;
            } else {
                together += 1;
            }
        }
        assert!(
            together >= 5 && separate >= 5,
            "{together} pairs, {separate} split"
        );
    }
}
