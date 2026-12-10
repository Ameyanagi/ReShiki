//! Shared transition-state search fixtures for the library and desktop tests.

use super::*;
use reshiki_optimize::ts::{IrcBranch, Minimum, Reached};

pub use super::discovery::{limited_single_arrow, ordinary_single_arrow, retried_intermediate};

pub(super) fn point(energy: f64, distance: f64) -> Minimum {
    Minimum {
        energy,
        positions: vec![0., 0., 0., 0., 0., distance],
    }
}

pub(super) fn ts_report() -> TsReport {
    let reactant = point(-3., 2.);
    let product = point(-2., 4.);
    TsReport {
        reactant: reactant.clone(),
        product: product.clone(),
        path: vec![reactant.clone(), point(-1.1, 3.), product.clone()],
        neb_converged: true,
        climbing_image: 1,
        ts: point(-1., 3.),
        saddle_converged: true,
        saddle_reason: ts::SaddleReason::Stationary,
        saddle_diagnostics: Vec::new(),
        hessian: vec![0.25; 36],
        frequencies_cm1: vec![-60.],
        imaginary: 1,
        transition_mode: vec![0., 0., -1., 0., 0., 1.],
        irc: Some([
            IrcBranch {
                energies: vec![-1., -3.],
                path: Vec::new(),
                reason: ts::IrcReason::Converged,
                gradient_calls: 0,
                path_length: 0.,
                end: reactant,
                reached: Reached::Reactant,
            },
            IrcBranch {
                energies: vec![-1., -2.],
                path: Vec::new(),
                reason: ts::IrcReason::Converged,
                gradient_calls: 0,
                path_length: 0.,
                end: product,
                reached: Reached::Product,
            },
        ]),
        irc_error: None,
        connects: true,
        evaluations: 12,
        hessians: 2,
    }
}

pub(super) fn completion() -> (Launch, Completion) {
    let launch = Launch {
        frame: Arc::new(Frame {
            numbers: vec![3, 17],
            positions_angstrom: vec![[0., 0., 0.], [0., 0., 2.]],
            isotopes: Vec::new(),
            masses_amu: Vec::new(),
            charge: 0,
            multiplicity: 1,
            drawing_atoms: Vec::new(),
        }),
        atoms: vec![Some(20), Some(90)],
        baseline: "test".into(),
    };
    let masses = engine_masses(&launch.frame).unwrap();
    let mut checked = reshiki_xtb_jobs::run::example_computed(-1., 1.);
    checked.hessian = vec![0.5; 36];
    checked.vibrations = Some(
        serde_json::from_value(serde_json::json!({
            "conventions": "test",
            "frequencies_cm1": [-55.],
            "ir_intensities_km_mol": [12.],
            "reduced_masses_amu": [1.],
            "force_constants_mdyn_per_angstrom": [1.],
            "masses_amu": masses,
            "linear": true,
        }))
        .unwrap(),
    );
    checked.normal_modes = vec![0.5; 6];
    let done = Completion {
        report: ts_report(),
        checked: Ok(checked),
        endpoint_thermo: None,
        method: qcdata::XtbMethod::Gfn2Xtb,
        mlip: None,
        solvent: None,
        engine: reshiki_xtb_jobs::run::example_engine(),
        changes: Changes {
            form: vec![(0, 1)],
            break_: Vec::new(),
        },
        evaluations: vec![Evaluation {
            energy: -1.,
            scf_iterations: 7,
            seconds: 0.1,
        }],
        masses,
        seconds: 0.25,
        trace: SearchTrace::default(),
    };
    (launch, done)
}

pub const SCF_RETRY_STAGES: [(&str, bool); 5] = [
    ("neb", true),
    ("endpoints", false),
    ("saddle", false),
    ("frequencies", false),
    ("irc", false),
];

pub fn scf_retry(stage: &'static str) -> Report {
    let (launch, mut done) = completion();
    done.trace.scf.by_stage.insert(stage, 1);
    complete(&launch, done).unwrap()
}

pub fn refined_energy() -> Report {
    let (launch, mut done) = completion();
    done.report.ts.energy = -1.05;
    complete(&launch, done).unwrap()
}

pub const IRC_ENDPOINT_MISMATCHES: [[Reached; 2]; 4] = [
    [Reached::Reactant; 2],
    [Reached::Product; 2],
    [Reached::Other, Reached::Product],
    [Reached::Other; 2],
];

pub fn wrong_irc_endpoints(reached: [Reached; 2]) -> Report {
    let (launch, mut done) = completion();
    done.report.connects = false;
    for (branch, reached) in done.report.irc.as_mut().unwrap().iter_mut().zip(reached) {
        branch.reached = reached;
    }
    complete(&launch, done).unwrap()
}

pub fn endpoint_relaxation_failure(index: usize) -> Report {
    let (launch, mut done) = completion();
    let mut traces = done.report.irc_diagnostics();
    let failed = traces[index].as_mut().unwrap();
    failed.reason = ts::IrcReason::LengthCap;
    failed.steps = 2;
    failed.gradient_calls = 9;
    failed.reached = None;
    if index == 0 {
        traces[1] = None;
    }
    done.report.connects = false;
    done.report.irc = None;
    done.report.irc_error = Some(ts::IrcFailure {
        cause: ts::TsError::Failed("endpoint minimization reached its step limit".into()),
        traces,
    });
    complete(&launch, done).unwrap()
}

pub fn target_method(
    method: qcdata::XtbMethod,
    response_method: Option<qcdata::XtbMethod>,
) -> Report {
    let (launch, mut done) = completion();
    done.method = method;
    match response_method {
        Some(response) => {
            done.checked.as_mut().unwrap().method = reshiki_xtb_jobs::run::worker_method(response);
        }
        None => done.checked = Err(ts::TsError::Failed("frequency worker timed out".into())),
    }
    complete(&launch, done).unwrap()
}

pub fn method_refinement(failed_check: bool) -> Report {
    let (launch, mut done) = completion();
    done.method = qcdata::XtbMethod::GXtb;
    done.checked.as_mut().unwrap().method = reshiki_xtb_worker::protocol::Method::Gxtb;
    done.trace.retry = Some(Retry::Gxtb(
        complete(&launch, completion().1)
            .unwrap()
            .result
            .transition_state_id()
            .unwrap(),
    ));
    done.report.neb_converged = false;
    if failed_check {
        done.checked = Err(ts::TsError::Failed("target check failed".into()));
    }
    complete(&launch, done).unwrap()
}
