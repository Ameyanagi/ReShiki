//! A transition-state report's IRC as the path the Path tab and `ts --out-dir` keep.
use crate::qcdata::{self, Frame};
use reshiki_optimize::{
    ANGSTROM_PER_BOHR,
    ts::{self, TsReport},
};

/// Order the negative branch toward the reactant independently of the arbitrary
/// eigenvector sign used to launch the engine's two branches.
pub fn ordered_irc(
    report: &TsReport,
    frame: &Frame,
    has_neb_band: bool,
) -> Result<Option<qcdata::IrcPath>, String> {
    let Some(branches) = &report.irc else {
        return Ok(None);
    };
    use ts::Reached::{Product, Reactant};
    let [plus, minus] = branches;
    let ordered = match (plus.reached, minus.reached) {
        (Reactant, _) => [plus, minus],
        (_, Reactant) | (Product, _) => [minus, plus],
        _ => [plus, minus],
    };
    let points: Vec<_> = ordered[0]
        .path
        .iter()
        .rev()
        .chain(std::iter::once(&report.ts))
        .chain(ordered[1].path.iter())
        .collect();
    let trajectory = |points: &[&ts::Minimum]| qcdata::Trajectory {
        numbers: frame.numbers.clone(),
        isotopes: frame.isotopes.clone(),
        masses_amu: frame.masses_amu.clone(),
        charge: frame.charge,
        multiplicity: frame.multiplicity,
        positions_angstrom: points
            .iter()
            .flat_map(|point| point.positions.iter().map(|x| x * ANGSTROM_PER_BOHR))
            .collect(),
        energies_hartree: points.iter().map(|point| point.energy).collect(),
        labels: Vec::new(),
        minimizer_energies_hartree: Vec::new(),
        cluster_sizes: Vec::new(),
        rmsd_to_best_angstrom: Vec::new(),
    };
    let reached = ordered.map(|branch| match branch.reached {
        ts::Reached::Reactant => qcdata::IrcEndpoint::Reactant,
        ts::Reached::Product => qcdata::IrcEndpoint::Product,
        ts::Reached::Other => qcdata::IrcEndpoint::Other,
    });
    let mut path = qcdata::IrcPath::new(
        trajectory(&points),
        ordered[0].path.len(),
        reached,
        ordered.map(ts::IrcBranch::completed),
        ordered.map(|branch| qcdata::IrcRelaxedEnd {
            energy_hartree: branch.end.energy,
            positions_angstrom: branch
                .end
                .positions
                .iter()
                .map(|x| x * ANGSTROM_PER_BOHR)
                .collect(),
        }),
    )
    .map_err(|error| error.to_string())?;
    if has_neb_band {
        let neb = trajectory(&report.path.iter().collect::<Vec<_>>());
        path.project_neb(&neb, report.climbing_image)
            .map_err(|error| error.to_string())?;
    }
    Ok(Some(path))
}
