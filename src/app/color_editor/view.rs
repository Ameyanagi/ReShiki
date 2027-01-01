//! Native iced 0.14 widgets and layout for the reusable color editor.
use super::math::{
    ContrastGrade, HSV_PLANE_H, HSV_PLANE_W, OKLCH_PLANE_H, OKLCH_PLANE_W, SLIDER_H, SLIDER_W,
    contrast_info, hsv_aa_contours, hsv_to_rgb, hue_preview_l, max_chroma, peak_chroma,
    plane_scale_c, prefers_dark_ink, rad_to_deg, rasterize_fixed_l_plane, rasterize_hsv_hue_slider,
    rasterize_hsv_plane, rasterize_oklch_chroma_slider, rasterize_oklch_hue_slider,
};
use super::{Action, ColorModel, Editor};
use crate::app::workspace;
use crate::appearance::{from_rgb, input_style, is_dark, panel_colors, readable};
use iced::advanced::Renderer as _;
use iced::advanced::graphics::geometry::Renderer as _;
use iced::advanced::widget::operation::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::widget::{Space, button, canvas, column, container, image, row, text, tooltip};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Renderer, Size,
    Theme, Vector, keyboard, touch,
};
use reshiki::color_contrast::{Oklch, Rgb};
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

const PLANE_H_TWO_SLIDERS: f32 = 112.0;
const PLANE_H_ONE_SLIDER: f32 = 134.0;
const SLIDER_HIT_H: f32 = 18.0;
const SLIDER_TRACK_H: f32 = 12.0;
const SLIDER_INSET: f32 = 8.5;

/// Contrast evaluation mode for [`view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContrastView {
    /// Foreground color on active canvas paper (`mode.background()`), with AA plane guide.
    Foreground,
    /// Theme tint / fill swatch behind active canvas ink (`mode.color([0; 3])`), 5:1 target.
    Tint,
    /// Settings custom export background: rates `ink_canvas(color)` (Black or White ink) on bg.
    Background,
    /// Object swatch on both Light and Dark canvases (`colors` is `[light, dark]`,
    /// `fill = true` rates each canvas's ink on that canvas's fill).
    Both { fill: bool, colors: [[u8; 3]; 2] },
}

pub(super) fn view(editor: &Editor, contrast_view: ContrastView) -> Element<'_, Action> {
    let fixed_l_plane = editor.uses_fixed_l_plane();
    let oklch_sliders = editor.uses_oklch_sliders();
    let show_paper_contour = matches!(
        contrast_view,
        ContrastView::Foreground | ContrastView::Both { fill: false, .. }
    );

    let plane = view_plane(editor, fixed_l_plane, oklch_sliders, show_paper_contour);
    let sliders = view_sliders(editor, oklch_sliders);
    let main_row = view_swatch_and_hex(editor);
    let model_bar = view_model_bar(editor);
    let channels = view_channels(editor);
    let contrast_row = match contrast_view {
        ContrastView::Foreground => view_contrast(editor),
        ContrastView::Tint => view_contrast_ink(editor, true),
        ContrastView::Background => view_contrast_ink(editor, false),
        ContrastView::Both { fill, colors } => view_contrast_both(fill, colors),
    };

    column![
        plane,
        sliders,
        main_row,
        column![model_bar, channels].spacing(5),
        hairline(),
        contrast_row,
    ]
    .spacing(6)
    .width(Length::Fill)
    .into()
}

fn view_plane(
    editor: &Editor,
    fixed_l_plane: bool,
    two_sliders: bool,
    show_paper_contour: bool,
) -> Element<'_, Action> {
    let active_l = editor.active_l();
    let height = if two_sliders {
        PLANE_H_TWO_SLIDERS
    } else {
        PLANE_H_ONE_SLIDER
    };
    let (name, value) = if fixed_l_plane {
        let l_str = format_theme_l_pct(active_l);
        let cur_l_pct = editor.oklch.l * 100.0;
        let h_deg = rad_to_deg(editor.oklch.h).round();
        let name = if peak_chroma(active_l) < 0.01 {
            let extreme = if active_l < 0.5 { "black" } else { "white" };
            format!("Theme Lightness is {l_str} ({extreme}); unlock L to pick chromatic colors")
        } else if editor.off_theme_l() {
            format!(
                "OKLCH Hue and Chroma at Theme Lightness {l_str} (current exact color is L {cur_l_pct:.1}%; next edit uses Theme L)"
            )
        } else {
            format!("OKLCH Hue and Chroma at Theme Lightness {l_str}")
        };
        let value = format!(
            "Theme L {l_str}, Current L {cur_l_pct:.1}%, Hue {h_deg:.0} degrees, Chroma {:.3}, {}",
            editor.oklch.c,
            super::math::format_hex(editor.color)
        );
        (name, value)
    } else {
        (
            String::from("Saturation and brightness (white to color to black)"),
            format!(
                "Saturation {:.0}%, Brightness {:.0}%, Hue {:.0} degrees, {}",
                editor.hsv.s * 100.0,
                editor.hsv.v * 100.0,
                editor.hsv.h.round(),
                super::math::format_hex(editor.color)
            ),
        )
    };

    let program = PlaneProgram {
        fixed_l_plane,
        l: active_l,
        h_rad: editor.oklch.h,
        displayed_c: editor.oklch.c,
        hsv_h: editor.hsv.h,
        hsv_s: editor.hsv.s,
        hsv_v: editor.hsv.v,
        color: editor.color,
        contour_bg: show_paper_contour.then(|| editor.mode.background()),
    };

    let plane_widget = focus_control(
        "color-editor-plane",
        name,
        Some(value),
        if fixed_l_plane {
            plane_oklch_keys
        } else {
            plane_hsv_keys
        },
        layered_canvas(program).width(Length::Fill).height(height),
    );

    if fixed_l_plane && peak_chroma(active_l) < 0.01 {
        let extreme = if active_l < 0.5 { "black" } else { "white" };
        let label = format!("Unlock L to leave {extreme}");
        let unlock_btn = reshiki::accessibility::button(
            "color-editor-plane-unlock",
            format!("Unlock OKLCH Lightness to leave {extreme}"),
            row![
                canvas(LockIcon {
                    locked: false,
                    accent: true,
                })
                .width(12)
                .height(12),
                text(label).size(11.5),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([5, 11])
        .style(plane_unlock_button_style)
        .on_press(Action::ToggleLock);

        let overlay = container(unlock_btn)
            .width(Length::Fill)
            .height(height)
            .center_x(Length::Fill)
            .center_y(height);

        iced::widget::stack![plane_widget, overlay]
            .width(Length::Fill)
            .height(height)
            .into()
    } else {
        plane_widget
    }
}

fn view_sliders(editor: &Editor, oklch_sliders: bool) -> Element<'_, Action> {
    let active_l = editor.active_l();
    let l_role = if editor.is_locked() {
        "locked"
    } else {
        "fixed"
    };
    let achromatic_extreme = peak_chroma(active_l) < 0.01;
    let locked = editor.is_locked();
    if oklch_sliders {
        let c_tip = if achromatic_extreme && locked {
            "Chroma (C) · locked at black/white where chroma is 0; unlock L to pick colors"
        } else if achromatic_extreme {
            "Chroma (C, fixed L) · pure black/white has zero chroma; drag the plane or adjust L first"
        } else {
            "Chroma (C) · adjusts saturation while keeping Lightness L fixed"
        };
        let h_tip = if achromatic_extreme && locked {
            "Hue (H) · locked at black/white where hue has no visible effect; unlock L first"
        } else if achromatic_extreme {
            "Hue (H, fixed L) · pre-selects hue for the plane; drag the plane or adjust L to leave black/white"
        } else {
            "Hue (H) · rotates hue while keeping Lightness L fixed"
        };
        let c_slider = row![
            hint(
                text("C").size(11).width(12).style(muted_text),
                c_tip,
                tooltip::Position::Top,
            ),
            focus_control(
                "color-editor-chroma",
                format!(
                    "OKLCH Chroma at {l_role} Lightness {:.1}%",
                    active_l * 100.0
                ),
                Some(format!("{:.3}", editor.oklch.c)),
                chroma_slider_keys,
                layered_canvas(SliderProgram::OklchChroma {
                    l: active_l,
                    h_rad: editor.oklch.h,
                    requested_c: editor.requested_c,
                    clamped: editor.clamped,
                    color: editor.color,
                })
                .width(Length::Fill)
                .height(SLIDER_HIT_H),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let h_slider = row![
            hint(
                text("H").size(11).width(12).style(muted_text),
                h_tip,
                tooltip::Position::Top,
            ),
            focus_control(
                "color-editor-hue",
                format!("OKLCH Hue at {l_role} Lightness {:.1}%", active_l * 100.0),
                Some(format!("{:.0}°", rad_to_deg(editor.oklch.h).round())),
                hue_slider_keys,
                layered_canvas(SliderProgram::OklchHue {
                    l: active_l,
                    h_rad: editor.oklch.h,
                })
                .width(Length::Fill)
                .height(SLIDER_HIT_H),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        column![c_slider, h_slider].spacing(4).into()
    } else {
        row![
            hint(
                text("H").size(11).width(12).style(muted_text),
                "Hue (H)",
                tooltip::Position::Top,
            ),
            focus_control(
                "color-editor-hue",
                "Hue",
                Some(format!("{:.0}°", editor.hsv.h.round())),
                hsv_hue_slider_keys,
                layered_canvas(SliderProgram::HsvHue {
                    h_deg: editor.hsv.h
                })
                .width(Length::Fill)
                .height(SLIDER_HIT_H),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    }
}

fn view_swatch_and_hex(editor: &Editor) -> Element<'_, Action> {
    let dirty = editor.color != editor.original;
    let orig_hex = super::math::format_hex(editor.original);
    let curr_hex = super::math::format_hex(editor.color);
    let orig_rgb = editor.original;
    let curr_rgb = editor.color;

    let revert_ink = if prefers_dark_ink(orig_rgb) {
        Color::from_rgb8(24, 28, 34)
    } else {
        Color::WHITE
    };
    let revert_label = if dirty {
        format!("Revert to original color {orig_hex}")
    } else {
        format!("Original color {orig_hex}")
    };

    let orig_btn = reshiki::accessibility::button(
        "color-editor-revert",
        revert_label.clone(),
        container(if dirty {
            Element::from(canvas(RevertIcon(revert_ink)).width(12).height(12))
        } else {
            Space::new().width(12).height(12).into()
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(0)
    .style(move |_, _| button::Style {
        background: Some(from_rgb(orig_rgb).into()),
        border: Border {
            radius: iced::border::Radius {
                top_left: 5.0,
                bottom_left: 5.0,
                top_right: 0.0,
                bottom_right: 0.0,
            },
            ..Default::default()
        },
        ..Default::default()
    })
    .on_press_maybe(dirty.then_some(Action::Revert));

    let compare = container(
        row![
            hint(orig_btn, revert_label, tooltip::Position::Top),
            hint(
                container(Space::new().width(Length::Fill).height(Length::Fill))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(from_rgb(curr_rgb).into()),
                        border: Border {
                            radius: iced::border::Radius {
                                top_left: 0.0,
                                bottom_left: 0.0,
                                top_right: 5.0,
                                bottom_right: 5.0,
                            },
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
                format!("Current {curr_hex}"),
                tooltip::Position::Top,
            ),
        ]
        .width(52)
        .height(26),
    )
    .padding(1)
    .style(|theme| container::Style {
        border: Border {
            color: swatch_border(theme),
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    });

    let invalid = editor.hex_invalid;
    let hex_field = container(
        row![
            text("HEX").size(10).style(muted_text),
            reshiki::accessibility::text_input(
                "color-editor-hex",
                "Hex color value",
                "#117E6C",
                &editor.hex_input,
            )
            .size(12)
            .padding([4, 2])
            .width(Length::Fill)
            .style(borderless_input)
            .on_input(Action::HexInput)
            .on_submit(Action::HexSubmit)
            .on_unfocus(Action::HexUnfocus),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .height(28)
    .width(Length::Fill)
    .padding([0, 7])
    .style(move |theme| field_box_style(theme, invalid, false));

    row![compare, hex_field]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
}

fn view_model_bar(editor: &Editor) -> Element<'_, Action> {
    let seg_btn = |id: &'static str, label: &'static str, model: ColorModel| {
        let selected = editor.model == model;
        reshiki::accessibility::button(
            id,
            format!("{label} color channels"),
            text(label).size(10.5),
        )
        .checked(selected)
        .padding([2, 8])
        .style(workspace::segment(selected))
        .on_press(Action::SetModel(model))
    };

    let seg = container(
        row![
            seg_btn("color-editor-model-oklch", "OKLCH", ColorModel::Oklch),
            seg_btn("color-editor-model-rgb", "RGB", ColorModel::Rgb),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(workspace::segment_track);

    let status: Element<'_, Action> = if let Some(locked_l) = editor.locked_l() {
        let l_str = format_theme_l_pct(locked_l);
        let cur_l_pct = editor.oklch.l * 100.0;
        let locked_extreme = peak_chroma(locked_l) < 0.01;
        let off_tone = editor.off_theme_l();
        let warn_border = editor.clamped || locked_extreme || off_tone;
        let (label, name, tip_text) = if locked_extreme {
            let end = if locked_l < 0.5 { "0%" } else { "100%" };
            let extreme = if locked_l < 0.5 { "black" } else { "white" };
            (
                format!("Unlock L ({end})"),
                format!("Unlock Lightness (Theme L is {end} {extreme}; no chroma available)"),
                format!(
                    "Theme lightness is {end} ({extreme}, zero chroma) · click to unlock L and pick colors"
                ),
            )
        } else if off_tone {
            (
                format!("Theme L {l_str}"),
                format!(
                    "Unlock Theme Lightness {l_str} (current color is L {cur_l_pct:.1}%; next C, H, or plane edit takes Theme L)"
                ),
                format!(
                    "Current exact color is L {cur_l_pct:.1}% · next C, H, or plane edit takes Theme L {l_str} · click to unlock"
                ),
            )
        } else if editor.clamped {
            (
                format!("Theme L {l_str}"),
                format!("Unlock Theme Lightness ({l_str})"),
                format!(
                    "Locked to Theme L {l_str} (chroma gamut-mapped to sRGB) · click to unlock"
                ),
            )
        } else {
            (
                format!("Theme L {l_str}"),
                format!("Unlock Theme Lightness ({l_str})"),
                format!("Locked to Theme L {l_str} · click to unlock for manual L"),
            )
        };
        let pill = reshiki::accessibility::button(
            "color-editor-lock-pill",
            name,
            row![
                canvas(LockIcon {
                    locked: true,
                    accent: true,
                })
                .width(11)
                .height(11),
                text(label).size(10.5),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .checked(true)
        .padding([3, 7])
        .style(move |theme, status| lock_pill_style(theme, status, warn_border))
        .on_press(Action::ToggleLock);
        hint(pill, tip_text, tooltip::Position::Top).into()
    } else if editor.model == ColorModel::Oklch && editor.clamped {
        text("sRGB clamped").size(10.5).style(warning_text).into()
    } else if editor.model == ColorModel::Oklch && peak_chroma(editor.active_l()) < 0.01 {
        hint(
            text("Drag plane or set L").size(10.5).style(muted_text),
            "Pure black and white have zero chroma at fixed L · drag the color plane or adjust L to pick a color",
            tooltip::Position::Top,
        )
        .into()
    } else {
        let hint_str = match editor.model {
            ColorModel::Oklch => "L% · C · H°",
            ColorModel::Rgb => "0–255",
        };
        text(hint_str).size(10.5).style(muted_text).into()
    };

    row![seg, Space::new().width(Length::Fill), status]
        .spacing(6)
        .align_y(Alignment::Center)
        .height(24)
        .into()
}

fn view_channels(editor: &Editor) -> Element<'_, Action> {
    let [v0, v1, v2] = &editor.channel_inputs;
    match editor.model {
        ColorModel::Oklch => {
            let locked = editor.is_locked();
            let theme_str = format_theme_l_pct(editor.theme_l);
            let cur_l_pct = editor.oklch.l * 100.0;
            let locked_extreme = locked && peak_chroma(editor.theme_l) < 0.01;
            let lock_name = if locked_extreme {
                format!("Unlock Lightness (Theme L is {theme_str}; unlock to leave black/white)")
            } else if editor.off_theme_l() {
                format!(
                    "Unlock Theme L {theme_str} (current color is L {cur_l_pct:.1}%; next C/H/plane edit uses Theme L)"
                )
            } else if locked {
                format!("Unlock Theme Lightness ({theme_str})")
            } else {
                format!("Lock to Theme Lightness ({theme_str})")
            };
            let l_aria = if locked_extreme {
                format!("Theme Lightness {theme_str} (locked at black/white; unlock L to edit)")
            } else if editor.off_theme_l() {
                format!(
                    "Theme Lightness {theme_str} locked (current exact color is L {cur_l_pct:.1}%; next C/H/plane edit takes Theme L)"
                )
            } else if locked {
                format!("Theme Lightness {theme_str} (locked)")
            } else {
                String::from("OKLCH Lightness percent (0 to 100)")
            };
            let lock_btn = hint(
                reshiki::accessibility::button(
                    "color-editor-lock",
                    lock_name.clone(),
                    container(
                        canvas(LockIcon {
                            locked,
                            accent: locked,
                        })
                        .width(12)
                        .height(12),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
                )
                .checked(locked)
                .width(18)
                .height(18)
                .padding(0)
                .style(move |theme, status| lock_icon_button_style(theme, status, locked))
                .on_press(Action::ToggleLock),
                lock_name,
                tooltip::Position::Top,
            );

            let l_box = channel_box(
                0,
                "L",
                "color-editor-l",
                l_aria,
                v0,
                0.35,
                locked,
                Some(lock_btn.into()),
                13,
            );
            let c_box = channel_box(
                1,
                "C",
                "color-editor-c",
                "OKLCH Chroma (0 to 0.4)",
                v1,
                0.0012,
                false,
                None,
                10,
            );
            let h_box = channel_box(
                2,
                "H",
                "color-editor-h",
                "OKLCH Hue degrees (0 to 360)",
                v2,
                1.0,
                false,
                None,
                9,
            );
            row![l_box, c_box, h_box].spacing(5).into()
        }
        ColorModel::Rgb => {
            let r_box = channel_box(
                0,
                "R",
                "color-editor-r",
                "Red channel (0 to 255)",
                v0,
                1.0,
                false,
                None,
                1,
            );
            let g_box = channel_box(
                1,
                "G",
                "color-editor-g",
                "Green channel (0 to 255)",
                v1,
                1.0,
                false,
                None,
                1,
            );
            let b_box = channel_box(
                2,
                "B",
                "color-editor-b",
                "Blue channel (0 to 255)",
                v2,
                1.0,
                false,
                None,
                1,
            );
            row![r_box, g_box, b_box].spacing(5).into()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn channel_box<'a>(
    idx: usize,
    label: &'static str,
    id: &'static str,
    aria_name: impl Into<String>,
    value: &'a str,
    drag_scale: f64,
    locked: bool,
    extra: Option<Element<'a, Action>>,
    portion: u16,
) -> Element<'a, Action> {
    let lbl: Element<'a, Action> = if locked {
        text(label).size(10.5).style(muted_text).into()
    } else {
        canvas(ScrubLabel {
            idx,
            label,
            scale: drag_scale,
        })
        .width(11)
        .height(24)
        .into()
    };

    let input = reshiki::accessibility::text_input(id, aria_name, "", value)
        .size(11.5)
        .padding([4, 1])
        .width(Length::Fill)
        .style(move |theme, status| {
            let mut s = borderless_input(theme, status);
            if locked {
                s.value = panel_colors(theme).disabled;
            }
            s
        })
        .on_input_maybe((!locked).then_some(move |s| Action::ChannelInput(idx, s)))
        .on_submit_maybe((!locked).then_some(Action::ChannelCommit(idx)))
        .on_unfocus(Action::ChannelCommit(idx));

    let mut items = row![lbl].spacing(2).align_y(Alignment::Center);
    if let Some(extra) = extra {
        items = items.push(extra);
    }
    items = items.push(input);

    container(items)
        .height(28)
        .width(Length::FillPortion(portion))
        .padding([0, 5])
        .style(move |theme| field_box_style(theme, false, locked))
        .into()
}

fn view_contrast(editor: &Editor) -> Element<'_, Action> {
    let bg = editor.mode.background();
    let fg = editor.color;
    let (ratio, grade) = contrast_info(fg, bg);
    let ratio_str = if ratio >= 10.0 {
        format!("{ratio:.1}:1")
    } else {
        format!("{ratio:.2}:1")
    };
    let mode_label = match editor.mode {
        reshiki::canvas_theme::CanvasTheme::Light => "Light",
        reshiki::canvas_theme::CanvasTheme::Dark => "Dark",
    };

    let specimen = container(
        text("Aa")
            .size(11)
            .color(from_rgb(fg))
            .center()
            .width(Length::Fill),
    )
    .width(28)
    .height(20)
    .center_y(20)
    .style(move |theme| container::Style {
        background: Some(from_rgb(bg).into()),
        border: Border {
            color: swatch_border(theme),
            width: 1.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    });

    let badge_tip = match grade {
        ContrastGrade::Aaa => format!("Passes WCAG AAA (≥ 7:1) on {mode_label} canvas"),
        ContrastGrade::Aa => format!("Passes WCAG AA (≥ 4.5:1) on {mode_label} canvas"),
        ContrastGrade::Large => format!("Passes WCAG AA Large (≥ 3:1) on {mode_label} canvas"),
        ContrastGrade::Low => format!("Below WCAG AA (< 3:1) on {mode_label} canvas"),
    };

    let badge = hint(
        container(text(grade.label()).size(10.5))
            .height(20)
            .padding([0, 7])
            .center_y(20)
            .style(move |theme| badge_style(theme, grade)),
        badge_tip,
        tooltip::Position::Top,
    );

    row![
        specimen,
        text(ratio_str).size(11.5),
        text(mode_label).size(10.5).style(muted_text),
        Space::new().width(Length::Fill),
        badge,
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .height(22)
    .into()
}

/// Ink-on-swatch contrast footer shared by [`ContrastView::Tint`] (active canvas
/// ink vs. 5:1 theme Tint target) and [`ContrastView::Background`] (`ink_canvas`
/// Black/White ink on a custom export background, no 5:1 target rule).
fn view_contrast_ink(editor: &Editor, tint_target: bool) -> Element<'_, Action> {
    let fill = editor.color;
    let (ink, id, label) = if tint_target {
        (
            editor.mode.color([0; 3]),
            "color-editor-contrast-tint",
            "Ink",
        )
    } else {
        let ink_mode = reshiki::canvas_theme::ink_canvas(fill);
        (
            ink_mode.color([0; 3]),
            "color-editor-contrast-bg",
            if ink_mode.is_dark() {
                "White ink"
            } else {
                "Black ink"
            },
        )
    };
    let (ratio, _) = contrast_info(ink, fill);
    // Round down to one decimal so 4.99 never displays as 5.0.
    let shown = (ratio * 10.0).floor() / 10.0;

    let specimen = container(
        text("Aa")
            .size(11)
            .color(from_rgb(ink))
            .center()
            .width(Length::Fill),
    )
    .width(28)
    .height(20)
    .center_y(20)
    .style(move |theme| container::Style {
        background: Some(from_rgb(fill).into()),
        border: Border {
            color: swatch_border(theme),
            width: 1.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    });

    let (ratio_el, trailing, tip) = if tint_target {
        let passes = ratio >= reshiki::color_contrast::TEXT_TARGET;
        let mode_label = match editor.mode {
            reshiki::canvas_theme::CanvasTheme::Light => "Light",
            reshiki::canvas_theme::CanvasTheme::Dark => "Dark",
        };
        let ratio_el = if passes {
            text(format!("{shown:.1}:1")).size(11.5)
        } else {
            text(format!("{shown:.1}:1")).size(11.5).style(danger_text)
        };
        let target_el: Element<'_, Action> = if passes {
            text("5:1 OK").size(10.5).style(pass_text).into()
        } else {
            text("< 5:1").size(10.5).style(danger_text).into()
        };
        let tip = if passes {
            format!("{mode_label} ink on fill · {shown:.1}:1 (meets ≥ 5:1 tint target)")
        } else {
            format!("{mode_label} ink on fill · {shown:.1}:1 (below 5:1 tint target)")
        };
        (ratio_el, Some(target_el), tip)
    } else {
        (
            text(format!("{shown:.1}:1")).size(11.5),
            None,
            format!("{label} on export background · {shown:.1}:1"),
        )
    };

    let mut content = row![specimen, ratio_el, text(label).size(10.5).style(muted_text)]
        .spacing(6)
        .align_y(Alignment::Center)
        .height(22);
    if let Some(target_el) = trailing {
        content = content
            .push(Space::new().width(Length::Fill))
            .push(target_el);
    }

    hint(
        reshiki::accessibility::static_text(id, tip.clone(), content),
        tip,
        tooltip::Position::Top,
    )
    .into()
}

/// Resolved specimen, contrast grade, cue, and tooltip for one side of the
/// two-canvas footer ([`ContrastView::Both`]).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BothSide {
    pub(super) fg: [u8; 3],
    pub(super) bg: [u8; 3],
    pub(super) shown: f64,
    pub(super) grade: ContrastGrade,
    pub(super) cue: Option<&'static str>,
    pub(super) tip: String,
}

pub(super) fn both_side_contrast(
    canvas_mode: reshiki::canvas_theme::CanvasTheme,
    fill: bool,
    swatch: [u8; 3],
) -> BothSide {
    let (fg, bg) = if fill {
        (canvas_mode.color([0; 3]), swatch)
    } else {
        (swatch, canvas_mode.background())
    };
    let (ratio, grade) = contrast_info(fg, bg);
    // Round down to one decimal so 4.49 never displays as 4.5.
    let shown = (ratio * 10.0).floor() / 10.0;
    let subject = if fill {
        if canvas_mode.is_dark() {
            "White ink on fill (Dark)"
        } else {
            "Black ink on fill (Light)"
        }
    } else if canvas_mode.is_dark() {
        "Dark canvas"
    } else {
        "Light canvas"
    };
    let (cue, tip) = match grade {
        ContrastGrade::Low => (
            Some("Low"),
            format!("{subject} · {shown:.1}:1 · Low contrast (< 3:1)"),
        ),
        ContrastGrade::Large => (
            Some("Large"),
            format!("{subject} · {shown:.1}:1 · OK for lines (≥ 3:1), below label AA (4.5:1)"),
        ),
        ContrastGrade::Aa => (
            None,
            format!("{subject} · {shown:.1}:1 · Passes WCAG AA (≥ 4.5:1)"),
        ),
        ContrastGrade::Aaa => (
            None,
            format!("{subject} · {shown:.1}:1 · Passes WCAG AAA (≥ 7:1)"),
        ),
    };
    BothSide {
        fg,
        bg,
        shown,
        grade,
        cue,
        tip,
    }
}

/// Compact two-canvas contrast footer for object swatches viewed on both Light
/// and Dark canvases (`<= 250px` wide, identical `22px` height, no badges).
/// - `colors`: `[light_rgb, dark_rgb]` resolved for each canvas
/// - `fill == false`: each canvas's swatch on that canvas's paper
/// - `fill == true`: each canvas's ink (black / white) on that canvas's fill
fn view_contrast_both(fill: bool, colors: [[u8; 3]; 2]) -> Element<'static, Action> {
    use reshiki::canvas_theme::CanvasTheme;
    let [light_rgb, dark_rgb] = colors;
    let side =
        |canvas_mode: CanvasTheme, swatch: [u8; 3], id: &'static str, label: &'static str| {
            let info = both_side_contrast(canvas_mode, fill, swatch);
            let ratio_str = format!("{:.1}:1", info.shown);

            let specimen = container(
                text("Aa")
                    .size(10.5)
                    .color(from_rgb(info.fg))
                    .center()
                    .width(Length::Fill),
            )
            .width(22)
            .height(19)
            .center_y(19)
            .style(move |theme| container::Style {
                background: Some(from_rgb(info.bg).into()),
                border: Border {
                    color: swatch_border(theme),
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..Default::default()
            });

            let ratio_el = match info.grade {
                ContrastGrade::Low => text(ratio_str)
                    .size(11)
                    .wrapping(text::Wrapping::None)
                    .style(danger_text),
                ContrastGrade::Large => text(ratio_str)
                    .size(11)
                    .wrapping(text::Wrapping::None)
                    .style(warning_text),
                ContrastGrade::Aa | ContrastGrade::Aaa => {
                    text(ratio_str).size(11).wrapping(text::Wrapping::None)
                }
            };

            let mut items = row![
                specimen,
                text(label)
                    .size(10)
                    .wrapping(text::Wrapping::None)
                    .style(muted_text),
                ratio_el,
            ]
            .spacing(3)
            .align_y(Alignment::Center);

            if let Some(cue) = info.cue {
                let cue_el = match info.grade {
                    ContrastGrade::Low => text(cue)
                        .size(10)
                        .wrapping(text::Wrapping::None)
                        .style(danger_text),
                    _ => text(cue)
                        .size(10)
                        .wrapping(text::Wrapping::None)
                        .style(warning_text),
                };
                items = items.push(cue_el);
            }

            let entry = reshiki::accessibility::static_text(id, info.tip.clone(), items);
            hint(
                container(entry).width(Length::Fill),
                info.tip,
                tooltip::Position::Top,
            )
        };

    let sep = container(Space::new().width(1).height(14)).style(|theme| container::Style {
        background: Some(panel_colors(theme).border.into()),
        ..Default::default()
    });

    row![
        side(
            CanvasTheme::Light,
            light_rgb,
            "color-editor-contrast-light",
            "Light",
        ),
        sep,
        side(
            CanvasTheme::Dark,
            dark_rgb,
            "color-editor-contrast-dark",
            "Dark",
        ),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .height(22)
    .into()
}

// ---------------------------------------------------------------------------
// Shared pointer drag helper for interactive canvases
// ---------------------------------------------------------------------------

fn track_drag(
    dragging: &mut bool,
    event: &Event,
    bounds: Rectangle,
    cursor: mouse::Cursor,
    pick: impl FnOnce(Point) -> Action,
) -> Option<canvas::Action<Action>> {
    match event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
            let pos = cursor.position_in(bounds)?;
            *dragging = true;
            Some(canvas::Action::publish(pick(pos)).and_capture())
        }
        Event::Mouse(mouse::Event::CursorMoved { .. }) if *dragging => {
            let pos = cursor.position()?;
            let local = Point::new(pos.x - bounds.x, pos.y - bounds.y);
            Some(canvas::Action::publish(pick(local)).and_capture())
        }
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if *dragging => {
            *dragging = false;
            Some(canvas::Action::request_redraw().and_capture())
        }
        Event::Touch(touch::Event::FingerPressed { position, .. })
            if bounds.contains(*position) =>
        {
            *dragging = true;
            let local = Point::new(position.x - bounds.x, position.y - bounds.y);
            Some(canvas::Action::publish(pick(local)).and_capture())
        }
        Event::Touch(touch::Event::FingerMoved { position, .. }) if *dragging => {
            let local = Point::new(position.x - bounds.x, position.y - bounds.y);
            Some(canvas::Action::publish(pick(local)).and_capture())
        }
        Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
            if *dragging =>
        {
            *dragging = false;
            Some(canvas::Action::request_redraw().and_capture())
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 2D Color Plane Canvas (Unlocked: White→Color→Black SV; Locked: Fixed-L H×C)
// ---------------------------------------------------------------------------

struct PlaneProgram {
    fixed_l_plane: bool,
    l: f64,
    h_rad: f64,
    displayed_c: f64,
    hsv_h: f64,
    hsv_s: f64,
    hsv_v: f64,
    color: Rgb,
    contour_bg: Option<Rgb>,
}

#[derive(Default)]
struct PlaneState {
    dragging: bool,
    cached: RefCell<Option<CachedPlane>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlaneKey {
    Oklch {
        l_milli: i32,
    },
    Hsv {
        h_deci: i32,
        contour_bg: Option<Rgb>,
    },
}

struct CachedPlane {
    key: PlaneKey,
    handle: image::Handle,
    ridge_norm_y: Vec<f32>,
    contours: Vec<Vec<(f32, f32)>>,
    scale_c: f64,
}

impl PlaneProgram {
    fn pick_at(&self, pos: Point, bounds: Rectangle) -> Action {
        let fx = f64::from((pos.x / bounds.width.max(1.0)).clamp(0.0, 1.0));
        let fy = f64::from((pos.y / bounds.height.max(1.0)).clamp(0.0, 1.0));
        if self.fixed_l_plane {
            let scale_c = plane_scale_c(self.l);
            let h_rad = fx.min(0.9999) * TAU;
            let c = (1.0 - fy) * scale_c;
            Action::PickOklchPlane { h_rad, c }
        } else {
            Action::PickHsvPlane { s: fx, v: 1.0 - fy }
        }
    }
}

impl canvas::Program<Action> for PlaneProgram {
    type State = PlaneState;

    fn update(
        &self,
        state: &mut PlaneState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        track_drag(&mut state.dragging, event, bounds, cursor, |pos| {
            self.pick_at(pos, bounds)
        })
    }

    fn mouse_interaction(
        &self,
        state: &PlaneState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging || cursor.is_over(bounds) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &PlaneState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut bg = canvas::Frame::new(renderer, bounds.size());
        let mut fg = canvas::Frame::new(renderer, bounds.size());
        let rect = Rectangle::new(Point::ORIGIN, bounds.size());
        let colors = panel_colors(theme);

        let key = if self.fixed_l_plane {
            PlaneKey::Oklch {
                l_milli: (self.l * 10_000.0).round() as i32,
            }
        } else {
            PlaneKey::Hsv {
                h_deci: (self.hsv_h * 10.0).round() as i32,
                contour_bg: self.contour_bg,
            }
        };

        let mut cache_guard = state.cached.borrow_mut();
        if cache_guard.as_ref().is_none_or(|c| c.key != key) {
            let built = match key {
                PlaneKey::Oklch { .. } => {
                    let raster = rasterize_fixed_l_plane(self.l);
                    CachedPlane {
                        key,
                        handle: image::Handle::from_rgba(OKLCH_PLANE_W, OKLCH_PLANE_H, raster.rgba),
                        ridge_norm_y: raster.ridge_norm_y,
                        contours: Vec::new(),
                        scale_c: raster.scale_c,
                    }
                }
                PlaneKey::Hsv { contour_bg, .. } => CachedPlane {
                    key,
                    handle: image::Handle::from_rgba(
                        HSV_PLANE_W,
                        HSV_PLANE_H,
                        rasterize_hsv_plane(self.hsv_h),
                    ),
                    ridge_norm_y: Vec::new(),
                    contours: contour_bg
                        .map(|bg| hsv_aa_contours(self.hsv_h, bg))
                        .unwrap_or_default(),
                    scale_c: 0.0,
                },
            };
            *cache_guard = Some(built);
        }

        // Layer 0: backdrop + diagonal hatch (for out-of-gamut zone) + raster plane image.
        let bg_path = canvas::Path::rounded_rectangle(Point::ORIGIN, bounds.size(), 6.0.into());
        bg.fill(&bg_path, colors.raised);
        if self.fixed_l_plane {
            let hatch_color = theme.palette().text.scale_alpha(0.08);
            let stroke = canvas::Stroke::default()
                .with_width(1.0)
                .with_color(hatch_color);
            let span = bounds.width + bounds.height;
            let mut offset = 0.0_f32;
            while offset < span {
                let p1 = Point::new(offset.min(bounds.width), (offset - bounds.width).max(0.0));
                let p2 = Point::new((offset - bounds.height).max(0.0), offset.min(bounds.height));
                bg.stroke(&canvas::Path::line(p1, p2), stroke);
                offset += 7.0;
            }
        }

        // Layer 1 (drawn strictly above Layer 0's raster image): ridge/contrast guide, border, thumb.
        if let Some(cached) = cache_guard.as_ref() {
            bg.draw_image(rect, canvas::Image::new(cached.handle.clone()));

            if self.fixed_l_plane && cached.ridge_norm_y.len() >= 2 && cached.scale_c > 1e-5 {
                let denom = (cached.ridge_norm_y.len() - 1) as f32;
                let ridge = canvas::Path::new(|p| {
                    for (i, &ny) in cached.ridge_norm_y.iter().enumerate() {
                        let pt = Point::new((i as f32 / denom) * bounds.width, ny * bounds.height);
                        if i == 0 {
                            p.move_to(pt);
                        } else {
                            p.line_to(pt);
                        }
                    }
                });
                fg.stroke(
                    &ridge,
                    canvas::Stroke::default()
                        .with_width(2.0)
                        .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.28)),
                );
                fg.stroke(
                    &ridge,
                    canvas::Stroke::default()
                        .with_width(1.1)
                        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.78)),
                );
            } else if !self.fixed_l_plane {
                for poly in &cached.contours {
                    if poly.len() < 2 {
                        continue;
                    }
                    let path = canvas::Path::new(|p| {
                        for (i, &(nx, ny)) in poly.iter().enumerate() {
                            let pt = Point::new(nx * bounds.width, ny * bounds.height);
                            if i == 0 {
                                p.move_to(pt);
                            } else {
                                p.line_to(pt);
                            }
                        }
                    });
                    for (w, color) in [
                        (2.0, Color::from_rgba(0.0, 0.0, 0.0, 0.34)),
                        (1.1, Color::from_rgba(1.0, 1.0, 1.0, 0.80)),
                    ] {
                        fg.stroke(
                            &path,
                            canvas::Stroke {
                                width: w,
                                style: canvas::Style::Solid(color),
                                line_dash: canvas::LineDash {
                                    segments: &[3.0, 3.5],
                                    offset: 0,
                                },
                                ..canvas::Stroke::default()
                            },
                        );
                    }
                }
            }

            let border_path = canvas::Path::rounded_rectangle(
                Point::new(0.5, 0.5),
                Size::new(
                    (bounds.width - 1.0).max(0.0),
                    (bounds.height - 1.0).max(0.0),
                ),
                6.0.into(),
            );
            fg.stroke(
                &border_path,
                canvas::Stroke::default()
                    .with_width(1.0)
                    .with_color(swatch_border(theme)),
            );

            let (mx, my) = if self.fixed_l_plane {
                let x = ((self.h_rad / TAU) as f32).clamp(0.0, 1.0) * bounds.width;
                let y = if cached.scale_c > 1e-5 {
                    let max_c = max_chroma(self.l, self.h_rad);
                    let shown_c = self.displayed_c.min(max_c);
                    (1.0 - (shown_c / cached.scale_c) as f32).clamp(0.0, 1.0) * bounds.height
                } else {
                    bounds.height
                };
                (x, y)
            } else {
                (
                    (self.hsv_s as f32).clamp(0.0, 1.0) * bounds.width,
                    (1.0 - self.hsv_v as f32).clamp(0.0, 1.0) * bounds.height,
                )
            };

            let r = if state.dragging { 7.5 } else { 6.5 };
            let margin = r + 1.5;
            let center = Point::new(
                mx.clamp(margin, (bounds.width - margin).max(margin)),
                my.clamp(margin, (bounds.height - margin).max(margin)),
            );
            draw_thumb(&mut fg, center, r, from_rgb(self.color), None);
        }

        vec![bg.into_geometry(), fg.into_geometry()]
    }
}

// ---------------------------------------------------------------------------
// Independent Gradient Sliders (Fixed-L C, Fixed-L H, HSV Hue)
// ---------------------------------------------------------------------------

enum SliderProgram {
    OklchChroma {
        l: f64,
        h_rad: f64,
        requested_c: f64,
        clamped: bool,
        color: Rgb,
    },
    OklchHue {
        l: f64,
        h_rad: f64,
    },
    HsvHue {
        h_deg: f64,
    },
}

#[derive(Default)]
struct SliderState {
    dragging: bool,
    cached: RefCell<Option<CachedSlider>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SliderKey {
    OklchChroma {
        l_milli: i32,
        h_deci: i32,
        dark_ui: bool,
    },
    OklchHue {
        l_milli: i32,
    },
    HsvHue,
}

struct CachedSlider {
    key: SliderKey,
    handle: image::Handle,
    gamut_frac: f32,
}

impl SliderProgram {
    fn pick_at(&self, pos: Point, bounds: Rectangle) -> Action {
        let usable = (bounds.width - 2.0 * SLIDER_INSET).max(1.0);
        let frac = f64::from(((pos.x - SLIDER_INSET) / usable).clamp(0.0, 1.0));
        match *self {
            Self::OklchChroma { l, .. } => Action::SetChroma(frac * peak_chroma(l)),
            Self::OklchHue { .. } => Action::SetHue(frac.min(0.9999) * TAU),
            Self::HsvHue { .. } => Action::SetHsvHue(frac.min(0.9999) * 360.0),
        }
    }
}

impl canvas::Program<Action> for SliderProgram {
    type State = SliderState;

    fn update(
        &self,
        state: &mut SliderState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        track_drag(&mut state.dragging, event, bounds, cursor, |pos| {
            self.pick_at(pos, bounds)
        })
    }

    fn mouse_interaction(
        &self,
        state: &SliderState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging || cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &SliderState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut bg = canvas::Frame::new(renderer, bounds.size());
        let mut fg = canvas::Frame::new(renderer, bounds.size());
        let dark_ui = is_dark(theme);
        let key = match *self {
            Self::OklchChroma { l, h_rad, .. } => SliderKey::OklchChroma {
                l_milli: (l * 10_000.0).round() as i32,
                h_deci: (rad_to_deg(h_rad) * 10.0).round() as i32,
                dark_ui,
            },
            Self::OklchHue { l, .. } => SliderKey::OklchHue {
                l_milli: (l * 10_000.0).round() as i32,
            },
            Self::HsvHue { .. } => SliderKey::HsvHue,
        };

        let mut cache_guard = state.cached.borrow_mut();
        if cache_guard.as_ref().is_none_or(|c| c.key != key) {
            let (rgba, gamut_frac) = match *self {
                Self::OklchChroma { l, h_rad, .. } => {
                    rasterize_oklch_chroma_slider(l, h_rad, dark_ui)
                }
                Self::OklchHue { l, .. } => (rasterize_oklch_hue_slider(l), 1.0),
                Self::HsvHue { .. } => (rasterize_hsv_hue_slider(), 1.0),
            };
            *cache_guard = Some(CachedSlider {
                key,
                handle: image::Handle::from_rgba(SLIDER_W, SLIDER_H, rgba),
                gamut_frac,
            });
        }

        let track_y = (bounds.height - SLIDER_TRACK_H) * 0.5;
        let track_rect = Rectangle::new(
            Point::new(0.0, track_y),
            Size::new(bounds.width, SLIDER_TRACK_H),
        );
        if let Some(cached) = cache_guard.as_ref() {
            // Layer 0: raster gradient pill
            bg.draw_image(track_rect, canvas::Image::new(cached.handle.clone()));

            // Layer 1: gamut ceiling tick mark (drawn above raster gradient)
            if matches!(self, Self::OklchChroma { .. })
                && cached.gamut_frac > 0.01
                && cached.gamut_frac < 0.99
            {
                let gx =
                    SLIDER_INSET + (bounds.width - 2.0 * SLIDER_INSET).max(1.0) * cached.gamut_frac;
                fg.stroke(
                    &canvas::Path::line(
                        Point::new(gx, track_y + 1.0),
                        Point::new(gx, track_y + SLIDER_TRACK_H - 1.0),
                    ),
                    canvas::Stroke::default()
                        .with_width(1.6)
                        .with_color(Color::from_rgba(0.0, 0.0, 0.0, 0.42)),
                );
                fg.stroke(
                    &canvas::Path::line(
                        Point::new(gx, track_y + 1.5),
                        Point::new(gx, track_y + SLIDER_TRACK_H - 1.5),
                    ),
                    canvas::Stroke::default()
                        .with_width(0.9)
                        .with_color(Color::from_rgba(1.0, 1.0, 1.0, 0.88)),
                );
            }
        }

        let pill = canvas::Path::rounded_rectangle(
            Point::new(0.5, track_y + 0.5),
            Size::new((bounds.width - 1.0).max(0.0), SLIDER_TRACK_H - 1.0),
            (SLIDER_TRACK_H * 0.5).into(),
        );
        fg.stroke(
            &pill,
            canvas::Stroke::default()
                .with_width(1.0)
                .with_color(swatch_border(theme)),
        );

        let usable = (bounds.width - 2.0 * SLIDER_INSET).max(1.0);
        let (frac, fill, accent_ring) = match *self {
            Self::OklchChroma {
                l,
                requested_c,
                clamped,
                color,
                ..
            } => {
                let peak = peak_chroma(l);
                let frac = if peak > 1e-5 {
                    (requested_c / peak).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let ring = clamped.then_some(Color::from_rgb8(201, 122, 16));
                (frac, from_rgb(color), ring)
            }
            Self::OklchHue { l, h_rad } => {
                let frac = ((h_rad / TAU) as f32).clamp(0.0, 1.0);
                let l_vis = hue_preview_l(l);
                let mc = max_chroma(l_vis, h_rad);
                let chip = Oklch {
                    l: l_vis,
                    c: mc,
                    h: h_rad,
                }
                .to_rgb();
                (frac, from_rgb(chip), None)
            }
            Self::HsvHue { h_deg } => {
                let frac = ((h_deg / 360.0) as f32).clamp(0.0, 1.0);
                let chip = hsv_to_rgb(h_deg, 1.0, 1.0);
                (frac, from_rgb(chip), None)
            }
        };

        let r = if state.dragging { 7.2 } else { 6.5 };
        let center = Point::new(SLIDER_INSET + usable * frac, bounds.height * 0.5);
        draw_thumb(&mut fg, center, r, fill, accent_ring);

        vec![bg.into_geometry(), fg.into_geometry()]
    }
}

fn draw_thumb(
    frame: &mut canvas::Frame,
    center: Point,
    radius: f32,
    fill: Color,
    outer_ring: Option<Color>,
) {
    if let Some(ring) = outer_ring {
        frame.fill(&canvas::Path::circle(center, radius + 1.8), ring);
    }
    frame.fill(
        &canvas::Path::circle(center, radius + 1.0),
        Color::from_rgba(0.0, 0.0, 0.0, 0.45),
    );
    frame.fill(&canvas::Path::circle(center, radius), Color::WHITE);
    frame.fill(
        &canvas::Path::circle(center, (radius - 1.9).max(2.2)),
        Color::from_rgba(0.0, 0.0, 0.0, 0.22),
    );
    frame.fill(&canvas::Path::circle(center, (radius - 2.4).max(1.8)), fill);
}

// ---------------------------------------------------------------------------
// Layered canvas wrapper: isolates each Geometry in its own renderer layer so
// vector overlays (markers, contrast contours, gamut ridge, borders) always
// paint strictly above raster gradient images on both wgpu and tiny-skia.
// ---------------------------------------------------------------------------

struct SharedProgram<P>(Rc<P>);

impl<P: canvas::Program<Action>> canvas::Program<Action> for SharedProgram<P> {
    type State = P::State;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        self.0.update(state, event, bounds, cursor)
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        self.0.draw(state, renderer, theme, bounds, cursor)
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        self.0.mouse_interaction(state, bounds, cursor)
    }
}

struct LayeredCanvas<P: canvas::Program<Action>> {
    program: Rc<P>,
    inner: canvas::Canvas<SharedProgram<P>, Action>,
}

fn layered_canvas<P: canvas::Program<Action>>(program: P) -> LayeredCanvas<P> {
    let program = Rc::new(program);
    LayeredCanvas {
        inner: canvas::Canvas::new(SharedProgram(program.clone())),
        program,
    }
}

impl<P: canvas::Program<Action>> LayeredCanvas<P> {
    fn width(mut self, width: impl Into<Length>) -> Self {
        self.inner = self.inner.width(width);
        self
    }

    fn height(mut self, height: impl Into<Length>) -> Self {
        self.inner = self.inner.height(height);
        self
    }
}

impl<P: canvas::Program<Action>> Widget<Action, Theme, Renderer> for LayeredCanvas<P> {
    fn tag(&self) -> tree::Tag {
        self.inner.tag()
    }
    fn state(&self) -> tree::State {
        self.inner.state()
    }
    fn size(&self) -> Size<Length> {
        self.inner.size()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.inner.layout(tree, renderer, limits)
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        self.inner.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width < 1.0 || bounds.height < 1.0 {
            return;
        }
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        let clip = Rectangle {
            x: visible.x - bounds.x,
            y: visible.y - bounds.y,
            width: visible.width,
            height: visible.height,
        };
        let state = tree.state.downcast_ref::<P::State>();
        let layers = self.program.draw(state, renderer, theme, bounds, cursor);
        renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
            for geometry in layers {
                renderer.with_layer(clip, |renderer| renderer.draw_geometry(geometry));
            }
        });
    }
}

impl<'a, P: canvas::Program<Action> + 'a> From<LayeredCanvas<P>> for Element<'a, Action> {
    fn from(canvas: LayeredCanvas<P>) -> Self {
        Element::new(canvas)
    }
}

// ---------------------------------------------------------------------------
// Keyboard handlers for focusable plane & sliders
// ---------------------------------------------------------------------------

fn plane_oklch_keys(event: &Event) -> Option<Action> {
    use keyboard::{Key::Named, key::Named as N};
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    let (h, c) = if modifiers.shift() {
        (10.0, 0.02)
    } else {
        (1.0, 0.005)
    };
    match key {
        Named(N::ArrowRight) => Some(Action::StepOklchPlane {
            h_deg_delta: h,
            c_delta: 0.0,
        }),
        Named(N::ArrowLeft) => Some(Action::StepOklchPlane {
            h_deg_delta: -h,
            c_delta: 0.0,
        }),
        Named(N::ArrowUp) => Some(Action::StepOklchPlane {
            h_deg_delta: 0.0,
            c_delta: c,
        }),
        Named(N::ArrowDown) => Some(Action::StepOklchPlane {
            h_deg_delta: 0.0,
            c_delta: -c,
        }),
        Named(N::Home) => Some(Action::SetHue(0.0)),
        Named(N::End) => Some(Action::SetHue(359.0_f64.to_radians())),
        Named(N::PageUp) => Some(Action::StepOklchPlane {
            h_deg_delta: 0.0,
            c_delta: 0.4,
        }),
        Named(N::PageDown) => Some(Action::SetChroma(0.0)),
        _ => None,
    }
}

fn plane_hsv_keys(event: &Event) -> Option<Action> {
    use keyboard::{Key::Named, key::Named as N};
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    let d = if modifiers.shift() { 0.1 } else { 0.02 };
    match key {
        Named(N::ArrowRight) => Some(Action::StepHsvPlane {
            s_delta: d,
            v_delta: 0.0,
        }),
        Named(N::ArrowLeft) => Some(Action::StepHsvPlane {
            s_delta: -d,
            v_delta: 0.0,
        }),
        Named(N::ArrowUp) => Some(Action::StepHsvPlane {
            s_delta: 0.0,
            v_delta: d,
        }),
        Named(N::ArrowDown) => Some(Action::StepHsvPlane {
            s_delta: 0.0,
            v_delta: -d,
        }),
        Named(N::Home) => Some(Action::StepHsvPlane {
            s_delta: -1.0,
            v_delta: 0.0,
        }),
        Named(N::End) => Some(Action::StepHsvPlane {
            s_delta: 1.0,
            v_delta: 0.0,
        }),
        Named(N::PageUp) => Some(Action::StepHsvPlane {
            s_delta: 0.0,
            v_delta: 1.0,
        }),
        Named(N::PageDown) => Some(Action::StepHsvPlane {
            s_delta: 0.0,
            v_delta: -1.0,
        }),
        _ => None,
    }
}

fn chroma_slider_keys(event: &Event) -> Option<Action> {
    use keyboard::{Key::Named, key::Named as N};
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    let d = if modifiers.shift() { 0.02 } else { 0.005 };
    match key {
        Named(N::ArrowRight | N::ArrowUp) => Some(Action::StepChroma(d)),
        Named(N::ArrowLeft | N::ArrowDown) => Some(Action::StepChroma(-d)),
        Named(N::PageUp) => Some(Action::StepChroma(0.04)),
        Named(N::PageDown) => Some(Action::StepChroma(-0.04)),
        Named(N::Home) => Some(Action::SetChroma(0.0)),
        Named(N::End) => Some(Action::SetChroma(0.4)),
        _ => None,
    }
}

fn hue_slider_keys(event: &Event) -> Option<Action> {
    use keyboard::{Key::Named, key::Named as N};
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    let d = if modifiers.shift() { 10.0 } else { 1.0 };
    match key {
        Named(N::ArrowRight | N::ArrowUp) => Some(Action::StepHue(d)),
        Named(N::ArrowLeft | N::ArrowDown) => Some(Action::StepHue(-d)),
        Named(N::PageUp) => Some(Action::StepHue(30.0)),
        Named(N::PageDown) => Some(Action::StepHue(-30.0)),
        Named(N::Home) => Some(Action::SetHue(0.0)),
        Named(N::End) => Some(Action::SetHue(359.0_f64.to_radians())),
        _ => None,
    }
}

fn hsv_hue_slider_keys(event: &Event) -> Option<Action> {
    use keyboard::{Key::Named, key::Named as N};
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    let d = if modifiers.shift() { 10.0 } else { 1.0 };
    match key {
        Named(N::ArrowRight | N::ArrowUp) => Some(Action::StepHsvHue(d)),
        Named(N::ArrowLeft | N::ArrowDown) => Some(Action::StepHsvHue(-d)),
        Named(N::PageUp) => Some(Action::StepHsvHue(30.0)),
        Named(N::PageDown) => Some(Action::StepHsvHue(-30.0)),
        Named(N::Home) => Some(Action::SetHsvHue(0.0)),
        Named(N::End) => Some(Action::SetHsvHue(359.0)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Focusable accessible wrapper for interactive canvas controls
// ---------------------------------------------------------------------------

fn focus_control<'a>(
    id: impl Into<String>,
    name: impl Into<String>,
    value: Option<String>,
    keys: fn(&Event) -> Option<Action>,
    content: impl Into<Element<'a, Action>>,
) -> Element<'a, Action> {
    Element::new(FocusControlWidget {
        id: id.into(),
        name: name.into(),
        value,
        keys,
        content: content.into(),
    })
}

struct FocusControlWidget<'a> {
    id: String,
    name: String,
    value: Option<String>,
    keys: fn(&Event) -> Option<Action>,
    content: Element<'a, Action>,
}

#[derive(Clone, Default)]
struct FocusFlag(Arc<AtomicBool>);

impl Focusable for FocusFlag {
    fn is_focused(&self) -> bool {
        self.0.load(Relaxed)
    }
    fn focus(&mut self) {
        self.0.store(true, Relaxed);
    }
    fn unfocus(&mut self) {
        self.0.store(false, Relaxed);
    }
}

impl Widget<Action, Theme, Renderer> for FocusControlWidget<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<FocusFlag>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(FocusFlag::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let Some(child) = tree.children.first_mut() else {
            return layout::Node::default();
        };
        self.content.as_widget_mut().layout(child, renderer, limits)
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(child) = tree.children.first() {
            self.content
                .as_widget()
                .draw(child, renderer, theme, style, layout, cursor, viewport);
        }
        if tree.state.downcast_ref::<FocusFlag>().is_focused() {
            use iced::advanced::Renderer as _;
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds().expand(1.5),
                    border: Border {
                        color: theme.palette().primary,
                        width: 2.0,
                        radius: 7.5.into(),
                    },
                    ..Default::default()
                },
                Color::TRANSPARENT,
            );
        }
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = tree.children.first_mut() {
            self.content
                .as_widget_mut()
                .operate(child, layout, renderer, operation);
        }
        let id = Id::from(self.id.clone());
        let focus = tree.state.downcast_mut::<FocusFlag>();
        operation.custom(
            Some(&id),
            layout.bounds(),
            &mut reshiki::accessibility::ButtonFocus,
        );
        operation.focusable(Some(&id), layout.bounds(), focus);
        operation.custom(
            Some(&id),
            layout.bounds(),
            &mut reshiki::accessibility::Node {
                id: self.id.clone(),
                name: self.name.clone(),
                role: reshiki::accessibility::Role::FocusImage,
                enabled: true,
                focused: focus.is_focused(),
                checked: None,
                expanded: None,
                value: self.value.clone(),
                bounds: layout.bounds(),
                visible_bounds: Some(layout.bounds()),
            },
        );
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        let focus = tree.state.downcast_mut::<FocusFlag>();
        let bounds = layout.bounds();
        let pressed_inside = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                Some(cursor.is_over(bounds))
            }
            Event::Touch(touch::Event::FingerPressed { position, .. }) => {
                Some(bounds.contains(*position))
            }
            _ => None,
        };
        if let Some(inside) = pressed_inside
            && inside != focus.is_focused()
        {
            if inside {
                focus.focus();
            } else {
                focus.unfocus();
            }
            shell.request_redraw();
        }
        if focus.is_focused()
            && let Some(action) = (self.keys)(event)
        {
            shell.publish(action);
            shell.capture_event();
            return;
        }
        if let Some(child) = tree.children.first_mut() {
            self.content.as_widget_mut().update(
                child, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        tree.children
            .first()
            .map_or_else(Default::default, |child| {
                self.content
                    .as_widget()
                    .mouse_interaction(child, layout, cursor, viewport, renderer)
            })
    }
    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: iced::Vector,
    ) -> Option<overlay::Element<'b, Action, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            tree.children.first_mut()?,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

// ---------------------------------------------------------------------------
// Scrubbable Channel Label (horizontal pointer drag adjusts numeric channel)
// ---------------------------------------------------------------------------

struct ScrubLabel {
    idx: usize,
    label: &'static str,
    scale: f64,
}

#[derive(Default)]
struct ScrubState {
    dragging: bool,
    last_x: f32,
}

impl canvas::Program<Action> for ScrubLabel {
    type State = ScrubState;

    fn update(
        &self,
        state: &mut ScrubState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                state.dragging = true;
                state.last_x = bounds.x + pos.x;
                Some(canvas::Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                let pos = cursor.position()?;
                let dx = pos.x - state.last_x;
                if dx.abs() >= 1.0 {
                    state.last_x = pos.x;
                    return Some(
                        canvas::Action::publish(Action::StepChannel(
                            self.idx,
                            f64::from(dx) * self.scale,
                        ))
                        .and_capture(),
                    );
                }
                None
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                Some(canvas::Action::capture())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &ScrubState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.dragging || cursor.is_over(bounds) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &ScrubState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let color = if state.dragging || cursor.is_over(bounds) {
            theme.palette().text
        } else {
            crate::appearance::muted(theme)
        };
        frame.fill_text(canvas::Text {
            content: self.label.into(),
            position: Point::new(0.0, (bounds.height - 12.0) * 0.5),
            size: 10.5.into(),
            color,
            ..Default::default()
        });
        vec![frame.into_geometry()]
    }
}

// ---------------------------------------------------------------------------
// Crisp Vector Icons (Lock & Revert)
// ---------------------------------------------------------------------------

struct LockIcon {
    locked: bool,
    accent: bool,
}

impl canvas::Program<Action> for LockIcon {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let s = bounds.width.min(bounds.height) / 16.0;
        let ox = (bounds.width - 16.0 * s) * 0.5;
        let oy = (bounds.height - 16.0 * s) * 0.5;
        let pt = |x: f32, y: f32| Point::new(ox + x * s, oy + y * s);
        let ink = if self.accent {
            theme.palette().primary
        } else {
            crate::appearance::muted(theme)
        };
        let stroke = canvas::Stroke {
            width: (1.6 * s).max(1.1),
            style: canvas::Style::Solid(ink),
            line_cap: canvas::LineCap::Round,
            line_join: canvas::LineJoin::Round,
            ..canvas::Stroke::default()
        };

        let shackle = canvas::Path::new(|p| {
            p.move_to(pt(5.0, 7.2));
            p.line_to(pt(5.0, 5.2));
            if self.locked {
                p.bezier_curve_to(pt(5.0, 2.5), pt(11.0, 2.5), pt(11.0, 5.2));
                p.line_to(pt(11.0, 7.2));
            } else {
                p.bezier_curve_to(pt(5.0, 2.5), pt(9.8, 2.2), pt(10.8, 4.0));
            }
        });
        frame.stroke(&shackle, stroke);

        let body = canvas::Path::rounded_rectangle(
            pt(3.2, 7.3),
            Size::new(9.6 * s, 6.7 * s),
            (1.7 * s).into(),
        );
        if self.locked {
            frame.fill(&body, ink.scale_alpha(0.18));
        }
        frame.stroke(&body, stroke);
        frame.fill(&canvas::Path::circle(pt(8.0, 10.6), 1.0 * s), ink);

        vec![frame.into_geometry()]
    }
}

struct RevertIcon(Color);

impl canvas::Program<Action> for RevertIcon {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let s = bounds.width.min(bounds.height) / 16.0;
        let ox = (bounds.width - 16.0 * s) * 0.5;
        let oy = (bounds.height - 16.0 * s) * 0.5;
        let pt = |x: f32, y: f32| Point::new(ox + x * s, oy + y * s);
        let stroke = canvas::Stroke {
            width: (1.8 * s).max(1.2),
            style: canvas::Style::Solid(self.0),
            line_cap: canvas::LineCap::Round,
            line_join: canvas::LineJoin::Round,
            ..canvas::Stroke::default()
        };
        let arc = canvas::Path::new(|p| {
            p.move_to(pt(3.6, 6.4));
            p.line_to(pt(9.8, 6.4));
            p.bezier_curve_to(pt(13.6, 6.4), pt(13.6, 13.0), pt(9.8, 13.0));
            p.line_to(pt(6.0, 13.0));
        });
        let head = canvas::Path::new(|p| {
            p.move_to(pt(6.2, 3.8));
            p.line_to(pt(3.3, 6.4));
            p.line_to(pt(6.2, 9.0));
        });
        frame.stroke(&arc, stroke);
        frame.stroke(&head, stroke);
        vec![frame.into_geometry()]
    }
}

// ---------------------------------------------------------------------------
// Native ReShiki styling helpers
// ---------------------------------------------------------------------------

fn format_theme_l_pct(l: f64) -> String {
    let pct = (l.clamp(0.0, 1.0) * 100.0 * 10.0).round() / 10.0;
    if (pct - pct.round()).abs() < 0.05 {
        format!("{:.0}%", pct.round())
    } else {
        format!("{pct:.1}%")
    }
}

fn muted_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(crate::appearance::muted(theme)),
    }
}

fn warning_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(readable(
            Color::from_rgb8(186, 108, 18),
            &[theme.palette().background, panel_colors(theme).card],
            reshiki::color_contrast::TEXT_MIN,
        )),
    }
}

fn pass_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(readable(
            Color::from_rgb8(26, 154, 117),
            &[theme.palette().background, panel_colors(theme).card],
            reshiki::color_contrast::TEXT_MIN,
        )),
    }
}

fn danger_text(theme: &Theme) -> iced::widget::text::Style {
    iced::widget::text::Style {
        color: Some(readable(
            Color::from_rgb8(196, 60, 52),
            &[theme.palette().background, panel_colors(theme).card],
            reshiki::color_contrast::TEXT_MIN,
        )),
    }
}

fn swatch_border(theme: &Theme) -> Color {
    if is_dark(theme) {
        Color::from_rgba(1.0, 1.0, 1.0, 0.22)
    } else {
        Color::from_rgba(0.0, 0.0, 0.0, 0.2)
    }
}

fn hairline<'a>() -> Element<'a, Action> {
    container(Space::new().height(1).width(Length::Fill))
        .style(|theme| container::Style {
            background: Some(panel_colors(theme).border.into()),
            ..Default::default()
        })
        .into()
}

fn field_box_style(theme: &Theme, invalid: bool, locked: bool) -> container::Style {
    let colors = panel_colors(theme);
    let background = if locked { colors.raised } else { colors.card };
    let border_color = if invalid {
        theme.palette().danger
    } else if locked {
        theme.palette().primary.scale_alpha(0.55)
    } else {
        colors.border
    };
    container::Style {
        background: Some(background.into()),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..Default::default()
    }
}

fn borderless_input(
    theme: &Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    let mut style = input_style(theme, status);
    style.background = Color::TRANSPARENT.into();
    style.border = Border::default();
    style
}

fn lock_icon_button_style(theme: &Theme, status: button::Status, locked: bool) -> button::Style {
    let colors = panel_colors(theme);
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: if locked {
            Some(colors.selection.into())
        } else if hovered {
            Some(colors.hover.into())
        } else {
            None
        },
        border: Border {
            color: if locked {
                theme.palette().primary.scale_alpha(0.45)
            } else {
                Color::TRANSPARENT
            },
            width: 1.0,
            radius: 4.0.into(),
        },
        ..Default::default()
    }
}

fn plane_unlock_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = panel_colors(theme);
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(
            if hovered {
                colors.selection
            } else {
                colors.card
            }
            .into(),
        ),
        text_color: if hovered {
            colors.selection_text
        } else {
            theme.palette().text
        },
        border: Border {
            color: if hovered {
                theme.palette().primary
            } else {
                colors.control_border
            },
            width: 1.0,
            radius: 13.0.into(),
        },
        ..Default::default()
    }
}

fn lock_pill_style(theme: &Theme, status: button::Status, clamped: bool) -> button::Style {
    let colors = panel_colors(theme);
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let border_color = if clamped {
        Color::from_rgb8(201, 122, 16)
    } else if hovered {
        theme.palette().primary
    } else {
        theme.palette().primary.scale_alpha(0.55)
    };
    button::Style {
        background: Some(colors.selection.into()),
        text_color: colors.selection_text,
        border: Border {
            color: border_color,
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

fn badge_style(theme: &Theme, grade: ContrastGrade) -> container::Style {
    let (seed, alpha) = match grade {
        ContrastGrade::Aaa | ContrastGrade::Aa => (Color::from_rgb8(26, 154, 117), 0.14),
        ContrastGrade::Large => (Color::from_rgb8(201, 122, 16), 0.14),
        ContrastGrade::Low => (Color::from_rgb8(207, 70, 61), 0.14),
    };
    let bg = seed.scale_alpha(alpha);
    let ink = readable(
        seed,
        &[theme.palette().background, panel_colors(theme).card],
        reshiki::color_contrast::TEXT_MIN,
    );
    container::Style {
        background: Some(bg.into()),
        text_color: Some(ink),
        border: Border {
            color: seed.scale_alpha(0.32),
            width: 1.0,
            radius: 999.0.into(),
        },
        ..Default::default()
    }
}

fn hint<'a>(
    content: impl Into<Element<'a, Action>>,
    label: impl Into<std::borrow::Cow<'a, str>>,
    position: tooltip::Position,
) -> tooltip::Tooltip<'a, Action> {
    tooltip(
        content,
        container(text(label.into()).size(11.5))
            .max_width(280)
            .padding(Padding::from([5, 8]))
            .style(|theme| {
                let colors = panel_colors(theme);
                container::Style {
                    background: Some(colors.tooltip.into()),
                    text_color: Some(colors.tooltip_text),
                    border: Border {
                        color: colors.border,
                        width: 1.0,
                        radius: 6.0.into(),
                    },
                    ..Default::default()
                }
            }),
        position,
    )
    .padding(0)
    .gap(6)
    .delay(std::time::Duration::from_millis(450))
    .snap_within_viewport(true)
}
