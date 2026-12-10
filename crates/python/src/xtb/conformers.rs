//! Adapt a Python molecule to the shared conformer search.

use super::{WorkerSettings, failure_message, run_interruptibly};
use crate::qc::GeometryData;
use pyo3::prelude::*;
use reshiki_model::document::Document;
use reshiki_xtb_jobs::{
    conformers::{self, Config, Diversity, MAX_CONCURRENT_JOBS, Minimizer, RequestError},
    method, scf,
};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
struct Request {
    starts: u32,
    minimizer: String,
    diversity: String,
    window: f64,
    representatives: usize,
    per_cluster: u8,
    charge: Option<i32>,
    threads: Option<u32>,
    #[serde(flatten)]
    settings: WorkerSettings,
}

#[pyfunction]
pub fn xtb_conformers(
    py: Python<'_>,
    executable: PathBuf,
    document_json: Vec<u8>,
    request_json: &str,
) -> PyResult<String> {
    let request: Request = serde_json::from_str(request_json)
        .map_err(|error| crate::invalid(py)(format!("Invalid conformer settings: {error}")))?;
    let minimizer = match request.minimizer.as_str() {
        "mmff94s" => Minimizer::Mmff94s,
        "mmff94" => Minimizer::Mmff94,
        "uff" => Minimizer::Uff,
        "gfnff" => Minimizer::GfnFf,
        "gfn2" => Minimizer::Gfn2,
        _ => {
            return Err(crate::invalid(py)(
                "Minimizer must be mmff94s, mmff94, uff, gfnff or gfn2".into(),
            ));
        }
    };
    let diversity = Diversity::ALL
        .into_iter()
        .find(|diversity| diversity.label() == request.diversity)
        .ok_or_else(|| crate::invalid(py)("Diversity must be fine, normal or coarse".into()))?;
    let config = Config::new(
        request.starts,
        minimizer,
        diversity,
        request.window,
        request.representatives,
        request.per_cluster,
    )
    .map_err(crate::invalid(py))?;
    let method = request.settings.method().map_err(crate::invalid(py))?;
    let method = minimizer.effective_method(method);
    if request
        .threads
        .is_some_and(|threads| !(1..=MAX_CONCURRENT_JOBS).contains(&threads))
    {
        return Err(crate::invalid(py)(format!(
            "Threads must be from 1 to {MAX_CONCURRENT_JOBS}"
        )));
    }
    method::scf_options(method, || {
        scf::check(request.settings.accuracy, scf::ACCURACY)?;
        scf::check(request.settings.electronic_temperature, scf::TEMPERATURE)?;
        scf::check(request.settings.max_iterations, scf::ITERATIONS)?;
        Ok(())
    })
    .transpose()
    .map_err(|message: &str| crate::invalid(py)(message.into()))?;

    run_interruptibly(py, move |cancel| {
        let doc = Document::from_native_file(&document_json).map_err(RequestError::Invalid)?;
        let threads = reshiki_xtb_jobs::threads(request.threads.unwrap_or_default());
        let ensemble = conformers::Request {
            config,
            method,
            object: None,
            charge: request.charge,
            uhf: request.settings.unpaired,
            keep: None,
        }
        .run(doc, Some(executable), cancel, |frame, uhf, method| {
            request
                .settings
                .job(&GeometryData::from_frame(frame, ""), uhf, method, threads)
        })?;
        let xyz =
            conformers::xyz(Some(&ensemble.path), "Molecule").map_err(RequestError::Export)?;
        Ok(serde_json::Value::Object(ensemble.report(&xyz)).to_string())
    })?
    .map_err(|error| match error {
        RequestError::Invalid(message) | RequestError::Selection(message) => {
            crate::invalid(py)(message)
        }
        RequestError::OpenShell => {
            crate::invalid(py)(format!("{}: set unpaired=0", conformers::CLOSED_SHELL))
        }
        RequestError::Calculation(failure) => crate::failed(py)(failure_message(&failure)),
        RequestError::Export(message) => crate::failed(py)(message),
    })
}
