//! Program-specific starting points and output checks for calculation inputs.
use super::{ExcitedStateSettings, Job, Program, Refinement, Solvation, Template};

/// Presets for the dialog. Legacy template numbers used by the CLI stay stable.
pub fn recommended_templates(program: Program) -> Vec<Template> {
    use Job::*;
    let entries: &[(&str, &str, &str, Job, &str)] = match program {
        Program::Gaussian => &[
            (
                "Optimize + check minimum",
                "B3LYP-D3BJ",
                "def2-SVP",
                OptFreq,
                "",
            ),
            (
                "Refine electronic energy",
                "PBE0-D3BJ",
                "def2-TZVPP",
                SinglePoint,
                "",
            ),
            (
                "Find TS from a guess",
                "B3LYP-D3BJ",
                "def2-TZVP",
                TransitionState,
                "",
            ),
            (
                "UV–vis excitations",
                "CAM-B3LYP",
                "def2-TZVP",
                ExcitedStates,
                "",
            ),
            ("NMR shieldings", "PBE0", "def2-TZVP", Nmr, ""),
            (
                "ACID / ring current · CSGT",
                "PBE0",
                "def2-TZVP",
                RingCurrent,
                "",
            ),
            (
                "Coupled-cluster benchmark",
                "CCSD(T)",
                "cc-pVTZ",
                SinglePoint,
                "",
            ),
            (
                "Optimize + refine energy",
                "B3LYP-D3BJ",
                "def2-SVP",
                TwoLevel,
                "",
            ),
        ],
        Program::Orca => &[
            ("Optimize + check minimum", "r2SCAN-3c", "", OptFreq, ""),
            (
                "Refine electronic energy",
                "wB97M-V",
                "def2-TZVPP",
                SinglePoint,
                "def2/J RIJCOSX",
            ),
            ("Find TS from a guess", "r2SCAN-3c", "", TransitionState, ""),
            (
                "UV–vis excitations",
                "CAM-B3LYP",
                "def2-TZVP",
                ExcitedStates,
                "def2/J RIJCOSX",
            ),
            ("NMR shieldings", "PBE0", "def2-TZVP", Nmr, ""),
            ("Ring current · GIMIC", "PBE0", "def2-TZVP", RingCurrent, ""),
            (
                "Coupled-cluster benchmark",
                "DLPNO-CCSD(T1)",
                "def2-TZVPP",
                SinglePoint,
                "",
            ),
            ("Optimize + refine energy", "r2SCAN-3c", "", TwoLevel, ""),
        ],
        Program::Gamess => &[
            (
                "Optimize + check minimum",
                "B3LYP-D3BJ",
                "cc-pVTZ",
                OptFreq,
                "",
            ),
            (
                "Refine electronic energy",
                "B3LYP-D3BJ",
                "cc-pVTZ",
                SinglePoint,
                "",
            ),
            (
                "Find TS from a guess",
                "B3LYP-D3BJ",
                "cc-pVTZ",
                TransitionState,
                "",
            ),
        ],
        Program::Xyz => return Vec::new(),
    };
    entries
        .iter()
        .chain(&[("HF quick check", "HF", "6-31G(d)", SinglePoint, "")])
        .map(|&(name, method, basis, job, extra)| Template {
            name: name.into(),
            method: method.into(),
            basis: basis.into(),
            metal_basis: String::new(),
            job,
            excited_states: ExcitedStateSettings::default(),
            refinement: (job == TwoLevel).then(|| Refinement::for_program(program)),
            cores: 8,
            memory_gb: 16,
            extra: extra.into(),
            solvation: Solvation::GasPhase,
            only: Some(program),
        })
        .collect()
}

/// One check to perform on the output for the selected job.
pub fn output_check(job: Job, method: &str) -> &'static str {
    match job {
        Job::SinglePoint if method.to_ascii_uppercase().contains("CCSD(T") => {
            "Check single-reference diagnostics and basis convergence."
        }
        Job::SinglePoint => "Compare energies at the same level and check basis convergence.",
        Job::Optimize => "Check that the optimizer converged.",
        Job::OptFreq | Job::Frequencies => "Check for zero imaginary modes at a minimum.",
        Job::TransitionState | Job::Qst2 | Job::Qst3 | Job::NebTs => {
            "Check for one imaginary mode along the reaction, then verify both endpoints."
        }
        Job::Irc => "Check that both directions connect the intended endpoints.",
        Job::ExcitedStates => "Check that the requested roots cover the spectrum.",
        Job::Nmr => "Reference the shieldings to obtain chemical shifts.",
        Job::RingCurrent => {
            "Check the response data and field direction before generating current grids externally."
        }
        Job::Stability => "Check stability and re-optimize if a lower SCF solution is found.",
        Job::Hirshfeld | Job::Nbo | Job::Nbo7 => "Compare charges from the same population scheme.",
        Job::TwoLevel => "Check the frequencies before using the refined energy.",
    }
}
