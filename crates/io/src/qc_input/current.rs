// SPDX-License-Identifier: MIT OR Apache-2.0
//! Magnetic response inputs for external current analysis.
//! See docs/plans/induced-current.md for references and conversion steps.

use super::{Frame, Geometry, Job, Program, Settings, recommended_templates, write};
use reshiki_qcdata::ANGSTROM_PER_BOHR;
use std::fmt::{self, Write};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CurrentPreset {
    #[default]
    GaussianGiao,
    GaussianCsgt,
    OrcaGimic,
    Gimic,
}

impl fmt::Display for CurrentPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::GaussianGiao => "Gaussian GIAO",
            Self::GaussianCsgt => "Gaussian CSGT",
            Self::OrcaGimic => "ORCA / GIMIC",
            Self::Gimic => "GIMIC grid",
        })
    }
}

impl CurrentPreset {
    pub const ALL: [Self; 4] = [
        Self::GaussianGiao,
        Self::GaussianCsgt,
        Self::OrcaGimic,
        Self::Gimic,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Self::GaussianGiao | Self::GaussianCsgt => Program::Gaussian.extension(),
            Self::OrcaGimic | Self::Gimic => "inp",
        }
    }

    pub fn filename(self) -> &'static str {
        match self {
            Self::GaussianGiao | Self::GaussianCsgt => "current.gjf",
            Self::OrcaGimic => "current.inp",
            Self::Gimic => "gimic.inp",
        }
    }

    pub fn guidance(self) -> &'static str {
        match self {
            Self::GaussianGiao => {
                "Before running, configure response matrix export for your external analyzer."
            }
            Self::GaussianCsgt => {
                "Run Gaussian with ACID data output enabled, then generate grids in an external ACID analyzer."
            }
            Self::OrcaGimic => {
                "Check that you can convert ORCA response densities to MOL and XDENS before running GIMIC."
            }
            Self::Gimic => {
                "Supply matching MOL and XDENS files. Check the grid with gimic --dryrun before computing currents."
            }
        }
    }

    /// The axis labels a response calculation and sets the actual field in GIMIC.
    pub fn deck(self, frame: &Frame, axis: &str) -> Result<String, String> {
        if !matches!(axis, "X" | "Y" | "Z") {
            return Err("Choose X, Y or Z for the external field.".into());
        }
        let (program, job) = match self {
            Self::GaussianGiao => (Program::Gaussian, Job::Nmr),
            Self::GaussianCsgt => (Program::Gaussian, Job::RingCurrent),
            Self::OrcaGimic => (Program::Orca, Job::RingCurrent),
            Self::Gimic => {
                frame.validate().map_err(|error| error.to_string())?;
                // Enclose the entire geometry on a half-bohr grid. Keep its original
                // lab frame so the exported vectors can be overlaid directly.
                let mut lo = [f64::INFINITY; 3];
                let mut hi = [f64::NEG_INFINITY; 3];
                for xyz in &frame.positions_angstrom {
                    for ((min, max), coordinate) in lo.iter_mut().zip(&mut hi).zip(xyz) {
                        let bohr = coordinate / ANGSTROM_PER_BOHR;
                        *min = min.min(bohr.floor() - 4.);
                        *max = max.max(bohr.ceil() + 4.);
                    }
                }
                let [x, y, z] = lo;
                let [a, b, c] = hi;
                let (dx, dy, dz) = (a - x, b - y, c - z);
                // GIMIC reserves uppercase X for an automatically chosen axis.
                let field = axis.to_ascii_lowercase();
                let open = frame.multiplicity > 1;
                return Ok(format!(
                    "# {}\n\
                    calc=cdens\n\
                    basis=MOL\n\
                    density=XDENS\n\
                    openshell={open}\n\
                    magnet_axis={field}\n\n\
                    Grid(base) {{\n  origin=[{x:.1}, {y:.1}, {z:.1}]\n  ivec=[1.0, 0.0, 0.0]\n  jvec=[0.0, 1.0, 0.0]\n  length=[{dx:.1}, {dy:.1}, {dz:.1}]\n  spacing=[0.5, 0.5, 0.5]\n}}\n\n\
                    Essential {{\n  acid=on\n}}\n",
                    self.guidance()
                ));
            }
        };
        let template = recommended_templates(program)
            .into_iter()
            .find(|t| t.job == job)
            .ok_or_else(|| format!("The {self} template is unavailable."))?;
        let mut settings = Settings::from_template(
            &template,
            program,
            frame.charge,
            frame.multiplicity,
            format!("{self} response for external current analysis along +{axis}"),
        );
        if self == Self::GaussianGiao {
            settings.extra = "NoSymm".into();
        }
        let geometry = Geometry {
            frame,
            reactant: None,
            product: None,
            result: None,
        };
        let output =
            write(&settings, &geometry, "current", "ReShiki").map_err(|error| error.to_string())?;
        // ORCA interprets ! as a simple keyword line.
        let comment = if program == Program::Orca { '#' } else { '!' };
        let mut text = format!("{comment} {}\n", self.guidance());
        for warning in output.warnings {
            let _ = writeln!(text, "{comment} {warning}");
        }
        text.push_str(&output.main.text);
        Ok(text)
    }
}
