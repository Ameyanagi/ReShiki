//! Optional development bridge to the pinned RDKit reference.
#[cfg(test)]
use super::LocalEngine;
use super::{ChemistryEngine, Request, Response};
use crate::document::Document;
use serde::Deserialize;
use std::{path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
};
mod colors;
mod reaction;

const WORKER: &str = "reference/engine/worker.py";
/// Keeps the worker console hidden. Copies: reshiki::workers, geometry/client.rs,
/// reshiki-chemistry's inchi/generator.rs, reshiki-windows' metafile_worker.rs.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct Worker {
    _child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u64,
}
// Called only from blocking preparation tasks. Empty files have no analysis;
// exotic bond analyses keep no identifier.
fn molecular_smiles(
    state: &crate::chemistry::stereo::perception::State,
) -> Result<Option<String>, String> {
    use crate::chemistry::smiles::write;
    if state.graph.atoms.is_empty() {
        return Ok(None);
    }
    if state.graph.bonds.iter().any(|b| matches!(b.order, 0 | 7)) {
        return Ok(Some(String::new()));
    }
    write::write(state, write::Options::default())
        .map(|output| Some(output.text))
        .map_err(|e| e.to_string())
}

type PreparedMolecule = (
    crate::chemistry::document::Molecule,
    crate::chemistry::document::Drawing,
    Option<crate::chemistry::molfile::FileAnnotations>,
);
#[derive(Clone, Default)]
pub struct PythonEngine {
    worker: Arc<Mutex<Option<Worker>>>,
    // Default false keeps an independent reference backend for differential tests.
    local_properties: bool,
    local_pictures: bool,
    local_documents: bool,
}
#[derive(Debug, thiserror::Error)]
enum ReferenceError {
    #[error("RDKit reference checkout has no worker at {0}")]
    MissingWorker(PathBuf),
    #[error(
        "RDKit reference interpreter was not found at {0}; set RESHIKI_REFERENCE_PYTHON or prepare the checkout's .venv"
    )]
    MissingInterpreter(PathBuf),
}

fn reference_python(
    root: &std::path::Path,
    explicit: Option<PathBuf>,
) -> Result<PathBuf, ReferenceError> {
    let worker = root.join(WORKER);
    if !worker.is_file() {
        return Err(ReferenceError::MissingWorker(worker));
    }
    if let Some(python) = explicit {
        return Ok(python);
    }
    let python = root.join(if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    });
    if python.is_file() {
        Ok(python)
    } else {
        Err(ReferenceError::MissingInterpreter(python))
    }
}

impl PythonEngine {
    /// Serialize inputs for the historical worker and the direct drawing oracle.
    pub fn request_value(request: &Request) -> serde_json::Result<serde_json::Value> {
        let mut value = serde_json::to_value(request)?;
        // The legacy JACS style is omitted, so Python already reads decimal
        // defaults. Send the same shared decimals for the explicit current
        // default: widening 14.4f32 here changes the scale of every coordinate.
        // Custom styles and drawing coordinates retain their stored precision.
        if request.operation == "export"
            && matches!(request.format.as_deref(), Some("cdxml" | "cdx"))
            && request
                .document
                .as_ref()
                .is_some_and(|doc| doc.drawing_style.is_default())
            && let Some(style) = value.pointer_mut("/document/drawing_style")
        {
            *style = serde_json::from_str(include_str!("../../../../assets/drawing_style.json"))?;
        }
        Ok(value)
    }

    async fn spawn() -> Result<Worker, String> {
        let root = crate::compatibility::environment("ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(crate::repository_root);
        let explicit = crate::compatibility::environment("REFERENCE_PYTHON")
            .or_else(|| crate::compatibility::environment("PYTHON"));
        let python = reference_python(&root, explicit.map(PathBuf::from))
            .map_err(|error| error.to_string())?;
        let mut command = Command::new(python);
        command
            .arg("-u")
            .arg(root.join(WORKER))
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONUTF8", "1");
        // A GUI launch on Windows must not open a console for the local worker.
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                format!(
                    "Could not start RDKit reference worker: {e}. Set RESHIKI_REFERENCE_PYTHON to a reference interpreter, or prepare the checkout's .venv."
                )
            })?;
        Ok(Worker {
            input: child.stdin.take().ok_or("Missing worker input")?,
            output: BufReader::new(child.stdout.take().ok_or("Missing worker output")?),
            _child: child,
            next_id: 1,
        })
    }
    pub async fn request(&self, request: Request) -> Result<Response, String> {
        if request.protocol != crate::engine::PROTOCOL {
            return Err("Unsupported protocol version".into());
        }
        if let Some(doc) = &request.document {
            doc.validate()?;
        }
        if self.local_documents
            && request.operation == "import"
            && let Some(format @ ("rxn" | "rsmi")) = request.format.as_deref()
        {
            return self
                .import_reaction(request.text.clone().unwrap_or_default(), format)
                .await;
        }
        let prepared_molecule = if self.local_documents
            && request.operation == "import"
            && request.format.as_deref() == Some("mol")
        {
            let text = request.text.clone().unwrap_or_default();
            tokio::task::spawn_blocking(move || {
                use crate::chemistry::molfile;
                match molfile::read(&text) {
                    Ok(imported) => {
                        let drawing = imported.drawing().map_err(|e| e.to_string())?;
                        Ok(Some((
                            imported.molecule,
                            drawing,
                            Some(imported.annotations),
                        )))
                    }
                    Err(error) => Err(error.to_string()),
                }
            })
            .await
            .map_err(|e| format!("Molecular import failed: {e}"))??
        } else if self.local_documents
            && request.operation == "import"
            && request.format.as_deref() == Some("smiles")
        {
            Some(
                self.prepare_smiles(request.text.clone().unwrap_or_default())
                    .await?,
            )
        } else if self.local_documents
            && (matches!(
                request.operation.as_str(),
                "analyze" | "finish_abbreviation"
            ) || request.operation == "export"
                && matches!(
                    request.format.as_deref(),
                    Some("smiles" | "mol" | "inchi" | "cdxml" | "cdx")
                ))
            && let Some(document) = request
                .document
                .clone()
                .filter(|d| !d.atoms.is_empty() || request.operation == "finish_abbreviation")
        {
            tokio::task::spawn_blocking(move || {
                use crate::chemistry::document;
                match document::prepare(&document) {
                    Ok(molecule) => {
                        let drawing = document::for_drawing(&molecule, &document)?;
                        Ok(Some((molecule, drawing, None)))
                    }
                    Err(error) => Err(error),
                }
            })
            .await
            .map_err(|e| format!("Molecule preparation failed: {e}"))?
            .map_err(|e| e.to_string())?
        } else {
            None
        };
        let local_smiles = if let Some((molecule, _, _)) = prepared_molecule
            .as_ref()
            .filter(|(molecule, _, _)| !molecule.state.graph.atoms.is_empty())
        {
            let state = molecule.state.clone();
            tokio::task::spawn_blocking(move || molecular_smiles(&state))
                .await
                .map_err(|e| format!("SMILES serialization failed: {e}"))??
        } else {
            None
        };
        let smiles_export =
            request.operation == "export" && request.format.as_deref() == Some("smiles");
        let local_mol_output = prepared_molecule.is_some()
            && request.operation == "export"
            && request.format.as_deref() == Some("mol");
        let local_drawing_output = self.local_documents
            && request.operation == "export"
            && matches!(request.format.as_deref(), Some("cdxml" | "cdx"))
            && (prepared_molecule.is_some()
                || request
                    .document
                    .as_ref()
                    .is_some_and(|d| d.atoms.is_empty()));
        let drawing_export = local_drawing_output.then(|| request.clone());
        let prepared_aromatic = if self.local_documents
            && request.operation == "aromatic"
            && let Some(document) = request.document.clone()
        {
            let selected = request.selected_ids.clone().unwrap_or_default();
            tokio::task::spawn_blocking(move || {
                use crate::chemistry::document;
                document::aromatic_display(&document, &selected)
                    .and_then(document::Aromatic::finish)
                    .map(Some)
            })
            .await
            .map_err(|e| format!("Aromatic display preparation failed: {e}"))?
            .map_err(|e| e.to_string())?
        } else {
            None
        };
        let local_smiles = prepared_aromatic
            .as_ref()
            .map(|edit| {
                if edit
                    .molecule
                    .state
                    .graph
                    .bonds
                    .iter()
                    .any(|b| matches!(b.order, 0 | 7))
                {
                    String::new()
                } else {
                    edit.smiles.clone()
                }
            })
            .or(local_smiles);
        let picture_exports = if self.local_pictures
            && !local_drawing_output
            && request.operation == "export"
            && matches!(request.format.as_deref(), Some("cdxml" | "cdx"))
            && let Some(document) = request.document.clone()
        {
            Some(
                tokio::task::spawn_blocking(move || {
                    crate::pictures::exchange::prepare_exports(&document)
                })
                .await
                .map_err(|e| format!("Picture preparation failed: {e}"))??,
            )
        } else {
            None
        };
        let mut message = Self::request_value(&request).map_err(|e| e.to_string())?;
        let reference_colors = colors::prepare(&mut message)?;
        let envelope = message
            .as_object_mut()
            .ok_or("Invalid chemistry request envelope")?;
        if let Some((molecule, drawing, file)) = &prepared_molecule {
            envelope.insert("local_cip".into(), true.into());
            envelope.insert(
                "prepared_molecule".into(),
                serde_json::to_value(molecule).map_err(|e| e.to_string())?,
            );
            envelope.insert(
                "prepared_drawing".into(),
                serde_json::to_value(drawing.molecule()).map_err(|e| e.to_string())?,
            );
            if let Some(file) = file {
                envelope.insert(
                    "prepared_import".into(),
                    serde_json::to_value(file).map_err(|e| e.to_string())?,
                );
            }
        }
        if local_smiles.is_some() {
            envelope.insert("local_smiles".into(), true.into());
        }
        if local_mol_output {
            envelope.insert("local_mol_output".into(), true.into());
        }
        if local_drawing_output {
            envelope.insert("local_drawing_output".into(), true.into());
        }
        if let Some(draft) = &prepared_aromatic {
            envelope.insert(
                "prepared_aromatic".into(),
                serde_json::to_value(&draft.molecule).map_err(|e| e.to_string())?,
            );
        }
        if self.local_properties {
            envelope.insert("local_properties".into(), true.into());
        }
        if self.local_pictures {
            envelope.insert("local_pictures".into(), true.into());
            if let Some(exports) = picture_exports {
                envelope.insert(
                    "picture_exports".into(),
                    serde_json::to_value(exports).map_err(|e| e.to_string())?,
                );
            }
        }
        let mut result = self.exchange(message).await?;
        reference_colors.restore(&mut result)?;
        if self.local_properties
            || self.local_pictures
            || prepared_molecule.is_some()
            || prepared_aromatic.is_some()
        {
            let (properties, pictures) = (self.local_properties, self.local_pictures);
            result = tokio::task::spawn_blocking(move || {
                if let Some(draft) = prepared_aromatic {
                    let object = result.as_object_mut().ok_or("Invalid chemistry response")?;
                    let document = draft.document;
                    object.insert(
                        "document".into(),
                        serde_json::to_value(document).map_err(|e| e.to_string())?,
                    );
                }
                if let Some(smiles) = local_smiles {
                    let object = result.as_object_mut().ok_or("Invalid chemistry response")?;
                    object
                        .get_mut("analysis")
                        .and_then(serde_json::Value::as_object_mut)
                        .ok_or("Missing molecular analysis")?
                        .insert("smiles".into(), smiles.clone().into());
                    if smiles_export {
                        object.insert("output".into(), smiles.into());
                    }
                }
                if let Some((molecule, drawing, _)) = prepared_molecule {
                    let object = result.as_object_mut().ok_or("Invalid chemistry response")?;
                    if local_mol_output {
                        let output = crate::chemistry::molfile::write(
                            &molecule,
                            crate::chemistry::molfile::Options::default(),
                        )
                        .map_err(|e| e.to_string())?;
                        object.insert("output".into(), output.into());
                    }
                    if object.contains_key("drawing_labels") {
                        return Err("Unexpected native stereochemical labels".into());
                    }
                    let labels = drawing.labels().map_err(|e| e.to_string())?;
                    let document = drawing.finish(labels).map_err(|e| e.to_string())?;
                    object.insert(
                        "document".into(),
                        serde_json::to_value(document).map_err(|e| e.to_string())?,
                    );
                }
                if properties {
                    crate::chemistry::complete_analysis(&mut result)?;
                }
                if let Some(request) = drawing_export {
                    let object = result.as_object_mut().ok_or("Invalid chemistry response")?;
                    let document: Document = serde_json::from_value(
                        object
                            .get("document")
                            .ok_or("Missing drawing for export")?
                            .clone(),
                    )
                    .map_err(|e| format!("Invalid exported drawing: {e}"))?;
                    let xml = crate::exchange::drawing::write(
                        &document,
                        crate::exchange::drawing::Options::from(&request),
                    )
                    .map_err(|e| e.to_string())?;
                    let output = if request.format.as_deref() == Some("cdx") {
                        use base64::{Engine, engine::general_purpose::STANDARD};
                        STANDARD.encode(crate::exchange::to_cdx(&xml)?)
                    } else {
                        xml
                    };
                    object.insert("output".into(), output.into());
                }
                if pictures {
                    crate::pictures::exchange::complete_imports(result)
                } else {
                    Ok(result)
                }
            })
            .await
            .map_err(|e| format!("Local chemistry completion failed: {e}"))??;
        }
        let response: Response = serde_json::from_value(result).map_err(|e| e.to_string())?;
        if let Some(doc) = &response.document {
            doc.validate()?;
        }
        Ok(response)
    }

    async fn prepare_smiles(&self, text: String) -> Result<PreparedMolecule, String> {
        use crate::chemistry::{RDKIT_VERSION, document, molfile, smiles};
        if text.trim().is_empty() {
            return Err("Enter a structure first".into());
        }
        let imported = tokio::task::spawn_blocking(move || smiles::read(&text))
            .await
            .map_err(|e| format!("SMILES import failed: {e}"))?;
        let imported = imported.map_err(|e| e.to_string())?;
        let n = imported.prepared.state.graph.atoms.len();
        let mut molecule = document::Molecule {
            rdkit_version: RDKIT_VERSION,
            ids: (1..=u64::try_from(n).map_err(|_| "Molecule exceeds atom limit")?).collect(),
            // Imported CX coordinates may be nonfinite. They have already been
            // used for chemical perception; never send them to drawing APIs.
            positions: vec![crate::chemistry::stereo::Point3::default(); n],
            state: imported.prepared.state,
        };
        let file = molfile::FileAnnotations {
            generic: Default::default(),
            link_ends: Vec::new(),
            superatoms: Vec::new(),
            chemdraw_directions: Vec::new(),
            singlets: vec![false; n],
            attachments: Vec::new(),
            is_3d: false,
            attachment_points: vec![None; n],
            dummy_labels: imported.prepared.dummy_labels,
            notices: Vec::new(),
        };
        document::validate_molecule(&molecule).map_err(|e| e.to_string())?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Layout {
            rdkit_version: String,
            positions: Vec<crate::chemistry::stereo::Point3>,
        }
        let layout: Layout = serde_json::from_value(
            self.exchange(serde_json::json!({
                "protocol": crate::engine::PROTOCOL,
                "operation": "layout_import",
                "format": "smiles",
                "prepared_molecule": molecule,
                "prepared_import": file,
            }))
            .await?,
        )
        .map_err(|e| format!("Invalid import layout: {e}"))?;
        if layout.rdkit_version != RDKIT_VERSION || layout.positions.len() != n {
            return Err("Import layout version or dimensions changed".into());
        }
        molecule.set_conformer(crate::chemistry::stereo::wedging::Conformer {
            positions: layout.positions,
            is_3d: false,
        });
        tokio::task::spawn_blocking(move || {
            let drawing = document::for_import(&molecule, false, &file.dummy_labels)
                .map_err(|e| e.to_string())?;
            Ok((molecule, drawing, Some(file)))
        })
        .await
        .map_err(|e| format!("Imported drawing preparation failed: {e}"))?
    }

    /// Serialize requests to one worker. Detached local preparation and drawing
    /// completion run outside the lock; separate bridge calls cannot mix IDs.
    async fn exchange(&self, mut message: serde_json::Value) -> Result<serde_json::Value, String> {
        let mut slot = self.worker.lock().await;
        let starting = slot.is_none();
        if starting {
            *slot = Some(Self::spawn().await?);
        }
        // Initial native-library loading can take longer after installation.
        let timeout_seconds = if starting { 120 } else { 30 };
        let result = tokio::time::timeout(Duration::from_secs(timeout_seconds), async {
            let worker = slot.as_mut().ok_or("Chemistry worker is unavailable")?;
            let id = worker.next_id;
            worker.next_id = worker
                .next_id
                .checked_add(1)
                .ok_or("Chemistry request counter exhausted; retry to restart the worker")?;
            message
                .as_object_mut()
                .ok_or("Invalid chemistry request envelope")?
                .insert("id".into(), id.into());
            let mut bytes = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
            drop(message);
            bytes.push(b'\n');
            worker
                .input
                .write_all(&bytes)
                .await
                .map_err(|e| e.to_string())?;
            worker.input.flush().await.map_err(|e| e.to_string())?;
            drop(bytes);
            let mut line = String::new();
            if worker
                .output
                .read_line(&mut line)
                .await
                .map_err(|e| e.to_string())?
                == 0
            {
                return Err("Chemistry worker exited unexpectedly".into());
            }
            let mut value: serde_json::Value =
                serde_json::from_str(&line).map_err(|e| e.to_string())?;
            if value.get("id").and_then(serde_json::Value::as_u64) != Some(id) {
                return Err("Chemistry response ID mismatch".into());
            }
            if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
                return Err(value
                    .get("error")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Chemistry error")
                    .to_string());
            }
            Ok(value
                .get_mut("result")
                .ok_or("Missing chemistry result")?
                .take())
        })
        .await
        .unwrap_or_else(|_| {
            Err(format!(
                "Chemistry operation timed out after {timeout_seconds} seconds"
            ))
        });
        // A transport or native chemistry error starts the next call fresh.
        if result.is_err() {
            *slot = None;
        }
        result
    }
}
impl ChemistryEngine for PythonEngine {
    async fn execute(&self, request: Request) -> Result<Response, String> {
        self.request(request).await
    }
}

#[cfg(test)]
mod tests;
