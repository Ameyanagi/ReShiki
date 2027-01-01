use crate::document::Document;
use serde::{Deserialize, Serialize};
#[cfg(any(all(target_arch = "wasm32", feature = "browser"), test))]
pub mod browser;
mod coordgen;
mod coordination;
pub(crate) use coordination::{carbon_donor_charge_pairs, expanded_ring_bond};
pub(crate) mod coordination_layout;
pub(crate) mod export_notices;
pub mod native_aromatic;
pub mod native_cleanup;
pub mod native_fischer;
pub mod native_import;
pub mod native_response;
pub use native_response::property_composition;
#[cfg(feature = "rdkit-reference")]
mod reference;
#[cfg(feature = "rdkit-reference")]
pub use reference::PythonEngine;

/// Internal engine request protocol (Request.protocol and reference-worker payloads); distinct from the operation API and document versions.
pub const PROTOCOL: u32 = 1;

#[derive(Debug, Clone, Serialize)]
pub struct Request {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_options: Option<crate::chemistry::document::DrawingOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<crate::cleanup::Options>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_ids: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atom_indicators: Option<Vec<crate::atom_labels::Indicator>>,
    pub protocol: u32,
    pub operation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Document>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Native molecular input whose graph and stereo are already prepared.
    /// It stays in-process; exchange worker requests continue to carry text.
    #[serde(skip)]
    pub prepared: Option<crate::chemistry::smiles::Prepared>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_layout: Option<std::collections::HashMap<u64, TextMetrics>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphic_paths: Option<std::collections::HashMap<u64, Vec<crate::graphics::PathCommand>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphic_parts: Option<std::collections::HashMap<u64, Vec<crate::scientific::Part>>>,
}
#[derive(Debug, Clone, Serialize)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}
impl Request {
    fn is_drawing_operation(&self) -> bool {
        matches!(
            self.operation.as_str(),
            "analyze" | "aromatic" | "clean" | "abbreviate" | "fischer" | "fischer_wedge"
        )
    }

    pub fn import_smiles(text: &str) -> Self {
        Self::import("smiles", text)
    }
    pub fn import(format: &str, text: &str) -> Self {
        Self {
            drawing_options: None,
            cleanup: None,
            selected_ids: None,
            atom_indicators: None,
            protocol: PROTOCOL,
            operation: "import".into(),
            document: None,
            text: Some(text.into()),
            format: Some(format.into()),
            prepared: None,
            text_layout: None,
            graphic_paths: None,
            graphic_parts: None,
        }
    }
    /// Lay out an already prepared molecule with the native import pipeline.
    pub fn import_prepared(prepared: crate::chemistry::smiles::Prepared) -> Self {
        let mut request = Self::import("prepared", "");
        request.text = None;
        request.prepared = Some(prepared);
        request
    }
    pub fn molecule(operation: &str, mut document: Document) -> Self {
        if operation == "export" {
            // ChemDraw and the other exchange formats have no dark canvas:
            // they get the drawing as it looks on the light canvas.
            document.canvas_theme = crate::canvas_theme::CanvasTheme::Light;
        }
        let graphic_parts = (operation == "export").then(|| {
            // Build parts as the scene does, so phase shading matches the canvas,
            // then give their custom colors back as they appear on the canvas.
            let canvas = document.canvas_theme;
            let shown = |color| match color {
                crate::palette::Color::Custom(rgb) => {
                    crate::palette::Color::Custom(canvas.color(rgb))
                }
                color => color,
            };
            crate::canvas_theme::canonical_document(&document)
                .graphics
                .iter()
                .filter(|g| {
                    matches!(
                        g.kind,
                        crate::graphics::GraphicKind::Symbol(_)
                            | crate::graphics::GraphicKind::Orbital(_)
                            | crate::graphics::GraphicKind::Icon
                    )
                })
                .map(|g| {
                    let mut parts = g.parts();
                    for part in &mut parts {
                        part.style.stroke = shown(part.style.stroke);
                        part.style.fill = part.style.fill.map(shown);
                    }
                    (g.id, parts)
                })
                .collect()
        });
        let graphic_paths = (operation == "export").then(|| {
            document
                .graphics
                .iter()
                .map(|g| (g.id, g.commands()))
                .collect()
        });
        // Exchange uses the renderer's measured text to keep centered and
        // right-aligned captions in place.
        let text_layout = (operation == "export").then(|| {
            document
                .annotations
                .iter()
                .map(|a| {
                    let layout = crate::typography::layout(&a.text, &a.format);
                    let scale = crate::style::DEFAULT.points_per_world();
                    let baseline = layout
                        .fragments
                        .first()
                        .map(|run| run.position.y + crate::style::text_ascent(&run.style))
                        .unwrap_or_else(|| crate::style::text_ascent(&a.format.style));
                    (
                        a.id,
                        TextMetrics {
                            width: layout.width * scale,
                            height: layout.height * scale,
                            baseline: baseline * scale,
                        },
                    )
                })
                .collect()
        });
        Self {
            drawing_options: None,
            cleanup: None,
            selected_ids: None,
            atom_indicators: (operation == "export")
                .then(|| crate::atom_labels::indicators(&document)),
            protocol: PROTOCOL,
            operation: operation.into(),
            document: Some(document),
            text: None,
            format: None,
            prepared: None,
            text_layout,
            graphic_paths,
            graphic_parts,
        }
    }
}
/// Import format of typed or pasted structure text, recognized by cheap markers.
pub fn text_format(text: &str) -> &'static str {
    if text.trim_start().starts_with("InChI=") {
        "inchi"
    } else if text.trim_start().starts_with("$RXN") {
        "rxn"
    } else if text.contains("M  END") {
        "mol"
    } else if text.contains("<CDXML") {
        "cdxml"
    } else if text.contains("V2000") || text.contains("V3000") {
        "mol"
    } else if text.replace("->", "").matches('>').count() == 2 {
        "rsmi"
    } else {
        "smiles"
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Analysis {
    pub smiles: String,
    /// Information lost from the plain SMILES, retained with cached properties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smiles_notice: Option<String>,
    pub formula: String,
    #[serde(default)]
    pub display_formula: String,
    #[serde(default)]
    pub mass_percent: Vec<(String, f64)>,
    pub mass: f64,
    pub exact_mass: f64,
    pub logp: f64,
    pub tpsa: f64,
    pub donors: u32,
    pub acceptors: u32,
    pub rings: u32,
    #[serde(default)]
    pub unpaired_electrons: u32,
    pub inchi: String,
    pub inchikey: String,
}
impl Analysis {
    /// The analysis with mass, exact_mass, logp and tpsa rounded to 9
    /// decimal places, which removes floating-point noise. Every surface
    /// that reports properties (MCP, CLI, Python) reports these.
    pub fn rounded(mut self) -> Self {
        // Adding 0.0 normalizes negative zero after rounding.
        let round = |value: f64| (value * 1e9).round() / 1e9 + 0.0;
        self.mass = round(self.mass);
        self.exact_mass = round(self.exact_mass);
        self.logp = round(self.logp);
        self.tpsa = round(self.tpsa);
        self
    }
}

/// Inspector results keep unvalidated composition separate from identifiers,
/// descriptors and the application's reusable strict analysis.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PropertyAnalysis {
    Complete(Analysis),
    Drawn(DrawnProperties),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrawnProperties {
    pub formula: String,
    pub display_formula: String,
    pub mass: f64,
    pub exact_mass: f64,
    /// Why valence-dependent descriptors could not be returned.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub document: Option<Document>,
    pub analysis: Option<Analysis>,
    pub output: Option<String>,
    pub engine_version: String,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Shared contract for native operations and optional custom chemistry backends.
pub trait ChemistryEngine: Send + Sync {
    fn execute(
        &self,
        request: Request,
    ) -> impl std::future::Future<Output = Result<Response, String>> + Send;
}

/// Molecular response backend used after local drawing operations are dispatched.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeBackend;

impl ChemistryEngine for NativeBackend {
    async fn execute(&self, request: Request) -> Result<Response, String> {
        native_response::execute(request)
            .await
            .map_err(|error| error.to_string())
    }
}

/// Native drawing and chemistry operations behind a checked request interface.
/// `with_backend` retains local exchange conversions for custom backends.
#[derive(Clone)]
pub struct LocalEngine<B = NativeBackend> {
    chemistry: B,
    native_responses: bool,
    inchi: Option<native_response::Config>,
    #[cfg(all(target_arch = "wasm32", feature = "browser"))]
    load_cancel: Option<reshiki_browser_worker::Cancel>,
}

impl Default for LocalEngine<NativeBackend> {
    fn default() -> Self {
        Self {
            native_responses: true,
            chemistry: NativeBackend,
            inchi: None,
            #[cfg(all(target_arch = "wasm32", feature = "browser"))]
            load_cancel: None,
        }
    }
}

impl LocalEngine<NativeBackend> {
    /// Tie this browser import to the host's current load.
    #[cfg(all(target_arch = "wasm32", feature = "browser"))]
    pub fn for_load(cancel: &reshiki_browser_worker::Cancel) -> Self {
        Self {
            load_cancel: Some(cancel.clone()),
            ..Self::default()
        }
    }

    /// Try strict analysis first. The inspector can still show the drawn
    /// composition when valence checks or descriptor calculation refuse it.
    pub async fn analyze_properties(
        &self,
        fragment: impl Into<crate::editing::AnalysisFragment>,
    ) -> Result<PropertyAnalysis, String> {
        let fragment = fragment.into();
        #[cfg(all(target_arch = "wasm32", feature = "browser"))]
        if self.inchi.is_none()
            && let Some(result) = browser::properties(&fragment).await
        {
            return result;
        }
        native_response::analyze_properties(fragment, self.inchi.clone()).await
    }

    /// A headless library engine whose Rust InChI kernel runs in-process.
    /// The default engine continues to use the isolated application helper.
    pub fn in_process() -> Self {
        Self {
            inchi: Some(native_response::Config::in_process()),
            ..Self::default()
        }
    }
}

impl<B: ChemistryEngine> LocalEngine<B> {
    pub fn with_backend(chemistry: B) -> Self {
        Self {
            chemistry,
            native_responses: false,
            inchi: None,
            #[cfg(all(target_arch = "wasm32", feature = "browser"))]
            load_cancel: None,
        }
    }

    pub async fn request(&self, request: Request) -> Result<Response, String> {
        self.execute(request).await
    }
}

impl<B: ChemistryEngine> ChemistryEngine for LocalEngine<B> {
    async fn execute(&self, mut request: Request) -> Result<Response, String> {
        if request.protocol != PROTOCOL {
            return Err("Unsupported protocol version".into());
        }
        // A query is a graph of predicates. Passing its placeholder atoms to
        // molecular perception or an ordinary exporter would discard them.
        if request.format.as_deref() == Some("smarts")
            && matches!(request.operation.as_str(), "import" | "export")
        {
            return crate::task::spawn_blocking(move || {
                let (document, output) = if request.operation == "import" {
                    let text = request.text.as_deref().ok_or("Missing SMARTS pattern")?;
                    (Some(crate::smarts::read(text)?), None)
                } else {
                    let doc = request.document.as_ref().ok_or("Missing drawing")?;
                    (None, Some(crate::smarts::write(doc)?))
                };
                Ok(Response {
                    document,
                    output,
                    analysis: None,
                    engine_version: crate::chemistry::RDKIT_VERSION.into(),
                    warnings: Vec::new(),
                })
            })
            .await
            .map_err(|error| error.to_string())?;
        }
        if request.document.as_ref().is_some_and(Document::has_smarts) {
            return Err("This operation needs a molecule. Use Copy as SMARTS or save as .rsk to keep query constraints.".into());
        }
        // Drawing operations never edit calculation records. Keep the originals
        // across both worker and local JSON round trips, which quantize arrays
        // for file storage and discard in-memory row and orbital identities.
        if self.native_responses
            && request.is_drawing_operation()
            && let Some(document) = &mut request.document
        {
            document.science.check_budget()?;
            let science = std::mem::take(&mut document.science);
            let mut response = self.dispatch(request).await?;
            if let Some(edited) = &mut response.document {
                edited.science = science;
            }
            return Ok(response);
        }
        self.dispatch(request).await
    }
}

impl<B: ChemistryEngine> LocalEngine<B> {
    async fn dispatch(&self, mut request: Request) -> Result<Response, String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        #[cfg(all(target_arch = "wasm32", feature = "browser"))]
        if self.native_responses
            && self.inchi.is_none()
            && let Some(result) = browser::execute(&request, self.load_cancel.as_ref()).await
        {
            return result;
        }
        if self.native_responses
            && matches!(request.operation.as_str(), "fischer" | "fischer_wedge")
        {
            return native_fischer::execute(request, self.inchi.clone())
                .await
                .map_err(|error| error.to_string());
        }
        if self.native_responses && request.operation == "clean" {
            return native_cleanup::execute(request, self.inchi.clone())
                .await
                .map_err(|error| error.to_string());
        }
        if self.native_responses && request.operation == "aromatic" {
            return native_aromatic::execute(request, self.inchi.clone())
                .await
                .map_err(|error| error.to_string());
        }
        if request.operation == "abbreviate" {
            let document = request
                .document
                .take()
                .ok_or("Missing abbreviation drawing")?;
            let selected = request.selected_ids.clone().unwrap_or_default();
            let label = request.text.clone();
            let replace = request.format.as_deref() == Some("replace");
            request.document = Some(
                crate::task::spawn_blocking(move || {
                    use crate::chemistry::{abbreviations, document as chemistry};
                    document.validate()?;
                    let policy = abbreviations::AttachmentPolicy::SharedAnchor;
                    abbreviations::validate_with_policy(&document, policy)
                        .map_err(|e| e.to_string())?;
                    let molecule = chemistry::prepare(&document).map_err(|e| e.to_string())?;
                    if replace {
                        abbreviations::replace_with_policy(
                            &document,
                            &selected,
                            label.as_deref().unwrap_or(""),
                            policy,
                        )
                        .map_err(|e| e.to_string())
                    } else {
                        abbreviations::find_with_policy(
                            &document,
                            &molecule,
                            &selected,
                            label.as_deref(),
                            policy,
                        )
                        .map_err(|e| e.to_string())
                    }
                })
                .await
                .map_err(|e| format!("Abbreviation edit failed: {e}"))??,
            );
            // Reuse drawing reconstruction and analysis for the edited snapshot.
            // Unlike Analyze, the original abbreviation operation accepts an empty drawing.
            request.operation = "finish_abbreviation".into();
        }
        if self.native_responses
            && (matches!(
                request.operation.as_str(),
                "analyze" | "finish_abbreviation"
            ) || request.operation == "export"
                && matches!(
                    request.format.as_deref(),
                    Some("smiles" | "mol" | "inchi" | "cdxml" | "cdx")
                ))
        {
            return native_response::execute_with_config(request, self.inchi.clone())
                .await
                .map_err(|e| e.to_string());
        }
        if request.operation == "export"
            && let Some(format @ ("rxn" | "rsmi")) = request.format.as_deref()
        {
            let reaction_smiles = format == "rsmi";
            use crate::chemistry::reaction;
            let document = request.document.take().ok_or("Missing reaction drawing")?;
            let mut warnings =
                export_notices::notices(&document, format, export_notices::Route::Reaction);
            let selected = request.selected_ids.take();
            let output = crate::task::spawn_blocking(move || {
                if reaction_smiles {
                    reaction::write_smiles_with_axial_loss(&document, selected.as_deref()).map(
                        |(output, axial_loss)| {
                            (
                                output,
                                axial_loss.then_some(native_response::SMILES_AXIAL_NOTICE),
                            )
                        },
                    )
                } else {
                    reaction::write_rxn_with_fallback(&document, selected.as_deref()).map(
                        |(output, stereo_fallback)| {
                            (
                                output,
                                stereo_fallback
                                    .then_some(crate::chemistry::molfile::STEREO_FALLBACK_NOTICE),
                            )
                        },
                    )
                }
            })
            .await
            .map_err(|e| format!("Reaction export failed: {e}"))?;
            match output {
                Ok((output, notice)) => {
                    warnings.extend(notice.map(str::to_owned));
                    return Ok(Response {
                        document: None,
                        analysis: None,
                        output: Some(output),
                        engine_version: crate::chemistry::RDKIT_VERSION.into(),
                        warnings,
                    });
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        if self.native_responses && request.operation == "import" {
            // The ChemDraw readers read a binary file as CDXML; their errors
            // name the format of the file instead.
            let cdx = request.format.as_deref() == Some("cdx");
            return match native_import::execute(request, self.inchi.clone())
                .await
                .map_err(|e| {
                    let message = e.to_string();
                    if cdx {
                        message
                            .replace("molecular CDXML", "CDX")
                            .replace("CDXML", "CDX")
                    } else {
                        message
                    }
                })? {
                native_import::Outcome::Complete(response) => Ok(*response),
                native_import::Outcome::Deferred(_) => {
                    Err("Native import unexpectedly deferred an import operation".into())
                }
            };
        }
        let binary = request.format.as_deref() == Some("cdx");
        let export_binary = binary && request.operation == "export";
        if request.operation == "import"
            && (binary || request.format.as_deref() == Some("cdxml") && request.text.is_some())
        {
            let text = request.text.take().unwrap_or_default();
            request.text = Some(
                crate::task::spawn_blocking(move || {
                    let xml = if binary {
                        if text.trim().is_empty() {
                            return Err("Enter a structure first".into());
                        }
                        if text.len() > crate::exchange::LIMIT.div_ceil(3) * 4 {
                            return Err("Drawing exceeds the 16 MB structure limit".into());
                        }
                        let bytes = STANDARD
                            .decode(text)
                            .map_err(|_| "Invalid binary drawing base64")?;
                        crate::exchange::from_cdx_tolerant(&bytes)?
                    } else {
                        text
                    };
                    Ok::<_, String>(
                        match crate::chemistry::cdxml::symbol_text_to_unicode(&xml) {
                            std::borrow::Cow::Owned(mapped) => mapped,
                            std::borrow::Cow::Borrowed(_) => xml,
                        },
                    )
                })
                .await
                .map_err(|e| format!("Drawing conversion failed: {e}"))??,
            );
            request.format = Some("cdxml".into());
        } else if export_binary {
            request.format = Some("cdxml".into());
        }
        let mut response = self.chemistry.execute(request).await?;
        if export_binary {
            let xml = response.output.take().ok_or("Missing exported drawing")?;
            response.output = Some(
                crate::task::spawn_blocking(move || {
                    crate::exchange::to_cdx(&xml).map(|bytes| STANDARD.encode(bytes))
                })
                .await
                .map_err(|e| format!("Drawing conversion failed: {e}"))??,
            );
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests;
