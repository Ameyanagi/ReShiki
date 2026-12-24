//! Public molecular inputs and the editor's full-fidelity job transport.

use super::geometry;
use reshiki_qcdata::Frame;
use reshiki_xtb_jobs::run::{Job, Properties, encode_report, run_browser};
use reshiki_xtb_worker::browser::{MAX_ATOMS, MAX_HESSIAN_ATOMS};
use reshiki_xtb_worker::protocol::{Engine, Method, OrbitalOutput};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Input {
    Smiles(String),
    Drawing {
        rsk: String,
    },
    Coordinates {
        numbers: Vec<u8>,
        positions: Vec<[f64; 3]>,
        #[serde(default)]
        charge: i32,
        uhf: Option<u32>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    input: Input,
    method: Option<Method>,
    #[serde(default)]
    optimize: bool,
    #[serde(default)]
    frequencies: bool,
    max_steps: Option<usize>,
}

impl Request {
    fn into_job(self) -> Result<Job, String> {
        let limit = if self.frequencies {
            MAX_HESSIAN_ATOMS
        } else {
            MAX_ATOMS
        };
        let frame = match self.input {
            Input::Smiles(smiles) => geometry::from_smiles(&smiles, limit)?,
            Input::Drawing { rsk } => geometry::from_drawing(&rsk, limit)?,
            Input::Coordinates {
                numbers,
                positions,
                charge,
                uhf,
            } => {
                let unpaired = uhf.unwrap_or_else(|| {
                    let electrons =
                        numbers.iter().copied().map(i64::from).sum::<i64>() - i64::from(charge);
                    electrons.rem_euclid(2) as u32
                });
                Frame {
                    numbers,
                    positions_angstrom: positions,
                    charge,
                    multiplicity: unpaired
                        .checked_add(1)
                        .ok_or("Invalid unpaired electron count")?,
                    drawing_atoms: vec![],
                    isotopes: vec![],
                    masses_amu: vec![],
                }
            }
        };
        let masses = if !self.frequencies {
            None
        } else if frame.masses_amu.is_empty() {
            reshiki_model::science::isotope_masses(&frame)
        } else {
            Some(frame.masses_amu)
        };
        let isotope_labels = if masses.is_some() {
            frame
                .numbers
                .iter()
                .enumerate()
                .map(|(i, &z)| {
                    u32::from(z) * 1000
                        + u32::from(frame.isotopes.get(i).copied().unwrap_or_default())
                })
                .collect()
        } else {
            vec![]
        };
        Ok(Job {
            numbers: frame.numbers,
            positions: frame.positions_angstrom,
            charge: frame.charge,
            uhf: frame.multiplicity - 1,
            method: self.method.unwrap_or(Method::Gfn2),
            optimize: self.optimize,
            frequencies: self.frequencies,
            masses,
            isotope_labels,
            max_steps: self.max_steps,
            threads: 1,
            tight: self.frequencies,
            properties: Some(Properties {
                gradient: true,
                bond_orders: false,
                orbitals: OrbitalOutput::None,
            }),
            conventions: Default::default(),
            scf: Default::default(),
            thermo: Default::default(),
            solvent: None,
            topology: None,
            mlip: None,
            fixed: vec![],
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResultData {
    engine: Engine,
    method: Method,
    uhf: u32,
    numbers: Vec<u8>,
    positions: Vec<[f64; 3]>,
    energy: f64,
    gradient: Vec<[f64; 3]>,
    converged: bool,
    steps: usize,
    energies: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charges: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frequencies: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hessian_method: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hessian: Vec<f64>,
}

#[wasm_bindgen]
pub fn calculate(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let request: Request = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let job = request.into_job()?;
    let numbers = job.numbers.clone();
    let report = run_browser(job).map_err(|e| e.to_string())?;
    let computed = report.computed;
    serde_json::to_vec(&ResultData {
        engine: report.engine,
        method: computed.method,
        uhf: computed.settings.uhf,
        numbers,
        energy: report.energy,
        positions: report.positions,
        gradient: computed.gradient.ok_or("Missing xTB gradient")?,
        converged: report.converged,
        steps: report.steps,
        energies: report.energies,
        charges: computed.charges.map(|c| c.values),
        frequencies: computed.vibrations.map(|v| v.frequencies_cm1),
        hessian_method: computed.hessian_method,
        hessian: computed.hessian,
    })
    .map_err(|e| e.to_string())
}

/// Keep orbital coefficients and normal modes in the editor's binary report.
#[wasm_bindgen(js_name=runJob)]
pub fn run_job(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let job: Job = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    encode_report(run_browser(job).as_ref())
}
