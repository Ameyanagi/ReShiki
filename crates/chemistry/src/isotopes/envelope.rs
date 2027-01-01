use crate::{AtomFacts, ELEMENTS, ISOTOPES, properties};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct Peak {
    /// Signed nominal mass difference from the formula's most common isotopes.
    pub offset: i32,
    /// Abundance-weighted centroid in Da, including the ion's electron correction.
    pub mass: f64,
    /// Intensity relative to the most intense bin (100).
    pub relative: f64,
}

/// Preview the 12 strongest nominal peaks at or above 0.001% relative intensity,
/// ordered by offset. Explicit isotope labels are fixed. Unknown nuclides and
/// missing natural abundances cannot give a meaningful envelope.
pub fn envelope(atoms: &[AtomFacts]) -> Result<Vec<Peak>, String> {
    if atoms.is_empty() {
        return Err("An isotope envelope requires at least one atom".into());
    }
    let reference = properties(atoms)?.exact_mass;
    let mut counts = BTreeMap::<u8, u32>::new();
    for atom in atoms {
        if atom.atomic_number == 0 {
            return Err("No isotope distribution for a dummy atom".into());
        }
        if atom.isotope == 0 {
            *counts.entry(atom.atomic_number).or_default() += 1;
        } else if ISOTOPES
            .binary_search_by_key(&(atom.atomic_number, atom.isotope), |&(n, i, _)| (n, i))
            .is_err()
        {
            // properties() deliberately approximates unknown nuclides by mass number.
            return Err(format!("Unknown isotope mass number {}", atom.isotope));
        }
        if atom.hydrogens > 0 {
            *counts.entry(1).or_default() += u32::from(atom.hydrogens);
        }
    }

    // Convolve only mass differences so fixed labels and ion corrections are
    // applied once and the unshifted mass retains the precision of properties().
    let mut peaks = vec![Peak {
        offset: 0,
        mass: 0.,
        relative: 100.,
    }];
    for (number, mut count) in counts {
        let element = ELEMENTS.get(usize::from(number)).ok_or("Unknown element")?;
        let symbol = element.symbol;
        let source = symbol
            .parse()
            .map_err(|_| format!("Unknown element {symbol}"))?;
        let mut power = Vec::new();
        let start = ISOTOPES.partition_point(|&(n, _, _)| n < number);
        for &(n, isotope, mass) in ISOTOPES.iter().skip(start) {
            if n != number {
                break;
            }
            let relative = cosmolkit_core::isotope_abundance(source, isotope)
                .map_err(|error| error.to_string())?;
            if relative > 0. {
                power.push(Peak {
                    offset: i32::from(isotope) - i32::from(element.common_isotope),
                    mass: mass - element.exact,
                    relative,
                });
            }
        }
        if power.is_empty() {
            return Err(format!("No natural isotope abundances for {symbol}"));
        }
        // Binary exponentiation keeps the number of convolutions logarithmic
        // even for fragments with many identical atoms or attached hydrogens.
        while count > 0 {
            if count & 1 != 0 {
                peaks = convolve(&peaks, &power);
            }
            count >>= 1;
            if count > 0 {
                power = convolve(&power, &power);
            }
        }
    }
    peaks.truncate(12);
    peaks.retain(|peak| peak.relative >= 0.001);
    peaks.sort_unstable_by_key(|peak| peak.offset);
    for peak in &mut peaks {
        peak.mass += reference;
    }
    Ok(peaks)
}

fn convolve(left: &[Peak], right: &[Peak]) -> Vec<Peak> {
    let mut bins = BTreeMap::<i32, (f64, f64)>::new();
    for a in left {
        for b in right {
            let weight = a.relative * b.relative;
            let (total, moment) = bins.entry(a.offset + b.offset).or_default();
            *total += weight;
            *moment += weight * (a.mass + b.mass);
        }
    }
    // Keep a wider intermediate envelope so neighbouring tails can still
    // contribute to the display bins, even when the base peak moves away from M.
    let strongest = bins.values().map(|&(weight, _)| weight).fold(0., f64::max);
    let mut peaks: Vec<_> = bins
        .into_iter()
        .filter(|&(_, (weight, _))| weight > strongest * 1e-14)
        .map(|(offset, (weight, moment))| Peak {
            offset,
            mass: moment / weight,
            relative: weight / strongest * 100.,
        })
        .collect();
    peaks.sort_by(|a, b| b.relative.total_cmp(&a.relative));
    peaks.truncate(64);
    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(atomic_number: u8) -> AtomFacts {
        AtomFacts {
            atomic_number,
            isotope: 0,
            charge: 0,
            hydrogens: 0,
            radical_electrons: 0,
        }
    }

    #[test]
    fn boron_has_a_lighter_peak_and_chlorine_skips_m_plus_one() {
        let boron = envelope(&[atom(5)]).unwrap();
        assert_eq!(boron.iter().map(|p| p.offset).collect::<Vec<_>>(), [-1, 0]);
        assert!((boron[0].mass - 10.012937).abs() < 1e-9);
        assert!((boron[0].relative - 100. * 19.9 / 80.1).abs() < 1e-9);
        let chlorine = envelope(&[atom(17)]).unwrap();
        assert_eq!(
            chlorine.iter().map(|p| p.offset).collect::<Vec<_>>(),
            [0, 2]
        );
        assert!((chlorine[1].mass - 36.96590259).abs() < 1e-9);
        assert!((chlorine[1].relative - 100. * 24.22 / 75.78).abs() < 1e-9);
    }

    #[test]
    fn dibromine_base_peak_is_m_plus_two() {
        let peaks = envelope(&[atom(35); 2]).unwrap();
        assert_eq!(
            peaks.iter().map(|p| p.offset).collect::<Vec<_>>(),
            [0, 2, 4]
        );
        assert_eq!(peaks[1].relative, 100.);
        assert!((peaks[1].mass - (78.9183371 + 80.9162906)).abs() < 1e-9);
        assert!((peaks[2].relative - 50. * 49.31 / 50.69).abs() < 1e-9);
    }

    #[test]
    fn same_nominal_offset_uses_the_weighted_centroid() {
        let atoms = [atom(6), atom(7)];
        let peaks = envelope(&atoms).unwrap();
        let c13 = 1.07 * 99.632;
        let n15 = 98.93 * 0.368;
        let centroid = (c13 * (13.00335484 + 14.003074) + n15 * (12. + 15.0001089)) / (c13 + n15);
        assert_eq!(peaks[1].offset, 1);
        assert!((peaks[1].mass - centroid).abs() < 1e-9);
        assert!((peaks[1].relative - 100. * (c13 + n15) / (98.93 * 99.632)).abs() < 1e-9);
    }

    #[test]
    fn fixed_labels_and_charge_leave_only_the_attached_hydrogen_distribution() {
        for charge in [-1, 0, 2] {
            let carbon = AtomFacts {
                isotope: 13,
                charge,
                radical_electrons: 1,
                ..atom(6)
            };
            let deuterium = AtomFacts {
                isotope: 2,
                ..atom(1)
            };
            let atoms = [
                AtomFacts {
                    hydrogens: 1,
                    ..carbon
                },
                deuterium,
            ];
            let peaks = envelope(&atoms).unwrap();
            assert_eq!(peaks, envelope(&[carbon, deuterium, atom(1)]).unwrap());
            assert_eq!(peaks.len(), 2);
            assert_eq!(peaks[0].mass, properties(&atoms).unwrap().exact_mass);
            assert!((peaks[1].mass - peaks[0].mass - (2.014101778 - 1.007825032)).abs() < 1e-9);
            assert!((peaks[1].relative - 100. * 0.0115 / 99.9885).abs() < 1e-9);
        }
    }

    #[test]
    fn rejects_missing_data_but_accepts_a_known_radioactive_label() {
        assert!(envelope(&[]).is_err());
        assert!(envelope(&[atom(0)]).is_err());
        assert!(envelope(&[atom(255)]).is_err());
        assert!(envelope(&[atom(43)]).is_err());
        assert!(
            envelope(&[AtomFacts {
                isotope: 2,
                ..atom(6)
            }])
            .is_err()
        );
        let tc = [AtomFacts {
            isotope: 99,
            ..atom(43)
        }];
        assert_eq!(
            envelope(&tc).unwrap(),
            [Peak {
                offset: 0,
                mass: properties(&tc).unwrap().exact_mass,
                relative: 100.
            }]
        );
    }

    #[test]
    fn large_distributions_follow_the_mode_and_stay_bounded() {
        let peaks = envelope(&[atom(6); 10_000]).unwrap();
        assert_eq!(peaks.len(), 12);
        assert!(peaks.iter().any(|p| p.offset == 107 && p.relative == 100.));
        assert!(
            peaks
                .iter()
                .all(|p| p.mass.is_finite() && (0.001..=100.).contains(&p.relative))
        );
    }
}
