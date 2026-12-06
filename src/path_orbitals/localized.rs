//! IBO track names in the calculation's format, with the path's atom names.
use crate::qcdata::Spin;
use crate::qcdata::walsh::{IboCharacter, IboKind, IboTrack, WalshDiagram};
use std::sync::Arc;

/// Rows listed before "Show more".
pub const TOP: usize = 5;
/// Smaller changes, in e, stay collapsed.
pub const LISTED_CHANGE: f32 = 0.1;

/// Tracks listed before "Show more": the top few that change by at least 0.1 e.
pub fn listed(diagram: &WalshDiagram) -> usize {
    diagram
        .ibos
        .iter()
        .take(TOP)
        .take_while(|t| t.transferred_charge >= LISTED_CHANGE)
        .count()
}

/// Each sample's coordinate and the track's change from the first sample's
/// populations, in e: half the summed absolute change over the atoms.
pub fn population_change(d: &WalshDiagram, rank: usize) -> Vec<(f64, f32)> {
    let Some(track) = d.ibos.get(rank) else {
        return vec![];
    };
    let atoms = track.charges.len().checked_div(d.frames.len()).unwrap_or(0);
    let Some(first) = track.charges.get(..atoms).filter(|_| atoms > 0) else {
        return vec![];
    };
    d.frames
        .iter()
        .zip(track.charges.chunks_exact(atoms))
        .map(|(frame, charges)| {
            let change = first.iter().zip(charges).map(|(a, b)| (a - b).abs());
            (frame.coordinate, 0.5 * change.sum::<f32>())
        })
        .collect()
}

/// One path atom's name: its drawn map number, or, marked with "#", its
/// calculation index when no drawn map number identifies it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Name {
    pub symbol: &'static str,
    pub number: u32,
    pub drawn: bool,
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mark = if self.drawn { "" } else { "#" };
        write!(f, "{}{mark}{}", self.symbol, self.number)
    }
}

/// Each path atom's name, in path order.
pub type Names = Arc<[Name]>;

/// A character named with the drawing's atom numbers, in the calculation's format:
/// "n O3", "σ O3–C4", "π C1=C2", "delocalized π C4–C5–C6".
pub fn named(c: &IboCharacter, names: &[Name]) -> String {
    let Some(mut atoms) = c
        .atoms
        .iter()
        .map(|&i| names.get(i).copied())
        .collect::<Option<Vec<_>>>()
    else {
        return c.name.clone();
    };
    atoms.sort_by_key(|n| (!n.drawn, n.number));
    let atoms: Vec<_> = atoms.iter().map(Name::to_string).collect();
    match c.kind {
        IboKind::LonePair => format!("n {}", atoms.join("")),
        IboKind::Sigma => format!("σ {}", atoms.join("–")),
        IboKind::Pi => format!("π {}", atoms.join("=")),
        IboKind::Delocalized => format!("delocalized {}", atoms.join("–")),
        IboKind::DelocalizedPi => format!("delocalized π {}", atoms.join("–")),
    }
}

/// "π C1=C2 → σ C1–C6 · 0.95 e".
pub fn label(track: &IboTrack, names: &[Name]) -> String {
    let name = |c: &crate::qcdata::walsh::IboChange| named(&c.character, names);
    // The calculation's characters decide whether there is a change, not the names.
    let mut label = match (track.changes.first(), track.changes.last()) {
        (Some(first), Some(last)) if first.character != last.character => {
            format!("{} → {}", name(first), name(last))
        }
        (Some(first), _) => name(first),
        _ => String::new(),
    };
    match track.spin {
        Some(Spin::Alpha) => label.push_str(" (α)"),
        Some(Spin::Beta) => label.push_str(" (β)"),
        None => {}
    }
    format!("{label} · {:.2} e", track.transferred_charge)
}

/// The calculation's zero-based IRC frames, numbered as the scrubber shows them.
pub fn plain(warning: &str) -> String {
    let warning = warning
        .replace("IBOs unavailable", "Localized orbitals unavailable")
        .replace("IBO-style localization", "Localization");
    let mut out = String::with_capacity(warning.len());
    let mut rest = warning.as_str();
    while let Some(at) = rest.find("frame ") {
        let (head, tail) = rest.split_at(at + "frame ".len());
        out.push_str(head);
        let digits = tail.len() - tail.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (number, after) = tail.split_at(digits);
        match number.parse::<usize>() {
            Ok(n) => out.push_str(&(n + 1).to_string()),
            Err(_) => out.push_str(number),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}
