//! Selected OPLS-AA constants and assignments for the polymer examples.
//! See docs/polymer-force-field.md for provenance and approximations.
//! Internally use Å, radians and kJ/mol. Bond stiffnesses are per Å².

use super::{Failure, Neighbor};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Alkyl,
    Glycol,
    Aryl,
    Carbonyl,
    DoubleO,
    EsterO,
    AlkylH,
    GlycolH,
    ArylH,
}
use Kind::*;

pub(super) fn assign(z: &[u8], graph: &[Vec<Neighbor>]) -> Result<Vec<Kind>, Failure> {
    let count = |i: usize, element| graph[i].iter().filter(|b| z[b.atom] == element).count();
    let mut kinds = Vec::with_capacity(z.len());
    for (i, links) in graph.iter().enumerate() {
        let kind = match (z[i], links.len(), count(i, 1), count(i, 8)) {
            (6, 4, 1..=3, 0) => Alkyl,
            (6, 4, 2, 1) => Glycol,
            (6, 3, 0..=1, 0) => Aryl,
            (6, 3, 0, 2) => Carbonyl,
            (8, 1, 0, 0) => DoubleO,
            (8, 2, 0, 0) => EsterO,
            (1, 1, 0, 0) => {
                let j = links[0].atom;
                if graph[j].len() == 3 {
                    ArylH
                } else if count(j, 8) == 1 {
                    GlycolH
                } else {
                    AlkylH
                }
            }
            _ => {
                return Err(Failure::Other(format!(
                    "Polymer FF cannot type atom {} (Z={}, {} bonds). Use an intact, explicit-H PE, iPP or PET cell.",
                    i + 1,
                    z[i],
                    links.len()
                )));
            }
        };
        kinds.push(kind);
    }
    for (i, &kind) in kinds.iter().enumerate() {
        let degree = |k| graph[i].iter().filter(|b| kinds[b.atom] == k).count();
        let valid = match kind {
            Alkyl => degree(Alkyl) + degree(AlkylH) == 4,
            Glycol => degree(Glycol) == 1 && degree(EsterO) == 1,
            Aryl => degree(Aryl) == 2 && degree(ArylH) + degree(Carbonyl) == 1,
            Carbonyl => degree(Aryl) == 1 && degree(DoubleO) == 1 && degree(EsterO) == 1,
            EsterO => degree(Carbonyl) == 1 && degree(Glycol) == 1,
            DoubleO => degree(Carbonyl) == 1,
            AlkylH | GlycolH | ArylH => true,
        };
        if !valid {
            return Err(Failure::Other(format!(
                "Unsupported Polymer FF bonding environment at atom {}",
                i + 1
            )));
        }
    }
    // Three-coordinate carbon alone could also describe a polyene. Require
    // each aromatic component to close as one para-disubstituted PET ring
    // in the same lattice image.
    let mut seen = vec![false; z.len()];
    for i in 0..z.len() {
        if kinds[i] != Aryl || seen[i] {
            continue;
        }
        let mut j = i;
        let mut previous = None;
        let mut image = glam::IVec3::ZERO;
        let mut substituents = Vec::new();
        let mut size = 0;
        while !seen[j] {
            seen[j] = true;
            if count(j, 1) == 0 {
                substituents.push(size);
            }
            let step = graph[j]
                .iter()
                .find(|b| kinds[b.atom] == Aryl && Some(b.atom) != previous)
                .unwrap();
            previous = Some(j);
            j = step.atom;
            image += step.image;
            size += 1;
        }
        if j != i
            || image != glam::IVec3::ZERO
            || size != 6
            || !matches!(substituents.as_slice(), [a,b] if b-a == 3)
        {
            return Err(Failure::Other(format!(
                "Polymer FF expects a para-substituted PET ring at atom {}",
                i + 1
            )));
        }
    }
    Ok(kinds)
}

/// (σ, ε, charge in e). Each CHₙ group or ester + glycol half is neutral.
pub(super) fn site(kind: Kind, h: usize) -> (f64, f64, f64) {
    match kind {
        Alkyl => (3.50, 0.276144, -0.06 * h as f64),
        Aryl => (3.55, 0.29288, -0.115 * h as f64),
        AlkylH => (2.50, 0.12552, 0.06),
        ArylH => (2.42, 0.12552, 0.115),
        Carbonyl => (3.75, 0.43932, 0.51),
        DoubleO => (2.96, 0.87864, -0.43),
        EsterO => (3.00, 0.71128, -0.33),
        Glycol => (3.50, 0.276144, 0.19),
        GlycolH => (2.42, 0.06276, 0.03),
    }
}

// All matches following assignment use only the validated environments above.
pub(super) fn bond(a: Kind, b: Kind) -> (f64, f64) {
    match (a, b) {
        (Alkyl, Alkyl) | (Glycol, Glycol) => (1.529, 2242.624),
        (AlkylH | GlycolH, _) | (_, AlkylH | GlycolH) => (1.090, 2845.12),
        (ArylH, _) | (_, ArylH) => (1.080, 3071.056),
        (Aryl, Aryl) => (1.400, 3924.592),
        (Aryl, Carbonyl) | (Carbonyl, Aryl) => (1.490, 3347.2),
        (DoubleO, _) | (_, DoubleO) => (1.229, 4769.76),
        (EsterO, Carbonyl) | (Carbonyl, EsterO) => (1.327, 1790.752),
        (EsterO, Glycol) | (Glycol, EsterO) => (1.410, 2677.76),
        _ => unreachable!(),
    }
}

pub(super) fn angle(a: Kind, b: Kind, c: Kind) -> (f64, f64) {
    match (a, b, c) {
        (AlkylH | GlycolH, _, AlkylH | GlycolH) => (107.8, 276.144),
        (Alkyl, Alkyl, Alkyl) => (112.7, 488.273),
        (Glycol, Glycol, EsterO) | (EsterO, Glycol, Glycol) => (109.5, 418.4),
        (GlycolH, Glycol, EsterO) | (EsterO, Glycol, GlycolH) => (109.5, 292.88),
        (_, Alkyl | Glycol, _) => (110.7, 313.8),
        (Aryl, Aryl, Aryl) => (120.0, 527.184),
        (ArylH, Aryl, _) | (_, Aryl, ArylH) => (120.0, 292.88),
        (_, Aryl, _) => (120.0, 711.28),
        (DoubleO, Carbonyl, EsterO) | (EsterO, Carbonyl, DoubleO) => (123.4, 694.544),
        (DoubleO, Carbonyl, Aryl) | (Aryl, Carbonyl, DoubleO) => (120.4, 669.44),
        (_, Carbonyl, _) => (111.4, 677.808),
        (_, EsterO, _) => (116.9, 694.544),
        _ => unreachable!(),
    }
}

/// Ryckaert–Bellemans polynomial in cos(φ − π). C4 and C5 vanish here.
pub(super) fn torsion(a: Kind, b: Kind, c: Kind, d: Kind) -> [f64; 4] {
    match (a, b, c, d) {
        (Alkyl, Alkyl, Alkyl, Alkyl) => [2.9288, -1.4644, 0.2092, -1.6736],
        (_, Alkyl, Alkyl, _) | (GlycolH, Glycol, Glycol, GlycolH) => [0.6276, 1.8828, 0., -2.5104],
        (EsterO, Glycol, Glycol, EsterO) => [-1.1506, 1.1506, 0., 0.],
        (_, Glycol, Glycol, _) => [0.97905, 2.93716, 0., -3.91622],
        (_, Aryl, Aryl, _) => [30.334, 0., -30.334, 0.],
        (_, Aryl, Carbonyl, _) | (_, Carbonyl, Aryl, _) => [8.7864, 0., -8.7864, 0.],
        (Aryl, Carbonyl, EsterO, _) | (_, EsterO, Carbonyl, Aryl) => [29.288, -8.368, -20.92, 0.],
        (DoubleO, Carbonyl, EsterO, _) | (_, EsterO, Carbonyl, DoubleO) => [20.92, 0., -20.92, 0.],
        (_, EsterO, Glycol, Glycol) | (Glycol, Glycol, EsterO, _) => {
            [-2.1966, 5.20071, 0.52719, -3.5313]
        }
        (_, EsterO, Glycol, GlycolH) | (GlycolH, Glycol, EsterO, _) => {
            [0.41421, 1.24265, 0., -1.65686]
        }
        _ => unreachable!(),
    }
}
