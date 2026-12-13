//! Apply a method's capabilities to the options supplied by clients.

#[cfg(any(not(target_arch = "wasm32"), test))]
use reshiki_qcdata::SolventCorrection;
use reshiki_qcdata::{Solvent, SolventModel, SolventSupport, XtbMethod};

pub fn accepts_spin(method: XtbMethod, unpaired: u32) -> bool {
    unpaired == 0 || method.capabilities().open_shell
}

pub fn supports_scf(method: XtbMethod) -> bool {
    method.capabilities().orbitals
}

pub fn supports_solvent(method: XtbMethod) -> bool {
    method.capabilities().solvent != SolventSupport::None
}

/// Only read SCF overrides when the method uses them.
pub fn scf_options<T>(method: XtbMethod, read: impl FnOnce() -> T) -> Option<T> {
    supports_scf(method).then(read)
}

pub fn solvent(model: SolventModel, name: &str) -> Solvent {
    Solvent {
        model,
        name: name.to_lowercase(),
        state: Default::default(),
        correction: None,
    }
}

#[cfg(any(not(target_arch = "wasm32"), test))]
pub fn solvent_correction(method: XtbMethod) -> Option<SolventCorrection> {
    (method.capabilities().solvent == SolventSupport::Gfn2Correction)
        .then_some(SolventCorrection::Gfn2)
}

/// The ALPB solvent a calculation level runs in: the GUI Level block and
/// `ts --alpb` both use it. g-xTB adds the GFN2-xTB solvation energy.
#[cfg(any(not(target_arch = "wasm32"), test))]
pub fn alpb(method: XtbMethod, name: &str) -> Solvent {
    Solvent {
        correction: solvent_correction(method),
        ..solvent(SolventModel::Alpb, name)
    }
}

/// Warns when an odd core puts the method's valence spin, `uhf` unpaired
/// electrons, a parity away from the molecule's full electron count: "GFN2-xTB
/// keeps Ce's 4f electron in its core: calculated as 0 unpaired valence
/// electrons." `core` is per atom. Only GFN2's Ce, Nd, Sm, Gd, Dy, Er and Yb
/// have odd cores, each holding the 4f electrons beyond xenon's 54.
pub fn valence_spin_warning(
    method: XtbMethod,
    numbers: &[u8],
    core: &[u32],
    uhf: u32,
) -> Option<String> {
    if core.iter().sum::<u32>() % 2 == 0 {
        return None;
    }
    let mut odd: Vec<(u8, u32)> = numbers
        .iter()
        .zip(core)
        .filter(|(_, core)| *core % 2 == 1)
        .map(|(&z, &core)| (z, core))
        .collect();
    odd.sort_unstable();
    odd.dedup();
    let symbol = |z: u8| {
        reshiki_model::editing::ELEMENTS
            .get(usize::from(z).wrapping_sub(1))
            .copied()
            .unwrap_or("?")
    };
    let held = match odd.as_slice() {
        [(z, 55)] => format!("{}'s 4f electron", symbol(*z)),
        [(z, _)] => format!("{}'s 4f electrons", symbol(*z)),
        _ => {
            let symbols: Vec<_> = odd.iter().map(|(z, _)| symbol(*z)).collect();
            format!("the 4f electrons of {}", symbols.join(" and "))
        }
    };
    let plural = if uhf == 1 { "" } else { "s" };
    Some(format!(
        "{} keeps {held} in its core: calculated as {uhf} unpaired valence electron{plural}.",
        method.label()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_field_is_closed_shell_without_scf_or_solvent() {
        assert!(accepts_spin(XtbMethod::GfnFf, 0));
        assert!(!accepts_spin(XtbMethod::GfnFf, 1));
        assert_eq!(scf_options::<()>(XtbMethod::GfnFf, || unreachable!()), None);
        assert!(!supports_solvent(XtbMethod::GfnFf));
    }

    #[test]
    fn gxtb_uses_only_the_gfn2_solvent_correction() {
        assert!(accepts_spin(XtbMethod::GXtb, 1));
        assert_eq!(scf_options(XtbMethod::GXtb, || 500.0), Some(500.0));
        assert!(supports_solvent(XtbMethod::GXtb));
        assert_eq!(
            solvent_correction(XtbMethod::GXtb),
            Some(SolventCorrection::Gfn2)
        );
        assert_eq!(solvent_correction(XtbMethod::Gfn2Xtb), None);
    }

    #[test]
    fn an_odd_core_warns_with_the_element_and_the_valence_spin() {
        assert_eq!(
            valence_spin_warning(XtbMethod::Gfn2Xtb, &[58, 9, 9, 9], &[55, 2, 2, 2], 0).as_deref(),
            Some(
                "GFN2-xTB keeps Ce's 4f electron in its core: calculated as 0 unpaired valence electrons."
            )
        );
        assert_eq!(
            valence_spin_warning(XtbMethod::Gfn2Xtb, &[60, 58, 58, 8], &[57, 55, 55, 2], 1)
                .as_deref(),
            Some(
                "GFN2-xTB keeps the 4f electrons of Ce and Nd in its core: calculated as 1 unpaired valence electron."
            )
        );
        // Even cores, as in water or Ce₂O₃, keep both counts' parity.
        assert_eq!(
            valence_spin_warning(XtbMethod::Gfn2Xtb, &[8, 1, 1], &[2, 0, 0], 0),
            None
        );
        assert_eq!(
            valence_spin_warning(
                XtbMethod::Gfn2Xtb,
                &[58, 58, 8, 8, 8],
                &[55, 55, 2, 2, 2],
                0
            ),
            None
        );
    }
}
