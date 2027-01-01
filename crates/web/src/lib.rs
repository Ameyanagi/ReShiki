#![forbid(unsafe_code)]
//! Headless ReShiki for the browser: structure import and export, figures and
//! previews, through wasm-bindgen. Each call reads and writes as the CLI and
//! the MCP tools do, so the results match the desktop's. packages/headless
//! wraps and tests these exports.
use reshiki_io::{
    engine::LocalEngine,
    export,
    formats::{self, EXPORT_PNG_PIXELS, SvgText},
    nmr::{self, Nucleus},
    orbital_scene, preview,
};
use reshiki_model::{canvas_theme::CanvasTheme, document::Document, scene};
use wasm_bindgen::prelude::*;

/// The largest preview side, as the MCP `render` tool allows.
const MAX_SIDE: u32 = 8192;

/// The editor's SVG preview of a drawing, with a transparent surround and
/// text outlined unless live text is asked for, as the `render` tool draws it.
fn preview_svg(
    doc: &Document,
    svg_text: SvgText,
    id_prefix: Option<&str>,
) -> Result<String, Error> {
    let svg = scene::svg(doc);
    let svg = match svg_text {
        SvgText::Live => svg,
        SvgText::Outline => text(export::outlined_svg(svg).map_err(failed)?)?,
    };
    Ok(scene::inline_ids(&svg, id_prefix))
}

/// The editor's PNG preview on white, scaled up to three times and down to fit
/// within `max_width` × `max_height` pixels and the export pixel budget:
/// [`preview::png`], the code the `render` tool draws with.
fn preview_png(doc: &Document, max_width: u32, max_height: u32) -> Result<Vec<u8>, Error> {
    if !(1..=MAX_SIDE).contains(&max_width) || !(1..=MAX_SIDE).contains(&max_height) {
        return Err(invalid(format!(
            "Preview sides must be 1 to {MAX_SIDE} pixels"
        )));
    }
    preview::png(doc, max_width, max_height, EXPORT_PNG_PIXELS).map_err(failed)
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
    #[wasm_bindgen(js_namespace = console)]
    fn warn(message: &str);
}

/// Report panics on the console; the browser build aborts on them.
#[wasm_bindgen(start)]
fn start() {
    std::panic::set_hook(Box::new(|info| error(&info.to_string())));
}

/// A JavaScript `Error` whose `code` is the operation error code the MCP
/// tools and the CLI report for the same failure: `invalid_arguments` for an
/// unknown format or option, `failed` for everything else.
type Error = JsValue;

fn coded(code: &str, message: String) -> Error {
    let error = js_sys::Error::new(&message);
    // Setting a property on a new Error cannot fail.
    let _ = js_sys::Reflect::set(&error, &"code".into(), &code.into());
    error.into()
}

fn failed(message: String) -> Error {
    coded("failed", message)
}

fn invalid(message: String) -> Error {
    coded("invalid_arguments", message)
}

fn text(bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes).map_err(|e| failed(e.to_string()))
}

/// `format` when [`formats::read`] accepts it.
fn input(format: &str) -> Result<&str, Error> {
    if formats::INPUT.contains(&format) {
        Ok(format)
    } else {
        Err(invalid(format!("Unknown input format {format}")))
    }
}

/// The SVG text mode: `outline` (also when not given) or `live`.
fn svg_text(mode: Option<String>) -> Result<SvgText, Error> {
    match mode {
        None => Ok(SvgText::Outline),
        Some(mode) => SvgText::named(&mode)
            .ok_or_else(|| invalid("svgText must be \"outline\" or \"live\"".to_owned())),
    }
}

/// Reads `data` as `format`.
async fn document(data: Vec<u8>, format: &str) -> Result<Document, Error> {
    formats::read(data, input(format)?).await.map_err(failed)
}

/// A native drawing and the warnings reported while importing it.
#[wasm_bindgen(getter_with_clone)]
pub struct ReadResult {
    pub drawing: String,
    pub warnings: Vec<String>,
}

/// Read `data` as `format`, keeping the native drawing and import warnings.
#[wasm_bindgen(js_name = read)]
pub async fn read(data: Vec<u8>, format: String) -> Result<ReadResult, Error> {
    let (doc, warnings) =
        formats::read_with_warnings(data, input(&format)?, &LocalEngine::default())
            .await
            .map_err(failed)?;
    let drawing = text(doc.file_json().map_err(failed)?)?;
    Ok(ReadResult { drawing, warnings })
}

/// Convert `data` read as `from` into the format `to`. The formats are those of
/// [`reshiki_io::formats`]; `svg_text` is `outline` (the default) or `live`.
#[wasm_bindgen]
pub async fn convert(
    data: Vec<u8>,
    from: String,
    to: String,
    svg_text_mode: Option<String>,
) -> Result<Vec<u8>, Error> {
    let mode = svg_text(svg_text_mode)?;
    if !formats::OUTPUT.contains(&to.as_str()) {
        return Err(invalid(format!("Unknown output format {to}")));
    }
    let engine = LocalEngine::default();
    let (doc, warnings) = formats::read_with_warnings(data, input(&from)?, &engine)
        .await
        .map_err(failed)?;
    let (bytes, details) = formats::write_with_details(doc, &to, &engine, mode)
        .await
        .map_err(failed)?;
    // convert returns bytes. read exposes input warnings programmatically.
    let cip_warning = reshiki_model::chemistry::stereo::cip::label::BUDGET_WARNING;
    if warnings
        .iter()
        .chain(&details)
        .any(|message| message == cip_warning)
    {
        warn(cip_warning);
    }
    Ok(bytes)
}

/// The editor's SVG preview of `data` read as `format`; `svg_text` is
/// `outline` (the default) or `live`, `theme` `light` or `dark` (the
/// editor's dark canvas) in place of the drawing's own, and `id_prefix` the
/// prefix of its IDs (see [`scene::inline_ids`]).
#[wasm_bindgen(js_name = renderSvg)]
pub async fn render_svg(
    data: Vec<u8>,
    format: String,
    svg_text_mode: Option<String>,
    theme: Option<String>,
    id_prefix: Option<String>,
) -> Result<String, Error> {
    let mode = svg_text(svg_text_mode)?;
    if id_prefix
        .as_deref()
        .is_some_and(|prefix| !scene::valid_id_prefix(prefix))
    {
        return Err(invalid(
            "idPrefix must be a letter followed by letters, digits, - or _".to_owned(),
        ));
    }
    let theme = match theme.as_deref() {
        None => None,
        Some("light") => Some(CanvasTheme::Light),
        Some("dark") => Some(CanvasTheme::Dark),
        Some(_) => return Err(invalid("theme must be \"light\" or \"dark\"".to_owned())),
    };
    let mut doc = document(data, &format).await?;
    if let Some(theme) = theme {
        doc.canvas_theme = theme;
    }
    preview_svg(&doc, mode, id_prefix.as_deref())
}

/// The editor's PNG preview of `data` read as `format`, within
/// `max_width` × `max_height` (1600 × 1000 when not given).
#[wasm_bindgen(js_name = renderPng)]
pub async fn render_png(
    data: Vec<u8>,
    format: String,
    max_width: Option<u32>,
    max_height: Option<u32>,
) -> Result<Vec<u8>, Error> {
    let doc = document(data, &format).await?;
    preview_png(&doc, max_width.unwrap_or(1600), max_height.unwrap_or(1000))
}

/// Draw a density cube with an ESP cube on a fixed colour scale.
#[wasm_bindgen(js_name = renderEsp)]
pub fn render_esp(density: &[u8], esp: &[u8], options: &str) -> Result<String, Error> {
    use reshiki_io::esp_scene::{self, Error};
    let options =
        serde_json::from_str(options).map_err(|error| invalid(format!("ESP options: {error}")))?;
    let rendered = esp_scene::render(density, esp, options).map_err(|problem| match problem {
        Error::Invalid(message) => invalid(message),
        Error::Failed(message) => failed(message),
    })?;
    serde_json::to_string(&rendered).map_err(|error| failed(error.to_string()))
}

/// The SMILES of `data` read as `format`.
#[wasm_bindgen]
pub async fn smiles(data: Vec<u8>, format: String) -> Result<String, Error> {
    let doc = document(data, &format).await?;
    text(formats::write(doc, "smiles").await.map_err(failed)?)
}

/// Standard InChI for ordinary structures, or nonstandard InChI for one
/// representable racemic (AND) or relative (OR) stereo group.
#[wasm_bindgen]
pub async fn inchi(data: Vec<u8>, format: String) -> Result<String, Error> {
    let doc = document(data, &format).await?;
    text(formats::write(doc, "inchi").await.map_err(failed)?)
}

/// Predict one molecule's NMR shifts, serialized as the CLI's result without
/// its session revision. The JS wrapper parses this into an ordinary object.
#[wasm_bindgen(js_name = predictNmr)]
pub async fn predict_nmr(data: Vec<u8>, format: String, nucleus: JsValue) -> Result<String, Error> {
    let nucleus = nucleus
        .as_string()
        .as_deref()
        .and_then(Nucleus::from_code)
        .ok_or_else(|| invalid("nucleus must be 1H or 13C".to_owned()))?;
    let doc = document(data, &format).await?;
    let shifts = nmr::predict_drawing(&doc, None, nucleus).map_err(failed)?;
    serde_json::to_string(&shifts).map_err(|error| failed(error.to_string()))
}

/// Add a TrueType or OpenType font (or collection) for figures and previews.
/// Text whose own font lacks a glyph, such as Japanese, falls back to it.
/// Returns how many faces it holds.
#[wasm_bindgen(js_name = addFont)]
pub fn add_font(bytes: Vec<u8>) -> Result<usize, Error> {
    reshiki_model::style::add_font(bytes).map_err(failed)
}

/// The ReShiki release version, shared with the application and npm package.
#[wasm_bindgen]
pub fn version() -> String {
    env!("RESHIKI_VERSION").into()
}

/// The exact compiled module initialized by this package, cloned into a worker
/// with independent memory by the JavaScript transport.
#[wasm_bindgen(js_name = workerModule)]
pub fn worker_module() -> JsValue {
    wasm_bindgen::module()
}

/// One calculation's molecule and orbitals, with their meshes: the headless
/// package's scenes ([`orbital_scene::Scene`]). The JavaScript wrapper keeps
/// them in the rendering worker and passes requests as JSON.
#[wasm_bindgen]
pub struct Scene(orbital_scene::Scene);

fn problem(problem: orbital_scene::Problem) -> Error {
    match problem {
        orbital_scene::Problem::Invalid(message) => invalid(message),
        orbital_scene::Problem::Failed(message) => failed(message),
    }
}

/// Open calculation `result` (by default the first with orbital
/// coefficients) of a native drawing (`rsk`) or a Molden file (`molden`) as
/// a scene.
#[wasm_bindgen(js_name = openScene)]
pub fn open_scene(data: Vec<u8>, format: &str, result: Option<u32>) -> Result<Scene, Error> {
    let result = result.map(|r| r as usize);
    match format {
        "rsk" => {
            let doc = Document::from_native_file(&data).map_err(failed)?;
            orbital_scene::Scene::open(&doc, result)
        }
        "molden" => orbital_scene::Scene::open_molden(&data, result),
        _ => {
            return Err(invalid(format!(
                "openScene reads rsk or molden, not {format}"
            )));
        }
    }
    .map(Scene)
    .map_err(problem)
}

/// Open matching XYZ and CLI orbital results in geometry order. On paths
/// the reference frame defines the orbital names and phase.
#[wasm_bindgen(js_name = openOrbitals)]
pub fn open_orbitals(
    xyz: &[u8],
    calculations: &[u8],
    reference: Option<u32>,
) -> Result<Scene, Error> {
    orbital_scene::Scene::open_orbitals(xyz, calculations, reference.map(|r| r as usize))
        .map(Scene)
        .map_err(problem)
}

#[wasm_bindgen]
impl Scene {
    /// [`orbital_scene::Info`] as JSON.
    pub fn info(&self) -> Result<String, Error> {
        serde_json::to_string(&self.0.info()).map_err(|e| failed(e.to_string()))
    }

    /// Show the orbitals of a JSON list of [`orbital_scene::Shown`].
    pub fn show(&mut self, shown: &str) -> Result<(), Error> {
        let shown: Vec<orbital_scene::Shown> =
            serde_json::from_str(shown).map_err(|e| invalid(e.to_string()))?;
        self.0.show(&shown).map_err(problem)
    }

    /// The SVG at a JSON [`orbital_scene::View`].
    pub fn render(&mut self, view: &str) -> Result<String, Error> {
        let view: orbital_scene::View =
            serde_json::from_str(view).map_err(|e| invalid(e.to_string()))?;
        self.0.render(&view).map_err(problem)
    }

    /// A full-resolution PNG of the same view. Keep the SVG in this worker.
    pub fn png(&mut self, view: &str, side: u32) -> Result<Vec<u8>, Error> {
        if side == 0 || u64::from(side).pow(2) > EXPORT_PNG_PIXELS {
            return Err(invalid("Scene size must be 1 to 4000 pixels".into()));
        }
        preview::scene_png(self.render(view)?, side).map_err(failed)
    }

    /// Build a path's next orbital sample, up to `ahead` samples past the
    /// frame drawn last's, keeping those within `keep`;
    /// [`orbital_scene::Progress`] as JSON.
    pub fn build(&mut self, ahead: usize, keep: usize) -> Result<String, Error> {
        serde_json::to_string(&self.0.build_next(ahead, keep)).map_err(|e| failed(e.to_string()))
    }
}
