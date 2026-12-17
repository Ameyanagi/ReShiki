//! Raster fallback for Office previews, using the same uncompressed 24-bit
//! DIB in MS-EMF EMR_STRETCHDIBITS and MS-WMF META_STRETCHDIB.

use crate::pictures::{MAX_BYTES, MAX_PIXELS, MAX_SIDE};

mod vector;

/// Return None when the scene needs the complete raster fallback.
pub(super) fn vector(tree: &resvg::usvg::Tree, frame_pt: [f32; 2]) -> Option<Vec<u8>> {
    vector::encode(tree, frame_pt)
}

pub(super) struct Metafiles {
    pub(super) emf: Vec<u8>,
    /// Includes the 22-byte placeable header.
    pub(super) wmf: Vec<u8>,
}

fn words(out: &mut Vec<u8>, values: &[u16]) {
    out.extend(values.iter().copied().flat_map(u16::to_le_bytes));
}

fn dwords(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().copied().flat_map(u32::to_le_bytes));
}

/// Top-down straight RGBA from the scene already fitted to the retained frame.
/// Both classic GDI presentations composite on white, including antialiased edges.
pub(super) fn encode(
    rgba: &[u8],
    width: u32,
    height: u32,
    frame_pt: [f32; 2],
) -> Result<Metafiles, String> {
    if !(1..=MAX_SIDE).contains(&width)
        || !(1..=MAX_SIDE).contains(&height)
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || rgba.len() != (width * height * 4) as usize
    {
        return Err("Invalid Office preview pixels.".into());
    }
    let [x, y] = frame_pt;
    // png_dimensions rounds both dimensions up to whole pixels.
    if !frame_pt.iter().all(|v| (0.1..=2880.).contains(v))
        || (width as f32 * y - height as f32 * x).abs() > x.max(y)
    {
        return Err("Office preview does not fit the retained frame.".into());
    }
    let [cx, cy] = frame_pt.map(|v| (f64::from(v) * 2540. / 72.).round() as u32);

    // At the 16 MP clipboard limit, one 2x2 box reduction always suffices
    // for a 16 MiB metafile. Preserve the original resolution whenever it fits.
    const EMF_OVERHEAD: u32 = 88 + 12 + 16 + 80 + 40 + 20;
    let stride = |w: u32| (3 * w).next_multiple_of(4);
    let step = if (EMF_OVERHEAD + stride(width) * height) as usize > MAX_BYTES {
        2
    } else {
        1
    };
    let (w, h) = (width.div_ceil(step), height.div_ceil(step));
    let bits = stride(w) * h;
    let size = EMF_OVERHEAD + bits;
    let mut emf = Vec::with_capacity(size as usize);
    // ENHMETAHEADER. The bounds are inclusive. Scaling both reference
    // device fields by 100 represents the exact mm/pixel ratio in integers.
    let bounds = [0, 0, w - 1, h - 1];
    dwords(&mut emf, &[1, 88]);
    dwords(&mut emf, &bounds);
    dwords(&mut emf, &[0, 0, cx, cy, 0x464d_4520, 0x10000, size, 5]);
    dwords(&mut emf, &[1, 0, 0, 0, 100 * w, 100 * h, cx, cy]);
    // HALFTONE requires resetting the brush origin.
    dwords(&mut emf, &[21, 12, 4, 13, 16, 0, 0]);
    dwords(&mut emf, &[81, 120 + bits]);
    dwords(&mut emf, &bounds);
    dwords(&mut emf, &[0, 0, 0, 0, w, h]); // destination and source origins
    dwords(&mut emf, &[80, 40, 120, bits, 0, 0x00cc_0020, w, h]); // RGB, SRCCOPY

    let dib_start = emf.len();
    // BITMAPINFOHEADER, BI_RGB, one plane, positive (bottom-up) height.
    let ppm = |pixels: u32, extent: u32| (pixels * 100_000 + extent / 2) / extent;
    dwords(
        &mut emf,
        &[40, w, h, 0x0018_0001, 0, bits, ppm(w, cx), ppm(h, cy), 0, 0],
    );
    let row_bytes = width as usize * 4;
    let step = step as usize;
    for rows in rgba.chunks(row_bytes * step).rev() {
        for x in (0..width as usize).step_by(step) {
            let mut ink = [0u32; 3];
            let mut weight = 0;
            for row in rows.chunks_exact(row_bytes) {
                for &[r, g, b, a] in row.as_chunks::<4>().0.iter().skip(x).take(step) {
                    for (sum, channel) in ink.iter_mut().zip([b, g, r]) {
                        *sum += u32::from(255 - channel) * u32::from(a);
                    }
                    weight += 255;
                }
            }
            emf.extend(ink.map(|sum| 255 - ((sum + weight / 2) / weight) as u8));
        }
        emf.resize(emf.len() + (stride(w) - 3 * w) as usize, 0);
    }

    // Match native/windows/src/ole/storage.rs. The placeable WMF bounds
    // use 0.01 mm unless a signed 16-bit coordinate needs coarser units.
    let inch = (i16::MAX as u32 * 2540 / cx.max(cy)).min(2540);
    let units = |n: u32| ((n * inch + 1270) / 2540).max(1) as u16;
    let (right, bottom) = (units(cx), units(cy));
    let header = [0xcdd7, 0x9ac6, 0, 0, 0, right, bottom, inch as u16, 0, 0];
    let checksum = header.iter().fold(0, |sum, word| sum ^ word);
    let mut wmf = Vec::with_capacity(size as usize);
    words(&mut wmf, &header);
    words(&mut wmf, &[checksum]);
    // WMF sizes count WORDs, excluding the placeable header.
    let stretch = 14 + 20 + bits / 2;
    let total = 9 + 4 + 5 + 5 + 4 + stretch + 3;
    words(&mut wmf, &[1, 9, 0x0300]);
    dwords(&mut wmf, &[total]);
    words(&mut wmf, &[0]); // no objects
    dwords(&mut wmf, &[stretch]);
    words(&mut wmf, &[0]);
    // MM_ANISOTROPIC. Leave the viewport to the host. WMF uses y, x order.
    words(&mut wmf, &[4, 0, 0x0103, 8]);
    words(&mut wmf, &[5, 0, 0x020b, 0, 0]);
    words(&mut wmf, &[5, 0, 0x020c, bottom, right]);
    // COLORONCOLOR preserves true color without a brush-origin record.
    words(&mut wmf, &[4, 0, 0x0107, 3]);
    dwords(&mut wmf, &[stretch]);
    words(
        &mut wmf,
        &[0x0f43, 0x0020, 0x00cc, 0, h as u16, w as u16, 0, 0],
    );
    words(&mut wmf, &[bottom, right, 0, 0]);
    let (_, dib) = emf.split_at(dib_start);
    wmf.extend_from_slice(dib);
    words(&mut wmf, &[3, 0, 0]); // META_EOF
    dwords(&mut emf, &[14, 20, 0, 16, 20]); // EMR_EOF, no palette
    Ok(Metafiles { emf, wmf })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16s(bytes: &[u8]) -> Vec<u16> {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect()
    }

    fn u32s(bytes: &[u8]) -> Vec<u32> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect()
    }

    #[test]
    fn same_true_color_bitmap_and_origin_in_both_presentations() {
        let rgba = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [11, 22, 33, 255],
            [20, 30, 40, 0],
            [255, 0, 0, 128],
        ];
        let Metafiles { emf, wmf } = encode(rgba.as_flattened(), 3, 2, [108., 72.]).unwrap();
        let frame = crate::pictures::emf_dimensions(&emf).unwrap();
        assert_eq!([frame.width_pt, frame.height_pt], [108., 72.]);
        let header = u32s(&emf[..88]);
        assert_eq!(&header[2..10], &[0, 0, 2, 1, 0, 0, 3810, 2540]);
        assert_eq!(&header[17..], &[0, 300, 200, 3810, 2540]); // no palette, exact device scale
        let stretch = u32s(&emf[116..196]);
        assert_eq!(&stretch[..6], &[81, 144, 0, 0, 2, 1]);
        assert_eq!(
            &stretch[6..],
            &[0, 0, 0, 0, 3, 2, 80, 40, 120, 24, 0, 0x00cc0020, 3, 2]
        );
        let dib = &emf[196..emf.len() - 20];
        assert_eq!(
            u32s(&dib[..40]),
            [40, 3, 2, 0x0018_0001, 0, 24, 79, 79, 0, 0]
        );
        assert_eq!(
            &dib[40..],
            &[
                33, 22, 11, 255, 255, 255, 127, 127, 255, 0, 0, 0, // bottom row and padding
                0, 0, 255, 0, 255, 0, 255, 0, 0, 0, 0, 0,
            ]
        );

        let placeable = u16s(&wmf[..22]);
        assert_eq!(
            &placeable[..10],
            &[0xcdd7, 0x9ac6, 0, 0, 0, 3810, 2540, 2540, 0, 0]
        );
        assert_eq!(placeable.iter().fold(0, |sum, word| sum ^ word), 0);
        let standard = &wmf[22..];
        assert_eq!(u32s(&standard[6..10])[0] as usize * 2, standard.len());
        assert_eq!(u32s(&standard[12..16])[0], 46);
        assert_eq!(
            u16s(&wmf[40..68]),
            [
                4, 0, 0x0103, 8, 5, 0, 0x020b, 0, 0, 5, 0, 0x020c, 2540, 3810
            ]
        );
        assert_eq!(
            u16s(&wmf[76..104]),
            [46, 0, 0x0f43, 0x20, 0xcc, 0, 2, 3, 0, 0, 2540, 3810, 0, 0]
        );
        assert_eq!(&wmf[104..wmf.len() - 6], dib);
        assert_eq!(u16s(&wmf[wmf.len() - 6..]), [3, 0, 0]);
    }

    #[test]
    fn forty_inch_frame_fits_signed_wmf_coordinates() {
        let Metafiles { emf, wmf } = encode(&[0; 8], 1, 2, [1440., 2880.]).unwrap();
        let frame = crate::pictures::emf_dimensions(&emf).unwrap();
        assert_eq!([frame.width_pt, frame.height_pt], [1440., 2880.]);
        let placeable = u16s(&wmf[..22]);
        let inch = placeable[7];
        assert!(inch > 0 && inch < 2540);
        assert_eq!(&placeable[5..7], &[20 * inch, 40 * inch]);
        assert!(placeable[6] <= i16::MAX as u16);
        assert_eq!(u16s(&wmf[64..68]), [40 * inch, 20 * inch]);
    }

    #[test]
    fn rejects_bad_buffers_and_mismatched_frames() {
        assert!(encode(&[], 0, 0, [72., 72.]).is_err());
        assert!(encode(&[0; 3], 1, 1, [72., 72.]).is_err());
        assert!(encode(&[0; 4], 1, 1, [0., 72.]).is_err());
        assert!(encode(&[0; 4], 1, 1, [72., f32::NAN]).is_err());
        assert!(encode(&[0; 40], 5, 2, [72., 72.]).is_err());
    }
}
