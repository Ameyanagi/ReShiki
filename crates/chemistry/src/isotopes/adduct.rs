use crate::AtomFacts;
use std::fmt;

/// Ion composition for a mass or isotope preview.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Ion {
    #[default]
    AsDrawn,
    Protonated,
    Ammonium,
    Sodium,
    Potassium,
    Deprotonated,
}

impl fmt::Display for Ion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AsDrawn => "As drawn",
            Self::Protonated => "[M+H]⁺",
            Self::Ammonium => "[M+NH₄]⁺",
            Self::Sodium => "[M+Na]⁺",
            Self::Potassium => "[M+K]⁺",
            Self::Deprotonated => "[M−H]⁻",
        })
    }
}

impl Ion {
    pub const ALL: [Self; 6] = [
        Self::AsDrawn,
        Self::Protonated,
        Self::Ammonium,
        Self::Sodium,
        Self::Potassium,
        Self::Deprotonated,
    ];

    /// Adjust composition only, without predicting a binding site or capping
    /// radicals. Both properties and the envelope use the resulting net charge.
    pub fn apply(self, atoms: &[AtomFacts]) -> Result<Vec<AtomFacts>, String> {
        if self != Self::AsDrawn {
            if atoms.is_empty() {
                return Err("An adduct requires at least one atom.".into());
            }
            if atoms.iter().map(|atom| i32::from(atom.charge)).sum::<i32>() != 0 {
                return Err("This molecule or fragment is already charged. Use As drawn.".into());
            }
        }

        let (atomic_number, hydrogens) = match self {
            Self::AsDrawn => return Ok(atoms.to_vec()),
            Self::Protonated => (1, 0),
            Self::Ammonium => (7, 4),
            Self::Sodium => (11, 0),
            Self::Potassium => (19, 0),
            Self::Deprotonated => {
                let mut ion = atoms.to_vec();
                let removed_charge = if let Some(atom) = ion.iter_mut().find(|a| a.hydrogens > 0) {
                    atom.hydrogens -= 1;
                    0
                } else {
                    let index = ion
                        .iter()
                        .position(|a| a.atomic_number == 1 && a.isotope == 0)
                        .ok_or("[M−H]⁻ requires an unlabelled hydrogen.")?;
                    ion.remove(index).charge
                };
                let first = ion.first_mut().ok_or("Removing H would leave no atoms.")?;
                first.charge =
                    i8::try_from(i16::from(first.charge) + i16::from(removed_charge) - 1)
                        .map_err(|_| "Charge out of range after removing H.")?;
                return Ok(ion);
            }
        };
        let mut ion = Vec::with_capacity(atoms.len() + 1);
        ion.extend_from_slice(atoms);
        ion.push(AtomFacts {
            atomic_number,
            isotope: 0,
            charge: 1,
            hydrogens,
            radical_electrons: 0,
        });
        Ok(ion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{isotopes::envelope, properties};

    const CARBON: AtomFacts = AtomFacts {
        atomic_number: 6,
        isotope: 13,
        charge: 0,
        hydrogens: 0,
        radical_electrons: 0,
    };

    #[test]
    fn positive_adducts_add_natural_isotopes_and_lose_one_electron() {
        // Fixed ¹³C isolates the isotope distribution of the added species.
        let h = 0.0115 / 99.9885;
        for (mode, formula, shift, m_plus_one) in [
            (Ion::Protonated, "¹³CH⁺", 1.00727645209, h),
            (
                Ion::Ammonium,
                "¹³CH₄N⁺",
                18.03382554809,
                4. * h + 0.368 / 99.632,
            ),
            (Ion::Sodium, "¹³CNa⁺", 22.98922070009, 0.),
            (Ion::Potassium, "¹³CK⁺", 38.96315810009, 0.0117 / 93.2581),
        ] {
            let ion = mode.apply(&[CARBON]).unwrap();
            let values = properties(&ion).unwrap();
            assert_eq!(values.display_formula, formula);
            assert!((values.exact_mass - (13.00335484 + shift)).abs() < 1e-9);
            let peaks = envelope(&ion).unwrap();
            assert_eq!(peaks[0].mass, values.exact_mass);
            if mode == Ion::Sodium {
                assert_eq!(peaks.len(), 1);
            } else {
                assert_eq!(peaks[1].offset, 1);
                assert!((peaks[1].relative - 100. * m_plus_one).abs() < 1e-9);
            }
            if mode == Ion::Potassium {
                assert_eq!(peaks[2].offset, 2);
                assert!((peaks[2].mass - peaks[0].mass - 1.99811908).abs() < 1e-9);
                assert!((peaks[2].relative - 100. * 6.7302 / 93.2581).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn deprotonation_removes_only_unlabelled_h_and_keeps_the_electron() {
        let hydrogen = AtomFacts {
            atomic_number: 1,
            isotope: 0,
            ..CARBON
        };
        let deuterium = AtomFacts {
            isotope: 2,
            ..hydrogen
        };
        let ch = AtomFacts {
            hydrogens: 1,
            ..CARBON
        };
        for molecule in [&[ch, deuterium][..], &[CARBON, deuterium, hydrogen]] {
            let ion = Ion::Deprotonated.apply(molecule).unwrap();
            let values = properties(&ion).unwrap();
            assert_eq!(values.display_formula, "¹³C²H⁻");
            assert!((values.exact_mass - (13.00335484 + 2.014101778 + 0.00054857991)).abs() < 1e-9);
            assert_eq!(envelope(&ion).unwrap().len(), 1);
        }
        for isotope in [1, 2, 3] {
            let labelled = AtomFacts {
                isotope,
                ..hydrogen
            };
            assert!(Ion::Deprotonated.apply(&[CARBON, labelled]).is_err());
        }
        assert!(Ion::Deprotonated.apply(&[hydrogen]).is_err());
    }

    #[test]
    fn radical_fragments_keep_their_hydrogen_count_and_charged_ions_require_as_drawn() {
        let methyl = AtomFacts {
            hydrogens: 3,
            radical_electrons: 1,
            ..CARBON
        };
        let ion = Ion::Sodium.apply(&[methyl]).unwrap();
        let values = properties(&ion).unwrap();
        assert_eq!(values.display_formula, "[¹³CH₃Na]•⁺");
        assert_eq!(values.unpaired_electrons, 1);
        assert_eq!(
            properties(&Ion::default().apply(&ion).unwrap()).unwrap(),
            values
        );
        for mode in Ion::ALL {
            if mode != Ion::AsDrawn {
                assert!(mode.apply(&ion).is_err());
            }
        }
    }
}
