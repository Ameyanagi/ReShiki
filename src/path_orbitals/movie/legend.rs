//! The energy timeline and readout under each frame of a reaction-path movie.
use std::fmt::Write;

const INK: &str = "#1b2328";
const MUTED: &str = "#5f6b73";
const TRACK: &str = "#c5ccd1";
const RULE: &str = "#dfe4e7";
const ACCENT: &str = "#087e83";
/// The bundled Liberation Sans faces also answer to Arial, so every frame
/// rasterizes with the same metrics and glyphs on every platform.
const FONT: &str = "Arial";

/// The legend band in its own `0 0 width height` box, designed at 1920 × 216.
/// The left shows the current frame's signed energy, the right the whole path
/// from R through TS‡ to P with the current frame marked on the curve.
/// `energies` are kcal/mol relative to R.
pub(super) fn legend(
    width: f32,
    height: f32,
    energies: &[f64],
    ts: usize,
    current: usize,
) -> String {
    let Some(&end) = energies.last() else {
        return String::new();
    };
    let last = energies.len() - 1;
    let saddle = energies.get(ts).copied().unwrap_or(end);
    let energy = energies.get(current).copied().unwrap_or(end);
    let (ts, current) = (ts.min(last), current.min(last));
    let s = (height / 216.).min(width / 1000.);
    let mut svg = String::new();

    // Readout. The tspan sets the unit after the number without measuring it.
    let x = 40. * s;
    text(
        &mut svg,
        x,
        62. * s,
        22. * s,
        MUTED,
        false,
        "start",
        "ΔE relative to R",
    );
    let _ = write!(
        svg,
        "<text x=\"{x:.1}\" y=\"{:.1}\" font-family=\"{FONT}\" font-size=\"{:.1}\" font-weight=\"700\" fill=\"{INK}\">{}<tspan dx=\"{:.1}\" font-size=\"{:.1}\" font-weight=\"400\" fill=\"{MUTED}\">kcal/mol</tspan></text>",
        134. * s,
        68. * s,
        signed(energy),
        12. * s,
        24. * s,
    );
    let state = if current == ts {
        "at TS‡"
    } else if current == 0 {
        "at R"
    } else if current == last {
        "at P"
    } else if current < ts {
        "R → TS‡"
    } else {
        "TS‡ → P"
    };
    text(&mut svg, x, 178. * s, 24. * s, ACCENT, true, "start", state);

    let (left, right) = (420. * s, width - 48. * s);
    let (top, bottom, axis) = (52. * s, height - 72. * s, height - 60. * s);
    let _ = write!(
        svg,
        "<path d=\"M{:.1} {:.1}V{:.1}\" stroke=\"{RULE}\" stroke-width=\"{:.1}\"/>",
        left - 36. * s,
        36. * s,
        height - 36. * s,
        1.5 * s,
    );

    // Scale. R sits on the zero line, so zero is always in range; a flat path
    // still gets a 1 kcal/mol window instead of a division by zero.
    let (lo, hi) = energies
        .iter()
        .fold((0_f64, 0_f64), |(lo, hi), &e| (lo.min(e), hi.max(e)));
    let pad = ((1. - (hi - lo)) / 2.).max(0.);
    let (lo, span) = (lo - pad, (hi - lo).max(1.));
    let px = |i: usize| match last {
        0 => (left + right) / 2.,
        _ => left + (right - left) * i as f32 / last as f32,
    };
    let py = |e: f64| bottom - ((e - lo) / span) as f32 * (bottom - top);
    let points = |count: usize| {
        energies
            .iter()
            .take(count)
            .enumerate()
            .fold(String::new(), |mut d, (i, &e)| {
                let _ = write!(d, "{:.1},{:.1} ", px(i), py(e));
                d
            })
    };

    let _ = write!(
        svg,
        "<path d=\"M{left:.1} {0:.1}H{right:.1}\" stroke=\"{RULE}\" stroke-width=\"{1:.1}\" stroke-dasharray=\"{2:.1} {2:.1}\"/>\
         <path d=\"M{left:.1} {axis:.1}H{right:.1}\" stroke=\"{RULE}\" stroke-width=\"{1:.1}\"/>",
        py(0.),
        1.5 * s,
        6. * s,
    );
    let line = |svg: &mut String, points: String, color: &str, stroke: f32| {
        let _ = write!(
            svg,
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{stroke:.1}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
            points.trim_end(),
        );
    };
    line(&mut svg, points(energies.len()), TRACK, 3. * s);
    if current > 0 {
        line(&mut svg, points(current + 1), ACCENT, 4.5 * s);
    }

    // The barrier height above the saddle, kept inside the plot.
    let tx = px(ts).clamp(left + 32. * s, right - 32. * s);
    let label = format!("{}‡", signed(saddle));
    text(
        &mut svg,
        tx,
        py(saddle) - 18. * s,
        20. * s,
        MUTED,
        false,
        "middle",
        &label,
    );

    // R, TS‡ and P ticks with their labels. A saddle next to an end pushes its
    // label sideways so the two never collide; the tick stays on the frame.
    let gap = 64. * s;
    let (first, end) = (px(0), px(last));
    for (index, name) in [(0, "R"), (ts, "TS‡"), (last, "P")] {
        if name == "TS‡" && (ts == 0 || ts == last) || name == "P" && last == 0 {
            continue;
        }
        let tick = px(index);
        let x = match name {
            "TS‡" if end - first >= 2. * gap => tick.clamp(first + gap, end - gap),
            _ => tick,
        };
        let _ = write!(
            svg,
            "<path d=\"M{tick:.1} {axis:.1}v{:.1}\" stroke=\"{MUTED}\" stroke-width=\"{:.1}\"/>",
            8. * s,
            1.5 * s,
        );
        let active = index == current;
        let color = if active { ACCENT } else { INK };
        text(
            &mut svg,
            x,
            height - 24. * s,
            24. * s,
            color,
            true,
            "middle",
            name,
        );
    }

    // The current frame: a guide down to the axis, then a dot on the curve.
    let (cx, cy) = (px(current), py(energy));
    let _ = write!(
        svg,
        "<path d=\"M{cx:.1} {cy:.1}V{axis:.1}\" stroke=\"{ACCENT}\" stroke-opacity=\"0.4\" stroke-width=\"{:.1}\"/>\
         <circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{:.1}\" fill=\"{ACCENT}\" fill-opacity=\"0.16\"/>\
         <circle cx=\"{cx:.1}\" cy=\"{cy:.1}\" r=\"{:.1}\" fill=\"{ACCENT}\" stroke=\"#ffffff\" stroke-width=\"{:.1}\"/>",
        1.5 * s,
        17. * s,
        8. * s,
        3. * s,
    );
    svg
}

/// One decimal with an explicit sign and a true minus; rounding to zero drops the sign.
fn signed(value: f64) -> String {
    let rounded = (value * 10.).round() / 10.;
    if rounded == 0. {
        "0.0".into()
    } else {
        format!("{rounded:+.1}").replace('-', "\u{2212}")
    }
}

#[allow(clippy::too_many_arguments)]
fn text(
    svg: &mut String,
    x: f32,
    y: f32,
    size: f32,
    color: &str,
    bold: bool,
    anchor: &str,
    value: &str,
) {
    let weight = if bold { 700 } else { 400 };
    let _ = write!(
        svg,
        "<text x=\"{x:.1}\" y=\"{y:.1}\" font-family=\"{FONT}\" font-size=\"{size:.1}\" font-weight=\"{weight}\" text-anchor=\"{anchor}\" fill=\"{color}\">{value}</text>"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circles(svg: &str) -> Vec<(f32, f32)> {
        svg.split("<circle ")
            .skip(1)
            .map(|tag| {
                let attr = |name: &str| {
                    let rest = &tag[tag.find(name).unwrap() + name.len()..];
                    rest[..rest.find('"').unwrap()].parse().unwrap()
                };
                (attr("cx=\""), attr("cy=\""))
            })
            .collect()
    }

    #[test]
    fn signs_values_with_a_true_minus() {
        assert_eq!(signed(12.44), "+12.4");
        assert_eq!(signed(-3.), "\u{2212}3.0");
        assert_eq!(signed(-0.04), "0.0");
        assert_eq!(signed(0.), "0.0");
    }

    #[test]
    fn shows_the_current_energy_labels_and_marker() {
        let energies = [0., 8., 23.1, 10., -12.];
        let svg = legend(1920., 216., &energies, 2, 3);
        assert!(svg.contains(">+10.0<tspan"));
        assert!(svg.contains(">+23.1‡</text>"));
        assert!(svg.contains("TS‡ → P"));
        for label in [">R</text>", ">TS‡</text>", ">P</text>"] {
            assert!(svg.contains(label), "{label}");
        }
        let (x, y) = circles(&svg)[1];
        assert_eq!(x, 420. + (1920. - 48. - 420.) * 0.75);
        assert!((52. ..=144.).contains(&y));
    }

    #[test]
    fn stays_finite_and_inside_its_box_for_awkward_paths() {
        let cases: [(&[f64], usize, usize); 5] = [
            (&[0., 0., 0.], 1, 1),
            (&[0.], 0, 0),
            (&[0., 40.], 1, 0),
            (&[0., 0.2, 60., 0.1, 0., -0.1, -0.2, -0.3], 2, 7),
            (&[0., -5., -9.], 0, 2),
        ];
        for (width, height) in [(1920., 216.), (960., 108.), (640., 216.)] {
            for (energies, ts, current) in cases {
                let svg = legend(width, height, energies, ts, current);
                assert!(!svg.contains("NaN") && !svg.contains("inf"), "{svg}");
                for (x, y) in circles(&svg) {
                    assert!((0. ..=width).contains(&x) && (0. ..=height).contains(&y));
                }
            }
        }
    }

    #[test]
    fn keeps_a_saddle_label_clear_of_the_ends() {
        let energies: Vec<f64> = (0..40)
            .map(|i| if i == 1 { 30. } else { -f64::from(i) })
            .collect();
        let svg = legend(1920., 216., &energies, 1, 0);
        let label = svg.find(">TS‡</text>").unwrap();
        let tag = &svg[svg[..label].rfind("<text").unwrap()..label];
        let x: f32 = tag[9..tag[9..].find('"').unwrap() + 9].parse().unwrap();
        assert!(x >= 420. + 64. - 0.05);
    }
}
