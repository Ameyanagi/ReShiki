use super::*;
use crate::{
    document::{Annotation, CALCULATIONS, Point},
    models3d::{ForceField, Hydrogen, Model3d, Placed},
    science,
    theme_files::ThemeFile,
};
use serde_json::json;

fn drawing() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(40., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: doc.next_id(),
        position: Point::new(0., 60.),
        text: "ReShiki 日本語".into(),
        format: Default::default(),
    });
    doc
}

pub(crate) fn calculated_water() -> (Document, u64) {
    let mut doc = Document::default();
    let oxygen = doc.add_atom("O", Point::default());
    let placed = vec![Placed {
        id: oxygen,
        xyz: [0., 0., 0.],
    }];
    let hydrogens = vec![
        Hydrogen {
            parent: oxygen,
            xyz: [0.96, 0., 0.],
        },
        Hydrogen {
            parent: oxygen,
            xyz: [-0.24, 0.93, 0.],
        },
    ];
    doc.models
        .push(Model3d::new(&doc, placed, hydrogens, ForceField::Mmff94s));
    let launch = science::launch(&doc, oxygen, 0, 1).unwrap();
    let result = serde_json::from_value(json!({
        "frame": launch.frame.hash(),
        "task": "energy",
        "settings": {"xtb": {"method": "gfn2_xtb"}},
        "provenance": {"program": "xTB", "source": {"calculated": {"engine_revision": "test"}}},
        "status": "converged",
        "energy_hartree": -5.0
    }))
    .unwrap();
    science::attach(&mut doc, &launch, vec![], result).unwrap();
    doc.require_version(CALCULATIONS);
    doc.validate().unwrap();
    assert_eq!(doc.science.results.len(), 1);
    (doc, oxygen)
}

fn envelope(json: &[u8], declared: usize) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.push(VERSION);
    bytes.extend_from_slice(&(declared as u32).to_le_bytes());
    bytes.extend_from_slice(&Sha256::digest(json));
    let mut encoder = ZlibEncoder::new(bytes, Compression::default());
    encoder.write_all(json).unwrap();
    encoder.finish().unwrap()
}

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[12, 34, 56, 255]).unwrap();
    }
    bytes
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = (data.len() as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&crc(kind, data).to_be_bytes());
    bytes
}

fn insert_chunk(mut bytes: Vec<u8>, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let tail = bytes.split_off(33);
    bytes.extend_from_slice(&chunk(kind, data));
    bytes.extend_from_slice(&tail);
    bytes
}

#[test]
fn envelope_round_trip_has_compact_json_length_and_hash() {
    let doc = drawing();
    let bytes = encode(&doc).unwrap();
    assert_eq!(&bytes[..5], b"RSKD\x01");
    let json = serde_json::to_vec(&visible(&doc)).unwrap();
    assert_eq!(
        u32::from_le_bytes(bytes[5..9].try_into().unwrap()) as usize,
        json.len()
    );
    assert_eq!(&bytes[9..HEADER_LEN], Sha256::digest(&json).as_slice());
    assert_eq!(decode(&bytes).unwrap(), doc);
}

#[test]
fn figure_payload_carries_no_science() {
    let (doc, _) = calculated_water();
    let decoded = decode(&encode(&doc.current()).unwrap()).unwrap();
    assert!(decoded.science.is_empty());
    // Without the calculation data the embedded drawing needs no newer reader.
    assert!(decoded.version < CALCULATIONS);
    assert_eq!(decoded.atoms, doc.atoms);
    assert_eq!(decoded.models, doc.models);
}

#[test]
fn envelope_rejects_truncation_and_bad_signature() {
    let bytes = encode(&drawing()).unwrap();
    for length in 0..bytes.len() {
        assert!(decode(&bytes[..length]).is_err(), "accepted {length} bytes");
    }
    let mut bytes = bytes;
    bytes[0] ^= 1;
    assert!(decode(&bytes).unwrap_err().contains("signature"));
}

#[test]
fn envelope_rejects_corrupt_hash_and_both_length_mismatches() {
    let mut bytes = encode(&drawing()).unwrap();
    bytes[9] ^= 1;
    assert!(decode(&bytes).unwrap_err().contains("checksum"));
    let json = serde_json::to_vec(&drawing()).unwrap();
    for declared in [json.len() - 1, json.len() + 1] {
        assert!(
            decode(&envelope(&json, declared))
                .unwrap_err()
                .contains("length")
        );
    }
}

#[test]
fn future_envelope_and_document_versions_request_an_update() {
    assert!(
        decode(b"RSKD\x02")
            .unwrap_err()
            .contains("newer version of ReShiki")
    );
    assert!(decode(b"RSKD\0").is_err());
    let mut doc = drawing();
    doc.version = crate::document::VERSION + 1;
    assert!(
        decode(&encode(&doc).unwrap())
            .unwrap_err()
            .contains("newer version of ReShiki")
    );
}

#[test]
fn declared_size_cap_is_checked_before_inflation() {
    let mut bytes = b"RSKD\x01".to_vec();
    bytes.extend_from_slice(&((DECODE_LIMIT + 1) as u32).to_le_bytes());
    assert!(decode(&bytes).unwrap_err().contains("64 MiB"));
}

#[test]
fn inflation_stops_at_declared_length_plus_one() {
    let bytes = envelope(&vec![b'x'; 1024 * 1024], 1);
    assert!(decode(&bytes).unwrap_err().contains("length"));
}

#[test]
fn decode_validates_the_document_boundary() {
    let mut doc = drawing();
    doc.atoms[1].id = doc.atoms[0].id;
    assert!(
        decode(&encode(&doc).unwrap())
            .unwrap_err()
            .contains("object ID")
    );
}

#[test]
fn visible_removes_private_metadata_and_preserves_rendering() {
    let mut doc = drawing();
    doc.version = crate::document::VERSION;
    doc.recent_colors = vec![[12, 34, 56]];
    doc.page_layout = Some(Default::default());
    let mut theme = ThemeFile::capture(&doc);
    theme.author = "Private Author".into();
    theme.source = "Private Source".into();
    theme.license = "Private License".into();
    let mut reference = crate::theme_generator::Reference::capture(&theme);
    reference.author = "Private Reference Author".into();
    reference.source = "Private Reference Source".into();
    reference.license = "Private Reference License".into();
    theme.generator = Some(crate::theme_generator::Recipe {
        reference: Some(reference),
        ..crate::theme_generator::Recipe::PRESENTATION
    });
    doc.custom_theme = Some(Box::new(theme));
    let mut model = Model3d::new(
        &doc,
        vec![
            Placed {
                id: doc.atoms[0].id,
                xyz: [0., 0., 0.],
            },
            Placed {
                id: doc.atoms[1].id,
                xyz: [1.4, 0., 0.],
            },
        ],
        vec![],
        ForceField::default(),
    );
    model.notes = vec!["Private Model Note".into()];
    doc.models.push(model);
    doc.validate().unwrap();
    let public = visible(&doc);
    let mut expected = doc.clone();
    expected.recent_colors.clear();
    expected.page_layout = None;
    expected.models[0].notes.clear();
    let theme = expected.custom_theme.as_mut().unwrap();
    theme.author.clear();
    theme.source.clear();
    theme.license.clear();
    let reference = theme
        .generator
        .as_mut()
        .unwrap()
        .reference
        .as_mut()
        .unwrap();
    reference.author.clear();
    reference.source.clear();
    reference.license.clear();
    assert_eq!(public, expected);
    assert_eq!(crate::scene::svg(&doc), crate::scene::svg(&public));
    let decoded = decode(&encode(&doc).unwrap()).unwrap();
    assert_eq!(decoded, public);
    assert!(!doc.models[0].notes.is_empty());
    assert!(doc.page_layout.is_some());
    let json = serde_json::to_string(&decoded).unwrap();
    assert!(!json.contains("Private"));
}

#[test]
fn png_payload_has_standard_itxt_and_valid_crcs_and_decodes_pixels() {
    let doc = drawing();
    let envelope = encode(&doc).unwrap();
    let bytes = embed("png", png(), &envelope).unwrap();
    let mut remaining = &bytes[8..];
    let mut kinds = Vec::new();
    while !remaining.is_empty() {
        let length = u32::from_be_bytes(remaining[..4].try_into().unwrap()) as usize;
        let kind = &remaining[4..8];
        let data = &remaining[8..8 + length];
        let checksum = u32::from_be_bytes(remaining[8 + length..12 + length].try_into().unwrap());
        assert_eq!(checksum, crc(kind, data));
        if kind == b"iTXt" {
            assert!(data.starts_with(b"dev.reshiki.drawing\0\0\0\0\0"));
            assert_eq!(
                STANDARD.decode(&data[KEYWORD.len() + 5..]).unwrap(),
                envelope
            );
        }
        kinds.push(kind.to_vec());
        remaining = &remaining[12 + length..];
    }
    // After the pixels, so readers that stop at the image data skip it.
    assert_eq!(kinds, [&b"IHDR"[..], b"IDAT", b"iTXt", b"IEND"]);
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(&pixels[..info.buffer_size()], &[12, 34, 56, 255]);
    assert_eq!(read(&bytes).unwrap().unwrap(), doc);
}

#[test]
fn png_payload_right_after_ihdr_from_older_versions_still_reads() {
    let doc = drawing();
    let mut data = KEYWORD.to_vec();
    data.extend_from_slice(&[0; 5]);
    data.extend_from_slice(STANDARD.encode(encode(&doc).unwrap()).as_bytes());
    let old = insert_chunk(png(), b"iTXt", &data);
    assert_eq!(&old[37..41], b"iTXt");
    assert_eq!(read(&old).unwrap().unwrap(), doc);
}

#[test]
fn png_without_payload_is_absent_and_stops_at_iend() {
    let bytes = png();
    assert!(read(&bytes).is_none());
    assert!(read(b"not a PNG").is_none());
    assert!(read(&bytes[..20]).is_none());
    let bytes = insert_chunk(bytes, b"iTXt", b"other.keyword\0\0\0\0\0invalid");
    assert!(read(&bytes).is_none());
    let mut bytes = png();
    let payload = embed("png", png(), &encode(&drawing()).unwrap()).unwrap();
    bytes.extend_from_slice(&payload[33..]);
    assert!(read(&bytes).is_none());
}

#[test]
fn damaged_present_payload_is_an_error() {
    let bytes = embed("png", png(), &encode(&drawing()).unwrap()).unwrap();
    let chunk = find(&bytes, b"iTXt").unwrap() - 4;
    let mut bad_crc = bytes.clone();
    bad_crc[chunk + 8 + KEYWORD.len() + 5] ^= 1;
    assert!(read(&bad_crc).unwrap().is_err());
    let text = b"dev.reshiki.drawing\0\0\0\0\0!";
    assert!(
        read(&insert_chunk(png(), b"iTXt", text))
            .unwrap()
            .unwrap_err()
            .contains("encoding")
    );
    let mut text = b"dev.reshiki.drawing\0\0\0\0\0".to_vec();
    text.extend_from_slice(STANDARD.encode(b"broken envelope").as_bytes());
    assert!(read(&insert_chunk(png(), b"iTXt", &text)).unwrap().is_err());
    let end = chunk + 8 + KEYWORD.len() + 5;
    assert!(
        read(&bytes[..end])
            .unwrap()
            .unwrap_err()
            .contains("Truncated")
    );
    let malformed = b"dev.reshiki.drawing\0\0\0missing-fields";
    assert!(
        read(&insert_chunk(png(), b"iTXt", malformed))
            .unwrap()
            .is_err()
    );
}

#[test]
fn embed_rejects_other_formats_and_invalid_png_headers() {
    assert!(embed("pdf", png(), &[]).is_err());
    assert!(embed("png", vec![], &[]).is_err());
    assert!(embed("png", png()[..32].to_vec(), &[]).is_err());
    let png = png();
    assert!(embed("png", png[..png.len() - 1].to_vec(), &[]).is_err());
    assert!(embed("svg", png, &[]).is_err());
    assert!(embed("svg", b"<html/>".to_vec(), &[]).is_err());
}

#[test]
fn emf_private_comment_restores_only_an_intact_bounded_drawing() {
    let original = include_bytes!("../../../../tests/fixtures/emf-import/controlled-spectrum.emf");
    assert!(is_picture(original));
    assert!(read(original).is_none());
    let doc = drawing();
    let mut data = encode(&doc).unwrap();
    let embedded = embed("emf", original.to_vec(), &data).unwrap();
    assert_eq!(read(&embedded).unwrap().unwrap(), doc);
    data[9] ^= 1;
    let corrupt = embed("emf", original.to_vec(), &data).unwrap();
    assert!(read(&corrupt).unwrap().unwrap_err().contains("checksum"));
    data.resize(EMBED_LIMIT + 1, 0);
    assert!(embed("emf", original.to_vec(), &data).is_err());
    let oversized = reshiki_metafile::embed_drawing(original.to_vec(), &data).unwrap();
    assert!(read(&oversized).unwrap().unwrap_err().contains("2 MB"));
}

#[test]
fn svg_metadata_has_the_exact_namespace_and_preserves_rendered_pixels() {
    let doc = drawing();
    let envelope = encode(&doc).unwrap();
    let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24"><rect x="3" y="5" width="12" height="8" fill="#123456"/></svg>"##;
    let render = |svg: &str| {
        let tree = crate::export::parse_svg(svg.to_owned()).unwrap();
        let mut pixels = resvg::tiny_skia::Pixmap::new(32, 24).unwrap();
        resvg::render(&tree, Default::default(), &mut pixels.as_mut());
        (tree.size(), pixels.take())
    };
    for format in ["svg", "svg-office"] {
        let bytes = embed(format, source.as_bytes().to_vec(), &envelope).unwrap();
        let svg = std::str::from_utf8(&bytes).unwrap();
        let metadata = format!(
            "<metadata>{OPEN}{}{CLOSE}</metadata>",
            STANDARD.encode(&envelope)
        );
        let root_end = source.find('>').unwrap() + 1;
        assert_eq!(
            svg,
            format!("{}{metadata}{}", &source[..root_end], &source[root_end..])
        );
        let xml = roxmltree::Document::parse(svg).unwrap();
        let metadata = xml.root_element().first_element_child().unwrap();
        assert_eq!(metadata.tag_name().name(), "metadata");
        let payload = metadata.first_element_child().unwrap();
        assert_eq!(payload.tag_name().name(), "drawing");
        assert_eq!(
            payload.tag_name().namespace(),
            Some("https://reshiki.dev/ns/drawing/1/")
        );
        assert_eq!(render(source), render(svg));
        assert_eq!(read(&bytes).unwrap().unwrap(), doc);
    }
}

#[test]
fn svg_and_pdf_readers_accept_whitespace_attributes_and_only_the_first_payload() {
    let doc = drawing();
    let encoded = STANDARD.encode(encode(&doc).unwrap());
    let wrapped = encoded
        .as_bytes()
        .chunks(17)
        .map(|chunk| std::str::from_utf8(chunk).unwrap())
        .collect::<Vec<_>>()
        .join("\n \t\r");
    let element = format!("{OPEN}\n{wrapped}\n{CLOSE}");
    for prefix in [
        "<svg>",
        "\u{feff} \r\n\t<svg>",
        "<?xml version=\"1.0\"?><svg>",
        "<!-- comment --><?processing test?><svg>",
        "%PDF-1.7\nstream\n",
    ] {
        // A bare element, as page text or a font name might hold, is skipped.
        let bytes = format!(
            "{prefix}<reshiki:drawing>broken</reshiki:drawing>{element}{OPEN}broken{CLOSE}"
        );
        assert_eq!(read(bytes.as_bytes()).unwrap().unwrap(), doc, "{prefix:?}");
    }
    let first_bad = format!("<svg>{OPEN}broken{CLOSE}{element}");
    assert!(read(first_bad.as_bytes()).unwrap().is_err());
}

#[test]
fn svg_and_pdf_without_payload_are_absent_and_damaged_payloads_are_errors() {
    for bytes in [
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".as_slice(),
        b"<?xml version=\"1.0\"?><svg/>",
        b"%PDF-1.7\nno embedded drawing",
        b"plain text <reshiki:drawing>broken</reshiki:drawing>",
        b" %PDF-1.7\n<reshiki:drawing>broken</reshiki:drawing>",
    ] {
        assert!(read(bytes).is_none(), "{bytes:?}");
    }
    for body in [
        OPEN.to_owned(),
        format!("{OPEN}!{CLOSE}"),
        format!("{OPEN}{CLOSE}"),
        format!("{OPEN}YnJva2Vu{CLOSE}"),
    ] {
        for prefix in ["<svg>", "%PDF-1.7\n"] {
            assert!(read(format!("{prefix}{body}").as_bytes()).unwrap().is_err());
        }
    }
    let bytes = format!("{}<svg>{OPEN}!{CLOSE}", "x".repeat(1024));
    assert!(
        read(bytes.as_bytes()).is_none(),
        "SVG sniff is bounded to 1 KiB"
    );
}

#[test]
fn hostile_chunk_lengths_and_oversized_text_are_rejected() {
    let plain = png();
    let mut bytes = plain[..33].to_vec();
    bytes.extend_from_slice(&u32::MAX.to_be_bytes());
    bytes.extend_from_slice(b"iTXt");
    bytes.extend_from_slice(KEYWORD);
    bytes.push(0);
    assert!(read(&bytes).unwrap().unwrap_err().contains("Truncated"));
    let mut bytes = plain[..33].to_vec();
    bytes.extend_from_slice(&u32::MAX.to_be_bytes());
    bytes.extend_from_slice(b"tEXt");
    assert!(read(&bytes).is_none());
    let mut text = KEYWORD.to_vec();
    text.extend_from_slice(&[0; 5]);
    text.resize(text.len() + EMBED_LIMIT.div_ceil(3) * 4 + 4, b'A');
    assert!(
        read(&insert_chunk(plain, b"iTXt", &text))
            .unwrap()
            .unwrap_err()
            .contains("larger than 2 MB")
    );
}

#[test]
fn pictures_are_told_from_drawings_and_structure_text() {
    for picture in [
        png(),
        b"%PDF-1.7\n".to_vec(),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec(),
        b"\xef\xbb\xbf <?xml version=\"1.0\"?>\n<svg/>".to_vec(),
    ] {
        assert!(is_picture(&picture));
        assert!(read(&picture).is_none());
    }
    for other in [
        // A native drawing whose caption mentions the tag.
        br#"{"annotations":[{"text":"<svg>"}]}"#.as_slice(),
        b"<?xml version=\"1.0\"?><CDXML></CDXML>",
        b"CCO",
        b"VjCD0100",
    ] {
        assert!(!is_picture(other));
    }
}
