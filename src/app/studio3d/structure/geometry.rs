//! Internal coordinates, stereochemistry and molecular symmetry.
use super::{
    CoordMoveMode, InternalConstraint, Structure, add3, bfs_component, cross3, dot3, len3,
    rotate_around_axis, scale3, sub3,
};

type MatchedOp = (SymmetryOp, Vec<usize>);
type SymmetrySite<'a> = ((&'a str, Option<u16>), [f64; 3]);

#[derive(Clone, Copy)]
enum SymmetryOp {
    Signs([f64; 3]),
    Rotation([f64; 3], usize),
    Mirror([f64; 3]),
}

impl SymmetryOp {
    fn order(self) -> usize {
        match self {
            Self::Rotation(_, n) => n,
            _ => 2,
        }
    }

    fn apply(self, p: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Signs([x, y, z]) => [x * p[0], y * p[1], z * p[2]],
            Self::Rotation(axis, n) => {
                rotate_around_axis(p, axis, std::f64::consts::TAU / n as f64)
            }
            Self::Mirror(normal) => sub3(p, scale3(normal, 2. * dot3(normal, p))),
        }
    }
}

fn symmetry_projection(sites: &[SymmetrySite<'_>], ops: &[MatchedOp]) -> Vec<[f64; 3]> {
    let mut coords: Vec<_> = sites.iter().map(|&(_, p)| p).collect();
    for (op, next) in ops {
        // Accumulate each transformed copy at its destination. Include
        // all powers of the generator, even for sites on the axis.
        let mut sums = vec![[0.; 3]; coords.len()];
        for (mut i, mut p) in coords.iter().copied().enumerate() {
            for _ in 0..op.order() {
                let Some((sum, &j)) = sums.get_mut(i).zip(next.get(i)) else {
                    break;
                };
                *sum = add3(*sum, p);
                i = j;
                p = op.apply(p);
            }
        }
        for (p, sum) in coords.iter_mut().zip(sums) {
            *p = scale3(sum, 1. / op.order() as f64);
        }
    }
    coords
}

struct SymmetrySearch<'a> {
    sites: &'a [SymmetrySite<'a>],
    by_x: &'a [(usize, SymmetrySite<'a>)],
    tol: f64,
}

impl<'a> SymmetrySearch<'a> {
    fn matched(&self, op: SymmetryOp) -> Option<MatchedOp> {
        let sites = self.sites;
        let tol = self.tol;
        let mut next = Vec::with_capacity(sites.len());
        for &(nucleus, p) in sites {
            let q = op.apply(p);
            // Restrict nearest-site searches to a slab through the image.
            let start = self
                .by_x
                .partition_point(|(_, (_, [x, ..]))| *x < q[0] - tol);
            let (j, _) = self
                .by_x
                .get(start..)?
                .iter()
                .take_while(|(_, (_, [x, ..]))| *x <= q[0] + tol)
                .filter(|(_, (other, [_, y, _]))| (*y - q[1]).abs() <= tol && *other == nucleus)
                .map(|&(j, (_, p))| (j, len3(sub3(p, q))))
                .filter(|&(_, d)| d <= tol)
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            next.push(j);
        }
        // A full cycle must return every atom to itself. This also rules
        // out two sites mapping to the same nearest neighbour.
        (0..sites.len())
            .all(|i| (0..op.order()).try_fold(i, |j, _| next.get(j).copied()) == Some(i))
            .then_some((op, next))
    }

    fn spherical_top(&self) -> Option<(&'static str, Vec<MatchedOp>)> {
        // Polyhedral groups have equal mean square extent along all axes.
        let mut extent = [0.; 3];
        for &(_, [x, y, z]) in self.sites {
            extent = add3(extent, [x * x, y * y, z * z]);
        }
        let mut rms = extent.map(|s| (s / self.sites.len() as f64).sqrt());
        rms.sort_by(f64::total_cmp);
        let spread = rms[2] - rms[0];
        if self.sites.len() < 4 || rms[0] <= self.tol / 2. || spread > self.tol {
            return None;
        }
        let fit = |tol: f64, target: f64, allow_dihedral: bool| {
            let search = Self { tol, ..*self };
            let inversion = Self {
                tol: tol.min(target),
                ..*self
            }
            .matched(SymmetryOp::Signs([-1.; 3]));
            search.spherical_axes(inversion, target, allow_dihedral)
        };
        // Reserve the fast path for the precision at which Symmetrize
        // leaves coordinates untouched. Then allow for two XYZ sites
        // rounded to 0.001 Å, which can disagree by sqrt(3) * 0.001 Å.
        let tight = (self.tol / 10.).min(1e-10);
        let close = 0.002;
        let exact = (spread <= tight)
            .then(|| fit(tight, self.tol, true))
            .flatten();
        // Rounding an aligned polyhedron can preserve axial half-turns
        // while losing its higher-order axes. Allow a full fit at XYZ
        // precision before settling for an exact dihedral subgroup.
        // Only fall back to a rounded dihedral fit if no exact one exists.
        if self.tol > close
            && spread <= close
            && matches!(exact, None | Some(("D2h" | "D4h" | "D6h", _)))
            && let Some(top) = fit(2. * close, close, exact.is_none())
        {
            return Some(top);
        }
        if exact.is_some() {
            return exact;
        }

        // A loose fit can promote an already symmetric structure on a
        // second click. Keep an exact centrosymmetric axial group when
        // only the editing tolerance admits the larger group.
        let top = fit(2. * self.tol, self.tol, false)?;
        if self.tol > close && matches!(top.0, "Oh" | "Ih") {
            let exact = Self { tol: 1e-8, ..*self };
            if exact.matched(SymmetryOp::Signs([-1.; 3])).is_some() {
                let axial = Structure::axial_symmetry(exact);
                if axial.0 != "Ci" {
                    return Some(axial);
                }
            }
        }
        Some(top)
    }

    fn fits_images(&self, mut i: usize, mut p: [f64; 3], ops: &[MatchedOp], tol: f64) -> bool {
        let Some(((op, next), rest)) = ops.split_first() else {
            return self
                .sites
                .get(i)
                .is_some_and(|&(_, site)| len3(sub3(p, site)) <= tol);
        };
        for power in 0..op.order() {
            if power > 0 {
                p = op.apply(p);
                let Some(&image) = next.get(i) else {
                    return false;
                };
                i = image;
            }
            if !self.fits_images(i, p, rest, tol) {
                return false;
            }
        }
        true
    }

    fn spherical_axes(
        &self,
        inversion: Option<MatchedOp>,
        target: f64,
        allow_dihedral: bool,
    ) -> Option<(&'static str, Vec<MatchedOp>)> {
        let has_inv = inversion.is_some();
        let tight = self.tol <= target / 10.;
        let finish = |group, mut ops: Vec<MatchedOp>| {
            ops.extend(inversion.clone());
            // A product takes at most 1 + 1 + 2 + 4 + 1 generator steps.
            // Rigid transformations preserve the error bound at each step.
            if tight {
                return Some((group, ops));
            }
            // Fit the frame to the entire shell instead of privileging the
            // first pair of sites that happened to define the axes.
            let original: Vec<_> = self.sites.iter().map(|&(_, p)| p).collect();
            for _ in 0..2 {
                let projected = symmetry_projection(self.sites, &ops);
                let fit = reshiki::materials3d::kabsch_align(&projected, &original)?;
                for (op, _) in &mut ops {
                    if let SymmetryOp::Mirror(axis) | SymmetryOp::Rotation(axis, _) = op {
                        *axis = fit.rotation.map(|row| dot3(row, *axis));
                    }
                }
            }
            original
                .into_iter()
                .enumerate()
                .all(|(i, p)| self.fits_images(i, p, &ops, target))
                .then_some((group, ops))
        };
        let sites = self.sites;
        let tol = self.tol;
        // The principal axes of a spherical top are arbitrary. A half-turn
        // taking p to q has its axis along p + q. Of three perpendicular
        // axes, at least one has |p + q| >= 2 |p| / sqrt(3). Use long sums
        // for accuracy, then repeat with a site far from the first axis.
        let axes = |(nucleus, p): SymmetrySite<'a>, min_length: f64| {
            let radius = len3(p);
            sites.iter().filter_map(move |&(other, q)| {
                if other != nucleus || (len3(q) - radius).abs() > tol {
                    return None;
                }
                let sum = add3(p, q);
                let length = len3(sum);
                (length >= min_length && length > tol).then(|| scale3(sum, 1. / length))
            })
        };
        let outer = *sites
            .iter()
            .max_by(|a, b| len3(a.1).total_cmp(&len3(b.1)))?;
        let mut orthogonal = None;
        for x in axes(outer, len3(outer.1)) {
            let Some(first) = self.matched(SymmetryOp::Rotation(x, 2)) else {
                continue;
            };
            let radial = |p| len3(cross3(x, p));
            let side = *sites
                .iter()
                .max_by(|a, b| radial(a.1).total_cmp(&radial(b.1)))?;
            let angle_tol = (2. * tol / len3(side.1)).min(0.25);
            // One of the two perpendicular axes has a projection of
            // at least radial(side) / sqrt(2), even if side is near x.
            for candidate in axes(side, radial(side.1)) {
                let cosine = dot3(x, candidate).abs();
                if cosine > angle_tol && (has_inv || (cosine - 0.5).abs() > angle_tol) {
                    continue;
                }
                let normal = cross3(x, candidate);
                let z = scale3(normal, 1. / len3(normal));
                // Small HCP clusters can also have three equal moments.
                // Their basal twofold axes meet at 60 degrees.
                if cosine > angle_tol {
                    if let Some(rotation) = self.matched(SymmetryOp::Rotation(z, 3))
                        && let Some(mirror) = self.matched(SymmetryOp::Mirror(z))
                        && let Some(top) = finish("D3h", vec![first.clone(), rotation, mirror])
                    {
                        return Some(top);
                    }
                    continue;
                }
                let y = cross3(z, x);
                let Some(second) = self.matched(SymmetryOp::Rotation(y, 2)) else {
                    continue;
                };
                // Equal moments give no preferred principal axes. Retain the
                // perpendicular half-turns at exact or XYZ precision only.
                // A full polyhedral fit still takes precedence.
                if has_inv && allow_dihedral {
                    orthogonal = Some([x, y, z]);
                }
                let diagonal = scale3(add3(add3(x, y), z), 1. / 3_f64.sqrt());
                let Some(third) = self.matched(SymmetryOp::Rotation(diagonal, 3)) else {
                    continue;
                };

                // C2 x C2 gives the four diagonal sign rotations. C3 then
                // covers the 12 tetrahedral rotations. One additional cyclic
                // factor covers the remaining cosets, so successive averaging
                // in symmetrize visits each group element exactly once.
                if has_inv {
                    let phi = (1. + 5_f64.sqrt()) / 2.;
                    for v in [add3(y, scale3(z, phi)), add3(z, scale3(y, phi))] {
                        let axis = scale3(v, 1. / len3(v));
                        if let Some(fifth) = self.matched(SymmetryOp::Rotation(axis, 5))
                            && let Some(top) = finish(
                                "Ih",
                                vec![first.clone(), second.clone(), third.clone(), fifth],
                            )
                        {
                            return Some(top);
                        }
                    }
                }
                let mirror = scale3(sub3(x, y), std::f64::consts::FRAC_1_SQRT_2);
                if let Some(fourth) = self.matched(SymmetryOp::Mirror(mirror))
                    && let Some(top) = finish(
                        if has_inv { "Oh" } else { "Td" },
                        vec![first.clone(), second, third, fourth],
                    )
                {
                    return Some(top);
                }
            }
        }

        // Two perpendicular half-turns and inversion generate D2h.
        // In D4h or D6h one of these three axes also has higher order.
        let [x, y, z] = orthogonal?;
        let half_turn = |axis| self.matched(SymmetryOp::Rotation(axis, 2));
        for (n, group) in [(6, "D6h"), (4, "D4h")] {
            for (axis, side) in [(x, y), (y, x), (z, x)] {
                if let Some(rotation) = self.matched(SymmetryOp::Rotation(axis, n))
                    && let Some(top) = finish(group, vec![half_turn(side)?, rotation])
                {
                    return Some(top);
                }
            }
        }
        finish("D2h", vec![half_turn(x)?, half_turn(y)?])
    }
}

impl Structure {
    fn displacement(&self, p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
        match &self.cell {
            Some(cell) => cell.minimum_image(p, q),
            None => sub3(q, p),
        }
    }

    pub(in super::super) fn distance_between(&self, p: [f64; 3], q: [f64; 3]) -> f64 {
        len3(self.displacement(p, q))
    }

    /// Cartesian optimizers and molecular inputs cannot express an image
    /// offset along a constrained bond, angle or dihedral.
    pub(in super::super) fn require_same_image(&self, path: &[usize]) -> Result<(), String> {
        let Some(cell) = self.cell else {
            return Ok(());
        };
        for &[i, j] in path.array_windows() {
            let (Some(a), Some(b)) = (self.atoms.get(i), self.atoms.get(j)) else {
                return Err("The constraint refers to a missing atom.".into());
            };
            let raw = sub3(b.xyz, a.xyz);
            if len3(sub3(raw, cell.minimum_image(a.xyz, b.xyz))) > 1e-6 {
                return Err(
                    "Internal constraints require their atoms in the same periodic image.".into(),
                );
            }
        }
        Ok(())
    }

    pub(in super::super) fn measure_distance(&self, i: usize, j: usize) -> Option<f64> {
        let a = self.atoms.get(i)?;
        let b = self.atoms.get(j)?;
        Some(self.distance_between(a.xyz, b.xyz))
    }

    pub(in super::super) fn measure_angle_deg(&self, i: usize, j: usize, k: usize) -> Option<f64> {
        let a = self.atoms.get(i)?;
        let b = self.atoms.get(j)?;
        let c = self.atoms.get(k)?;
        let v1 = self.displacement(b.xyz, a.xyz);
        let v2 = self.displacement(b.xyz, c.xyz);
        let l1 = len3(v1);
        let l2 = len3(v2);
        if l1 < 1e-8 || l2 < 1e-8 {
            return None;
        }
        Some(
            (dot3(v1, v2) / (l1 * l2))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees(),
        )
    }

    pub(in super::super) fn measure_dihedral_deg(
        &self,
        i: usize,
        j: usize,
        k: usize,
        l: usize,
    ) -> Option<f64> {
        let p0 = self.atoms.get(i)?.xyz;
        let p1 = self.atoms.get(j)?.xyz;
        let p2 = self.atoms.get(k)?.xyz;
        let p3 = self.atoms.get(l)?.xyz;
        let b0 = self.displacement(p1, p0);
        let b1 = self.displacement(p1, p2);
        let b2 = self.displacement(p2, p3);
        let b1_len = len3(b1);
        if b1_len < 1e-8 {
            return None;
        }
        let b1_u = scale3(b1, 1.0 / b1_len);
        let v = sub3(b0, scale3(b1_u, dot3(b0, b1_u)));
        let w = sub3(b2, scale3(b1_u, dot3(b2, b1_u)));
        let x = dot3(v, w);
        let y = dot3(cross3(b1_u, v), w);
        Some(y.atan2(x).to_degrees())
    }

    /// Collect all atoms in `start`'s connected substituent when the direct bond
    /// `(start, blocked)` is cut. If another path reaches `blocked` (i.e. they share
    /// a ring), falls back to `[start]` so ring edits never drag the rest of the molecule.
    fn connected_fragment(&self, start: usize, blocked: usize) -> Vec<usize> {
        let visited = bfs_component(&self.adjacency(), start, Some((start, blocked)));
        if visited.contains(&blocked) {
            return vec![start];
        }
        visited.into_iter().collect()
    }

    pub(in super::super) fn set_bond_length_with_modes(
        &mut self,
        a: usize,
        b: usize,
        target_angstrom: f64,
        end1: CoordMoveMode,
        end2: CoordMoveMode,
    ) -> bool {
        if a == b || !target_angstrom.is_finite() || !(0.4..=12.0).contains(&target_angstrom) {
            return false;
        }
        let (Some(pa), Some(pb)) = (
            self.atoms.get(a).map(|x| x.xyz),
            self.atoms.get(b).map(|x| x.xyz),
        ) else {
            return false;
        };
        let d = self.displacement(pa, pb);
        let cur = len3(d);
        if !cur.is_finite() || cur < 1e-6 {
            return false;
        }
        let delta = scale3(d, (target_angstrom - cur) / cur);
        // Stretching past an image boundary would leave a different, shorter bond.
        if self.cell.is_some()
            && (self.distance_between(pa, add3(pb, delta)) - target_angstrom).abs() > 1e-6
        {
            return false;
        }
        let ends = [self.edit_end(a, b, end1), self.edit_end(b, a, end2)];
        let Some(moves) = self.movable_ends(ends) else {
            return false;
        };
        for (indices, share) in moves {
            let translation = scale3(delta, share);
            for index in indices {
                if let Some(atom) = self.atoms.get_mut(index) {
                    atom.xyz = add3(atom.xyz, translation);
                }
            }
        }
        true
    }

    pub(in super::super) fn set_bond_angle_deg_with_modes(
        &mut self,
        a: usize,
        b: usize,
        c: usize,
        target_deg: f64,
        end1: CoordMoveMode,
        end2: CoordMoveMode,
    ) -> bool {
        if !target_deg.is_finite() || !(15.0..=179.5).contains(&target_deg) {
            return false;
        }
        let Some(cur_deg) = self.measure_angle_deg(a, b, c) else {
            return false;
        };
        let (Some(pa), Some(pb), Some(pc)) = (
            self.atoms.get(a).map(|x| x.xyz),
            self.atoms.get(b).map(|x| x.xyz),
            self.atoms.get(c).map(|x| x.xyz),
        ) else {
            return false;
        };
        let v1 = self.displacement(pb, pa);
        let v2 = self.displacement(pb, pc);
        let axis = cross3(v1, v2);
        let axis_len = len3(axis);
        if axis_len < 1e-6 {
            return false;
        }
        let axis_u = scale3(axis, 1.0 / axis_len);
        let delta_rad = (target_deg - cur_deg).to_radians();
        let mut left = self.edit_end(a, b, end1);
        let mut right = self.edit_end(c, b, end2);
        // When a ring connects the ends around b, move only the selected atoms.
        if left.contains(&c) {
            left = vec![a];
        }
        if right.contains(&a) {
            right = vec![c];
        }
        self.rotate_ends([left, right], [(a, pb), (c, pb)], axis_u, delta_rad)
    }

    pub(in super::super) fn set_dihedral_deg_with_modes(
        &mut self,
        atoms: [usize; 4],
        target_deg: f64,
        end1: CoordMoveMode,
        end2: CoordMoveMode,
    ) -> bool {
        let [a, b, c, d] = atoms;
        if !target_deg.is_finite() {
            return false;
        }
        let Some(cur_deg) = self.measure_dihedral_deg(a, b, c, d) else {
            return false;
        };
        let (Some(pb), Some(pc)) = (
            self.atoms.get(b).map(|x| x.xyz),
            self.atoms.get(c).map(|x| x.xyz),
        ) else {
            return false;
        };
        let axis = self.displacement(pb, pc);
        let axis_len = len3(axis);
        if axis_len < 1e-6 {
            return false;
        }
        let axis_u = scale3(axis, 1.0 / axis_len);
        let delta_rad = (target_deg - cur_deg).to_radians();

        let left = self.dihedral_end([a, b, c, d], end1);
        let right = self.dihedral_end([d, c, b, a], end2);
        self.rotate_ends([left, right], [(a, pb), (d, pc)], axis_u, delta_rad)
    }

    fn edit_end(&self, atom: usize, pivot: usize, mode: CoordMoveMode) -> Vec<usize> {
        match mode {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![atom],
            CoordMoveMode::Group => self.connected_fragment(atom, pivot),
        }
    }

    fn dihedral_end(&self, [a, b, c, d]: [usize; 4], mode: CoordMoveMode) -> Vec<usize> {
        if mode != CoordMoveMode::Group {
            return self.edit_end(a, b, mode);
        }
        // Rotate the whole side about b–c. For a ring, keep the exocyclic
        // substituent together unless it reaches the axis or the opposite end.
        let side = self.connected_fragment(b, c);
        if side.contains(&a) && !side.contains(&d) {
            return side;
        }
        let branch = self.connected_fragment(a, b);
        if branch.iter().any(|i| [b, c, d].contains(i)) {
            vec![a]
        } else {
            branch
        }
    }

    // Hold a whole group if any member is frozen. Two mobile ends split
    // the displacement equally, otherwise the free end takes it all.
    fn movable_ends(&self, mut ends: [Vec<usize>; 2]) -> Option<[(Vec<usize>, f64); 2]> {
        for end in &mut ends {
            if end
                .iter()
                .any(|&i| self.atoms.get(i).is_some_and(|a| a.frozen))
            {
                end.clear();
            }
        }
        let [left, right] = ends;
        let share = match (left.is_empty(), right.is_empty()) {
            (true, true) => return None,
            (false, false) => 0.5,
            _ => 1.0,
        };
        Some([(left, -share), (right, share)])
    }

    fn rotate_ends(
        &mut self,
        ends: [Vec<usize>; 2],
        pivots: [(usize, [f64; 3]); 2],
        axis: [f64; 3],
        delta_rad: f64,
    ) -> bool {
        let Some(moves) = self.movable_ends(ends) else {
            return false;
        };
        // Resolve inferred bonds before moving any sites. Leave the original
        // network untouched if either end cannot be rotated rigidly.
        let resolved = (self.cell.is_some() && self.crossings.is_none()).then(|| {
            let mut s = self.clone();
            s.store_periodic_bonds();
            s
        });
        let structure = resolved.as_ref().unwrap_or(self);
        let mut rotations = Vec::with_capacity(2);
        for ((indices, share), (anchor, pivot)) in moves.into_iter().zip(pivots) {
            if indices.is_empty() {
                continue;
            }
            let angle = delta_rad * share;
            let centers = if let Some(cell) = structure.cell {
                let Some(atom) = structure.atoms.get(anchor) else {
                    return false;
                };
                // Use the image measured by the inspector, even for unbonded
                // picks. A different nearest image would miss the target.
                let relative = cell.minimum_image(pivot, atom.xyz);
                let rotated = rotate_around_axis(relative, axis, angle);
                if len3(sub3(rotated, cell.minimum_image([0.; 3], rotated))) > 1e-6 {
                    return false;
                }
                // Only unwrap the moving side of the cut. A finite adsorbate
                // may be bonded to an extended surface on the fixed side.
                let moving: std::collections::HashSet<_> = indices.iter().copied().collect();
                let Some(centers) =
                    structure
                        .rotation_pivots(anchor, sub3(atom.xyz, relative), |i| moving.contains(&i))
                else {
                    return false;
                };
                centers
            } else {
                Vec::new()
            };
            rotations.push((indices, angle, pivot, centers));
        }
        if let Some(s) = resolved {
            *self = s;
        }
        for (indices, angle, pivot, centers) in rotations {
            for idx in indices {
                if let Some(atom) = self.atoms.get_mut(idx) {
                    let center = centers.get(idx).copied().unwrap_or(pivot);
                    let rel = sub3(atom.xyz, center);
                    atom.xyz = add3(center, rotate_around_axis(rel, axis, angle));
                }
            }
        }
        true
    }

    pub(super) fn rotation_components<'a>(
        &'a self,
        include: impl Fn(usize) -> bool + 'a,
    ) -> impl Iterator<Item = reshiki::materials3d::PeriodicComponent> {
        let links = self
            .bonded_images()
            .filter(move |(bond, _)| include(bond.a) && include(bond.b))
            .map(|(bond, image)| (bond.a, bond.b, image.unwrap_or_default().map(i32::from)));
        reshiki::materials3d::periodic_components(self.atoms.len(), links)
    }

    /// Use the pivot in the anchor's image, translated along its bonded
    /// component. This is equivalent to unwrapping, rotating and restoring
    /// the original offsets, including for branches longer than half a cell.
    fn rotation_pivots(
        &self,
        anchor: usize,
        pivot_xyz: [f64; 3],
        include: impl Fn(usize) -> bool,
    ) -> Option<Vec<[f64; 3]>> {
        let mut pivots = vec![pivot_xyz; self.atoms.len()];
        if let Some(cell) = self.cell {
            for component in self.rotation_components(include) {
                let Some(&(_, origin)) = component.sites.iter().find(|(i, _)| *i == anchor) else {
                    continue;
                };
                if component.extended {
                    return None;
                }
                for (idx, shift) in component.sites {
                    let offset = sub3(origin.map(f64::from), shift.map(f64::from));
                    if let Some(pivot) = pivots.get_mut(idx) {
                        *pivot = add3(pivot_xyz, cell.cartesian(offset));
                    }
                }
                break;
            }
        }
        Some(pivots)
    }

    /// Rigidly rotate selected atoms around their geometric centroid by `angle_deg` around `axis`.
    pub(in super::super) fn rotate_atoms(
        &mut self,
        indices: &[usize],
        axis: [f64; 3],
        angle_deg: f64,
    ) -> bool {
        let axis_len = len3(axis);
        if indices.len() < 2 || !axis_len.is_finite() || axis_len < 1e-8 || !angle_deg.is_finite() {
            return false;
        }
        // Unwrap each selected component before finding the common centroid.
        // Translate the pivot back into each site's original image to rotate.
        let mut offsets = Vec::new();
        if let Some(cell) = self.cell {
            self.store_periodic_bonds();
            let moving: std::collections::HashSet<_> = indices.iter().copied().collect();
            offsets.resize(self.atoms.len(), [0.; 3]);
            for component in self.rotation_components(|i| moving.contains(&i)) {
                if component.extended {
                    return false;
                }
                for (i, shift) in component.sites {
                    if let Some(offset) = offsets.get_mut(i) {
                        *offset = cell.cartesian(shift.map(f64::from));
                    }
                }
            }
        }
        let offset = |i: usize| offsets.get(i).copied().unwrap_or_default();
        let mut sum = [0.0; 3];
        let mut count = 0_usize;
        for &idx in indices {
            if let Some(a) = self.atoms.get(idx) {
                sum = add3(sum, add3(a.xyz, offset(idx)));
                count += 1;
            }
        }
        if count < 2 {
            return false;
        }
        let center = scale3(sum, 1.0 / (count as f64));
        let u = scale3(axis, 1.0 / axis_len);
        let rad = angle_deg.to_radians();
        let mut changed = false;
        for &idx in indices {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let pivot = sub3(center, offset(idx));
                let rel = sub3(atom.xyz, pivot);
                let xyz = add3(pivot, rotate_around_axis(rel, u, rad));
                changed |= len3(sub3(xyz, atom.xyz)) > 1e-10;
                atom.xyz = xyz;
            }
        }
        changed
    }

    /// Compare substituents through two shells, including bonds across cell faces.
    fn substituent_signature(&self, start: usize, blocked: usize) -> String {
        let Some(root) = self.atoms.get(start) else {
            return String::new();
        };
        let mut children = Vec::new();
        for nb in self.bonded_neighbors(start) {
            if nb.index == blocked {
                continue;
            }
            let mut grand = Vec::new();
            for next in self.bonded_neighbors(nb.index) {
                if next.index != start
                    && let Some(a) = self.atoms.get(next.index)
                {
                    grand.push(format!("{}:{}", next.order, a.display_symbol()));
                }
            }
            grand.sort();
            if let Some(child) = self.atoms.get(nb.index) {
                children.push(format!(
                    "{}:{}({})",
                    nb.order,
                    child.display_symbol(),
                    grand.join(",")
                ));
            }
        }
        children.sort();
        format!("{}[{}]", root.display_symbol(), children.join(";"))
    }

    /// Lift only the windings specified by the drawing. Keep the drawn x/y
    /// coordinates and the seed flags. The strict check on return still decides
    /// whether the geometry can replace its source.
    pub(super) fn seed_drawing_stereo(&mut self, drawing: &reshiki::chemistry::document::Molecule) {
        use reshiki::chemistry::kekulize::Direction;
        let state = &drawing.state;
        let mut adjacent = vec![Vec::new(); self.atoms.len()];
        let mut wavy = std::collections::HashSet::new();
        // Follow stereo::from_3d's bond order. An outgoing dative does not
        // contribute a neighbor at its donor.
        for ((bond, direction), meta) in state
            .graph
            .bonds
            .iter()
            .zip(&state.directions)
            .zip(&state.metadata.bonds)
        {
            if bond.order == 1 && (*direction == Direction::Unknown || meta.unknown_stereo) {
                wavy.extend([bond.a, bond.b]);
            }
            if let Ok([a, b]) = adjacent.get_disjoint_mut([bond.a, bond.b]) {
                if bond.order != reshiki::bonds::DATIVE {
                    a.push(bond.b);
                }
                b.push(bond.a);
            }
        }
        let mut planes = Vec::new();
        for (center, (meta, neighbors)) in state.metadata.atoms.iter().zip(adjacent).enumerate() {
            if wavy.contains(&center) {
                continue;
            }
            let sign = match meta.chiral_tag {
                1 => -1.,
                2 => 1.,
                _ => continue,
            };
            match *neighbors.as_slice() {
                [a, b, c] => planes.push(([center, a, b, c], sign)),
                [a, b, c, d] => {
                    // All four faces must agree, even when the marked bond
                    // is last or a different bond order is used on export.
                    planes.extend([
                        ([center, a, b, c], sign),
                        ([center, a, b, d], -sign),
                        ([center, a, c, d], sign),
                        ([center, b, c, d], -sign),
                    ]);
                }
                _ => {}
            }
        }
        // With x/y fixed, the oriented volume is linear in the four depths.
        // Project along its gradient, leaving room above the reader's 0.1 Å³
        // cutoff for shorter bonds to implicit H. Revisit shared neighbors.
        for _ in 0..8 {
            let mut moved = false;
            for &(indices, sign) in &planes {
                let Ok(sites) = self.atoms.get_disjoint_mut(indices) else {
                    continue;
                };
                let [center, a, b, c] = sites.each_ref().map(|atom| atom.xyz);
                let [a, b, c] = [a, b, c].map(|p| sub3(p, center));
                let volume = dot3(a, cross3(b, c));
                if volume * sign >= 0.3 {
                    continue;
                }
                let [x, y, z] = [cross3(b, c)[2], cross3(c, a)[2], cross3(a, b)[2]];
                let gradient = [-(x + y + z), x, y, z];
                let norm_sq = gradient.iter().map(|g| g * g).sum::<f64>();
                if norm_sq < 1e-8 {
                    continue;
                }
                let step = (sign * 0.6 - volume) / norm_sq;
                for (site, g) in sites.into_iter().zip(gradient) {
                    site.xyz[2] = (site.xyz[2] + g * step).clamp(-0.35, 0.35);
                }
                moved = true;
            }
            if !moved {
                break;
            }
        }
    }

    pub(in super::super) fn is_tetrahedral_stereocenter(&self, center_idx: usize) -> bool {
        let neighbors = self.bonded_neighbors(center_idx);
        neighbors.len() == 4
            && neighbors
                .iter()
                .map(|nb| self.substituent_signature(nb.index, center_idx))
                .collect::<std::collections::HashSet<_>>()
                .len()
                == 4
    }

    /// Invert only the selected center. Ring bonds and frozen branches stay fixed.
    pub(in super::super) fn invert_stereocenter(
        &mut self,
        center_idx: usize,
    ) -> Result<(), String> {
        if !self.is_tetrahedral_stereocenter(center_idx) {
            return Err("Selected atom is not a 4-distinct-substituent stereocenter".into());
        }
        let center = self
            .atoms
            .get(center_idx)
            .ok_or("Center atom not found")?
            .xyz;
        self.store_periodic_bonds();
        let pivots = self
            .rotation_pivots(center_idx, center, |_| true)
            .ok_or("Inversion requires a finite molecule")?;
        let graph = self.adjacency();
        let mut branches = Vec::new();
        for &nb in graph.get(center_idx).into_iter().flatten() {
            // Unlike a bond-length edit, a cyclic branch cannot fall back to
            // moving just the first atom. Cutting its bond must detach it.
            let sites = bfs_component(&graph, nb, Some((nb, center_idx)));
            let fixed = sites.contains(&center_idx)
                || sites
                    .iter()
                    .any(|&i| self.atoms.get(i).is_some_and(|a| a.frozen));
            let pivot = *pivots.get(nb).ok_or("Missing neighbor")?;
            let bond = sub3(self.atoms.get(nb).ok_or("Missing neighbor")?.xyz, pivot);
            branches.push((bond, sites, fixed, nb));
        }
        branches.sort_by_key(|(_, sites, fixed, nb)| (*fixed, sites.len(), *nb));
        let [
            (a, first, false, _),
            (b, second, false, _),
            (p, ..),
            (q, ..),
        ] = branches.as_slice()
        else {
            return Err(
                "Inversion needs two movable branches free of ring bonds and frozen atoms".into(),
            );
        };
        let normal = cross3(*p, *q);
        let length = len3(normal);
        if length < 1e-6 {
            return Err("Reference substituents are collinear".into());
        }
        let normal = scale3(normal, 1. / length);
        for (&bond, sites) in [(a, first), (b, second)] {
            // Rotate the entire branch to the reflected bond direction. A
            // reflection of the branch itself would invert its stereocenters.
            let axis = cross3(bond, normal);
            let in_plane = len3(axis);
            let axis = if in_plane > 1e-10 {
                scale3(axis, 1. / in_plane)
            } else {
                scale3(*p, 1. / len3(*p))
            };
            let angle = -2. * dot3(bond, normal).atan2(in_plane);
            for &i in sites {
                if let (Some(atom), Some(&pivot)) = (self.atoms.get_mut(i), pivots.get(i)) {
                    atom.xyz = add3(
                        pivot,
                        rotate_around_axis(sub3(atom.xyz, pivot), axis, angle),
                    );
                }
            }
        }
        Ok(())
    }

    /// Compute orthonormal principal-inertia axes `(e0, e1, e2)` centered at `com`.
    fn principal_axes(&self, com: [f64; 3]) -> [[f64; 3]; 3] {
        // Mass-weighted covariance matrix S_ij = sum m_k r_ki r_kj (same eigenvectors as inertia tensor).
        let (mut s00, mut s11, mut s22, mut s01, mut s02, mut s12) =
            (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for a in &self.atoms {
            let m = a.mass_amu();
            let [rx, ry, rz] = sub3(a.xyz, com);
            s00 += m * rx * rx;
            s11 += m * ry * ry;
            s22 += m * rz * rz;
            s01 += m * rx * ry;
            s02 += m * rx * rz;
            s12 += m * ry * rz;
        }
        let mut e0 = [1.0, 0.0, 0.0];
        let mut e1 = [0.0, 1.0, 0.0];
        let mut e2 = [0.0, 0.0, 1.0];

        let jacobi_step = |app: &mut f64,
                           aqq: &mut f64,
                           apq: &mut f64,
                           apr: &mut f64,
                           aqr: &mut f64,
                           vp: &mut [f64; 3],
                           vq: &mut [f64; 3]| {
            if apq.abs() < 1e-12 {
                return;
            }
            let tau = (*aqq - *app) / (2.0 * *apq);
            let t = if tau >= 0.0 {
                1.0 / (tau + (1.0 + tau * tau).sqrt())
            } else {
                -1.0 / (-tau + (1.0 + tau * tau).sqrt())
            };
            let c = 1.0 / (1.0 + t * t).sqrt();
            let sn = t * c;
            let old_apq = *apq;
            *app -= t * old_apq;
            *aqq += t * old_apq;
            *apq = 0.0;
            let (rp, rq) = (*apr, *aqr);
            *apr = c * rp - sn * rq;
            *aqr = sn * rp + c * rq;
            let (old_vp, old_vq) = (*vp, *vq);
            *vp = sub3(scale3(old_vp, c), scale3(old_vq, sn));
            *vq = add3(scale3(old_vp, sn), scale3(old_vq, c));
        };

        for _ in 0..12 {
            jacobi_step(
                &mut s00, &mut s11, &mut s01, &mut s02, &mut s12, &mut e0, &mut e1,
            );
            jacobi_step(
                &mut s00, &mut s22, &mut s02, &mut s01, &mut s12, &mut e0, &mut e2,
            );
            jacobi_step(
                &mut s11, &mut s22, &mut s12, &mut s01, &mut s02, &mut e1, &mut e2,
            );
        }

        // Put the closest pair of eigenvalues in the xy plane. The unique
        // axis of a prolate top has the largest covariance eigenvalue,
        // whereas the unique axis of an oblate top has the smallest.
        let mut cols = [(s00, e0), (s11, e1), (s22, e2)];
        cols.sort_by(|a, b| b.0.total_cmp(&a.0));
        if cols[0].0 - cols[1].0 > cols[1].0 - cols[2].0 {
            cols.rotate_left(1);
        }
        let norm = |v: [f64; 3], fallback: [f64; 3]| -> [f64; 3] {
            let l = len3(v);
            if l > 1e-12 {
                scale3(v, 1.0 / l)
            } else {
                fallback
            }
        };
        let u0 = norm(cols[0].1, [1.0, 0.0, 0.0]);
        let u1 = norm(
            sub3(cols[1].1, scale3(u0, dot3(cols[1].1, u0))),
            [0.0, 1.0, 0.0],
        );
        let u2 = norm(cross3(u0, u1), [0.0, 0.0, 1.0]);
        [u0, u1, u2]
    }

    /// Both detection and snapping must preserve each nucleus's isotope.
    fn symmetry_sites(&self, com: [f64; 3], axes: [[f64; 3]; 3]) -> Vec<SymmetrySite<'_>> {
        self.atoms
            .iter()
            .map(|a| {
                let r = sub3(a.xyz, com);
                (
                    (a.element.as_str(), a.isotope),
                    axes.map(|axis| dot3(r, axis)),
                )
            })
            .collect()
    }

    /// Estimate the molecular point group in the principal-inertia frame within `tol` Å.
    pub(in super::super) fn detect_point_group(&self, tol: f64) -> String {
        if self.atoms.len() <= 1 {
            return "Kh".into();
        }
        if self.cell.is_some() {
            return self.space_group.clone().unwrap_or_else(|| "P1".into());
        }
        let com = self.center_of_mass();
        let axes = self.principal_axes(com);
        Self::molecular_symmetry(&self.symmetry_sites(com, axes), tol)
            .0
            .into()
    }

    fn molecular_symmetry(rel: &[SymmetrySite<'_>], tol: f64) -> (&'static str, Vec<MatchedOp>) {
        let mut by_x: Vec<_> = rel.iter().copied().enumerate().collect();
        by_x.sort_by(|(_, (_, [a, ..])), (_, (_, [b, ..]))| a.total_cmp(b));
        let search = SymmetrySearch {
            sites: rel,
            by_x: &by_x,
            tol,
        };
        if let Some(top) = search.spherical_top() {
            return top;
        }
        Self::axial_symmetry(search)
    }

    fn axial_symmetry(search: SymmetrySearch<'_>) -> (&'static str, Vec<MatchedOp>) {
        let rel = search.sites;
        let tol = search.tol;
        let mut ops = Vec::new();
        let [has_inv, mirror_x, mirror_y, mirror_z, c2_x, c2_y, c2_z] = [
            [-1., -1., -1.],
            [-1., 1., 1.],
            [1., -1., 1.],
            [1., 1., -1.],
            [1., -1., -1.],
            [-1., 1., -1.],
            [-1., -1., 1.],
        ]
        .map(|signs| {
            if let Some(op) = search.matched(SymmetryOp::Signs(signs)) {
                ops.push(op);
                true
            } else {
                false
            }
        });
        // On a linear molecule, even a half-turn around the long axis
        // leaves each nucleus in place without exchanging it for another.
        if rel.iter().all(|&(_, [x, y, _])| 2.0 * x.hypot(y) <= tol) {
            return (if has_inv { "D∞h" } else { "C∞v" }, ops);
        }
        let c2_count = usize::from(c2_x) + usize::from(c2_y) + usize::from(c2_z);
        let mirror_count = usize::from(mirror_x) + usize::from(mirror_y) + usize::from(mirror_z);
        let rotation_z = |n| SymmetryOp::Rotation([0., 0., 1.], n);
        for n in [6, 5, 4, 3] {
            let Some(rotation) = search.matched(rotation_z(n)) else {
                continue;
            };
            // A vertical mirror either fixes the outermost site or swaps
            // it with a matching site at the same height and radius. In
            // both cases its trace bisects the two azimuths.
            let radius = |(_, [x, y, _]): &SymmetrySite<'_>| x.hypot(*y);
            let vertical = rel
                .iter()
                .max_by(|a, b| radius(a).total_cmp(&radius(b)))
                .and_then(|outer @ &(nucleus, [x, y, z])| {
                    let r = radius(outer);
                    let phi = y.atan2(x);
                    std::iter::once(outer)
                        .chain(rel)
                        .find_map(|site @ &(other, [a, b, h])| {
                            if nucleus != other || (z - h).hypot(r - radius(site)) > tol {
                                return None;
                            }
                            let theta = 0.5 * (phi + b.atan2(a));
                            let mirror = SymmetryOp::Mirror([-theta.sin(), theta.cos(), 0.]);
                            search.matched(mirror)
                        })
                });
            let vertical_mirror = mirror_x || mirror_y || vertical.is_some();
            let dihedral = mirror_z && (c2_x || c2_y || vertical_mirror);
            let group = match n {
                6 if dihedral => "D6h",
                5 if dihedral => "D5h",
                4 if dihedral => "D4h",
                3 if dihedral => "D3h",
                5 if has_inv && vertical_mirror => "D5d",
                3 if has_inv && vertical_mirror => "D3d",
                6 if vertical_mirror => "C6v",
                5 if vertical_mirror => "C5v",
                4 if vertical_mirror => "C4v",
                3 if vertical_mirror => "C3v",
                _ => continue,
            };
            if vertical.is_some() {
                // The arbitrary x/y axes can almost coincide with true mirror
                // planes. Using both would tilt even a perfectly regular ring.
                ops.retain(|(op, _)| matches!(op, SymmetryOp::Signs([x, y, _]) if x == y));
            }
            ops.push(rotation);
            ops.extend(vertical);
            return (group, ops);
        }

        let group = if c2_count == 3 && mirror_count == 3 && has_inv {
            "D2h"
        } else if (c2_x && mirror_y && mirror_z)
            || (c2_y && mirror_x && mirror_z)
            || (c2_z && mirror_x && mirror_y)
        {
            "C2v"
        } else if has_inv && c2_count >= 1 && mirror_count >= 1 {
            "C2h"
        } else if c2_count >= 1 {
            "C2"
        } else if mirror_count >= 1 {
            "Cs"
        } else if has_inv {
            "Ci"
        } else {
            "C1"
        };
        (group, ops)
    }

    /// Snap noisy molecular coordinates onto the detected symmetry operations in the principal-inertia frame.
    pub(in super::super) fn symmetrize(&mut self, tol: f64) -> String {
        if self.cell.is_some() || self.atoms.len() <= 1 {
            return self.detect_point_group(tol);
        }
        let com = self.center_of_mass();
        let axes = self.principal_axes(com);
        let rel = self.symmetry_sites(com, axes);
        let (_, ops) = Self::molecular_symmetry(&rel, tol);
        let mut changed = false;
        if !ops.is_empty() {
            let coords = symmetry_projection(&rel, &ops);
            for (atom, q) in self.atoms.iter_mut().zip(coords) {
                if !atom.frozen {
                    let xyz = add3(
                        com,
                        add3(
                            scale3(axes[0], q[0]),
                            add3(scale3(axes[1], q[1]), scale3(axes[2], q[2])),
                        ),
                    );
                    if len3(sub3(xyz, atom.xyz)) > 1e-10 {
                        atom.xyz = xyz;
                        changed = true;
                    }
                }
            }
        }
        let pg = self.detect_point_group(tol.min(0.05));
        if changed {
            self.space_group = Some(pg.clone());
        }
        pg
    }

    pub(in super::super) fn coordinate_frozen(&self, atoms: &[usize]) -> bool {
        self.constraints
            .iter()
            .any(|c| c.scan.is_none() && c.matches_coordinate(atoms))
    }

    /// Toggle an internal coordinate freeze (Bond / Angle / Dihedral) for Gaussian/ORCA export.
    pub(in super::super) fn toggle_internal_freeze(&mut self, atoms: &[usize]) -> bool {
        if !(2..=4).contains(&atoms.len()) {
            return false;
        }
        let freeze = !self.coordinate_frozen(atoms);
        self.constraints.retain(|c| !c.matches_coordinate(atoms));
        if freeze {
            self.constraints.push(InternalConstraint {
                atoms: atoms.to_vec(),
                scan: None,
            });
        }
        freeze
    }

    /// Register or update a 1D relaxed PES scan on the selected Bond / Angle / Dihedral.
    pub(in super::super) fn set_internal_scan(
        &mut self,
        atoms: &[usize],
        steps: u16,
        step_size: f64,
    ) -> bool {
        if !(2..=4).contains(&atoms.len())
            || steps == 0
            || !step_size.is_finite()
            || step_size.abs() < 1e-6
        {
            return false;
        }
        self.constraints.retain(|c| !c.matches_coordinate(atoms));
        self.constraints.push(InternalConstraint {
            atoms: atoms.to_vec(),
            scan: Some((steps.clamp(1, 200), step_size)),
        });
        true
    }
}
