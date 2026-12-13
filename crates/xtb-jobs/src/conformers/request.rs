//! Run a conformer search from a drawing for blocking clients.

use super::{
    Config, Sampler, Search, generate_model, ranked_trajectory, search_conformers,
    starting_force_field,
};
use crate::{
    Failure, XTB_NEAR_DEGENERATE, method,
    report::{GeometryData, optimization_data},
    run::{Job, Report},
};
use reshiki_io::geometry::{Client, ModelGeneration};
use reshiki_model::{
    document::Document,
    models3d, molecule_names,
    science::{self, Launch},
};
use reshiki_qcdata::{Frame, Trajectory, XtbMethod};
use reshiki_xtb_worker::client::Cancel;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Debug, PartialEq)]
pub struct Request {
    pub config: Config,
    pub method: XtbMethod,
    pub object: Option<u64>,
    pub charge: Option<i32>,
    pub uhf: Option<u32>,
    pub keep: Option<usize>,
}

#[derive(Debug)]
pub enum RequestError {
    Selection(String),
    OpenShell,
    Invalid(String),
    Calculation(Failure),
    Export(String),
}

impl From<Failure> for RequestError {
    fn from(failure: Failure) -> Self {
        Self::Calculation(failure)
    }
}

pub struct Ensemble {
    pub path: Trajectory,
    pub method: String,
    pub notes: Vec<String>,
    rows: Vec<Value>,
    best: Arc<Report>,
    geometry: GeometryData,
    starts: usize,
    clusters: usize,
    reranked: usize,
    planned: usize,
}

impl Ensemble {
    pub fn report(&self, xyz: &str) -> Map<String, Value> {
        Map::from_iter([
            ("conformers".into(), json!(self.rows)),
            ("best".into(), optimization_data(&self.best, &self.geometry)),
            ("starts".into(), json!(self.starts)),
            ("clusters".into(), json!(self.clusters)),
            ("reranked".into(), json!(self.reranked)),
            ("planned".into(), json!(self.planned)),
            ("notes".into(), json!(self.notes)),
            ("method".into(), json!(self.method)),
            ("xyz".into(), json!(xyz)),
        ])
    }
}

impl Request {
    /// Select a connected molecule or, for dynamics, one whole 3D model.
    pub fn component(&self, doc: &Document) -> Result<(u64, Vec<u64>), RequestError> {
        let invalid = RequestError::Invalid;
        let molecule_required =
            || RequestError::Selection("Conformer search needs one molecule".into());
        if self.config.sampler == Sampler::Metadynamics {
            let selected = match self.object {
                Some(id) => doc
                    .groups
                    .iter()
                    .find(|group| group.id == id)
                    .map_or_else(|| vec![id], |group| group.members.clone()),
                None => doc.atoms.iter().map(|atom| atom.id).collect(),
            };
            if let Some(&atom) = selected.first()
                && let Some(model) = models3d::model_of(doc, atom)
                && selected.iter().all(|&id| model.contains(id))
            {
                return Ok((atom, model.linked_atoms.clone()));
            }
        }
        let ids = if let Some(id) = self.object {
            if let Some(group) = doc.groups.iter().find(|group| group.id == id) {
                let mut components = molecule_names::components(doc, group.members.iter().copied());
                if components.len() != 1 {
                    return Err(molecule_required());
                }
                components.pop().unwrap()
            } else if doc.atom(id).is_some() {
                molecule_names::component(doc, id)
            } else {
                return Err(RequestError::Selection(format!(
                    "Object {id} does not identify a molecule"
                )));
            }
        } else {
            let atom = doc
                .atoms
                .first()
                .ok_or_else(|| invalid("Conformer search needs one molecule".into()))?
                .id;
            let ids = molecule_names::component(doc, atom);
            if ids.len() != doc.atoms.len() {
                return Err(molecule_required());
            }
            ids
        };
        let &atom = ids.first().ok_or_else(molecule_required)?;
        Ok((atom, ids))
    }

    /// Use the drawing's current model, or generate one before starting the search.
    pub fn run(
        self,
        mut doc: Document,
        executable: Option<PathBuf>,
        cancel: &Cancel,
        job: impl FnOnce(&Frame, u32, XtbMethod) -> Job,
    ) -> Result<Ensemble, RequestError> {
        let invalid = RequestError::Invalid;
        let (atom, ids) = self.component(&doc)?;
        let method = self.config.effective_method(self.method);
        let dynamics = self.config.sampler == Sampler::Metadynamics;
        let (charge, multiplicity) = if dynamics {
            science::model_state(&doc, atom)
        } else {
            science::drawn_state(&doc, atom)
        };
        let charge = self.charge.unwrap_or(charge);
        let uhf = self.uhf.unwrap_or(multiplicity - 1);
        let multiplicity = uhf.saturating_add(1);
        if !method::accepts_spin(method, uhf) {
            return Err(RequestError::OpenShell);
        }
        let client = match &executable {
            Some(path) => Client::new(path.clone(), Default::default())
                .map_err(|error| Failure::Other(error.to_string()))?,
            None => Client::default(),
        };
        let check_atoms = |count| {
            self.config
                .check_method_atoms(method, count)
                .map_err(|failure| invalid(failure.to_string()))
        };
        let launch = if dynamics {
            science::launch_model
        } else {
            science::launch
        };
        let launch = match launch(&doc, atom, charge, multiplicity) {
            Err(error @ (science::ScienceError::NoModel | science::ScienceError::StaleModel)) => {
                if dynamics && molecule_names::components(&doc, ids.iter().copied()).len() != 1 {
                    return Err(invalid(
                        "Metadynamics needs a current 3D model of the whole complex".into(),
                    ));
                }
                check_atoms(ids.len())?;
                let mut generation = ModelGeneration::for_calculation(&doc, &ids)
                    .ok_or_else(|| invalid(error.to_string()))?;
                if !dynamics && generation.target.is_none() {
                    generation.force_field = starting_force_field(self.config.minimizer);
                }
                // Match the desktop calculation path. Fixed haptic anchors describe
                // contacts, not atoms that can go through an organic embedder.
                let model = if dynamics
                    && let Some(seed) = reshiki_io::geometry::coordination_start(&doc, &ids)
                        .map_err(|error| invalid(error.to_string()))?
                {
                    seed
                } else {
                    generate_model(&doc, &ids, generation, &client, cancel)?
                };
                doc.models
                    .retain(|model| !ids.iter().any(|&id| model.contains(id)));
                doc.models.push(model);
                models3d::require_version(&mut doc);
                launch(&doc, atom, charge, multiplicity)
            }
            other => other,
        }
        .map_err(|error| invalid(error.to_string()))?;
        check_atoms(launch.frame.numbers.len())?;
        let search = Search::from_launch(
            &doc,
            &ids,
            &launch,
            self.config.clone(),
            job(&launch.frame, uhf, method),
            client,
            executable,
        )?;
        self.run_search(&doc, &launch, search, cancel)
    }

    /// Rank the selected molecule using a launch prepared by the caller.
    pub fn run_search(
        self,
        doc: &Document,
        launch: &Launch,
        search: Search,
        cancel: &Cancel,
    ) -> Result<Ensemble, RequestError> {
        let method = self.config.effective_method(self.method);
        let mut found = search_conformers(search, cancel, |_| {})?;
        let force_field = self.config.reranks();
        // Report the minimizer that ran, including MMFF-to-UFF fallback.
        let method = Config {
            minimizer: found.minimizer,
            ..self.config
        }
        .describe(method);
        if let Some(keep) = self.keep {
            found.ranked.truncate(keep);
        }
        let path = found.trajectory(&launch.frame)?;
        let (_, ranked) = ranked_trajectory(Some(&path)).map_err(RequestError::Export)?;
        let rows = ranked
            .into_iter()
            .enumerate()
            .map(|(index, conformer)| {
                let row = conformer.statistics;
                let stereo = science::stereo_changes(doc, &launch.atoms, &conformer.frame)
                    .ok()
                    .map(|changes| changes.is_empty());
                json!({
                    "rank": index + 1,
                    "geometry": GeometryData::from_frame(&conformer.frame, ""),
                    "energy": conformer.energy,
                    "delta": row.delta_kcal,
                    "start_delta": row.start_kcal.filter(|_| force_field),
                    "population": row.percent / 100.0,
                    "rmsd": row.rmsd,
                    "cluster_size": row.cluster,
                    "stereo": stereo,
                })
            })
            .collect();
        if found.best.computed.near_degenerate {
            found.notes.push(XTB_NEAR_DEGENERATE.into());
        }
        let mut geometry = GeometryData::from_frame(&launch.frame, "");
        geometry.positions.clone_from(&found.best.positions);
        Ok(Ensemble {
            path,
            method,
            rows,
            geometry,
            best: found.best,
            notes: found.notes,
            starts: found.starts,
            clusters: found.clusters,
            reranked: found.reranked,
            planned: found.planned,
        })
    }
}
