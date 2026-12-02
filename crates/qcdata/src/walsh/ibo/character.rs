//! Assign qualitative bond character from normalized IAO populations and local p directions.
use super::{IboCharacter, IboKind};
use crate::BasisSet;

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
    let pi = |i, j| super::super::character::transverse_p(basis, xyz, amplitudes, i, j);
    if fraction(a) + fraction(b) >= 0.85 && fraction(b) >= 0.10 {
        let (i, j) = (a.min(b), a.max(b));
        let is_pi = pi(i, j) && pi(j, i);
        let (kind, prefix, dash) = if is_pi {
            (IboKind::Pi, "π", "=")
        } else {
            (IboKind::Sigma, "σ", "–")
        };
        return IboCharacter {
            kind,
            atoms: vec![i, j],
            name: format!("{prefix} {}{dash}{}", atom(i), atom(j)),
        };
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
