//! Compose 16:9 white publication-quality movie frames for reaction-path orbitals.
//!
//! Each frame places 1 to 4 equally sized square molecular/orbital panels side by
//! side above a subtle hairline rule and the bottom ~20% reaction-coordinate energy
//! legend supplied by `super::legend::legend`. Panel boxes depend only on frame
//! dimensions, panel count, and whether any panel carries a visible label, keeping
//! pan and scale locked across frames.

use std::fmt::Write;
use unicode_segmentation::UnicodeSegmentation;

const MAX_PANELS: usize = 4;

// Harmonized with `super::legend`, ReShiki's bundled Liberation Sans (aliased as
// Arial), and `crate::style::text_width` (which measures regular-weight Arial).
const FONT_FAMILY: &str = "Arial";
const BACKGROUND: &str = "#ffffff";
const LABEL_INK: &str = "#1b2328";
const DIVIDER_STROKE: &str = "#dfe4e7";

// Layout proportions relative to frame width (W) and height (H).
// Bottom 20% (`W × 0.20*H`, i.e. 1920 × 216 at 1080p) is handed directly to
// `super::legend::legend`, which owns its own internal padding.
const MARGIN_X_RATIO: f32 = 0.035;
const GUTTER_RATIO: f32 = 0.020;
const STAGE_TOP_RATIO: f32 = 0.032;
const STAGE_BOTTOM_RATIO: f32 = 0.800;
const STAGE_PAD_BOTTOM_RATIO: f32 = 0.022;
const LABEL_HEIGHT_RATIO: f32 = 0.056;
const LABEL_GAP_RATIO: f32 = 0.014;
const RULE_INSET_AT_1080: f32 = 40.0;

const SINGLE_LINE_SHRINK_THRESHOLD: f32 = 0.82;
const TWO_LINE_SCALE: f32 = 0.86;
const TWO_LINE_HEIGHT_FACTOR: f32 = 1.22;
const MIN_FONT_RATIO: f32 = 0.58;
// Visual baseline offset below vertical midpoint for Arial / Liberation Sans (~0.72 cap height).
const BASELINE_CENTER_OFFSET: f32 = 0.35;

/// Compose a standalone SVG movie frame at exact pixel dimensions `size = [width, height]`.
///
/// `panels` holds 1..=4 `(label, square_svg)` pairs where each SVG comes from
/// `scene::svg_part_on` with IDs already unique per panel. For a plain path without
/// orbital tracks, the sole label may be empty. The bottom 20% embeds
/// `super::legend::legend` across the full frame width.
pub(super) fn frame(
    size: [u16; 2],
    panels: &[(String, String)],
    energies: &[f64],
    ts: usize,
    current: usize,
) -> Result<String, String> {
    let [width_px, height_px] = size;
    if width_px == 0 || height_px == 0 {
        return Err("movie frame dimensions must be positive".into());
    }
    if panels.is_empty() {
        return Err("movie frame requires at least one panel".into());
    }
    if panels.len() > MAX_PANELS {
        return Err(format!(
            "movie frame supports at most {MAX_PANELS} panels, got {}",
            panels.len()
        ));
    }

    let extracted: Vec<PanelSvg<'_>> = panels
        .iter()
        .enumerate()
        .map(|(idx, (_, raw_svg))| {
            extract_panel_svg(raw_svg).map_err(|err| format!("panel {}: {err}", idx + 1))
        })
        .collect::<Result<_, _>>()?;

    let labels: Vec<String> = panels
        .iter()
        .map(|(label, _)| normalize_label(label))
        .collect();
    let has_labels = labels.iter().any(|label| !label.is_empty());

    let layout = Layout::compute(size, panels.len(), has_labels);
    let legend_fragment = super::legend::legend(
        layout.legend_width,
        layout.legend_height,
        energies,
        ts,
        current,
    );

    let estimated_body: usize = extracted.iter().map(|p| p.body.len()).sum();
    let mut svg = String::with_capacity(estimated_body + legend_fragment.len() + 1024);

    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width_px}\" height=\"{height_px}\" viewBox=\"0 0 {width_px} {height_px}\">",
    );
    let _ = write!(
        svg,
        "<rect width=\"{width_px}\" height=\"{height_px}\" fill=\"{BACKGROUND}\"/>",
    );

    for ((panel, label), slot) in extracted.iter().zip(&labels).zip(&layout.slots) {
        let [vb_x, vb_y, vb_w, vb_h] = panel.view_box;
        let _ = write!(
            svg,
            "<svg x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" viewBox=\"{vb_x} {vb_y} {vb_w} {vb_h}\" preserveAspectRatio=\"xMidYMid meet\">{}</svg>",
            fmt_coord(slot.panel_x),
            fmt_coord(slot.panel_y),
            fmt_coord(slot.panel_side),
            fmt_coord(slot.panel_side),
            panel.body,
        );

        if !label.is_empty() {
            let fitted = fit_label(
                label,
                slot.label_max_width,
                slot.label_height,
                layout.base_font_size,
            );
            write_label(&mut svg, slot, &fitted);
        }
    }

    let _ = write!(
        svg,
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{DIVIDER_STROKE}\" stroke-width=\"{}\"/>",
        fmt_coord(layout.rule_inset),
        fmt_coord(layout.divider_y),
        fmt_coord(layout.width - layout.rule_inset),
        fmt_coord(layout.divider_y),
        fmt_coord(layout.rule_width),
    );
    let _ = write!(
        svg,
        "<g transform=\"translate(0 {})\">{legend_fragment}</g></svg>",
        fmt_coord(layout.legend_y),
    );

    Ok(svg)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Slot {
    center_x: f32,
    panel_x: f32,
    panel_y: f32,
    panel_side: f32,
    label_top: f32,
    label_height: f32,
    label_max_width: f32,
}

#[derive(Debug, Clone, PartialEq)]
struct Layout {
    width: f32,
    rule_inset: f32,
    divider_y: f32,
    rule_width: f32,
    legend_y: f32,
    legend_width: f32,
    legend_height: f32,
    base_font_size: f32,
    slots: Vec<Slot>,
}

impl Layout {
    fn compute(size: [u16; 2], panel_count: usize, has_labels: bool) -> Self {
        let [width_px, height_px] = size;
        let width = f32::from(width_px);
        let height = f32::from(height_px);
        let count_f = panel_count as f32;

        let margin_x = width * MARGIN_X_RATIO;
        let gutter = width * GUTTER_RATIO;
        let content_w = (width - 2.0 * margin_x).max(1.0);
        let slot_w =
            ((content_w - gutter * (panel_count.saturating_sub(1) as f32)) / count_f).max(1.0);

        let stage_top = height * STAGE_TOP_RATIO;
        let divider_y = height * STAGE_BOTTOM_RATIO;
        let stage_bottom = divider_y - height * STAGE_PAD_BOTTOM_RATIO;
        let stage_h = (stage_bottom - stage_top).max(1.0);

        let (label_height, label_gap) = if has_labels {
            (height * LABEL_HEIGHT_RATIO, height * LABEL_GAP_RATIO)
        } else {
            (0.0, 0.0)
        };
        let label_overhead = label_height + label_gap;
        let avail_h = (stage_h - label_overhead).max(1.0);
        let panel_side = slot_w.min(avail_h);

        // Keep each panel and its label coupled as one unit, vertically centered
        // in the stage so smaller 3- and 4-panel rows do not float away from their titles.
        let block_h = label_overhead + panel_side;
        let block_top = stage_top + ((stage_h - block_h) * 0.5).max(0.0);
        let label_top = block_top;
        let panel_y = block_top + label_overhead;

        let font_ratio = match panel_count {
            1 | 2 => 0.026,
            3 => 0.022,
            _ => 0.0195,
        };
        let base_font_size = if has_labels {
            (height * font_ratio)
                .min(panel_side * 0.12)
                .min(label_height * 0.62)
                .max(1.0)
        } else {
            (height * font_ratio).max(1.0)
        };

        let label_max_width = if panel_count == 1 {
            (content_w * 0.85).max(1.0)
        } else {
            // Keep an extra inset inside each column on top of the inter-column gutter.
            (slot_w - gutter * 0.25).max(1.0)
        };

        let mut slots = Vec::with_capacity(panel_count);
        for idx in 0..panel_count {
            let slot_x = margin_x + (idx as f32) * (slot_w + gutter);
            let center_x = slot_x + slot_w * 0.5;
            let panel_x = center_x - panel_side * 0.5;
            slots.push(Slot {
                center_x,
                panel_x,
                panel_y,
                panel_side,
                label_top,
                label_height,
                label_max_width,
            });
        }

        let legend_y = divider_y;
        let legend_width = width;
        let legend_height = (height - divider_y).max(1.0);
        let scale_y = height / 1080.0;
        let rule_inset = (RULE_INSET_AT_1080 * scale_y).min(width * 0.25);
        let rule_width = (1.5 * scale_y).max(0.75);

        Self {
            width,
            rule_inset,
            divider_y,
            rule_width,
            legend_y,
            legend_width,
            legend_height,
            base_font_size,
            slots,
        }
    }
}

struct PanelSvg<'a> {
    view_box: [f32; 4],
    body: &'a str,
}

fn extract_panel_svg(raw: &str) -> Result<PanelSvg<'_>, String> {
    let trimmed = raw.trim();
    let trimmed = if let Some(rest) = trimmed.strip_prefix("<?xml") {
        let (_, after) = rest
            .split_once("?>")
            .ok_or_else(|| "unterminated XML declaration".to_owned())?;
        after.trim_start()
    } else {
        trimmed
    };

    let after_name = trimmed
        .strip_prefix("<svg")
        .ok_or_else(|| "expected an <svg> root element".to_owned())?;
    let valid_boundary = after_name
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_whitespace() || ch == '>' || ch == '/');
    if !valid_boundary {
        return Err("expected an <svg> root element".into());
    }

    let mut quote: Option<char> = None;
    let mut close_idx = None;
    for (idx, ch) in trimmed.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => {
                close_idx = Some(idx);
                break;
            }
            None => {}
        }
    }
    let close_idx = close_idx.ok_or_else(|| "unterminated <svg> opening tag".to_owned())?;
    let open_tag = trimmed
        .get(..=close_idx)
        .ok_or_else(|| "invalid <svg> opening tag".to_owned())?;
    let after_open = trimmed
        .get(close_idx + 1..)
        .ok_or_else(|| "invalid <svg> body".to_owned())?;

    let (attrs, body) = if let Some(inner) = open_tag.strip_suffix("/>") {
        if !after_open.trim().is_empty() {
            return Err("unexpected content after self-closing <svg/>".into());
        }
        (inner.strip_prefix("<svg").unwrap_or_default(), "")
    } else {
        let inner = open_tag
            .strip_prefix("<svg")
            .and_then(|s| s.strip_suffix('>'))
            .unwrap_or_default();
        let body = after_open
            .trim_end()
            .strip_suffix("</svg>")
            .ok_or_else(|| "missing closing </svg> tag".to_owned())?;
        (inner, body)
    };

    let view_box = if let Some(vb) = find_svg_attr(attrs, "viewBox") {
        parse_view_box(vb).ok_or_else(|| "invalid viewBox attribute".to_owned())?
    } else {
        let w = find_svg_attr(attrs, "width")
            .and_then(parse_svg_length)
            .ok_or_else(|| "missing valid viewBox or positive width/height".to_owned())?;
        let h = find_svg_attr(attrs, "height")
            .and_then(parse_svg_length)
            .ok_or_else(|| "missing valid viewBox or positive width/height".to_owned())?;
        [0.0, 0.0, w, h]
    };

    Ok(PanelSvg { view_box, body })
}

fn find_svg_attr<'a>(attrs: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let name_end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let name = rest.get(..name_end)?;
        rest = rest.get(name_end..)?.trim_start();
        let Some(after_eq) = rest.strip_prefix('=') else {
            continue;
        };
        rest = after_eq.trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            let val_end = rest
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            rest = rest.get(val_end..)?;
            continue;
        }
        let after_quote = rest.get(1..)?;
        let close = after_quote.find(quote)?;
        let value = after_quote.get(..close)?;
        if name == wanted {
            return Some(value);
        }
        rest = after_quote.get(close + 1..)?;
    }
    None
}

fn parse_view_box(value: &str) -> Option<[f32; 4]> {
    let mut nums = value
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|part| !part.is_empty())
        .map(str::parse::<f32>);
    let min_x = nums.next()?.ok()?;
    let min_y = nums.next()?.ok()?;
    let width = nums.next()?.ok()?;
    let height = nums.next()?.ok()?;
    if nums.next().is_some() {
        return None;
    }
    if [min_x, min_y, width, height].iter().all(|v| v.is_finite()) && width > 0.0 && height > 0.0 {
        Some([min_x, min_y, width, height])
    } else {
        None
    }
}

fn parse_svg_length(value: &str) -> Option<f32> {
    let trimmed = value.trim();
    let numeric = trimmed.strip_suffix("px").unwrap_or(trimmed).trim();
    let value = numeric.parse::<f32>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value)
}

/// Collapse whitespace to single spaces and strip illegal XML control characters.
fn normalize_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else if !ch.is_control() {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

struct FittedLabel {
    lines: Vec<String>,
    font_size: f32,
}

fn fit_label(label: &str, max_width: f32, max_height: f32, base_size: f32) -> FittedLabel {
    let max_width = max_width.max(1.0);
    let base_size = base_size.max(1.0);
    let min_size = (base_size * MIN_FONT_RATIO).max(1.0);

    let full_width = crate::style::text_width(label, base_size);
    if full_width <= max_width {
        return FittedLabel {
            lines: vec![label.to_owned()],
            font_size: base_size,
        };
    }

    let single_shrunk = base_size * (max_width / full_width);
    if single_shrunk >= base_size * SINGLE_LINE_SHRINK_THRESHOLD {
        return FittedLabel {
            lines: vec![label.to_owned()],
            font_size: single_shrunk.max(1.0),
        };
    }

    let two_line_cap = max_height / (TWO_LINE_HEIGHT_FACTOR + 1.15);
    if two_line_cap >= min_size
        && let Some((left, right)) = split_two_lines(label)
    {
        let two_line_base = (base_size * TWO_LINE_SCALE).min(two_line_cap);
        let widest_unit = crate::style::text_width(left, 1.0)
            .max(crate::style::text_width(right, 1.0))
            .max(f32::EPSILON);
        let two_line_size = (max_width / widest_unit).min(two_line_base).max(min_size);
        let line1 = truncate_with_ellipsis(left, max_width, two_line_size);
        let line2 = truncate_with_ellipsis(right, max_width, two_line_size);
        return FittedLabel {
            lines: vec![line1, line2],
            font_size: two_line_size,
        };
    }

    let fitted_size = single_shrunk.max(min_size);
    let text = truncate_with_ellipsis(label, max_width, fitted_size);
    FittedLabel {
        lines: vec![text],
        font_size: fitted_size,
    }
}

fn split_two_lines(label: &str) -> Option<(&str, &str)> {
    let mut best: Option<(&str, &str, f32)> = None;
    for (idx, ch) in label.char_indices() {
        if ch != ' ' {
            continue;
        }
        let left = label.get(..idx)?.trim_end();
        let right = label.get(idx + 1..)?.trim_start();
        if left.is_empty() || right.is_empty() {
            continue;
        }
        let max_unit =
            crate::style::text_width(left, 1.0).max(crate::style::text_width(right, 1.0));
        // Favor natural chemistry delimiter breaks (`·`, `→`) when nearly as balanced.
        let natural_break = left.ends_with('·')
            || left.ends_with('→')
            || right.starts_with('·')
            || right.starts_with('→');
        let score = if natural_break {
            max_unit * 0.94
        } else {
            max_unit
        };
        if best.is_none_or(|(_, _, best_score)| score < best_score) {
            best = Some((left, right, score));
        }
    }
    best.map(|(left, right, _)| (left, right))
}

fn truncate_with_ellipsis(text: &str, max_width: f32, font_size: f32) -> String {
    if crate::style::text_width(text, font_size) <= max_width {
        return text.to_owned();
    }
    let ellipsis = "…";
    if crate::style::text_width(ellipsis, font_size) > max_width {
        return ellipsis.to_owned();
    }
    let mut best = String::from(ellipsis);
    for (idx, _) in text.grapheme_indices(true) {
        let Some(prefix) = text.get(..idx) else {
            continue;
        };
        let trimmed = prefix.trim_end();
        if trimmed.is_empty() {
            continue;
        }
        let candidate = format!("{trimmed}{ellipsis}");
        if crate::style::text_width(&candidate, font_size) <= max_width {
            best = candidate;
        } else {
            break;
        }
    }
    best
}

fn write_label(svg: &mut String, slot: &Slot, fitted: &FittedLabel) {
    let mid_y = slot.label_top + slot.label_height * 0.5;
    let baseline_offset = fitted.font_size * BASELINE_CENTER_OFFSET;
    let line_step = fitted.font_size * TWO_LINE_HEIGHT_FACTOR;
    let line_count = fitted.lines.len();
    for (idx, line) in fitted.lines.iter().enumerate() {
        let center_offset = if line_count <= 1 {
            0.0
        } else {
            (idx as f32 - (line_count - 1) as f32 * 0.5) * line_step
        };
        let y = mid_y + center_offset + baseline_offset;
        let _ = write!(
            svg,
            "<text x=\"{}\" y=\"{}\" font-family=\"{FONT_FAMILY}\" font-size=\"{}\" font-weight=\"normal\" text-anchor=\"middle\" fill=\"{LABEL_INK}\">{}</text>",
            fmt_coord(slot.center_x),
            fmt_coord(y),
            fmt_coord(fitted.font_size),
            escape_xml(line),
        );
    }
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn fmt_coord(value: f32) -> String {
    let cleaned = if value.abs() < 0.005 { 0.0 } else { value };
    let formatted = format!("{cleaned:.2}");
    if let Some(trimmed) = formatted.strip_suffix(".00") {
        trimmed.to_owned()
    } else if let Some(trimmed) = formatted.strip_suffix('0') {
        trimmed.to_owned()
    } else {
        formatted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_panel(id_prefix: &str, min_x: f32, min_y: f32, side: f32, fill: &str) -> String {
        let cx = min_x + side * 0.5;
        let cy = min_y + side * 0.5;
        let r = side * 0.32;
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{min_x} {min_y} {side} {side}\" width=\"{side}\" height=\"{side}\"><defs><linearGradient id=\"{id_prefix}-grad\" gradientUnits=\"userSpaceOnUse\" x1=\"{min_x}\" y1=\"{min_y}\" x2=\"{}\" y2=\"{}\"><stop offset=\"0\" stop-color=\"{fill}\"/><stop offset=\"1\" stop-color=\"#1a365d\"/></linearGradient></defs><circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" fill=\"url(#{id_prefix}-grad)\"/></svg>",
            min_x + side,
            min_y + side,
        )
    }

    fn attr_f32(node: roxmltree::Node<'_, '_>, name: &str) -> f32 {
        node.attribute(name)
            .unwrap_or_else(|| panic!("missing attribute {name}"))
            .parse::<f32>()
            .unwrap_or_else(|e| panic!("non-numeric attribute {name}: {e}"))
    }

    fn direct_panels<'a, 'input>(
        doc: &'a roxmltree::Document<'input>,
    ) -> Vec<roxmltree::Node<'a, 'input>> {
        doc.root_element()
            .children()
            .filter(|node| node.has_tag_name("svg"))
            .collect()
    }

    fn direct_labels<'a, 'input>(
        doc: &'a roxmltree::Document<'input>,
    ) -> Vec<roxmltree::Node<'a, 'input>> {
        doc.root_element()
            .children()
            .filter(|node| node.has_tag_name("text"))
            .collect()
    }

    #[test]
    fn single_plain_path_without_label_uses_full_stage_and_omits_stage_text() {
        let energies = [0.0, 14.2, -3.5];
        let unlabelled = frame(
            [1920, 1080],
            &[(
                String::new(),
                sample_panel("p0", 0.0, 0.0, 211.2, "#087e83"),
            )],
            &energies,
            1,
            1,
        )
        .unwrap();
        let labelled = frame(
            [1920, 1080],
            &[(
                "HOMO".into(),
                sample_panel("p0", 0.0, 0.0, 211.2, "#087e83"),
            )],
            &energies,
            1,
            1,
        )
        .unwrap();

        let xml_plain = roxmltree::Document::parse(&unlabelled).unwrap();
        let root = xml_plain.root_element();
        assert_eq!(root.attribute("width"), Some("1920"));
        assert_eq!(root.attribute("height"), Some("1080"));
        assert_eq!(root.attribute("viewBox"), Some("0 0 1920 1080"));
        assert!(direct_labels(&xml_plain).is_empty());

        let plain_panels = direct_panels(&xml_plain);
        assert_eq!(plain_panels.len(), 1);
        let plain_side = attr_f32(plain_panels[0], "width");
        assert_eq!(plain_side, attr_f32(plain_panels[0], "height"));

        let xml_labelled = roxmltree::Document::parse(&labelled).unwrap();
        let labelled_panels = direct_panels(&xml_labelled);
        assert_eq!(labelled_panels.len(), 1);
        let labelled_side = attr_f32(labelled_panels[0], "width");
        assert!(plain_side > labelled_side);
        assert_eq!(direct_labels(&xml_labelled).len(), 1);
        assert_eq!(direct_labels(&xml_labelled)[0].text(), Some("HOMO"));

        let tree = crate::export::parse_svg(unlabelled).unwrap();
        assert_eq!(tree.size().width().round() as u16, 1920);
        assert_eq!(tree.size().height().round() as u16, 1080);
    }

    #[test]
    fn multiple_panels_have_equal_sizing_no_overlap_and_bottom_legend() {
        let energies = [0.0, 8.1, 18.4, 6.2, -5.0];
        let titles = [
            "HOMO",
            "LUMO",
            "π C1=C2 → σ C1–C6 · 0.95 e",
            "σ C3–C4 → π C2=C3 · 0.88 e",
        ];

        for count in 1..=4 {
            let panels: Vec<(String, String)> = (0..count)
                .map(|i| {
                    (
                        titles[i].to_owned(),
                        sample_panel(
                            &format!("p{i}"),
                            -12.5,
                            -8.25,
                            211.2,
                            if i % 2 == 0 { "#2b6cb0" } else { "#c53030" },
                        ),
                    )
                })
                .collect();

            let svg = frame([1920, 1080], &panels, &energies, 2, 2).unwrap();
            let xml = roxmltree::Document::parse(&svg).unwrap();
            let embedded = direct_panels(&xml);
            assert_eq!(embedded.len(), count);

            let divider = xml
                .root_element()
                .children()
                .find(|n| n.has_tag_name("line"))
                .expect("expected stage/legend hairline divider");
            let divider_y = attr_f32(divider, "y1");
            assert!(
                (divider_y / 1080.0 - STAGE_BOTTOM_RATIO).abs() < 0.01,
                "legend band should occupy bottom ~20%"
            );

            let first_side = attr_f32(embedded[0], "width");
            let first_y = attr_f32(embedded[0], "y");
            let mut prev_right = 0.0_f32;
            for (idx, panel) in embedded.iter().enumerate() {
                let x = attr_f32(*panel, "x");
                let y = attr_f32(*panel, "y");
                let w = attr_f32(*panel, "width");
                let h = attr_f32(*panel, "height");
                assert!((w - h).abs() < 0.02, "panel {idx} must stay square");
                assert!(
                    (w - first_side).abs() < 0.02,
                    "panels must share equal size"
                );
                assert!((y - first_y).abs() < 0.02, "panels must align horizontally");
                assert!(
                    x >= 0.0 && x + w <= 1920.0,
                    "panel {idx} must not clip horizontally"
                );
                assert!(
                    y >= 0.0 && y + h < divider_y,
                    "panel {idx} must stay above legend"
                );
                assert_eq!(panel.attribute("viewBox"), Some("-12.5 -8.25 211.2 211.2"));
                if idx > 0 {
                    assert!(
                        x > prev_right,
                        "panel {idx} must not overlap previous panel"
                    );
                }
                prev_right = x + w;
            }

            let legend_group = xml
                .root_element()
                .children()
                .find(|n| n.has_tag_name("g"))
                .expect("expected legend group");
            assert!(
                legend_group
                    .attribute("transform")
                    .is_some_and(|t| t.starts_with("translate("))
            );
            let layout = Layout::compute([1920, 1080], count, true);
            let expected_legend = super::super::legend::legend(
                layout.legend_width,
                layout.legend_height,
                &energies,
                2,
                2,
            );
            assert!(svg.contains(&expected_legend));

            let tree = crate::export::parse_svg(svg).unwrap();
            assert_eq!(tree.size().width().round() as u16, 1920);
            assert_eq!(tree.size().height().round() as u16, 1080);
        }
    }

    #[test]
    fn pan_and_scale_stay_locked_across_frames_and_label_lengths() {
        let energies = [0.0, 10.0, 2.0];
        let frame_a = frame(
            [1920, 1080],
            &[
                (
                    "HOMO".into(),
                    sample_panel("p0", -5.0, -5.0, 200.0, "#2b6cb0"),
                ),
                (
                    "LUMO".into(),
                    sample_panel("p1", -5.0, -5.0, 200.0, "#c53030"),
                ),
            ],
            &energies,
            1,
            0,
        )
        .unwrap();
        let frame_b = frame(
            [1920, 1080],
            &[
                (
                    "delocalized π C4–C5–C6 → delocalized π C1–C2–C3 (α) · 0.95 e".into(),
                    sample_panel("p0", -5.0, -5.0, 200.0, "#087e83"),
                ),
                (
                    "LUMO+1".into(),
                    sample_panel("p1", -5.0, -5.0, 200.0, "#dd6b20"),
                ),
            ],
            &energies,
            1,
            2,
        )
        .unwrap();

        let xml_a = roxmltree::Document::parse(&frame_a).unwrap();
        let xml_b = roxmltree::Document::parse(&frame_b).unwrap();
        let geom = |doc: &roxmltree::Document<'_>| -> Vec<_> {
            direct_panels(doc)
                .into_iter()
                .map(|n| {
                    (
                        n.attribute("x").map(str::to_owned),
                        n.attribute("y").map(str::to_owned),
                        n.attribute("width").map(str::to_owned),
                        n.attribute("height").map(str::to_owned),
                        n.attribute("viewBox").map(str::to_owned),
                    )
                })
                .collect()
        };
        assert_eq!(geom(&xml_a), geom(&xml_b));
    }

    #[test]
    fn exceptional_labels_are_escaped_sanitized_and_constrained_to_slot() {
        let energies = [0.0, 12.0, -2.0];
        let long_unbroken = "σ".repeat(90);
        let panels = vec![
            (
                "A & B <σ*> \"1\" '2'".into(),
                sample_panel("p0", 0.0, 0.0, 200.0, "#2b6cb0"),
            ),
            (
                "HOMO\0\x07\n\t(π)".into(),
                sample_panel("p1", 0.0, 0.0, 200.0, "#c53030"),
            ),
            (
                "   \t\n  ".into(),
                sample_panel("p2", 0.0, 0.0, 200.0, "#087e83"),
            ),
            (
                long_unbroken,
                sample_panel("p3", 0.0, 0.0, 200.0, "#805ad5"),
            ),
        ];

        let svg = frame([1920, 1080], &panels, &energies, 1, 1).unwrap();
        assert!(!svg.contains("<σ*>"));
        assert!(!svg.contains('\0'));
        assert!(!svg.contains('\x07'));

        let xml = roxmltree::Document::parse(&svg).unwrap();
        let labels = direct_labels(&xml);
        let texts: Vec<&str> = labels.iter().filter_map(|n| n.text()).collect();
        assert!(texts.contains(&"A & B <σ*> \"1\" '2'"));
        assert!(texts.contains(&"HOMO (π)"));
        assert!(texts.iter().any(|t| t.ends_with('…')));
        assert!(!texts.iter().any(|t| t.trim().is_empty()));

        let layout = Layout::compute([1920, 1080], 4, true);
        let max_slot_w = layout.slots[0].label_max_width;
        for node in labels {
            let font_size = attr_f32(node, "font-size");
            let text = node.text().unwrap_or_default();
            assert!(
                crate::style::text_width(text, font_size) <= max_slot_w + 0.5,
                "rendered label {text:?} exceeds column width {max_slot_w}"
            );
        }

        // Long multi-word IBO label wraps cleanly onto two fitted lines in a 4-panel row.
        let long_multiword = frame(
            [1920, 1080],
            &[
                (
                    "delocalized π C4–C5–C6 → delocalized π C1–C2–C3 (α) · 0.95 e".into(),
                    sample_panel("p0", 0.0, 0.0, 200.0, "#2b6cb0"),
                ),
                (
                    "HOMO".into(),
                    sample_panel("p1", 0.0, 0.0, 200.0, "#c53030"),
                ),
                (
                    "LUMO".into(),
                    sample_panel("p2", 0.0, 0.0, 200.0, "#087e83"),
                ),
                (
                    "SOMO".into(),
                    sample_panel("p3", 0.0, 0.0, 200.0, "#805ad5"),
                ),
            ],
            &energies,
            1,
            1,
        )
        .unwrap();
        let xml_wrapped = roxmltree::Document::parse(&long_multiword).unwrap();
        let wrapped_labels = direct_labels(&xml_wrapped);
        assert_eq!(wrapped_labels.len(), 5, "first slot should wrap to 2 lines");
        for node in wrapped_labels {
            let font_size = attr_f32(node, "font-size");
            let text = node.text().unwrap_or_default();
            assert!(
                crate::style::text_width(text, font_size) <= max_slot_w + 0.5,
                "wrapped label line {text:?} exceeds column width {max_slot_w}"
            );
        }

        // Whitespace-only sole label behaves like an empty plain-path label.
        let whitespace_only = frame(
            [1920, 1080],
            &[(
                " \t\n ".into(),
                sample_panel("p0", 0.0, 0.0, 200.0, "#2b6cb0"),
            )],
            &energies,
            1,
            0,
        )
        .unwrap();
        let xml_ws = roxmltree::Document::parse(&whitespace_only).unwrap();
        assert!(direct_labels(&xml_ws).is_empty());

        crate::export::parse_svg(svg).unwrap();
        crate::export::parse_svg(long_multiword).unwrap();
        crate::export::parse_svg(whitespace_only).unwrap();
    }

    #[test]
    fn rejects_invalid_sizes_panel_counts_and_malformed_panel_svgs() {
        let energies = [0.0, 5.0];
        let ok_panel = (
            "HOMO".into(),
            sample_panel("p0", 0.0, 0.0, 100.0, "#087e83"),
        );

        assert!(frame([0, 1080], std::slice::from_ref(&ok_panel), &energies, 0, 0).is_err());
        assert!(frame([1920, 0], std::slice::from_ref(&ok_panel), &energies, 0, 0).is_err());
        assert!(frame([1920, 1080], &[], &energies, 0, 0).is_err());
        assert!(frame([1920, 1080], &vec![ok_panel; 5], &energies, 0, 0).is_err());

        for bad in [
            "",
            "<div>not svg</div>",
            "<svgfoo viewBox=\"0 0 10 10\"></svgfoo>",
            "<svg viewBox=\"0 0 10 10\">",
            "<svg>missing dimensions</svg>",
            "<svg viewBox=\"0 0 0 100\"></svg>",
            "<svg viewBox=\"0 0 -10 10\"></svg>",
        ] {
            let result = frame(
                [1920, 1080],
                &[("HOMO".into(), bad.into())],
                &energies,
                0,
                0,
            );
            assert!(result.is_err(), "expected error for malformed SVG {bad:?}");
        }
    }

    #[test]
    fn rasterizes_composed_multi_panel_frame_with_resvg() {
        use resvg::tiny_skia::{Color, Pixmap, Transform};

        let svg = frame(
            [640, 360],
            &[
                (
                    "HOMO".into(),
                    sample_panel("p0", 0.0, 0.0, 200.0, "#2b6cb0"),
                ),
                (
                    "LUMO".into(),
                    sample_panel("p1", 0.0, 0.0, 200.0, "#c53030"),
                ),
            ],
            &[0.0, 12.0, -3.0],
            1,
            1,
        )
        .unwrap();

        let tree = crate::export::parse_svg(svg).unwrap();
        let mut pixmap = Pixmap::new(640, 360).unwrap();
        pixmap.fill(Color::WHITE);
        resvg::render(&tree, Transform::identity(), &mut pixmap.as_mut());

        let has_ink_in = |x_range: std::ops::Range<u32>, y_range: std::ops::Range<u32>| {
            y_range.into_iter().any(|y| {
                x_range.clone().any(|x| {
                    pixmap
                        .pixel(x, y)
                        .is_some_and(|p| p.red() < 245 || p.green() < 245 || p.blue() < 245)
                })
            })
        };
        assert!(has_ink_in(20..300, 30..280), "left panel should paint ink");
        assert!(
            has_ink_in(340..620, 30..280),
            "right panel should paint ink"
        );
    }
}
