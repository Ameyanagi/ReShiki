//! Candidate normals are independent of lab axes. A mirror either exchanges a
//! pair of identical nuclei (their difference is normal) or fixes a planar molecule.
use glam::DVec3;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mirror {
    /// Unit normal in the Cartesian frame. The plane passes through the nuclear centroid.
    pub normal: [f64; 3],
    pub permutation: Vec<usize>,
}

fn centroid(points: &[[f64; 3]]) -> DVec3 {
    points.iter().copied().map(DVec3::from).sum::<DVec3>() / points.len() as f64
}

impl Mirror {
    /// Match reflected nuclei by atomic number and isotope, requiring an involution.
    pub fn fit(
        normal: [f64; 3],
        numbers: &[u8],
        isotopes: &[u16],
        xyz: &[[f64; 3]],
        tolerance: f64,
    ) -> Option<Self> {
        if xyz.is_empty()
            || xyz.len() != numbers.len()
            || !tolerance.is_finite()
            || tolerance < 0.
            || xyz.iter().flatten().any(|x| !x.is_finite())
            || (!isotopes.is_empty() && isotopes.len() != xyz.len())
        {
            return None;
        }
        let normal = DVec3::from(normal).try_normalize()?;
        let center = centroid(xyz);
        let mut permutation = Vec::with_capacity(xyz.len());
        for (i, &p) in xyz.iter().enumerate() {
            let p = DVec3::from(p);
            let reflected = p - 2. * normal * normal.dot(p - center);
            let (j, distance) = xyz
                .iter()
                .enumerate()
                .filter(|(j, _)| numbers[*j] == numbers[i] && isotopes.get(*j) == isotopes.get(i))
                .map(|(j, &q)| (j, reflected.distance(DVec3::from(q))))
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            if distance > tolerance {
                return None;
            }
            permutation.push(j);
        }
        permutation
            .iter()
            .enumerate()
            .all(|(i, &j)| permutation[j] == i)
            .then(|| Self {
                normal: normal.to_array(),
                permutation,
            })
    }

    /// Project a geometry onto this mirror by averaging corresponding atom positions.
    pub fn project(&self, xyz: &mut [[f64; 3]]) {
        let center = centroid(xyz);
        let n = DVec3::from(self.normal);
        for (i, &j) in self.permutation.iter().enumerate() {
            if i > j {
                continue;
            }
            let a = DVec3::from(xyz[i]);
            let b = DVec3::from(xyz[j]);
            let reflect = |p: DVec3| p - 2. * n * n.dot(p - center);
            let mean = (a + reflect(b)) * 0.5;
            xyz[i] = mean.to_array();
            xyz[j] = reflect(mean).to_array();
        }
    }

    pub(super) fn retained(&self, xyz: &[[f64; 3]], tolerance: f64) -> bool {
        let center = centroid(xyz);
        let n = DVec3::from(self.normal);
        self.permutation.iter().enumerate().all(|(i, &j)| {
            let p = DVec3::from(xyz[i]);
            (p - 2. * n * n.dot(p - center)).distance(DVec3::from(xyz[j])) <= tolerance
        })
    }
}

pub(super) fn candidates(
    numbers: &[u8],
    isotopes: &[u16],
    xyz: &[[f64; 3]],
    end: &[[f64; 3]],
    tol: f64,
) -> Vec<Mirror> {
    let mut mirrors: Vec<Mirror> = Vec::new();
    let mut add = |n: DVec3| {
        if let Some(n) = n.try_normalize()
            && !mirrors
                .iter()
                .any(|m| DVec3::from(m.normal).dot(n).abs() > 1. - 1e-10)
            && let Some(m) = Mirror::fit(n.to_array(), numbers, isotopes, xyz, tol)
        {
            mirrors.push(m);
        }
    };
    for (i, &a) in xyz.iter().enumerate() {
        for (j, &b) in xyz[..i].iter().enumerate() {
            if numbers[i] == numbers[j] && isotopes.get(i) == isotopes.get(j) {
                add(DVec3::from(a) - DVec3::from(b));
            }
        }
    }
    // A plane that fixes every nucleus has no exchanged pair to identify
    // its normal. Both centered endpoints span the rigid interpolation.
    let directions = [xyz, end].into_iter().flat_map(|frame| {
        let c = centroid(frame);
        frame.iter().map(move |&p| DVec3::from(p) - c)
    });
    if let Some(axis) = directions
        .clone()
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .and_then(|v| v.try_normalize())
    {
        let n = directions
            .map(|v| axis.cross(v))
            .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
            .unwrap();
        if n.length() > tol {
            add(n);
        } else {
            // A linear path has infinitely many axial planes. Return two orthogonal representatives.
            let u = axis.any_orthonormal_vector();
            add(u);
            add(axis.cross(u));
        }
    }
    mirrors
}
