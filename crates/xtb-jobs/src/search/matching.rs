//! Compare periodic structures independently of their origins and lattice bases.
use super::Structure;
use glam::{DMat3, DVec3, IVec3};
use reshiki_model::materials3d::reduce_cell_minkowski;

const SITE_TOL: f64 = 0.05; // Å
const LENGTH_TOL: f64 = 0.01;

/// Match sorted search structures, irrespective of which repeat was retained.
pub(super) fn equivalent(a: &Structure, b: &Structure) -> bool {
    let (a, b) = if a.numbers.len() <= b.numbers.len() {
        (a, b)
    } else {
        (b, a)
    };
    let (na, nb) = (a.numbers.len(), b.numbers.len());
    if na == 0 {
        return false;
    }
    fn composition(s: &Structure, scale: usize) -> impl Iterator<Item = (u8, usize)> + '_ {
        s.numbers
            .chunk_by(|a, b| a == b)
            .map(move |group| (group[0], group.len() * scale))
    }
    if !composition(a, nb).eq(composition(b, na)) {
        return false;
    }
    let [va, vb] = [a, b].map(|s| DMat3::from_cols_array_2d(&s.cell_ang).determinant());
    let volume = va.abs() * nb as f64;
    let other = vb.abs() * na as f64;
    if !volume.is_finite()
        || !other.is_finite()
        || va.abs().min(vb.abs()) < 1e-8
        || (volume - other).abs() > 0.02 * volume.min(other)
    {
        return false;
    }
    let orientation = (vb * va).signum();
    if na == nb {
        return lattice_match(a, b, 1, orientation);
    }
    // Two supercells of the same crystal need not be nested, even when
    // their sizes divide. Compare their primitive motifs without expanding
    // either structure to a potentially enormous common repeat.
    if let Some(right) = primitive(b) {
        let reduced = primitive(a);
        let left = reduced.as_ref().unwrap_or(a);
        if left.numbers == right.numbers && lattice_match(left, &right, 1, orientation) {
            return true;
        }
    }
    // A relaxed repeat can fit a smaller reference within SITE_TOL even
    // when opposite displacements break one of its internal translations.
    nb.is_multiple_of(na) && lattice_match(a, b, nb / na, orientation)
}

/// Find the translation subgroup of the decorated cell. A translation
/// must carry an anchor to another site of its species, so start with the
/// rarest element and reject candidates as soon as one site fails.
fn primitive(s: &Structure) -> Option<Structure> {
    let rare = s
        .numbers
        .chunk_by(|a, b| a == b)
        .min_by_key(|row| row.len())?;
    if rare.len() == 1 {
        return None;
    }
    let cell = DMat3::from_cols_array_2d(&reduce_cell_minkowski(s.cell_ang).0);
    let inv = cell.inverse();
    let frac: Vec<_> = s
        .positions_ang
        .iter()
        .map(|&p| (inv * DVec3::from(p)).rem_euclid(DVec3::ONE))
        .collect();
    let n = frac.len();
    let mut anchors = (0..n).filter(|&i| s.numbers[i] == rare[0]);
    let origin = frac[anchors.next()?];
    let mut keep = vec![true; n];
    let mut permutation = Vec::with_capacity(n);
    let mut used = vec![false; n];
    let parent = [IVec3::X, IVec3::Y, IVec3::Z].map(|v| v * n as i32);
    let mut axes = parent;
    let mut translations = Vec::with_capacity(rare.len());
    'candidate: for j in anchors {
        let trial = frac[j] - origin;
        permutation.clear();
        used.fill(false);
        let mut images = IVec3::ZERO;
        for (i, &p) in frac.iter().enumerate() {
            // Anchor and target displacements can add. Recheck the exact
            // translation below at the original site tolerance.
            let Some((k, image)) = frac.iter().enumerate().find_map(|(k, &q)| {
                if used[k] || s.numbers[k] != s.numbers[i] {
                    return None;
                }
                let delta = p + trial - q;
                let image = delta.round();
                ((cell * (delta - image)).length_squared() <= 4. * SITE_TOL * SITE_TOL)
                    .then_some((k, image.as_ivec3()))
            }) else {
                continue 'candidate;
            };
            used[k] = true;
            images += image;
            permutation.push(k);
        }
        // Sum p_i + t = p_perm(i) + image_i over all sites. The positions
        // cancel, giving t exactly in units of 1/n of each lattice vector.
        let t = images.as_dvec3() / n as f64;
        for (i, &k) in permutation.iter().enumerate() {
            let delta = frac[i] + t - frac[k];
            if (cell * (delta - delta.round())).length_squared() > SITE_TOL * SITE_TOL {
                continue 'candidate;
            }
        }
        let v = images.rem_euclid(IVec3::splat(n as i32));
        let axis = (0..3).find(|&k| v[k] != 0)?;
        if v[axis] < axes[axis][axis] {
            axes[axis] = v;
        }
        translations.push(v);
        for (i, &k) in permutation.iter().enumerate() {
            keep[i] &= i <= k;
        }
    }
    let copies = translations.len() + 1;
    if copies == 1 || keep.iter().filter(|&&v| v).count() * copies != n {
        return None;
    }
    // The smallest positive first component, then second with first zero,
    // then third with both zero, give a triangular basis of the subgroup.
    // Check that it spans every translation and the original cell with
    // the correct index. Nearly symmetric cells can give incomplete sets.
    let [x, y, z] = axes;
    if (x.x * y.y * z.z) as usize != n.pow(3) / copies {
        return None;
    }
    for mut v in translations.into_iter().chain(parent) {
        for (k, axis) in axes.iter().enumerate() {
            if v[k] % axis[k] != 0 {
                return None;
            }
            v -= *axis * (v[k] / axis[k]);
        }
    }
    let basis = DMat3::from_cols(x.as_dvec3(), y.as_dvec3(), z.as_dvec3()) * (1. / n as f64);
    let mut result = Structure {
        cell_ang: (cell * basis).to_cols_array_2d(),
        numbers: Vec::with_capacity(n / copies),
        positions_ang: Vec::with_capacity(n / copies),
    };
    for (i, retain) in keep.into_iter().enumerate() {
        if retain {
            result.numbers.push(s.numbers[i]);
            result.positions_ang.push(s.positions_ang[i]);
        }
    }
    Some(result)
}

fn lattice_match(a: &Structure, b: &Structure, copies: usize, orientation: f64) -> bool {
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
    let index = orientation * copies as f64;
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

    fn repeat(copies: usize, shear: f64) -> Structure {
        let a = DVec3::new(3.5, 0., 0.);
        let b = DVec3::new(0.6, 4.1, 0.);
        let c = DVec3::new(-0.2, 0.7, 4.6);
        let cell = DMat3::from_cols(a * copies as f64, b + shear * a, c - shear * a);
        let mut s = Structure {
            numbers: Vec::new(),
            positions_ang: Vec::new(),
            cell_ang: cell.to_cols_array_2d(),
        };
        for (z, site) in [(8, DVec3::ZERO), (46, DVec3::new(1.1, 1.4, 1.6))] {
            for i in 0..copies {
                s.numbers.push(z);
                s.positions_ang.push((site + i as f64 * a).to_array());
            }
        }
        s
    }

    #[test]
    fn two_four_and_six_atoms_match_in_any_retention_order() {
        let cells = [repeat(1, 0.), repeat(2, 1.), repeat(3, -2.)];
        for a in &cells {
            for b in &cells {
                assert!(equivalent(a, b), "{:?} vs {:?}", a.cell_ang, b.cell_ang);
            }
        }
        // No primitive candidate is present. The two supercells are still
        // equivalent after rotation, a change of origin and a basis reversal.
        let mut b = cells[2].clone();
        for [x, y, _] in b.positions_ang.iter_mut().chain(&mut b.cell_ang) {
            (*x, *y) = (-*y, *x);
        }
        b.cell_ang.swap(1, 2);
        for p in &mut b.positions_ang {
            p[1] += 3.7;
        }
        b.positions_ang.swap(0, 2);
        b.positions_ang[4][0] += 0.012;
        assert!(equivalent(&cells[1], &b));
        assert!(equivalent(&b, &cells[1]));
    }

    #[test]
    fn independent_repeat_axes_and_noncyclic_translations() {
        let a = repeat(1, 0.);
        let [x, y, z] = a.cell_ang.map(DVec3::from);
        let square = Structure {
            cell_ang: DMat3::from_cols(2. * x, 2. * y, z).to_cols_array_2d(),
            numbers: vec![8, 8, 8, 8, 46, 46, 46, 46],
            positions_ang: a
                .positions_ang
                .iter()
                .flat_map(|&p| [DVec3::ZERO, x, y, x + y].map(|t| (DVec3::from(p) + t).to_array()))
                .collect(),
        };
        assert!(equivalent(&square, &repeat(3, 2.)));
        assert!(equivalent(&square, &repeat(2, 1.)));
    }

    #[test]
    fn largest_search_cell_matches_without_expanding_to_a_common_repeat() {
        let a = repeat(127, 23.);
        let b = repeat(128, -31.);
        assert!(equivalent(&a, &b));
    }

    #[test]
    fn different_motifs_broken_translations_and_mirror_images_stay_distinct() {
        let a = repeat(2, 1.);
        let mut b = repeat(3, 2.);
        b.positions_ang[4][1] += 0.2;
        assert!(!equivalent(&a, &b));
        for i in [3, 5] {
            b.positions_ang[i][1] += 0.2;
        }
        assert!(!equivalent(&a, &b));
        let mut mirror = repeat(3, 2.);
        for p in mirror.positions_ang.iter_mut().chain(&mut mirror.cell_ang) {
            p[0] = -p[0];
        }
        assert!(!equivalent(&a, &mirror));
        let mut other = repeat(3, 2.);
        other.numbers[2] = 46;
        assert!(!equivalent(&a, &other));
    }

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
