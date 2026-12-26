//! Bidirectional Cartesian (XYZ) ↔ Internal Coordinates (Z-Matrix) conversion
//! using bond-graph spanning trees and NeRF Cartesian reconstruction.

use super::structure::{Structure, add3, cross3, dot3, len3, scale3, sub3};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;

pub(super) const PREVIEW_ROWS: usize = 18;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ZMatrixRow {
    pub element: String,
    /// 1-based reference atom index for bond length `r`.
    pub ref_r: Option<usize>,
    pub r_ang: Option<f64>,
    /// 1-based reference atom index for bond angle `theta`.
    pub ref_a: Option<usize>,
    pub angle_deg: Option<f64>,
    /// 1-based reference atom index for dihedral `phi`.
    pub ref_d: Option<usize>,
    pub dihedral_deg: Option<f64>,
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = len3(v);
    if l > 1e-12 {
        scale3(v, 1.0 / l)
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn dihedral_deg(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> f64 {
    let b1 = sub3(b, a);
    let b2 = sub3(c, b);
    let b3 = sub3(d, c);
    let n1 = cross3(b1, b2);
    let n2 = cross3(b2, b3);
    let m1 = cross3(n1, norm3(b2));
    dot3(m1, n2).atan2(dot3(n1, n2)).to_degrees()
}

/// Converts a 3D `Structure` into a chemically ordered Z-Matrix via BFS over the bond graph.
pub(super) fn structure_to_zmatrix(structure: &Structure) -> Vec<ZMatrixRow> {
    structure_to_zmatrix_prefix(structure, structure.atoms.len())
}

// References always point to earlier rows, so a preview only needs the
// prefix of the same breadth-first order used by Copy and Sync from 3D.
pub(super) fn structure_to_zmatrix_prefix(structure: &Structure, limit: usize) -> Vec<ZMatrixRow> {
    let n = structure.atoms.len();
    let limit = limit.min(n);
    if limit == 0 {
        return Vec::new();
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for b in &structure.bonds {
        if let Some(list) = adj.get_mut(b.a) {
            list.push(b.b);
        }
        if let Some(list) = adj.get_mut(b.b) {
            list.push(b.a);
        }
    }

    // Order atoms by BFS from heavy atoms first so internal coordinates follow covalent connectivity.
    let mut order = Vec::with_capacity(limit);
    let mut visited = vec![false; n];
    let mut parent = vec![None; n];
    'components: for seed in 0..n {
        if visited.get(seed).copied().unwrap_or(true) {
            continue;
        }
        let mut q = VecDeque::new();
        if let Some(v) = visited.get_mut(seed) {
            *v = true;
        }
        q.push_back(seed);
        while let Some(u) = q.pop_front() {
            order.push(u);
            if order.len() == limit {
                break 'components;
            }
            if let Some(nbs) = adj.get(u) {
                for &v in nbs {
                    if let Some(seen) = visited.get_mut(v)
                        && !*seen
                    {
                        *seen = true;
                        if let Some(p) = parent.get_mut(v) {
                            *p = Some(u);
                        }
                        q.push_back(v);
                    }
                }
            }
        }
    }

    // Map original atom index -> 0-based Z-Matrix row index.
    let mut pos_in_zm = vec![n; n];
    for (zm_idx, &orig) in order.iter().enumerate() {
        if let Some(slot) = pos_in_zm.get_mut(orig) {
            *slot = zm_idx;
        }
    }

    let mut rows = Vec::with_capacity(limit);
    for (zm_idx, &orig) in order.iter().enumerate() {
        let Some(atom) = structure.atoms.get(orig) else {
            continue;
        };
        if zm_idx == 0 {
            rows.push(ZMatrixRow {
                element: atom.element.clone(),
                ref_r: None,
                r_ang: None,
                ref_a: None,
                angle_deg: None,
                ref_d: None,
                dihedral_deg: None,
            });
            continue;
        }

        // Choose ref1 (bond parent if already placed, else nearest already-placed atom).
        let ref1_orig = parent
            .get(orig)
            .copied()
            .flatten()
            .filter(|&p| pos_in_zm.get(p).copied().unwrap_or(n) < zm_idx)
            .unwrap_or_else(|| {
                order
                    .iter()
                    .take(zm_idx)
                    .copied()
                    .min_by(|&i, &j| {
                        let di = structure
                            .atoms
                            .get(i)
                            .map_or(f64::INFINITY, |a| len3(sub3(a.xyz, atom.xyz)));
                        let dj = structure
                            .atoms
                            .get(j)
                            .map_or(f64::INFINITY, |a| len3(sub3(a.xyz, atom.xyz)));
                        di.total_cmp(&dj)
                    })
                    .unwrap_or_else(|| order.first().copied().unwrap_or(0))
            });
        let p_cur = atom.xyz;
        let p1 = structure.atoms.get(ref1_orig).map_or([0.0; 3], |a| a.xyz);
        let r = len3(sub3(p_cur, p1));
        let ref1_zm = pos_in_zm.get(ref1_orig).copied().unwrap_or(0) + 1;

        if zm_idx == 1 {
            rows.push(ZMatrixRow {
                element: atom.element.clone(),
                ref_r: Some(ref1_zm),
                r_ang: Some(r),
                ref_a: None,
                angle_deg: None,
                ref_d: None,
                dihedral_deg: None,
            });
            continue;
        }

        // Choose ref2 (parent of ref1, or any placed neighbor of ref1, avoiding collinearity if possible).
        let ref2_orig = parent
            .get(ref1_orig)
            .copied()
            .flatten()
            .filter(|&p| p != ref1_orig && pos_in_zm.get(p).copied().unwrap_or(n) < zm_idx)
            .or_else(|| {
                adj.get(ref1_orig).and_then(|nbs| {
                    nbs.iter().copied().find(|&nb| {
                        nb != ref1_orig && pos_in_zm.get(nb).copied().unwrap_or(n) < zm_idx
                    })
                })
            })
            .unwrap_or_else(|| {
                order
                    .iter()
                    .take(zm_idx)
                    .copied()
                    .find(|&cand| cand != ref1_orig)
                    .unwrap_or_else(|| order.first().copied().unwrap_or(0))
            });
        let p2 = structure.atoms.get(ref2_orig).map_or([0.0; 3], |a| a.xyz);
        let v1 = norm3(sub3(p_cur, p1));
        let v2 = norm3(sub3(p2, p1));
        let ang = dot3(v1, v2).clamp(-1.0, 1.0).acos().to_degrees();
        let ref2_zm = pos_in_zm.get(ref2_orig).copied().unwrap_or(0) + 1;

        if zm_idx == 2 {
            rows.push(ZMatrixRow {
                element: atom.element.clone(),
                ref_r: Some(ref1_zm),
                r_ang: Some(r),
                ref_a: Some(ref2_zm),
                angle_deg: Some(ang),
                ref_d: None,
                dihedral_deg: None,
            });
            continue;
        }

        // Choose ref3 distinct from ref1 and ref2, preferring a non-collinear neighbor of ref2.
        let is_non_collinear = |cand: usize| -> bool {
            let p3 = structure.atoms.get(cand).map_or([0.0; 3], |a| a.xyz);
            len3(cross3(sub3(p1, p2), sub3(p3, p2))) > 1e-3
        };
        let ref3_orig =
            parent
                .get(ref2_orig)
                .copied()
                .flatten()
                .filter(|&p| {
                    p != ref1_orig
                        && p != ref2_orig
                        && pos_in_zm.get(p).copied().unwrap_or(n) < zm_idx
                        && is_non_collinear(p)
                })
                .or_else(|| {
                    order.iter().take(zm_idx).copied().find(|&cand| {
                        cand != ref1_orig && cand != ref2_orig && is_non_collinear(cand)
                    })
                })
                .unwrap_or_else(|| {
                    order
                        .iter()
                        .take(zm_idx)
                        .copied()
                        .find(|&cand| cand != ref1_orig && cand != ref2_orig)
                        .unwrap_or_else(|| order.first().copied().unwrap_or(0))
                });
        let p3 = structure.atoms.get(ref3_orig).map_or([0.0; 3], |a| a.xyz);
        let dih = dihedral_deg(p_cur, p1, p2, p3);
        let ref3_zm = pos_in_zm.get(ref3_orig).copied().unwrap_or(0) + 1;

        rows.push(ZMatrixRow {
            element: atom.element.clone(),
            ref_r: Some(ref1_zm),
            r_ang: Some(r),
            ref_a: Some(ref2_zm),
            angle_deg: Some(ang),
            ref_d: Some(ref3_zm),
            dihedral_deg: Some(dih),
        });
    }
    rows
}

pub(super) fn format_zmatrix(rows: &[ZMatrixRow]) -> String {
    let mut out = String::new();
    for row in rows {
        match (
            row.ref_r,
            row.r_ang,
            row.ref_a,
            row.angle_deg,
            row.ref_d,
            row.dihedral_deg,
        ) {
            (Some(i), Some(r), None, ..) => {
                let _ = writeln!(out, "{:<2} {:>3} {:>9.4}", row.element, i, r);
            }
            (Some(i), Some(r), Some(j), Some(a), None, _) => {
                let _ = writeln!(
                    out,
                    "{:<2} {:>3} {:>9.4} {:>3} {:>8.3}",
                    row.element, i, r, j, a
                );
            }
            (Some(i), Some(r), Some(j), Some(a), Some(k), Some(d)) => {
                let _ = writeln!(
                    out,
                    "{:<2} {:>3} {:>9.4} {:>3} {:>8.3} {:>3} {:>9.3}",
                    row.element, i, r, j, a, k, d
                );
            }
            _ => {
                let _ = writeln!(out, "{}", row.element);
            }
        }
    }
    out
}

/// Parses a Z-Matrix (with optional `Variables:` section) into a 3D `Structure` via NeRF reconstruction.
pub(super) fn parse_zmatrix(text: &str) -> Result<Structure, String> {
    let mut vars: HashMap<String, f64> = HashMap::new();
    let mut body_lines = Vec::new();
    let mut in_vars = false;

    for raw in text.split(['\n', ';']) {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("variables") || lower.starts_with("constants") {
            in_vars = true;
            continue;
        }
        if in_vars {
            let cleaned = line.replace('=', " ");
            let mut parts = cleaned.split_whitespace();
            if let (Some(k), Some(v)) = (parts.next(), parts.next())
                && let Ok(num) = v.parse::<f64>()
                && num.is_finite()
            {
                vars.insert(k.to_ascii_lowercase(), num);
            }
        } else {
            body_lines.push(line);
        }
    }

    if body_lines.is_empty() {
        return Err("Z-Matrix is empty.".into());
    }

    let resolve_val = |tok: &str, row_num: usize| -> Result<f64, String> {
        if let Ok(v) = tok.parse::<f64>() {
            if !v.is_finite() {
                return Err(format!("Line {row_num}: non-finite number '{tok}'"));
            }
            return Ok(v);
        }
        if let Some(neg) = tok.strip_prefix('-')
            && let Some(&v) = vars.get(&neg.to_ascii_lowercase())
        {
            return Ok(-v);
        }
        vars.get(&tok.to_ascii_lowercase())
            .copied()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("Line {row_num}: unknown number or variable '{tok}'"))
    };

    let mut coords: Vec<[f64; 3]> = Vec::with_capacity(body_lines.len());
    let mut elements: Vec<String> = Vec::with_capacity(body_lines.len());

    for (idx, line) in body_lines.iter().enumerate() {
        let row_num = idx + 1;
        let toks: Vec<&str> = line.split_whitespace().collect();
        let Some(&el_raw) = toks.first() else {
            continue;
        };
        let el = el_raw.trim_end_matches(|c: char| c.is_ascii_digit());
        if el.is_empty() {
            return Err(format!("Line {row_num}: invalid element '{el_raw}'"));
        }

        let pos = match idx {
            0 => [0.0, 0.0, 0.0],
            1 => {
                if toks.len() < 3 {
                    return Err(format!("Line {row_num}: expected '<El> <ref1> <r>'"));
                }
                let _i1 = toks
                    .get(1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&i| i == 1)
                    .ok_or_else(|| format!("Line {row_num}: invalid ref1"))?;
                let r = resolve_val(toks.get(2).copied().unwrap_or(""), row_num)?;
                if r <= 0.0 {
                    return Err(format!("Line {row_num}: bond length must be positive"));
                }
                [r, 0.0, 0.0]
            }
            2 => {
                if toks.len() < 5 {
                    return Err(format!(
                        "Line {row_num}: expected '<El> <ref1> <r> <ref2> <angle>'"
                    ));
                }
                let i1 = toks
                    .get(1)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&i| i >= 1 && i <= coords.len())
                    .ok_or_else(|| format!("Line {row_num}: invalid ref1"))?
                    - 1;
                let r = resolve_val(toks.get(2).copied().unwrap_or(""), row_num)?;
                if r <= 0.0 {
                    return Err(format!("Line {row_num}: bond length must be positive"));
                }
                let i2 = toks
                    .get(3)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&i| i >= 1 && i <= coords.len() && i - 1 != i1)
                    .ok_or_else(|| format!("Line {row_num}: invalid ref2"))?
                    - 1;
                let ang = resolve_val(toks.get(4).copied().unwrap_or(""), row_num)?.to_radians();
                let p1 = coords.get(i1).copied().unwrap_or([0.0; 3]);
                let p2 = coords.get(i2).copied().unwrap_or([0.0; 3]);
                let u = norm3(sub3(p2, p1));
                let perp = norm3(cross3(u, [0.0, 0.0, 1.0]));
                let perp = if len3(perp) < 1e-6 {
                    [0.0, 1.0, 0.0]
                } else {
                    perp
                };
                add3(
                    p1,
                    add3(scale3(u, r * ang.cos()), scale3(perp, r * ang.sin())),
                )
            }
            _ => {
                if toks.len() < 7 {
                    return Err(format!(
                        "Line {row_num}: expected '<El> <ref1> <r> <ref2> <angle> <ref3> <dihedral>'"
                    ));
                }
                let parse_ref = |pos_idx: usize| -> Result<usize, String> {
                    toks.get(pos_idx)
                        .and_then(|s| s.parse::<usize>().ok())
                        .filter(|&i| i >= 1 && i <= coords.len())
                        .map(|i| i - 1)
                        .ok_or_else(|| format!("Line {row_num}: invalid reference atom"))
                };
                let i1 = parse_ref(1)?;
                let r = resolve_val(toks.get(2).copied().unwrap_or(""), row_num)?;
                if r <= 0.0 {
                    return Err(format!("Line {row_num}: bond length must be positive"));
                }
                let i2 = parse_ref(3)?;
                let ang = resolve_val(toks.get(4).copied().unwrap_or(""), row_num)?.to_radians();
                let i3 = parse_ref(5)?;
                if i1 == i2 || i1 == i3 || i2 == i3 {
                    return Err(format!("Line {row_num}: reference atoms must be distinct"));
                }
                let dih = resolve_val(toks.get(6).copied().unwrap_or(""), row_num)?.to_radians();
                let p1 = coords.get(i1).copied().unwrap_or([0.0; 3]);
                let p2 = coords.get(i2).copied().unwrap_or([0.0; 3]);
                let p3 = coords.get(i3).copied().unwrap_or([0.0; 3]);

                // NeRF local frame at p1: bc points from p2 -> p1, n is plane normal (p3->p2 x bc).
                let bc = norm3(sub3(p1, p2));
                let ab = sub3(p2, p3);
                let n_raw = cross3(ab, bc);
                let n_vec = if len3(n_raw) > 1e-8 {
                    norm3(n_raw)
                } else {
                    let alt = if bc[0].abs() < 0.85 {
                        [1.0, 0.0, 0.0]
                    } else {
                        [0.0, 1.0, 0.0]
                    };
                    norm3(cross3(alt, bc))
                };
                let m_vec = cross3(n_vec, bc);
                // Vector from p1 to new atom matching dihedral(new, p1, p2, p3) = dih:
                let dx = -r * ang.cos();
                let dy = r * ang.sin() * dih.cos();
                let dz = -r * ang.sin() * dih.sin();
                add3(
                    p1,
                    add3(add3(scale3(bc, dx), scale3(m_vec, dy)), scale3(n_vec, dz)),
                )
            }
        };
        elements.push(el.to_owned());
        coords.push(pos);
    }

    let mut s = Structure::empty();
    s.name = "Z-Matrix Structure".into();
    for (el, xyz) in elements.into_iter().zip(coords) {
        s.add_atom(&el, xyz, None);
    }
    s.center_in_cell_or_origin();
    s.detect_bonds();
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::structure::Preset;

    #[test]
    fn preview_references_match_the_full_matrix_for_bonded_and_disconnected_atoms() {
        let mut molecule = Structure::preset(Preset::Caffeine);
        for disconnected in [false, true] {
            if disconnected {
                molecule.bonds.clear();
            }
            let full = structure_to_zmatrix(&molecule);
            assert!(full.len() > PREVIEW_ROWS);
            for count in [0, 1, 4, PREVIEW_ROWS, full.len() + 1] {
                assert_eq!(
                    structure_to_zmatrix_prefix(&molecule, count),
                    &full[..count.min(full.len())]
                );
            }
        }
    }

    #[test]
    fn zmatrix_round_trip_preserves_ethanol_3d_geometry() {
        let ethanol = Structure::preset(Preset::Ethanol);
        let rows = structure_to_zmatrix(&ethanol);
        assert_eq!(rows.len(), ethanol.atoms.len());
        let zm_text = format_zmatrix(&rows);
        let rebuilt = parse_zmatrix(&zm_text).expect("parse zmatrix");
        assert_eq!(rebuilt.atoms.len(), ethanol.atoms.len());

        // Compare sorted pairwise distance spectra (invariant to atom reordering & rigid motion).
        let dist_spectrum = |s: &Structure| -> Vec<f64> {
            let mut ds = Vec::new();
            for i in 0..s.atoms.len() {
                for j in (i + 1)..s.atoms.len() {
                    if let (Some(a), Some(b)) = (s.atoms.get(i), s.atoms.get(j)) {
                        ds.push(len3(sub3(a.xyz, b.xyz)));
                    }
                }
            }
            ds.sort_by(f64::total_cmp);
            ds
        };
        let d_orig = dist_spectrum(&ethanol);
        let d_new = dist_spectrum(&rebuilt);
        assert_eq!(d_orig.len(), d_new.len());
        for (a, b) in d_orig.iter().zip(&d_new) {
            assert!(
                (a - b).abs() < 1e-2,
                "Z-Matrix round-trip distance mismatch: orig={a:.4}, rebuilt={b:.4}"
            );
        }
    }

    #[test]
    fn zmatrix_parser_supports_variables_block() {
        let text = "\
O
H 1 rOH
H 1 rOH 2 aHOH

Variables:
rOH = 0.96
aHOH = 104.5
";
        let water = parse_zmatrix(text).expect("water zmatrix");
        assert_eq!(water.atoms.len(), 3);
        let d = len3(sub3(
            water.atoms.first().expect("O").xyz,
            water.atoms.get(1).expect("H1").xyz,
        ));
        assert!((d - 0.96).abs() < 1e-4);
    }

    #[test]
    fn zmatrix_rejects_invalid_inputs_and_preserves_branched_collinear_chains() {
        assert!(parse_zmatrix("O; H 1 NaN").is_err());
        assert!(parse_zmatrix("O; H 1 0.0").is_err());
        assert!(parse_zmatrix("O; H 1 1.0; H 1 1.0 2 104.5; C 1 1.5 1 109.5 2 60.0").is_err());

        // Straight A-B-C chain with branch D on B (+y) and branch E on C (-y):
        // round-trip must preserve the trans relative orientation of D and E.
        let mut s = Structure::empty();
        let a = s.add_atom("C", [0.0, 0.0, 0.0], None);
        let b = s.add_atom("C", [1.5, 0.0, 0.0], Some(a));
        let c = s.add_atom("C", [3.0, 0.0, 0.0], Some(b));
        let _d = s.add_atom("F", [1.5, 1.3, 0.0], Some(b));
        let _e = s.add_atom("Cl", [3.0, -1.7, 0.0], Some(c));
        let orig_de = len3(sub3(s.atoms[3].xyz, s.atoms[4].xyz));

        let rows = structure_to_zmatrix(&s);
        let rebuilt = parse_zmatrix(&format_zmatrix(&rows)).expect("rebuild branched chain");
        let f_pos = rebuilt
            .atoms
            .iter()
            .find(|at| at.element == "F")
            .expect("F")
            .xyz;
        let cl_pos = rebuilt
            .atoms
            .iter()
            .find(|at| at.element == "Cl")
            .expect("Cl")
            .xyz;
        let rebuilt_de = len3(sub3(f_pos, cl_pos));
        assert!(
            (orig_de - rebuilt_de).abs() < 1e-3,
            "trans F-Cl distance changed: orig={orig_de:.4}, rebuilt={rebuilt_de:.4}"
        );
    }
}
