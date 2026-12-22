use super::*;

// Production handles one request per worker process. Keep these tests from
// concurrently entering AppKit's process-wide pasteboard type caches.
static PASTEBOARD_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct PrivatePasteboard<'a>(&'a NSPasteboard);

impl Drop for PrivatePasteboard<'_> {
    fn drop(&mut self) {
        // SAFETY: This is our uniquely named, still-retained pasteboard.
        // AppKit's releaseGlobally removes its server registration and
        // returns void. The binding omits this oneway Objective-C method.
        unsafe {
            let _: () = objc2::msg_send![self.0, releaseGlobally];
        }
    }
}

fn representation(kind: &str, data: &str) -> Representation {
    Representation {
        kind: kind.into(),
        data: STANDARD.encode(data),
        read_error: None,
        source: None,
    }
}

fn expected_read(mut representation: Representation) -> Representation {
    representation.source = Some(representation.kind.clone());
    representation
}

#[test]
fn native_model_clipboard_is_readable_as_a_file_url() -> Result<(), String> {
    use objc2::ClassType;

    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let classes = NSArray::from_slice(&[NSURL::class()]);
    for filename in ["3D model.glb", "3D model.stl"] {
        let path = directory.path().join(filename);
        std::fs::write(&path, b"model").map_err(|error| error.to_string())?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let url = url.absoluteString().ok_or("No absolute file URL")?;
        write(
            &board,
            &[representation("public.file-url", &url.to_string())],
        )?;
        let file = read_requested(&board, 0, false, &["public.file-url".into()], &[], None)?;
        assert_eq!(file.item_count, 1);
        assert_eq!(
            file.representations,
            [expected_read(representation(
                "public.file-url",
                &url.to_string()
            ))]
        );
        assert!(read(&board, true)?.is_empty());
        // SAFETY: The class array contains NSURL, which supports pasteboard
        // reading. Passing no options uses the system's default file handling.
        let values = unsafe { board.readObjectsForClasses_options(&classes, None) }
            .ok_or("No file URL returned by AppKit")?;
        assert_eq!(values.len(), 1);
        assert_eq!(
            board.stringForType(&NSString::from_str("public.file-url")),
            Some(url)
        );
    }
    Ok(())
}

#[test]
fn finder_file_reference_returns_the_path_url_for_format_detection() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    // File IDs resolve to /private/var even when TMPDIR starts with /var.
    let path = directory
        .path()
        .canonicalize()
        .map_err(|error| error.to_string())?
        .join("図 #1.png");
    std::fs::write(&path, b"picture").map_err(|error| error.to_string())?;
    let url = NSURL::from_file_path(&path).ok_or("Invalid file path")?;
    let reference = url.fileReferenceURL().ok_or("No file reference")?;
    assert!(reference.isFileReferenceURL());
    let raw = reference.absoluteString().ok_or("No reference URL")?;
    write(
        &board,
        &[representation("public.file-url", &raw.to_string())],
    )?;
    let expected = url.absoluteString().ok_or("No path URL")?;
    assert_eq!(
        read(&board, false)?,
        [expected_read(representation(
            "public.file-url",
            &expected.to_string()
        ))]
    );
    std::fs::remove_file(path).map_err(|error| error.to_string())?;
    assert!(matches!(read(&board, false)?.as_slice(), [item] if item.read_error.is_some()));
    Ok(())
}

#[test]
fn rich_name_formats_are_write_only() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    let html = "<span><i>N</i>-日本語</span>";
    let rtf = r"{\rtf1\ansi {\i N}-ethyl}";
    for (kind, data) in [("public.html", html), ("public.rtf", rtf)] {
        assert_eq!(pasteboard_types(kind), Some([kind].as_slice()));
        assert!(!READABLE.contains(&kind));
        assert!(priority::read_formats(&[kind.into()], false).is_err());
        write(&board, &[representation(kind, data)])?;
        assert_eq!(
            board
                .dataForType(&NSString::from_str(kind))
                .ok_or("Missing rich clipboard data")?
                .to_vec(),
            data.as_bytes()
        );
        assert!(
            read_next(
                &[],
                &[],
                false,
                |name| name == kind,
                |_| Err("Rich clipboard formats must not be read".into()),
            )?
            .is_empty()
        );
    }
    write(
        &board,
        &[
            representation("public.html", html),
            representation("public.rtf", rtf),
            representation("public.utf8-plain-text", "N-ethyl"),
        ],
    )?;
    assert_eq!(
        read(&board, false)?,
        vec![expected_read(representation(
            "public.utf8-plain-text",
            "N-ethyl"
        ))]
    );
    Ok(())
}

#[test]
fn explicit_structure_copies_offer_native_data_and_plain_text() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    for (kind, native_kind, data) in [
        ("com.mdli.molfile", "com.mdli.molfile", "MOL\nM  END\n"),
        ("org.opensmiles.smiles", "org.opensmiles.smiles", "CO"),
        (
            "chemical/x-cdxml",
            "com.revvity.cdxml",
            "<CDXML>日本語</CDXML>",
        ),
    ] {
        let native = representation(kind, data);
        write(
            &board,
            &[native, representation("public.utf8-plain-text", data)],
        )?;
        assert_eq!(
            read(&board, false)?,
            vec![expected_read(representation(native_kind, data))]
        );
        let text = board
            .dataForType(&NSString::from_str("public.utf8-plain-text"))
            .ok_or("Missing clipboard text")?;
        assert_eq!(text.to_vec(), data.as_bytes());
    }
    Ok(())
}

#[test]
fn every_copy_as_format_publishes_exact_native_types_and_bytes() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    // Mirror the portable Copy As packets, including binary bytes and text
    // fallbacks. Assert the actual server-side types/data, not only read().
    let binary = b"exact\0binary\xffpayload".as_slice();
    let text = "exact UTF-8 日本語\n".as_bytes();
    let cases: [(&str, &[&str], &[&str], bool); 11] = [
        ("png", &[], &["public.png"], false),
        ("svg", &[], &["public.svg-image"], true),
        ("pdf", &[], &["com.adobe.pdf"], false),
        ("mol", &[], &["com.mdli.molfile"], true),
        ("smiles", &[], &["org.opensmiles.smiles"], true),
        ("inchi", &[], &[], true),
        ("cdxml", &["chemical/x-cdxml"], CDXML_TYPES, true),
        (
            "cdx",
            &[],
            &[
                "com.revvity.chemdraw.cdx-clipboard",
                "com.perkinelmer.chemdraw.cdx-clipboard",
                "com.cambridgesoft.cdx",
            ],
            false,
        ),
        ("rxn", &[], &[], true),
        ("reaction-smiles", &[], &[], true),
        ("chemdoodle-reaction", &[], &[], true),
    ];
    for (format, input_types, output_types, plain_text) in cases {
        let data = if plain_text { text } else { binary };
        let mut request: Vec<_> = if input_types.is_empty() {
            output_types
        } else {
            input_types
        }
        .iter()
        .map(|kind| Representation {
            kind: (*kind).into(),
            data: STANDARD.encode(data),
            read_error: None,
            source: None,
        })
        .collect();
        let mut expected = output_types.to_vec();
        if plain_text {
            request.push(Representation {
                kind: "public.utf8-plain-text".into(),
                data: STANDARD.encode(text),
                read_error: None,
                source: None,
            });
            expected.push("public.utf8-plain-text");
        }
        write(&board, &request).map_err(|error| format!("{format}: {error}"))?;
        let items = board.pasteboardItems().ok_or("Missing pasteboard items")?;
        assert_eq!(items.len(), 1, "{format}");
        let item = items.firstObject().ok_or("Missing pasteboard item")?;
        let types = item.types();
        let actual: HashSet<_> = (0..types.len())
            .map(|index| types.objectAtIndex(index).to_string())
            .collect();
        assert_eq!(
            actual,
            expected.iter().map(|kind| (*kind).to_owned()).collect(),
            "{format} must publish only the requested representations"
        );
        for kind in expected {
            let copied = item
                .dataForType(&NSString::from_str(kind))
                .ok_or_else(|| format!("{format}: missing {kind}"))?;
            assert_eq!(copied.to_vec(), data, "{format}: {kind}");
        }
    }
    Ok(())
}

#[test]
fn private_pasteboard_priorities_formats_and_invalid_writes() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    let native = representation("dev.reshiki.drawing", "native");
    let legacy = representation("dev.moruno.drawing", "legacy");
    let png = representation("public.png", "png");
    let text = representation("public.utf8-plain-text", "https://example.invalid/picture");
    for (input, expected) in [
        (
            vec![text.clone(), png.clone(), native.clone()],
            native.clone(),
        ),
        (vec![legacy.clone(), native.clone()], native.clone()),
        (
            vec![legacy, png.clone()],
            representation("dev.moruno.drawing", "legacy"),
        ),
        (vec![text.clone(), png.clone()], text.clone()),
    ] {
        write(&board, &input)?;
        assert_eq!(read(&board, false)?, vec![expected_read(expected)]);
    }
    write(&board, &[native.clone(), png.clone()])?;
    assert_eq!(read(&board, true)?, vec![expected_read(png.clone())]);
    for &kind in PICTURES {
        let image = representation(kind, kind);
        write(&board, std::slice::from_ref(&image))?;
        assert_eq!(read(&board, false)?, vec![expected_read(image)]);
    }
    write(&board, std::slice::from_ref(&native))?;
    assert!(read(&board, true)?.is_empty());
    for invalid in [
        vec![png.clone(), png],
        Vec::new(),
        vec![representation("unsupported/type", "data")],
        vec![Representation {
            kind: native.kind.clone(),
            data: "!".into(),
            read_error: None,
            source: None,
        }],
        vec![representation("public.png", "")],
        vec![
            representation("chemical/x-cdxml", "<CDXML/>"),
            representation("com.revvity.cdxml", "different XML"),
        ],
        vec![
            representation("com.perkinelmer.cdxml", "different XML"),
            representation("chemical/x-cdxml", "<CDXML/>"),
        ],
        // One input expands to three native aliases. Reject it before
        // decoding/publishing when the aliases exceed the combined budget.
        vec![Representation {
            kind: "chemical/x-cdxml".into(),
            data: "A".repeat((LIMIT / 3).div_ceil(3) * 4 + 4),
            read_error: None,
            source: None,
        }],
    ] {
        assert!(write(&board, &invalid).is_err());
        assert_eq!(read(&board, false)?, vec![expected_read(native.clone())]);
    }
    Ok(())
}

#[test]
fn synthetic_reads_use_shared_order_and_fetch_one_candidate_per_request() -> Result<(), String> {
    let text = "public.utf8-plain-text";
    let png = "public.png";
    let cdx = "com.perkinelmer.chemdraw.cdx-clipboard";
    let native = "dev.reshiki.drawing";
    for (available, expected) in [
        (vec![text, png], text),
        (vec![cdx, text, png], cdx),
        (vec![native, cdx, "com.mdli.molfile", text, png], native),
        (vec![text, "public.tiff"], text),
        (vec!["com.adobe.pdf"], "com.adobe.pdf"),
        (vec!["public.jpeg", "public.tiff"], "public.tiff"),
    ] {
        let mut fetched = Vec::new();
        let result = read_next(
            &[],
            &[],
            false,
            |kind| available.contains(&kind),
            |kind| {
                fetched.push(kind.to_owned());
                Ok(kind.as_bytes().to_vec())
            },
        )?;
        assert_eq!(result, [expected_read(representation(expected, expected))]);
        assert_eq!(fetched, [expected]);
    }
    // After the editor rejects nonchemical text, only the picture is fetched.
    let formats: Vec<_> = READABLE
        .iter()
        .filter(|kind| **kind != text)
        .map(|kind| (*kind).to_owned())
        .collect();
    for contents in ["CCO", "hello", "title\nM  END\n"] {
        let available = [
            representation(text, contents),
            representation(png, "picture"),
        ];
        let request = if contents == "hello" {
            formats.as_slice()
        } else {
            &[]
        };
        let result = read_next(
            request,
            &[],
            false,
            |kind| available.iter().any(|item| item.kind == kind),
            |kind| {
                let item = available
                    .iter()
                    .find(|item| item.kind == kind)
                    .ok_or("Missing synthetic data")?;
                STANDARD
                    .decode(&item.data)
                    .map_err(|error| error.to_string())
            },
        )?;
        assert_eq!(
            result,
            [expected_read(
                available
                    .get(usize::from(contents == "hello"))
                    .ok_or("Missing expected representation")?
                    .clone()
            )]
        );
    }
    let explicit = read_next(
        &[],
        &[],
        true,
        |kind| [native, text, png].contains(&kind),
        |kind| Ok(kind.as_bytes().to_vec()),
    )?;
    assert_eq!(explicit, [expected_read(representation(png, png))]);
    Ok(())
}

#[test]
fn failed_native_transfer_is_reported_without_fetching_alternatives() -> Result<(), String> {
    let mut reads = Vec::new();
    let result = read_next(
        &[],
        &[],
        false,
        |kind| ["dev.reshiki.drawing", "public.png"].contains(&kind),
        |kind| {
            reads.push(kind.to_owned());
            Err("Clipboard data exceeds the 64 MB limit".into())
        },
    )?;
    assert_eq!(reads, ["dev.reshiki.drawing"]);
    let item = result.first().ok_or("Missing failure representation")?;
    assert_eq!(item.kind, "dev.reshiki.drawing");
    assert!(item.data.is_empty());
    assert_eq!(
        item.read_error.as_deref(),
        Some("Clipboard data exceeds the 64 MB limit")
    );
    assert!(priority::read_formats(&vec!["public.png".into(); READABLE.len() + 1], false).is_err());
    assert!(priority::read_formats(&["unknown".into()], false).is_err());
    Ok(())
}

#[test]
fn retry_skips_the_failed_pasteboard_alias_without_reading_it_again() -> Result<(), String> {
    let failed = "com.revvity.chemdraw.cdx-clipboard";
    let alternate = "com.perkinelmer.chemdraw.cdx-clipboard";
    let mut reads = Vec::new();
    let result = read_next(
        &[],
        &[failed.into()],
        false,
        |kind| [failed, alternate, "public.png"].contains(&kind),
        |kind| {
            reads.push(kind.to_owned());
            Ok(b"valid alternate".to_vec())
        },
    )?;
    assert_eq!(reads, [alternate]);
    let item = result.first().ok_or("Missing alternate representation")?;
    assert_eq!(item.kind, alternate);
    assert_eq!(item.source.as_deref(), Some(alternate));
    assert!(priority::validate_skip_sources(&vec!["public.png".into(); 129]).is_err());
    assert!(priority::validate_skip_sources(&["bad\0source".into()]).is_err());
    Ok(())
}

#[test]
fn item_selection_defaults_to_zero_and_is_read_only() -> Result<(), String> {
    let request: Request =
        serde_json::from_slice(br#"{"operation":"read"}"#).map_err(|error| error.to_string())?;
    assert_eq!(request.item, 0);
    assert!(serde_json::from_slice::<Request>(br#"{"operation":"read","item":-1}"#).is_err());
    // Request validation runs before opening the general pasteboard.
    assert_eq!(
        execute(br#"{"operation":"write","item":1}"#),
        Err("Clipboard write requests cannot include read options".into())
    );
    Ok(())
}

#[test]
fn private_pasteboard_reads_only_the_selected_item_and_counts_the_snapshot() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    board.clearContents();
    let empty = read_requested(&board, 0, false, &[], &[], None)?;
    assert_eq!(empty.item_count, 0);
    assert!(empty.representations.is_empty());

    let unsupported = NSPasteboardItem::new();
    let selected = NSPasteboardItem::new();
    let other = NSPasteboardItem::new();
    let text = "public.utf8-plain-text";
    let png = "public.png";
    for (item, kind, value) in [
        (&unsupported, "dev.reshiki.unsupported", "first"),
        (&selected, text, "second"),
        (&selected, png, "image"),
        (&other, text, "third"),
    ] {
        assert!(item.setData_forType(
            &NSData::with_bytes(value.as_bytes()),
            &NSString::from_str(kind)
        ));
    }
    let objects: [&ProtocolObject<dyn NSPasteboardWriting>; 3] = [
        ProtocolObject::from_ref(&*unsupported),
        ProtocolObject::from_ref(&*selected),
        ProtocolObject::from_ref(&*other),
    ];
    assert!(board.writeObjects(&NSArray::from_slice(&objects)));
    let first = read_requested(&board, 0, false, &[], &[], None)?;
    assert!(first.representations.is_empty());
    assert_eq!(first.item_count, 3);
    let token = first
        .generation
        .as_deref()
        .ok_or("Missing pasteboard generation")?;
    for (index, picture, skipped, expected) in [
        (1, false, vec![], representation(text, "second")),
        (1, true, vec![], representation(png, "image")),
        (1, false, vec![text.into()], representation(png, "image")),
        (2, false, vec![], representation(text, "third")),
    ] {
        let response = read_requested(&board, index, picture, &[], &skipped, Some(token))?;
        assert_eq!(response.item_count, 3);
        assert_eq!(response.generation.as_deref(), Some(token));
        assert_eq!(response.representations, [expected_read(expected)]);
    }
    let absent = read_requested(&board, 3, false, &[], &[], Some(token))?;
    assert_eq!(absent.item_count, 3);
    assert!(absent.representations.is_empty());
    write(&board, &[representation(text, "replacement")])?;
    let retry = read_requested(&board, 2, false, &[], &[], Some(token));
    assert!(matches!(retry, Err(error) if error == priority::CLIPBOARD_CHANGED));
    Ok(())
}

#[test]
fn generation_change_stops_retry_before_applying_old_exclusions() -> Result<(), String> {
    let first = read_generation(None, || "7".into(), || Ok((3, Vec::new())))?;
    assert_eq!(first.generation.as_deref(), Some("7"));
    assert_eq!(first.item_count, 3);
    let read = std::cell::Cell::new(false);
    let retry = read_generation(
        first.generation.as_deref(),
        || "8".into(),
        || {
            read.set(true);
            Ok((2, Vec::new()))
        },
    );
    assert!(matches!(retry, Err(error) if error == priority::CLIPBOARD_CHANGED));
    assert!(
        !read.get(),
        "replacement data must not be read with old exclusions"
    );
    Ok(())
}

#[test]
fn generation_change_during_acquisition_overrides_candidate_errors() {
    use std::cell::Cell;
    for fails in [false, true] {
        let count = Cell::new(7);
        let result = read_generation(
            None,
            || count.get().to_string(),
            || {
                count.set(8);
                if fails {
                    Err("selected representation failed".into())
                } else {
                    Ok((2, vec![representation("public.png", "picture")]))
                }
            },
        );
        assert!(matches!(result, Err(error) if error == priority::CLIPBOARD_CHANGED));
    }
}

#[test]
fn private_pasteboard_replacement_invalidates_retry_generation() -> Result<(), String> {
    let _lock = PASTEBOARD_TEST
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let board = NSPasteboard::pasteboardWithUniqueName();
    let _release = PrivatePasteboard(&board);
    let cdx = "com.revvity.chemdraw.cdx-clipboard";
    write(&board, &[representation(cdx, "damaged")])?;
    let first = read_requested(&board, 0, false, &[], &[], None)?;
    write(
        &board,
        &[
            representation(cdx, "replacement"),
            representation("public.png", "png"),
        ],
    )?;
    let retry = read_requested(
        &board,
        0,
        false,
        &[],
        &[cdx.into()],
        first.generation.as_deref(),
    );
    assert!(matches!(retry, Err(error) if error == priority::CLIPBOARD_CHANGED));
    Ok(())
}
