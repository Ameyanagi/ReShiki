//! Metal-basis selections and element groups shared by calculation input writers.
use super::{ELEMENTS, Error, Program};

pub const GAMESS_METAL_BASIS_NOTE: &str = "GAMESS: metal ECPs not supported here";

pub(super) fn is_metal_basis_element(number: u8) -> bool {
    // The 3d block and all elements past Kr, including the f block.
    matches!(number, 21..=30 | 37..=118)
}

pub(super) fn element_symbol(number: u8) -> &'static str {
    ELEMENTS
        .get(usize::from(number))
        .map_or("?", |element| element.symbol)
}

pub(super) fn unique_elements(numbers: impl IntoIterator<Item = u8>) -> Vec<u8> {
    let mut numbers: Vec<_> = numbers.into_iter().collect();
    numbers.sort_unstable_by_key(|&number| element_symbol(number));
    numbers.dedup();
    numbers
}

/// The distinct elements eligible for a metal basis, in symbol order.
pub fn metal_elements(numbers: impl IntoIterator<Item = u8>) -> Vec<u8> {
    unique_elements(numbers.into_iter().filter(|&z| is_metal_basis_element(z)))
}

pub(super) fn symbols(numbers: &[u8], separator: &str) -> String {
    numbers
        .iter()
        .map(|&number| element_symbol(number))
        .collect::<Vec<_>>()
        .join(separator)
}

const ECP_PROMPT: &str = "Enter Basis / ECP, or Basis / none";

pub(super) struct MetalBasis<'a> {
    pub basis: &'a str,
    ecp: Option<&'a str>,
}

#[derive(Clone, Copy)]
pub(super) struct Ecp<'a> {
    pub name: &'a str,
    pub applies_to: fn(u8) -> bool,
}

impl<'a> Ecp<'a> {
    pub(super) fn new(name: &'a str, applies_to: fn(u8) -> bool) -> Self {
        Self { name, applies_to }
    }

    pub(super) fn applies(self, number: u8) -> bool {
        (self.applies_to)(number)
    }
}

pub(super) fn has_selection(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty() && !text.eq_ignore_ascii_case("Same as main")
}

impl<'a> MetalBasis<'a> {
    pub(super) fn parse(text: &'a str, metals: &[u8]) -> Result<Option<Self>, Error> {
        let text = text.trim();
        if metals.is_empty() || !has_selection(text) {
            return Ok(None);
        }
        let (basis, ecp) = text.split_once('/').map_or((text, None), |(basis, ecp)| {
            (basis.trim(), Some(ecp.trim()))
        });
        if basis.is_empty() || ecp == Some("") || text.contains(['\n', '\r', '"']) {
            return Err(Error::Invalid(ECP_PROMPT.into()));
        }
        let basis = match basis.to_ascii_uppercase().as_str() {
            "SDD" => "SDD",
            "LANL2DZ" => "LANL2DZ",
            "LANL2TZ(F)" => "LANL2TZ(f)",
            "DEF2-TZVP" | "DEF2TZVP" => "def2-TZVP",
            _ => basis,
        };
        Ok(Some(Self { basis, ecp }))
    }

    pub(super) fn resolve_ecp(
        &self,
        automatic: Option<Ecp<'a>>,
        program: Program,
        elements: &[u8],
    ) -> Result<Option<Ecp<'a>>, Error> {
        let basis = self.basis;
        let selected = match self.ecp {
            Some(name) if name.eq_ignore_ascii_case("none") => {
                if automatic.is_none() && !is_all_electron_basis(program, basis) {
                    return Err(Error::Invalid(format!(
                        "{basis}: use a known all-electron basis with / none"
                    )));
                }
                None
            }
            Some(name) => {
                let applies: fn(u8) -> bool = if is_def2_ecp(name) {
                    past_krypton
                } else {
                    |_| true
                };
                Some(Ecp::new(name, applies))
            }
            None if automatic.is_none()
                && elements.iter().copied().any(past_krypton)
                && !is_all_electron_basis(program, basis) =>
            {
                return Err(Error::Invalid(ECP_PROMPT.into()));
            }
            None => automatic,
        };
        if let Some(required) = automatic {
            let missing: Vec<_> = elements
                .iter()
                .copied()
                .filter(|&z| required.applies(z) && !selected.is_some_and(|ecp| ecp.applies(z)))
                .collect();
            if !missing.is_empty() {
                let atoms = symbols(&missing, ", ");
                return Err(Error::Invalid(format!("{basis} needs an ECP for {atoms}")));
            }
        }
        Ok(selected)
    }
}

pub(super) fn past_krypton(number: u8) -> bool {
    number >= 37
}

fn is_def2_ecp(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "DEF2" | "DEF2-ECP" | "DEF2-SD" | "QZV"
    ) || is_def2_basis(name)
}

pub(super) fn is_def2_basis(basis: &str) -> bool {
    let upper = basis.to_ascii_uppercase();
    let basis = upper.strip_prefix("MA-").unwrap_or(&upper);
    basis.strip_prefix("DEF2").is_some_and(|suffix| {
        !suffix.contains('/') && {
            let suffix = suffix.trim_start_matches('-');
            suffix.starts_with("SV")
                || suffix.starts_with("MSVP")
                || suffix.starts_with("TZ")
                || suffix.starts_with("QZ")
        }
    })
}

pub(super) fn is_recontracted_def2(basis: &str) -> bool {
    let upper = basis.to_ascii_uppercase();
    let reduced = upper.strip_prefix("MA-").unwrap_or(&upper);
    reduced
        .strip_prefix("ZORA-")
        .or_else(|| reduced.strip_prefix("DKH-"))
        .is_some_and(is_def2_basis)
}

pub(super) fn is_all_electron_basis(program: Program, basis: &str) -> bool {
    let upper = basis.to_ascii_uppercase();
    let basis = upper.as_str();
    let unaugmented = basis.strip_prefix("AUG-").unwrap_or(basis);
    if ["STO-", "3-21", "4-31", "6-21", "6-31"]
        .iter()
        .any(|prefix| basis.starts_with(prefix))
        || (unaugmented.starts_with("CC-PV") && unaugmented.ends_with('Z'))
    {
        return true;
    }
    if (unaugmented.starts_with("CC-PV")
        && (unaugmented.ends_with("Z-DK") || unaugmented.ends_with("Z-DK3")))
        || ["ANO-RCC", "SAPPORO-DKH"]
            .iter()
            .any(|prefix| basis.starts_with(prefix))
    {
        return true;
    }
    match program {
        Program::Gaussian => matches!(basis, "UGBS" | "DGDZVP" | "DGDZVP2" | "DGTZVP"),
        Program::Orca => {
            (basis.starts_with("X2C-")
                && ["ALL", "ALL-S", "ALL-2C", "ALL-2C-S"]
                    .iter()
                    .any(|suffix| basis.ends_with(suffix)))
                || basis.starts_with("SARC-")
                || basis.starts_with("SARC2-")
                || is_recontracted_def2(basis)
        }
        _ => false,
    }
}

pub(super) fn main_basis_warning(program: Program, basis: &str, numbers: &[u8]) -> Option<String> {
    let upper = basis.to_ascii_uppercase();
    let basis_name = upper.split_ascii_whitespace().next()?;
    let cc_name = basis_name.strip_prefix("AUG-").unwrap_or(basis_name);
    let last = if basis_name.starts_with("3-21") {
        if program == Program::Orca { 55 } else { 54 }
    } else if ["6-31", "6-21", "4-31"]
        .iter()
        .any(|prefix| basis_name.starts_with(prefix))
        || matches!(
            cc_name,
            "CC-PVDZ" | "CC-PVTZ" | "CC-PVQZ" | "CC-PV5Z" | "CC-PV6Z"
        )
    {
        36
    } else {
        return None;
    };
    let exceptions: &[u8] = match (program, basis_name) {
        (Program::Orca, "CC-PVTZ") => &[39, 47, 79],
        (Program::Orca, "AUG-CC-PVTZ") => &[47, 79],
        _ => &[],
    };
    let unsupported = unique_elements(
        numbers
            .iter()
            .copied()
            .filter(|&z| z > last && !exceptions.contains(&z)),
    );
    if unsupported.is_empty() {
        return None;
    }
    let label = basis.split_ascii_whitespace().next()?;
    let elements = symbols(&unsupported, ", ");
    Some(format!(
        "{label} has no {elements}; pick a heavy-atom basis."
    ))
}

pub(super) fn lanl2dz_covers(number: u8) -> bool {
    matches!(number, 11..=57 | 72..=83)
}
