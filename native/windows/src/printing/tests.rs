use super::*;

// Each case owns GDI+ startup/shutdown and image handles. The Windows
// runtime tears down shared state on shutdown, so these lifetimes must
// not overlap across independent test threads.
static METAFILE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn affine_content_clips_survive_metafile_recording_and_reset_for_the_next_item() {
    let _lock = METAFILE_TEST.lock().unwrap();
    let snapshot = serde_json::json!({
        "version": 1, "width_pt": 150., "height_pt": 150., "pages": [[0., 0.]],
        "primitives": [
            {"kind": "path", "transform": [2., 0., 0., 2., -100., -100.],
                "commands": [[0., 0., 0.], [1., 200., 0.], [1., 200., 200.], [1., 0., 200.], [4.]],
                "fill": [255, 0, 0, 255], "clips": [{"transform": [1., 0., 0.25, 1., 0., 0.],
                    "commands": [[0., 20., 20.], [1., 160., 20.], [1., 160., 140.], [1., 20., 140.], [4.]]}]},
            {"kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
                "commands": [[0., 180., 180.], [1., 195., 180.], [1., 195., 195.], [1., 180., 195.], [4.]],
                "fill": [0, 0, 255, 255]}
        ]
    });
    let bytes = metafile(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
    for image in [
        replay_metafile_plus(&bytes, 400, 400),
        replay_metafile(&bytes, 400, 400),
    ] {
        let at = |x: usize, y: usize| &image[(y * 400 + x) * 4..(y * 400 + x) * 4 + 3];
        assert_eq!(
            at(200, 120),
            [0, 0, 255],
            "Complete transformed content must paint inside its affine clip"
        );
        assert_eq!(
            at(40, 200),
            [230; 3],
            "Affine clipping leaked into its bounding-box corner"
        );
        assert_eq!(
            at(370, 370),
            [255, 0, 0],
            "A cell's clip leaked into the next drawing item"
        );
    }
}

fn office_size_mm(emf: &[u8]) -> [f64; 2] {
    let int = |i| u32::from_le_bytes(emf[i..i + 4].try_into().unwrap());
    let header_size = int(4) as usize;
    [0, 4].map(|axis| {
        let frame_mm = (int(32 + axis) as i32 - int(24 + axis) as i32) as f64 / 100.;
        let pixels_per_mm = int(72 + axis) as f64 / int(80 + axis) as f64;
        frame_mm * pixels_per_mm / (int(header_size + 36 + axis) as f64 / 25.4)
    })
}

#[test]
fn office_sizes_the_reported_previews_like_powerpoint() {
    // Previews PowerPoint stored on a 150% display in #1123 before and after
    // an unchanged edit/save.
    let pasted = &include_bytes!("../../../../tests/fixtures/office-preview-1123/pasted.emf")[..];
    let edited = &include_bytes!("../../../../tests/fixtures/office-preview-1123/edited.emf")[..];
    for (bytes, expected) in [(pasted, [591424., 737235.]), (edited, [887136., 1105852.])] {
        for (mm, emu) in office_size_mm(bytes).into_iter().zip(expected) {
            assert!(
                (mm * 36000. - emu).abs() <= 2.,
                "Office size differs from PowerPoint: {} EMU, expected {emu} EMU",
                mm * 36000.
            );
        }
    }
    // Inclusive right/bottom ink coordinates shrink to 2/3 after editing.
    for offset in [16, 20] {
        let pasted_ink = i32::from_le_bytes(pasted[offset..offset + 4].try_into().unwrap()) + 1;
        let edited_ink = i32::from_le_bytes(edited[offset..offset + 4].try_into().unwrap()) + 1;
        assert!((edited_ink as f64 - pasted_ink as f64 * 2. / 3.).abs() <= 1.);
    }
}

fn spectrum_bounds(image: &image::RgbaImage) -> [u32; 4] {
    image
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[2] > 150 && p.0[0] < 80)
        .fold(
            [u32::MAX, u32::MAX, 0, 0],
            |[lo_x, lo_y, hi_x, hi_y], (x, y, _)| {
                [lo_x.min(x), lo_y.min(y), hi_x.max(x), hi_y.max(y)]
            },
        )
}

#[test]
fn imported_spectrum_preview_and_reexport_keep_frame_colors_and_vectors() {
    let _guard = METAFILE_TEST.lock().unwrap();
    for source in [
        &include_bytes!("../../../../tests/fixtures/emf-import/controlled-spectrum.emf")[..],
        &include_bytes!("../../../../tests/fixtures/emf-import/controlled-spectrum-shifted.emf")[..],
    ] {
        assert_imported_spectrum(source);
    }
}

fn assert_imported_spectrum(source: &[u8]) {
    let dimensions = reshiki_metafile::validate(source).unwrap();
    assert!((dimensions.width_pt * 25.4 / 72. - 100.).abs() < 0.001);
    assert!((dimensions.height_pt * 25.4 / 72. - 60.).abs() < 0.001);
    let preview = import_metafile(source).unwrap();
    let image = image::load_from_memory(&preview).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (4724, 2834));
    let blue_bounds = spectrum_bounds(&image);
    // Independent Windows System.Drawing playback of these exact original
    // sources has blue bounds (894,609)..(4114,2218) at this preview size.
    // Drawing coordinates and physical-frame origins differ in the shifted
    // source; fitting either must preserve this observed artwork placement.
    for (actual, expected) in [
        (blue_bounds[0], 894.),
        (blue_bounds[1], 609.),
        (blue_bounds[2], 4114.),
        (blue_bounds[3], 2218.),
    ] {
        assert!(
            (actual as f64 - expected).abs() < 12.,
            "misplaced spectrum at {actual}/{expected}"
        );
    }
    assert!(
        image
            .pixels()
            .filter(|p| p.0[2] > 150 && p.0[0] < 80)
            .count()
            > 1_000,
        "blue vector spectrum disappeared"
    );
    assert!(
        image.pixels().filter(|p| p.0 == [255, 0, 0, 255]).count() > 1_000,
        "red raster inset disappeared"
    );
    assert!(
        image.pixels().filter(|p| p.0 == [50, 205, 50, 255]).count() > 1_000,
        "green raster inset disappeared"
    );
    let snapshot = serde_json::json!({
        "version": 1, "width_pt": dimensions.width_pt, "height_pt": dimensions.height_pt,
        "pages": [[0., 0.]],
        "primitives": [{"kind": "metafile", "transform": [1., 0., 0., 1., 0., 0.],
            "width": dimensions.width_pt * 4. / 3., "height": dimensions.height_pt * 4. / 3.,
            "data": STANDARD.encode(source)}]
    });
    let exported = metafile(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let size = reshiki_metafile::validate(&exported).unwrap();
    assert!((size.width_pt - dimensions.width_pt).abs() < 0.03);
    assert!((size.height_pt - dimensions.height_pt).abs() < 0.03);
    // MS-EMFPLUS 2.2.1.4 / 2.2.2.27: an Image object of type Metafile
    // preserves vectors. Expanded GDI paths are also a valid vector result.
    let (mut offset, mut paths, mut nested) = (0, 0, false);
    while offset < exported.len() {
        let int = |i| u32::from_le_bytes(exported[i..i + 4].try_into().unwrap());
        let (kind, record_size) = (int(offset), int(offset + 4) as usize);
        if [3, 8, 59, 86, 87, 91].contains(&kind) {
            paths += 1;
        }
        if kind == 70 && record_size >= 16 && int(offset + 12) == 0x2b464d45 {
            let end = offset + 12 + int(offset + 8) as usize;
            let mut plus = offset + 16;
            while plus < end {
                let type_flags = int(plus);
                let plus_size = int(plus + 4) as usize;
                if type_flags & 0xffff == 0x4008
                    && type_flags >> 24 & 0x7f == 5
                    && plus_size >= 28
                    && int(plus + 16) == 2
                {
                    nested = true;
                }
                plus += plus_size;
            }
        }
        offset += record_size;
    }
    assert!(
        nested || paths >= 24,
        "spectrum vectors became a single raster preview"
    );
    let replay = import_metafile(&exported).unwrap();
    let replay = image::load_from_memory(&replay).unwrap().to_rgba8();
    assert!(
        replay
            .pixels()
            .filter(|p| p.0[2] > 150 && p.0[0] < 80)
            .count()
            > 1_000
    );
    for (actual, expected) in spectrum_bounds(&replay).into_iter().zip(blue_bounds) {
        assert!(
            actual.abs_diff(expected) < 24,
            "reexport misplaced spectrum"
        );
    }
    let (css_width, css_height) = (
        dimensions.width_pt * 4. / 3.,
        dimensions.height_pt * 4. / 3.,
    );
    for (transform, rotated, expected) in [
        (
            [-1., 0., 0., 1., css_width, 0.],
            false,
            [
                4723 - blue_bounds[2],
                blue_bounds[1],
                4723 - blue_bounds[0],
                blue_bounds[3],
            ],
        ),
        (
            [0., 1., -1., 0., css_height, 0.],
            true,
            [
                2833 - blue_bounds[3],
                blue_bounds[0],
                2833 - blue_bounds[1],
                blue_bounds[2],
            ],
        ),
    ] {
        let mut transformed = snapshot.clone();
        transformed["primitives"][0]["transform"] = serde_json::json!(transform);
        if rotated {
            transformed["width_pt"] = serde_json::json!(dimensions.height_pt);
            transformed["height_pt"] = serde_json::json!(dimensions.width_pt);
        }
        let bytes = metafile(&serde_json::to_vec(&transformed).unwrap()).unwrap();
        let preview = import_metafile(&bytes).unwrap();
        let preview = image::load_from_memory(&preview).unwrap().to_rgba8();
        assert_eq!(
            preview.dimensions(),
            if rotated { (2834, 4724) } else { (4724, 2834) }
        );
        for (actual, expected) in spectrum_bounds(&preview).into_iter().zip(expected) {
            assert!(
                actual.abs_diff(expected) < 24,
                "transformed EMF misplaced spectrum"
            );
        }
    }
}

#[test]
fn office_metafile_keeps_vectors_transparency_and_physical_size() {
    let _guard = METAFILE_TEST.lock().unwrap();
    assert_metafile_background(false);
}

#[test]
fn file_metafile_keeps_vector_background_and_physical_size() {
    let _guard = METAFILE_TEST.lock().unwrap();
    assert_metafile_background(true);
}

#[test]
fn metafile_intrinsic_size_matches_physical_points() {
    let _guard = METAFILE_TEST.lock().unwrap();
    for (width, height) in [(75.3, 39.7), (0.75, 0.75), (720., 1080.)] {
        let (right, bottom) = (width * 4. / 3., height * 4. / 3.);
        let snapshot = serde_json::json!({
            "version": 1, "width_pt": width, "height_pt": height,
            "pages": [[0., 0.]],
            "primitives": [{"kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
                "commands": [[0., 0., 0.], [1., right, 0.], [1., right, bottom], [1., 0., bottom], [4.]],
                "fill": [255, 255, 255, 255]}]
        });
        let bytes = metafile(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
        for (actual, expected) in office_size_mm(&bytes)
            .into_iter()
            .zip([width as f64 * 25.4 / 72., height as f64 * 25.4 / 72.])
        {
            assert!(
                (actual - expected).abs() <= 0.021,
                "Office size differs from physical size: {actual} mm, expected {expected} mm"
            );
        }
        let _runtime = GdiPlus::new().unwrap();
        // Read the file through GDI+ as well as checking Office's header-based size.
        unsafe {
            let handle = SetEnhMetaFileBits(&bytes);
            assert!(!handle.is_invalid());
            let mut image = Metafile::default();
            check(gp::GdipCreateMetafileFromEmf(handle, true, &mut image.0)).unwrap();
            let (mut pixel_width, mut pixel_height, mut dpi_x, mut dpi_y) = (0, 0, 0., 0.);
            check(gp::GdipGetImageWidth(image.0.cast(), &mut pixel_width)).unwrap();
            check(gp::GdipGetImageHeight(image.0.cast(), &mut pixel_height)).unwrap();
            check(gp::GdipGetImageHorizontalResolution(
                image.0.cast(),
                &mut dpi_x,
            ))
            .unwrap();
            check(gp::GdipGetImageVerticalResolution(
                image.0.cast(),
                &mut dpi_y,
            ))
            .unwrap();
            for (pixels, dpi, points) in
                [(pixel_width, dpi_x, width), (pixel_height, dpi_y, height)]
            {
                assert!((dpi - METAFILE_DPI).abs() < 0.01);
                assert!(
                    (pixels as f32 * 25.4 / dpi - points * 25.4 / 72.).abs() <= 0.021,
                    "intrinsic extent differs from physical size: {pixels}px at {dpi}dpi, expected {points}pt"
                );
            }
        }
        let int = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let plus_header = int(4) as usize;
        assert_eq!(int(plus_header + 36), METAFILE_DPI as u32);
        assert_eq!(int(plus_header + 40), METAFILE_DPI as u32);
        for axis in [0, 4] {
            let bounds = (int(16 + axis) as i32 - int(8 + axis) as i32 + 1) as f64;
            let frame_mm = (int(32 + axis) as i32 - int(24 + axis) as i32) as f64 / 100.;
            let frame = frame_mm * int(72 + axis) as f64 / int(80 + axis) as f64;
            assert!(
                (bounds - frame).abs() <= 2.,
                "GDI ink does not fill the frame: {bounds} units, expected {frame} units"
            );
        }
    }
}

#[test]
fn metafile_ignores_the_recording_thread_dpi_awareness() {
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DPI_AWARENESS_CONTEXT_UNAWARE, SetThreadDpiAwarenessContext,
    };

    let _guard = METAFILE_TEST.lock().unwrap();
    struct ThreadDpiAwareness(DPI_AWARENESS_CONTEXT);
    impl Drop for ThreadDpiAwareness {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }

    let snapshot = serde_json::to_vec(&serde_json::json!({
        "version": 1, "width_pt": 75., "height_pt": 150., "pages": [[0., 0.]],
        "primitives": [{"kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
            "commands": [[0., 0., 0.], [1., 100., 0.], [1., 100., 200.], [1., 0., 200.], [4.]],
            "fill": [255, 255, 255, 255]}]
    }))
    .unwrap();
    let record = |context| {
        let previous = unsafe { SetThreadDpiAwarenessContext(context) };
        assert!(!previous.0.is_null(), "could not set thread DPI awareness");
        let _restore = ThreadDpiAwareness(previous);
        metafile(&snapshot).unwrap()
    };
    // Model the per-monitor-aware editor versus a DPI-unaware OLE server. They
    // only see different metrics above 100% scaling, so this regression test
    // can only fail on a scaled display.
    let unaware = record(DPI_AWARENESS_CONTEXT_UNAWARE);
    let aware = record(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    assert_eq!(office_size_mm(&unaware), office_size_mm(&aware));
    assert_eq!(
        &unaware[8..24],
        &aware[8..24],
        "GDI bounds depend on DPI awareness"
    );
}

fn assert_metafile_background(opaque: bool) {
    let mut snapshot = serde_json::json!({
        "version": 1, "width_pt": 75., "height_pt": 150., "pages": [[0., 0.]],
        "primitives": [{"kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
            "commands": [[0., 10., 20.], [1., 90., 20.], [1., 10., 180.], [4.]],
            "fill": [20, 150, 220, 255]}]
    });
    if opaque {
        snapshot["primitives"].as_array_mut().unwrap().insert(
            0,
            serde_json::json!({
                "kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
                "commands": [[0., 0., 0.], [1., 100., 0.], [1., 100., 200.], [1., 0., 200.], [4.]],
                "fill": [40, 50, 60, 255]
            }),
        );
    }
    let snapshot = serde_json::to_vec(&snapshot).unwrap();
    let bytes = metafile(&snapshot).unwrap();
    let int = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    assert!(
        (int(32) as i32 - 2646).abs() <= 1,
        "incorrect physical width"
    );
    assert!(
        (int(36) as i32 - 5292).abs() <= 1,
        "incorrect physical height"
    );
    let mut offset = 0;
    let mut paths = 0;
    while offset < bytes.len() {
        let (kind, size) = (int(offset), int(offset + 4) as usize);
        assert!(size >= 8 && offset + size <= bytes.len());
        if [3, 8, 59, 86, 91].contains(&kind) {
            paths += 1;
        } // Path or polygon in the GDI fallback.
        assert!(
            ![77, 80, 81, 114, 116].contains(&kind),
            "drawing became a raster"
        );
        if kind == 76 {
            // EMR_BITBLT may delimit the dual EMF, without pixels.
            assert_eq!(int(offset + 84), 0);
            assert_eq!(int(offset + 92), 0);
        }
        offset += size;
    }
    assert!(paths > 0, "missing vector path");
    // Exercise the same GDI fallback used by OLE's presentation cache at a
    // much larger size. Only file exports paint their canvas background.
    let result = replay_metafile(&bytes, 800, 1600);
    assert!(reshiki_metafile::drawing(&bytes).is_none());
    let editable = reshiki_metafile::embed_drawing(bytes.clone(), b"RSKD\x01").unwrap();
    assert_eq!(office_size_mm(&editable), office_size_mm(&bytes));
    assert_eq!(replay_metafile(&editable, 800, 1600), result);
    assert_eq!(
        replay_metafile_plus(&editable, 80, 160),
        replay_metafile_plus(&bytes, 80, 160)
    );
    let at = |x: usize, y: usize| &result[(y * 800 + x) * 4..(y * 800 + x) * 4 + 3];
    assert_eq!(
        at(760, 1520),
        if opaque { [60, 50, 40] } else { [230; 3] },
        "incorrect metafile background"
    );
    assert_eq!(at(680, 200), [220, 150, 20], "wrong horizontal scale");
    assert_eq!(at(100, 1360), [220, 150, 20], "wrong vertical scale");
}

#[test]
fn file_metafile_replays_raster_alpha_on_canvas_background() {
    let _guard = METAFILE_TEST.lock().unwrap();
    let mut png = Vec::new();
    {
        let pixels: Vec<u8> = (0..64 * 32)
            .flat_map(|i| {
                if i % 64 < 32 {
                    [255, 0, 0, 128]
                } else {
                    [0, 255, 0, 255]
                }
            })
            .collect();
        let mut encoder = png::Encoder::new(&mut png, 64, 32);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    for background in [[255, 255, 255, 255], [0, 0, 0, 255]] {
        let snapshot = serde_json::json!({
            "version": 1, "width_pt": 75., "height_pt": 37.5, "pages": [[0., 0.]],
            "primitives": [
                {"kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
                 "commands": [[0., 0., 0.], [1., 100., 0.], [1., 100., 50.], [1., 0., 50.], [4.]],
                 "fill": background},
                {"kind": "image", "transform": [1., 0., 0., 1., 20., 10.],
                 "width": 60., "height": 30., "data": STANDARD.encode(&png)}
            ]
        });
        let bytes = metafile(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
        let result = replay_metafile(&bytes, 800, 400);
        let at = |x: usize, y: usize| &result[(y * 800 + x) * 4..(y * 800 + x) * 4 + 3];
        assert_eq!(at(40, 40), [background[2], background[1], background[0]]);
        assert_eq!(at(520, 200), [0, 255, 0], "opaque raster placement");
        // GDI+'s existing legacy GDI records omit raster alpha. EMF+
        // readers, including tested Word/PowerPoint, retain it.
        let plus = replay_metafile_plus(&bytes, 800, 400);
        let at = |x: usize, y: usize| &plus[(y * 800 + x) * 4..(y * 800 + x) * 4 + 3];
        assert_eq!(at(40, 40), [background[2], background[1], background[0]]);
        assert_eq!(at(520, 200), [0, 255, 0], "EMF+ raster placement");
        let expected = if background[0] == 255 {
            [127, 127, 255]
        } else {
            [0, 0, 128]
        };
        for (&actual, expected) in at(280, 200).iter().zip(expected) {
            assert!(
                (i32::from(actual) - expected).abs() <= 1,
                "raster alpha changed: actual {:?}, expected {:?}, background {:?}",
                at(280, 200),
                expected,
                background
            );
        }
    }
}

fn replay_metafile_plus(bytes: &[u8], width: usize, height: usize) -> Vec<u8> {
    let _runtime = GdiPlus::new().unwrap();
    let mut pixels = vec![230; width * height * 4];
    unsafe {
        let emf = SetEnhMetaFileBits(bytes);
        assert!(!emf.is_invalid());
        let mut image = Metafile::default();
        check(gp::GdipCreateMetafileFromEmf(emf, true, &mut image.0)).unwrap();
        let mut bitmap = Bitmap::default();
        check(gp::GdipCreateBitmapFromScan0(
            width as i32,
            height as i32,
            width as i32 * 4,
            ARGB32,
            Some(pixels.as_mut_ptr()),
            &mut bitmap.0,
        ))
        .unwrap();
        let mut graphics = Graphics::default();
        check(gp::GdipGetImageGraphicsContext(
            bitmap.0.cast(),
            &mut graphics.0,
        ))
        .unwrap();
        check(gp::GdipSetPageUnit(graphics.0, gp::UnitPixel)).unwrap();
        check(gp::GdipDrawImageRect(
            graphics.0,
            image.0.cast(),
            0.,
            0.,
            width as f32,
            height as f32,
        ))
        .unwrap();
        check(gp::GdipFlush(graphics.0, gp::FlushIntentionSync)).unwrap();
    }
    pixels
}

fn replay_metafile(bytes: &[u8], width: usize, height: usize) -> Vec<u8> {
    unsafe {
        let emf = SetEnhMetaFileBits(bytes);
        assert!(!emf.is_invalid());
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, None, 0).unwrap();
        let old = SelectObject(dc, bitmap);
        std::slice::from_raw_parts_mut(pixels.cast::<u8>(), width * height * 4).fill(230);
        let played = PlayEnhMetaFile(
            dc,
            emf,
            &RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            },
        );
        let _ = GdiFlush();
        let result = std::slice::from_raw_parts(pixels.cast::<u8>(), width * height * 4).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(dc);
        let _ = DeleteEnhMetaFile(emf);
        assert!(played.as_bool());
        result
    }
}

#[test]
fn office_bonds_keep_their_color_at_small_sizes_and_their_original_emf_plus_ink() {
    let _guard = METAFILE_TEST.lock().unwrap();
    // Drawing commands use CSS pixels (0.75 pt). This reproduces the
    // 253-unit pen at 1/16 of a 2540 DPI recording unit, about 0.448 pt,
    // in a 13.05 x 12.73 mm frame. Both segments share the pen.
    let snapshot = serde_json::json!({
        "version": 1, "width_pt": 1305. * 72. / 2540., "height_pt": 1273. * 72. / 2540.,
        "pages": [[0., 0.]], "primitives": [{
            "kind": "path", "transform": [1., 0., 0., 1., 0., 0.],
            "commands": [[0., 5., 29.], [1., 20., 19.], [1., 35., 29.]],
            "stroke": {"color": [12, 34, 56, 255], "width": 253. * 96. / (16. * 2540.), "cap": "butt",
                "join": "miter", "miter": 4., "dash_offset": 0.}
        }]
    });
    let data = serde_json::to_vec(&snapshot).unwrap();
    let original = metafile(&data).unwrap();
    let office = office_metafile(&data).unwrap();
    reshiki_metafile::validate(&office).unwrap();
    let records = |b: &[u8]| u32::from_le_bytes(b[52..56].try_into().unwrap());
    assert_eq!(records(&office), records(&original) + 5);
    assert_eq!(office_size_mm(&office), office_size_mm(&original));
    for (w, h) in [(49, 48), (50, 49), (74, 72)] {
        let pixels = replay_metafile(&office, w, h);
        for x in [0.25, 0.56] {
            let x = (x * w as f32) as usize;
            assert!(
                pixels
                    .chunks_exact(w * 4)
                    .any(|row| row[x * 4..x * 4 + 3] == [56, 34, 12]),
                "missing bond at {x} in {w}x{h}"
            );
        }
        assert_eq!(
            replay_metafile_plus(&office, w, h),
            replay_metafile_plus(&original, w, h)
        );
    }
    // GDI records the ring as a polygon and the chain as a polyline.
    // At 49 x 48 the unprotected ring loses both sets of diagonal edges.
    let mut mixed = snapshot;
    let mut ring = mixed["primitives"][0].clone();
    ring["commands"] = serde_json::json!([
        [0., 20., 2.],
        [1., 25., 5.],
        [1., 25., 11.],
        [1., 20., 14.],
        [1., 15., 11.],
        [1., 15., 5.],
        [4.]
    ]);
    mixed["primitives"].as_array_mut().unwrap().push(ring);
    let mixed = serde_json::to_vec(&mixed).unwrap();
    let before = metafile(&mixed).unwrap();
    let after = office_metafile(&mixed).unwrap();
    assert_eq!(records(&after), records(&before) + 10);
    assert_eq!(
        replay_metafile_plus(&after, 49, 48),
        replay_metafile_plus(&before, 49, 48)
    );
    let pixels = replay_metafile(&after, 49, 48);
    let (rows, _) = pixels.as_chunks::<{ 49 * 4 }>();
    for (x, band) in [(20, 0..8), (20, 9..17), (12, 18..34), (27, 18..34)] {
        assert!(
            rows[band]
                .iter()
                .any(|row| row[x * 4..x * 4 + 3] == [56, 34, 12]),
            "missing bond at column {x}"
        );
    }
    assert_eq!(&rows[8][80..83], &[230; 3], "the ring must stay hollow");

    let mut parsed = parse(&data).unwrap();
    parsed.primitives[0].stroke.as_mut().unwrap().dashes = Some(vec![1., 1.]);
    assert!(office_lines::underlay(&parsed, &original).is_none());
    parsed.primitives[0].stroke.as_mut().unwrap().dashes = None;
    parsed.primitives[0].stroke.as_mut().unwrap().color[3] = 128;
    assert!(office_lines::underlay(&parsed, &original).is_none());
}
