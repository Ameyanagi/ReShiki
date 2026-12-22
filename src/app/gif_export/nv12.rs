//! Pixel layout and color conversion shared by the native H.264 encoders.
use std::sync::LazyLock;

// The rasterizer supplies sRGB, while the output declares BT.709 transfer.
// Decode sRGB to linear light, then apply the BT.709 OETF before the matrix.
// Cache the byte conversion so encoding needs no per-pixel power functions.
static SRGB_TO_BT709: LazyLock<[i32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|value| {
        let srgb = value as f64 / 255.0;
        let linear = if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        };
        let bt709 = if linear < 0.018 {
            4.5 * linear
        } else {
            1.099 * linear.powf(0.45) - 0.099
        };
        (bt709 * 255.0).round() as i32
    })
});

/// Square, fixed-rate video. Per-frame readouts disable held-frame reuse.
#[derive(Clone, Copy)]
pub struct Settings {
    pub size: u16,
    pub fps: u16,
    pub per_frame: bool,
    pub background: [u8; 3],
}

/// Fixed-rate H.264 video with even dimensions. A per-frame readout disables
/// held-frame reuse, just as it does for the desktop's square exports.
#[derive(Clone, Copy)]
pub struct VideoSettings {
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub per_frame: bool,
    pub background: [u8; 3],
}

impl From<Settings> for VideoSettings {
    fn from(square: Settings) -> Self {
        Self {
            width: square.size,
            height: square.size,
            fps: square.fps,
            per_frame: square.per_frame,
            background: square.background,
        }
    }
}

impl VideoSettings {
    pub(super) fn valid(self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width.is_multiple_of(2)
            && self.height.is_multiple_of(2)
            && self.fps > 0
    }

    pub(super) fn dimensions(self) -> [usize; 2] {
        [usize::from(self.width), usize::from(self.height)]
    }

    // Retain the smaller presets' rate. At 1080p and above target 6 MB
    // for six seconds, leaving headroom for H.264 rate control and MP4 overhead.
    pub(super) fn bitrate(self) -> u32 {
        (u64::from(self.width) * u64::from(self.height) * 8).clamp(1_000_000, 8_000_000) as u32
    }
}

/// BT.709 video-range NV12. Chroma averages each 2×2 block after compositing
/// straight-alpha sRGB renderer output onto the chosen background and converting to BT.709
/// transfer; MP4 does not preserve alpha.
#[allow(clippy::indexing_slicing)] // Bounds follow the validated even-sized plane layout.
pub(super) fn fill_yuv(
    rgba: &[u8],
    background: [u8; 3],
    [width, height]: [usize; 2],
    y: &mut [u8],
    y_stride: usize,
    uv: &mut [u8],
    uv_stride: usize,
) {
    let transfer = &*SRGB_TO_BT709;
    for row in (0..height).step_by(2) {
        for col in (0..width).step_by(2) {
            let mut rgb = [0_i32; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let offset = ((row + dy) * width + col + dx) * 4;
                    let pixel = &rgba[offset..offset + 4];
                    let alpha = i32::from(pixel[3]);
                    let [r, g, b] = std::array::from_fn(|channel| {
                        let c = pixel[channel];
                        let srgb = (i32::from(c) * alpha
                            + i32::from(background[channel]) * (255 - alpha)
                            + 127)
                            / 255;
                        transfer[srgb as usize]
                    });
                    rgb[0] += r;
                    rgb[1] += g;
                    rgb[2] += b;
                    y[(row + dy) * y_stride + col + dx] =
                        (16 + ((11966 * r + 40254 * g + 4064 * b + 32768) >> 16)) as u8;
                }
            }
            let [r, g, b] = rgb;
            let offset = row / 2 * uv_stride + col;
            uv[offset] = (128 + ((-6596 * r - 22189 * g + 28784 * b + 131072) >> 18)) as u8;
            uv[offset + 1] = (128 + ((28784 * r - 26145 * g - 2639 * b + 131072) >> 18)) as u8;
        }
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    #[test]
    fn video_settings_keep_square_defaults_and_reject_invalid_nv12_dimensions() {
        let original = VideoSettings::from(Settings {
            size: 480,
            fps: 20,
            per_frame: false,
            background: [255; 3],
        });
        assert_eq!(original.dimensions(), [480, 480]);
        assert_eq!(original.bitrate(), 1_843_200);
        let hd = VideoSettings {
            width: 1920,
            height: 1080,
            fps: 30,
            ..original
        };
        assert!(hd.valid());
        assert_eq!(hd.bitrate(), 8_000_000);
        for (width, height, fps) in [(0, 2, 1), (2, 0, 1), (3, 2, 1), (2, 3, 1), (2, 2, 0)] {
            assert!(
                !VideoSettings {
                    width,
                    height,
                    fps,
                    ..hd
                }
                .valid()
            );
        }
    }

    #[test]
    fn rectangular_planes_use_rgba_width_and_independent_output_strides() {
        let mut y = [0; 20];
        let mut uv = [0; 12];
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let rgba = [red, red, red, red, blue, blue, blue, blue].concat();
        fill_yuv(&rgba, [0; 3], [2, 4], &mut y, 5, &mut uv, 6);
        assert_eq!(
            y,
            [
                63, 63, 0, 0, 0, 63, 63, 0, 0, 0, 32, 32, 0, 0, 0, 32, 32, 0, 0, 0
            ]
        );
        assert_eq!(uv, [102, 240, 0, 0, 0, 0, 240, 118, 0, 0, 0, 0]);
        fill_yuv(&rgba, [0; 3], [4, 2], &mut y, 5, &mut uv, 6);
        assert_eq!(y[..10], [63, 63, 63, 63, 0, 32, 32, 32, 32, 0]);
        assert_eq!(uv[..6], [171, 179, 171, 179, 0, 0]);
    }

    #[test]
    fn yuv_has_video_range_white_black_and_averaged_chroma() {
        let mut y = [0; 8];
        let mut uv = [0; 4];
        fill_yuv(&[255; 16], [255; 3], [2; 2], &mut y, 4, &mut uv, 4);
        assert_eq!(y, [235, 235, 0, 0, 235, 235, 0, 0]);
        assert_eq!(uv, [128, 128, 0, 0]);
        fill_yuv(
            &[[0, 0, 0, 255]; 4].concat(),
            [255; 3],
            [2; 2],
            &mut y,
            4,
            &mut uv,
            4,
        );
        assert_eq!(y[0], 16);
        fill_yuv(
            &[[255, 0, 0, 0]; 4].concat(),
            [255; 3],
            [2; 2],
            &mut y,
            4,
            &mut uv,
            4,
        );
        assert_eq!(y[0], 235);
        assert_eq!(uv[..2], [128, 128]);
        fill_yuv(
            &[[255, 0, 0, 255]; 4].concat(),
            [255; 3],
            [2; 2],
            &mut y,
            4,
            &mut uv,
            4,
        );
        assert_eq!(y[0], 63);
        assert_eq!(uv[..2], [102, 240]);
        fill_yuv(
            &[
                [255, 0, 0, 255],
                [255, 0, 0, 255],
                [0, 0, 255, 255],
                [0, 0, 255, 255],
            ]
            .concat(),
            [255; 3],
            [2; 2],
            &mut y,
            4,
            &mut uv,
            4,
        );
        assert_eq!(y, [63, 63, 0, 0, 32, 32, 0, 0]);
        assert_eq!(uv[..2], [171, 179]);
    }

    #[test]
    fn yuv_converts_srgb_midtones_to_the_declared_bt709_transfer() {
        let mut y = [0; 4];
        let mut uv = [0; 2];
        for (srgb, luma) in [(32, 31), (128, 115), (192, 175)] {
            fill_yuv(
                &[[srgb, srgb, srgb, 255]; 4].concat(),
                [255; 3],
                [2; 2],
                &mut y,
                2,
                &mut uv,
                2,
            );
            assert_eq!(y, [luma; 4]);
            assert_eq!(uv, [128, 128]);
        }
        // Composite in the renderer's sRGB space before transfer conversion:
        // black at this alpha over white has the same samples as sRGB 128.
        fill_yuv(
            &[[0, 0, 0, 127]; 4].concat(),
            [255; 3],
            [2; 2],
            &mut y,
            2,
            &mut uv,
            2,
        );
        assert_eq!(y, [115; 4]);
        assert_eq!(uv, [128, 128]);
        fill_yuv(&[0; 16], [32; 3], [2; 2], &mut y, 2, &mut uv, 2);
        assert_eq!(y, [31; 4]);
    }
}
