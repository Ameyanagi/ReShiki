use super::{Parity, WalshDiagram};
use crate::HARTREE_TO_EV;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Configuration {
    Thermal,
    /// Qualitative promotion on the same ground-state tracks. No excited-state energy is computed.
    Photoexcited,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Forbidden {
        occupied_track: usize,
        virtual_track: usize,
        distance_angstrom: f64,
        occupied_label: String,
        virtual_label: String,
        product_character: Option<String>,
    },
    Allowed {
        smallest_gap_ev: f64,
        distance_angstrom: f64,
    },
    Unknown {
        reason: String,
    },
}

impl Verdict {
    pub fn text(&self, config: Configuration) -> String {
        match self {
            Self::Unknown { reason } => reason.clone(),
            Self::Forbidden {
                distance_angstrom,
                occupied_label,
                virtual_label,
                product_character,
                ..
            } => {
                let state = if config == Configuration::Thermal {
                    "thermal"
                } else {
                    "qualitative promotion"
                };
                let product = product_character
                    .as_deref()
                    .map_or(String::new(), |name| format!(" → product {name}"));
                format!(
                    "Symmetry-forbidden ({state}) · occupied {occupied_label}{product}, crosses empty {virtual_label} at {distance_angstrom:.2} Å"
                )
            }
            Self::Allowed {
                smallest_gap_ev, ..
            } if config == Configuration::Thermal => format!(
                "Symmetry-allowed · every occupied orbital stays occupied (smallest gap {smallest_gap_ev:.2} eV)"
            ),
            Self::Allowed { .. } => {
                "Symmetry-allowed · one electron on each promoted frontier track (qualitative)"
                    .into()
            }
        }
    }
}

impl WalshDiagram {
    // Rank from electron count, insensitive to Fermi smearing at a crossing.
    fn filled_levels(&self) -> Option<usize> {
        let first = self.frames.first()?;
        let [s] = first.channels.as_slice() else {
            return None;
        };
        if !s.shared_beta.is_empty() {
            return None;
        }
        let pairs = s.occupations.iter().sum::<f64>() * 0.5;
        let filled = pairs.round() as usize;
        (filled > 0 && filled < s.occupations.len() && (pairs - filled as f64).abs() < 1e-4)
            .then_some(filled)
    }

    /// Energy-order HOMO of a closed-shell scan, including when Fermi smearing
    /// gives the LUMO a nonzero thermal occupation.
    pub fn scan_homo(&self) -> Option<usize> {
        self.symmetry.as_ref()?;
        self.filled_levels()?.checked_sub(1)
    }

    /// Thermal SCF occupation, or the idealized promoted reactant configuration followed
    /// diabatically on the same tracks (including after their energy ranks exchange).
    pub fn scan_occupation(
        &self,
        config: Configuration,
        track: usize,
        sample: usize,
    ) -> Option<f64> {
        let t = self.tracks.get(track)?;
        self.spectrum(t, sample)?;
        if config == Configuration::Thermal {
            return Some(self.point(t, sample)?.occupation);
        }
        let filled = self.filled_levels()?;
        let level = *t.levels.first()? as usize;
        Some(if level + 1 == filled || level == filled {
            1.
        } else if level < filled {
            2.
        } else {
            0.
        })
    }

    /// Diagnose symmetry-distinct exchanges through the thermal HOMO/LUMO gap.
    /// An exchange of the two singly occupied promoted tracks preserves that configuration.
    pub fn scan_verdict(&self, config: Configuration) -> Verdict {
        let unknown = |reason: &str| Verdict::Unknown {
            reason: reason.into(),
        };
        let Some(sym) = &self.symmetry else {
            return unknown("No scan symmetry labels are available");
        };
        if let Some(reason) = &sym.unavailable {
            return unknown(reason);
        }
        if sym
            .expectations
            .iter()
            .all(|&x| matches!(Parity::from_expectation(x), Parity::Mixed(_)))
        {
            return unknown("No orbital has a resolved mirror label");
        }
        let Some(h) = self.filled_levels() else {
            return unknown("A closed-shell reactant with occupied and empty levels is required");
        };
        let mut gap = f64::INFINITY;
        let mut where_gap = 0.;
        let mut unresolved = false;
        for (k, f) in self.frames.iter().enumerate() {
            let e = &f.channels[0].energies_hartree;
            let current = (e[h] - e[h - 1]) * HARTREE_TO_EV;
            if current < gap {
                gap = current;
                where_gap = f.coordinate;
            }
            if k == 0 {
                continue;
            }
            let old = &self.frames[k - 1];
            let frontier_moves = |t: &super::super::CharacterTrack, occupied: bool| {
                (t.levels[0] < h as u32) == occupied
                    && (t.levels[k - 1] < h as u32) == occupied
                    && (t.levels[k] < h as u32) != occupied
            };
            for (ti, t) in self
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| frontier_moves(t, true))
            {
                for (ui, u) in self
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, u)| frontier_moves(u, false))
                {
                    if config == Configuration::Photoexcited
                        && self.scan_occupation(config, ti, 0)
                            == self.scan_occupation(config, ui, 0)
                    {
                        continue;
                    }
                    let labels = |track, sample| {
                        sym.parities(track, sample)
                            .map(|p| p.map(Parity::symbol).collect::<String>())
                            .unwrap_or_default()
                    };
                    let a = labels(ti, k - 1);
                    let b = labels(ui, k - 1);
                    let distinct = a
                        .chars()
                        .zip(b.chars())
                        .zip(labels(ti, k).chars().zip(labels(ui, k).chars()))
                        .any(|((a, b), (c, d))| a != b && a != '?' && b != '?' && a == c && b == d);
                    if !distinct {
                        unresolved = true;
                        continue;
                    }
                    let before = &old.channels[0].energies_hartree;
                    let g0 = before[u.levels[k - 1] as usize] - before[t.levels[k - 1] as usize];
                    let g1 = e[t.levels[k] as usize] - e[u.levels[k] as usize];
                    let fraction = if g0 + g1 > 0. { g0 / (g0 + g1) } else { 0.5 };
                    return Verdict::Forbidden {
                        occupied_track: ti,
                        virtual_track: ui,
                        distance_angstrom: old.coordinate
                            + fraction * (f.coordinate - old.coordinate),
                        occupied_label: a,
                        virtual_label: b,
                        product_character: t.end_character.as_ref().map(|l| l.name.clone()),
                    };
                }
            }
        }
        if unresolved {
            return unknown("A frontier exchange has no resolved opposite mirror labels");
        }
        Verdict::Allowed {
            smallest_gap_ev: gap,
            distance_angstrom: where_gap,
        }
    }
}
