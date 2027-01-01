//! LibreOffice's Drawing Format: an ODF document holding the copied page.
//! Only inline images in its frames count, never linked content.
use super::{
    Candidate, INVALID, LIMIT, PasteOutcome, Picture, TOO_LARGE, assemble, only, parse, payload,
    photo, place,
};
use roxmltree::Node;
use std::collections::HashSet;

const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const ODF_SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
const PRESENTATION: &str = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0";
const ANIMATION: &str = "urn:oasis:names:tc:opendocument:xmlns:animation:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";

/// Graphic styles that crop or mirror their image. LibreOffice still hands
/// back the whole original, so only the rendered preview shows the frame.
fn altered_styles<'a>(doc: &'a roxmltree::Document<'_>) -> HashSet<&'a str> {
    // `rect(top, right, bottom, left)`; `auto` and zero lengths keep it all.
    let crops = |clip: &str| {
        let sides = clip.trim().strip_prefix("rect(");
        sides
            .and_then(|rest| rest.strip_suffix(')'))
            .is_none_or(|sides| {
                sides
                    .split([',', ' '])
                    .filter(|side| !side.is_empty() && *side != "auto")
                    .map(|side| side.trim_end_matches(|c: char| c.is_ascii_alphabetic()))
                    .any(|number| !matches!(number.parse::<f64>(), Ok(n) if n == 0.))
            })
    };
    doc.descendants()
        .filter(|n| n.has_tag_name((STYLE, "graphic-properties")))
        .filter(|n| {
            n.attribute((FO, "clip")).is_some_and(crops)
                || n.attribute((STYLE, "mirror")).is_some_and(|m| m != "none")
        })
        .filter_map(|n| n.parent_element()?.attribute((STYLE, "name")))
        .collect()
}

/// An ODF frame's position and size in EMUs (360,000 per cm).
fn odf_frame(node: Node<'_, '_>) -> Option<[f64; 4]> {
    let length = |name| {
        let value = node.attribute((ODF_SVG, name))?;
        let (number, unit) = value.split_at(value.find(|c: char| c.is_ascii_alphabetic())?);
        let scale = match unit {
            "cm" => 360_000.,
            "mm" => 36_000.,
            "in" => 914_400.,
            "pt" => 12_700.,
            _ => return None,
        };
        let number = number.parse::<f64>().ok().filter(|n| n.is_finite())?;
        Some(number * scale)
    };
    let [x, y, width, height] = ["x", "y", "width", "height"].map(length);
    let (width, height) = (width?, height?);
    (width > 0. && height > 0.).then_some([x?, y?, width, height])
}

/// LibreOffice's Drawing Format holds the copied shapes on one presentation
/// page. Each frame keeps its original image, then a bitmap preview, inline.
/// Anything other than such frames, or a rotated, cropped or mirrored one,
/// keeps the composite.
fn read_impress(bytes: &[u8], drawing: &mut bool) -> Result<Vec<Picture>, String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    if bytes.len() > LIMIT {
        return Err(TOO_LARGE.into());
    }
    let doc = parse(bytes)?;
    let root = doc.root_element();
    if !root.has_tag_name((OFFICE, "document")) {
        return Err(INVALID.into());
    }
    let Some(page) = only(root, OFFICE, "body")
        .and_then(|body| only(body, OFFICE, "presentation"))
        .and_then(|presentation| only(presentation, DRAW, "page"))
    else {
        return Ok(Vec::new());
    };
    // Forms, notes and animations are not drawn on the page.
    let shapes = page.children().filter(Node::is_element).filter(|n| {
        !matches!(
            n.tag_name().namespace(),
            Some(OFFICE | PRESENTATION | ANIMATION)
        )
    });
    let altered = altered_styles(&doc);
    if shapes.clone().next().is_none()
        || shapes.clone().any(|n| {
            !n.has_tag_name((DRAW, "frame"))
                || n.has_attribute((DRAW, "transform"))
                || n.attribute((DRAW, "style-name"))
                    .is_some_and(|name| altered.contains(name))
        })
    {
        return Ok(Vec::new());
    }
    let mut pictures = Vec::new();
    let mut remaining = LIMIT;
    for shape in shapes {
        // A frame's title and description are not drawn either.
        let content = shape
            .children()
            .filter(Node::is_element)
            .filter(|n| n.tag_name().namespace() != Some(ODF_SVG));
        if content.clone().next().is_none()
            || content.clone().any(|n| !n.has_tag_name((DRAW, "image")))
        {
            return Ok(Vec::new());
        }
        let mut images = Vec::new();
        for image in content {
            if image.has_attribute((XLINK, "href")) {
                return Err("Linked LibreOffice pictures cannot be restored".into());
            }
            let text = only(image, OFFICE, "binary-data")
                .and_then(|data| data.text())
                .ok_or(INVALID)?;
            let encoded: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
            let data = STANDARD.decode(encoded).map_err(|_| INVALID)?;
            remaining = remaining.checked_sub(data.len()).ok_or(TOO_LARGE)?;
            images.push(data);
        }
        let frame = odf_frame(shape);
        let (document, editable) = match images.iter().find_map(|image| payload::read(image)) {
            Some(document) => {
                *drawing = true;
                (document?, true)
            }
            // The first alternative ReShiki can show, never several of them.
            None => {
                let mut shown = None;
                for image in &images {
                    shown = photo(image, frame)?;
                    if shown.is_some() {
                        break;
                    }
                }
                let Some(photo) = shown else {
                    return Ok(Vec::new());
                };
                (photo, false)
            }
        };
        place(
            &mut pictures,
            &mut remaining,
            Picture {
                document,
                editable,
                frame,
            },
        )?;
    }
    Ok(pictures)
}

pub(in crate::clipboard) fn paste_impress(bytes: &[u8]) -> Candidate<PasteOutcome> {
    let mut drawing = false;
    let result = read_impress(bytes, &mut drawing).and_then(assemble);
    Candidate { drawing, result }
}
