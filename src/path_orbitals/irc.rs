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

/// `irc-path.json`, what `ts --out-dir` keeps for `path-orbitals` (schema_version 1):
/// the IRC as the app keeps it, its xTB level and the 1-based bond changes.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sidecar {
    pub schema_version: u32,
    pub verified: bool,
    pub settings: qcdata::XtbSettings,
    pub form: Vec<[usize; 2]>,
    #[serde(rename = "break")]
    pub break_: Vec<[usize; 2]>,
    pub path: qcdata::IrcPath,
    /// `path`'s positions at full precision, which its compact copy rounds to f32.
    pub positions_angstrom: Vec<f64>,
    /// The relaxed ends' positions at full precision, when the path has them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relaxed_ends_angstrom: Vec<Vec<f64>>,
}

impl Sidecar {
    pub fn new(
        verified: bool,
        settings: qcdata::XtbSettings,
        (form, break_): (Vec<[usize; 2]>, Vec<[usize; 2]>),
        path: qcdata::IrcPath,
    ) -> Self {
        Self {
            schema_version: 1,
            verified,
            settings,
            form,
            break_,
            positions_angstrom: path.trajectory.positions_angstrom.clone(),
            relaxed_ends_angstrom: path
                .relaxed_ends
                .iter()
                .flatten()
                .map(|end| end.positions_angstrom.clone())
                .collect(),
            path,
        }
    }

    /// Reads and checks a sidecar, with the path at full precision again.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut sidecar: Self = serde_json::from_slice(bytes)
            .map_err(|error| format!("not a ts irc-path.json: {error}"))?;
        if sidecar.schema_version != 1 {
            return Err(format!(
                "schema_version {}; this version reads 1",
                sidecar.schema_version
            ));
        }
        let positions = &mut sidecar.path.trajectory.positions_angstrom;
        if sidecar.positions_angstrom.len() != positions.len() {
            return Err("positions_angstrom does not match the path".into());
        }
        *positions = std::mem::take(&mut sidecar.positions_angstrom);
        let full = std::mem::take(&mut sidecar.relaxed_ends_angstrom);
        if !full.is_empty() {
            let ends: Vec<_> = sidecar.path.relaxed_ends.iter_mut().flatten().collect();
            if full.len() != ends.len()
                || ends
                    .iter()
                    .zip(&full)
                    .any(|(end, positions)| end.positions_angstrom.len() != positions.len())
            {
                return Err("relaxed_ends_angstrom does not match the path".into());
            }
            for (end, positions) in ends.into_iter().zip(full) {
                end.positions_angstrom = positions;
            }
        }
        sidecar.path.validate().map_err(|error| error.to_string())?;
        let atoms = sidecar.path.trajectory.numbers.len();
        if let Some([i, j]) = sidecar
            .form
            .iter()
            .chain(&sidecar.break_)
            .find(|pair| pair.iter().any(|&a| a == 0 || a > atoms))
        {
            return Err(format!("bond {i}-{j} names no atom of the path"));
        }
        Ok(sidecar)
    }
}
