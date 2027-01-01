//! The `file_open` and `file_save` tools: session documents from and to
//! files inside the folders the user granted at startup ([`crate::access`]).
//!
//! Every file request goes through [`Grants`];
//! [`FILE_FORMATS`](crate::access::extensions::FILE_FORMATS) maps each
//! extension to its import and export format. The tools are listed even when
//! no folder is granted, so the catalog stays the same; their calls then fail
//! with `access_denied` and say how folders are granted.
use super::{
    budget::Budgets,
    catalog::arguments,
    documents::IMPORT_FORMATS,
    error::{ErrorKind, OpError},
    exec::Context,
    export::{self, export_bytes},
    import::{self, Import, Source, import_document},
    policy::Access,
    result::ToolResult,
    store::Documents,
    wire::{
        DocHandle, Principal, SvgText, described, handle_schema, nullable, svg_text_schema,
        warnings,
    },
};
use crate::{
    access::{
        Grants, WriteMode,
        extensions::{FileFormat, READ, WRITE, extension_not_allowed},
    },
    document::Document,
    engine::LocalEngine,
    envelope::{ExportReceipt, Versions},
    tool_spec::{Hints, ToolSpec},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

/// Paths longer than this many bytes are refused, as the grants refuse them.
pub(crate) const MAX_PATH_BYTES: usize = 4096;

pub const FILE_OPEN: ToolSpec = ToolSpec {
    name: "file_open",
    title: Some("Open file"),
    description: "Open a structure file or a native ReShiki drawing as a new session document and return what import returns, plus source {path, bytes}. Files are at most max_text_bytes. Every call creates another document; close the ones you no longer need with document_close.",
    input_schema: open_schema,
    hints: Some(Hints {
        read_only: false,
        destructive: false,
        idempotent: false,
        open_world: false,
    }),
};

pub const FILE_SAVE: ToolSpec = ToolSpec {
    name: "file_save",
    title: Some("Save file"),
    description: "Save a session document as a file: a native ReShiki drawing (reshiki or rsk, .rsk), svg, pdf or png figures, or cdxml, cdx, mol, rxn, smiles, smarts, rsmi or inchi chemistry, made exactly as export makes them. Every file is at most max_output_bytes. Returns a receipt {path, format, byte_len, replaced, detail}.",
    input_schema: save_schema,
    hints: Some(Hints {
        read_only: false,
        destructive: true,
        idempotent: false,
        open_world: false,
    }),
};

/// The `format` values file_save accepts besides `null`.
const SAVE_FORMATS: &[&str] = &[
    "reshiki", "rsk", "svg", "pdf", "png", "cdxml", "cdx", "mol", "rxn", "smiles", "smarts",
    "rsmi", "inchi",
];

fn path_schema() -> Value {
    json!({"type": "string", "maxLength": MAX_PATH_BYTES})
}

fn open_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": described(path_schema(), "An absolute path inside a folder the user granted for reading when the server started; info lists the granted folders and the extensions files open from."),
            "format": {"type": "string", "enum": IMPORT_FORMATS, "description": "auto follows the extension (.rsk, .reshiki and .moruno drawings; .mol, .rxn, .rsmi, .cdxml, .cdx, .smi, .smiles, .smarts and .inchi structures); any other format must be the extension's own. name is not a file format."},
        },
        "required": ["path", "format"],
        "additionalProperties": false,
    })
}

fn save_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "document": handle_schema(),
            "path": described(path_schema(), "An absolute path inside a folder the user granted for writing when the server started; info lists the granted folders and the extensions files save to. The parent folder must exist; folders are never created."),
            "format": described(nullable(json!({"type": "string", "enum": SAVE_FORMATS})), "null follows the extension; any other format must be the extension's own."),
            "overwrite": {"type": "boolean", "description": "An existing file is kept unless this is true, which replaces it."},
            "pages": described(nullable(json!({"type": "boolean"})), "true saves every publication page as one PDF; null or false otherwise."),
            "svg_text": svg_text_schema(),
        },
        "required": ["document", "path", "format", "overwrite", "pages", "svg_text"],
        "additionalProperties": false,
    })
}

/// The `file_open` arguments as sent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenArgs {
    path: String,
    format: import::Format,
}

/// Decoded `file_open` arguments: the format is never `auto`.
#[derive(Debug)]
pub(crate) struct Open {
    path: String,
    format: import::Format,
}

/// The import formats a file can be read as.
const OPEN_FORMATS: [import::Format; 9] = [
    import::Format::Reshiki,
    import::Format::Mol,
    import::Format::Rxn,
    import::Format::Rsmi,
    import::Format::Inchi,
    import::Format::Cdxml,
    import::Format::Cdx,
    import::Format::Smiles,
    import::Format::Smarts,
];

/// A `file_save` `format`, exactly [`SAVE_FORMATS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SaveFormat {
    #[serde(alias = "rsk")]
    Reshiki,
    Svg,
    Pdf,
    Png,
    Cdxml,
    Cdx,
    Mol,
    Rxn,
    Smiles,
    Smarts,
    Rsmi,
    Inchi,
}

impl SaveFormat {
    const ALL: [Self; 12] = [
        Self::Reshiki,
        Self::Svg,
        Self::Pdf,
        Self::Png,
        Self::Cdxml,
        Self::Cdx,
        Self::Mol,
        Self::Rxn,
        Self::Smiles,
        Self::Smarts,
        Self::Rsmi,
        Self::Inchi,
    ];

    fn name(self) -> &'static str {
        match self.export() {
            Some(format) => format.name(),
            None => "reshiki",
        }
    }

    /// The export format, or `None` for a native drawing.
    fn export(self) -> Option<export::Format> {
        Some(match self {
            Self::Reshiki => return None,
            Self::Svg => export::Format::Svg,
            Self::Pdf => export::Format::Pdf,
            Self::Png => export::Format::Png,
            Self::Cdxml => export::Format::Cdxml,
            Self::Cdx => export::Format::Cdx,
            Self::Mol => export::Format::Mol,
            Self::Rxn => export::Format::Rxn,
            Self::Smiles => export::Format::Smiles,
            Self::Smarts => export::Format::Smarts,
            Self::Rsmi => export::Format::Rsmi,
            Self::Inchi => export::Format::Inchi,
        })
    }
}

/// The `file_save` arguments as sent.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveArgs {
    document: DocHandle,
    path: String,
    #[serde(default)]
    format: Option<SaveFormat>,
    overwrite: bool,
    #[serde(default)]
    pages: Option<bool>,
    #[serde(default)]
    svg_text: Option<SvgText>,
}

/// Decoded `file_save` arguments: the format is resolved.
#[derive(Debug)]
pub(crate) struct Save {
    document: DocHandle,
    path: String,
    format: SaveFormat,
    overwrite: bool,
    pages: bool,
    svg_text: SvgText,
}

pub(crate) fn check_length(path: &str) -> Result<(), OpError> {
    if path.len() > MAX_PATH_BYTES {
        return Err(OpError {
            reason: Some("path_invalid"),
            ..OpError::invalid(format!(
                "path_invalid: the path is {} bytes; at most {MAX_PATH_BYTES} are allowed",
                path.len()
            ))
            .param("path")
        });
    }
    Ok(())
}

/// The format `path`'s extension maps to in `direction`, which `requested`
/// must equal unless it is `None` (follow the extension). An extension
/// without such a format is `extension_not_allowed`, as the grants report it.
fn resolve(
    path: &str,
    requested: Option<&'static str>,
    direction: fn(&FileFormat) -> Option<&'static str>,
    allowed: &[&str],
    verb: &str,
) -> Result<&'static str, OpError> {
    let Some((row, format)) = FileFormat::of(path).and_then(|row| Some((row, direction(row)?)))
    else {
        return Err(extension_not_allowed(path, allowed).into());
    };
    match requested {
        Some(requested) if requested != format => Err(OpError::invalid(format!(
            "format {requested} does not match the .{} extension, which {verb} as {format}",
            row.ext
        ))
        .param("format")),
        _ => Ok(format),
    }
}

/// Decodes `file_open`: the path fits, its extension opens, and an explicit
/// format is the extension's own. `auto` becomes the extension's format.
pub(crate) fn decode_open(args: Value) -> Result<Open, OpError> {
    let OpenArgs { path, format } = arguments(args)?;
    check_length(&path)?;
    let requested = (format != import::Format::Auto).then(|| format.name());
    let name = resolve(&path, requested, |row| row.import, &READ, "opens")?;
    let format = OPEN_FORMATS
        .into_iter()
        .find(|format| format.name() == name)
        .ok_or_else(|| OpError::invalid(format!("format {name} cannot be opened")))?;
    Ok(Open { path, format })
}

/// Decodes `file_save`: the path fits, its extension saves, and an explicit
/// format is the extension's own. `pages: true` needs format pdf.
pub(crate) fn decode_save(args: Value) -> Result<Save, OpError> {
    let SaveArgs {
        document,
        path,
        format,
        overwrite,
        pages,
        svg_text,
    } = arguments(args)?;
    check_length(&path)?;
    let requested = format.map(SaveFormat::name);
    let name = resolve(&path, requested, |row| row.export, &WRITE, "saves")?;
    let format = SaveFormat::ALL
        .into_iter()
        .find(|format| format.name() == name)
        .ok_or_else(|| OpError::invalid(format!("format {name} cannot be saved")))?;
    let pages = pages.unwrap_or(false);
    if pages && format != SaveFormat::Pdf {
        return Err(OpError::invalid("pages is valid only with format pdf").param("pages"));
    }
    Ok(Save {
        document,
        path,
        format,
        overwrite,
        pages,
        svg_text: svg_text.unwrap_or_default(),
    })
}

/// File contents through [`reshiki_io::compatibility::import_text`]: binary
/// CDX as base64, everything else as UTF-8.
fn contents(format: import::Format, bytes: Vec<u8>) -> Result<String, OpError> {
    reshiki_io::compatibility::import_text(format.name(), bytes).map_err(OpError::failed)
}

/// Opens a granted file of at most [`Budgets::max_text_bytes`] as a new
/// session document, through [`import_document`] as `import` reads text.
///
/// The import result with `source: {path, bytes}` in its value.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn file_open(
    ctx: Context,
    store: Arc<dyn Documents>,
    engine: LocalEngine,
    grants: Arc<Grants>,
    who: Principal,
    versions: Versions,
    budgets: Budgets,
    open: Open,
) -> Result<ToolResult, OpError> {
    let Open { path, format } = open;
    let limit = budgets.max_text_bytes;
    let (text, bytes) = ctx
        .blocking({
            let path = path.clone();
            move || {
                let bytes = grants.read(&path, limit, &READ)?;
                let len = bytes.len();
                Ok((contents(format, bytes)?, len))
            }
        })
        .await?;
    let import = Import { format, text };
    let source = Source { path, bytes };
    import_document(
        ctx,
        store,
        engine,
        None,
        who,
        versions,
        import,
        Some(source),
    )
    .await
}

/// The receipt of a saved file.
#[derive(Debug, Serialize)]
struct SaveReceipt {
    path: String,
    format: String,
    byte_len: usize,
    replaced: bool,
    detail: Option<String>,
}

/// The envelope value of a save.
#[derive(Debug, Serialize)]
struct Saved {
    receipt: SaveReceipt,
}

/// The native file of `doc`, `Document::file_json` as the app saves it, at
/// most `limit` ([`Budgets::max_output_bytes`]) bytes, as [`export_bytes`]
/// bounds every other format.
fn native_bytes(doc: &Document, limit: usize) -> Result<Vec<u8>, OpError> {
    let bytes = doc.file_json().map_err(OpError::failed)?;
    if bytes.len() > limit {
        return Err(OpError::new(
            ErrorKind::Budget,
            format!(
                "The reshiki file is {} bytes; max_output_bytes allows at most {limit}. Reduce the drawing",
                bytes.len()
            ),
        ));
    }
    Ok(bytes)
}

/// Saves a snapshot of the document to a granted file.
///
/// - reshiki: the native file, [`native_bytes`];
/// - every other format: [`export_bytes`], with SVG text outlined unless live.
///
/// Both are at most [`Budgets::max_output_bytes`], as export's files are.
///
/// The write is the effect, after the last cancellation point: a new file is
/// published without clobbering anything, and `overwrite: true` replaces a
/// regular file. `{value: {receipt: {path, format, byte_len, replaced,
/// detail}}, warnings, validation, versions}`; the producer's warnings come
/// first, then the write's.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn file_save(
    mut ctx: Context,
    store: Arc<dyn Documents>,
    engine: LocalEngine,
    grants: Arc<Grants>,
    who: Principal,
    versions: Versions,
    budgets: Budgets,
    save: Save,
) -> Result<ToolResult, OpError> {
    let Save {
        document,
        path,
        format,
        overwrite,
        pages,
        svg_text,
    } = save;
    let req = ctx.request(who, Access::Read);
    let doc = ctx
        .blocking(move || {
            let snapshot = store.snapshot(&req, &document)?;
            Ok(Arc::unwrap_or_clone(snapshot.doc))
        })
        .await?;
    let (bytes, receipt, mut messages) = match format.export() {
        Some(export) => export_bytes(&ctx, &engine, doc, export, pages, svg_text, &budgets).await?,
        None => {
            let limit = budgets.max_output_bytes;
            let bytes = ctx.blocking(move || native_bytes(&doc, limit)).await?;
            let receipt = ExportReceipt {
                format: format.name().to_owned(),
                byte_len: bytes.len(),
                detail: None,
            };
            (bytes, receipt, Vec::new())
        }
    };
    let mode = if overwrite {
        WriteMode::Replace
    } else {
        WriteMode::CreateNew
    };
    let written = ctx
        .effect(move || Ok(grants.write_atomic(&path, &bytes, mode, &WRITE)?))
        .await?;
    messages.extend(warnings(written.warnings));
    Ok(ToolResult::valid(
        Saved {
            receipt: SaveReceipt {
                path: written.path,
                format: receipt.format,
                byte_len: written.bytes,
                replaced: written.replaced,
                detail: receipt.detail,
            },
        },
        messages,
        versions,
    ))
}

#[cfg(test)]
mod tests;
