use reshiki_io::{engine::LocalEngine, export, formats, payload};
use reshiki_model::{document::Document, scene, style::DrawingStyle};

use crate::{bitmap_budget::BitmapBudget, styles};

pub struct Options<'a> {
    style: Option<&'a str>,
    width: Option<u32>,
    height: Option<u32>,
    dpi: Option<f64>,
    outline_svg: bool,
    editable: bool,
}

impl<'a> Options<'a> {
    pub fn new(
        style: Option<&'a str>,
        width: Option<u32>,
        height: Option<u32>,
        dpi: Option<f64>,
        svg_text: &str,
        editable: bool,
    ) -> Result<Self, String> {
        let outline_svg = match svg_text {
            "outline" => true,
            "live" => false,
            _ => return Err("svg_text must be 'outline' or 'live'".into()),
        };
        if width == Some(0) || height == Some(0) {
            return Err("Image dimensions must be positive".into());
        }
        if dpi.is_some_and(|dpi| !dpi.is_finite() || dpi <= 0.) {
            return Err("dpi must be a positive finite number".into());
        }
        if let Some(style) = style {
            styles::merge(&DrawingStyle::default(), style)?;
        }
        Ok(Self {
            style,
            width,
            height,
            dpi,
            outline_svg,
            editable,
        })
    }

    fn fit(&self, width: f64, height: f64) -> Option<f64> {
        match (self.width, self.height) {
            (Some(w), Some(h)) => Some((f64::from(w) / width).min(f64::from(h) / height)),
            (Some(w), None) => Some(f64::from(w) / width),
            (None, Some(h)) => Some(f64::from(h) / height),
            (None, None) => None,
        }
    }
}

pub async fn document(
    doc: Document,
    format: &str,
    options: &Options<'_>,
) -> Result<Vec<u8>, String> {
    document_inner(doc, format, options, None).await
}

pub(crate) async fn document_with_budget(
    doc: Document,
    format: &str,
    options: &Options<'_>,
    budget: &BitmapBudget,
) -> Result<Vec<u8>, String> {
    document_inner(doc, format, options, Some(budget)).await
}

async fn document_inner(
    doc: Document,
    format: &str,
    options: &Options<'_>,
    bitmap_budget: Option<&BitmapBudget>,
) -> Result<Vec<u8>, String> {
    let doc = styles::apply(doc, options.style)?;
    let engine = LocalEngine::in_process();
    let format = if format == "smiles" && crate::drawing::kind(&doc) == "reaction" {
        "rsmi"
    } else {
        format
    };
    if !matches!(format, "png" | "svg" | "pdf") {
        if format == "sdf" {
            let mut bytes = formats::write_with_engine(doc, "mol", &engine).await?;
            bytes.extend_from_slice(b"\n$$$$\n");
            return Ok(bytes);
        }
        return formats::write_with_engine(doc, format, &engine).await;
    }
    let (doc, _) = export::figure_document(&engine, doc).await?;
    let doc = doc.current();
    let drawing = if options.editable {
        payload::for_picture(&doc)?
    } else {
        None
    };
    // SVG and PDF stroke plain bonds, so editors restyle their widths.
    let primitives = if format == "png" {
        scene::primitives(&doc)
    } else {
        scene::vector_primitives(&doc)
    };
    let svg = scene::svg_of(&doc, primitives, Some(doc.canvas_theme.background()));
    let bytes = if format == "png" {
        let dpi = options.dpi.unwrap_or(f64::from(doc.drawing_style.png_dpi));
        png(svg, dpi, options, bitmap_budget)?
    } else {
        // Fit before outlining SVG text or writing the PDF's XMP metadata.
        let mut svg = svg;
        if options.width.is_some() || options.height.is_some() {
            let size = export::parse_svg(svg.clone())?.size();
            let width = f64::from(size.width());
            let height = f64::from(size.height());
            if let Some(scale) = options.fit(width, height) {
                svg = format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {width} {height}\">{svg}</svg>",
                    width * scale,
                    height * scale
                );
            }
        }
        if format == "pdf" {
            return export::single_pdf(&export::parse_svg(svg)?, drawing.as_deref());
        }
        if options.outline_svg {
            export::outlined_svg(svg)?
        } else {
            svg.into_bytes()
        }
    };
    match drawing {
        Some(data) => payload::embed(format, bytes, &data),
        None => Ok(bytes),
    }
}

fn png(
    svg: String,
    dpi: f64,
    options: &Options<'_>,
    bitmap_budget: Option<&BitmapBudget>,
) -> Result<Vec<u8>, String> {
    let tree = export::parse_svg(svg)?;
    let width = f64::from(tree.size().width());
    let height = f64::from(tree.size().height());
    let fit = options.fit(width, height);
    let scale = fit.unwrap_or(dpi / 96.);
    let w = ((width * scale).ceil().max(1.) as u32).min(options.width.unwrap_or(u32::MAX));
    let h = ((height * scale).ceil().max(1.) as u32).min(options.height.unwrap_or(u32::MAX));
    if u64::from(w) * u64::from(h) > formats::EXPORT_PNG_PIXELS {
        return Err(
            "PNG exceeds the 16 million pixel budget; reduce dpi or fit width/height".into(),
        );
    }
    let raw_bytes =
        usize::try_from(u64::from(w) * u64::from(h) * 4).map_err(|_| "Could not allocate image")?;
    // All async figure work is finished. Rendering and encoding run inline on
    // this permit-holder's thread, with no awaits or nested Rayon work that
    // could depend on workers blocked waiting for bitmap capacity.
    let _bitmap_permit = bitmap_budget
        .map(|budget| budget.acquire(raw_bytes))
        .transpose()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or("Could not allocate image")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale as f32, scale as f32),
        &mut pixmap.as_mut(),
    );
    // Consume and demultiply the pixmap in place; no second full RGBA buffer.
    let pixels = export::straight_alpha(pixmap);
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: (dpi / 0.0254).round() as u32,
            yppu: (dpi / 0.0254).round() as u32,
            unit: png::Unit::Meter,
        }));
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&pixels)
            .map_err(|error| error.to_string())?;
    }
    Ok(bytes)
}
