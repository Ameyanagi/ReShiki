use super::*;
use std::mem::{align_of, offset_of, size_of};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

#[test]
fn object_descriptor_header_matches_windows_abi() {
    assert_eq!(size_of::<OBJECTDESCRIPTOR>(), 52);
    assert_eq!(align_of::<OBJECTDESCRIPTOR>(), 4);
    assert_eq!(
        [
            offset_of!(OBJECTDESCRIPTOR, cbSize),
            offset_of!(OBJECTDESCRIPTOR, clsid),
            offset_of!(OBJECTDESCRIPTOR, dwDrawAspect),
            offset_of!(OBJECTDESCRIPTOR, sizel),
            offset_of!(OBJECTDESCRIPTOR, pointl),
            offset_of!(OBJECTDESCRIPTOR, dwStatus),
            offset_of!(OBJECTDESCRIPTOR, dwFullUserTypeName),
            offset_of!(OBJECTDESCRIPTOR, dwSrcOfCopy),
        ],
        [0, 4, 20, 24, 32, 40, 44, 48]
    );
    assert_eq!(size_of::<GUID>(), 16);
    assert_eq!(align_of::<GUID>(), 4);
    assert_eq!(
        [
            offset_of!(GUID, data1),
            offset_of!(GUID, data2),
            offset_of!(GUID, data3),
            offset_of!(GUID, data4),
        ],
        [0, 4, 6, 8]
    );
    assert_eq!((size_of::<SIZE>(), align_of::<SIZE>()), (8, 4));
    assert_eq!((offset_of!(SIZE, cx), offset_of!(SIZE, cy)), (0, 4));
    assert_eq!((size_of::<POINTL>(), align_of::<POINTL>()), (8, 4));
    assert_eq!((offset_of!(POINTL, x), offset_of!(POINTL, y)), (0, 4));
}

#[test]
fn object_descriptor_header_preserves_field_order_and_signed_values() {
    // Distinct field bytes expose swaps and omissions independently of the
    // production metadata; signed geometry must retain its exact bit pattern.
    let descriptor = OBJECTDESCRIPTOR {
        cbSize: 0x04030201,
        clsid: GUID::from_values(0x08070605, 0x0a09, 0x0c0b, [13, 14, 15, 16, 17, 18, 19, 20]),
        dwDrawAspect: 0x18171615,
        sizel: SIZE {
            cx: i32::MIN,
            cy: -1,
        },
        pointl: POINTL { x: -2, y: i32::MAX },
        dwStatus: 0x2c2b2a29,
        dwFullUserTypeName: 0x302f2e2d,
        dwSrcOfCopy: 0x34333231,
    };
    let expected: [u8; 52] = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 0,
        0, 0, 128, 255, 255, 255, 255, 254, 255, 255, 255, 255, 255, 255, 127, 41, 42, 43, 44, 45,
        46, 47, 48, 49, 50, 51, 52,
    ];
    assert_eq!(descriptor_header_bytes(&descriptor), expected);
}

#[test]
fn object_descriptor_getdata_returns_expected_clipboard_bytes() {
    let _apartment = Apartment::new().unwrap();
    let data: IDataObject = super::super::object::ClipboardObject {
        drawing: Drawing {
            extent: SIZE { cx: 2540, cy: 1270 },
            ..Drawing::default()
        },
        formats: BTreeMap::new(),
    }
    .into();
    let id = clipboard::format("Object Descriptor").unwrap();
    let format = format_etc(id, TYMED_HGLOBAL);
    // SAFETY: The local IDataObject and complete FORMATETC remain live on
    // this STA. GetData transfers the returned medium to our release guard.
    assert_eq!(unsafe { data.QueryGetData(&format) }, S_OK);
    let medium = Medium(unsafe { data.GetData(&format) }.unwrap());
    assert_eq!(medium.0.tymed, TYMED_HGLOBAL.0 as u32);
    assert!(medium.0.pUnkForRelease.is_none());

    // Independent wire fixture: 52-byte header, our COM GUID, 25.4 × 12.7 mm
    // extent, and 16 UTF-16LE code units including the label's terminal NUL.
    // Both the full user type name and copy source point at this label.
    let expected: [u8; 84] = [
        0x54, 0, 0, 0, 0x7e, 0x2b, 0xac, 0x3b, 0xa2, 0x73, 0x3a, 0x4f, 0x9c, 0xe7, 0x5e, 0x9b,
        0x43, 0x8c, 0x59, 0xb4, 1, 0, 0, 0, 0xec, 9, 0, 0, 0xf6, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0x10, 0, 0, 0, 0x34, 0, 0, 0, 0x34, 0, 0, 0, b'R', 0, b'e', 0, b'S', 0, b'h', 0, b'i', 0,
        b'k', 0, b'i', 0, b' ', 0, b'd', 0, b'r', 0, b'a', 0, b'w', 0, b'i', 0, b'n', 0, b'g', 0,
        0, 0,
    ];
    let bytes = {
        struct Unlock(HGLOBAL);
        impl Drop for Unlock {
            fn drop(&mut self) {
                // SAFETY: This guard owns one successful lock and drops
                // before the surrounding Medium releases the allocation.
                unsafe {
                    let _ = GlobalUnlock(self.0);
                }
            }
        }

        // SAFETY: The checked medium tag selects hGlobal. Medium retains
        // ownership until after this block has copied and unlocked its data.
        let memory = unsafe { medium.0.u.hGlobal };
        // GlobalSize may include allocation rounding beyond cbSize.
        assert!(unsafe { GlobalSize(memory) } >= expected.len());
        // SAFETY: memory is the live allocation owned by Medium.
        let pointer = unsafe { GlobalLock(memory) };
        assert!(!pointer.is_null());
        let _unlock = Unlock(memory);
        // SAFETY: The allocation is locked, and GlobalSize bounds this
        // byte range. Copying finishes before the lock and owner drop.
        unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), expected.len()) }.to_vec()
    };
    assert_eq!(bytes, expected);
    let source_offset = u32::from_le_bytes(bytes[48..52].try_into().unwrap()) as usize;
    let source: Vec<_> = bytes[source_offset..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&unit| u16::from_le_bytes(unit))
        .take_while(|&unit| unit != 0)
        .collect();
    assert_eq!(String::from_utf16(&source).unwrap(), "ReShiki drawing");
    // SAFETY: The same live object and valid structure are used on this STA;
    // the unsupported medium must be rejected before allocating any output.
    assert_eq!(
        unsafe { data.QueryGetData(&format_etc(id, TYMED_ISTORAGE)) },
        DV_E_FORMATETC
    );
}

const TEST_DRAWING: &[u8] = br#"{"version":15,"atoms":[],"bonds":[]}"#;
const BANDS: [[u8; 4]; 4] = [
    [255, 0, 0, 255],
    [0, 255, 0, 255],
    [0, 0, 255, 255],
    [255, 255, 0, 255],
];

fn banded_png() -> Vec<u8> {
    let pixels = image::RgbaImage::from_fn(160, 80, |x, _| image::Rgba(BANDS[(x / 40) as usize]));
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 160, 80);
    encoder.set_color(png::ColorType::Rgba);
    // 160 dpi, so the complete image is 25.4 × 12.7 mm.
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: 6299,
        yppu: 6299,
        unit: png::Unit::Meter,
    }));
    encoder
        .write_header()
        .unwrap()
        .write_image_data(pixels.as_raw())
        .unwrap();
    bytes
}

#[test]
fn png_fallback_fills_the_physical_frame_at_both_recording_awareness_levels() {
    struct RestoreDpi(DPI_AWARENESS_CONTEXT);
    impl Drop for RestoreDpi {
        fn drop(&mut self) {
            // SAFETY: Restore the previous context on this same test thread.
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }

    let _apartment = Apartment::new().unwrap();
    let png = banded_png();
    for context in [
        DPI_AWARENESS_CONTEXT_UNAWARE,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    ] {
        let drawing = {
            // SAFETY: This changes only the calling thread for the recording.
            let previous = unsafe { SetThreadDpiAwarenessContext(context) };
            assert!(!previous.0.is_null());
            let _restore = RestoreDpi(previous);
            Drawing::new(TEST_DRAWING.to_vec(), png.clone(), None).unwrap()
        };
        assert_eq!((drawing.extent.cx, drawing.extent.cy), (2540, 1270));
        let medium = Medium(drawing.metafile().unwrap());
        // SAFETY: Drawing::metafile returns TYMED_ENHMF. The medium owns
        // the handle for every replay below.
        let emf = unsafe { medium.0.u.hEnhMetaFile };
        // For a one-inch frame the target width in pixels is the playback
        // DPI. Exercise both 100% and 150% and the original source size,
        // even on a machine with a single unscaled monitor.
        for dpi in [96, 144, 160] {
            let frame = RECT {
                left: 0,
                top: 0,
                right: dpi,
                bottom: dpi / 2,
            };
            let blank = image::RgbaImage::new(dpi as u32, (dpi / 2) as u32);
            let target = PreviewBitmap::new(&blank).unwrap();
            // SAFETY: The target owns the selected black 32-bit DIB and its DC.
            assert!(unsafe { PlayEnhMetaFile(target.dc, emf, &frame) }.as_bool());
            let mut unpainted = 0;
            let mut correct = [0; 4];
            for y in 0..frame.bottom {
                for x in 0..frame.right {
                    // SAFETY: These coordinates are inside the live memory DC.
                    let color = unsafe { GetPixel(target.dc, x, y) }.0;
                    assert_ne!(color, CLR_INVALID);
                    unpainted += i32::from(color == 0);
                    let band = (x * 4 / dpi) as usize;
                    let [r, g, b, _] = BANDS[band];
                    correct[band] += i32::from(color == u32::from_le_bytes([r, g, b, 0]));
                }
            }
            // All four bands are opaque and nonblack. Allow color rounding
            // at the three transitions, but no exposed background.
            assert_eq!(
                unpainted, 0,
                "{context:?}, {dpi} dpi, band counts {correct:?}"
            );
            let area = frame.right * frame.bottom / 4;
            assert!(
                correct.iter().all(|n| n * 100 >= area * 90),
                "{context:?}, {dpi} dpi: expected four equal bands, got {correct:?}"
            );
        }

        // Also catch a display-dependent recording on a monitor where its
        // rounding happens to fill the output. One device unit is 0.01 mm.
        let int = |i: usize| u32::from_le_bytes(drawing.emf[i..i + 4].try_into().unwrap());
        assert_eq!([int(24), int(28), int(32), int(36)], [0, 0, 2540, 1270]);
        for axis in [0, 4] {
            assert!(int(80 + axis) > 0);
            assert_eq!(int(72 + axis), int(80 + axis) * 100);
            if int(4) >= 108 {
                assert_eq!(int(100 + axis), int(72 + axis) * 10);
            }
        }
    }
}

#[test]
fn supplied_office_vector_preview_keeps_its_original_bytes() {
    // A real PowerPoint preview from a 150% display has its own device
    // metrics. Normalizing a newly recorded fallback must not rewrite it.
    let vector = include_bytes!("../../../../../tests/fixtures/office-preview-1123/pasted.emf");
    let drawing = Drawing::new(TEST_DRAWING.to_vec(), banded_png(), Some(vector.to_vec())).unwrap();
    assert_eq!(drawing.emf.as_slice(), vector.as_slice());
}

#[test]
fn compound_storage_retains_drawing_and_offline_presentation() {
    let _apartment = Apartment::new().unwrap();
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 40, 20);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_pixel_dims(Some(png::PixelDimensions {
        xppu: 11811,
        yppu: 11811,
        unit: png::Unit::Meter,
    }));
    let mut pixels = vec![0; 40 * 20 * 4];
    for row in pixels.as_chunks_mut::<160>().0.iter_mut() {
        for pixel in row[10 * 4..20 * 4].as_chunks_mut::<4>().0.iter_mut() {
            pixel.copy_from_slice(&[255, 0, 0, 128]);
        }
        for pixel in row[20 * 4..].as_chunks_mut::<4>().0.iter_mut() {
            pixel.copy_from_slice(&[20, 150, 220, 255]);
        }
    }
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    let drawing = Drawing::new(
        br#"{"version":15,"atoms":[],"bonds":[]}"#.to_vec(),
        png,
        None,
    )
    .unwrap();
    assert!((drawing.extent.cx - 338).abs() <= 1);
    let storage = drawing.storage().unwrap();
    assert_eq!(unsafe { ReadClassStg(&storage) }.unwrap(), CLSID);
    let restored = Drawing::load(&storage).unwrap();
    assert_eq!(restored.document, drawing.document);
    assert_eq!(restored.png, drawing.png);
    assert_eq!(restored.emf, drawing.emf);
    // Documents made before vector previews did not store this stream.
    // Their original PNG remains a supported fallback.
    unsafe { storage.DestroyElement(w!("ReShiki.Metafile")) }.unwrap();
    let legacy = Drawing::load(&storage).unwrap();
    assert_eq!(legacy.document, drawing.document);
    assert!(!legacy.emf.is_empty());
    // The default handler can display the saved preview without launching
    // ReShiki; this is what a reopened Office document initially uses.
    let cache: IOleCache = unsafe { CreateDataCache(None, &CLSID) }.unwrap();
    unsafe { cache.cast::<IPersistStorage>().unwrap().Load(&storage) }.unwrap();
    let data: IDataObject = cache.cast().unwrap();
    let medium = Medium(unsafe { data.GetData(&format_etc(14, TYMED_ENHMF)) }.unwrap());
    assert_eq!(medium.0.tymed, TYMED_ENHMF.0 as u32);
    assert!(unsafe { GetEnhMetaFileBits(medium.0.u.hEnhMetaFile, None) } > 100);
    // Play the cached image at its physical extent. A missing map-mode
    // transform crops away the colored right half of a high-DPI image.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 160,
                biHeight: -80,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, None, 0).unwrap();
        let old = SelectObject(dc, bitmap);
        for pixel in std::slice::from_raw_parts_mut(pixels.cast::<u8>(), 160 * 80 * 4)
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
        {
            pixel.copy_from_slice(&[40, 200, 60, 255]);
        }
        assert!(
            PlayEnhMetaFile(
                dc,
                medium.0.u.hEnhMetaFile,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 160,
                    bottom: 80
                }
            )
            .as_bool()
        );
        let _ = GdiFlush();
        let result = std::slice::from_raw_parts(pixels.cast::<u8>(), 160 * 80 * 4);
        let colored = result
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200 && p[1] > 120 && p[1] < 180 && p[2] < 50)
            .count();
        let at = |x: usize| &result[(40 * 160 + x) * 4..(40 * 160 + x) * 4 + 3];
        let transparent = at(20).to_vec();
        let blended = at(60).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(dc);
        assert_eq!(
            transparent,
            [40, 200, 60],
            "transparent pixels painted the background"
        );
        assert!(
            blended
                .iter()
                .zip([20u8, 100, 158])
                .all(|(a, b)| a.abs_diff(b) <= 2),
            "semi-transparent color was not blended correctly: {blended:?}"
        );
        assert!(
            colored > 160 * 80 / 4,
            "metafile clipped its high-DPI preview: {colored}"
        );
    }
}

const OFFICE_DOCUMENT: &[u8] = br#"{"version":15,"atoms":[],"bonds":[]}"#;
const OFFICE_SCENE: &[u8] = br#"{
    "version":1,"width_pt":72,"height_pt":36,"pages":[[0,0]],
    "primitives":[{"kind":"path","transform":[1,0,0,1,0,0],
        "commands":[[0,1,1],[1,71,1],[1,36,35],[4]],"fill":[20,100,180,255]}]
}"#;

fn open_compound(bytes: &[u8]) -> CResult<IStorage> {
    if bytes.len() > LIMIT || !bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1") {
        return Err(error("Invalid or oversized Office compound file"));
    }
    // SAFETY: the input slice stays alive for the copy and its length fits
    // u32. IStorage retains the COM-owned lock bytes for its whole lifetime.
    unsafe {
        let backing = CreateILockBytesOnHGlobal(None, true)?;
        let mut written = 0;
        backing.WriteAt(
            0,
            bytes.as_ptr().cast(),
            bytes.len() as u32,
            Some(&mut written),
        )?;
        if written as usize != bytes.len() {
            return Err(error("Incomplete Office compound file copy"));
        }
        StgOpenStorageOnILockBytes(&backing, None, STGM_READ | STGM_SHARE_EXCLUSIVE, None, 0)
    }
}

#[test]
fn office_file_mac_numbering_preserves_the_native_drawing_and_windows_cache() {
    let _apartment = Apartment::new().unwrap();
    let storage = open_compound(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/office-numbering/numbered-on-mac.bin"
    )))
    .unwrap();
    let drawing = Drawing::load(&storage).unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&drawing.document).unwrap();
    assert_eq!(doc["compound_numbers"][0]["text"], "2");
    assert_eq!(doc["compound_numbers"][1]["text"], "1");
    assert!(drawing.png.starts_with(b"\x89PNG"));
    assert!(emf_frame_points(&drawing.emf).is_some());
    assert_eq!(cached_emf(&storage), drawing.emf);
}

fn cached_emf(storage: &IStorage) -> Vec<u8> {
    // SAFETY: the cache comes from a controlled test fixture. Never do this
    // when opening a compound file supplied by a user.
    unsafe {
        let cache: IOleCache = CreateDataCache(None, &CLSID).unwrap();
        cache
            .cast::<IPersistStorage>()
            .unwrap()
            .Load(storage)
            .unwrap();
        let data: IDataObject = cache.cast().unwrap();
        let medium = Medium(data.GetData(&format_etc(14, TYMED_ENHMF)).unwrap());
        assert_eq!(medium.0.tymed, TYMED_ENHMF.0 as u32);
        let handle = medium.0.u.hEnhMetaFile;
        let size = GetEnhMetaFileBits(handle, None);
        let mut bytes = vec![0; size as usize];
        assert_eq!(GetEnhMetaFileBits(handle, Some(&mut bytes)), size);
        bytes
    }
}

#[test]
fn office_file_view_saves_retain_offline_cache_and_real_edits_refresh_it() {
    let _apartment = Apartment::new().unwrap();
    let preview = |scene: &[u8]| crate::OfficePreview {
        png: crate::render(scene, 96.).unwrap(),
        metafile: crate::metafile(scene).unwrap(),
    };
    let original = preview(OFFICE_SCENE);
    let storage = Drawing::new(
        OFFICE_DOCUMENT.to_vec(),
        original.png.clone(),
        Some(original.metafile.clone()),
    )
    .unwrap()
    .storage()
    .unwrap();
    let cached = cached_emf(&storage);
    let mut drawing = Drawing::load(&storage).unwrap();
    // A container can assign its own display extent through IOleObject.
    drawing.extent = SIZE { cx: 3810, cy: 1905 };
    let with_view =
        br#"{"version":15,"atoms":[],"bonds":[],"view":{"center":{"x":1,"y":2},"zoom":2}}"#;
    for changed in [true, false] {
        assert_eq!(drawing.apply_save(with_view, None).unwrap(), changed);
        assert_eq!((drawing.extent.cx, drawing.extent.cy), (3810, 1905));
        let saved = drawing.storage().unwrap();
        let opened = Drawing::load(&saved).unwrap();
        assert_eq!(opened.document, with_view);
        assert_eq!(opened.png, original.png);
        assert_eq!(opened.emf, original.metafile);
        assert_eq!(cached_emf(&saved), cached);
    }
    let scene = std::str::from_utf8(OFFICE_SCENE)
        .unwrap()
        .replace("20,100,180", "170,80,30");
    let edit = br#"{"version":15,"atoms":[{"id":1}],"bonds":[]}"#;
    assert!(
        drawing
            .apply_save(edit, Some(preview(scene.as_bytes())))
            .unwrap()
    );
    let saved = drawing.storage().unwrap();
    let changed = Drawing::load(&saved).unwrap();
    assert_eq!(changed.document, edit);
    assert_ne!(changed.png, original.png);
    assert_ne!(cached_emf(&saved), cached);
    assert_eq!(emf_frame_points(&changed.emf), Some([72., 36.]));
}

#[test]
fn office_file_wmf_has_the_recorded_frame_and_valid_placeable_header() {
    assert!(crate::office_wmf(&[]).is_err());
    let emf = crate::metafile(OFFICE_SCENE).unwrap();
    let bytes = crate::office_wmf(&emf).unwrap();
    let words = bytes[..22]
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(
        &words[..10],
        &[0xcdd7, 0x9ac6, 0, 0, 0, 2540, 1270, 2540, 0, 0]
    );
    assert_eq!(words.iter().fold(0u16, |sum, word| sum ^ word), 0);
    // SAFETY: the standard WMF after the placeable header is our own output.
    unsafe {
        let handle = SetMetaFileBitsEx(&bytes[22..]);
        assert!(!handle.is_invalid());
        let _ = DeleteMetaFile(handle);
    }
}
