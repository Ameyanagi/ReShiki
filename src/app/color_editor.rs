//! Reusable native iced 0.14 color picker with perceptual OKLCH editing,
//! unlocked white→color→black 2D surface (single drag off neutral Ink/Paper),
//! locked fixed-L Hue × Chroma plane, independent fixed-L C and H gradient
//! sliders in OKLCH, per-mode Lightness lock, HEX/RGB/OKLCH inputs,
//! before/after revert, and WCAG contrast.
mod math;
mod view;

#[cfg(test)]
mod tests;

use iced::Element;
use math::{
    DEFAULT_HUE_DEG, Hsv, MAX_CHROMA, deg_to_rad, format_hex, gamut_map, hsv_to_rgb,
    is_valid_hex_prefix, max_chroma, normalize_hue_rad, oklch_hue_to_hsv_deg, parse_hex,
    rad_to_deg, rgb_to_hsv, rgb_to_oklch,
};
use reshiki::canvas_theme::CanvasTheme;
use reshiki::color_contrast::{Oklch, Rgb};

/// Channel input model displayed below the HEX row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorModel {
    Oklch,
    Rgb,
}

/// Independent per-canvas OKLCH Lightness lock toggles (both locked by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ModeLocks {
    light: bool,
    dark: bool,
}

impl Default for ModeLocks {
    fn default() -> Self {
        Self {
            light: true,
            dark: true,
        }
    }
}

impl ModeLocks {
    fn get(self, mode: CanvasTheme) -> bool {
        match mode {
            CanvasTheme::Light => self.light,
            CanvasTheme::Dark => self.dark,
        }
    }

    fn set(&mut self, mode: CanvasTheme, locked: bool) {
        match mode {
            CanvasTheme::Light => self.light = locked,
            CanvasTheme::Dark => self.dark = locked,
        }
    }
}

/// Interactive actions produced by [`Editor::view`].
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Pointer pick on the locked fixed-L Hue × Chroma 2D plane (`h_rad` in radians, `c` chroma).
    PickOklchPlane { h_rad: f64, c: f64 },
    /// Keyboard step on the locked fixed-L 2D plane (`h_deg_delta` in degrees, `c_delta` chroma).
    StepOklchPlane { h_deg_delta: f64, c_delta: f64 },
    /// Set OKLCH chroma directly (independent C slider; keeps L and H fixed).
    SetChroma(f64),
    /// Step OKLCH chroma by delta (keeps L and H fixed).
    StepChroma(f64),
    /// Set OKLCH hue in radians directly (independent H slider; keeps L and requested C fixed).
    SetHue(f64),
    /// Step OKLCH hue by `deg_delta` degrees (keeps L and requested C fixed).
    StepHue(f64),
    /// Pointer pick on the unlocked white→color→black (HSV SV) 2D plane.
    PickHsvPlane { s: f64, v: f64 },
    /// Keyboard step on the unlocked HSV SV plane.
    StepHsvPlane { s_delta: f64, v_delta: f64 },
    /// Set HSV hue in degrees (unlocked RGB mode).
    SetHsvHue(f64),
    /// Step HSV hue in degrees (unlocked RGB mode).
    StepHsvHue(f64),
    /// Toggle OKLCH Lightness lock for the active [`CanvasTheme`] (Light or Dark).
    ToggleLock,
    /// Switch the numeric channel model between OKLCH and RGB.
    SetModel(ColorModel),
    /// Restore the target's original color (retains lock state for subsequent edits).
    Revert,
    /// Live text edit in the HEX input.
    HexInput(String),
    /// Enter pressed in the HEX input.
    HexSubmit,
    /// Focus left the HEX input.
    HexUnfocus,
    /// Live text edit in channel input `0..3` (`L`/`C`/`H` or `R`/`G`/`B`).
    ChannelInput(usize, String),
    /// Enter pressed or focus left channel input `0..3`.
    ChannelCommit(usize),
    /// Pointer-scrub or keyboard delta on channel `0..3`.
    StepChannel(usize, f64),
}

/// Standalone reusable color editor widget state (no global `App` state).
#[derive(Debug, Clone)]
pub(super) struct Editor {
    color: Rgb,
    original: Rgb,
    mode: CanvasTheme,
    /// Active theme/role target lightness (`0.0..=1.0`), used whenever L is locked.
    theme_l: f64,
    locks: ModeLocks,
    model: ColorModel,
    /// Canonical OKLCH state (`l` in `0..=1`, `c` = displayed in-gamut chroma, `h` in radians `[0, TAU)`).
    oklch: Oklch,
    /// User's requested chroma, maintained across sRGB gamut dips when varying hue.
    requested_c: f64,
    /// Whether `requested_c` exceeded the sRGB gamut at `(active_l, oklch.h)`.
    clamped: bool,
    /// HSV mirror for the unlocked white→color→black 2D surface (kept synced with current hue, including neutral).
    hsv: Hsv,
    hex_input: String,
    hex_invalid: bool,
    channel_inputs: [String; 3],
}

impl Editor {
    /// Create a color editor initialized to exact `color` on `mode` canvas background,
    /// starting in OKLCH with Lightness locked to `theme_l` for both Light and Dark.
    pub fn new(color: [u8; 3], mode: CanvasTheme, theme_l: f64) -> Self {
        let default_rad = deg_to_rad(DEFAULT_HUE_DEG);
        let oklch = rgb_to_oklch(color, default_rad);
        let hsv = rgb_to_hsv(color, oklch_hue_to_hsv_deg(oklch.h));
        let mut editor = Self {
            color,
            original: color,
            mode,
            theme_l: theme_l.clamp(0.0, 1.0),
            locks: ModeLocks::default(),
            model: ColorModel::Oklch,
            oklch,
            requested_c: oklch.c,
            clamped: false,
            hsv,
            hex_input: String::new(),
            hex_invalid: false,
            channel_inputs: [String::new(), String::new(), String::new()],
        };
        editor.sync_all_inputs();
        editor
    }

    /// Silently switch the edited target, canvas mode, and theme lightness anchor
    /// without mutating `color`, preserving each canvas mode's independent lock toggle.
    pub fn set_color(&mut self, color: [u8; 3], mode: CanvasTheme, theme_l: f64) {
        let same_target = self.color == color && self.mode == mode;
        self.mode = mode;
        self.theme_l = theme_l.clamp(0.0, 1.0);
        self.original = color;
        self.hex_invalid = false;
        if !same_target {
            self.color = color;
            self.oklch = rgb_to_oklch(color, self.oklch.h);
            self.hsv = rgb_to_hsv(color, oklch_hue_to_hsv_deg(self.oklch.h));
        }
        self.requested_c = self.oklch.c;
        self.clamped = false;
        self.sync_all_inputs();
    }

    /// Update only the "before" reference swatch (used for the before/after chip
    /// and `Action::Revert`), for callers that restore a saved seed after `set_color`.
    pub(super) fn set_original(&mut self, color: [u8; 3]) {
        self.original = color;
    }

    /// Current selected sRGB color bytes.
    pub fn color(&self) -> [u8; 3] {
        self.color
    }

    /// Process a widget action. Returns `Some(rgb)` only when a user edit
    /// selects a new color; returns `None` for draft-input, mode, or lock-only edits.
    pub fn update(&mut self, action: Action) -> Option<[u8; 3]> {
        let prev = self.color;
        match action {
            Action::PickOklchPlane { h_rad, c } => {
                let l = self.active_l();
                let h = normalize_hue_rad(h_rad);
                let max_c = max_chroma(l, h);
                let c_in = c.clamp(0.0, MAX_CHROMA);
                let clamped_pick = c_in > max_c + 1e-4;
                self.requested_c = c_in.min(max_c);
                self.apply_oklch_exact(l, self.requested_c, h);
                self.clamped = self.clamped || clamped_pick;
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::StepOklchPlane {
                h_deg_delta,
                c_delta,
            } => {
                let l = self.active_l();
                if h_deg_delta.abs() > f64::EPSILON {
                    let h = deg_to_rad(rad_to_deg(self.oklch.h) + h_deg_delta);
                    self.apply_oklch_exact(l, self.requested_c, h);
                }
                if c_delta.abs() > f64::EPSILON {
                    let max_c = max_chroma(l, self.oklch.h);
                    let base_c = self.oklch.c.min(max_c);
                    let next_c = (base_c + c_delta).clamp(0.0, max_c);
                    self.requested_c = next_c;
                    self.apply_oklch_exact(l, next_c, self.oklch.h);
                }
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::SetChroma(c) => {
                let l = self.active_l();
                self.requested_c = c.clamp(0.0, MAX_CHROMA);
                self.apply_oklch_exact(l, self.requested_c, self.oklch.h);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::StepChroma(delta) => {
                let l = self.active_l();
                let next_c = (self.requested_c + delta).clamp(0.0, MAX_CHROMA);
                self.requested_c = next_c;
                self.apply_oklch_exact(l, next_c, self.oklch.h);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::SetHue(h_rad) => {
                let l = self.active_l();
                let h = normalize_hue_rad(h_rad);
                self.apply_oklch_exact(l, self.requested_c, h);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::StepHue(deg_delta) => {
                let l = self.active_l();
                let h = deg_to_rad(rad_to_deg(self.oklch.h) + deg_delta);
                self.apply_oklch_exact(l, self.requested_c, h);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::PickHsvPlane { s, v } => {
                self.apply_hsv(self.hsv.h, s, v);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::StepHsvPlane { s_delta, v_delta } => {
                self.apply_hsv(self.hsv.h, self.hsv.s + s_delta, self.hsv.v + v_delta);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::SetHsvHue(h_deg) => {
                self.apply_hsv(h_deg, self.hsv.s, self.hsv.v);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::StepHsvHue(deg_delta) => {
                self.apply_hsv(self.hsv.h + deg_delta, self.hsv.s, self.hsv.v);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::ToggleLock => {
                let next = !self.locks.get(self.mode);
                self.locks.set(self.mode, next);
                self.sync_channel_inputs(None);
                None
            }
            Action::SetModel(model) => {
                if self.model != model {
                    self.model = model;
                    self.sync_channel_inputs(None);
                }
                None
            }
            Action::Revert => {
                if self.color == self.original {
                    return None;
                }
                self.apply_exact_rgb(self.original);
                self.sync_all_inputs();
                Some(self.color)
            }
            Action::HexInput(raw) => {
                self.hex_input = raw;
                if let Some(rgb) = parse_hex(&self.hex_input, false) {
                    self.hex_invalid = false;
                    self.apply_user_rgb(rgb);
                    self.sync_channel_inputs(None);
                    self.emit_if_changed(prev)
                } else {
                    self.hex_invalid = !is_valid_hex_prefix(&self.hex_input);
                    None
                }
            }
            Action::HexSubmit => {
                if let Some(rgb) = parse_hex(&self.hex_input, true) {
                    self.hex_invalid = false;
                    if rgb != self.color {
                        self.apply_user_rgb(rgb);
                    }
                    self.sync_all_inputs();
                    self.emit_if_changed(prev)
                } else {
                    self.hex_invalid = true;
                    None
                }
            }
            Action::HexUnfocus => {
                let changed = if let Some(rgb) = parse_hex(&self.hex_input, true) {
                    if rgb != self.color {
                        self.apply_user_rgb(rgb);
                    }
                    self.emit_if_changed(prev)
                } else {
                    None
                };
                self.hex_invalid = false;
                self.sync_all_inputs();
                changed
            }
            Action::ChannelInput(idx, raw) => {
                if self.model == ColorModel::Oklch && idx == 0 && self.is_locked() {
                    return None;
                }
                let slot = self.channel_inputs.get_mut(idx)?;
                *slot = raw;
                let trimmed = slot.trim();
                if matches!(trimmed, "" | "-" | "." | "-.") {
                    return None;
                }
                let val = trimmed.parse::<f64>().ok()?;
                if !val.is_finite() {
                    return None;
                }
                self.apply_channel_number(idx, val);
                self.sync_hex_input();
                self.sync_channel_inputs(Some(idx));
                self.emit_if_changed(prev)
            }
            Action::ChannelCommit(idx) => {
                if self.model == ColorModel::Oklch && idx == 0 && self.is_locked() {
                    self.sync_channel_inputs(None);
                    return None;
                }
                let parsed = self
                    .channel_inputs
                    .get(idx)
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite());
                if let Some(val) = parsed {
                    let current = self.channel_value(idx);
                    if (val - current).abs() > 1e-4 {
                        self.apply_channel_number(idx, val);
                    }
                }
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
            Action::StepChannel(idx, delta) => {
                if self.model == ColorModel::Oklch && idx == 0 && self.is_locked() {
                    return None;
                }
                if idx >= 3 || !delta.is_finite() {
                    return None;
                }
                let next = self.channel_value(idx) + delta;
                self.apply_channel_number(idx, next);
                self.sync_all_inputs();
                self.emit_if_changed(prev)
            }
        }
    }

    /// Render the reusable color picker UI (foreground on active canvas paper).
    pub fn view(&self) -> Element<'_, Action> {
        view::view(self, view::ContrastView::Foreground)
    }

    /// Render the color picker for a theme Tint / fill swatch: rates active
    /// canvas ink (`mode.color([0; 3])`) on the edited fill against the 5:1
    /// target, with an inverted `Aa` specimen and no foreground-on-paper guide.
    pub fn view_for_tint(&self) -> Element<'_, Action> {
        view::view(self, view::ContrastView::Tint)
    }

    /// Render the color picker for a custom export background (Settings): rates
    /// whichever ink (`ink_canvas(color)`: Black ink or White ink) reads on the
    /// chosen background, without implying the 5:1 theme Tint rule or showing a
    /// foreground-on-paper plane guide.
    pub fn view_for_background(&self) -> Element<'_, Action> {
        view::view(self, view::ContrastView::Background)
    }

    /// Render the color picker with a compact two-canvas (Light & Dark) contrast
    /// footer for object swatches shown on both canvases:
    /// - `colors` is `[light_rgb, dark_rgb]` (Light then Dark), already resolved
    ///   for each canvas (identical `[rgb; 2]` for fixed custom colors, or
    ///   palette-adapted light/dark pairs such as untouched Ink or linked swatches)
    /// - `fill == false`: each canvas's foreground swatch on that canvas's paper
    /// - `fill == true`: each canvas's ink (black on Light, white on Dark) on that
    ///   canvas's fill swatch
    pub fn view_on_both(&self, fill: bool, colors: [[u8; 3]; 2]) -> Element<'_, Action> {
        view::view(self, view::ContrastView::Both { fill, colors })
    }

    // -----------------------------------------------------------------------
    // Internal state helpers
    // -----------------------------------------------------------------------

    /// Whether OKLCH Lightness lock is currently active for the current canvas mode.
    pub fn is_locked(&self) -> bool {
        self.locks.get(self.mode)
    }

    /// Locked theme lightness (`0.0..=1.0`) when locked, `None` when unlocked.
    pub(super) fn locked_l(&self) -> Option<f64> {
        self.is_locked().then_some(self.theme_l)
    }

    /// True when L is locked to `theme_l` and the current exact color's actual
    /// lightness differs (e.g. opened on Ink/custom color, or after exact HEX/RGB).
    pub(super) fn off_theme_l(&self) -> bool {
        self.is_locked() && (self.oklch.l - self.theme_l).abs() > 0.005
    }

    /// Whether the 2D plane currently shows the fixed-L Hue × Chroma surface
    /// (`true` when L is locked) vs the unlocked white→color→black SV surface (`false`).
    pub(super) fn uses_fixed_l_plane(&self) -> bool {
        self.is_locked()
    }

    /// Whether the gradient bar area shows the two independent fixed-L C & H sliders.
    pub(super) fn uses_oklch_sliders(&self) -> bool {
        self.model == ColorModel::Oklch || self.is_locked()
    }

    /// Active OKLCH Lightness (`0.0..=1.0`): `theme_l` when locked, exact internal `oklch.l` when unlocked.
    pub(super) fn active_l(&self) -> f64 {
        if self.is_locked() {
            self.theme_l
        } else {
            self.oklch.l
        }
    }

    fn emit_if_changed(&self, prev: Rgb) -> Option<Rgb> {
        (self.color != prev).then_some(self.color)
    }

    /// Apply OKLCH `(l, requested_c, h_rad)` with zero lightness drift and sRGB gamut mapping.
    /// Keeps `hsv.h` synced to the OKLCH hue even on neutral/black/white colors so the
    /// unlocked white→color→black plane immediately reflects hue changes.
    fn apply_oklch_exact(&mut self, l: f64, c_requested: f64, h_rad: f64) {
        let l = l.clamp(0.0, 1.0);
        let h = normalize_hue_rad(h_rad);
        let mapped = gamut_map(Oklch {
            l,
            c: c_requested,
            h,
        });
        self.color = mapped.rgb;
        self.oklch = Oklch {
            l,
            c: mapped.used_c,
            h,
        };
        self.clamped = mapped.clamped;
        self.hsv = rgb_to_hsv(mapped.rgb, oklch_hue_to_hsv_deg(h));
    }

    /// Apply exact sRGB bytes without lock projection (used by unlocked RGB/HEX and Revert).
    fn apply_exact_rgb(&mut self, rgb: Rgb) {
        self.color = rgb;
        self.oklch = rgb_to_oklch(rgb, self.oklch.h);
        self.requested_c = self.oklch.c;
        self.clamped = false;
        self.hsv = rgb_to_hsv(rgb, oklch_hue_to_hsv_deg(self.oklch.h));
    }

    /// Apply explicit exact RGB bytes from HEX, RGB channels, or host swatch/eyedropper.
    /// Always keeps exact bytes and NEVER moves `theme_l`.
    fn apply_user_rgb(&mut self, rgb: Rgb) {
        self.apply_exact_rgb(rgb);
    }

    /// Apply unlocked white→color→black (HSV SV) pick or HSV hue change
    /// (projects onto `locked_l` if called while locked).
    fn apply_hsv(&mut self, h_deg: f64, s: f64, v: f64) {
        let h = h_deg.rem_euclid(360.0);
        let s = s.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let rgb = hsv_to_rgb(h, s, v);
        if let Some(locked_l) = self.locked_l() {
            let parsed = rgb_to_oklch(rgb, self.oklch.h);
            self.requested_c = parsed.c.clamp(0.0, MAX_CHROMA);
            self.apply_oklch_exact(locked_l, self.requested_c, parsed.h);
        } else {
            self.hsv = Hsv { h, s, v };
            self.color = rgb;
            let fallback_oklch_h = rgb_to_oklch(hsv_to_rgb(h, 1.0, 1.0), self.oklch.h).h;
            self.oklch = rgb_to_oklch(rgb, fallback_oklch_h);
            self.requested_c = self.oklch.c;
            self.clamped = false;
        }
    }

    fn channel_value(&self, idx: usize) -> f64 {
        let [r, g, b] = self.color;
        match (self.model, idx) {
            (ColorModel::Oklch, 0) => self.active_l() * 100.0,
            (ColorModel::Oklch, 1) => self.oklch.c,
            (ColorModel::Oklch, 2) => rad_to_deg(self.oklch.h),
            (ColorModel::Rgb, 0) => f64::from(r),
            (ColorModel::Rgb, 1) => f64::from(g),
            (ColorModel::Rgb, 2) => f64::from(b),
            _ => 0.0,
        }
    }

    fn apply_channel_number(&mut self, idx: usize, val: f64) {
        match self.model {
            ColorModel::Oklch => match idx {
                0 => {
                    if !self.is_locked() {
                        let l = (val / 100.0).clamp(0.0, 1.0);
                        self.apply_oklch_exact(l, self.requested_c, self.oklch.h);
                    }
                }
                1 => {
                    let l = self.active_l();
                    self.requested_c = val.clamp(0.0, MAX_CHROMA);
                    self.apply_oklch_exact(l, self.requested_c, self.oklch.h);
                }
                2 => {
                    let l = self.active_l();
                    let h = deg_to_rad(val);
                    self.apply_oklch_exact(l, self.requested_c, h);
                }
                _ => {}
            },
            ColorModel::Rgb => {
                let [mut r, mut g, mut b] = self.color;
                let byte = val.round().clamp(0.0, 255.0) as u8;
                match idx {
                    0 => r = byte,
                    1 => g = byte,
                    2 => b = byte,
                    _ => return,
                }
                self.apply_user_rgb([r, g, b]);
            }
        }
    }

    fn sync_all_inputs(&mut self) {
        self.sync_hex_input();
        self.sync_channel_inputs(None);
    }

    fn sync_hex_input(&mut self) {
        self.hex_input = format_hex(self.color);
        self.hex_invalid = false;
    }

    fn sync_channel_inputs(&mut self, skip: Option<usize>) {
        let formatted = match self.model {
            ColorModel::Oklch => {
                let h_rounded = rad_to_deg(self.oklch.h).round();
                let h_display = if h_rounded >= 360.0 { 0.0 } else { h_rounded };
                [
                    format!("{:.1}", self.active_l() * 100.0),
                    format!("{:.3}", self.oklch.c),
                    format!("{h_display:.0}"),
                ]
            }
            ColorModel::Rgb => {
                let [r, g, b] = self.color;
                [r.to_string(), g.to_string(), b.to_string()]
            }
        };
        let [f0, f1, f2] = formatted;
        let [i0, i1, i2] = &mut self.channel_inputs;
        if skip != Some(0) {
            *i0 = f0;
        }
        if skip != Some(1) {
            *i1 = f1;
        }
        if skip != Some(2) {
            *i2 = f2;
        }
    }
}
