//! Pair XYZ geometries with the CLI's worker metadata and separate MO arrays.
use super::{
    Beta, EnergyProfileGeometry, Frame, IrcEndpoint, MAX_ATOMS, OrbitalSet, Orbitals, Path,
    Problem, Scene, Scratch, Source, WalshDiagram, invalid, qcread,
};
use crate::crystal::xyz;
use reshiki_qcdata::{MAX_FRAMES, walsh::OrbitalFrame};
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Method {
    Gfn2,
    Gxtb,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
struct Settings {
    charge: i32,
    uhf: u32,
}

#[derive(Deserialize)]
struct Calculation {
    method: Method,
    settings: Settings,
    orbitals: Orbitals,
    coefficients_alpha: Matrix,
    coefficients_beta: Option<Matrix>,
}

#[derive(Deserialize)]
struct Matrix {
    shape: [usize; 2],
    values: Vec<f64>,
}

impl Matrix {
    fn attach(self, set: &mut OrbitalSet) -> Result<(), Problem> {
        let width = set.energies_hartree.len();
        if width == 0
            || self.shape != [width, width]
            || set.rows.len() != width
            || set.occupations.len() != width
            || width.checked_mul(width) != Some(self.values.len())
            || !set.coefficients.is_empty()
        {
            return Err(invalid(
                "Expected one complete CLI coefficient matrix per spin channel",
            ));
        }
        set.coefficients = self.values;
        Ok(())
    }
}

impl Calculation {
    fn unpack(mut self, lines: &mut xyz::Lines<'_>) -> Result<(Frame, Orbitals), Problem> {
        let header = xyz::header(lines)
            .map_err(|e| invalid(e.to_string()))?
            .ok_or_else(|| invalid("Missing XYZ frame for an orbital calculation"))?;
        if !(1..=MAX_ATOMS).contains(&header.count) {
            return Err(invalid(format!(
                "A scene needs 1 to {MAX_ATOMS} atoms per frame"
            )));
        }
        // A valid shell index alone would not catch extra atoms in the XYZ
        // when the calculation has no frozen-core counts.
        let basis = self
            .orbitals
            .basis
            .as_ref()
            .ok_or_else(|| invalid("Missing xTB basis"))?;
        let centers: std::collections::HashSet<_> =
            basis.shells.iter().map(|shell| shell.atom).collect();
        if centers.len() != header.count {
            return Err(invalid("The xTB basis must cover every XYZ atom"));
        }
        let parsed =
            xyz::read_frame(&header, lines, qcread::xyz_species, |_| Ok(())).map_err(|error| {
                match error {
                    xyz::FrameError::Invalid(e) => invalid(e.to_string()),
                    xyz::FrameError::Incomplete(line) => {
                        invalid(format!("Incomplete XYZ at line {line}"))
                    }
                }
            })?;
        let (atoms, positions_angstrom): (Vec<_>, Vec<_>) = parsed.atoms.into_iter().unzip();
        let (numbers, isotopes) = atoms.into_iter().unzip();
        let frame = Frame {
            numbers,
            positions_angstrom,
            isotopes,
            masses_amu: vec![],
            charge: self.settings.charge,
            multiplicity: self
                .settings
                .uhf
                .checked_add(1)
                .ok_or_else(|| invalid("Invalid number of unpaired electrons"))?,
            drawing_atoms: vec![],
        };
        // The CLI reports unpaired valence electrons. An odd frozen core can
        // give the full molecule a different spin parity.
        let core = self
            .orbitals
            .core_electrons
            .iter()
            .map(|&n| u64::from(n))
            .sum();
        frame
            .validate_valence(core)
            .map_err(|e| invalid(e.to_string()))?;
        self.coefficients_alpha.attach(&mut self.orbitals.alpha)?;
        let beta: f64 = match (
            self.method,
            self.settings.uhf,
            &mut self.orbitals.beta,
            self.coefficients_beta,
        ) {
            (_, 0, Beta::Restricted, None) => 0.,
            (Method::Gfn2, 1.., Beta::SameOrbitals { occupations }, None)
                if occupations.len() == self.orbitals.alpha.rows.len() =>
            {
                occupations.iter().sum()
            }
            (Method::Gxtb, 1.., Beta::Unrestricted(beta), Some(matrix)) => {
                matrix.attach(beta)?;
                beta.occupations.iter().sum()
            }
            _ => {
                return Err(invalid(
                    "Orbital spin channels do not match the xTB method and settings",
                ));
            }
        };
        // Restricted rows already sum both spins. At finite temperature it
        // is the channel total, not each orbital occupation, that is integral.
        let valence = frame.electrons() as f64 - core as f64;
        let expected_beta = if self.settings.uhf == 0 {
            0.
        } else {
            (valence - f64::from(self.settings.uhf)) / 2.
        };
        let alpha = self.orbitals.alpha.occupations.iter().sum::<f64>();
        if (alpha - (valence - expected_beta)).abs() > 1e-6 || (beta - expected_beta).abs() > 1e-6 {
            return Err(invalid(
                "Orbital occupations do not match the XYZ valence electron count and spin",
            ));
        }
        Ok((frame, self.orbitals))
    }
}

impl Scene {
    /// Open one or more XYZ frames with the matching JSON output of
    /// --cli calc --task orbitals. Supply one object, or an array of objects
    /// in XYZ order. The CLI settings supply charge and spin. The caller must
    /// pair each calculation with its original geometry because the CLI omits XYZ.
    ///
    /// On a path, the zero-based reference (default 0) selects the initial
    /// frame and orbital names. Tracking keeps this frame's eigenvectors and
    /// signs and follows them in both directions. This frame occupies the TS
    /// slot in scene metadata. Raw geometries do not identify reactants or products.
    pub fn open_orbitals(
        xyz: &[u8],
        calculations: &[u8],
        reference: Option<usize>,
    ) -> Result<Self, Problem> {
        if xyz.len().saturating_add(calculations.len()) > qcread::MAX_FILE_BYTES {
            return Err(invalid(format!(
                "XYZ and calculations together exceed {} MB",
                qcread::MAX_FILE_BYTES / (1024 * 1024)
            )));
        }
        let xyz = std::str::from_utf8(xyz).map_err(|_| invalid("Expected UTF-8 XYZ input"))?;
        let mut lines = xyz.trim_start_matches('\u{feff}').lines().enumerate();
        let calculations: Vec<Calculation> =
            if calculations.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
                serde_json::from_slice(calculations)
            } else {
                serde_json::from_slice(calculations).map(|calc| vec![calc])
            }
            .map_err(|e| invalid(format!("Expected calc --task orbitals JSON: {e}")))?;
        let count = calculations.len();
        if !(1..=MAX_FRAMES).contains(&count) {
            return Err(invalid(format!(
                "Expected 1 to {MAX_FRAMES} orbital calculations"
            )));
        }
        let reference = reference.unwrap_or(0);
        if reference >= count {
            return Err(invalid(format!(
                "No reference frame {reference} among {count} calculations"
            )));
        }
        let settings = calculations[0].settings;
        let method = calculations[0].method;
        let mut samples = Vec::with_capacity(count);
        let mut frames: Vec<EnergyProfileGeometry> = Vec::with_capacity(count);
        let missing = "The calculation has no coefficients for this orbital".into();
        for (i, calculation) in calculations.into_iter().enumerate() {
            if calculation.method != method || calculation.settings != settings {
                return Err(invalid(
                    "Every path frame must use the same method, charge and spin",
                ));
            }
            let (frame, orbitals) = calculation.unpack(&mut lines)?;
            if i + 1 == count && lines.by_ref().any(|(_, row)| !row.trim().is_empty()) {
                return Err(invalid("Each XYZ frame needs its own orbital calculation"));
            }
            if count == 1 {
                orbitals
                    .validate(&frame)
                    .map_err(|e| invalid(e.to_string()))?;
                return Self::from_parts(
                    0,
                    Source::Result(Box::new(orbitals)),
                    frame,
                    vec![],
                    missing,
                );
            }
            if let Some(first) = frames.first()
                && (frame.numbers != first.frame.numbers || frame.isotopes != first.frame.isotopes)
            {
                return Err(invalid(
                    "The XYZ frames must use the same atoms in the same order",
                ));
            }
            let coordinate = i as f64 - reference as f64;
            samples.push(
                OrbitalFrame::from_worker(i, coordinate, &frame, orbitals)
                    .map_err(|e| invalid(format!("Orbital frame {i}: {e}")))?,
            );
            frames.push(EnergyProfileGeometry {
                frame,
                bonds: vec![],
                forming: vec![],
                breaking: vec![],
            });
        }
        // Following characters needs neighbouring AO overlaps, including each
        // geometry's own g-xTB contractions. It also aligns signs in place.
        let coordinates = samples.iter().map(|s| s.coordinate).collect();
        let mut diagram = WalshDiagram::new(samples);
        diagram
            .follow_from(
                reference,
                |i| Some(frames.get(i)?.frame.positions_angstrom.clone()),
                || false,
            )
            .map_err(|e| invalid(e.to_string()))?;
        let frame = frames[reference].frame.clone();
        let path = Path {
            diagram: diagram.into(),
            exact: true,
            indices: (0..count).collect(),
            frames,
            coordinates,
            ts: reference,
            reactant: None,
            product: None,
            ends: [IrcEndpoint::Other; 2],
            sample: reference,
            current: reference,
            reach: 0.,
            growth: None,
            kept: Scratch::default(),
        };
        Self::from_parts(0, Source::Path(Box::new(path)), frame, vec![], missing)
    }
}
