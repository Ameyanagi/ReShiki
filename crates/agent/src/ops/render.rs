//! The `render` tool: a preview image of a session document, as the
//! assistant's canvas tools show the drawing. Publication files come from
//! [`export`](super::export).
use super::{
    budget::{Budgets, RenderBudget},
    catalog::arguments,
    error::{ErrorKind, OpError},
    exec::Context,
    ids,
    policy::Access,
    result::{Blob, Image, ToolResult},
    store::Documents,
    wire::{
        DocHandle, ObjectId, Principal, SvgText, described, handle_schema, ids_schema, nullable,
        svg_text_schema,
    },
};
use crate::{
    canvas_tools,
    document::Document,
    editing,
    envelope::Versions,
    scene,
    tool_spec::{Hints, ToolSpec},
};
use reshiki_io::payload;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

/// The `format` values the render operation accepts.
pub const FORMATS: &[&str] = &["png", "svg"];

pub const RENDER: ToolSpec = ToolSpec {
    name: "render",
    title: Some("Render preview"),
    description: "Render a session document as a preview to look at. This is the editor's preview, not a publication file; use export for files.",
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
            "format": {"type": "string", "enum": FORMATS, "description": "png is drawn on white, scaled up to 3x and down to fit within max_width × max_height pixels. svg is the drawing with a transparent surround."},
            "max_width": described(nullable(side_schema()), "Pixels; null for 1600. max_width × max_height is at most render.max_pixels, as info reports."),
            "max_height": described(nullable(side_schema()), "Pixels; null for 1000."),
            "ids": described(nullable(ids_schema()), "The part to render, or null for the whole drawing."),
            "svg_text": svg_text_schema(),
        },
        "required": ["document", "format", "max_width", "max_height", "ids", "svg_text"],
        "additionalProperties": false,
    })
}

/// The default [`RenderBudget`](super::budget::RenderBudget) side limits.
pub(crate) fn side_schema() -> Value {
    json!({
        "type": "integer",
        "minimum": RenderBudget::DEFAULT.min_side,
        "maximum": RenderBudget::DEFAULT.max_side,
    })
}

/// A render `format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Png,
    Svg,
}

/// The `render` arguments as sent.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    document: DocHandle,
    format: Format,
    #[serde(default)]
    max_width: Option<u32>,
    #[serde(default)]
    max_height: Option<u32>,
    #[serde(default)]
    ids: Option<Vec<ObjectId>>,
    #[serde(default)]
    svg_text: Option<SvgText>,
}

/// The decoded `render` arguments, with the default size filled in.
#[derive(Debug)]
pub(crate) struct Render {
    pub(super) editable: bool,
    document: DocHandle,
    format: Format,
    width: u32,
    height: u32,
    ids: Option<Vec<ObjectId>>,
    svg_text: SvgText,
}

/// Decodes the arguments and checks the size before any work runs.
///
/// A null side takes the budget's default. Each side must be within
/// [`RenderBudget::min_side`](super::budget::RenderBudget::min_side) and
/// [`RenderBudget::max_side`](super::budget::RenderBudget::max_side)
/// ([`ErrorKind::InvalidArguments`]; the schema also forbids 0), and the
/// pixel count within
/// [`RenderBudget::max_pixels`](super::budget::RenderBudget::max_pixels)
/// ([`ErrorKind::Budget`]).
pub(crate) fn decode(args: Value, budgets: &Budgets) -> Result<Render, OpError> {
    let Arguments {
        document,
        format,
        max_width,
        max_height,
        ids,
        svg_text,
    } = arguments(args)?;
    if let Some(ids) = &ids {
        ids::check_count(ids, budgets)?;
    }
    let (width, height) = size(max_width, max_height, budgets)?;
    Ok(Render {
        editable: false,
        document,
        format,
        width,
        height,
        ids,
        svg_text: svg_text.unwrap_or_default(),
    })
}

/// The preview size for the given limits, checked as [`decode`] describes.
pub(crate) fn size(
    max_width: Option<u32>,
    max_height: Option<u32>,
    budgets: &Budgets,
) -> Result<(u32, u32), OpError> {
    let render = &budgets.render;
    let side = |name: &'static str, value: Option<u32>, default: u32| {
        let value = value.unwrap_or(default);
        if (render.min_side..=render.max_side).contains(&value) {
            Ok(value)
        } else {
            Err(OpError::invalid(format!(
                "{name} must be from {} to {} pixels",
                render.min_side, render.max_side
            ))
            .param(name))
        }
    };
    let width = side("max_width", max_width, render.default_width)?;
    let height = side("max_height", max_height, render.default_height)?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > render.max_pixels {
        return Err(OpError::new(
            ErrorKind::Budget,
            format!(
                "{width} × {height} is {pixels} pixels; render.max_pixels allows at most {}",
                render.max_pixels
            ),
        ));
    }
    Ok((width, height))
}

/// The envelope value of a render. `width` and `height` are the PNG's pixel
/// size, `null` for svg.
#[derive(Debug, Serialize)]
struct Rendered {
    width: Option<u32>,
    height: Option<u32>,
    byte_len: usize,
}

/// How to fit a preview over [`Budgets::max_output_bytes`].
const SHRINK: &str = "Reduce max_width and max_height, or pass ids to render part of the drawing";

/// The width and height in a PNG's IHDR chunk, which follows the 8-byte
/// signature.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let word = |at: usize| {
        png.get(at..at + 4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_be_bytes)
    };
    if png.get(12..16) != Some(b"IHDR".as_slice()) {
        return None;
    }
    Some((word(16)?, word(20)?))
}

/// A preview's bytes and, for a PNG, its pixel width and height.
pub(crate) struct Preview {
    pub(crate) bytes: Vec<u8>,
    pub(crate) size: Option<(u32, u32)>,
}

/// The preview of `doc`: png is
/// [`canvas_tools::image_within`] at the decoded size; svg is
/// [`scene::svg`], outlined by default. Either must fit
/// [`Budgets::max_output_bytes`].
pub(crate) fn preview(
    doc: &Document,
    format: Format,
    width: u32,
    height: u32,
    svg_text: SvgText,
    editable: bool,
    budgets: &Budgets,
) -> Result<Preview, OpError> {
    let (mut bytes, size, name) = match format {
        Format::Png => {
            let png = canvas_tools::image_within(doc, width, height).map_err(OpError::failed)?;
            let size = png_size(&png).ok_or_else(|| OpError::failed("internal error"))?;
            (png, Some(size), "png")
        }
        Format::Svg => {
            let svg = scene::svg(doc);
            let bytes = match svg_text {
                SvgText::Outline => crate::export::outlined_svg(svg).map_err(OpError::failed)?,
                SvgText::Live => svg.into_bytes(),
            };
            (bytes, None, "svg")
        }
    };
    if editable
        && let Some(envelope) = payload::for_picture(&doc.current()).map_err(OpError::failed)?
    {
        bytes = payload::embed(name, bytes, &envelope).map_err(OpError::failed)?;
    }
    if bytes.len() > budgets.max_output_bytes {
        return Err(OpError::new(
            ErrorKind::Budget,
            format!(
                "The {name} preview is {} bytes; max_output_bytes allows at most {}. {SHRINK}",
                bytes.len(),
                budgets.max_output_bytes
            ),
        ));
    }
    Ok(Preview { bytes, size })
}

/// Renders the document with read access.
///
/// A selection is checked with [`ids::resolve`] and cut out with
/// [`editing::selection`]. png comes back as an image and svg as the file
/// `drawing.svg`, both made by [`preview`].
///
/// The successful result contract is in [`super::catalog::RESULTS`].
pub(crate) async fn render(
    ctx: Context,
    store: Arc<dyn Documents>,
    who: Principal,
    versions: Versions,
    budgets: Budgets,
    render: Render,
) -> Result<ToolResult, OpError> {
    let Render {
        editable,
        document,
        format,
        width,
        height,
        ids,
        svg_text,
    } = render;
    let req = ctx.request(who, Access::Read);
    ctx.blocking(move || {
        let snapshot = store.snapshot(&req, &document)?;
        let part = match &ids {
            None => None,
            Some(ids) => Some(editing::selection(
                &snapshot.doc,
                &ids::resolve(&snapshot.doc, ids)?,
            )),
        };
        let doc = part.as_ref().unwrap_or(&snapshot.doc);
        let Preview { bytes, size } =
            preview(doc, format, width, height, svg_text, editable, &budgets)?;
        let result = ToolResult::valid(
            Rendered {
                width: size.map(|(width, _)| width),
                height: size.map(|(_, height)| height),
                byte_len: bytes.len(),
            },
            Vec::new(),
            versions,
        );
        Ok(match format {
            Format::Png => result.with_images(vec![Image {
                mime: "image/png",
                bytes,
            }]),
            Format::Svg => result.with_files(vec![Blob {
                mime: "image/svg+xml",
                name: "drawing.svg".to_owned(),
                bytes,
            }]),
        })
    })
    .await
}

#[cfg(test)]
mod tests;
