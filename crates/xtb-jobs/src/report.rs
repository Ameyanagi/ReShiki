//! Full-precision JSON data for xTB results and their geometries.

use crate::run::Report;
use reshiki_qcdata::{Beta, DEBYE_PER_E_BOHR, Frame, Orbitals, Thermo};
use reshiki_xtb_worker::protocol::Computed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct GeometryData {
    pub numbers: Vec<u8>,
    pub positions: Vec<[f64; 3]>,
    pub charge: i32,
    pub multiplicity: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub isotopes: Vec<u16>,
}

impl GeometryData {
    pub fn to_frame(&self) -> Frame {
        Frame {
            numbers: self.numbers.clone(),
            positions_angstrom: self.positions.clone(),
            isotopes: self.isotopes.clone(),
            masses_amu: Vec::new(),
            charge: self.charge,
            multiplicity: self.multiplicity,
            drawing_atoms: Vec::new(),
        }
    }

    pub fn from_frame(frame: &Frame, title: &str) -> Self {
        Self {
            numbers: frame.numbers.clone(),
            positions: frame.positions_angstrom.clone(),
            charge: frame.charge,
            multiplicity: frame.multiplicity,
            title: title.into(),
            isotopes: frame.isotopes.clone(),
        }
    }
}

pub fn nonempty(values: &[f64]) -> Option<&[f64]> {
    (!values.is_empty()).then_some(values)
}

pub fn thermo_data(thermo: Option<&Thermo>, energy: Option<f64>) -> Value {
    thermo.map_or(Value::Null, |t| {
        json!({
            "temperature": t.temperature_k,
            "pressure": t.pressure_pa,
            "zero_point": t.zero_point_energy_hartree,
            "enthalpy": energy.map(|e| e + t.enthalpy_correction_hartree),
            "entropy": t.entropy_hartree_per_k,
            "free_energy": energy.map(|e| e + t.gibbs_correction_hartree),
        })
    })
}

pub fn base_data(geometry: &GeometryData, method: &str, program: Option<&str>) -> Value {
    json!({
        "geometry": geometry, "method": method, "program": program, "unpaired": null,
        "energy": null, "gradient": null, "hessian": null, "charges": null,
        "dipole": null, "bond_orders": null, "orbital_energies": null,
        "occupations": null, "beta_orbital_energies": null, "beta_occupations": null,
        "homo_lumo_gap": null, "near_degenerate": false, "frequencies": null,
        "ir_intensities": null, "normal_modes": null, "thermo": null, "warnings": [],
    })
}

pub fn orbital_data(data: &mut Value, orbitals: Option<&Orbitals>) {
    let Some(orbitals) = orbitals else { return };
    data["orbital_energies"] = json!(nonempty(&orbitals.alpha.energies_hartree));
    data["occupations"] = json!(nonempty(&orbitals.alpha.occupations));
    match &orbitals.beta {
        Beta::Restricted => {}
        Beta::SameOrbitals { occupations } => {
            data["beta_orbital_energies"] = json!(nonempty(&orbitals.alpha.energies_hartree));
            data["beta_occupations"] = json!(nonempty(occupations));
        }
        Beta::Unrestricted(beta) => {
            data["beta_orbital_energies"] = json!(nonempty(&beta.energies_hartree));
            data["beta_occupations"] = json!(nonempty(&beta.occupations));
        }
    }
}

fn computed_data(result: &Computed, geometry: &GeometryData, method: &str, program: &str) -> Value {
    let mut data = base_data(geometry, method, Some(program));
    data["unpaired"] = json!(result.settings.uhf);
    data["energy"] = json!(result.energy);
    data["gradient"] = json!(result.gradient);
    data["hessian"] = json!(nonempty(&result.hessian));
    data["charges"] = json!(result.charges.as_ref().map(|set| &set.values));
    data["dipole"] = json!(
        result
            .dipole_e_bohr
            .map(|d| d.map(|v| v * DEBYE_PER_E_BOHR))
    );
    data["bond_orders"] = json!(result.bond_orders.as_ref().map(|orders| {
        orders
            .iter()
            .map(|b| (b.a, b.b, b.order))
            .collect::<Vec<_>>()
    }));
    orbital_data(&mut data, result.orbitals.as_ref());
    data["homo_lumo_gap"] = json!(result.homo_lumo_gap_ev);
    data["near_degenerate"] = json!(result.near_degenerate);
    if let Some(vibrations) = &result.vibrations {
        data["frequencies"] = json!(vibrations.frequencies_cm1);
        data["ir_intensities"] = json!(vibrations.ir_intensities_km_mol);
        data["normal_modes"] = if vibrations.frequencies_cm1.is_empty() {
            json!([])
        } else {
            json!(nonempty(&result.normal_modes))
        };
    }
    data["thermo"] = thermo_data(result.thermo.as_ref(), Some(result.energy));
    data
}

pub fn report_data(report: &Report, geometry: &GeometryData) -> Value {
    let computed = &report.computed;
    let method = computed.method.xtb_method();
    let program = format!("{} {}", report.engine.name, report.engine.version);
    computed_data(computed, geometry, method.label(), &program)
}

pub fn optimization_data(report: &Report, geometry: &GeometryData) -> Value {
    let mut result = report_data(report, geometry);
    if !report.converged {
        result["warnings"] = json!(["Optimization reached the step limit."]);
    }
    let trajectory: Vec<_> = report
        .path
        .as_chunks::<3>()
        .0
        .chunks(geometry.numbers.len())
        .collect();
    result["converged"] = json!(report.converged);
    result["steps"] = json!(report.steps);
    result["energies"] = json!(report.energies);
    result["trajectory"] = json!(trajectory);
    result
}
