//! Perceptual color math, gamut bounds, contrast grading, and rasterizers for
//! the native color editor. Built on [`reshiki::color_contrast::Oklch`].
use reshiki::color_contrast::{Oklch, Rgb, contrast, luminance};
use std::f64::consts::TAU;

/// Maximum OKLCH chroma supported by the numeric input and gamut search.
pub(super) const MAX_CHROMA: f64 = 0.4;
/// Default hue (degrees) when initializing on an achromatic neutral color (Ink/Paper/gray).
pub(super) const DEFAULT_HUE_DEG: f64 = 170.0;
/// Margin above pure gamut peak so the sRGB ridge has breathing room at top.
const PLANE_HEADROOM: f64 = 0.94;
/// Fixed-L 2D plane raster resolution.
pub(super) const OKLCH_PLANE_W: u32 = 160;
pub(super) const OKLCH_PLANE_H: u32 = 96;
/// HSV SV 2D plane raster resolution (unlocked white→color→black surface).
pub(super) const HSV_PLANE_W: u32 = 128;
pub(super) const HSV_PLANE_H: u32 = 88;
/// Gradient slider raster resolution (pill-masked at 12px tall).
pub(super) const SLIDER_W: u32 = 180;
pub(super) const SLIDER_H: u32 = 12;

/// Normalize a hue angle in radians into `[0, TAU)`.
pub(super) fn normalize_hue_rad(h: f64) -> f64 {
    if !h.is_finite() {
        return 0.0;
    }
    let wrapped = h.rem_euclid(TAU);
    if wrapped >= TAU || wrapped == 0.0 {
        0.0
    } else {
        wrapped
    }
}

/// Convert radians to UI degrees in `[0, 360)`.
pub(super) fn rad_to_deg(h_rad: f64) -> f64 {
    let deg = normalize_hue_rad(h_rad).to_degrees();
    if deg >= 360.0 { 0.0 } else { deg }
}

/// Convert UI degrees to normalized radians in `[0, TAU)`.
pub(super) fn deg_to_rad(h_deg: f64) -> f64 {
    if !h_deg.is_finite() {
        return 0.0;
    }
    normalize_hue_rad(h_deg.rem_euclid(360.0).to_radians())
}

/// Convert sRGB bytes to [`Oklch`] with hue normalized to `[0, TAU)`, retaining
/// `fallback_hue_rad` when the color is near-achromatic.
pub(super) fn rgb_to_oklch(rgb: Rgb, fallback_hue_rad: f64) -> Oklch {
    let raw = Oklch::from_rgb(rgb);
    let h = if raw.c < 1e-4 {
        normalize_hue_rad(fallback_hue_rad)
    } else {
        normalize_hue_rad(raw.h)
    };
    Oklch {
        l: raw.l.clamp(0.0, 1.0),
        c: raw.c.max(0.0),
        h,
    }
}

/// Linear sRGB from OKLab `(L, a, b)` using the exact Björn Ottosson matrix
/// used in [`reshiki::color_contrast::Oklch`].
#[inline]
fn oklab_to_linear(l: f64, a: f64, b: f64) -> [f64; 3] {
    let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m_ = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s_ = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    [
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    ]
}

#[inline]
fn linear_fits_srgb(v: [f64; 3]) -> bool {
    let [r, g, b] = v;
    (-1e-7..=1.0000001).contains(&r)
        && (-1e-7..=1.0000001).contains(&g)
        && (-1e-7..=1.0000001).contains(&b)
}

#[inline]
fn srgb_to_linear(u: f64) -> f64 {
    if u <= 0.04045 {
        u / 12.92
    } else {
        ((u + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb_byte(v: f64) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Maximum in-gamut sRGB chroma at lightness `l` (`0..=1`) and hue `(cos_h, sin_h)`.
fn max_chroma_sincos(l: f64, cos_h: f64, sin_h: f64, iters: u8) -> f64 {
    let l = l.clamp(0.0, 1.0);
    if l <= 1e-6 || l >= 1.0 - 1e-6 {
        return 0.0;
    }
    let mut lo = 0.0;
    let mut hi = MAX_CHROMA;
    for _ in 0..iters {
        let mid = 0.5 * (lo + hi);
        if linear_fits_srgb(oklab_to_linear(l, mid * cos_h, mid * sin_h)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Maximum in-gamut sRGB chroma at lightness `l` (`0..=1`) and hue `h_rad`.
pub(super) fn max_chroma(l: f64, h_rad: f64) -> f64 {
    let (sin_h, cos_h) = h_rad.sin_cos();
    max_chroma_sincos(l, cos_h, sin_h, 22)
}

/// Peak sRGB chroma across all hues for lightness `l` (`0..=1`).
pub(super) fn peak_chroma(l: f64) -> f64 {
    let l = l.clamp(0.0, 1.0);
    if l <= 1e-6 || l >= 1.0 - 1e-6 {
        return 0.0;
    }
    let mut peak = 0.0_f64;
    for step in 0..120 {
        let h_rad = (f64::from(step) / 120.0) * TAU;
        let (sin_h, cos_h) = h_rad.sin_cos();
        let mc = max_chroma_sincos(l, cos_h, sin_h, 14);
        if mc > peak {
            peak = mc;
        }
    }
    peak
}

/// Y-axis scale for the fixed-L 2D plane (leaves subtle top headroom above the gamut peak).
pub(super) fn plane_scale_c(l: f64) -> f64 {
    let peak = peak_chroma(l);
    if peak > 1e-5 {
        peak / PLANE_HEADROOM
    } else {
        0.0
    }
}

/// Visual preview lightness for the OKLCH Hue slider bar and thumb: exact `l`
/// whenever sRGB has visible chroma, falling back to a midtone preview only at
/// pure black/white extremes so the hue bar stays legible on Ink/Paper.
pub(super) fn hue_preview_l(l: f64) -> f64 {
    let l = l.clamp(0.0, 1.0);
    if peak_chroma(l) < 0.02 { 0.62 } else { l }
}

/// Result of gamut-mapping an OKLCH color to sRGB at constant L and H.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GamutMapped {
    pub(super) rgb: Rgb,
    pub(super) used_c: f64,
    pub(super) clamped: bool,
}

/// Map `oklch` into sRGB via [`reshiki::color_contrast::Oklch::to_rgb`], keeping
/// lightness `L` and hue `H` fixed while reporting the effective chroma and
/// whether gamut clamping occurred.
pub(super) fn gamut_map(oklch: Oklch) -> GamutMapped {
    let l = oklch.l.clamp(0.0, 1.0);
    let c = oklch.c.clamp(0.0, MAX_CHROMA);
    let h = normalize_hue_rad(oklch.h);
    let max_c = max_chroma(l, h);
    let clamped = c > max_c + 1e-4;
    let used_c = c.min(max_c);
    let rgb = Oklch { l, c, h }.to_rgb();
    GamutMapped {
        rgb,
        used_c,
        clamped,
    }
}

/// HSV color for the unlocked white→color→black 2D surface and HSV Hue bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Hsv {
    /// Hue in degrees `[0, 360)`.
    pub(super) h: f64,
    /// Saturation `0..=1`.
    pub(super) s: f64,
    /// Value / brightness `0..=1`.
    pub(super) v: f64,
}

pub(super) fn rgb_to_hsv(rgb: Rgb, fallback_h: f64) -> Hsv {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d > 1e-6 {
        let raw = if (max - r).abs() <= f64::EPSILON {
            60.0 * (((g - b) / d) % 6.0)
        } else if (max - g).abs() <= f64::EPSILON {
            60.0 * (((b - r) / d) + 2.0)
        } else {
            60.0 * (((r - g) / d) + 4.0)
        };
        raw.rem_euclid(360.0)
    } else {
        fallback_h.rem_euclid(360.0)
    };
    let s = if max > 1e-6 { d / max } else { 0.0 };
    Hsv { h, s, v: max }
}

/// Representative HSV hue (degrees) corresponding to an OKLCH hue `h_rad`,
/// so neutral Ink/Paper/gray colors keep the unlocked SV plane tinted with the
/// active OKLCH hue.
pub(super) fn oklch_hue_to_hsv_deg(h_rad: f64) -> f64 {
    let h = normalize_hue_rad(h_rad);
    let sample_l = 0.65;
    let sample = Oklch {
        l: sample_l,
        c: max_chroma(sample_l, h),
        h,
    }
    .to_rgb();
    rgb_to_hsv(sample, rad_to_deg(h)).h
}

pub(super) fn hsv_to_rgb_float(h: f64, s: f64, v: f64) -> [f64; 3] {
    let hh = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((hh / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = if hh < 60.0 {
        (c, x, 0.0)
    } else if hh < 120.0 {
        (x, c, 0.0)
    } else if hh < 180.0 {
        (0.0, c, x)
    } else if hh < 240.0 {
        (0.0, x, c)
    } else if hh < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    [r + m, g + m, b + m]
}

pub(super) fn hsv_to_rgb(h: f64, s: f64, v: f64) -> Rgb {
    hsv_to_rgb_float(h, s, v).map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// Format an RGB color as uppercase `#RRGGBB`.
pub(super) fn format_hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Parse `#RRGGBB`, `RRGGBB`, and optionally `#RGB` / `RGB` shorthand.
pub(super) fn parse_hex(raw: &str, allow_short: bool) -> Option<Rgb> {
    let s = raw.trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    if !s.is_ascii() {
        return None;
    }
    if s.len() == 6 {
        let r = u8::from_str_radix(s.get(0..2)?, 16).ok()?;
        let g = u8::from_str_radix(s.get(2..4)?, 16).ok()?;
        let b = u8::from_str_radix(s.get(4..6)?, 16).ok()?;
        return Some([r, g, b]);
    }
    if allow_short && s.len() == 3 {
        let expand = |slice: &str| -> Option<u8> {
            let nibble = u8::from_str_radix(slice, 16).ok()?;
            Some(nibble * 17)
        };
        return Some([
            expand(s.get(0..1)?)?,
            expand(s.get(1..2)?)?,
            expand(s.get(2..3)?)?,
        ]);
    }
    None
}

/// Whether `raw` is still a valid in-progress hex typing prefix (empty, `#`, or up to 6 hex chars).
pub(super) fn is_valid_hex_prefix(raw: &str) -> bool {
    let s = raw.trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    s.len() <= 6 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// WCAG contrast badge grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContrastGrade {
    Aaa,
    Aa,
    Large,
    Low,
}

impl ContrastGrade {
    pub(super) fn from_ratio(ratio: f64) -> Self {
        if ratio >= 7.0 {
            Self::Aaa
        } else if ratio >= 4.5 {
            Self::Aa
        } else if ratio >= 3.0 {
            Self::Large
        } else {
            Self::Low
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Aaa => "AAA",
            Self::Aa => "AA",
            Self::Large => "AA Lg",
            Self::Low => "Low",
        }
    }
}

/// Contrast ratio and WCAG grade against `background`.
pub(super) fn contrast_info(color: Rgb, background: Rgb) -> (f64, ContrastGrade) {
    let ratio = contrast(color, background);
    (ratio, ContrastGrade::from_ratio(ratio))
}

/// Whether dark ink reads better than white on `rgb` (for revert icon on swatch).
pub(super) fn prefers_dark_ink(rgb: Rgb) -> bool {
    luminance(rgb) > 0.34
}

/// Antialiased rounded-rectangle alpha mask (`0.0..=1.0`) for crisp pixel corners.
#[inline]
fn rounded_rect_alpha(x: f64, y: f64, w: f64, h: f64, r: f64) -> f64 {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let hx = (cx - r).max(0.0);
    let hy = (cy - r).max(0.0);
    let dx = (x + 0.5 - cx).abs() - hx;
    let dy = (y + 0.5 - cy).abs() - hy;
    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
    (0.5 - dist).clamp(0.0, 1.0)
}

/// Rasterized fixed-L Hue × Chroma plane plus normalized ridge curve (`0..=1` y).
pub(super) struct FixedLPlaneRaster {
    pub(super) rgba: Vec<u8>,
    pub(super) ridge_norm_y: Vec<f32>,
    pub(super) scale_c: f64,
}

/// Rasterize the fixed-L Hue × Chroma 2D plane (used when Lightness is locked).
/// Out-of-gamut pixels above the sRGB ridge are transparent so the diagonal
/// hatch backdrop shows through.
pub(super) fn rasterize_fixed_l_plane(l: f64) -> FixedLPlaneRaster {
    let w = OKLCH_PLANE_W as usize;
    let h = OKLCH_PLANE_H as usize;
    let l = l.clamp(0.0, 1.0);
    let mut rgba = Vec::with_capacity(w * h * 4);
    let mut ridge_norm_y = Vec::with_capacity(w);

    let denom_x = (w.saturating_sub(1)).max(1) as f64;
    let denom_y = (h.saturating_sub(1)).max(1) as f64;

    let mut cos_h = Vec::with_capacity(w);
    let mut sin_h = Vec::with_capacity(w);
    let mut max_cs = Vec::with_capacity(w);
    let mut peak = 0.0_f64;

    for x in 0..w {
        let h_rad = (x as f64 / denom_x) * TAU;
        let (s, c) = h_rad.sin_cos();
        cos_h.push(c);
        sin_h.push(s);
        let mc = max_chroma_sincos(l, c, s, 14);
        if mc > peak {
            peak = mc;
        }
        max_cs.push(mc);
    }

    if peak <= 1e-5 {
        // Pure black or pure white locked lightness: neutral strip along bottom.
        let gray = if l >= 0.5 { 255_u8 } else { 0_u8 };
        ridge_norm_y.resize(w, 1.0);
        for y in 0..h {
            let at_bottom = y + 3 >= h;
            for x in 0..w {
                let corner = rounded_rect_alpha(x as f64, y as f64, w as f64, h as f64, 5.0);
                let a = if at_bottom {
                    (corner * 255.0).round() as u8
                } else {
                    0
                };
                rgba.extend_from_slice(&[gray, gray, gray, a]);
            }
        }
        return FixedLPlaneRaster {
            rgba,
            ridge_norm_y,
            scale_c: 0.0,
        };
    }

    let scale_c = peak / PLANE_HEADROOM;
    let mut ridge_ys = Vec::with_capacity(w);
    for &mc in &max_cs {
        let norm_y = (1.0 - mc / scale_c).clamp(0.0, 1.0);
        ridge_norm_y.push(norm_y as f32);
        ridge_ys.push(norm_y * denom_y);
    }

    for y in 0..h {
        let c_row = (1.0 - y as f64 / denom_y) * scale_c;
        for (x, (((&y_ridge, &mc), &ch), &sh)) in ridge_ys
            .iter()
            .zip(&max_cs)
            .zip(&cos_h)
            .zip(&sin_h)
            .enumerate()
        {
            let diff = y as f64 - y_ridge;
            if diff < -1.0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let ridge_alpha = if diff >= 0.5 {
                1.0
            } else {
                ((diff + 1.0) / 1.5).clamp(0.0, 1.0)
            };
            let corner_alpha = rounded_rect_alpha(x as f64, y as f64, w as f64, h as f64, 5.0);
            let alpha = (ridge_alpha * corner_alpha * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            if alpha == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let c_use = c_row.min(mc);
            let [lr, lg, lb] = oklab_to_linear(l, c_use * ch, c_use * sh);
            rgba.extend_from_slice(&[
                linear_to_srgb_byte(lr),
                linear_to_srgb_byte(lg),
                linear_to_srgb_byte(lb),
                alpha,
            ]);
        }
    }

    FixedLPlaneRaster {
        rgba,
        ridge_norm_y,
        scale_c,
    }
}

/// Rasterize the unlocked white→color→black (HSV Saturation × Brightness) plane.
pub(super) fn rasterize_hsv_plane(h_deg: f64) -> Vec<u8> {
    let w = HSV_PLANE_W as usize;
    let h = HSV_PLANE_H as usize;
    let mut rgba = Vec::with_capacity(w * h * 4);
    let denom_x = (w.saturating_sub(1)).max(1) as f64;
    let denom_y = (h.saturating_sub(1)).max(1) as f64;
    let [pr, pg, pb] = hsv_to_rgb_float(h_deg, 1.0, 1.0);

    for y in 0..h {
        let v = 1.0 - y as f64 / denom_y;
        for x in 0..w {
            let s = x as f64 / denom_x;
            let r = ((1.0 - s + s * pr) * v * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = ((1.0 - s + s * pg) * v * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = ((1.0 - s + s * pb) * v * 255.0).round().clamp(0.0, 255.0) as u8;
            let alpha = (rounded_rect_alpha(x as f64, y as f64, w as f64, h as f64, 5.0) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    rgba
}

/// Solve HSV Value `v` for a given `(hue, sat)` to match WCAG relative luminance `target_lum`.
fn solve_v_for_luminance(hue: f64, sat: f64, target_lum: f64) -> Option<f64> {
    let lum_at = |v: f64| {
        let [r, g, b] = hsv_to_rgb_float(hue, sat, v).map(srgb_to_linear);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    if lum_at(1.0) < target_lum {
        return None;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..12 {
        let mid = 0.5 * (lo + hi);
        if lum_at(mid) < target_lum {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

/// Normalized `(x, y)` segments for 4.5:1 AA contrast contours on the unlocked SV plane.
pub(super) fn hsv_aa_contours(hue: f64, bg: Rgb) -> Vec<Vec<(f32, f32)>> {
    let bg_lum = luminance(bg);
    let thresholds = [(bg_lum + 0.05) / 4.5 - 0.05, 4.5 * (bg_lum + 0.05) - 0.05];
    let mut polylines = Vec::new();
    for target in thresholds {
        if !(0.001..0.999).contains(&target) {
            continue;
        }
        let mut current = Vec::new();
        for step in 0..=40 {
            let s = f64::from(step) / 40.0;
            if let Some(v) = solve_v_for_luminance(hue, s, target) {
                current.push((s as f32, (1.0 - v) as f32));
            } else if current.len() >= 2 {
                polylines.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
        if current.len() >= 2 {
            polylines.push(current);
        }
    }
    polylines
}

/// Rasterize the OKLCH Hue gradient slider at fixed lightness `l` (`0..=1`),
/// pill-masked for crisp antialiased rounded ends.
pub(super) fn rasterize_oklch_hue_slider(l: f64) -> Vec<u8> {
    let w = SLIDER_W as usize;
    let h = SLIDER_H as usize;
    let l_vis = hue_preview_l(l);
    let denom_x = (w.saturating_sub(1)).max(1) as f64;
    let mut cols = Vec::with_capacity(w);
    for x in 0..w {
        let h_rad = (x as f64 / denom_x) * TAU;
        let (sh, ch) = h_rad.sin_cos();
        let mc = max_chroma_sincos(l_vis, ch, sh, 14);
        let [lr, lg, lb] = oklab_to_linear(l_vis, mc * ch, mc * sh);
        cols.push([
            linear_to_srgb_byte(lr),
            linear_to_srgb_byte(lg),
            linear_to_srgb_byte(lb),
        ]);
    }
    fill_pill_from_columns(&cols, h)
}

/// Rasterize the OKLCH Chroma gradient slider at fixed lightness `l` and hue `h_rad`.
/// Spans `0..=peak_c(l)`: in-gamut `[0, max_c(l, h)]` is vivid OKLCH gradient,
/// and any out-of-gamut tail beyond `max_c(l, h)` is gently hatched so the
/// gamut ceiling is immediately legible.
pub(super) fn rasterize_oklch_chroma_slider(l: f64, h_rad: f64, dark_ui: bool) -> (Vec<u8>, f32) {
    let w = SLIDER_W as usize;
    let h = SLIDER_H as usize;
    let l = l.clamp(0.0, 1.0);
    let peak = peak_chroma(l);
    let (sh, ch) = h_rad.sin_cos();
    let max_c = max_chroma_sincos(l, ch, sh, 16);
    let gamut_frac = if peak > 1e-5 {
        (max_c / peak).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let denom_x = (w.saturating_sub(1)).max(1) as f64;
    let mut rgba = Vec::with_capacity(w * h * 4);
    let (hatch_a, hatch_b) = if dark_ui {
        ([44_u8, 50, 58], [58_u8, 65, 74])
    } else {
        ([232_u8, 236, 240], [214_u8, 220, 226])
    };

    let mut cols = Vec::with_capacity(w);
    for x in 0..w {
        let frac = x as f64 / denom_x;
        let c = frac * peak;
        if peak <= 1e-5 {
            // Pure black / white has zero sRGB chroma: show the same out-of-gamut
            // hatch language instead of an unexplained solid black/white bar.
            cols.push((hatch_a, false));
        } else if c <= max_c + 1e-5 {
            let [lr, lg, lb] = oklab_to_linear(l, c * ch, c * sh);
            cols.push((
                [
                    linear_to_srgb_byte(lr),
                    linear_to_srgb_byte(lg),
                    linear_to_srgb_byte(lb),
                ],
                true,
            ));
        } else {
            cols.push((hatch_a, false));
        }
    }

    let radius = h as f64 * 0.5;
    for y in 0..h {
        for (x, &(rgb, in_gamut)) in cols.iter().enumerate() {
            let alpha = (rounded_rect_alpha(x as f64, y as f64, w as f64, h as f64, radius) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            let [r, g, b] = if in_gamut {
                rgb
            } else if ((x + y) / 3) % 2 == 0 {
                hatch_a
            } else {
                hatch_b
            };
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    (rgba, gamut_frac as f32)
}

/// Rasterize the classic HSV Hue rainbow slider (unlocked RGB mode).
pub(super) fn rasterize_hsv_hue_slider() -> Vec<u8> {
    let w = SLIDER_W as usize;
    let h = SLIDER_H as usize;
    let denom_x = (w.saturating_sub(1)).max(1) as f64;
    let mut cols = Vec::with_capacity(w);
    for x in 0..w {
        let h_deg = (x as f64 / denom_x) * 360.0;
        cols.push(hsv_to_rgb(h_deg, 1.0, 1.0));
    }
    fill_pill_from_columns(&cols, h)
}

fn fill_pill_from_columns(cols: &[Rgb], h: usize) -> Vec<u8> {
    let w = cols.len();
    let mut rgba = Vec::with_capacity(w * h * 4);
    let radius = h as f64 * 0.5;
    for y in 0..h {
        for (x, &[r, g, b]) in cols.iter().enumerate() {
            let alpha = (rounded_rect_alpha(x as f64, y as f64, w as f64, h as f64, radius) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    rgba
}
