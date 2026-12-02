//! Classify xTB localized orbitals by atomic populations and bond-axis π weight.
use super::{IboCharacter, IboKind};
use crate::BasisSet;

pub(super) fn two_center(larger: f64, smaller: f64) -> bool {
    larger + smaller >= 0.85 && smaller >= 0.10
}

pub(super) fn bond([a, b]: [usize; 2], kind: IboKind, symbols: &[&str]) -> IboCharacter {
    let (prefix, dash) = if kind == IboKind::Pi {
        ("π", "=")
    } else {
        ("σ", "–")
    };
    IboCharacter {
        kind,
        atoms: vec![a, b],
        name: format!(
            "{prefix} {}{}{dash}{}{}",
            symbols[a],
            a + 1,
            symbols[b],
            b + 1
        ),
    }
}

pub(super) fn characterize(
    amplitudes: &[f32],
    charges: &[f32],
    electrons: f32,
    basis: &BasisSet,
    xyz: &[[f64; 3]],
    symbols: &[&str],
) -> IboCharacter {
    let mut order = (0..charges.len()).collect::<Vec<_>>();
    order.sort_by(|&i, &j| charges[j].total_cmp(&charges[i]).then(i.cmp(&j)));
    let fraction = |atom: usize| charges[atom] / electrons;
    let a = order[0];
    let atom = |i: usize| format!("{}{}", symbols[i], i + 1);
    // Fractions apply unchanged to singly occupied spin orbitals.
    // One center holds ≥95%, or ≥85% with only diffuse tails (<10% each).
    // A bond needs ≥85% on two centers and ≥10% on its smaller partner.
    if fraction(a) >= 0.95
        || (fraction(a) >= 0.85 && order.get(1).is_none_or(|&b| fraction(b) < 0.10))
    {
        return IboCharacter {
            kind: IboKind::LonePair,
            atoms: vec![a],
            name: format!("n {}", atom(a)),
        };
    }
    let b = order[1];
    let pi = |i, j| super::super::character::pi_dominant(basis, xyz, amplitudes, i, j);
    if two_center(fraction(a).into(), fraction(b).into()) {
        let pair = [a.min(b), a.max(b)];
        return bond(
            pair,
            if pi(a, b) && pi(b, a) {
                IboKind::Pi
            } else {
                IboKind::Sigma
            },
            symbols,
        );
    }
    // In an aromatic pi system the fourth-power optimum is centered on one
    // atom with appreciable tails on both neighbors. Keep those three centers
    // visible and retain the complete distribution separately on the track.
    order.truncate(3);
    let is_pi = order[1..].iter().all(|&i| pi(a, i) && pi(i, a));
    order.sort_unstable();
    let prefix = if is_pi {
        "delocalized π"
    } else {
        "delocalized"
    };
    let names: Vec<_> = order.iter().map(|&i| atom(i)).collect();
    IboCharacter {
        kind: if is_pi {
            IboKind::DelocalizedPi
        } else {
            IboKind::Delocalized
        },
        atoms: order,
        name: format!("{prefix} {}", names.join("–")),
    }
}
