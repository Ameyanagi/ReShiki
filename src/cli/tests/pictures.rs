use super::{FAILURE, SUCCESS, call};
use crate::{
    document::{Document, Point},
    palette::Color,
    payload, pictures, reactions,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compose_a_native_mechanism_and_restore_it_from_a_picture() {
    let folder = tempfile::tempdir().unwrap();
    let json = folder.path().join("sn2.json");
    std::fs::write(
        &json,
        include_bytes!("../../../tests/fixtures/agent-api/sn2-mechanism.json"),
    )
    .unwrap();
    let proposal = json.to_str().unwrap();
    let path = folder.path().join("sn2.rsk");
    let args = [
        "compose",
        proposal,
        "-o",
        path.to_str().unwrap(),
        "--receipt",
    ];
    let (code, receipt, err) = call(&args).await;
    assert_eq!(code, SUCCESS, "{err}");
    let raw = std::fs::read(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&receipt).unwrap();
    assert_eq!(saved["receipt"]["format"], "rsk");
    assert_eq!(saved["receipt"]["byte_len"], raw.len());
    let doc = Document::from_native_file(&raw).unwrap();
    let previews = reactions::Previews::new(&doc);
    let step = previews.resolve(doc.arrows[0].id).unwrap();
    let ts = step.transition_state.unwrap();
    assert_eq!(ts.charge, -1);
    assert_eq!(ts.partial_bonds.len(), 2);
    assert_eq!(
        previews.resolve(ts.outgoing).unwrap().reaction,
        step.reaction
    );
    assert_eq!(call(&args).await.0, FAILURE);
    assert_eq!(std::fs::read(&path).unwrap(), raw);

    for editable in [true, false] {
        let svg = folder.path().join(format!("sn2-{editable}.svg"));
        let image = svg.to_str().unwrap();
        let mut args = vec!["compose", proposal, "-o", image, "--svg-text", "live"];
        if !editable {
            args.push("--no-editable-drawing");
        }
        let (code, _, err) = call(&args).await;
        assert_eq!(code, SUCCESS, "{err}");
        let (code, output, err) = call(&["convert", image, "--to", "rsk"]).await;
        if editable {
            assert_eq!(code, SUCCESS, "{err}");
            let restored = Document::from_native_file(output.as_bytes()).unwrap();
            assert_eq!(restored.arrows, doc.arrows);
            assert_eq!(restored.graphics, doc.graphics);
            assert_eq!(restored.bonds, doc.bonds);
        } else {
            assert_eq!(code, FAILURE);
            assert!(err.contains(payload::NO_DRAWING), "{err}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_pictures_round_trip_the_drawing_unless_opted_out() {
    let folder = tempfile::tempdir().unwrap();
    let input = folder.path().join("source.rsk");
    let mut doc = Document::default();
    let carbon = doc.add_atom("C", Point::new(25., 60.));
    let oxygen = doc.add_atom("O", Point::new(70., 32.));
    doc.add_bond(carbon, oxygen, 1, "plain");
    doc.bonds[0].color = Color::Custom([180, 50, 55]);
    std::fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();

    for (command, format) in [
        ("convert", "png"),
        ("convert", "svg"),
        ("convert", "pdf"),
        ("render", "png"),
        ("render", "svg"),
    ] {
        for editable in [true, false] {
            let path = folder.path().join(format!("{command}-{editable}.{format}"));
            let output = path.to_str().unwrap();
            let mut args = vec![command, input.to_str().unwrap(), "-o", output];
            if !editable {
                args.push("--no-editable-drawing");
            }
            if command == "render" && format == "png" {
                args.extend(["--width", "110", "--height", "80"]);
            }
            let (code, _, err) = call(&args).await;
            assert_eq!(code, SUCCESS, "{args:?}: {err}");
            if command == "convert" && format == "png" {
                assert!(err.starts_with("reshiki: warning: PNG:"), "{err}");
                assert_eq!(err.lines().count(), 1, "{err}");
            } else {
                assert!(err.is_empty(), "{args:?}: {err}");
            }

            let bytes = std::fs::read(&path).unwrap();
            if command == "render" && format == "png" {
                let reader = png::Decoder::new(bytes.as_slice()).read_info().unwrap();
                assert!(reader.info().width <= 110 && reader.info().height <= 80);
            }
            let (code, smiles, err) = call(&["convert", output, "--to", "smiles"]).await;
            if editable {
                let restored = payload::read(&bytes).unwrap().unwrap();
                assert_eq!(restored.atoms.len(), 2);
                assert_eq!(restored.atoms[0].position, doc.atoms[0].position);
                assert_eq!(restored.atoms[1].position, doc.atoms[1].position);
                assert_eq!(restored.bonds[0].color, doc.bonds[0].color);
                assert_eq!(code, SUCCESS, "{args:?}: {err}");
                assert_eq!(smiles.trim(), "CO");
            } else {
                assert!(payload::read(&bytes).is_none(), "{args:?}");
                assert_eq!(code, FAILURE);
                assert_eq!(err, format!("reshiki: error: {}\n", payload::NO_DRAWING));
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_drawing_still_writes_a_plain_png_without_an_extra_warning() {
    // A small placed picture with more than 2 MB of incompressible detail.
    let mut state = 0x1234_5678_u32;
    let pixels: Vec<u8> = (0..900 * 900 * 3)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let mut source = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut source, 900, 900);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    let mut graphic = pictures::Picture::import(&source)
        .unwrap()
        .graphic(1, Point::default());
    pictures::resize(&mut graphic, 12., 12.).unwrap();
    let mut doc = Document::default();
    doc.graphics.push(graphic);
    assert!(payload::encode(&doc).unwrap().len() > payload::EMBED_LIMIT);
    let folder = tempfile::tempdir().unwrap();
    let input = folder.path().join("source.rsk");
    std::fs::write(&input, serde_json::to_vec(&doc).unwrap()).unwrap();
    for (command, format) in [
        ("convert", "png"),
        ("render", "png"),
        ("convert", "svg"),
        ("render", "svg"),
        ("convert", "pdf"),
    ] {
        let path = folder.path().join(format!("{command}.{format}"));
        let (code, _, err) = call(&[
            command,
            input.to_str().unwrap(),
            "-o",
            path.to_str().unwrap(),
        ])
        .await;
        assert_eq!(code, SUCCESS, "{command}: {err}");
        assert_eq!(
            err.lines().count(),
            usize::from(command == "convert" && format == "png"),
            "{err}"
        );
        let bytes = std::fs::read(path).unwrap();
        assert!(payload::read(&bytes).is_none());
        match format {
            "png" => {
                let mut reader = png::Decoder::new(bytes.as_slice()).read_info().unwrap();
                reader
                    .next_frame(&mut vec![0; reader.output_buffer_size()])
                    .unwrap();
            }
            "svg" => assert!(std::str::from_utf8(&bytes).unwrap().contains("<svg")),
            "pdf" => assert!(bytes.starts_with(b"%PDF-")),
            _ => unreachable!(),
        }
    }
}
