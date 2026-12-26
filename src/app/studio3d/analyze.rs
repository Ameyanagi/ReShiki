//! Molecular & steric descriptors (vdW area/volume, ovality, Rg, Sterimol L/B1/B5,
//! Cavallo buried volume %V_bur), Kabsch structure overlay, trajectory/MD analysis
//! (geometry time series, RDF/coordination number, MSD/diffusion, H-bonds), and
//! animated GIF / PNG sequence export.

use super::compute::TrajectoryFrame;
#[cfg(not(target_arch = "wasm32"))]
use super::compute::VibrationalMode;
use super::structure::{
    Atom3, Bond3, Structure, add3, cross3, dot3, element_mass, is_metal_element, len3, scale3, sub3,
};
#[cfg(not(target_arch = "wasm32"))]
use super::structure::{Lattice, RenderSceneOptions};
#[cfg(not(target_arch = "wasm32"))]
use super::viewport::{Camera3d, RenderStyle};
#[cfg(not(target_arch = "wasm32"))]
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
#[cfg(not(target_arch = "wasm32"))]
use reshiki::models3d::{self, Look};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::f64::consts::PI;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Bondi van der Waals radii (Å) — standard values used by Sterimol & SambVca
// ---------------------------------------------------------------------------

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = len3(v);
    if l > 1e-12 {
        scale3(v, 1.0 / l)
    } else {
        [0.0, 0.0, 0.0]
    }
}

pub(super) fn bondi_vdw_radius(element: &str) -> f64 {
    match element {
        "H" => 1.20,
        "He" => 1.40,
        "Li" => 1.82,
        "Be" => 1.53,
        "B" => 1.92,
        "C" => 1.70,
        "N" => 1.55,
        "O" => 1.52,
        "F" => 1.47,
        "Ne" => 1.54,
        "Na" => 2.27,
        "Mg" => 1.73,
        "Al" => 1.84,
        "Si" => 2.10,
        "P" => 1.80,
        "S" => 1.80,
        "Cl" => 1.75,
        "Ar" => 1.88,
        "K" => 2.75,
        "Ca" => 2.31,
        "Ti" => 2.11,
        "V" => 2.07,
        "Cr" => 2.06,
        "Mn" => 2.05,
        "Fe" => 2.04,
        "Co" => 2.00,
        "Ni" => 1.63,
        "Cu" => 1.40,
        "Zn" => 1.39,
        "Ga" => 1.87,
        "Ge" => 2.11,
        "As" => 1.85,
        "Se" => 1.90,
        "Br" => 1.85,
        "Kr" => 2.02,
        "Rb" => 3.03,
        "Sr" => 2.49,
        "Zr" => 2.23,
        "Mo" => 2.17,
        "Ru" => 2.13,
        "Rh" => 2.10,
        "Pd" => 1.63,
        "Ag" => 1.72,
        "Cd" => 1.58,
        "In" => 1.93,
        "Sn" => 2.17,
        "Sb" => 2.06,
        "Te" => 2.06,
        "I" => 1.98,
        "Xe" => 2.16,
        "Cs" => 3.43,
        "Ba" => 2.68,
        "W" => 2.18,
        "Re" => 2.16,
        "Os" => 2.16,
        "Ir" => 2.13,
        "Pt" => 1.75,
        "Au" => 1.66,
        "Hg" => 1.55,
        "Tl" => 1.96,
        "Pb" => 2.02,
        "Bi" => 2.07,
        "U" => 1.86,
        _ => 1.90,
    }
}

// ---------------------------------------------------------------------------
// Molecular & Shape Descriptors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) struct MolecularDescriptors {
    pub formula: String,
    pub molecular_mass_amu: f64,
    pub vdw_area_a2: f64,
    pub vdw_volume_a3: f64,
    pub ovality: f64,
    pub radius_of_gyration_a: f64,
    pub aspect_ratio: f64,
    pub span_extents_a: [f64; 3],
}

fn fibonacci_sphere_points(n: usize) -> Vec<[f64; 3]> {
    let golden = PI * (3.0 - 5.0_f64.sqrt());
    let mut pts = Vec::with_capacity(n);
    let nf = n as f64;
    for i in 0..n {
        let y = 1.0 - (2.0 * (i as f64 + 0.5)) / nf;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let theta = golden * (i as f64);
        pts.push([r * theta.cos(), y, r * theta.sin()]);
    }
    pts
}

fn m3_get(m: &[[f64; 3]; 3], r: usize, c: usize) -> f64 {
    m.get(r).and_then(|row| row.get(c)).copied().unwrap_or(0.0)
}

fn m3_set(m: &mut [[f64; 3]; 3], r: usize, c: usize, val: f64) {
    if let Some(slot) = m.get_mut(r).and_then(|row| row.get_mut(c)) {
        *slot = val;
    }
}

/// Eigenvalues of a real symmetric 3×3 matrix (descending) via cyclic Jacobi.
fn jacobi3_eigenvalues(mut m: [[f64; 3]; 3]) -> [f64; 3] {
    for _ in 0..32 {
        let mut p = 0;
        let mut q = 1;
        let mut best = m[0][1].abs();
        if m[0][2].abs() > best {
            p = 0;
            q = 2;
            best = m[0][2].abs();
        }
        if m[1][2].abs() > best {
            p = 1;
            q = 2;
            best = m[1][2].abs();
        }
        if best < 1e-14 {
            break;
        }
        let app = m3_get(&m, p, p);
        let aqq = m3_get(&m, q, q);
        let apq = m3_get(&m, p, q);
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        for k in 0..3 {
            if k != p && k != q {
                let mkp = m3_get(&m, k, p);
                let mkq = m3_get(&m, k, q);
                let nkp = c * mkp - s * mkq;
                let nkq = s * mkp + c * mkq;
                m3_set(&mut m, k, p, nkp);
                m3_set(&mut m, p, k, nkp);
                m3_set(&mut m, k, q, nkq);
                m3_set(&mut m, q, k, nkq);
            }
        }
        m3_set(&mut m, p, p, c * c * app - 2.0 * s * c * apq + s * s * aqq);
        m3_set(&mut m, q, q, s * s * app + 2.0 * s * c * apq + c * c * aqq);
        m3_set(&mut m, p, q, 0.0);
        m3_set(&mut m, q, p, 0.0);
    }
    let mut vals = [m[0][0], m[1][1], m[2][2]];
    vals.sort_by(|a, b| b.total_cmp(a));
    vals
}

fn hill_formula(atoms: &[Atom3]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for a in atoms {
        *counts.entry(a.element.as_str()).or_insert(0) += 1;
    }
    let mut out = String::new();
    let has_c = counts.contains_key("C");
    if has_c {
        if let Some(n) = counts.remove("C") {
            out.push('C');
            if n > 1 {
                out.push_str(&n.to_string());
            }
        }
        if let Some(n) = counts.remove("H") {
            out.push('H');
            if n > 1 {
                out.push_str(&n.to_string());
            }
        }
    }
    for (el, n) in counts {
        out.push_str(el);
        if n > 1 {
            out.push_str(&n.to_string());
        }
    }
    out
}

/// Computes van der Waals surface area and volume using exposed Fibonacci-sphere
/// patches and the Gauss divergence theorem: V = (1/3) ∬ (p · n) dA.
pub(super) fn compute_molecular_descriptors(structure: &Structure) -> Option<MolecularDescriptors> {
    if structure.atoms.is_empty() {
        return None;
    }
    let n = structure.atoms.len();
    let radii: Vec<f64> = structure
        .atoms
        .iter()
        .map(|a| bondi_vdw_radius(&a.element))
        .collect();
    let masses: Vec<f64> = structure
        .atoms
        .iter()
        .map(|a| element_mass(&a.element, a.isotope))
        .collect();
    let total_mass: f64 = masses.iter().sum();

    let mut com = [0.0; 3];
    if total_mass > 0.0 {
        for (a, &m) in structure.atoms.iter().zip(&masses) {
            com = add3(com, scale3(a.xyz, m));
        }
        com = scale3(com, 1.0 / total_mass);
    }

    // Center coordinates at COM for numerical stability of divergence theorem & Rg.
    let centered: Vec<[f64; 3]> = structure.atoms.iter().map(|a| sub3(a.xyz, com)).collect();

    // A sphere can only overlap centers within ri + the largest atom radius.
    // Keep small molecules in a single cell to avoid probing mostly empty bins.
    let largest = radii.iter().copied().fold(0.0, f64::max);
    let bin = |x: f64| {
        if n <= 200 {
            0
        } else {
            (x / (2.0 * largest)).floor() as i64
        }
    };
    let mut cells = HashMap::new();
    for (i, (&center, &radius)) in centered.iter().zip(&radii).enumerate() {
        cells
            .entry(center.map(bin))
            .or_insert_with(Vec::new)
            .push((i, center, radius));
    }

    let samples = if n > 200 { 96 } else { 192 };
    let unit_pts = fibonacci_sphere_points(samples);
    let mut area = 0.0_f64;
    let mut volume = 0.0_f64;
    let mut neighbors = Vec::new();
    for (i, (&ci, &ri)) in centered.iter().zip(&radii).enumerate() {
        neighbors.clear();
        let reach = ri + largest;
        let [xs, ys, zs] = ci.map(|v| bin(v - reach)..=bin(v + reach));
        for x in xs {
            for y in ys.clone() {
                for z in zs.clone() {
                    let Some(cell) = cells.get(&[x, y, z]) else {
                        continue;
                    };
                    for &(j, cj, rj) in cell {
                        if i == j {
                            continue;
                        }
                        let d = sub3(ci, cj);
                        let sum_r = ri + rj;
                        if dot3(d, d) < sum_r * sum_r {
                            neighbors.push((cj, rj * rj));
                        }
                    }
                }
            }
        }
        let patch_area = 4.0 * PI * ri * ri / (samples as f64);
        for &u in &unit_pts {
            let p = add3(ci, scale3(u, ri));
            let buried = neighbors.iter().any(|&(cj, r2)| {
                let d = sub3(p, cj);
                dot3(d, d) < r2
            });
            if !buried {
                area += patch_area;
                volume += (dot3(p, u) / 3.0) * patch_area;
            }
        }
    }
    let volume = volume.max(1e-6);
    let equiv_sphere_area = 4.0 * PI * (3.0 * volume / (4.0 * PI)).cbrt().powi(2);
    let ovality = if equiv_sphere_area > 1e-9 {
        (area / equiv_sphere_area).max(1.0)
    } else {
        1.0
    };

    // Mass-weighted radius of gyration.
    let rg_sq = if total_mass > 0.0 {
        centered
            .iter()
            .zip(&masses)
            .map(|(&p, &m)| m * dot3(p, p))
            .sum::<f64>()
            / total_mass
    } else {
        0.0
    };
    let radius_of_gyration_a = rg_sq.max(0.0).sqrt();

    // Gyration tensor eigenvalues for principal extents & aspect ratio.
    let mut gyration = [[0.0_f64; 3]; 3];
    for (&p, &r) in centered.iter().zip(&radii) {
        // Add small isotropic vdW variance r^2/5 so a single atom or linear molecule stays well-conditioned.
        let iso = r * r / 5.0;
        gyration[0][0] += p[0] * p[0] + iso;
        gyration[0][1] += p[0] * p[1];
        gyration[0][2] += p[0] * p[2];
        gyration[1][0] += p[1] * p[0];
        gyration[1][1] += p[1] * p[1] + iso;
        gyration[1][2] += p[1] * p[2];
        gyration[2][0] += p[2] * p[0];
        gyration[2][1] += p[2] * p[1];
        gyration[2][2] += p[2] * p[2] + iso;
    }
    let inv_n = 1.0 / (n as f64);
    for row in &mut gyration {
        for v in row {
            *v *= inv_n;
        }
    }
    let eig = jacobi3_eigenvalues(gyration);
    let span_extents_a = [
        2.0 * (5.0 * eig[0].max(0.0)).sqrt(),
        2.0 * (5.0 * eig[1].max(0.0)).sqrt(),
        2.0 * (5.0 * eig[2].max(0.0)).sqrt(),
    ];
    let aspect_ratio = if span_extents_a[2] > 1e-6 {
        (span_extents_a[0] / span_extents_a[2]).max(1.0)
    } else {
        1.0
    };

    Some(MolecularDescriptors {
        formula: if structure.atoms.iter().any(|a| a.isotope.is_some()) {
            structure.formula_unicode()
        } else {
            hill_formula(&structure.atoms)
        },
        molecular_mass_amu: total_mass,
        vdw_area_a2: area,
        vdw_volume_a3: volume,
        ovality,
        radius_of_gyration_a,
        aspect_ratio,
        span_extents_a,
    })
}

// ---------------------------------------------------------------------------
// Verloop Sterimol Parameters (L, B1, B5)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) struct SterimolResult {
    pub base_atom: usize,
    pub anchor_atom: usize,
    pub base_label: String,
    pub anchor_label: String,
    pub substituent_count: usize,
    pub cyclic_fallback: bool,
    /// Length along the base → anchor bond axis (Å).
    pub l_ang: f64,
    /// Minimum perpendicular width (Å).
    pub b1_ang: f64,
    /// Maximum perpendicular width (Å).
    pub b5_ang: f64,
    /// 3D world-space endpoints for optional viewport guide overlay.
    pub origin_xyz: [f64; 3],
    pub l_tip_xyz: [f64; 3],
    pub b1_base_xyz: [f64; 3],
    pub b1_tip_xyz: [f64; 3],
    pub b5_base_xyz: [f64; 3],
    pub b5_tip_xyz: [f64; 3],
}

fn orthonormal_basis(axis: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let ref_v = if axis[0].abs() < 0.85 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e1 = norm3(cross3(axis, ref_v));
    let e2 = norm3(cross3(axis, e1));
    (e1, e2)
}

fn substituent_atoms(
    structure: &Structure,
    base_atom: usize,
    anchor_atom: usize,
) -> (Vec<usize>, bool) {
    let n = structure.atoms.len();
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for b in &structure.bonds {
        let is_cut =
            (b.a == base_atom && b.b == anchor_atom) || (b.a == anchor_atom && b.b == base_atom);
        if is_cut {
            continue;
        }
        if let Some(list) = adj.get_mut(b.a) {
            list.push(b.b);
        }
        if let Some(list) = adj.get_mut(b.b) {
            list.push(b.a);
        }
    }
    let mut visited = vec![false; n];
    let mut queue = VecDeque::new();
    if let Some(slot) = visited.get_mut(anchor_atom) {
        *slot = true;
    }
    queue.push_back(anchor_atom);
    let mut reached_base = false;
    while let Some(u) = queue.pop_front() {
        if let Some(neighbors) = adj.get(u) {
            for &v in neighbors {
                if v == base_atom {
                    reached_base = true;
                    continue;
                }
                if let Some(seen) = visited.get_mut(v)
                    && !*seen
                {
                    *seen = true;
                    queue.push_back(v);
                }
            }
        }
    }
    let members: Vec<usize> = visited
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| (v && i != base_atom).then_some(i))
        .collect();
    if members.is_empty() {
        (vec![anchor_atom], reached_base)
    } else {
        (members, reached_base)
    }
}

pub(super) fn compute_sterimol(
    structure: &Structure,
    base_atom: usize,
    anchor_atom: usize,
) -> Option<SterimolResult> {
    if base_atom == anchor_atom {
        return None;
    }
    let base = structure.atoms.get(base_atom)?;
    let anchor = structure.atoms.get(anchor_atom)?;
    let raw_axis = sub3(anchor.xyz, base.xyz);
    let bond_len = len3(raw_axis);
    if bond_len < 1e-6 {
        return None;
    }
    let axis = scale3(raw_axis, 1.0 / bond_len);
    let (e1, e2) = orthonormal_basis(axis);
    let (sub_indices, cyclic_fallback) = substituent_atoms(structure, base_atom, anchor_atom);

    let mut l_max = 0.0_f64;
    let mut b5_max = 0.0_f64;
    let mut b5_proj_z = bond_len;
    let mut b5_dir = e1;

    struct ProjAtom {
        z: f64,
        x: f64,
        y: f64,
        r: f64,
    }
    let mut projected = Vec::with_capacity(sub_indices.len());
    for &idx in &sub_indices {
        let Some(atom) = structure.atoms.get(idx) else {
            continue;
        };
        let rel = sub3(atom.xyz, base.xyz);
        let z = dot3(rel, axis);
        let x = dot3(rel, e1);
        let y = dot3(rel, e2);
        let r = bondi_vdw_radius(&atom.element);
        let l_val = z + r;
        if l_val > l_max {
            l_max = l_val;
        }
        let radial = (x * x + y * y).sqrt();
        let b5_val = radial + r;
        if b5_val > b5_max {
            b5_max = b5_val;
            b5_proj_z = z;
            b5_dir = if radial > 1e-6 {
                add3(scale3(e1, x / radial), scale3(e2, y / radial))
            } else {
                e1
            };
        }
        projected.push(ProjAtom { z, x, y, r });
    }
    if projected.is_empty() {
        return None;
    }

    // B1: minimum over all azimuthal directions theta in [0, 2*pi) of the max projection (x cos + y sin + r).
    let mut b1_min = f64::INFINITY;
    let mut b1_dir = e2;
    let mut b1_proj_z = bond_len;
    const ANGLES: usize = 360;
    for k in 0..ANGLES {
        let theta = 2.0 * PI * (k as f64) / (ANGLES as f64);
        let ct = theta.cos();
        let st = theta.sin();
        let mut dir_max = 0.0_f64;
        let mut dir_z = bond_len;
        for a in &projected {
            let extent = a.x * ct + a.y * st + a.r;
            if extent > dir_max {
                dir_max = extent;
                dir_z = a.z;
            }
        }
        if dir_max < b1_min {
            b1_min = dir_max;
            b1_dir = add3(scale3(e1, ct), scale3(e2, st));
            b1_proj_z = dir_z;
        }
    }
    if !b1_min.is_finite() {
        b1_min = b5_max;
    }

    let origin_xyz = base.xyz;
    let l_tip_xyz = add3(origin_xyz, scale3(axis, l_max));
    let b1_base_xyz = add3(origin_xyz, scale3(axis, b1_proj_z));
    let b1_tip_xyz = add3(b1_base_xyz, scale3(b1_dir, b1_min));
    let b5_base_xyz = add3(origin_xyz, scale3(axis, b5_proj_z));
    let b5_tip_xyz = add3(b5_base_xyz, scale3(b5_dir, b5_max));

    Some(SterimolResult {
        base_atom,
        anchor_atom,
        base_label: format!("{}{}", base.display_symbol(), base_atom + 1),
        anchor_label: format!("{}{}", anchor.display_symbol(), anchor_atom + 1),
        substituent_count: sub_indices.len(),
        cyclic_fallback,
        l_ang: l_max,
        b1_ang: b1_min,
        b5_ang: b5_max,
        origin_xyz,
        l_tip_xyz,
        b1_base_xyz,
        b1_tip_xyz,
        b5_base_xyz,
        b5_tip_xyz,
    })
}

// ---------------------------------------------------------------------------
// Cavallo Buried Volume (%V_bur)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) struct BuriedVolumeResult {
    pub center_atom: usize,
    pub center_label: String,
    pub sphere_radius_a: f64,
    pub vdw_scale: f64,
    pub include_hydrogens: bool,
    pub percent_buried: f64,
    pub percent_free: f64,
    /// Quadrant %V_bur breakdown: [NW, NE, SW, SE].
    pub quadrants: [f64; 4],
    pub origin: [f64; 3],
    /// East, north, and the direction toward the viewer in the quadrant map.
    pub axes: [[f64; 3]; 3],
    /// The same relative centers and squared scaled radii used for the occupancy test.
    pub ligands: Vec<([f64; 3], f64)>,
    spacing: f64,
    // The sphere contains at most 34 steps on either side of the origin.
    samples: Vec<([i8; 3], bool)>,
}

impl BuriedVolumeResult {
    /// Cartesian displacements in Å and the occupancy used for the reported percentages.
    pub fn samples(&self) -> impl Iterator<Item = ([f64; 3], bool)> + '_ {
        self.samples
            .iter()
            .map(|&(index, occupied)| (index.map(|i| f64::from(i) * self.spacing), occupied))
    }
}

pub(super) fn default_buried_center(structure: &Structure, selection: &[usize]) -> Option<usize> {
    if let Some(&first_sel) = selection.first()
        && first_sel < structure.atoms.len()
    {
        return Some(first_sel);
    }
    structure
        .atoms
        .iter()
        .position(|a| is_metal_element(&a.element))
        .or_else(|| (!structure.atoms.is_empty()).then_some(0))
}

pub(super) fn compute_buried_volume(
    structure: &Structure,
    center_atom: usize,
    sphere_radius_a: f64,
    vdw_scale: f64,
    include_hydrogens: bool,
) -> Option<BuriedVolumeResult> {
    let center = structure.atoms.get(center_atom)?;
    if !(1.0..=10.0).contains(&sphere_radius_a) || !vdw_scale.is_finite() || vdw_scale <= 0.0 {
        return None;
    }
    let c_xyz = center.xyz;
    let r2 = sphere_radius_a * sphere_radius_a;

    // Collect ligand atoms whose scaled vdW sphere can intersect the coordination sphere.
    // For periodic cells, wrap displacements into the centered unit cell and enumerate all
    // periodic images within sphere_radius + max_vdw so atoms across cell boundaries count.
    let mut lig_atoms: Vec<([f64; 3], f64)> = Vec::new();
    let mut avg_dir = [0.0; 3];
    if let Some(cell) = structure.cell.filter(|c| c.volume() > 1e-6) {
        let [va, vb, vc] = cell.vectors;
        let vol = cell.volume();
        let h_a = vol / len3(cross3(vb, vc)).max(1e-9);
        let h_b = vol / len3(cross3(vc, va)).max(1e-9);
        let h_c = vol / len3(cross3(va, vb)).max(1e-9);
        let max_vdw = structure
            .atoms
            .iter()
            .filter(|a| include_hydrogens || a.element != "H")
            .map(|a| bondi_vdw_radius(&a.element) * vdw_scale)
            .fold(0.0_f64, f64::max);
        let max_cut = sphere_radius_a + max_vdw;
        let na = ((max_cut / h_a) + 0.5).ceil().clamp(1.0, 8.0) as i32;
        let nb = ((max_cut / h_b) + 0.5).ceil().clamp(1.0, 8.0) as i32;
        let nc = ((max_cut / h_c) + 0.5).ceil().clamp(1.0, 8.0) as i32;
        for (i, atom) in structure.atoms.iter().enumerate() {
            if !include_hydrogens && atom.element == "H" {
                continue;
            }
            let rad = bondi_vdw_radius(&atom.element) * vdw_scale;
            let cut = sphere_radius_a + rad;
            let Some(frac) = cell.fractional(sub3(atom.xyz, c_xyz)) else {
                continue;
            };
            let f0 = frac.map(|x| x - x.round());
            for ia in -na..=na {
                for ib in -nb..=nb {
                    for ic in -nc..=nc {
                        if i == center_atom && ia == 0 && ib == 0 && ic == 0 {
                            continue;
                        }
                        let rel = cell.cartesian([
                            f0[0] + f64::from(ia),
                            f0[1] + f64::from(ib),
                            f0[2] + f64::from(ic),
                        ]);
                        let d = len3(rel);
                        if d < cut {
                            lig_atoms.push((rel, rad * rad));
                            if d > 1e-6 {
                                avg_dir = add3(avg_dir, scale3(rel, 1.0 / d));
                            }
                        }
                    }
                }
            }
        }
    } else {
        for (i, atom) in structure.atoms.iter().enumerate() {
            if i == center_atom {
                continue;
            }
            if !include_hydrogens && atom.element == "H" {
                continue;
            }
            let rel = sub3(atom.xyz, c_xyz);
            let rad = bondi_vdw_radius(&atom.element) * vdw_scale;
            let d = len3(rel);
            if d < sphere_radius_a + rad {
                lig_atoms.push((rel, rad * rad));
                if d > 1e-6 {
                    avg_dir = add3(avg_dir, scale3(rel, 1.0 / d));
                }
            }
        }
    }

    // Build a stable frame with z facing away from the average ligand hemisphere.
    let z_axis = if len3(avg_dir) > 1e-6 {
        scale3(norm3(avg_dir), -1.0)
    } else {
        [0.0, 0.0, 1.0]
    };
    let (x_axis, y_axis) = orthonormal_basis(z_axis);

    // Deterministic cubic voxel grid inside the sphere (spacing ~0.22 Å → ~17k points at R=3.5 Å).
    let spacing = (sphere_radius_a / 16.0).clamp(0.15, 0.30);
    let half_steps = (sphere_radius_a / spacing).ceil() as i32;
    let mut samples =
        Vec::with_capacity((4. * PI / 3. * (sphere_radius_a / spacing).powi(3)).ceil() as usize);
    let mut q_total = [0_u64; 4];
    let mut q_buried = [0_u64; 4];

    for ix in -half_steps..=half_steps {
        let gx = (ix as f64) * spacing;
        let gx2 = gx * gx;
        if gx2 > r2 {
            continue;
        }
        for iy in -half_steps..=half_steps {
            let gy = (iy as f64) * spacing;
            let gxy2 = gx2 + gy * gy;
            if gxy2 > r2 {
                continue;
            }
            for iz in -half_steps..=half_steps {
                let gz = (iz as f64) * spacing;
                if gxy2 + gz * gz > r2 {
                    continue;
                }
                let p = [gx, gy, gz];
                let px = dot3(p, x_axis);
                let py = dot3(p, y_axis);
                // Quadrant index: 0=NW (x<0, y>=0), 1=NE (x>=0, y>=0), 2=SW (x<0, y<0), 3=SE (x>=0, y<0)
                let q = match (px >= 0.0, py >= 0.0) {
                    (false, true) => 0,
                    (true, true) => 1,
                    (false, false) => 2,
                    (true, false) => 3,
                };
                if let Some(slot) = q_total.get_mut(q) {
                    *slot += 1;
                }
                let is_buried = lig_atoms.iter().any(|&(a_rel, rad2)| {
                    let d = sub3(p, a_rel);
                    dot3(d, d) <= rad2
                });
                samples.push(([ix as i8, iy as i8, iz as i8], is_buried));
                if is_buried && let Some(slot) = q_buried.get_mut(q) {
                    *slot += 1;
                }
            }
        }
    }

    let percent_buried = 100.0 * q_buried.iter().sum::<u64>() as f64 / samples.len() as f64;
    let mut quadrants = [0.0; 4];
    for q in 0..4 {
        let qt = q_total.get(q).copied().unwrap_or(0);
        let qb = q_buried.get(q).copied().unwrap_or(0);
        if let Some(slot) = quadrants.get_mut(q) {
            *slot = if qt > 0 {
                100.0 * (qb as f64) / (qt as f64)
            } else {
                0.0
            };
        }
    }

    Some(BuriedVolumeResult {
        center_atom,
        center_label: format!("{}{}", center.display_symbol(), center_atom + 1),
        sphere_radius_a,
        vdw_scale,
        include_hydrogens,
        percent_buried,
        percent_free: (100.0 - percent_buried).max(0.0),
        quadrants,
        origin: c_xyz,
        axes: [x_axis, y_axis, z_axis],
        ligands: lig_atoms,
        samples,
        spacing,
    })
}

// ---------------------------------------------------------------------------
// Structure Overlay & Kabsch Alignment
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(super) struct ReferenceOverlay {
    pub label: String,
    pub structure: Structure,
}

#[derive(Debug, Clone)]
pub(super) struct OverlayAlignment {
    pub matched_atoms: usize,
    pub fit_atoms: usize,
    pub all_rmsd_ang: f64,
    pub heavy_rmsd_ang: Option<f64>,
    pub max_dev_ang: f64,
    pub max_dev_atom: Option<(usize, String)>,
    /// Ghost positions in the current frame, using the nearest images for crystals.
    pub reference_in_current_frame: Vec<[f64; 3]>,
    /// Rigidly aligned pose for molecules. Crystals have no pose to apply.
    pub current_in_reference_frame: Vec<[f64; 3]>,
    /// Reference bonds for wireframe overlay rendering.
    pub reference_bonds: Vec<Bond3>,
}

fn mat3_mul_vec(r: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2],
        r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2],
        r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2],
    ]
}

fn mat3_transpose(r: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [r[0][0], r[1][0], r[2][0]],
        [r[0][1], r[1][1], r[2][1]],
        [r[0][2], r[1][2], r[2][2]],
    ]
}

pub(super) fn compute_overlay_alignment(
    current: &Structure,
    reference: &Structure,
    heavy_only: bool,
) -> Result<OverlayAlignment, String> {
    if current.atoms.is_empty() || reference.atoms.is_empty() {
        return Err("Both structures need at least one atom to align.".into());
    }
    if current.atoms.len() != reference.atoms.len() {
        return Err(format!(
            "Atom count mismatch: current has {}, reference has {}.",
            current.atoms.len(),
            reference.atoms.len()
        ));
    }
    for (i, (a, b)) in current.atoms.iter().zip(&reference.atoms).enumerate() {
        if a.element != b.element {
            return Err(format!(
                "Element mismatch at atom #{}: {} vs {} (matching atom order is required).",
                i + 1,
                a.element,
                b.element
            ));
        }
    }
    let n = current.atoms.len();
    let (reference_in_current_frame, current_in_reference_frame, fit_atoms, reference_bonds) =
        if let (Some(cell), Some(initial)) = (current.cell, reference.cell) {
            let displacement = cell.site_displacements_from(initial);
            let ghosts = current
                .atoms
                .iter()
                .zip(&reference.atoms)
                .map(|(now, old)| Some(sub3(now.xyz, displacement(now.xyz, old.xyz)?)))
                .collect::<Option<Vec<_>>>()
                .ok_or("Could not compare sites. Check the reference lattice.")?;
            // Each site may have wrapped independently. Only draw bonds that
            // remain direct in the selected images, never lines across the box.
            let (direct, _) = reference.drawing_bonds(
                Some(cell),
                |i, atom| ghosts.get(i).copied().unwrap_or(atom.xyz),
                |i| Some(i as u64),
            );
            (ghosts, Vec::new(), n, direct.into_owned())
        } else if current.cell.is_some() != reference.cell.is_some() {
            return Err(
                "Choose a reference with a unit cell for a crystal, or without one for a molecule."
                    .into(),
            );
        } else {
            let fit_indices: Vec<usize> = if heavy_only {
                let heavy: Vec<usize> = current
                    .atoms
                    .iter()
                    .zip(&reference.atoms)
                    .enumerate()
                    .filter_map(|(i, (a, b))| (a.element != "H" && b.element != "H").then_some(i))
                    .collect();
                if heavy.is_empty() {
                    (0..n).collect()
                } else {
                    heavy
                }
            } else {
                (0..n).collect()
            };

            let mobile_fit: Vec<[f64; 3]> = fit_indices
                .iter()
                .filter_map(|&i| current.atoms.get(i).map(|a| a.xyz))
                .collect();
            let ref_fit: Vec<[f64; 3]> = fit_indices
                .iter()
                .filter_map(|&i| reference.atoms.get(i).map(|a| a.xyz))
                .collect();

            let fit =
                reshiki::materials3d::kabsch_align(&mobile_fit, &ref_fit).ok_or_else(|| {
                    "Could not align structures (check finite coordinates).".to_owned()
                })?;

            // Transform all current atoms into reference frame: x' = R * x + t.
            let current_in_reference_frame: Vec<[f64; 3]> = current
                .atoms
                .iter()
                .map(|a| add3(mat3_mul_vec(fit.rotation, a.xyz), fit.translation))
                .collect();

            // Inverse transform maps reference into current frame: y' = R^T * (y - t).
            let rt = mat3_transpose(fit.rotation);
            let reference_in_current_frame: Vec<[f64; 3]> = reference
                .atoms
                .iter()
                .map(|a| mat3_mul_vec(rt, sub3(a.xyz, fit.translation)))
                .collect();

            (
                reference_in_current_frame,
                current_in_reference_frame,
                fit_indices.len(),
                reference.bonds.clone(),
            )
        };

    let mut all_sq = 0.0_f64;
    let mut heavy_sq = 0.0_f64;
    let mut heavy_count = 0_usize;
    let mut max_dev = 0.0_f64;
    let mut max_dev_atom = None;

    for (i, (cur_a, &ref_mapped)) in current
        .atoms
        .iter()
        .zip(&reference_in_current_frame)
        .enumerate()
    {
        let d = len3(sub3(cur_a.xyz, ref_mapped));
        all_sq += d * d;
        if cur_a.element != "H" {
            heavy_sq += d * d;
            heavy_count += 1;
        }
        if d >= max_dev {
            max_dev = d;
            max_dev_atom = Some((i, format!("{}{}", cur_a.display_symbol(), i + 1)));
        }
    }

    let all_rmsd_ang = (all_sq / (n as f64)).sqrt();
    let heavy_rmsd_ang = (heavy_count > 0).then(|| (heavy_sq / (heavy_count as f64)).sqrt());

    Ok(OverlayAlignment {
        matched_atoms: n,
        fit_atoms,
        all_rmsd_ang,
        heavy_rmsd_ang,
        max_dev_ang: max_dev,
        max_dev_atom,
        reference_in_current_frame,
        current_in_reference_frame,
        reference_bonds,
    })
}

// ---------------------------------------------------------------------------
// Trajectory / MD Analysis (Geometry vs Frame, RDF/CN, MSD/Diffusion, H-Bonds)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrajectoryPlotMode {
    #[default]
    Geometry,
    Rdf,
    Msd,
    HBonds,
}

impl TrajectoryPlotMode {
    pub(super) const ALL: [Self; 4] = [Self::Geometry, Self::Rdf, Self::Msd, Self::HBonds];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Geometry => "Geometry",
            Self::Rdf => "RDF",
            Self::Msd => "MSD",
            Self::HBonds => "H-Bonds",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct GeometrySeries {
    pub title: String,
    pub unit: &'static str,
    pub values: Vec<f64>,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub std_dev: f64,
}

/// Signed dihedral angle `a-b-c-d` in degrees using the same sign convention as
/// `Structure::measure_dihedral_deg`, applying `mic` to every bond vector.
fn dihedral_deg_mic(
    a: [f64; 3],
    b: [f64; 3],
    c: [f64; 3],
    d: [f64; 3],
    mic: &impl Fn([f64; 3]) -> [f64; 3],
) -> f64 {
    let b0 = mic(sub3(a, b));
    let b1 = mic(sub3(c, b));
    let b2 = mic(sub3(d, c));
    let b1_len = len3(b1);
    if b1_len < 1e-8 {
        return 0.0;
    }
    let b1_u = scale3(b1, 1.0 / b1_len);
    let v = sub3(b0, scale3(b1_u, dot3(b0, b1_u)));
    let w = sub3(b2, scale3(b1_u, dot3(b2, b1_u)));
    let x = dot3(v, w);
    let y = dot3(cross3(b1_u, v), w);
    y.atan2(x).to_degrees()
}

pub(super) fn compute_geometry_series(
    structure: &Structure,
    frames: &[TrajectoryFrame],
    selection: &[usize],
) -> Option<GeometrySeries> {
    if frames.is_empty() || !(2..=4).contains(&selection.len()) {
        return None;
    }
    let label_at = |idx: usize| -> String {
        structure.atoms.get(idx).map_or_else(
            || format!("#{}", idx + 1),
            |a| format!("{}{}", a.display_symbol(), idx + 1),
        )
    };
    let (title, unit) = match *selection {
        [a, b] => (format!("d({}–{})", label_at(a), label_at(b)), "Å"),
        [a, b, c] => (
            format!("Angle({}–{}–{})", label_at(a), label_at(b), label_at(c)),
            "°",
        ),
        [a, b, c, d] => (
            format!(
                "φ({}–{}–{}–{})",
                label_at(a),
                label_at(b),
                label_at(c),
                label_at(d)
            ),
            "°",
        ),
        _ => return None,
    };

    let mut values = Vec::with_capacity(frames.len());
    for frame in frames {
        let cell = frame.cell.or(structure.cell).map(|c| c.vectors);
        let mic = reshiki::materials3d::minimum_image_search(cell);
        let val = match *selection {
            [a, b] => {
                let pa = *frame.coords.get(a)?;
                let pb = *frame.coords.get(b)?;
                len3(mic(sub3(pb, pa)))
            }
            [a, b, c] => {
                let pa = *frame.coords.get(a)?;
                let pb = *frame.coords.get(b)?;
                let pc = *frame.coords.get(c)?;
                let v1 = norm3(mic(sub3(pa, pb)));
                let v2 = norm3(mic(sub3(pc, pb)));
                dot3(v1, v2).clamp(-1.0, 1.0).acos().to_degrees()
            }
            [a, b, c, d] => {
                let pa = *frame.coords.get(a)?;
                let pb = *frame.coords.get(b)?;
                let pc = *frame.coords.get(c)?;
                let pd = *frame.coords.get(d)?;
                dihedral_deg_mic(pa, pb, pc, pd, &mic)
            }
            _ => return None,
        };
        values.push(val);
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mean = values.iter().sum::<f64>() / (values.len() as f64);
    let var = values.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / (values.len() as f64);
    Some(GeometrySeries {
        title,
        unit,
        values,
        min,
        max,
        mean,
        std_dev: var.sqrt(),
    })
}

#[derive(Debug, Clone)]
pub(super) struct RdfSeries {
    pub pair_label: String,
    pub r_ang: Vec<f64>,
    pub g_r: Vec<f64>,
    pub coord_num: Vec<f64>,
    pub first_peak_r: Option<f64>,
    pub coord_at_3a: f64,
}

pub(super) fn rdf_pair_options(structure: &Structure) -> Vec<String> {
    let mut elements: BTreeSet<&str> = BTreeSet::new();
    for a in &structure.atoms {
        elements.insert(a.element.as_str());
    }
    let els: Vec<&str> = elements.into_iter().collect();
    let mut opts = vec!["All–All".to_owned()];
    for (i, &a) in els.iter().enumerate() {
        for &b in els.iter().skip(i) {
            opts.push(format!("{a}–{b}"));
        }
    }
    opts
}

pub(super) fn parse_rdf_pair(label: &str) -> (Option<&str>, Option<&str>) {
    if label == "All–All" {
        return (None, None);
    }
    let mut parts = label.split('–');
    let a = parts.next();
    let b = parts.next();
    match (a, b) {
        (Some(ea), Some(eb)) => (Some(ea), Some(eb)),
        _ => (None, None),
    }
}

pub(super) fn compute_rdf(
    structure: &Structure,
    frames: &[TrajectoryFrame],
    pair_label: &str,
    r_max: f64,
    bins: usize,
) -> Option<RdfSeries> {
    if structure.atoms.is_empty() || bins == 0 || r_max <= 0.1 {
        return None;
    }
    let (el_a, el_b) = parse_rdf_pair(pair_label);
    let idx_a: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| (el_a.is_none_or(|e| a.element == e)).then_some(i))
        .collect();
    let idx_b: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| (el_b.is_none_or(|e| a.element == e)).then_some(i))
        .collect();
    if idx_a.is_empty() || idx_b.is_empty() {
        return None;
    }

    // Fall back to the static structure if no trajectory frames are loaded yet.
    let single_fallback: Vec<TrajectoryFrame> = if frames.is_empty() {
        vec![TrajectoryFrame {
            coords: structure.atoms.iter().map(|a| a.xyz).collect(),
            cell: structure.cell,
            ..TrajectoryFrame::default()
        }]
    } else {
        Vec::new()
    };
    let active_frames: &[TrajectoryFrame] = if frames.is_empty() {
        &single_fallback
    } else {
        frames
    };

    // For periodic cells, limit r_max to half the shortest perpendicular cell height
    // so minimum-image shells stay strictly within the Wigner-Seitz inscribed sphere.
    let mut effective_r_max = r_max;
    for frame in active_frames {
        if let Some(cell) = frame.cell.or(structure.cell) {
            let [va, vb, vc] = cell.vectors;
            let vol = cell.volume();
            if vol > 1e-6 {
                let ha = vol / len3(cross3(vb, vc)).max(1e-9);
                let hb = vol / len3(cross3(vc, va)).max(1e-9);
                let hc = vol / len3(cross3(va, vb)).max(1e-9);
                let half_min = 0.5 * ha.min(hb).min(hc);
                if half_min > 0.5 {
                    effective_r_max = effective_r_max.min(half_min);
                }
            }
        }
    }
    let dr = effective_r_max / (bins as f64);
    let mut cn_hist = vec![0.0_f64; bins];
    let mut g_weighted_hist = vec![0.0_f64; bins];

    for frame in active_frames {
        let cell = frame.cell.or(structure.cell);
        let mic = reshiki::materials3d::minimum_image_search(cell.map(|c| c.vectors));
        let vol = cell.map(|c| c.volume()).unwrap_or_else(|| {
            // Effective bounding-sphere volume for isolated clusters.
            let n = frame.coords.len().max(1) as f64;
            let mut center = [0.0; 3];
            for &p in &frame.coords {
                center = add3(center, p);
            }
            center = scale3(center, 1.0 / n);
            let max_r = frame
                .coords
                .iter()
                .map(|&p| len3(sub3(p, center)))
                .fold(1.5_f64, f64::max)
                + 1.7;
            (4.0 / 3.0) * PI * max_r.powi(3)
        });
        let frame_vol = vol.max(1.0);

        for &i in &idx_a {
            let Some(&pi) = frame.coords.get(i) else {
                continue;
            };
            for &j in &idx_b {
                if i == j {
                    continue;
                }
                let Some(&pj) = frame.coords.get(j) else {
                    continue;
                };
                let d = len3(mic(sub3(pj, pi)));
                if d > 1e-6 && d < effective_r_max {
                    let bin = ((d / dr) as usize).min(bins - 1);
                    if let Some(slot) = cn_hist.get_mut(bin) {
                        *slot += 1.0;
                    }
                    // Normalize each frame's contribution by its own volume before averaging.
                    if let Some(slot) = g_weighted_hist.get_mut(bin) {
                        *slot += frame_vol;
                    }
                }
            }
        }
    }

    let n_frames = active_frames.len() as f64;
    let n_a = idx_a.len() as f64;
    let n_b = idx_b.len() as f64;

    let mut r_ang = Vec::with_capacity(bins);
    let mut g_r = Vec::with_capacity(bins);
    let mut coord_num = Vec::with_capacity(bins);
    let mut running_cn = 0.0_f64;
    let mut coord_at_3a = 0.0_f64;

    for (b, (&count, &vol_weighted)) in cn_hist.iter().zip(&g_weighted_hist).enumerate() {
        let r0 = (b as f64) * dr;
        let r1 = r0 + dr;
        let rm = 0.5 * (r0 + r1);
        let shell_vol = (4.0 / 3.0) * PI * (r1.powi(3) - r0.powi(3));
        let avg_pairs_per_a = count / (n_frames * n_a);
        running_cn += avg_pairs_per_a;
        let g = if shell_vol > 1e-12 && n_a > 0.0 && n_b > 0.0 {
            (vol_weighted / (n_frames * n_a * n_b)) / shell_vol
        } else {
            0.0
        };
        if rm <= 3.0 {
            coord_at_3a = running_cn;
        }
        r_ang.push(rm);
        g_r.push(g);
        coord_num.push(running_cn);
    }

    // Identify the first local maximum above 0.6 Å (not merely the tallest later shell).
    let mut first_peak_r = None;
    for b in 1..bins.saturating_sub(1) {
        let rm = r_ang.get(b).copied().unwrap_or(0.0);
        let prev = g_r.get(b - 1).copied().unwrap_or(0.0);
        let cur = g_r.get(b).copied().unwrap_or(0.0);
        let next = g_r.get(b + 1).copied().unwrap_or(0.0);
        if rm > 0.6 && cur > 0.1 && cur >= prev && cur > next {
            first_peak_r = Some(rm);
            break;
        }
    }
    if first_peak_r.is_none() {
        let mut best_peak = 0.0_f64;
        for (&rm, &g) in r_ang.iter().zip(&g_r) {
            if rm > 0.6 && g > best_peak {
                best_peak = g;
                first_peak_r = Some(rm);
            }
        }
    }

    Some(RdfSeries {
        pair_label: pair_label.to_owned(),
        r_ang,
        g_r,
        coord_num,
        first_peak_r,
        coord_at_3a,
    })
}

#[derive(Debug, Clone)]
pub(super) struct MsdSeries {
    pub x_values: Vec<f64>,
    pub x_unit: &'static str,
    pub msd_a2: Vec<f64>,
    /// Einstein self-diffusion coefficient D (10^-5 cm^2/s when time_fs is available).
    pub diffusion_1e5_cm2_s: Option<f64>,
    pub max_msd_a2: f64,
}

pub(super) fn compute_msd(
    structure: &Structure,
    frames: &[TrajectoryFrame],
    element_filter: Option<&str>,
) -> Option<MsdSeries> {
    if frames.len() < 2 || structure.atoms.is_empty() {
        return None;
    }
    let indices: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| element_filter.is_none_or(|e| a.element == e).then_some(i))
        .collect();
    if indices.is_empty() {
        return None;
    }

    let first = frames.first()?;
    if first.coords.len() < structure.atoms.len() {
        return None;
    }

    // Unwrap in place as each frame is sampled. Only the initial and current
    // positions are needed, even for a long trajectory.
    let r0 = indices
        .iter()
        .map(|&i| first.coords.get(i).copied())
        .collect::<Option<Vec<_>>>()?;
    let mut positions = r0.clone();

    // Remove mass-weighted COM drift of the tracked group so MSD reflects internal/diffusive motion.
    let masses: Vec<f64> = indices
        .iter()
        .map(|&idx| {
            structure
                .atoms
                .get(idx)
                .map(|a| element_mass(&a.element, a.isotope))
                .filter(|m| m.is_finite() && *m > 0.0)
                .unwrap_or(1.0)
        })
        .collect();
    let total_mass = masses.iter().sum::<f64>().max(1e-12);
    let com = |pts: &[[f64; 3]]| -> [f64; 3] {
        let mut s = [0.0; 3];
        for (&p, &m) in pts.iter().zip(&masses) {
            s = add3(s, scale3(p, m));
        }
        scale3(s, 1.0 / total_mass)
    };
    let com0 = com(&r0);

    let has_time = frames.iter().all(|f| f.time_fs.is_some());
    let t0 = first.time_fs.unwrap_or(0.0);
    let mut x_values = Vec::with_capacity(frames.len());
    let mut msd_a2 = Vec::with_capacity(frames.len());
    for (k, frame) in frames.iter().enumerate() {
        if k > 0 {
            let cell = frame.cell.or(structure.cell).map(|c| c.vectors);
            let mic = reshiki::materials3d::minimum_image_search(cell);
            for (p, &idx) in positions.iter_mut().zip(&indices) {
                let step = mic(sub3(*frame.coords.get(idx)?, *p));
                *p = add3(*p, step);
            }
        }
        let drift = sub3(com(&positions), com0);
        let sq_sum: f64 = positions
            .iter()
            .zip(&r0)
            .map(|(&p, &p0)| {
                let d = sub3(sub3(p, p0), drift);
                dot3(d, d)
            })
            .sum();
        msd_a2.push(sq_sum / (indices.len() as f64));
        if has_time {
            x_values.push((frame.time_fs.unwrap_or(0.0) - t0).max(0.0));
        } else {
            x_values.push(k as f64);
        }
    }

    // Skip the first third of the trajectory before fitting the slope for Einstein diffusion D = slope / 6.
    // 1 Å^2 / fs = 10^-1 cm^2/s = 10^4 * (10^-5 cm^2/s).
    let diffusion_1e5_cm2_s = if has_time {
        let start = msd_a2.len() / 3;
        let xs = x_values.get(start..).unwrap_or(&[]);
        let ys = msd_a2.get(start..).unwrap_or(&[]);
        if xs.len() >= 2 {
            let mx = xs.iter().sum::<f64>() / (xs.len() as f64);
            let my = ys.iter().sum::<f64>() / (ys.len() as f64);
            let num: f64 = xs.iter().zip(ys).map(|(&x, &y)| (x - mx) * (y - my)).sum();
            let den: f64 = xs.iter().map(|&x| (x - mx).powi(2)).sum();
            if den > 1e-12 {
                let slope_a2_per_fs = (num / den).max(0.0);
                Some((slope_a2_per_fs / 6.0) * 1.0e4)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let max_msd_a2 = msd_a2.iter().copied().fold(0.0_f64, f64::max);
    Some(MsdSeries {
        x_values,
        x_unit: if has_time { "fs" } else { "step" },
        msd_a2,
        diffusion_1e5_cm2_s,
        max_msd_a2,
    })
}

#[derive(Debug, Clone)]
pub(super) struct HBondSeries {
    pub counts: Vec<usize>,
    pub mean: f64,
    pub max: usize,
    pub active_pairs: Vec<(usize, usize, usize, f64, f64)>,
}

fn is_hbond_heavy(el: &str) -> bool {
    matches!(el, "N" | "O" | "F")
}

pub(super) fn compute_hbonds(
    structure: &Structure,
    frames: &[TrajectoryFrame],
    active_frame: usize,
    max_da_ang: f64,
    min_dha_deg: f64,
) -> Option<HBondSeries> {
    if structure.atoms.is_empty() {
        return None;
    }
    let single_fallback: Vec<TrajectoryFrame> = if frames.is_empty() {
        vec![TrajectoryFrame {
            coords: structure.atoms.iter().map(|a| a.xyz).collect(),
            cell: structure.cell,
            ..TrajectoryFrame::default()
        }]
    } else {
        Vec::new()
    };
    let active_frames: &[TrajectoryFrame] = if frames.is_empty() {
        &single_fallback
    } else {
        frames
    };

    let heavy_sites: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| is_hbond_heavy(&a.element).then_some(i))
        .collect();
    let hydrogens: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| (a.element == "H").then_some(i))
        .collect();

    let cos_min = min_dha_deg.to_radians().cos();
    let clamped_active = active_frame.min(active_frames.len().saturating_sub(1));
    let mut counts = Vec::with_capacity(active_frames.len());
    let mut active_pairs = Vec::new();

    for (fi, frame) in active_frames.iter().enumerate() {
        let cell = frame.cell.or(structure.cell).map(|c| c.vectors);
        let mic = reshiki::materials3d::minimum_image_search(cell);
        let mut frame_pairs = Vec::new();
        for &h in &hydrogens {
            let Some(&ph) = frame.coords.get(h) else {
                continue;
            };
            // Find covalent donor D (closest N/O/F within 1.25 Å of H).
            let mut best_donor = None;
            let mut best_dh = 1.25_f64;
            for &d in &heavy_sites {
                let Some(&pd) = frame.coords.get(d) else {
                    continue;
                };
                let dist = len3(mic(sub3(ph, pd)));
                if dist > 0.5 && dist <= best_dh {
                    best_dh = dist;
                    best_donor = Some(d);
                }
            }
            let Some(donor) = best_donor else {
                continue;
            };
            let Some(&pd) = frame.coords.get(donor) else {
                continue;
            };
            let v_hd = mic(sub3(pd, ph));
            for &acc in &heavy_sites {
                if acc == donor {
                    continue;
                }
                let Some(&pa) = frame.coords.get(acc) else {
                    continue;
                };
                let da = len3(mic(sub3(pa, pd)));
                if da > max_da_ang || da < 1.5 {
                    continue;
                }
                let v_ha = mic(sub3(pa, ph));
                let ha = len3(v_ha);
                if ha < 1.0 || ha > max_da_ang {
                    continue;
                }
                // Angle D–H···A: vectors from H to D and H to A.
                let cos_ang = dot3(norm3(v_hd), norm3(v_ha)).clamp(-1.0, 1.0);
                // Angle >= min_dha_deg means cos(angle) <= cos(min_dha_deg) for obtuse angles.
                if cos_ang <= cos_min {
                    let ang_deg = cos_ang.acos().to_degrees();
                    frame_pairs.push((donor, h, acc, da, ang_deg));
                }
            }
        }
        counts.push(frame_pairs.len());
        if fi == clamped_active {
            active_pairs = frame_pairs;
        }
    }

    let max = counts.iter().copied().max().unwrap_or(0);
    let mean = counts.iter().map(|&c| c as f64).sum::<f64>() / (counts.len().max(1) as f64);
    Some(HBondSeries {
        counts,
        mean,
        max,
        active_pairs,
    })
}

// ---------------------------------------------------------------------------
// Animated GIF & PNG Sequence Export for Trajectories / Vibrational Modes
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub(super) struct AnimationExportSpec {
    pub base_structure: Structure,
    turntable: bool,
    pub frame_coords: Vec<Vec<[f64; 3]>>,
    pub frame_cells: Vec<Option<Lattice>>,
    pub camera: Camera3d,
    pub render_style: RenderStyle,
    pub look: Look,
    pub show_bond_orders: bool,
    pub show_hydrogens: bool,
    pub show_cell: bool,
    pub repeat: [u8; 3],
    pub copy_opacity: f32,
    pub canvas_theme: CanvasTheme,
    pub color_theme: ColorTheme,
    pub side_px: u16,
    pub delay_cs: u16,
}

#[cfg(not(target_arch = "wasm32"))]
impl AnimationExportSpec {
    pub(super) fn from_studio(
        studio: &super::Studio,
        canvas_theme: CanvasTheme,
        color_theme: ColorTheme,
    ) -> Result<Self, String> {
        let structure = &studio.structure;
        let compute_result = studio.compute_result.as_ref();
        let mut turntable = false;
        let mut frame_coords = Vec::new();
        let mut frame_cells = Vec::new();

        if let Some(res) = compute_result
            && let Some(mode_idx) = studio.active_mode_for_export()
            && let Some(mode) = res.modes.get(mode_idx)
        {
            // Render 16 smooth sinusoidal frames of the active vibrational mode.
            let base_coords: Vec<[f64; 3]> = res
                .current_frame()
                .map(|f| f.coords.clone())
                .unwrap_or_else(|| structure.atoms.iter().map(|a| a.xyz).collect());
            let cell = res.current_frame().and_then(|f| f.cell).or(structure.cell);
            let steps = 16_usize;
            for s in 0..steps {
                let amp = (2.0 * PI * (s as f64) / (steps as f64)).sin()
                    * f64::from(studio.mode_amplitude);
                let displaced = displaced_coords(&base_coords, mode, amp);
                frame_coords.push(displaced);
                frame_cells.push(cell);
            }
        } else if let Some(res) = compute_result
            && res.frames.len() >= 2
        {
            // Subsample smoothly to at most 60 frames so GIFs stay snappy and compact.
            let total = res.frames.len();
            let count = total.min(60);
            for sample in 0..count {
                let index = (sample * (total - 1) + (count - 1) / 2) / (count - 1);
                if let Some(frame) = res.frames.get(index) {
                    frame_coords.push(frame.coords.clone());
                    frame_cells.push(frame.cell.or(structure.cell));
                }
            }
        } else if !structure.atoms.is_empty() {
            // A stationary trajectory or a zero-amplitude mode is still
            // a calculation result. Only spin when there is no such result.
            turntable = true;
        } else {
            return Err("Add atoms or run a trajectory before exporting an animation.".into());
        }

        Ok(Self {
            base_structure: structure.clone(),
            turntable,
            frame_coords,
            frame_cells,
            camera: studio.camera,
            render_style: studio.render_style,
            look: studio.look,
            show_bond_orders: studio.show_bond_orders,
            show_hydrogens: studio.show_hydrogens
                || structure.atoms.iter().all(|a| a.element == "H"),
            show_cell: studio.show_cell,
            repeat: studio.repeat,
            copy_opacity: studio.copy_opacity,
            canvas_theme,
            color_theme,
            side_px: 480,
            delay_cs: 8,
        })
    }

    pub(super) fn frame_count(&self) -> usize {
        if self.turntable {
            24
        } else {
            self.frame_coords.len()
        }
    }

    fn rotation(&self, index: usize) -> [f32; 4] {
        if !self.turntable {
            return self.camera.rotation;
        }
        let half_angle = std::f32::consts::PI * index as f32 / self.frame_count() as f32;
        super::viewport::quat_mul(
            [half_angle.cos(), 0., half_angle.sin(), 0.],
            self.camera.rotation,
        )
    }

    fn frame_document(&self, index: usize) -> reshiki::document::Document {
        self.base_structure.to_reshiki_document(RenderSceneOptions {
            coords_override: self.frame_coords.get(index).map(Vec::as_slice),
            cell_override: self.frame_cells.get(index).copied().flatten(),
            rotation: self.rotation(index),
            repeat: self.repeat,
            copy_opacity: self.copy_opacity,
            show_cell: self.show_cell,
            show_hydrogens: self.show_hydrogens,
            show_bond_orders: self.show_bond_orders,
            style: self.render_style.to_model3d_style(),
            look: self.look,
            labels: models3d::Labels::None,
            perspective: self.camera.perspective,
            canvas_theme: self.canvas_theme,
            color_theme: self.color_theme,
        })
    }

    // The GIF and PNG encoders consume one frame at a time. A turntable
    // changes only the pose, so keep its projected sites, bonds and cell copies.
    fn frames(&self) -> Result<impl Iterator<Item = Result<Vec<u8>, String>> + '_, String> {
        if self.frame_count() == 0 {
            return Err("No frames available to export.".into());
        }
        let (mut doc, mut geometry) = self.geometry(0)?;
        if !self.turntable {
            // Fit motion about the initial center, including changing cells
            // and periodic copies, without retaining the whole trajectory.
            let mut reach = geometry.reach;
            for index in 1..self.frame_count() {
                let next = self.geometry(index)?.1;
                let offset = sub3(next.center.map(f64::from), geometry.center.map(f64::from));
                reach = reach.max(next.reach + len3(offset) as f32);
            }
            geometry.scale *= geometry.reach / reach;
            geometry.reach = reach;
        }
        let framing = geometry.frame();
        Ok((0..self.frame_count()).map(move |index| {
            if self.turntable {
                if let Some(model) = doc.models.first_mut() {
                    model.rotation = self.rotation(index);
                }
            } else if index > 0 {
                (doc, geometry) = self.geometry(index)?;
                geometry.set_frame(framing);
            }
            render_animation_frame_rgba(self, index, &doc, &geometry)
        }))
    }

    fn geometry(
        &self,
        index: usize,
    ) -> Result<(reshiki::document::Document, models3d::InteractionGeometry), String> {
        let doc = self.frame_document(index);
        let geometry = doc
            .models
            .first()
            .and_then(|model| models3d::interaction_geometry(&doc, model))
            .ok_or_else(|| format!("Could not project animation frame {}", index + 1))?;
        Ok((doc, geometry))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn displaced_coords(base: &[[f64; 3]], mode: &VibrationalMode, amp: f64) -> Vec<[f64; 3]> {
    base.iter()
        .enumerate()
        .map(|(i, &p)| {
            let d = mode.displacements.get(i).copied().unwrap_or([0.0; 3]);
            add3(p, scale3(d, amp))
        })
        .collect()
}

/// Renders one animation frame to straight-alpha RGBA bytes (`side × side × 4`).
#[cfg(not(target_arch = "wasm32"))]
fn render_animation_frame_rgba(
    spec: &AnimationExportSpec,
    frame_idx: usize,
    doc: &reshiki::document::Document,
    geometry: &models3d::InteractionGeometry,
) -> Result<Vec<u8>, String> {
    let primitives = doc
        .models
        .first()
        .and_then(|model| geometry.primitives(doc, model))
        .ok_or_else(|| format!("Could not draw animation frame {}", frame_idx + 1))?;
    let (lo, hi) = geometry.bounds;
    let svg = reshiki::scene::svg_part_on(
        &primitives,
        lo,
        hi,
        spec.canvas_theme,
        Some(spec.canvas_theme.background()),
    );
    let tree = reshiki_io::export::parse_svg(svg)?;
    let size = u32::from(spec.side_px);
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(size, size).ok_or("Could not allocate animation frame")?;
    let bg = spec.canvas_theme.background();
    pixmap.fill(resvg::tiny_skia::Color::from_rgba8(
        bg[0], bg[1], bg[2], 255,
    ));

    let tree_size = tree.size();
    let tw = tree_size.width().max(1.0);
    let th = tree_size.height().max(1.0);
    let pad = (size as f32) * 0.08;
    let avail = (size as f32 - 2.0 * pad).max(1.0);
    let scale = (avail / tw).min(avail / th);
    let tx = (size as f32 - tw * scale) * 0.5;
    let ty = (size as f32 - th * scale) * 0.5;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_translate(tx, ty).pre_scale(scale, scale),
        &mut pixmap.as_mut(),
    );

    Ok(reshiki_io::export::straight_alpha(pixmap))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn encode_animation_gif(spec: &AnimationExportSpec) -> Result<Vec<u8>, String> {
    let frames = spec.frames()?;
    let side = spec.side_px;
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, side, side, &[])
            .map_err(|e| format!("GIF init failed: {e}"))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| format!("GIF repeat failed: {e}"))?;
        for (idx, pixels) in frames.enumerate() {
            let mut rgba = pixels?;
            let mut frame = gif::Frame::from_rgba_speed(side, side, &mut rgba, 15);
            frame.delay = spec.delay_cs;
            frame.dispose = gif::DisposalMethod::Background;
            encoder
                .write_frame(&frame)
                .map_err(|e| format!("GIF frame {} failed: {e}", idx + 1))?;
        }
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn pick_non_colliding_png_dir(dir: &Path, stem: &str, frame_count: usize) -> PathBuf {
    let collides = |target: &Path| {
        (0..frame_count).any(|idx| target.join(format!("{stem}_{:04}.png", idx + 1)).exists())
    };
    if !collides(dir) {
        return dir.to_path_buf();
    }
    let first = dir.join(format!("{stem}_frames"));
    if !first.exists() {
        return first;
    }
    for suffix in 2_u32.. {
        let candidate = dir.join(format!("{stem}_frames_{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}_frames"))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn write_animation_png_sequence(
    spec: &AnimationExportSpec,
    dir: &Path,
    stem: &str,
) -> Result<(usize, PathBuf), String> {
    let frames = spec.frames()?;
    let out_dir = pick_non_colliding_png_dir(dir, stem, spec.frame_count());
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("Could not create folder: {e}"))?;
    let side = u32::from(spec.side_px);
    for (idx, pixels) in frames.enumerate() {
        let rgba = pixels?;
        let path = out_dir.join(format!("{stem}_{:04}.png", idx + 1));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("Could not create {}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), side, side);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG header failed: {e}"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| format!("PNG write failed: {e}"))?;
    }
    Ok((spec.frame_count(), out_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::structure::{FragmentKind, Preset};

    #[test]
    fn molecular_descriptors_match_exact_sphere_and_ethanol() {
        // Single carbon atom: vdW radius = 1.70 Å
        let mut s = Structure::empty();
        s.add_atom("C", [2.5, -1.0, 0.3], None);
        let d = compute_molecular_descriptors(&s).expect("single atom descriptors");
        let r = 1.70_f64;
        let expected_area = 4.0 * PI * r * r;
        let expected_vol = (4.0 / 3.0) * PI * r.powi(3);
        assert!((d.vdw_area_a2 - expected_area).abs() < 1e-4);
        assert!((d.vdw_volume_a3 - expected_vol).abs() < 1e-4);
        assert!((d.ovality - 1.0).abs() < 1e-4);
        assert_eq!(d.formula, "C");

        let ethanol = Structure::preset(Preset::Ethanol);
        let de = compute_molecular_descriptors(&ethanol).expect("ethanol descriptors");
        assert_eq!(de.formula, "C2H6O");
        assert!((de.molecular_mass_amu - 46.07).abs() < 0.2);
        assert!(de.vdw_volume_a3 > 40.0 && de.vdw_volume_a3 < 70.0);
        assert!(de.vdw_area_a2 > 60.0 && de.vdw_area_a2 < 110.0);
        assert!(de.ovality >= 1.0 && de.ovality < 1.5);
        assert!(de.radius_of_gyration_a > 0.8);
    }

    #[test]
    fn binned_descriptors_match_direct_sampling_across_cell_boundaries() {
        let mut s = Structure::empty();
        for i in 0..216 {
            let element = match i % 4 {
                0 => "C",
                1 => "H",
                2 => "Cl",
                _ => "O",
            };
            let point = [i % 6, i / 6 % 6, i / 36].map(|x| 1.81 * (f64::from(x) - 2.5));
            s.add_atom(element, point, None);
        }
        let d = compute_molecular_descriptors(&s).unwrap();
        let com = s.center_of_mass();
        let spheres = s
            .atoms
            .iter()
            .map(|a| (sub3(a.xyz, com), bondi_vdw_radius(&a.element)))
            .collect::<Vec<_>>();
        let unit = fibonacci_sphere_points(96);
        let (mut area, mut volume) = (0., 0.);
        for (i, &(center, r)) in spheres.iter().enumerate() {
            let patch = 4. * PI * r * r / 96.;
            for &u in &unit {
                let p = add3(center, scale3(u, r));
                if !spheres.iter().enumerate().any(|(j, &(other, radius))| {
                    let delta = sub3(p, other);
                    i != j && dot3(delta, delta) < radius * radius
                }) {
                    area += patch;
                    volume += (dot3(p, u) / 3.) * patch;
                }
            }
        }
        assert_eq!(d.vdw_area_a2, area);
        assert_eq!(d.vdw_volume_a3, volume);
    }

    #[test]
    fn msd_preserves_successive_periodic_crossings_for_the_selected_element() {
        let mut s = Structure::empty();
        s.add_atom("C", [1., 0., 0.], None);
        s.add_atom("O", [2., 0., 0.], None);
        s.add_atom("C", [3., 0., 0.], None);
        s.cell = super::super::structure::Lattice::from_parameters(4., 4., 4., 90., 90., 90.);
        let mut frames = (0..10)
            .map(|i| {
                let t = f64::from(i);
                TrajectoryFrame {
                    coords: vec![
                        [(1. + t).rem_euclid(4.), 0., 0.],
                        [2., 0., 0.],
                        [(3. - t).rem_euclid(4.), 0., 0.],
                    ],
                    time_fs: Some(10. + t * 2.),
                    ..TrajectoryFrame::default()
                }
            })
            .collect::<Vec<_>>();
        let series = compute_msd(&s, &frames, Some("C")).unwrap();
        for (i, (&t, &msd)) in series.x_values.iter().zip(&series.msd_a2).enumerate() {
            assert_eq!(t, 2. * i as f64);
            assert!((msd - (i * i) as f64).abs() < 1e-9);
        }
        assert!((series.diffusion_1e5_cm2_s.unwrap() - 10000.).abs() < 1e-8);
        frames.last_mut().unwrap().coords.pop();
        assert!(compute_msd(&s, &frames, Some("C")).is_none());
    }

    #[test]
    fn descriptors_keep_the_same_isotope_labels_as_the_studio_formula() {
        let mut s = Structure::preset(Preset::Ethanol);
        s.atoms
            .iter_mut()
            .find(|a| a.element == "C")
            .unwrap()
            .isotope = Some(13);
        s.atoms
            .iter_mut()
            .find(|a| a.element == "H")
            .unwrap()
            .isotope = Some(2);
        let d = compute_molecular_descriptors(&s).unwrap();
        assert_eq!(d.formula, s.formula_unicode());
        assert!(d.formula.contains("¹³C") && d.formula.contains('D'));
        assert!((d.molecular_mass_amu - s.molar_mass()).abs() < 1e-6);
    }

    #[test]
    fn sterimol_orders_methyl_ethyl_and_tert_butyl_correctly() {
        let measure = |frag: FragmentKind| -> SterimolResult {
            let mut s = Structure::empty();
            let base = s.add_atom("C", [0.0, 0.0, 0.0], None);
            let anchor = s.atoms.len();
            let _ = s.attach_fragment_with_site(Some(base), [1.0, 0.0, 0.0], frag, None);
            compute_sterimol(&s, base, anchor).expect("sterimol")
        };

        let me = measure(FragmentKind::Methyl);
        let et = measure(FragmentKind::Ethyl);
        let tbu = measure(FragmentKind::TertButyl);

        assert!(me.b1_ang <= me.b5_ang + 1e-6);
        assert!(et.l_ang > me.l_ang + 0.5, "Et should be longer than Me");
        assert!(
            tbu.b5_ang > me.b5_ang + 0.6,
            "tBu B5 ({:.2}) should exceed Me B5 ({:.2})",
            tbu.b5_ang,
            me.b5_ang
        );
        assert!(
            tbu.b1_ang > me.b1_ang + 0.4,
            "tBu B1 ({:.2}) should exceed Me B1 ({:.2})",
            tbu.b1_ang,
            me.b1_ang
        );
    }

    #[test]
    fn buried_samples_account_for_the_whole_sphere_and_each_quadrant() {
        let ethanol = Structure::preset(Preset::Ethanol);
        let periodic = Structure::preset(Preset::NaCl);
        for (structure, center, radius, h) in [
            (&ethanol, 0, 3.5, true),
            (&ethanol, 0, 3.5, false),
            (&ethanol, 2, 2., true),
            (&periodic, 1, 6., false),
        ] {
            let result = compute_buried_volume(structure, center, radius, 1.17, h).unwrap();
            let [east, north, _] = result.axes;
            let mut buried = [0_usize; 4];
            let mut total = [0_usize; 4];
            for (p, occupied) in result.samples() {
                assert!(dot3(p, p) <= radius * radius);
                let q = usize::from(dot3(p, east) >= 0.) + 2 * usize::from(dot3(p, north) < 0.);
                total[q] += 1;
                buried[q] += usize::from(occupied);
            }
            for (q, percent) in result.quadrants.iter().enumerate() {
                assert_eq!(*percent, 100. * buried[q] as f64 / total[q] as f64);
            }
            assert_eq!(
                result.percent_buried,
                100. * buried.iter().sum::<usize>() as f64 / total.iter().sum::<usize>() as f64
            );
            assert_eq!(result.origin, structure.atoms[center].xyz);
        }
    }

    #[test]
    fn buried_volume_increases_with_ligand_bulk() {
        let mut bare = Structure::empty();
        let ru = bare.add_atom("Ru", [0.0, 0.0, 0.0], None);
        let vb0 = compute_buried_volume(&bare, ru, 3.5, 1.17, true).expect("bare vbur");
        assert!(vb0.percent_buried.abs() < 1e-6);

        let mut co_complex = bare.clone();
        let _ = co_complex.attach_fragment_with_site(
            Some(ru),
            [0.0, 0.0, 1.0],
            FragmentKind::Carbonyl,
            None,
        );
        let vb_co = compute_buried_volume(&co_complex, ru, 3.5, 1.17, true).expect("CO vbur");

        let mut pme3_complex = bare;
        let _ = pme3_complex.attach_fragment_with_site(
            Some(ru),
            [0.0, 0.0, 1.0],
            FragmentKind::PMe3,
            None,
        );
        let vb_pme3 = compute_buried_volume(&pme3_complex, ru, 3.5, 1.17, true).expect("PMe3 vbur");

        assert!(vb_co.percent_buried > 5.0 && vb_co.percent_buried < 30.0);
        assert!(
            vb_pme3.percent_buried > vb_co.percent_buried + 5.0,
            "PMe3 ({:.1}%) should bury more volume than CO ({:.1}%)",
            vb_pme3.percent_buried,
            vb_co.percent_buried
        );
        let q_mean = vb_pme3.quadrants.iter().sum::<f64>() / 4.0;
        assert!((q_mean - vb_pme3.percent_buried).abs() < 1.5);
    }

    #[test]
    fn overlay_periodic_shift_uses_the_nearest_reference_image() {
        let reference = Structure::preset(Preset::NaCl);
        let mut current = reference.clone();
        let cell = current.cell.unwrap();
        let first = current.atoms.first_mut().unwrap();
        first.xyz = add3(first.xyz, cell.vectors[0]);
        let overlay = compute_overlay_alignment(&current, &reference, false).unwrap();
        assert!(overlay.all_rmsd_ang < 1e-9, "{}", overlay.all_rmsd_ang);
        assert!(overlay.max_dev_ang < 1e-9);
        for (atom, ghost) in current.atoms.iter().zip(overlay.reference_in_current_frame) {
            assert!(len3(sub3(atom.xyz, ghost)) < 1e-9);
        }
        let mut strained = cell;
        strained.vectors[0][0] *= 1.2;
        current.cell = Some(strained);
        for atom in &mut current.atoms {
            atom.xyz = strained.cartesian(cell.fractional(atom.xyz).unwrap());
        }
        let uniform = compute_overlay_alignment(&current, &reference, true).unwrap();
        assert!(uniform.max_dev_ang < 1e-9);
        current.atoms.first_mut().unwrap().xyz[1] += 0.2;
        let moved = compute_overlay_alignment(&current, &reference, true).unwrap();
        assert!((moved.max_dev_ang - 0.2).abs() < 1e-9);
        assert!((moved.all_rmsd_ang - 0.2 / 8_f64.sqrt()).abs() < 1e-9);
        current.cell = None;
        assert!(compute_overlay_alignment(&current, &reference, false).is_err());
    }

    #[test]
    fn overlay_alignment_handles_rigid_motion_and_local_perturbation() {
        let base = Structure::preset(Preset::Ethanol);
        // Apply a 90° rotation about Z plus translation.
        let mut rotated = base.clone();
        for a in &mut rotated.atoms {
            a.xyz = [-a.xyz[1] + 5.0, a.xyz[0] - 2.0, a.xyz[2] + 3.0];
        }
        let exact = compute_overlay_alignment(&rotated, &base, true).expect("rigid align");
        assert!(exact.all_rmsd_ang < 1e-6);
        assert!(exact.heavy_rmsd_ang.expect("heavy") < 1e-6);

        // Perturb atom 0 by 0.6 Å in Z and confirm RMSD & max_dev pick it up.
        if let Some(a0) = rotated.atoms.first_mut() {
            a0.xyz[2] += 0.60;
        }
        let shifted = compute_overlay_alignment(&rotated, &base, true).expect("perturbed align");
        assert!(shifted.all_rmsd_ang > 0.10);
        assert!(shifted.max_dev_ang > 0.30);
    }

    #[test]
    fn trajectory_analysis_computes_geometry_rdf_msd_and_hbonds() {
        // Two water molecules forming a classic O-H...O hydrogen bond.
        let mut s = Structure::empty();
        let o1 = s.add_atom("O", [0.0, 0.0, 0.0], None);
        let _h1a = s.add_atom("H", [0.96, 0.0, 0.0], Some(o1));
        let _h1b = s.add_atom("H", [-0.24, 0.93, 0.0], Some(o1));
        let o2 = s.add_atom("O", [2.80, 0.0, 0.0], None);
        let _h2a = s.add_atom("H", [3.10, 0.91, 0.0], Some(o2));
        let _h2b = s.add_atom("H", [3.10, -0.91, 0.0], Some(o2));

        let mut frames = Vec::new();
        for step in 0..6 {
            let mut coords: Vec<[f64; 3]> = s.atoms.iter().map(|a| a.xyz).collect();
            let shift = 0.08 * (step as f64);
            for p in coords.iter_mut().skip(3) {
                p[0] += shift;
            }
            frames.push(TrajectoryFrame {
                time_fs: Some((step as f64) * 10.0),
                coords,
                ..TrajectoryFrame::default()
            });
        }

        let geom = compute_geometry_series(&s, &frames, &[o1, o2]).expect("distance series");
        assert_eq!(geom.values.len(), 6);
        assert!((geom.min - 2.80).abs() < 1e-6);
        assert!((geom.max - 3.20).abs() < 1e-6);

        let hb = compute_hbonds(&s, &frames, 0, 3.5, 120.0).expect("hbond series");
        assert_eq!(hb.active_pairs.len(), 1);
        assert_eq!(hb.counts.first().copied(), Some(1));

        let rdf = compute_rdf(&s, &frames, "O–O", 6.0, 60).expect("O-O rdf");
        let peak = rdf.first_peak_r.expect("O-O first peak");
        assert!(peak > 2.6 && peak < 3.4, "unexpected O-O peak at {peak:.2}");

        let msd = compute_msd(&s, &frames, Some("O")).expect("O msd");
        assert!(msd.max_msd_a2 > 0.02);
        assert!(msd.diffusion_1e5_cm2_s.is_some());
    }

    #[test]
    fn turntable_keeps_the_slab_normal_upright() {
        let mut studio = super::super::Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [1; 3],
        );
        let cell = studio.structure.cell.unwrap();
        studio.camera.slab_side(cell).unwrap();
        let spec =
            AnimationExportSpec::from_studio(&studio, CanvasTheme::Light, ColorTheme::Publication)
                .unwrap();
        let mut camera = studio.camera;
        for i in 0..spec.frame_count() {
            camera.rotation = spec.frame_document(i).models[0].rotation;
            if i == 0 {
                assert_eq!(camera.rotation, studio.camera.rotation);
            }
            let up = camera.rotate_vec(cell.surface_normal().unwrap());
            assert!(len3(sub3(up, [0., 1., 0.])) < 1e-5);
        }
    }

    #[test]
    fn rotating_a_repeated_cell_matches_individually_projected_frames() {
        let studio = super::super::Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [2, 1, 1],
        );
        let mut spec =
            AnimationExportSpec::from_studio(&studio, CanvasTheme::Dark, ColorTheme::Publication)
                .unwrap();
        spec.side_px = 72;
        let framing = spec.geometry(0).unwrap().1.frame();
        let mut frames = spec.frames().unwrap();
        for index in 0..spec.frame_count() {
            let pixels = frames.next().unwrap().unwrap();
            if [0, 5, 12, 23].contains(&index) {
                let (doc, mut geometry) = spec.geometry(index).unwrap();
                geometry.set_frame(framing);
                let expected = render_animation_frame_rgba(&spec, index, &doc, &geometry).unwrap();
                assert!(pixels == expected, "frame {index} changed");
            }
        }
        assert!(frames.next().is_none());
    }

    #[test]
    fn exported_stretch_keeps_atom_size_and_changes_separation() {
        let mut pair = Structure::empty();
        pair.add_atom("O", [-1.0, 0., 0.], None);
        pair.add_atom("O", [1.0, 0., 0.], None);
        let mut studio =
            super::super::Studio::new(None, pair, None, Some([1., 0., 0., 0.]), [1; 3]);
        studio.camera.perspective = 0.;
        studio.look = Look::Flat;
        let mut spec =
            AnimationExportSpec::from_studio(&studio, CanvasTheme::Light, ColorTheme::Publication)
                .unwrap();
        spec.turntable = false;
        spec.frame_coords = vec![
            vec![[-1., 0., 0.], [1., 0., 0.]],
            vec![[-2., 0., 0.], [2., 0., 0.]],
        ];
        spec.frame_cells = vec![None; 2];
        spec.side_px = 240;
        let mut frames = spec.frames().unwrap();
        let mut bounds = || {
            let pixels = frames.next().unwrap().unwrap();
            let mut left = 120;
            let mut right = 0;
            for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let x = i % 240;
                if x < 120 && pixel[0].saturating_sub(pixel[2]) > 55 {
                    left = left.min(x as i32);
                    right = right.max(x as i32);
                }
            }
            assert!(right > left);
            (right - left, 239 - left - right)
        };
        let (d1, sep1) = bounds();
        let (d2, sep2) = bounds();
        assert!(
            (d1 - d2).abs() <= 2 && (sep2 - 2 * sep1).abs() <= 3,
            "diameters {d1} {d2}, separations {sep1} {sep2}"
        );
    }

    #[test]
    fn animation_gif_and_png_sequence_export_produce_valid_images() {
        let ethanol = Structure::preset(Preset::Ethanol);
        let studio = super::super::Studio::new(None, ethanol, None, None, [1; 3]);
        let mut spec =
            AnimationExportSpec::from_studio(&studio, CanvasTheme::Light, ColorTheme::Publication)
                .unwrap();
        assert_eq!(spec.frame_count(), 24);
        spec.side_px = 128;

        let gif_bytes = encode_animation_gif(&spec).expect("encode gif");
        assert!(gif_bytes.starts_with(b"GIF89a"));
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::RGBA);
        let mut dec = opts
            .read_info(std::io::Cursor::new(&gif_bytes))
            .expect("decode gif");
        let mut decoded_frames = 0;
        while dec.read_next_frame().expect("next gif frame").is_some() {
            decoded_frames += 1;
        }
        assert_eq!(decoded_frames, 24);

        let dir = tempfile::tempdir().expect("tempdir");
        let (count, out_dir) =
            write_animation_png_sequence(&spec, dir.path(), "ethanol").expect("write pngs");
        assert_eq!(count, 24);
        assert_eq!(out_dir, dir.path());
        let first_png = std::fs::read(dir.path().join("ethanol_0001.png")).expect("read png 1");
        assert!(first_png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

        // A second export to the same directory writes to a fresh subfolder instead of overwriting.
        let (count2, out_dir2) =
            write_animation_png_sequence(&spec, dir.path(), "ethanol").expect("write pngs 2");
        assert_eq!(count2, 24);
        assert_eq!(out_dir2, dir.path().join("ethanol_frames"));
        assert!(out_dir2.join("ethanol_0001.png").exists());
    }

    #[test]
    fn dihedral_and_periodic_angles_match_structure_measurements() {
        let mut s = Structure::empty();
        s.add_atom("C", [0.0, 0.0, 0.0], None);
        s.add_atom("C", [1.0, 0.0, 0.0], None);
        s.add_atom("C", [1.0, 1.0, 0.0], None);
        s.add_atom("C", [1.0, 1.0, 1.0], None);
        let expected = s.measure_dihedral_deg(0, 1, 2, 3).expect("dihedral");
        let frames = vec![TrajectoryFrame {
            coords: s.atoms.iter().map(|a| a.xyz).collect(),
            ..TrajectoryFrame::default()
        }];
        let series = compute_geometry_series(&s, &frames, &[0, 1, 2, 3]).expect("dihedral series");
        assert!(
            (series.values[0] - expected).abs() < 1e-6,
            "got {}, expected {}",
            series.values[0],
            expected
        );

        // Periodic angle across a 10 Å cubic cell boundary: [9,0,0] -> [0,0,0] -> [1,1,0] is 135°.
        let mut periodic = Structure::empty();
        periodic.add_atom("C", [9.0, 0.0, 0.0], None);
        periodic.add_atom("C", [0.0, 0.0, 0.0], None);
        periodic.add_atom("C", [1.0, 1.0, 0.0], None);
        periodic.cell = Lattice::from_parameters(10.0, 10.0, 10.0, 90.0, 90.0, 90.0);
        let p_frames = vec![TrajectoryFrame {
            coords: periodic.atoms.iter().map(|a| a.xyz).collect(),
            cell: periodic.cell,
            ..TrajectoryFrame::default()
        }];
        let angle_series =
            compute_geometry_series(&periodic, &p_frames, &[0, 1, 2]).expect("periodic angle");
        assert!(
            (angle_series.values[0] - 135.0).abs() < 1e-6,
            "got {}, expected 135.0",
            angle_series.values[0]
        );
    }

    #[test]
    fn periodic_buried_volume_and_mass_weighted_msd() {
        // Center at x=0.5, ligand C at x=9.0 in a 10 Å cubic cell (1.5 Å across boundary).
        let mut periodic = Structure::empty();
        periodic.add_atom("Fe", [0.5, 5.0, 5.0], None);
        periodic.add_atom("C", [9.0, 5.0, 5.0], None);
        periodic.cell = Lattice::from_parameters(10.0, 10.0, 10.0, 90.0, 90.0, 90.0);
        let vbur_periodic =
            compute_buried_volume(&periodic, 0, 3.5, 1.17, true).expect("periodic vbur");
        // Same relative placement without cell wrapping (at x=-1.0, i.e. 1.5 Å away).
        let mut direct = Structure::empty();
        direct.add_atom("Fe", [0.5, 5.0, 5.0], None);
        direct.add_atom("C", [-1.0, 5.0, 5.0], None);
        let vbur_direct = compute_buried_volume(&direct, 0, 3.5, 1.17, true).expect("direct vbur");
        assert!(vbur_periodic.percent_buried > 5.0);
        assert!(
            (vbur_periodic.percent_buried - vbur_direct.percent_buried).abs() < 0.25,
            "periodic {} vs direct {}",
            vbur_periodic.percent_buried,
            vbur_direct.percent_buried
        );

        // Stationary-COM internal stretch in a heavy-light pair (Pb-H): COM does not move.
        let mut pair = Structure::empty();
        pair.add_atom("Pb", [0.0, 0.0, 0.0], None);
        pair.add_atom("H", [1.0, 0.0, 0.0], None);
        let m_pb = element_mass("Pb", None);
        let m_h = element_mass("H", None);
        let d_h = 1.0_f64;
        let d_pb = -d_h * (m_h / m_pb);
        let frames = vec![
            TrajectoryFrame {
                coords: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
                ..TrajectoryFrame::default()
            },
            TrajectoryFrame {
                coords: vec![[d_pb, 0.0, 0.0], [1.0 + d_h, 0.0, 0.0]],
                ..TrajectoryFrame::default()
            },
        ];
        let msd = compute_msd(&pair, &frames, None).expect("msd");
        let expected_msd = 0.5 * (d_pb * d_pb + d_h * d_h);
        assert!(
            (msd.msd_a2[1] - expected_msd).abs() < 1e-6,
            "got {}, expected {}",
            msd.msd_a2[1],
            expected_msd
        );
    }
}
