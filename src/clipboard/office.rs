//! Recover pictures in a GVML clipboard selection without opening Office or
//! following links. Only the locked canvas and its referenced media count.
//! LibreOffice's Drawing Format is read the same way from its inline images.
use super::{Candidate, LIMIT, PasteOutcome, RESTORED_DRAWING_NOTICE};
#[cfg(any(target_os = "linux", test))]
mod impress;
use crate::{
    document::{Document, Point},
    editing, payload, scene,
};
#[cfg(any(target_os = "linux", test))]
pub(super) use impress::paste_impress;
use roxmltree::{Node, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use zip::ZipArchive;

const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const LC: &str = "http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas";
const SVG: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
const INVALID: &str = "Invalid Office clipboard drawing";
const TOO_LARGE: &str = "Office clipboard selection exceeds 64 MB";
type Parts = HashMap<String, Vec<u8>>;
struct Picture {
    document: Document,
    editable: bool,
    /// Left, top, width and height in the canvas's child coordinates (EMUs).
    frame: Option<[f64; 4]>,
}

fn unpack(bytes: &[u8]) -> Result<Parts, String> {
    if bytes.len() > LIMIT || !bytes.starts_with(b"PK\x03\x04") {
        return Err(INVALID.into());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
    if archive.offset() != 0 || archive.len() > 16_384 {
        return Err(INVALID.into());
    }
    archive.validate_header_consistency().map_err(|_| INVALID)?;
    let mut parts = Parts::new();
    let mut remaining = LIMIT as u64;
    for i in 0..archive.len() {
        let file = archive.by_index(i).map_err(|_| INVALID)?;
        let name = file.name().map_err(|_| INVALID)?;
        let key = name.to_ascii_lowercase();
        if file.encrypted()
            || file.is_symlink()
            || file.name_raw() != name.as_bytes()
            || name.len() > 1024
            || name.contains(['\\', ':', '\0'])
            || name
                .strip_suffix('/')
                .unwrap_or(&name)
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || key.ends_with("/vbaproject.bin")
            || key.starts_with("_xmlsignatures/")
            || parts.contains_key(&key)
        {
            return Err(INVALID.into());
        }
        let size = file.size();
        remaining = remaining.checked_sub(size).ok_or(TOO_LARGE)?;
        if file.is_dir() && size != 0 {
            return Err(INVALID.into());
        }
        let mut data = Vec::new();
        file.take(size + 1)
            .read_to_end(&mut data)
            .map_err(|_| INVALID)?;
        if data.len() as u64 != size {
            return Err(INVALID.into());
        }
        parts.insert(key, data);
    }
    Ok(parts)
}

fn xml<'a>(parts: &'a Parts, name: &str) -> Result<roxmltree::Document<'a>, String> {
    parse(parts.get(name).ok_or(INVALID)?)
}

fn parse(bytes: &[u8]) -> Result<roxmltree::Document<'_>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    // roxmltree takes UTF-8 and ignores the XML encoding declaration.
    if let Some(prolog) = text.trim_start_matches('\u{feff}').strip_prefix("<?xml")
        && let Some((declaration, _)) = prolog.split_once("?>")
        && let Some((_, encoding)) = declaration.split_once("encoding")
        && !encoding
            .split(['\'', '"'])
            .nth(1)
            .is_some_and(|e| e.eq_ignore_ascii_case("UTF-8"))
    {
        return Err(INVALID.into());
    }
    roxmltree::Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
        },
    )
    .map_err(|_| INVALID.into())
}

/// GVML uses two relationship scopes. Resolve only direct children of
/// clipboard/drawings and clipboard/media, never a filesystem path or URI.
fn relationships(parts: &Parts, drawing: Option<&str>) -> Result<HashMap<String, String>, String> {
    let (owner, kind, relative, directory) = match drawing {
        None => (
            "_rels/.rels".to_owned(),
            "drawing",
            "clipboard/drawings/",
            "clipboard/drawings/",
        ),
        Some(name) => (
            format!("clipboard/drawings/_rels/{name}.rels"),
            "image",
            "../media/",
            "clipboard/media/",
        ),
    };
    let doc = xml(parts, &owner)?;
    let root = doc.root_element();
    if !root.has_tag_name((PKG, "Relationships")) {
        return Err(INVALID.into());
    }
    let mut ids = HashSet::new();
    let mut links = HashMap::new();
    for node in root.children().filter(Node::is_element) {
        let id = node
            .attribute("Id")
            .filter(|id| !id.is_empty())
            .ok_or(INVALID)?;
        if !node.has_tag_name((PKG, "Relationship"))
            || !ids.insert(id)
            || !matches!(node.attribute("TargetMode"), None | Some("Internal"))
        {
            return Err(INVALID.into());
        }
        if node
            .attribute("Type")
            .ok_or(INVALID)?
            .strip_prefix(R)
            .and_then(|v| v.strip_prefix('/'))
            != Some(kind)
        {
            continue;
        }
        let target = node
            .attribute("Target")
            .ok_or(INVALID)?
            .to_ascii_lowercase();
        let name = target
            .strip_prefix(relative)
            .or_else(|| target.strip_prefix('/')?.strip_prefix(directory))
            .filter(|name| {
                !matches!(*name, "" | "." | "..") && !name.contains(['/', '\\', ':', '?', '#', '%'])
            })
            .ok_or(INVALID)?;
        links.insert(id.to_owned(), name.to_owned());
    }
    Ok(links)
}

fn child<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    only(node, A, tag)
}

fn only<'a, 'input>(node: Node<'a, 'input>, ns: &str, tag: &str) -> Option<Node<'a, 'input>> {
    let mut matches = node.children().filter(|n| n.has_tag_name((ns, tag)));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn frame(pic: Node<'_, '_>) -> Option<[f64; 4]> {
    let transform = child(child(pic, "spPr")?, "xfrm")?;
    let offset = child(transform, "off")?;
    let size = child(transform, "ext")?;
    let x = offset.attribute("x")?.parse::<i32>().ok()?;
    let y = offset.attribute("y")?.parse::<i32>().ok()?;
    let width = size.attribute("cx")?.parse::<u32>().ok()?;
    let height = size.attribute("cy")?.parse::<u32>().ok()?;
    (width > 0 && height > 0).then_some([x.into(), y.into(), width.into(), height.into()])
}

/// Use the composite preview if the selection includes non-picture shapes
/// or unsupported media. Repeated uses of one picture are distinct.
fn read(bytes: &[u8], drawing: &mut bool) -> Result<Vec<Picture>, String> {
    let parts = unpack(bytes)?;
    let roots = relationships(&parts, None)?;
    if roots.len() != 1 {
        return Ok(Vec::new());
    }
    let name = roots.values().next().ok_or(INVALID)?;
    let doc = xml(&parts, &format!("clipboard/drawings/{name}"))?;
    let root = doc.root_element();
    let Some(graphic) = child(root, "graphicData") else {
        return Ok(Vec::new());
    };
    if !root.has_tag_name((A, "graphic")) || graphic.attribute("uri") != Some(LC) {
        return Ok(Vec::new());
    }
    let mut content = graphic.children().filter(Node::is_element);
    let canvas = content.next().ok_or(INVALID)?;
    if !canvas.has_tag_name((LC, "lockedCanvas")) || content.next().is_some() {
        return Ok(Vec::new());
    }
    let shapes = canvas.children().filter(Node::is_element).filter(|node| {
        !node.has_tag_name((A, "nvGrpSpPr"))
            && !node.has_tag_name((A, "grpSpPr"))
            && !node.has_tag_name((A, "extLst"))
    });
    if shapes.clone().next().is_none() || shapes.clone().any(|node| !node.has_tag_name((A, "pic")))
    {
        return Ok(Vec::new());
    }
    let images = relationships(&parts, Some(name))?;
    let mut pictures = Vec::new();
    let mut remaining = LIMIT;
    for pic in shapes {
        if pic.descendants().any(|node| {
            (node.has_tag_name((A, "cNvPr"))
                && matches!(node.attribute("hidden"), Some("1" | "true")))
                || (node.has_tag_name((A, "srcRect"))
                    && node.attributes().any(|a| a.value() != "0"))
                || (node.has_tag_name((A, "xfrm"))
                    && (node.attribute("rot").is_some_and(|angle| angle != "0")
                        || ["flipH", "flipV"]
                            .iter()
                            .any(|&key| matches!(node.attribute(key), Some("1" | "true")))))
        }) {
            return Ok(Vec::new());
        }
        let fill = child(pic, "blipFill").ok_or(INVALID)?;
        let blip = child(fill, "blip").ok_or(INVALID)?;
        if pic.descendants().any(|n| n.has_attribute((R, "link"))) {
            return Err("Linked Office pictures cannot be restored".into());
        }
        // Office saves an SVG as an extension of the raster preview.
        let mut originals = blip.descendants().filter(|n| {
            n.has_tag_name((SVG, "svgBlip"))
                && n.parent_element()
                    .is_some_and(|p| p.has_tag_name((A, "ext")))
        });
        let source = originals.next().unwrap_or(blip);
        if originals.next().is_some() {
            return Err(INVALID.into());
        }
        let mut media = |node: Node<'_, '_>| {
            let id = node.attribute((R, "embed")).ok_or(INVALID)?;
            let path = images.get(id).ok_or(INVALID)?;
            let bytes = parts
                .get(&format!("clipboard/media/{path}"))
                .ok_or(INVALID)?;
            remaining = remaining.checked_sub(bytes.len()).ok_or(TOO_LARGE)?;
            Ok::<_, &str>(bytes.as_slice())
        };
        let original = media(source)?;
        let frame = frame(pic);
        let (document, editable) = if let Some(document) = payload::read(original) {
            *drawing = true;
            (document?, true)
        } else {
            // A plain SVG has no editable payload. Its Office preview lets
            // us keep this picture alongside other, editable placements.
            let preview = if source == blip {
                original
            } else {
                media(blip)?
            };
            let Some(photo) = photo(preview, frame)? else {
                return Ok(Vec::new());
            };
            (photo, false)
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

/// Include the inflated native drawing for each placement, even when many
/// shapes all point to the same small compressed image.
fn place(
    pictures: &mut Vec<Picture>,
    remaining: &mut usize,
    picture: Picture,
) -> Result<(), String> {
    let size = serde_json::to_vec(&picture.document)
        .map_err(|_| INVALID)?
        .len();
    *remaining = remaining.checked_sub(size).ok_or(TOO_LARGE)?;
    pictures.push(picture);
    Ok(())
}

/// A picture-only placement at its frame's size, or `None` for bytes that are
/// not a picture ReShiki can show.
fn photo(preview: &[u8], frame: Option<[f64; 4]>) -> Result<Option<Document>, String> {
    let Ok(mut photo) = crate::pictures::clipboard_document(preview) else {
        return Ok(None);
    };
    if let Some([_, _, width, height]) = frame {
        let style = &photo.drawing_style;
        crate::pictures::resize(
            photo.graphics.first_mut().ok_or(INVALID)?,
            style.world((width / 12_700.) as f32),
            style.world((height / 12_700.) as f32),
        )?;
    }
    Ok(Some(photo))
}

pub(super) fn paste(bytes: &[u8]) -> Candidate<PasteOutcome> {
    // Malformed Office clipboard data alone doesn't imply a lost drawing.
    // Only an actual ReShiki payload makes a later fallback worth reporting.
    let mut drawing = false;
    let result = read(bytes, &mut drawing).and_then(assemble);
    Candidate { drawing, result }
}

/// Keep the molecules' bond lengths. Office gives the centre-to-centre
/// distances in EMUs (12,700 per point), independent of display resolution.
fn assemble(pictures: Vec<Picture>) -> Result<Option<PasteOutcome>, String> {
    let editable = pictures.iter().filter(|part| part.editable).count();
    if editable == 0 {
        return Ok(None);
    }
    let photos = pictures.len() - editable;
    let positioned = pictures.iter().all(|picture| picture.frame.is_some());
    let mut pictures = pictures.into_iter();
    let first = pictures.next().ok_or(INVALID)?;
    let mut doc = first.document;
    if editable + photos > 1 {
        let bounds = |doc: &Document| scene::selection_bounds(doc, &doc.all_ids()).ok_or(INVALID);
        let (lo, hi) = bounds(&doc)?;
        let mid = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        let mut right = hi.x;
        for part in pictures {
            let drawing = crate::canvas_theme::for_native_paste(part.document, doc.canvas_theme);
            let (lo, hi) = bounds(&drawing)?;
            let offset = if let (true, Some([x, y, w, h]), Some([px, py, pw, ph])) =
                (positioned, first.frame, part.frame)
            {
                let world = |emu: f64| doc.drawing_style.world((emu / 12_700.) as f32);
                Point::new(
                    mid.x + world(px - x + (pw - w) / 2.) - (lo.x + hi.x) / 2.,
                    mid.y + world(py - y + (ph - h) / 2.) - (lo.y + hi.y) / 2.,
                )
            } else {
                Point::new(
                    right + doc.drawing_style.bond_length_world - lo.x,
                    mid.y - (lo.y + hi.y) / 2.,
                )
            };
            right = hi.x + offset.x;
            if editing::append_preserving_layout(&mut doc, &drawing, offset).is_empty() {
                return Err("The Office selection does not fit in one drawing".into());
            }
        }
        doc.validate()?;
    }
    let mut outcome = PasteOutcome::native(doc);
    outcome.warnings.push(match (editable, photos) {
        (1, 0) => RESTORED_DRAWING_NOTICE.into(),
        (n, 0) => format!("Restored {n} editable drawings from Office"),
        (n, m) => format!("Restored {n} editable and {m} picture-only items from Office"),
    });
    Ok(Some(outcome))
}

#[cfg(test)]
mod impress_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn read(bytes: &[u8]) -> Result<Vec<Picture>, String> {
        super::read(bytes, &mut false)
    }

    #[test]
    fn mac_office_keeps_the_drawing_and_all_three_powerpoint_placements() {
        let source = payload::read(include_bytes!(
            "../../tests/fixtures/office-clipboard/porphine.pdf"
        ))
        .unwrap()
        .unwrap();
        assert_eq!((source.atoms.len(), source.bonds.len()), (24, 28));
        for bytes in [
            include_bytes!("../../tests/fixtures/office-clipboard/word.gvml").as_slice(),
            include_bytes!("../../tests/fixtures/office-clipboard/powerpoint.gvml").as_slice(),
        ] {
            assert_eq!(paste(bytes).result.unwrap().unwrap().document, source);
        }

        let outcome = paste(include_bytes!(
            "../../tests/fixtures/office-clipboard/powerpoint-three.gvml"
        ))
        .result
        .unwrap()
        .unwrap();
        let doc = outcome.document;
        doc.validate().unwrap();
        assert!(outcome.warnings.iter().any(|w| w.contains("3 editable")));
        assert_eq!((doc.atoms.len(), doc.bonds.len()), (72, 84));
        assert!(doc.graphics.is_empty());
        // One image part, three placements. The offsets are in EMUs.
        for (i, (x, y)) in [(0., 0.), (2685545., 152400.), (5371090., -943235.)]
            .into_iter()
            .enumerate()
        {
            let dx = doc.drawing_style.world(x / 12700.);
            let dy = doc.drawing_style.world(y / 12700.);
            let atoms = &doc.atoms[i * 24..(i + 1) * 24];
            for (a, original) in atoms.iter().zip(&source.atoms) {
                let p = original.position.offset(dx, dy);
                assert!((a.position.x - p.x).abs() < 0.001 && (a.position.y - p.y).abs() < 0.001);
                assert_eq!((&a.element, a.charge), (&original.element, original.charge));
            }
            let remap = |id| atoms[source.atoms.iter().position(|a| a.id == id).unwrap()].id;
            for (bond, original) in doc.bonds[i * 28..(i + 1) * 28].iter().zip(&source.bonds) {
                assert_eq!(
                    (bond.a, bond.b, bond.order),
                    (remap(original.a), remap(original.b), original.order)
                );
            }
        }
    }

    fn fixture(pictures: &str, edit: impl FnOnce(&mut Parts)) -> Vec<u8> {
        let mut parts = Parts::new();
        let mut images = String::new();
        for atom in ["O", "N"] {
            let mut doc = Document::default();
            doc.add_atom(atom, Point::default());
            let svg = payload::embed(
                "svg",
                b"<svg></svg>".to_vec(),
                &payload::encode(&doc).unwrap(),
            )
            .unwrap();
            parts.insert(format!("clipboard/media/{atom}.svg"), svg);
            images.push_str(&format!(
                r#"<Relationship Id="{atom}" Type="{R}/image" Target="../media/{atom}.svg"/>"#
            ));
        }
        parts.insert("_rels/.rels".into(), format!(r#"<Relationships xmlns="{PKG}"><Relationship Id="drawing" Type="{R}/drawing" Target="clipboard/drawings/drawing1.xml"/></Relationships>"#).into_bytes());
        parts.insert(
            "clipboard/drawings/_rels/drawing1.xml.rels".into(),
            format!(r#"<Relationships xmlns="{PKG}">{images}</Relationships>"#).into_bytes(),
        );
        parts.insert("clipboard/drawings/drawing1.xml".into(), format!(r#"<a:graphic xmlns:a="{A}" xmlns:r="{R}" xmlns:svg="{SVG}"><a:graphicData uri="{LC}"><lc:lockedCanvas xmlns:lc="{LC}">{pictures}</lc:lockedCanvas></a:graphicData></a:graphic>"#).into_bytes());
        edit(&mut parts);
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in parts {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn pic(id: &str, x: i32) -> String {
        format!(
            r#"<a:pic><a:blipFill><a:blip r:embed="{id}"/></a:blipFill><a:spPr><a:xfrm><a:off x="{x}" y="-10"/><a:ext cx="12700" cy="25400"/></a:xfrm></a:spPr></a:pic>"#
        )
    }

    #[test]
    fn selection_uses_placement_order_coordinates_and_repeated_references() {
        let pictures = pic("N", 40) + &pic("O", 0) + &pic("N", 20);
        let result = read(&fixture(&pictures, |_| {})).unwrap();
        assert_eq!(result.len(), 3);
        for (picture, (atom, x)) in result.iter().zip([("N", 40.), ("O", 0.), ("N", 20.)]) {
            assert_eq!(picture.document.atoms[0].element, atom);
            assert_eq!(picture.frame, Some([x, -10., 12700., 25400.]));
        }
    }

    #[test]
    fn paste_preserves_centres_and_repeated_placements() {
        let step = 72 * 12_700;
        let bytes = fixture(
            &(pic("N", step) + &pic("O", 0) + &pic("N", step * 2)),
            |_| {},
        );
        let outcome = paste(&bytes).result.unwrap().unwrap();
        let doc = outcome.document;
        doc.validate().unwrap();
        assert_eq!(doc.atoms.len(), 3);
        assert!(outcome.warnings[0].contains("3 editable"));
        let mut centres = doc
            .atoms
            .iter()
            .map(|atom| atom.position.x)
            .collect::<Vec<_>>();
        centres.sort_by(f32::total_cmp);
        for pair in centres.windows(2) {
            assert!((pair[1] - pair[0] - doc.drawing_style.world(72.)).abs() < 0.01);
        }
    }

    #[test]
    fn a_second_drawing_retains_its_own_typography() {
        let bytes = fixture(&(pic("O", 0) + &pic("N", 914_400)), |parts| {
            let mut doc = Document::default();
            doc.drawing_style.font_size_pt = 15.;
            doc.add_atom("N", Point::default());
            let styled = payload::embed(
                "svg",
                b"<svg></svg>".to_vec(),
                &payload::encode(&doc).unwrap(),
            )
            .unwrap();
            parts.insert("clipboard/media/N.svg".into(), styled);
        });
        let doc = paste(&bytes).result.unwrap().unwrap().document;
        let doc = crate::canvas_theme::for_native_paste(doc, Default::default());
        let n = doc.atoms.iter().find(|atom| atom.element == "N").unwrap();
        assert_eq!(n.text_style.as_ref().unwrap().size_pt, 15.);
    }

    #[test]
    fn paste_keeps_an_ordinary_photo_alongside_an_editable_drawing() {
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 2)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let package = fixture(&(pic("O", 0) + &pic("N", 914_400)), |parts| {
            parts.insert("clipboard/media/N.svg".into(), bytes.into_inner());
        });
        let outcome = paste(&package).result.unwrap().unwrap();
        assert_eq!(outcome.document.atoms.len(), 1);
        assert_eq!(outcome.document.atoms[0].element, "O");
        assert_eq!(outcome.document.graphics.len(), 1);
        assert!(outcome.document.graphics[0].picture.is_some());
        assert!(outcome.warnings[0].contains("1 picture"));
        outcome.document.validate().unwrap();
    }

    #[test]
    fn ordinary_svg_uses_its_preview_next_to_an_editable_picture() {
        let pictures = pic("O", 0)
            + r#"<a:pic><a:blipFill><a:blip r:embed="Preview"><a:extLst><a:ext><svg:svgBlip r:embed="N"/></a:ext></a:extLst></a:blip></a:blipFill></a:pic>"#;
        let package = fixture(&pictures, |parts| {
            parts.insert("clipboard/media/N.svg".into(), b"<svg/>".to_vec());
            let rels = parts
                .get_mut("clipboard/drawings/_rels/drawing1.xml.rels")
                .unwrap();
            *rels = std::str::from_utf8(rels).unwrap().replace(
                "</Relationships>",
                &format!(r#"<Relationship Id="Preview" Type="{R}/image" Target="../media/ordinary.png"/></Relationships>"#),
            ).into_bytes();
            let png =
                super::super::tests::paste_test_picture("public.png", image::ImageFormat::Png);
            parts.insert("clipboard/media/ordinary.png".into(), png.bytes().unwrap());
        });
        let outcome = paste(&package).result.unwrap().unwrap();
        assert_eq!(outcome.document.atoms.len(), 1);
        assert_eq!(outcome.document.atoms[0].element, "O");
        assert_eq!(outcome.document.graphics.len(), 1);
        assert!(outcome.document.graphics[0].picture.is_some());
        assert!(outcome.warnings[0].contains("1 picture"));
    }

    #[tokio::test]
    async fn a_corrupt_embedded_drawing_warns_on_picture_fallback() {
        use super::super::{
            PICTURE_FALLBACK_NOTICE, Packet, Representation, paste_packet_with_warnings,
            tests::paste_test_picture,
        };
        let broken = fixture(&pic("N", 0), |parts| {
            parts.insert(
                "clipboard/media/N.svg".into(),
                payload::embed("svg", b"<svg/>".to_vec(), b"broken").unwrap(),
            );
        });
        assert!(paste(&broken).drawing);
        assert!(!paste(b"not a package").drawing);
        let fallback = paste_packet_with_warnings(
            Default::default(),
            Packet {
                generation: None,
                representations: vec![
                    Representation::new("com.microsoft.Art--GVML-ClipFormat", &broken),
                    paste_test_picture("public.png", image::ImageFormat::Png),
                ],
            },
            false,
        )
        .await
        .unwrap();
        assert!(
            fallback
                .warnings
                .iter()
                .any(|w| w == PICTURE_FALLBACK_NOTICE)
        );
        assert!(fallback.document.graphics[0].picture.is_some());
    }

    #[test]
    fn excessive_combined_pixels_leave_the_composite_preview_available() {
        let mut pictures = read(&fixture(&pic("O", 0), |_| {})).unwrap();
        let photo = super::super::tests::one_megapixel_photo();
        pictures.extend((0..65).map(|_| Picture {
            document: photo.clone(),
            editable: false,
            frame: None,
        }));
        assert!(assemble(pictures).is_err());
    }

    #[test]
    fn original_svg_wins_over_a_different_preview() {
        let pictures = r#"<a:pic><a:blipFill><a:blip r:embed="O"><a:extLst><a:ext><svg:svgBlip r:embed="N"/></a:ext></a:extLst></a:blip></a:blipFill></a:pic>"#;
        let result = read(&fixture(pictures, |_| {})).unwrap();
        assert_eq!(result[0].document.atoms[0].element, "N");
        assert_eq!(result[0].frame, None);
    }

    #[test]
    fn ordinary_and_mixed_selections_fall_back_whole() {
        for pictures in [
            pic("N", 0),
            pic("O", 0) + &pic("N", 1),
            pic("O", 0) + "<a:sp/>",
        ] {
            let bytes = fixture(&pictures, |parts| {
                parts.insert("clipboard/media/N.svg".into(), b"<svg/>".to_vec());
            });
            assert!(read(&bytes).unwrap().is_empty());
        }
    }

    #[test]
    fn rotated_or_flipped_pictures_use_the_whole_selection_preview() {
        let selection = |attrs: &str| {
            let second = pic("N", 1).replace("<a:xfrm>", &format!("<a:xfrm {attrs}>"));
            fixture(&(pic("O", 0) + &second), |_| {})
        };
        for attrs in [r#"rot="5400000""#, r#"flipH="1""#, r#"flipV="true""#] {
            assert!(paste(&selection(attrs)).result.unwrap().is_none());
        }
        let unchanged = selection(r#"rot="0" flipH="false" flipV="0""#);
        assert_eq!(read(&unchanged).unwrap().len(), 2);
    }

    #[test]
    fn invalid_zip_xml_relationships_or_payload_cannot_restore() {
        let shape = pic("N", 0);
        assert!(read(b"not a package").is_err());
        assert!(read(&fixture("<a:pic>", |_| {})).is_err());
        assert!(read(&fixture(&shape.replace("r:embed", "r:link"), |_| {})).is_err());
        for target in [
            "https://example.org/a",
            "../../media/N.svg",
            "../media/%2e%2e",
            "../media/N.svg\" TargetMode=\"External",
        ] {
            let bytes = fixture(&shape, |parts| {
                let links = parts
                    .get_mut("clipboard/drawings/_rels/drawing1.xml.rels")
                    .unwrap();
                *links = std::str::from_utf8(links)
                    .unwrap()
                    .replace("../media/N.svg", target)
                    .into_bytes();
            });
            assert!(read(&bytes).is_err(), "{target}");
        }
        let broken = fixture(&shape, |parts| {
            parts.insert(
                "clipboard/media/N.svg".into(),
                payload::embed("svg", b"<svg/>".to_vec(), b"broken").unwrap(),
            );
        });
        assert!(read(&broken).is_err());
        let traversal = fixture(&shape, |parts| {
            parts.insert("../file".into(), Vec::new());
        });
        assert!(read(&traversal).is_err());
    }
}
