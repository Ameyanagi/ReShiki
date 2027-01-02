//! Compare periodic structures independently of their origins and lattice bases.
use super::Structure;
use glam::{DMat3, DVec3, IVec3};
use reshiki_model::materials3d::reduce_cell_minkowski;

const SITE_TOL: f64 = 0.05; // Å
const LENGTH_TOL: f64 = 0.01;

/// Look for a rotated copy of the smaller structure, possibly repeated an
/// integer number of times. A lattice match alone doesn't establish equality.
pub(super) fn equivalent(a: &Structure, b: &Structure) -> bool {
    let (a, b) = if a.numbers.len() <= b.numbers.len() {
        (a, b)
    } else {
        (b, a)
    };
    if a.numbers.is_empty() || !b.numbers.len().is_multiple_of(a.numbers.len()) {
        return false;
    }
    let copies = b.numbers.len() / a.numbers.len();
    if !a
        .numbers
        .iter()
        .flat_map(|z| std::iter::repeat_n(z, copies))
        .eq(&b.numbers)
    {
        return false;
    }
    let [va, vb] = [a, b].map(|s| DMat3::from_cols_array_2d(&s.cell_ang).determinant());
    let volume = va.abs() * copies as f64;
    let other = vb.abs();
    if !volume.is_finite()
        || !other.is_finite()
        || volume.min(other) < 1e-8
        || (volume - other).abs() > 0.02 * volume.min(other)
    {
        return false;
    }

    // Express each reduced vector of the larger cell as an integer combination
    // of the smaller basis. Reciprocal lengths bound the coefficients. Cap
    // them in very elongated cells: the larger lattice contains copies * small.
    let [small, large] =
        [a, b].map(|s| DMat3::from_cols_array_2d(&reduce_cell_minkowski(s.cell_ang).0));
    let inv = small.inverse();
    let mut choices = [const { Vec::new() }; 3];
    for (i, vectors) in choices.iter_mut().enumerate() {
        let length = large.col(i).length();
        let max = length * (1. + LENGTH_TOL);
        let primitive = small.col(i).length();
        if max < primitive || length * (1. - LENGTH_TOL) > primitive * copies as f64 {
            return false;
        }
        let [x, y, z] =
            [0, 1, 2].map(|j| (inv.row(j).length() * max).min(2. * copies as f64) as i32);
        for h in -x..=x {
            for k in -y..=y {
                for l in -z..=z {
                    let m = IVec3::new(h, k, l).as_dvec3();
                    let v = small * m;
                    let distance = v.length();
                    if (distance - length).abs() <= LENGTH_TOL * length {
                        vectors.push((m, v / distance));
                    }
                }
            }
        }
        if vectors.is_empty() {
            return false;
        }
    }
    let [l, m, n] = [0, 1, 2].map(|i| large.col(i).normalize());
    let index = (vb * va).signum() * copies as f64;
    for &(x, u) in &choices[0] {
        for &(y, v) in &choices[1] {
            if (u.dot(v) - l.dot(m)).abs() > 0.01 {
                continue;
            }
            for &(z, w) in &choices[2] {
                let basis = DMat3::from_cols(x, y, z);
                // Keep the physical rotation proper even for a left-handed input.
                if basis.determinant() == index
                    && (u.dot(w) - l.dot(n)).abs() <= 0.01
                    && (v.dot(w) - m.dot(n)).abs() <= 0.01
                    && sites_match(a, b, small, basis, large.inverse(), copies)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn sites_match(
    a: &Structure,
    b: &Structure,
    small: DMat3,
    basis: DMat3,
    large_inv: DMat3,
    copies: usize,
) -> bool {
    let fractional = |s: &Structure, inv: DMat3| {
        s.positions_ang
            .iter()
            .map(|&p| inv * DVec3::from(p))
            .collect::<Vec<_>>()
    };
    let left = fractional(a, small.inverse());
    let right = fractional(b, basis * large_inv);
    // Validated structures have no overlapping sites and face spacings of
    // at least 0.5 Å. At 0.05 Å only the rounded translation can match.
    // Integer translations t and t' label the same image iff basis^-1 (t-t')
    // is integral. Scale by the index so image comparisons are exact.
    let image_map = basis.inverse() * copies as f64;
    let mut used = Vec::with_capacity(right.len());
    for (&anchor, &z) in left.iter().zip(&a.numbers) {
        if z != b.numbers[0] {
            continue;
        }
        let offset = anchor - right[0];
        used.clear();
        for (&p, &element) in right.iter().zip(&b.numbers) {
            let Some((i, shift)) = left.iter().enumerate().find_map(|(i, &q)| {
                if a.numbers[i] != element {
                    return None;
                }
                let delta = p + offset - q;
                let shift = delta.round();
                ((small * (delta - shift)).length_squared() <= SITE_TOL * SITE_TOL)
                    .then_some((i, shift))
            }) else {
                break;
            };
            let image = (image_map * shift)
                .round()
                .as_ivec3()
                .rem_euclid(IVec3::splat(copies as i32));
            if used.contains(&(i, image)) {
                break;
            }
            used.push((i, image));
        }
        if used.len() == right.len() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_rebased_wrapped_and_permuted() {
        let a = Structure {
            numbers: vec![6, 6, 8],
            cell_ang: [[3., 0., 0.], [0., 4., 0.], [0., 0., 5.]],
            positions_ang: vec![[0., 0., 0.], [1., 1., 0.], [1., 2., 2.]],
        };
        // Rotate 90° about z, shear the lattice basis, and shift by (1, 1, 1).
        let mut b = Structure {
            numbers: a.numbers.clone(),
            cell_ang: [[0., 3., 0.], [-4., 30., 0.], [0., 0., 5.01]],
            positions_ang: vec![[0., 2., 1.], [1., 1., 1.], [3.01, 2., 3.]],
        };
        assert!(equivalent(&a, &b));
        b.positions_ang[2][0] += 0.4;
        assert!(!equivalent(&a, &b));
    }

    #[test]
    fn non_diagonal_supercell_requires_each_image_once() {
        let a = Structure {
            numbers: vec![11, 17],
            cell_ang: [[3., 0., 0.], [0., 3., 0.], [0., 0., 3.]],
            positions_ang: vec![[0.; 3], [1.5; 3]],
        };
        let mut b = Structure {
            numbers: vec![11, 11, 17, 17],
            cell_ang: [[3., 3., 0.], [-3., 3., 0.], [0., 0., 3.]],
            positions_ang: vec![[0.; 3], [3., 0., 0.], [1.5; 3], [1.5, 4.5, 1.5]],
        };
        assert!(equivalent(&b, &a));
        b.positions_ang[3] = [4.5, 4.5, 1.5];
        assert!(!equivalent(&a, &b));
    }
}
