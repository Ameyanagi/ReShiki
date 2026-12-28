use super::math::{
    ContrastGrade, contrast_info, deg_to_rad, hue_preview_l, max_chroma, parse_hex, rad_to_deg,
    rasterize_fixed_l_plane, rasterize_oklch_chroma_slider, rasterize_oklch_hue_slider,
};
use super::{Action, ColorModel, Editor};
use reshiki::canvas_theme::CanvasTheme;
use reshiki::color_contrast::Oklch;
use std::f64::consts::TAU;

#[test]
fn starts_locked_to_theme_l_without_mutating_exact_initial_color() {
    let custom = [40, 84, 163];
    let theme_l = 0.52;
    let mut editor = Editor::new(custom, CanvasTheme::Light, theme_l);
    assert_eq!(editor.model, ColorModel::Oklch);
    assert!(editor.is_locked());
    assert!(editor.uses_fixed_l_plane());
    assert!(editor.uses_oklch_sliders());
    // Exact bytes and original HEX preserved on open even when off-tone.
    assert_eq!(editor.color(), custom);
    assert_eq!(editor.hex_input, "#2854A3");
    assert_eq!(editor.locked_l(), Some(theme_l));
    assert_eq!(editor.active_l(), theme_l);
    assert!(editor.off_theme_l());
    // Locked L input displays Theme L (52.0), not custom's actual ~46.0.
    assert_eq!(editor.channel_inputs[0], "52.0");

    // Unlocking never changes the art and switches numeric L to actual color L.
    let actual_l = Oklch::from_rgb(custom).l;
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(!editor.is_locked());
    assert_eq!(editor.color(), custom);
    assert!((editor.active_l() - actual_l).abs() < 1e-9);
    assert_eq!(editor.channel_inputs[0], format!("{:.1}", actual_l * 100.0));

    // Re-locking restores Theme L without changing the color.
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(editor.is_locked());
    assert_eq!(editor.color(), custom);
    assert_eq!(editor.active_l(), theme_l);
    assert_eq!(editor.channel_inputs[0], "52.0");
}

#[test]
fn black_and_white_leave_neutral_on_first_plane_gesture_without_unlock() {
    // Pure black Ink on Light with a normal theme lightness (0.50):
    // immediately shows the Theme L=50% gamut plane; first plane gesture leaves black!
    let mut ink = Editor::new([0, 0, 0], CanvasTheme::Light, 0.50);
    assert!(ink.is_locked());
    assert!(ink.uses_fixed_l_plane());
    assert_eq!(ink.color(), [0, 0, 0]);
    assert_eq!(ink.hex_input, "#000000");
    assert!(ink.off_theme_l());

    let picked = ink.update(Action::PickOklchPlane {
        h_rad: deg_to_rad(250.0),
        c: 0.14,
    });
    assert!(picked.is_some());
    assert!(ink.is_locked());
    assert_eq!(ink.oklch.l, 0.50);
    assert!(!ink.off_theme_l());
    assert!((Oklch::from_rgb(ink.color()).l - 0.50).abs() < 0.01);
    let [r, g, b] = ink.color();
    assert!(b > r && b > g);

    // Pure white on Dark with theme_l = 0.76: first plane gesture leaves white at L = 0.76!
    let mut white = Editor::new([255, 255, 255], CanvasTheme::Dark, 0.76);
    assert!(white.is_locked());
    assert_eq!(white.color(), [255, 255, 255]);
    let picked_dark = white.update(Action::PickOklchPlane {
        h_rad: deg_to_rad(175.0),
        c: 0.11,
    });
    assert!(picked_dark.is_some());
    assert_eq!(white.oklch.l, 0.76);
    assert!((Oklch::from_rgb(white.color()).l - 0.76).abs() < 0.01);
}

#[test]
fn custom_extreme_theme_l_zero_or_one_offers_optional_unlock_without_mutating() {
    // Legitimate custom theme_l = 0.0: unlock reveals SV plane without changing color.
    let mut ink = Editor::new([0, 0, 0], CanvasTheme::Light, 0.0);
    assert!(ink.is_locked());
    assert!(ink.uses_fixed_l_plane());
    assert_eq!(ink.active_l(), 0.0);
    assert_eq!(ink.update(Action::ToggleLock), None);
    assert!(!ink.is_locked());
    assert!(!ink.uses_fixed_l_plane());
    assert_eq!(ink.color(), [0, 0, 0]);
    assert!(ink.update(Action::SetHue(deg_to_rad(260.0))).is_none());
    let picked = ink.update(Action::PickHsvPlane { s: 0.75, v: 0.70 });
    assert!(picked.is_some());
    let [r, g, b] = ink.color();
    assert!(b > r && b > g);

    // Legitimate custom theme_l = 1.0: same optional unlock works for white.
    let mut paper = Editor::new([255, 255, 255], CanvasTheme::Dark, 1.0);
    assert!(paper.is_locked());
    let initial_paper_l = paper.oklch.l;
    assert!((initial_paper_l - 1.0).abs() < 1e-6);
    assert_eq!(paper.update(Action::ToggleLock), None);
    assert_eq!(paper.color(), [255, 255, 255]);
    assert_eq!(paper.update(Action::SetHue(deg_to_rad(30.0))), None);
    assert_eq!(paper.oklch.l, initial_paper_l);
    let picked_warm = paper.update(Action::PickHsvPlane { s: 0.80, v: 0.85 });
    assert!(picked_warm.is_some());
    let [wr, wg, wb] = paper.color();
    assert!(wr > wb && wr > wg);

    assert!(hue_preview_l(0.0) > 0.5);
    assert!(hue_preview_l(1.0) < 0.7);
    assert!((hue_preview_l(0.55) - 0.55).abs() < 1e-9);
}

#[test]
fn exact_hex_rgb_and_revert_stay_exact_and_never_move_theme_l() {
    let original = [0, 0, 0];
    let theme_l = 0.48;
    let mut editor = Editor::new(original, CanvasTheme::Light, theme_l);
    assert!(editor.is_locked());

    // Numeric OKLCH L edit is blocked while locked.
    assert_eq!(editor.update(Action::ChannelInput(0, "80.0".into())), None);
    assert_eq!(editor.update(Action::ChannelCommit(0)), None);
    assert_eq!(editor.update(Action::StepChannel(0, 10.0)), None);
    assert_eq!(editor.color(), original);

    // Complete 6-digit HexInput sets exact bytes immediately and does NOT alter theme_l!
    let pale_gold = [244, 227, 161];
    assert_eq!(
        editor.update(Action::HexInput("#F4E3A1".into())),
        Some(pale_gold)
    );
    assert_eq!(editor.color(), pale_gold);
    assert_eq!(editor.locked_l(), Some(theme_l));
    assert!(editor.off_theme_l());

    // Next OKLCH C/H edit while locked takes theme_l (0.48), not pale_gold's ~0.91!
    let _ = editor.update(Action::SetHue(deg_to_rad(250.0)));
    assert_eq!(editor.oklch.l, theme_l);
    assert!((Oklch::from_rgb(editor.color()).l - theme_l).abs() < 0.01);

    // Switching to RGB and editing a channel sets exact bytes and leaves theme_l untouched!
    assert_eq!(editor.update(Action::SetModel(ColorModel::Rgb)), None);
    let exact_rgb = editor.update(Action::ChannelInput(0, "250".into()));
    assert!(exact_rgb.is_some());
    assert_eq!(editor.color()[0], 250);
    assert_eq!(editor.locked_l(), Some(theme_l));

    // Subsequent OKLCH C edit returns to theme_l.
    assert_eq!(editor.update(Action::SetModel(ColorModel::Oklch)), None);
    let _ = editor.update(Action::SetChroma(0.10));
    assert_eq!(editor.oklch.l, theme_l);
    assert!((Oklch::from_rgb(editor.color()).l - theme_l).abs() < 0.01);

    // Revert restores exact original bytes without moving theme_l.
    assert_eq!(editor.update(Action::Revert), Some(original));
    assert_eq!(editor.color(), original);
    assert_eq!(editor.locked_l(), Some(theme_l));
    assert_eq!(editor.update(Action::Revert), None);
}

#[test]
fn retargeting_with_set_color_updates_theme_l_and_preserves_per_canvas_locks() {
    let mut editor = Editor::new([40, 84, 163], CanvasTheme::Light, 0.50);
    assert!(editor.is_locked());
    assert_eq!(editor.locked_l(), Some(0.50));

    // Retarget to a Tint role on Light with theme_l = 0.92: exact color preserved, theme_l updated.
    let pale_tint = [220, 239, 233];
    editor.set_color(pale_tint, CanvasTheme::Light, 0.92);
    assert_eq!(editor.color(), pale_tint);
    assert!(editor.is_locked());
    assert_eq!(editor.locked_l(), Some(0.92));

    // Unlock Light; switch to Dark with theme_l = 0.74 -> Dark stays locked independently!
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(!editor.is_locked());
    let dark_swatch = [97, 205, 181];
    editor.set_color(dark_swatch, CanvasTheme::Dark, 0.74);
    assert!(editor.is_locked());
    assert_eq!(editor.color(), dark_swatch);
    assert_eq!(editor.locked_l(), Some(0.74));

    // Switch back to Light -> Light stays unlocked; re-lock snaps locked anchor to Light's theme_l (0.44).
    editor.set_color([180, 90, 90], CanvasTheme::Light, 0.44);
    assert!(!editor.is_locked());
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(editor.is_locked());
    assert_eq!(editor.locked_l(), Some(0.44));
    assert_eq!(editor.color(), [180, 90, 90]);
}

#[test]
fn locking_switches_plane_between_sv_and_fixed_l_while_oklch_sliders_stay_fixed_l() {
    let mut editor = Editor::new([32, 128, 180], CanvasTheme::Light, 0.56);
    assert!(editor.uses_fixed_l_plane());
    assert!(editor.uses_oklch_sliders());

    assert_eq!(editor.update(Action::SetModel(ColorModel::Rgb)), None);
    assert!(editor.uses_fixed_l_plane());
    assert!(editor.uses_oklch_sliders());

    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(!editor.uses_fixed_l_plane());
    assert!(!editor.uses_oklch_sliders());

    assert_eq!(editor.update(Action::SetModel(ColorModel::Oklch)), None);
    assert!(!editor.uses_fixed_l_plane());
    assert!(editor.uses_oklch_sliders());

    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(editor.uses_fixed_l_plane());
    assert!(editor.uses_oklch_sliders());
}

#[test]
fn chroma_and_hue_sliders_are_independent_and_keep_l_fixed_locked_and_unlocked() {
    // Unlocked: C & H hold actual color L fixed and are independent of each other.
    let mut editor = Editor::new([32, 128, 180], CanvasTheme::Light, 0.50);
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(!editor.is_locked());
    let start_l = editor.oklch.l;
    let start_h = editor.oklch.h;

    let gray = editor.update(Action::SetChroma(0.0));
    assert!(gray.is_some());
    assert_eq!(editor.oklch.l, start_l);
    assert_eq!(editor.oklch.h, start_h);
    assert!((Oklch::from_rgb(editor.color()).l - start_l).abs() < 0.01);

    let restored = editor.update(Action::SetChroma(0.11));
    assert!(restored.is_some());
    assert_eq!(editor.oklch.l, start_l);
    assert_eq!(editor.oklch.h, start_h);
    assert!((editor.oklch.c - 0.11).abs() < 1e-4);

    for deg in (0..360).step_by(15) {
        let _ = editor.update(Action::SetHue(deg_to_rad(f64::from(deg))));
        assert_eq!(editor.oklch.l, start_l);
        assert!((Oklch::from_rgb(editor.color()).l - start_l).abs() < 0.015);
    }

    // Locked at arbitrary theme_l = 0.63: C & H hold theme_l fixed and remain independent.
    let mut locked = Editor::new([32, 128, 180], CanvasTheme::Light, 0.63);
    let _ = locked.update(Action::SetHue(deg_to_rad(140.0)));
    assert_eq!(locked.oklch.l, 0.63);
    let _ = locked.update(Action::SetChroma(0.12));
    assert_eq!(locked.oklch.l, 0.63);
    assert!((rad_to_deg(locked.oklch.h) - 140.0).abs() < 1e-4);
}

#[test]
fn no_lightness_drift_over_repeated_hue_and_chroma_edits() {
    let theme_l = 0.54;
    let mut editor = Editor::new([17, 126, 108], CanvasTheme::Light, theme_l);

    for i in 0..200 {
        let _ = editor.update(Action::StepHue(7.0));
        if i % 10 == 0 {
            let _ = editor.update(Action::SetChroma(0.04 + (f64::from(i % 50) * 0.004)));
        }
        assert_eq!(editor.oklch.l, theme_l);
    }
    assert!((Oklch::from_rgb(editor.color()).l - theme_l).abs() < 0.015);
}

#[test]
fn requested_chroma_recovers_across_gamut_dips_when_varying_hue() {
    let mut editor = Editor::new([190, 62, 55], CanvasTheme::Light, 0.55);
    let _ = editor.update(Action::SetHue(deg_to_rad(29.0)));
    let _ = editor.update(Action::SetChroma(0.19));

    let l_fixed = editor.oklch.l;
    assert_eq!(l_fixed, 0.55);
    assert!(editor.oklch.c > 0.17);
    assert!((editor.requested_c - 0.19).abs() < 1e-6);

    // Sweep through the cyan/teal gamut dip at ~195°.
    let _ = editor.update(Action::SetHue(deg_to_rad(195.0)));
    assert_eq!(editor.oklch.l, l_fixed);
    assert!(editor.clamped);
    assert!(editor.oklch.c < 0.13);
    assert!((editor.requested_c - 0.19).abs() < 1e-6);

    // Sweep on to blue (~264°): chroma recovers back to requested 0.19.
    let _ = editor.update(Action::SetHue(deg_to_rad(264.0)));
    assert_eq!(editor.oklch.l, l_fixed);
    assert!(!editor.clamped);
    assert!((editor.oklch.c - 0.19).abs() < 1e-4);
}

#[test]
fn tint_and_fill_contrast_rate_against_canvas_ink_not_paper() {
    let pale_tint = [220, 239, 233];
    let (vs_paper, _) = contrast_info(pale_tint, CanvasTheme::Light.background());
    let (vs_light_ink, _) = contrast_info(CanvasTheme::Light.color([0; 3]), pale_tint);
    assert!(vs_paper < 1.5);
    assert!(vs_light_ink >= reshiki::color_contrast::TEXT_TARGET);

    let light_tint_editor = Editor::new(pale_tint, CanvasTheme::Light, 0.93);
    drop(light_tint_editor.view_for_tint());
    drop(light_tint_editor.view_on_both(true, [pale_tint; 2]));

    let dark_tint = [32, 58, 52];
    let (vs_dark_paper, _) = contrast_info(dark_tint, CanvasTheme::Dark.background());
    let (vs_dark_ink, _) = contrast_info(CanvasTheme::Dark.color([0; 3]), dark_tint);
    assert!(vs_dark_paper < 2.0);
    assert!(vs_dark_ink >= reshiki::color_contrast::TEXT_TARGET);

    let dark_tint_editor = Editor::new(dark_tint, CanvasTheme::Dark, 0.32);
    drop(dark_tint_editor.view_for_tint());
    drop(dark_tint_editor.view_on_both(true, [pale_tint, dark_tint]));

    let failing_light_tint = [74, 74, 74];
    let (vs_black, _) = contrast_info(CanvasTheme::Light.color([0; 3]), failing_light_tint);
    assert!(vs_black < reshiki::color_contrast::TEXT_TARGET);
    let failing_editor = Editor::new(failing_light_tint, CanvasTheme::Light, 0.41);
    drop(failing_editor.view_for_tint());
    drop(failing_editor.view_on_both(true, [failing_light_tint; 2]));
}

#[test]
fn view_on_both_resolves_light_and_dark_colors_independently() {
    use super::view::both_side_contrast;

    // Untouched Ink is black on Light paper and white on Dark paper: neither
    // side should show 1.0:1 Low.
    let light_ink = both_side_contrast(CanvasTheme::Light, false, [0, 0, 0]);
    let dark_ink = both_side_contrast(CanvasTheme::Dark, false, [255, 255, 255]);
    assert_eq!(light_ink.fg, [0, 0, 0]);
    assert_eq!(light_ink.bg, [255, 255, 255]);
    assert_eq!(light_ink.shown, 21.0);
    assert_eq!(light_ink.grade, ContrastGrade::Aaa);
    assert_eq!(light_ink.cue, None);
    assert_eq!(dark_ink.fg, [255, 255, 255]);
    assert_eq!(dark_ink.bg, [0, 0, 0]);
    assert_eq!(dark_ink.shown, 21.0);
    assert_eq!(dark_ink.grade, ContrastGrade::Aaa);
    assert_eq!(dark_ink.cue, None);

    let ink_editor = Editor::new([0, 0, 0], CanvasTheme::Light, 0.50);
    drop(ink_editor.view_on_both(false, [[0, 0, 0], [255, 255, 255]]));

    // Linked adaptive fills rate black ink on the Light fill and white ink on
    // the Dark fill.
    let light_fill = both_side_contrast(CanvasTheme::Light, true, [220, 239, 233]);
    let dark_fill = both_side_contrast(CanvasTheme::Dark, true, [32, 58, 52]);
    assert_eq!(light_fill.fg, [0, 0, 0]);
    assert_eq!(light_fill.bg, [220, 239, 233]);
    assert_eq!(light_fill.grade, ContrastGrade::Aaa);
    assert_eq!(dark_fill.fg, [255, 255, 255]);
    assert_eq!(dark_fill.bg, [32, 58, 52]);
    assert_eq!(dark_fill.grade, ContrastGrade::Aaa);
    drop(ink_editor.view_on_both(true, [[220, 239, 233], [32, 58, 52]]));

    // Fixed custom RGB uses the same swatch on both sides and spells out
    // "Large" (instead of "Lg") when contrast is between 3:1 and 4.5:1.
    let mid_gray = [135, 135, 135];
    let light_fixed = both_side_contrast(CanvasTheme::Light, false, mid_gray);
    let dark_fixed = both_side_contrast(CanvasTheme::Dark, false, mid_gray);
    assert_eq!(light_fixed.grade, ContrastGrade::Large);
    assert_eq!(light_fixed.cue, Some("Large"));
    assert!(light_fixed.tip.contains("OK for lines (≥ 3:1)"));
    assert_eq!(dark_fixed.grade, ContrastGrade::Aa);
    assert_eq!(dark_fixed.cue, None);
    let fixed_editor = Editor::new(mid_gray, CanvasTheme::Light, 0.50);
    drop(fixed_editor.view_on_both(false, [mid_gray; 2]));
}

#[test]
fn export_background_uses_ink_canvas_across_both_paper_extremes() {
    use reshiki::canvas_theme::ink_canvas;

    // Pale/white export background -> Black ink (CanvasTheme::Light) with high contrast (21:1).
    for pale in [[255, 255, 255], [244, 240, 230]] {
        let chosen = ink_canvas(pale);
        assert_eq!(chosen, CanvasTheme::Light);
        let (ratio, _) = contrast_info(chosen.color([0; 3]), pale);
        assert!(ratio > 18.0);
        let ed = Editor::new(pale, CanvasTheme::Light, 0.95);
        drop(ed.view_for_background());
    }

    // Dark/black export background -> White ink (CanvasTheme::Dark) with high contrast (21:1).
    for dark in [[0, 0, 0], [22, 26, 32]] {
        let chosen = ink_canvas(dark);
        assert_eq!(chosen, CanvasTheme::Dark);
        let (ratio, _) = contrast_info(chosen.color([0; 3]), dark);
        assert!(ratio > 14.0);
        let ed = Editor::new(dark, CanvasTheme::Dark, 0.15);
        drop(ed.view_for_background());
    }

    // Midtone export background picks whichever ink has higher contrast (>= sqrt(21) ~ 4.58).
    let mid = [118, 122, 128];
    let chosen = ink_canvas(mid);
    let (ratio, _) = contrast_info(chosen.color([0; 3]), mid);
    assert!(ratio >= 4.5);
    let ed = Editor::new(mid, CanvasTheme::Light, 0.56);
    drop(ed.view_for_background());
}

#[test]
fn input_parsing_model_switch_and_revert_return_values() {
    let original = [17, 126, 108];
    let mut editor = Editor::new(original, CanvasTheme::Light, 0.52);

    assert_eq!(editor.update(Action::SetModel(ColorModel::Rgb)), None);
    assert_eq!(editor.update(Action::SetModel(ColorModel::Oklch)), None);
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(editor.is_locked());

    assert_eq!(editor.update(Action::HexInput("#12".into())), None);
    assert!(!editor.hex_invalid);
    assert_eq!(editor.update(Action::HexInput("#ZZZZZZ".into())), None);
    assert!(editor.hex_invalid);

    assert_eq!(editor.update(Action::HexUnfocus), None);
    assert!(!editor.hex_invalid);
    assert_eq!(editor.hex_input, "#117E6C");

    assert_eq!(editor.update(Action::HexInput("#f0a".into())), None);
    assert_eq!(editor.update(Action::HexSubmit), Some([255, 0, 170]));
    assert_eq!(editor.hex_input, "#FF00AA");

    let _ = editor.update(Action::ChannelInput(2, "400".into()));
    assert!((rad_to_deg(editor.oklch.h) - 40.0).abs() < 1e-6);
    assert!((0.0..TAU).contains(&editor.oklch.h));

    assert_eq!(editor.update(Action::Revert), Some(original));
    assert_eq!(editor.color(), original);
    assert_eq!(editor.locked_l(), Some(0.52));
    assert_eq!(editor.update(Action::Revert), None);
}

#[test]
fn fixed_l_plane_picking_and_rasterizers_work_across_light_and_dark_extremes() {
    let mut editor = Editor::new([40, 120, 200], CanvasTheme::Dark, 0.72);
    assert!(editor.is_locked());

    let picked = editor.update(Action::PickOklchPlane {
        h_rad: deg_to_rad(180.0),
        c: 0.39,
    });
    assert!(picked.is_some());
    assert_eq!(editor.oklch.l, 0.72);
    assert!(editor.clamped);
    let ridge = max_chroma(0.72, deg_to_rad(180.0));
    assert!((editor.oklch.c - ridge).abs() < 1e-4);

    for l in [0.0, 0.25, 0.55, 0.85, 1.0] {
        let plane = rasterize_fixed_l_plane(l);
        assert!(!plane.rgba.is_empty());
        let (c_bar, frac) = rasterize_oklch_chroma_slider(l, 1.2, true);
        assert!(!c_bar.is_empty());
        assert!((0.0..=1.0).contains(&frac));
        let h_bar = rasterize_oklch_hue_slider(l);
        assert!(!h_bar.is_empty());
    }

    let (r_light, g_light) = contrast_info([0, 0, 0], CanvasTheme::Light.background());
    assert!(r_light > 20.9 && g_light == ContrastGrade::Aaa);
    let (r_dark, g_dark) = contrast_info([0, 0, 0], CanvasTheme::Dark.background());
    assert!((r_dark - 1.0).abs() < 1e-6 && g_dark == ContrastGrade::Low);

    assert_eq!(parse_hex("#117e6c", false), Some([17, 126, 108]));
    assert_eq!(parse_hex("0f8", true), Some([0, 255, 136]));
    assert_eq!(parse_hex("0f8", false), None);
}

#[test]
fn editor_clone_debug_and_view_build_cleanly() {
    let editor = Editor::new([32, 80, 145], CanvasTheme::Light, 0.48);
    let cloned = editor.clone();
    assert_eq!(editor.color(), cloned.color());
    assert!(!format!("{editor:?}").is_empty());
    drop(editor.view());
    drop(editor.view_for_tint());
    drop(editor.view_on_both(false, [[32, 80, 145]; 2]));
    drop(editor.view_on_both(true, [[220, 239, 233], [32, 58, 52]]));

    let mut dark = Editor::new([140, 210, 195], CanvasTheme::Dark, 0.78);
    let _ = dark.update(Action::ToggleLock);
    drop(dark.view());
    let _ = dark.update(Action::SetModel(ColorModel::Rgb));
    drop(dark.view());
}

#[test]
fn set_original_restores_before_chip_and_set_color_resets_clamped_request() {
    let seed = [17, 126, 108];
    let mut editor = Editor::new(seed, CanvasTheme::Light, 0.55);

    // Push requested chroma past the cyan gamut ridge at ~195°.
    let _ = editor.update(Action::SetHue(deg_to_rad(195.0)));
    let _ = editor.update(Action::SetChroma(0.24));
    assert!(editor.clamped);
    assert!(editor.requested_c > editor.oklch.c + 0.02);
    let edited = editor.color();
    let in_gamut_c = editor.oklch.c;
    assert_ne!(edited, seed);

    // Reopening a session on the exact same RGB and canvas mode clears the
    // stale out-of-gamut request so varying hue won't jump back to 0.24.
    editor.set_color(edited, CanvasTheme::Light, 0.55);
    assert!(!editor.clamped);
    assert!((editor.requested_c - in_gamut_c).abs() < 1e-12);
    assert_eq!(editor.color(), edited);

    // Restoring the saved before-palette seed after `set_color` updates only
    // `original`, keeping current color/inputs intact while making Revert work.
    editor.set_original(seed);
    assert_eq!(editor.original, seed);
    assert_eq!(editor.color(), edited);
    assert!(!editor.clamped);

    // Varying hue uses the reset chroma rather than the stale 0.24 request.
    let _ = editor.update(Action::SetHue(deg_to_rad(264.0)));
    assert!((editor.oklch.c - in_gamut_c).abs() < 1e-4);

    // Revert returns to the saved before-palette seed and is idempotent.
    assert_eq!(editor.update(Action::Revert), Some(seed));
    assert_eq!(editor.color(), seed);
    assert_eq!(editor.update(Action::Revert), None);
}

#[test]
fn untouched_channel_commit_never_rewrites_exact_color_or_applies_theme_l() {
    // Exact off-theme RGB with non-integer H and rounded C & L display text.
    let exact = [47, 124, 193];
    let theme_l = 0.48;
    let mut editor = Editor::new(exact, CanvasTheme::Light, theme_l);
    assert!(editor.is_locked() && editor.off_theme_l());

    let orig = editor.oklch;
    let disp_c: f64 = editor.channel_inputs[1].parse().unwrap();
    let disp_h: f64 = editor.channel_inputs[2].parse().unwrap();
    assert!((disp_c - orig.c).abs() > 1e-4);
    assert!((disp_h - rad_to_deg(orig.h)).abs() > 0.1);

    // Untouched commit or identical-text input under lock must be a no-op.
    for idx in 0..3 {
        let shown = editor.channel_inputs[idx].clone();
        assert_eq!(editor.update(Action::ChannelInput(idx, shown)), None);
        assert_eq!(editor.update(Action::ChannelCommit(idx)), None);
        assert_eq!(
            (
                editor.color(),
                editor.oklch.l,
                editor.oklch.c,
                editor.oklch.h
            ),
            (exact, orig.l, orig.c, orig.h)
        );
    }

    // Unlocking L exposes rounded actual L; untouched commits stay no-ops.
    assert_eq!(editor.update(Action::ToggleLock), None);
    let disp_l: f64 = editor.channel_inputs[0].parse().unwrap();
    assert!((disp_l - orig.l * 100.0).abs() > 1e-4);
    for idx in 0..3 {
        assert_eq!(editor.update(Action::ChannelCommit(idx)), None);
        assert_eq!((editor.color(), editor.oklch.l), (exact, orig.l));
    }

    // Real typing still updates color and commit normalizes only that field.
    assert!(
        editor
            .update(Action::ChannelInput(0, "65".into()))
            .is_some()
    );
    assert_eq!(editor.update(Action::ChannelCommit(0)), None);
    assert_eq!(editor.channel_inputs[0], "65.0");

    assert_eq!(editor.update(Action::ToggleLock), None);
    assert!(
        editor
            .update(Action::ChannelInput(2, "145".into()))
            .is_some()
    );
    assert_eq!(editor.oklch.l, theme_l);
    assert!(
        editor
            .update(Action::ChannelInput(1, "0.12".into()))
            .is_some()
    );
    let edited = editor.color();
    // Committing H leaves an in-progress C edit untouched; committing C normalizes it.
    assert_eq!(editor.update(Action::ChannelInput(1, "".into())), None);
    assert_eq!(editor.update(Action::ChannelCommit(2)), None);
    assert_eq!(editor.channel_inputs[1], "");
    assert_eq!(editor.update(Action::ChannelCommit(1)), None);
    assert_eq!(editor.color(), edited);
    assert_eq!(editor.channel_inputs[1], "0.120");
}
