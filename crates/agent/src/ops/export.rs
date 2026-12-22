//! The `export` tool: a session document as a publication or chemistry
//! file, made by the same code as the app's export.
use super::{
    budget::Budgets,
    catalog::arguments,
    documents::EXPORT_FORMATS,
    error::{ErrorKind, OpError},
    exec::Context,
    policy::Access,
    result::{Blob, ToolResult},
    store::Documents,
    wire::{
        DocHandle, ExportReceiptJson, Principal, SvgText, described, handle_schema, nullable,
        svg_text_schema, warnings,
    },
};
use crate::{
    document::Document,
    engine::{LocalEngine, Request},
    envelope::{ExportReceipt, Versions, Warning},
    export::Publication,
    tool_spec::{Hints, ToolSpec},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

pub const EXPORT: ToolSpec = ToolSpec {
    name: "export",
    title: Some("Export file"),
    description: "Export a session document as a file, exactly as the app's Export command makes it: svg, pdf or png figures on the drawing's background, or cdxml, cdx, mol, rxn, smiles, rsmi (reaction SMILES) or inchi chemistry. PNG resolution steps down from the style's dpi until the image fits export_png_pixels. The file comes back inline, at most max_output_bytes (info reports both budgets), with a receipt {format, byte_len, detail}.",
    input_schema: schema,
    hints: Some(Hints {
        read_only: true,
        destructive: false,
        idempotent: true,
        open_world: false,
    }),
};

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "document": handle_schema(),
            "format": {"type": "string", "enum": EXPORT_FORMATS},
            "pages": described(nullable(json!({"type": "boolean"})), "true exports every publication page as one PDF; it needs format pdf and a drawing with publication pages. null or false otherwise."),
            "svg_text": svg_text_schema(),
        },
        "required": ["document", "format", "pages", "svg_text"],
        "additionalProperties": false,
    })
}

/// An export `format`, exactly [`EXPORT_FORMATS`]. EMF output is not
/// offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Svg,
    Pdf,
    Png,
    Cdxml,
    Cdx,
    Mol,
    Rxn,
    Smiles,
    Rsmi,
    Inchi,
}

impl Format {
    /// The name in [`EXPORT_FORMATS`], which is also the app's format name
    /// and file extension.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Cdxml => "cdxml",
            Self::Cdx => "cdx",
            Self::Mol => "mol",
            Self::Rxn => "rxn",
            Self::Smiles => "smiles",
            Self::Rsmi => "rsmi",
            Self::Inchi => "inchi",
        }
    }

    /// The format named `name` in [`EXPORT_FORMATS`].
    pub(crate) fn named(name: &str) -> Option<Self> {
        serde_json::from_value(Value::String(name.to_owned())).ok()
    }

    pub(crate) fn mime(self) -> &'static str {
        match self {
            Self::Svg => "image/svg+xml",
            Self::Pdf => "application/pdf",
            Self::Png => "image/png",
            Self::Cdxml => "chemical/x-cdxml",
            Self::Cdx => "chemical/x-cdx",
            Self::Mol => "chemical/x-mdl-molfile",
            Self::Rxn => "chemical/x-mdl-rxnfile",
            Self::Smiles | Self::Rsmi => "chemical/x-daylight-smiles",
            Self::Inchi => "chemical/x-inchi",
        }
    }

    /// A figure the app renders itself; the other formats come from the
    /// chemistry engine.
    fn figure(self) -> bool {
        matches!(self, Self::Svg | Self::Pdf | Self::Png)
    }
}

/// The `export` arguments.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Export {
    #[serde(skip)]
    pub(super) editable: bool,
    document: DocHandle,
    format: Format,
    #[serde(default)]
    pages: Option<bool>,
    #[serde(default)]
    svg_text: Option<SvgText>,
}

/// Decodes the arguments. `pages: true` needs format pdf; `null` and
/// `false` are accepted with every format.
pub(crate) fn decode(args: Value) -> Result<Export, OpError> {
    let export: Export = arguments(args)?;
    if export.pages == Some(true) && export.format != Format::Pdf {
        return Err(OpError::invalid("pages is valid only with format pdf").param("pages"));
    }
    Ok(export)
}

/// The envelope value of an export.
#[derive(Debug, Serialize)]
struct Exported {
    receipt: ExportReceiptJson,
}

/// The file bytes, receipt and warnings of `doc` as `format`, made as the app
/// exports a drawing.
///
/// - svg, pdf and png: [`publication`](crate::export::publication) with
///   [`Budgets::export_png_pixels`] and [`Budgets::max_output_bytes`], as `App::export_figure`
///   (src/app/figure_export.rs) calls it with `FILE_PIXELS`. Its details
///   become the warnings in order: the PNG size first, then the notice that
///   the drawing was preserved for review. The receipt's detail is the PNG
///   size. SVG uses `svg-office` for outlined text, or `svg` for live text.
/// - cdxml, cdx, mol, rxn, smiles, rsmi and inchi: an engine `export`
///   request with the format set, as `App::export_drawing`
///   (src/app/files.rs) sends it. Its warnings become the warnings. No
///   output is [`ErrorKind::Failed`]; the app would save an empty file
///   (src/app/engine_jobs.rs `engine_done`). An empty InChI is
///   [`ErrorKind::Failed`] too: the InChI library gives no identifier for
///   some drawings, such as one with a wildcard atom. The engine returns
///   binary CDX as base64, which is decoded here.
///
/// Every error is [`ErrorKind::Failed`] with the app's message, except a file
/// over [`Budgets::max_output_bytes`], which is [`ErrorKind::Budget`].
#[allow(clippy::too_many_arguments)]
pub(crate) async fn export_bytes(
    ctx: &Context,
    engine: &LocalEngine,
    doc: Document,
    format: Format,
    pages: bool,
    svg_text: SvgText,
    editable: bool,
    budgets: &Budgets,
) -> Result<(Vec<u8>, ExportReceipt, Vec<Warning>), OpError> {
    let name = format.name();
    ctx.checkpoint()?;
    let made = if format.figure() {
        let figure_format = if format == Format::Svg && svg_text == SvgText::Outline {
            // SVG for Office is the publication export with text outlined as paths.
            "svg-office"
        } else {
            name
        };
        crate::export::publication_within(
            engine,
            doc,
            figure_format,
            pages,
            editable,
            crate::export::Background::Canvas,
            crate::style::DEFAULT.png_dpi,
            budgets.export_png_pixels,
            budgets.max_output_bytes,
        )
        .await
        .map(|Publication { bytes, details }| {
            let detail = if format == Format::Png {
                details.first().cloned()
            } else {
                None
            };
            (bytes, detail, details)
        })
    } else {
        let mut request = Request::molecule("export", doc);
        request.format = Some(name.into());
        engine.request(request).await.and_then(|response| {
            let output = response
                .output
                .ok_or_else(|| format!("The chemistry engine returned no {name} output"))?;
            if format == Format::Inchi && output.is_empty() {
                return Err("InChI has no identifier for this drawing".into());
            }
            let bytes = if format == Format::Cdx {
                STANDARD
                    .decode(output)
                    .map_err(|_| "Invalid binary drawing base64".to_owned())?
            } else {
                output.into_bytes()
            };
            Ok((bytes, None, response.warnings))
        })
    };
    ctx.checkpoint()?;
    let (bytes, detail, messages) = made.map_err(|error| {
        if error == crate::export::OVER_BYTES {
            OpError::new(
                ErrorKind::Budget,
                format!(
                    "The {name} file is more than {0} bytes; max_output_bytes allows at most {0}. Use live text or pdf, or reduce the drawing",
                    budgets.max_output_bytes
                ),
            )
        } else {
            OpError::failed(error)
        }
    })?;
    if bytes.len() > budgets.max_output_bytes {
        return Err(OpError::new(
            ErrorKind::Budget,
            format!(
                "The {name} file is {} bytes; max_output_bytes allows at most {}. Use svg or pdf, or reduce the drawing",
                bytes.len(),
                budgets.max_output_bytes
            ),
        ));
    }
    let receipt = ExportReceipt {
        format: name.to_owned(),
        byte_len: bytes.len(),
        detail,
    };
    Ok((bytes, receipt, warnings(messages)))
}

/// Exports the document with read access, through [`export_bytes`].
///
/// The successful result and attached file contract is in
/// [`super::catalog::RESULTS`].
pub(crate) async fn export(
    ctx: Context,
    store: Arc<dyn Documents>,
    engine: LocalEngine,
    who: Principal,
    versions: Versions,
    budgets: Budgets,
    export: Export,
) -> Result<ToolResult, OpError> {
    let Export {
        editable,
        document,
        format,
        pages,
        svg_text,
    } = export;
    let req = ctx.request(who, Access::Read);
    let doc = ctx
        .blocking(move || {
            let snapshot = store.snapshot(&req, &document)?;
            Ok(Arc::unwrap_or_clone(snapshot.doc))
        })
        .await?;
    let (bytes, receipt, warnings) = export_bytes(
        &ctx,
        &engine,
        doc,
        format,
        pages.unwrap_or(false),
        svg_text.unwrap_or_default(),
        editable,
        &budgets,
    )
    .await?;
    Ok(ToolResult::valid(
        Exported {
            receipt: ExportReceiptJson::from(&receipt),
        },
        warnings,
        versions,
    )
    .with_files(vec![Blob {
        mime: format.mime(),
        name: format!("drawing.{}", format.name()),
        bytes,
    }]))
}

#[cfg(test)]
mod tests;
