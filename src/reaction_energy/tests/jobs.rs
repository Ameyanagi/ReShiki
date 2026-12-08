use super::*;
use crate::calculation_result::{ReportMetadata, from_report, job};
use reshiki_optimize::Method;
use reshiki_xtb_jobs::{
    Evaluation,
    run::{Job, Report},
};
use reshiki_xtb_worker::protocol::{Computed, Engine};

#[derive(Deserialize)]
struct JobInput {
    launch: LaunchInput,
    level: science::Level,
    gibbs: bool,
    threads: u32,
    report: ReportInput,
}

#[derive(Deserialize)]
struct ReportInput {
    engine: Engine,
    computed: Computed,
    hessian: Vec<f64>,
    dipole_derivatives: Vec<f64>,
    normal_modes: Vec<f64>,
    energy: f64,
    converged: bool,
    positions: Vec<[f64; 3]>,
    steps: usize,
    optimizers: Vec<String>,
    energies: Vec<f64>,
    path: Vec<f64>,
    evaluations: Vec<EvaluationInput>,
}

#[derive(Deserialize)]
struct EvaluationInput {
    energy: f64,
    scf_iterations: usize,
    seconds: f64,
}

impl From<ReportInput> for Report {
    fn from(input: ReportInput) -> Self {
        let mut computed = input.computed;
        computed.hessian = input.hessian;
        computed.dipole_derivatives = input.dipole_derivatives;
        computed.normal_modes = input.normal_modes;
        Self {
            engine: input.engine,
            computed,
            energy: input.energy,
            converged: input.converged,
            positions: input.positions,
            steps: input.steps,
            optimizers: input
                .optimizers
                .iter()
                .map(|method| match method.as_str() {
                    "Internal" => Method::Internal,
                    "AncRfo" => Method::AncRfo,
                    "Lbfgs" => Method::Lbfgs,
                    _ => panic!("unknown captured optimizer {method}"),
                })
                .collect(),
            energies: input.energies,
            path: input.path,
            evaluations: input
                .evaluations
                .into_iter()
                .map(|evaluation| Evaluation {
                    energy: evaluation.energy,
                    scf_iterations: evaluation.scf_iterations,
                    seconds: evaluation.seconds,
                })
                .collect(),
        }
    }
}

fn job_value(job: &Job) -> Value {
    json!({
        "optimize": job.optimize,
        "frequencies": job.frequencies,
        "masses": job.masses,
        "isotope_labels": job.isotope_labels,
        "numbers": job.numbers,
        "positions": job.positions,
        "charge": job.charge,
        "uhf": job.uhf,
        "method": job.method,
        "conventions": job.conventions,
        "scf": job.scf,
        "solvent": job.solvent,
        "threads": job.threads,
        "fixed": job.fixed,
        "tight": job.tight,
        "topology": job.topology,
        "max_steps": job.max_steps,
        "properties": job.properties.as_ref().map(|props| json!({
            "gradient": props.gradient,
            "bond_orders": props.bond_orders,
            "orbitals": props.orbitals,
        })),
        "thermo": job.thermo,
    })
}

fn replay(name: &str, species: &Species) {
    let input: JobInput = captured(&format!("{name}.input"));
    let level = Level::from_doc(&input.level);
    let task = if input.gibbs {
        CalcTask::OptFreq
    } else {
        CalcTask::Optimize
    };
    let config = job_config(species, task, level, input.threads).unwrap();
    let mut launch = science::Launch::from(input.launch);
    let request = job(&config, &mut launch);
    let report = input.report.into();
    let converted = from_report(&config, &launch, &report, ReportMetadata::default).unwrap();
    assert_captured(
        &format!("{name}.output"),
        json!({
            "job": job_value(&request),
            "converted": {"result":converted.result,"frames":converted.frames},
        }),
    );
}

#[test]
fn desktop_octatriene_optimization_jobs_and_reports() {
    let species = summary_species("octatriene");
    replay("octatriene.reactant", &species[0]);
    replay("octatriene.product", &species[1]);
}

#[test]
fn desktop_water_optfreq_job_and_report_keep_reviewed_spin_and_solvent() {
    let species = summary_species("water");
    replay("water.product", &species[1]);
}

#[test]
fn desktop_hydrogenation_jobs_and_reports_include_calculation_only_hydrogen() {
    let species = summary_species("hydrogen");
    for (index, species) in species.iter().enumerate() {
        replay(&format!("hydrogen.{index}"), species);
    }
}
