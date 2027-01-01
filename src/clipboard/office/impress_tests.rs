use super::{RESTORED_DRAWING_NOTICE, paste_impress, payload};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::io::Cursor;

const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const SVG_NS: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const PRESENTATION: &str = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0";
const PORPHINE_PDF: &[u8] = include_bytes!("../../../tests/fixtures/office-clipboard/porphine.pdf");

fn odf_with_styles(styles: &str, page_body: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document xmlns:office="{OFFICE}" xmlns:draw="{DRAW}" xmlns:svg="{SVG_NS}" xmlns:style="{STYLE}" xmlns:fo="{FO}" xmlns:text="{TEXT}" xmlns:xlink="{XLINK}" xmlns:presentation="{PRESENTATION}" office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">{styles}<office:body><office:presentation><draw:page draw:name="page0">{page_body}</draw:page><presentation:settings presentation:mouse-visible="false"/></office:presentation></office:body></office:document>"#
    )
    .into_bytes()
}

fn odf(page_body: &str) -> Vec<u8> {
    odf_with_styles("", page_body)
}

fn png_b64() -> String {
    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    STANDARD.encode(bytes.into_inner())
}

fn frame_with_preview(x_cm: &str, y_cm: &str, pdf_b64: &str, preview_b64: &str) -> String {
    format!(
        r#"<draw:frame draw:layer="layout" svg:width="3.326cm" svg:height="3.326cm" svg:x="{x_cm}" svg:y="{y_cm}"><draw:image draw:mime-type="application/pdf"><office:binary-data>{pdf_b64}</office:binary-data><text:p/></draw:image><draw:image draw:mime-type="image/png"><office:binary-data>{preview_b64}</office:binary-data></draw:image></draw:frame>"#
    )
}

fn ordinary_frame(x_cm: &str, y_cm: &str, preview_b64: &str) -> String {
    format!(
        r#"<draw:frame draw:layer="layout" svg:width="2cm" svg:height="2cm" svg:x="{x_cm}" svg:y="{y_cm}"><draw:image draw:mime-type="image/png"><office:binary-data>{preview_b64}</office:binary-data></draw:image></draw:frame>"#
    )
}

fn linked_frame(x_cm: &str, href: &str) -> String {
    format!(
        r#"<draw:frame draw:layer="layout" svg:width="2cm" svg:height="2cm" svg:x="{x_cm}" svg:y="0cm"><draw:image xlink:href="{href}" xlink:type="simple"/></draw:frame>"#
    )
}

#[test]
fn impress_restores_single_drawing_and_ignores_sibling_preview() {
    let source = payload::read(PORPHINE_PDF).unwrap().unwrap();
    let pdf_b64 = STANDARD.encode(PORPHINE_PDF);
    let preview_b64 = png_b64();
    let bytes = odf(&frame_with_preview("0cm", "0cm", &pdf_b64, &preview_b64));

    let candidate = paste_impress(&bytes);
    assert!(candidate.drawing);
    let outcome = candidate.result.unwrap().unwrap();
    assert_eq!(outcome.document, source);
    assert!(
        outcome.document.graphics.is_empty(),
        "sibling raster preview in the same draw:frame must not count as another object"
    );
    assert_eq!(outcome.warnings, [RESTORED_DRAWING_NOTICE]);
}

#[test]
fn impress_restores_multiple_drawings_and_mixed_editable_with_photo() {
    let pdf_b64 = STANDARD.encode(PORPHINE_PDF);
    let preview_b64 = png_b64();

    let two = odf(&(frame_with_preview("0cm", "0cm", &pdf_b64, &preview_b64)
        + &frame_with_preview("5cm", "1cm", &pdf_b64, &preview_b64)));
    let candidate = paste_impress(&two);
    assert!(candidate.drawing);
    let outcome = candidate.result.unwrap().unwrap();
    outcome.document.validate().unwrap();
    assert_eq!(
        (outcome.document.atoms.len(), outcome.document.bonds.len()),
        (48, 56)
    );
    assert!(outcome.document.graphics.is_empty());
    assert!(outcome.warnings.iter().any(|w| w.contains("2 editable")));
    let mean_x = |slice: &[crate::document::Atom]| {
        slice.iter().map(|a| a.position.x).sum::<f32>() / slice.len() as f32
    };
    assert!(mean_x(&outcome.document.atoms[24..]) > mean_x(&outcome.document.atoms[..24]));

    let with_photo = odf(&(frame_with_preview("0cm", "0cm", &pdf_b64, &preview_b64)
        + &ordinary_frame("5cm", "0cm", &preview_b64)));
    let candidate = paste_impress(&with_photo);
    assert!(candidate.drawing);
    let outcome = candidate.result.unwrap().unwrap();
    outcome.document.validate().unwrap();
    assert_eq!(
        (outcome.document.atoms.len(), outcome.document.bonds.len()),
        (24, 28)
    );
    assert_eq!(outcome.document.graphics.len(), 1);
    assert!(outcome.document.graphics[0].picture.is_some());
    assert!(
        outcome
            .warnings
            .iter()
            .any(|w| w.contains("1 editable") && w.contains("1 picture"))
    );
}

#[test]
fn impress_mixed_shapes_ordinary_pictures_and_links_fall_through() {
    let pdf_b64 = STANDARD.encode(PORPHINE_PDF);
    let preview_b64 = png_b64();
    let editable = frame_with_preview("0cm", "0cm", &pdf_b64, &preview_b64);
    let ordinary = odf(&ordinary_frame("0cm", "0cm", &preview_b64));
    let mixed_shape = odf(&(editable.clone()
        + r#"<draw:custom-shape svg:x="5cm" svg:y="0cm" svg:width="2cm" svg:height="2cm"/>"#));
    let linked_only = odf(&linked_frame("0cm", "https://example.org/a.pdf"));
    let mixed_linked = odf(&(editable + &linked_frame("5cm", "https://example.org/a.png")));

    for bytes in [ordinary, mixed_shape] {
        let candidate = paste_impress(&bytes);
        assert!(!candidate.drawing);
        assert!(candidate.result.unwrap().is_none());
    }
    for bytes in [linked_only, mixed_linked, b"not odf".to_vec()] {
        assert!(paste_impress(&bytes).result.is_err());
    }
}

#[test]
fn impress_cropped_or_mirrored_frame_falls_through_while_identity_restores() {
    let source = payload::read(PORPHINE_PDF).unwrap().unwrap();
    let frame = frame_with_preview("0cm", "0cm", &STANDARD.encode(PORPHINE_PDF), &png_b64())
        .replacen("<draw:frame ", r#"<draw:frame draw:style-name="gr1" "#, 1);
    let styled = |props: &str| {
        let styles = format!(
            r#"<office:automatic-styles><style:style style:name="gr1" style:family="graphic"><style:graphic-properties {props}/></style:style></office:automatic-styles>"#
        );
        odf_with_styles(&styles, &frame)
    };

    for props in [
        r#"fo:clip="rect(0cm, 0cm, 0cm, 0.8cm)" style:mirror="none""#,
        r#"fo:clip="rect(0cm, 0cm, 0cm, 0cm)" style:mirror="horizontal""#,
    ] {
        let candidate = paste_impress(&styled(props));
        assert!(!candidate.drawing, "{props}");
        assert!(candidate.result.unwrap().is_none(), "{props}");
    }

    let identity = paste_impress(&styled(
        r#"fo:clip="rect(0cm, 0cm, 0cm, 0cm)" style:mirror="none""#,
    ));
    assert!(identity.drawing);
    assert_eq!(identity.result.unwrap().unwrap().document, source);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn impress_packet_restores_drawing_and_keeps_paste_picture() {
    use super::super::{
        Packet, Representation, paste_packet_with_warnings, tests::paste_test_picture,
    };

    let source = payload::read(PORPHINE_PDF).unwrap().unwrap();
    let single = odf(&frame_with_preview(
        "0cm",
        "0cm",
        &STANDARD.encode(PORPHINE_PDF),
        &png_b64(),
    ));
    let packet = || Packet {
        generation: None,
        representations: vec![
            Representation::new("application/x-openoffice-drawing", &single),
            paste_test_picture("public.png", image::ImageFormat::Png),
        ],
    };

    let restored = paste_packet_with_warnings(Default::default(), packet(), false)
        .await
        .unwrap();
    assert_eq!(restored.document, source);
    assert!(restored.document.graphics.is_empty());

    // Paste picture must stay unchanged and insert the PNG image rather than restoring atoms.
    let picture = paste_packet_with_warnings(Default::default(), packet(), true)
        .await
        .unwrap();
    assert!(picture.document.atoms.is_empty());
    assert_eq!(picture.document.graphics.len(), 1);
    assert!(picture.document.graphics[0].picture.is_some());
}
