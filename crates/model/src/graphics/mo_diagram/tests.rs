use super::*;
use crate::document::{CALCULATIONS, MO_AXIS_BREAKS, MO_ENERGY_AXES};
use crate::models3d::surface::{OrbitalRef, Snapshot};
use reshiki_qcdata::Spin;

fn column(spin: Spin, label: &str, energies: &[f64], occupied: usize) -> Column {
    Column {
        spin,
        label: label.into(),
        energies_ev: energies.to_vec(),
        occupations: vec![],
        occupied: Some(occupied),
    }
}

fn benzene() -> MoDiagram {
    MoDiagram::new(
        1,
        "old".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-13.8, -10.95, -10.95, -6.02, -6.02, -2.1],
            3,
        )],
    )
}

const DIELS_ALDER_ENERGIES: [f64; 6] = [-10.28, -9.07, -9.01, 0.53, 1.22, 4.54];

fn diels_alder() -> MoDiagram {
    MoDiagram::new(
        1,
        "diels-alder".into(),
        vec![column(Spin::Alpha, "", &DIELS_ALDER_ENERGIES, 3)],
    )
}

fn wide_water() -> MoDiagram {
    // Occupied and low virtual levels from the ORCA TZVP water fixture, in eV.
    let mut mo = MoDiagram::new(
        1,
        "water".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[
                -559.461, -36.722, -19.441, -15.817, -13.824, 3.472, 5.372, 14.248,
            ],
            5,
        )],
    );
    mo.below = 4;
    mo.layout = MoLayout::Legacy;
    mo
}

fn placed(mo: MoDiagram, style: &DrawingStyle) -> Graphic {
    let (w, h) = mo.natural_size(style);
    Graphic::mo_diagram(
        2,
        Point::new(4., 8.),
        Point::new(w, h),
        mo,
        GraphicStyle {
            width_pt: style.line_width_pt,
            ..GraphicStyle::default()
        },
    )
}

fn read_native(graphic: Graphic) -> Result<Document, String> {
    let doc = Document {
        version: MO_ENERGY_AXES,
        graphics: vec![graphic],
        ..Document::default()
    };
    Document::from_json(&serde_json::to_vec(&doc).unwrap())
}

fn picture(result: &str, column: u8, spin: Spin, index: u32) -> MoPicture {
    MoPicture {
        column,
        figure: Figure {
            orbital: OrbitalRef {
                result: result.into(),
                spin,
                index,
                localized: false,
            },
            iso: 0.07,
            look: Default::default(),
            snapshot: Some(Snapshot {
                esp_limit: None,
                phase_colors: None,
                view: "before".into(),
                reach: 1.,
                shapes: "old".into(),
            }),
        },
    }
}

#[test]
fn closed_shell_labels_and_orders_degenerate_bars() {
    let mut mo = benzene();
    mo.layout = MoLayout::Legacy;
    let layout = Layout::new(&mo, &style::DEFAULT);
    let c = &layout.columns[0];
    assert_eq!(
        c.groups
            .iter()
            .map(|g| g.levels.clone())
            .collect::<Vec<_>>(),
        vec![5..=5, 3..=4, 1..=2, 0..=0]
    );
    assert!(
        c.groups
            .windows(2)
            .all(|pair| pair[0].energy > pair[1].energy && pair[0].label_y < pair[1].label_y)
    );
    let em = layout.font.size();
    let bars: Vec<_> = c.bars(&c.groups[2], em).collect();
    assert_eq!(bars.len(), 2);
    assert!(bars[0].2 < bars[1].1);
    assert!((bars[0].2 - bars[0].1 - 2.5 * em).abs() < 0.001);
    let mut g = placed(mo.clone(), &style::DEFAULT);
    g.style.width_pt = 12.;
    let (parts, labels) = g.mo_parts(&style::DEFAULT);
    for (index, left, right) in bars {
        let y = c.groups[2].bar_y(index);
        let commands = [
            PathCommand::Move(layout.world(&g, Point::new(left, y))),
            PathCommand::Line(layout.world(&g, Point::new(right, y))),
        ];
        let bar = parts.iter().find(|part| part.commands == commands).unwrap();
        assert_eq!(bar.style.width_pt, 12.);
        assert!(!bar.style.round_caps());
    }
    let texts: Vec<_> = labels.iter().map(|a| a.text.as_str()).collect();
    assert!(texts.contains(&"HOMO  −10.95 eV · 2-fold"));
    assert!(texts.contains(&"LUMO  −6.02 eV · 2-fold"));
    assert!(texts.contains(&"gap 4.93 eV"));
    assert_eq!(&texts[..5], &["eV", "−14", "−10", "−6", "−2"]);
    // Occupations fall back to the occupied-level count. Every filled bar has two arrows.
    assert_eq!(
        parts
            .iter()
            .filter(|part| matches!(
                part.commands.as_slice(),
                [PathCommand::Move(left), PathCommand::Line(tip), PathCommand::Line(right)]
                    if left.y == right.y && left.y != tip.y && left.x < tip.x && tip.x < right.x
            ))
            .count(),
        6
    );
}

#[test]
fn default_diagram_places_each_bar_at_its_energy_on_the_ev_axis() {
    let graphic = placed(diels_alder(), &style::DEFAULT);
    let (parts, labels) = graphic.mo_parts(&style::DEFAULT);
    let mut ticks = labels.iter().filter_map(|label| {
        let value: f64 = label.text.replace('−', "-").parse().ok()?;
        Some((value, label.centre().y))
    });
    let (low, low_y) = ticks.next().unwrap();
    let (high, high_y) = ticks.next_back().unwrap();
    let bars: Vec<_> = parts
        .iter()
        .filter(|part| part.style.flat_caps)
        .map(|part| match part.commands.as_slice() {
            [PathCommand::Move(left), PathCommand::Line(right)] if left.y == right.y => {
                (*left, *right)
            }
            _ => panic!("expected a horizontal orbital bar"),
        })
        .collect();
    assert_eq!(bars.len(), DIELS_ALDER_ENERGIES.len());
    let ev_per_pixel = (high - low) / f64::from(low_y - high_y);
    for ((bar, _), energy) in bars.iter().zip(DIELS_ALDER_ENERGIES.into_iter().rev()) {
        let drawn_energy = low + f64::from(low_y - bar.y) * ev_per_pixel;
        assert!(
            (drawn_energy - energy).abs() <= ev_per_pixel,
            "{energy} eV was drawn at {drawn_energy} eV"
        );
    }
    assert!(
        bars[3].0.x == bars[4].0.x && bars[3].1.x == bars[4].1.x,
        "close occupied bars align at distinct heights"
    );
}

#[test]
fn wide_water_diagram_fits_without_dropping_a_level() {
    for style in [MoLayout::Legacy, MoLayout::Aligned] {
        let mut mo = wide_water();
        mo.layout = style;
        assert_wide_water_energy_scale(mo);
    }
}

fn assert_wide_water_energy_scale(mo: MoDiagram) {
    let graphic = placed(mo.clone(), &style::DEFAULT);
    let layout = Layout::new(&mo, &style::DEFAULT);
    if mo.layout == MoLayout::Legacy {
        let linear = Layout::build(&mo, &style::DEFAULT, None, None);
        assert!(graphic.axis_x.x <= 0.8 * linear.width);
    }
    assert_eq!(
        layout
            .lines
            .iter()
            .filter(|points| matches!(
                points.as_slice(),
                [a, b] if a.x < b.x && a.y > b.y
            ))
            .count(),
        2,
        "the broken axis has two slash marks",
    );
    let (parts, labels) = graphic.mo_parts(&style::DEFAULT);
    assert_eq!(parts.iter().filter(|p| p.style.flat_caps).count(), 8);
    assert!(!labels.iter().any(|label| label.text == "Axis break"));

    let ticks: Vec<_> = labels
        .iter()
        .filter_map(|label| {
            let energy = label.text.replace('−', "-").parse::<f64>().ok()?;
            Some((energy, label.centre().y))
        })
        .collect();
    let (core, frontier) = ticks.split_at(ticks.partition_point(|&(energy, _)| energy < -100.));
    let scale = |ticks: &[(f64, f32)]| {
        let (lo, bottom) = ticks[0];
        let (hi, top) = ticks[1];
        (hi - lo) / f64::from(bottom - top)
    };
    assert!((scale(core) - scale(frontier)).abs() < 1e-5);
    for (part, &energy) in parts
        .iter()
        .filter(|p| p.style.flat_caps)
        .zip(mo.columns[0].energies_ev.iter().rev())
    {
        let PathCommand::Move(bar) = part.commands[0] else {
            panic!("orbital bar must start at its energy");
        };
        let ticks = if energy < -100. { core } else { frontier };
        let (lo, bottom) = ticks[0];
        let plotted = lo + f64::from(bottom - bar.y) * scale(ticks);
        assert!((plotted - energy).abs() < 0.001, "{energy} eV at {plotted}");
    }
}

#[test]
fn multiple_core_bands_break_without_splitting_the_frontier_gap() {
    let mut mo = wide_water();
    // Include two different core energies, as in an all-electron CH2O result.
    mo.columns[0].energies_ev[0] = -521.;
    mo.columns[0].energies_ev.insert(1, -280.);
    mo.columns[0].occupied = Some(6);
    mo.below = 5;
    assert_eq!(BrokenAxis::new(&mo).unwrap().breaks.len(), 2);
    let graphic = placed(mo, &style::DEFAULT);
    let (_, labels) = graphic.mo_parts(&style::DEFAULT);
    assert!(labels.iter().any(|a| a.text == "gap 17.30 eV"));

    let mut mo = diels_alder();
    for unoccupied in &mut mo.columns[0].energies_ev[3..] {
        *unoccupied += 100.;
    }
    assert!(
        BrokenAxis::new(&mo).is_none(),
        "keep the frontier gap on one scale"
    );
}

#[test]
fn a_break_just_below_the_homo_keeps_the_frontier_gap_continuous() {
    let mo = MoDiagram::new(
        1,
        "core-gap".into(),
        vec![column(Spin::Alpha, "", &[-560., -12., -5.], 2)],
    );
    let axis = BrokenAxis::new(&mo).unwrap();
    assert_eq!(axis.breaks.len(), 1);
    let gap = &axis.breaks[0];
    assert!(gap.lo >= -560. && gap.hi <= -12.);
    let delta = axis.display(-5.) - axis.display(-12.);
    assert!((delta - 7.).abs() < 1e-10);
}

#[test]
fn reopening_an_unbroken_version_50_diagram_leaves_its_frame_and_version_unchanged() {
    let mut mo = diels_alder();
    mo.layout = MoLayout::Legacy;
    let graphic = placed(mo, &style::DEFAULT);
    let opened = read_native(graphic.clone()).unwrap();
    assert_eq!(opened.graphics[0], graphic);
    let saved = Document::from_json(&opened.file_json().unwrap()).unwrap();
    assert_eq!(saved.version, MO_ENERGY_AXES);
    assert_eq!(saved.graphics[0], graphic);
}

#[test]
fn reopening_a_linear_wide_diagram_refits_the_frame_once() {
    let style = &style::DEFAULT;
    let mo = wide_water();
    let before = Layout::build(&mo, style, None, None);
    let after = Layout::new(&mo, style);
    assert!(before.width > after.width);
    let mut original = placed(mo, style);
    let scale = 0.8;
    original.axis_x = Point::new(0.6 * before.width * scale, 0.8 * before.width * scale);
    original.axis_y = Point::new(-0.8 * before.height * scale, 0.6 * before.height * scale);
    let doc = Document {
        version: MO_ENERGY_AXES,
        graphics: vec![original.clone()],
        ..Document::default()
    };
    let opened = Document::from_json(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(opened.version, MO_AXIS_BREAKS);
    assert_eq!(opened.file_version(), MO_AXIS_BREAKS);
    let graphic = &opened.graphics[0];
    assert_eq!(graphic.origin, original.origin);
    let (sx, sy) = (
        graphic.axis_x.x.hypot(graphic.axis_x.y) / after.width,
        graphic.axis_y.x.hypot(graphic.axis_y.y) / after.height,
    );
    assert!((sx - scale).abs() < 0.001 && (sy - scale).abs() < 0.001);
    assert!((graphic.axis_x.x / graphic.axis_x.y - 0.75).abs() < 0.001);
    assert!((graphic.axis_y.y / graphic.axis_y.x + 0.75).abs() < 0.001);
    let loaded_again = Document::from_json(&opened.file_json().unwrap()).unwrap();
    assert_eq!(loaded_again.graphics[0], *graphic);
}

#[test]
fn crowded_diels_alder_levels_have_separate_label_leaders() {
    for (style, min_leaders) in [(MoLayout::Legacy, 3), (MoLayout::Aligned, 2)] {
        let mut mo = diels_alder();
        mo.layout = style;
        let layout = Layout::new(&mo, &style::DEFAULT);
        // Aligned labels next to their bar need fewer leaders.
        assert!(layout.label_leaders.len() >= min_leaders, "{style:?}");
        assert_separate_label_leaders(&layout);
    }
}

#[test]
fn crowded_degenerate_levels_keep_each_electron_arrow_visible() {
    for layout in [MoLayout::Aligned, MoLayout::Grouped, MoLayout::Frontier] {
        assert_crowded_degenerate_arrows(layout);
    }
}

fn assert_crowded_degenerate_arrows(mode: MoLayout) {
    let energies = &[-11.25, -10.95, -10.95, -6.02, 5.];
    for columns in [
        vec![column(Spin::Alpha, "", energies, 3)],
        vec![
            column(Spin::Alpha, "α", energies, 3),
            column(Spin::Beta, "β", energies, 3),
        ],
    ] {
        let mut mo = MoDiagram::new(1, "crowded-electrons".into(), columns);
        mo.layout = mode;
        let graphic = placed(mo.clone(), &style::DEFAULT);
        let layout = Layout::new(&mo, &style::DEFAULT);
        let em = layout.font.size();
        let (parts, _) = layout.ink(&graphic, &mo);
        for c in &layout.columns {
            let group = c.groups.iter().find(|g| g.levels == (1..=2)).unwrap();
            let mut directions = vec![];
            for (index, left, right) in c.bars(group, em) {
                let bar_lo = layout.world(&graphic, Point::new(left, group.bar_y(index)));
                let bar_hi = layout.world(&graphic, Point::new(right, group.bar_y(index)));
                let mut shafts: Vec<_> = parts
                    .iter()
                    .filter(|(level, _)| *level == Some((c.index, index)))
                    .map(|(_, part)| part)
                    .filter(|p| p.style.width_pt == graphic.style.width_pt * 0.78)
                    .filter_map(|p| match p.commands.as_slice() {
                        [PathCommand::Move(tail), PathCommand::Line(tip)]
                            if tail.x == tip.x
                                && bar_lo.x < tail.x
                                && tail.x < bar_hi.x
                                && tail.y.min(tip.y) < bar_lo.y
                                && tail.y.max(tip.y) > bar_lo.y =>
                        {
                            assert!((tail.y - tip.y).abs() >= em * 0.25);
                            Some((tail.x, tip.y > tail.y))
                        }
                        _ => None,
                    })
                    .collect();
                shafts.sort_by(|a, b| a.0.total_cmp(&b.0));
                directions.extend(shafts.into_iter().map(|(_, down)| down));
            }
            let expected = if layout.closed {
                vec![false, true, false, true]
            } else {
                vec![c.beta; 2]
            };
            assert_eq!(directions, expected, "column {}", c.index);
        }
    }
}

#[test]
fn aligned_gap_label_clears_crowded_frontier_labels() {
    let mut mo = MoDiagram::new(
        1,
        "tight-gap".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-11.4, -11.2, -11., -10.85, -6.45, 10.],
            4,
        )],
    );
    mo.below = 3;
    // Georgia uses a gap label below the former 5.2 em cutoff. When the face
    // is unavailable, the same geometry must clear the fallback glyphs.
    let style = DrawingStyle {
        font_family: "Georgia".into(),
        ..style::DEFAULT.clone()
    };
    let layout = Layout::new(&mo, &style);
    let gap = layout
        .labels
        .iter()
        .find(|l| l.text.starts_with("ΔE = "))
        .unwrap();
    let bracket = &layout.lines[layout.gap_line.unwrap()];
    let gap_height = (bracket[2].y - bracket[1].y).abs();
    let em = layout.font.size();
    assert!(
        (2. * em..=2.5 * em).contains(&gap_height),
        "gap {} em",
        gap_height / em
    );
    for label in layout.labels.iter().filter(|l| l.orbital.is_some()) {
        let separate = (label.left.y - gap.left.y).abs() >= (gap.size + label.size) / 2.
            || gap.left.x + gap.width < label.left.x
            || label.left.x + label.width < gap.left.x;
        assert!(separate, "{:?} overlaps {}", label.text, gap.text);
    }
    let homo = layout
        .labels
        .iter()
        .find(|l| l.orbital == Some((0, 3)))
        .unwrap();
    assert!(
        layout
            .label_leaders
            .iter()
            .any(|leader| { leader.last().is_some_and(|end| end.y == homo.left.y) }),
        "the crowded HOMO should have a leader"
    );

    let bounds = crate::graphics::table::Frame {
        origin: gap.left.offset(0., -gap.size / 2.),
        axis_x: Point::new(gap.width, 0.),
        axis_y: Point::new(0., gap.size),
    };
    assert!(
        layout
            .label_leaders
            .iter()
            .all(|leader| leader.windows(2).all(|pair| {
                crate::graphics::table::clip::segment(bounds, pair[0], pair[1]).is_none()
            })),
        "a level leader crosses the gap label"
    );
}

#[test]
fn aligned_gap_label_uses_the_open_space_between_frontier_bars() {
    let mut mo = MoDiagram::new(
        1,
        "open-gap".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-10.9, -10.7, -10.35, -8.91, 1.63, 7.34, 7.78],
            4,
        )],
    );
    mo.below = 3;
    mo.above = 2;
    let layout = Layout::new(&mo, &style::DEFAULT);
    let gap = layout
        .labels
        .iter()
        .find(|label| label.text == "ΔE = 10.54 eV")
        .unwrap();
    let bracket = &layout.lines[layout.gap_line.unwrap()];
    assert!(
        gap.left.x > bracket[1].x,
        "the gap label fits between the bars"
    );
}

#[test]
fn grouped_arrows_stay_above_bar_in_a_cluster() {
    let mut mo = MoDiagram::new(
        1,
        "crowded-cluster".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-20., -11.31, -11.1, -10.82, -7., -3., 5.],
            4,
        )],
    );
    mo.layout = MoLayout::Grouped;
    mo.below = 3;
    let layout = Layout::new(&mo, &style::DEFAULT);
    let em = layout.font.size();
    let column = &layout.columns[0];
    let group = column.groups.iter().find(|g| g.levels == (2..=2)).unwrap();
    assert!(group.cluster_label_y.is_some());
    let (_, left, right) = column.bars(group, em).next().unwrap();
    let graphic = placed(mo.clone(), &style::DEFAULT);
    let (parts, _) = layout.ink(&graphic, &mo);
    let bar_lo = layout.world(&graphic, Point::new(left, group.bar_y(2)));
    let bar_hi = layout.world(&graphic, Point::new(right, group.bar_y(2)));
    let mut shafts: Vec<_> = parts
        .iter()
        .filter(|(level, _)| *level == Some((0, 2)))
        .map(|(_, part)| part)
        .filter(|p| p.style.width_pt == graphic.style.width_pt * 0.78)
        .filter_map(|p| match p.commands.as_slice() {
            [PathCommand::Move(tail), PathCommand::Line(tip)]
                if tail.x == tip.x
                    && bar_lo.x < tail.x
                    && tail.x < bar_hi.x
                    && tail.y.min(tip.y) < bar_lo.y
                    && tail.y.max(tip.y) > bar_lo.y =>
            {
                assert!((tail.y - tip.y).abs() >= em * 0.25);
                Some((tail.x, tip.y > tail.y))
            }
            _ => None,
        })
        .collect();
    shafts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let directions: Vec<_> = shafts.into_iter().map(|(_, down)| down).collect();
    assert_eq!(directions, [false, true]);
}

#[test]
fn frontier_labels_keep_arrows_above_bars_for_a_hidden_group() {
    let mut mo = MoDiagram::new(
        1,
        "hidden-degenerate".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-11.25, -10.95, -10.95, -10.75, -6.02, 5.],
            4,
        )],
    );
    mo.layout = MoLayout::Frontier;
    mo.below = 3;
    let layout = Layout::new(&mo, &style::DEFAULT);
    let em = layout.font.size();
    let c = &layout.columns[0];
    let group = c.groups.iter().find(|g| g.levels == (1..=2)).unwrap();
    assert!(group.labels.is_empty());
    let graphic = placed(mo.clone(), &style::DEFAULT);
    let (parts, _) = layout.ink(&graphic, &mo);
    let mut found = vec![];
    for (index, left, right) in c.bars(group, em) {
        let bar_lo = layout.world(&graphic, Point::new(left, group.bar_y(index)));
        let bar_hi = layout.world(&graphic, Point::new(right, group.bar_y(index)));
        let mut shafts: Vec<_> = parts
            .iter()
            .filter(|(level, _)| *level == Some((0, index)))
            .map(|(_, part)| part)
            .filter(|p| p.style.width_pt == graphic.style.width_pt * 0.78)
            .filter_map(|p| match p.commands.as_slice() {
                [PathCommand::Move(tail), PathCommand::Line(tip)]
                    if tail.x == tip.x
                        && bar_lo.x < tail.x
                        && tail.x < bar_hi.x
                        && tail.y.min(tip.y) < bar_lo.y
                        && tail.y.max(tip.y) > bar_lo.y =>
                {
                    assert!((tail.y - tip.y).abs() >= em * 0.25);
                    Some((tail.x, (0_u8, index), tip.y > tail.y))
                }
                _ => None,
            })
            .collect();
        shafts.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.extend(shafts.into_iter().map(|(_, lvl, down)| (lvl, down)));
    }
    assert_eq!(
        found,
        [
            ((0, 1), false),
            ((0, 1), true),
            ((0, 2), false),
            ((0, 2), true)
        ]
    );
    assert_eq!(
        mo.level_description(0, 1).as_deref(),
        Some("HOMO−2, −10.95 eV")
    );
    assert_eq!(
        mo.level_description(0, 2).as_deref(),
        Some("HOMO−1, −10.95 eV")
    );
}

#[test]
fn near_degenerate_benzene_levels_have_separate_label_leaders() {
    let mut mo = benzene();
    mo.columns[0].energies_ev[2] += 0.002;
    mo.columns[0].energies_ev[4] += 0.003;
    let layout = Layout::new(&mo, &style::DEFAULT);
    assert_eq!(layout.columns[0].groups.len(), 4);
    assert!(layout.label_leaders.len() >= 2);
    assert_separate_label_leaders(&layout);
}

fn assert_separate_label_leaders(layout: &Layout) {
    // Two diagonal leaders can share bounding-box space without meeting.
    let cross =
        |a: Point, b: Point, c: Point| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    for (i, first) in layout.label_leaders.iter().enumerate() {
        for second in layout.label_leaders.iter().skip(i + 1) {
            for a in first.windows(2) {
                for b in second.windows(2) {
                    let intersects = cross(a[0], a[1], b[0]) * cross(a[0], a[1], b[1]) < 0.
                        && cross(b[0], b[1], a[0]) * cross(b[0], b[1], a[1]) < 0.;
                    let endpoint_hits = |p: Point, q: &[Point]| {
                        crate::graphics::segment_distance(p, q[0], q[1]) < 1e-4
                    };
                    assert!(
                        !intersects
                            && !a.iter().any(|&p| endpoint_hits(p, b))
                            && !b.iter().any(|&p| endpoint_hits(p, a)),
                        "leaders cross between {a:?} and {b:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn opening_a_legacy_mo_diagram_preserves_its_label_size_and_affine_scale() {
    crate::atom_labels::test_support::with_fonts(|| {
        // Measured on the base build (0079e695b) with the bundled Liberation Sans.
        const LEGACY_WIDTH: f32 = 696.4579;
        const LEGACY_HEIGHT: f32 = 325.20837;
        let doc_style = &DrawingStyle {
            font_family: "Liberation Sans".into(),
            ..style::DEFAULT.clone()
        };
        let mut mo = diels_alder();
        mo.layout = MoLayout::Legacy;
        let layout = Layout::new(&mo, doc_style);
        assert!(layout.width > LEGACY_WIDTH);
        let mut graphic = placed(mo, doc_style);
        let label_scale = 0.65;
        graphic.axis_x = Point::new(
            0.6 * LEGACY_WIDTH * label_scale,
            0.8 * LEGACY_WIDTH * label_scale,
        );
        graphic.axis_y = Point::new(-0.8 * LEGACY_HEIGHT, 0.6 * LEGACY_HEIGHT);
        let legacy = Document {
            version: CALCULATIONS,
            drawing_style: doc_style.clone(),
            graphics: vec![graphic.clone()],
            ..Document::default()
        };
        let opened = Document::from_native_file(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        let reopened = &opened.graphics[0];
        assert_eq!(opened.file_version(), MO_ENERGY_AXES);
        assert_eq!(reopened.origin, graphic.origin);
        assert_eq!(reopened.axis_y, graphic.axis_y);
        assert!((reopened.axis_x.x - 0.6 * layout.width * label_scale).abs() < 0.001);
        assert!((reopened.axis_x.y - 0.8 * layout.width * label_scale).abs() < 0.001);
        let (_, labels) = reopened.mo_parts(doc_style);
        let homo = labels
            .iter()
            .find(|label| label.text.starts_with("HOMO "))
            .unwrap();
        assert!((homo.format.style.size_pt - doc_style.font_size_pt * label_scale).abs() < 0.001);
        let resaved = Document::from_native_file(&opened.file_json().unwrap()).unwrap();
        assert_eq!(resaved.graphics[0].axis_x, reopened.axis_x);
    });
}

#[test]
fn open_shell_bars_follow_the_axis_in_both_spin_columns() {
    let mo = MoDiagram::new(
        1,
        "open-shell".into(),
        vec![
            column(Spin::Alpha, "α", &[-12., -9.07, -9.01, 0.53, 1.22, 4.54], 3),
            column(Spin::Beta, "β", &[-12.03, -9.065, -9., 0.79, 1.23, 4.58], 2),
        ],
    );
    let layout = Layout::new(&mo, &style::DEFAULT);
    let mut ticks = layout.labels.iter().filter_map(|label| {
        let value: f64 = label.text.replace('−', "-").parse().ok()?;
        Some((value, label.left.y))
    });
    let (low, low_y) = ticks.next().unwrap();
    let (high, high_y) = ticks.next_back().unwrap();
    let ev_per_pixel = (high - low) / f64::from(low_y - high_y);
    for (column, source) in layout.columns.iter().zip(&mo.columns) {
        for group in &column.groups {
            for index in group.levels.clone() {
                let rendered = low + f64::from(low_y - group.bar_y(index)) * ev_per_pixel;
                assert!((rendered - source.energies_ev[index]).abs() <= ev_per_pixel);
            }
        }
    }
}

#[test]
fn range_includes_whole_groups_and_separates_close_levels() {
    let mut mo = benzene();
    mo.below = 0;
    mo.above = 0;
    let layout = Layout::new(&mo, &style::DEFAULT);
    assert_eq!(layout.columns[0].groups[0].levels, 3..=4);
    assert_eq!(layout.columns[0].groups[1].levels, 1..=2);
    mo.columns[0].energies_ev = (0..18).map(|i| -1. + f64::from(i) * 0.006).collect();
    mo.columns[0].occupied = Some(9);
    mo.below = 8;
    mo.above = 8;
    let layout = Layout::new(&mo, &style::DEFAULT);
    let groups = &layout.columns[0].groups;
    assert_eq!(groups.len(), 18);
    let em = layout.font.size();
    assert!(
        groups
            .iter()
            .all(|g| { g.bar_ys.iter().all(|y| *y > em && *y < layout.height - em) })
    );
    assert!(
        groups
            .windows(2)
            .all(|pair| pair[1].label_y - pair[0].label_y >= 1.28 * em - 0.001)
    );
    mo.columns[0].occupied = None;
    let layout = Layout::new(&mo, &style::DEFAULT);
    assert_eq!(layout.columns[0].groups.len(), 5);
}

#[test]
fn the_saved_open_shell_layout_draws_only_frontier_labels() {
    let mut mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-12., -10., -8., -3.], 2),
            column(Spin::Beta, "β", &[-13., -9., -4., -2.], 1),
        ],
    );
    mo.layout = MoLayout::Legacy;
    let layout = Layout::new(&mo, &style::DEFAULT);
    assert!(layout.columns[0].left < layout.columns[1].left);
    let g = placed(mo, &style::DEFAULT);
    let (parts, labels) = g.mo_parts(&style::DEFAULT);
    let texts: Vec<_> = labels.iter().map(|a| a.text.as_str()).collect();
    assert!(texts.contains(&"α") && texts.contains(&"β"));
    assert!(texts.contains(&"gap 1.00 eV"));
    assert_eq!(
        texts
            .iter()
            .filter(|s| s.starts_with("α ") || s.starts_with("β "))
            .copied()
            .collect::<Vec<_>>(),
        vec![
            "α LUMO  −8.00 eV",
            "α HOMO  −10.00 eV",
            "β LUMO  −9.00 eV",
            "β HOMO  −13.00 eV"
        ]
    );
    let arrows: Vec<_> = parts
        .iter()
        .filter_map(|part| match part.commands.as_slice() {
            [
                PathCommand::Move(tail),
                PathCommand::Line(tip),
                PathCommand::Line(_),
            ] => Some(tip.y > tail.y),
            _ => None,
        })
        .collect();
    assert_eq!(arrows, vec![false, false, true]);
}

#[test]
fn open_shell_rows_keep_the_gap_and_both_columns_in_energy_order() {
    let mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-7., -6., -5., -1., 2., 5.], 3),
            column(Spin::Beta, "β", &[-8., -4.5, 6., 7., 8., 9.], 1),
        ],
    );
    let layout = Layout::new(&mo, &style::DEFAULT);
    let mut groups: Vec<_> = layout.columns.iter().flat_map(|c| &c.groups).collect();
    groups.sort_by(|a, b| b.energy.total_cmp(&a.energy));
    assert!(
        groups
            .windows(2)
            .all(|pair| pair[0].label_y < pair[1].label_y)
    );
    let spacing = 1.28 * layout.font.size();
    for c in &layout.columns {
        assert!(
            c.groups
                .windows(2)
                .all(|pair| pair[1].label_y - pair[0].label_y >= spacing - 0.001)
        );
    }
    let homo = group_y(&layout.columns, (0, 2)).unwrap();
    let lumo = group_y(&layout.columns, (1, 1)).unwrap();
    assert!(lumo < homo);
    assert!(layout.lines.iter().any(|line| {
        matches!(line.as_slice(), [_, start, end, _] if start.y == homo && end.y == lumo)
    }));
    assert!(
        layout
            .labels
            .iter()
            .any(|label| label.text == "ΔE = 0.50 eV")
    );
}

#[test]
fn nearby_spin_groups_share_a_row_without_merging_alpha_groups() {
    let mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-9., -5.008, -5., -1.], 2),
            column(Spin::Beta, "β", &[-8., -5.004, 0.], 1),
        ],
    );
    let layout = Layout::new(&mo, &style::DEFAULT);
    let beta_group = layout.columns[1]
        .groups
        .iter()
        .find(|group| group.levels.contains(&1))
        .unwrap();
    let alpha = &layout.columns[0];
    let group = alpha
        .groups
        .iter()
        .find(|g| g.row == beta_group.row)
        .unwrap();
    assert!(group.bar_y(2) < beta_group.bar_y(1));
    assert_eq!(group.levels, 2..=2);
    let bars: Vec<_> = alpha.bars(group, layout.font.size()).collect();
    assert!(matches!(bars.as_slice(), [(2, _, _)]));
    let homo = group_y(&layout.columns, (0, 1)).unwrap();
    let beta = beta_group.bar_y(1);
    assert!(beta < homo);
    assert!(layout.lines.iter().any(|line| {
        matches!(line.as_slice(), [_, start, end, _] if start.y == homo && end.y == beta)
    }));
}

#[test]
fn beta_without_occupations_keeps_the_alpha_frontier_rows_apart() {
    let mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-5.008, -5.000], 1),
            Column {
                occupied: None,
                ..column(Spin::Beta, "β", &[-5.004], 0)
            },
        ],
    );
    let layout = Layout::new(&mo, &style::DEFAULT);
    let homo = group_y(&layout.columns, (0, 0)).unwrap();
    let lumo = group_y(&layout.columns, (0, 1)).unwrap();
    let beta = group_y(&layout.columns, (1, 0)).unwrap();
    assert!(lumo < beta && beta < homo);
    assert!(
        layout.columns[0]
            .groups
            .iter()
            .any(|g| g.row == layout.columns[1].groups[0].row)
    );
    // Separate spins without β occupations have no gap, as in the Summary.
    assert!(
        !layout
            .labels
            .iter()
            .any(|label| label.text.starts_with("ΔE"))
    );
    assert!(
        !layout
            .labels
            .iter()
            .any(|label| label.text.contains("fold"))
    );
}

#[test]
fn text_uses_the_smaller_frame_scale() {
    let mut g = placed(benzene(), &style::DEFAULT);
    let (_, natural) = g.mo_parts(&style::DEFAULT);
    for (x, y) in [(0.5, 1.), (1., 0.5)] {
        let (axis_x, axis_y) = (g.axis_x, g.axis_y);
        g.axis_x.x *= x;
        g.axis_y.y *= y;
        let (_, compressed) = g.mo_parts(&style::DEFAULT);
        assert_eq!(compressed.len(), natural.len());
        for (a, b) in natural.iter().zip(compressed) {
            assert_eq!(a.text, b.text);
            assert!((a.format.style.size_pt * 0.5 - b.format.style.size_pt).abs() < 0.001);
        }
        (g.axis_x, g.axis_y) = (axis_x, axis_y);
    }
}

#[test]
fn level_at_identifies_a_rotated_bar_and_label() {
    let style = DrawingStyle {
        font_family: "Georgia".into(),
        font_size_pt: 14.,
        ..style::DEFAULT.clone()
    };
    let mut g = placed(benzene(), &style);
    let origin = g.origin;
    g.map_positions(|p| p.turned(origin, 35.));
    assert!(g.edit_points().is_empty());
    let mo = g.mo.as_deref().unwrap();
    let layout = Layout::new(mo, &style);
    let c = &layout.columns[0];
    let group = &c.groups[2];
    let (index, left, right) = c.bars(group, layout.font.size()).next().unwrap();
    let point = layout.world(&g, Point::new((left + right) / 2., group.bar_y(index)));
    assert_eq!(mo.level_at_with_style(&g, point, &style), Some((0, 1)));
    let label = layout
        .labels
        .iter()
        .find(|l| l.orbital == Some((0, 2)))
        .unwrap();
    assert_eq!(
        mo.level_at_with_style(&g, layout.annotation(&g, label).centre(), &style),
        Some((0, 2))
    );
    let blank = layout.world(&g, Point::new(1., 1.));
    assert!(g.hit(blank, 0.));
    assert_eq!(mo.level_at_with_style(&g, blank, &style), None);
    assert_eq!(mo.level_at(&g, Point::new(-1000., -1000.)), None);
    for corner in g.commands().iter().flat_map(PathCommand::iter_points) {
        let (low, high) = g.shape_bounds();
        assert!((low.x..=high.x).contains(&corner.x) && (low.y..=high.y).contains(&corner.y));
    }
}

#[test]
fn relink_keeps_frontier_choices_range_and_look() {
    let mut mo = benzene();
    mo.below = 4;
    mo.above = 6;
    mo.linked = false;
    mo.pictures = vec![
        picture("old", 0, Spin::Alpha, 1),
        picture("old", 0, Spin::Alpha, 3),
        picture("old", 0, Spin::Alpha, 5),
    ];
    mo.pictures[0].figure.look.opacity = 70;
    let appearance = mo.pictures[0].figure.look;
    let next = vec![column(
        Spin::Alpha,
        "",
        &[-15., -13., -11., -9., -6., -4.],
        4,
    )];
    mo.relink("new".into(), next.clone());
    assert_eq!(mo.result, "new");
    assert_eq!(mo.columns, next);
    assert_eq!((mo.below, mo.above, mo.linked), (4, 6, false));
    assert_eq!(
        mo.pictures
            .iter()
            .map(|p| p.figure.orbital.index)
            .collect::<Vec<_>>(),
        vec![2, 4]
    );
    assert_eq!(mo.pictures[0].figure.look, appearance);
    assert_eq!(mo.pictures[0].figure.iso, 0.07);
    assert!(
        mo.pictures
            .iter()
            .all(|p| p.figure.snapshot.is_none() && p.figure.orbital.result == "new")
    );
}

#[test]
fn shared_rows_hit_and_relink_by_column() {
    let mut mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-12., -10., -8.], 2),
            column(Spin::Alpha, "β", &[-12., -10., -8.], 1),
        ],
    );
    mo.pictures = vec![
        picture("old", 0, Spin::Alpha, 1),
        picture("old", 1, Spin::Alpha, 1),
    ];
    let g = placed(mo.clone(), &style::DEFAULT);
    let layout = Layout::new(&mo, &style::DEFAULT);
    for c in &layout.columns {
        let group = c.groups.iter().find(|g| g.levels.contains(&1)).unwrap();
        let (index, left, right) = c.bars(group, layout.font.size()).next().unwrap();
        let point = layout.world(&g, Point::new((left + right) / 2., group.bar_y(index)));
        assert_eq!(mo.level_at(&g, point), Some((c.index, 1)));
        let slot = &layout.pictures[usize::from(c.index)];
        assert!(slot.connector.x > c.left && slot.centre.x > slot.connector.x);
        assert_eq!(slot.centre.y, group.bar_y(index));
    }
    assert!(layout.pictures[0].centre.x < layout.columns[1].left);
    mo.relink(
        "new".into(),
        vec![
            column(Spin::Beta, "β", &[-14., -12., -10., -8.], 2),
            column(Spin::Alpha, "α", &[-14., -12., -10., -8.], 2),
        ],
    );
    assert_eq!(mo.pictures[0].column, 1);
    assert_eq!(mo.pictures[0].figure.orbital.index, 1);
    assert_eq!(mo.pictures[1].column, 0);
    assert_eq!(mo.pictures[1].figure.orbital.spin, Spin::Beta);
    assert_eq!(mo.pictures[1].figure.orbital.index, 2);
}

#[test]
fn both_spin_connectors_clear_other_columns_and_shared_row_labels() {
    use crate::atom_labels::segment_hits_rect;

    let energies = [-12., -10., -10., -8., -5., -3.];
    let mut mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &energies, 3),
            column(Spin::Beta, "β", &energies, 2),
        ],
    );
    mo.pictures = [(0, Spin::Alpha), (1, Spin::Beta)]
        .into_iter()
        .flat_map(|(column, spin)| (0..4).map(move |index| picture("old", column, spin, index)))
        .collect();
    let layout = Layout::new(&mo, &style::DEFAULT);
    let em = layout.font.size();
    assert_eq!(layout.pictures.len(), 8);
    assert!(layout.pictures.iter().any(|p| p.centre.y != p.connector.y));
    assert!(layout.columns[1].groups.iter().any(|g| g.labels.len() == 2));
    for transformed in [false, true] {
        let mut g = placed(mo.clone(), &style::DEFAULT);
        if transformed {
            // With this reflected shear, readable text follows axis_y.
            g.axis_x = Point::new(layout.width * -1.2782942, layout.width * 0.0956462);
            g.axis_y = Point::new(layout.height * 0.4707453, layout.height * 0.0289482);
            assert!(g.frame_determinant() < 0.);
        }
        let local = |p| {
            let p = g.world_to_local(p, g.frame_determinant());
            Point::new(p.x * layout.width, p.y * layout.height)
        };
        let (_, annotations) = layout.ink(&g, &mo);
        let annotations: Vec<_> = annotations.into_iter().map(|(_, label)| label).collect();
        let bounds = |a: &Annotation| layout.annotation_x_bounds(&g, a);
        let side = layout.picture_world_side(&g);
        for slot in &layout.pictures {
            let picture = &mo.pictures[slot.index];
            let column = picture.column;
            let own = &layout.columns[usize::from(column)];
            let orbital = (column, picture.figure.orbital.index as usize);
            let row = own
                .groups
                .iter()
                .find(|group| group.levels.contains(&orbital.1))
                .unwrap();
            let lane_left = own.picture_x - layout.picture_side / 2.;
            let lane_right = own.picture_x + layout.picture_side / 2.;
            assert!(layout.labels.iter().zip(&annotations).all(|(label, a)| {
                let belongs = label.orbital.is_some_and(|(c, _)| c == column)
                    || label.text == mo.columns[usize::from(column)].label;
                let (lo, hi) = bounds(a);
                !belongs || (lo >= own.left - 1e-3 && hi < lane_left)
            }));
            if column == 0 {
                assert!(lane_right < layout.columns[1].left);
            }
            let connector = layout
                .picture_connector(&g, slot, &annotations, side)
                .unwrap();
            let points: Vec<_> = connector
                .iter()
                .flat_map(PathCommand::iter_points)
                .collect();
            let (start, end) = (local(points[0]), local(*points.last().unwrap()));
            assert!(start.x > own.left && start.x < lane_left);
            assert!(end.x >= lane_left - 1e-3 && end.x <= own.picture_x);
            assert!((start.y - slot.connector.y).abs() < 1e-3);
            assert!((end.y - slot.centre.y).abs() < 1e-3);
            if let Some((i, label)) = layout
                .labels
                .iter()
                .enumerate()
                .find(|(_, label)| label.orbital == Some(orbital))
            {
                let right = bounds(&annotations[i]).1;
                if let Some((j, _)) =
                    layout
                        .labels
                        .iter()
                        .enumerate()
                        .skip(i + 1)
                        .find(|(_, next)| {
                            next.left.y == label.left.y
                                && next.orbital.is_some_and(|(c, _)| c == column)
                        })
                {
                    assert!(start.x > right && start.x < bounds(&annotations[j]).0);
                    assert!(
                        points.len() > 2,
                        "the connector must go around the next label"
                    );
                } else {
                    assert!((start.x - right - em * 0.63).abs() < 1e-3);
                }
            }
            for segment in points.windows(2) {
                let (from, to) = (segment[0], segment[1]);
                for other in layout.columns.iter().filter(|c| c.index != column) {
                    for group in &other.groups {
                        for (index, left, right) in other.bars(group, em) {
                            let y = group.bar_y(index);
                            assert!(
                                !segment_hits_rect(
                                    local(from),
                                    local(to),
                                    Point::new(left, y),
                                    Point::new(right, y)
                                ),
                                "spin {column} connector crosses spin {} bar with transformed={transformed}",
                                other.index
                            );
                        }
                    }
                }
                for (label, annotation) in
                    layout.labels.iter().zip(&annotations).filter(|(label, _)| {
                        let check_column = |c| c != column || row.labels.len() > 1;
                        label.orbital.is_some_and(|(c, _)| check_column(c))
                            || layout.columns.iter().any(|c| {
                                label.text == mo.columns[usize::from(c.index)].label
                                    && check_column(c.index)
                            })
                    })
                {
                    let centre = annotation.centre();
                    let (w, h) = annotation.size();
                    let a = from.turned(centre, -annotation.angle);
                    let b = to.turned(centre, -annotation.angle);
                    assert!(
                        !segment_hits_rect(
                            a,
                            b,
                            annotation.position,
                            annotation.position.offset(w, h)
                        ),
                        "spin {column} connector crosses {} with transformed={transformed}",
                        label.text
                    );
                }
            }
        }
    }
}

#[test]
fn native_version_and_validation_cover_mo_diagram_data() {
    let g = placed(benzene(), &style::DEFAULT);
    let mut doc = Document {
        graphics: vec![g.clone()],
        ..Document::default()
    };
    assert_eq!(doc.file_version(), MO_LAYOUT_STYLES);
    assert!(doc.validate().is_ok());
    let variants: [fn(&mut MoDiagram); 10] = [
        |mo| mo.columns.clear(),
        |mo| mo.columns[0].energies_ev[0] = f64::INFINITY,
        |mo| mo.columns[0].energies_ev.resize(4097, 0.),
        |mo| mo.columns[0].occupations.push(1.),
        |mo| mo.below = 9,
        |mo| mo.result = "x".repeat(65),
        |mo| mo.pictures = vec![picture("old", 0, Spin::Alpha, 0); 17],
        |mo| mo.pictures = vec![picture("old", 0, Spin::Beta, 2)],
        |mo| mo.pictures = vec![picture("old", 1, Spin::Alpha, 2)],
        |mo| mo.pictures = vec![picture("old", 0, Spin::Alpha, 6)],
    ];
    for perturb in variants {
        let mut invalid = g.clone();
        perturb(invalid.mo.as_deref_mut().unwrap());
        assert!(invalid.validate().is_err());
    }
    doc.graphics[0].mo = None;
    assert!(doc.validate().is_err());
}

#[test]
fn native_read_requires_closed_or_ordered_open_shell_labels() {
    for (labels, valid) in [
        (&[""][..], true),
        (&["α", "β"], true),
        (&["α"], false),
        (&["β"], false),
        (&["restricted"], false),
        (&["β", "α"], false),
        (&["α", "α"], false),
        (&["", "β"], false),
    ] {
        let mut g = placed(benzene(), &style::DEFAULT);
        g.mo.as_mut().unwrap().columns = labels
            .iter()
            .map(|label| column(Spin::Alpha, label, &[-6., -4.], 1))
            .collect();
        assert_eq!(read_native(g).is_ok(), valid, "labels {labels:?}");
    }
}

#[test]
fn a_partial_open_shell_keeps_both_columns_and_relinks_the_available_picture() {
    let alpha = column(Spin::Alpha, "α", &[-7., -5., -3.], 1);
    let beta = column(Spin::Beta, "β", &[-6., -4., -2.], 1);
    let mut mo = MoDiagram::new(1, "old".into(), vec![beta.clone()]);
    assert_eq!(mo.columns[0].label, "α");
    assert!(mo.columns[0].energies_ev.is_empty());
    assert_eq!(mo.columns[1], beta);
    mo.pictures.push(picture("old", 1, Spin::Beta, 0));
    mo.relink("full".into(), vec![alpha.clone(), beta.clone()]);
    assert_eq!(mo.columns[0], alpha);
    mo.relink("partial".into(), vec![beta]);
    assert_eq!(mo.pictures.len(), 1);
    assert_eq!(mo.pictures[0].column, 1);
    assert_eq!(mo.pictures[0].figure.orbital.result, "partial");
    assert!(read_native(placed(mo, &style::DEFAULT)).is_ok());
}

#[test]
fn native_read_preserves_equal_energies_and_rejects_descending_ones() {
    let mut g = placed(benzene(), &style::DEFAULT);
    assert!(read_native(g.clone()).is_ok());
    g.mo.as_mut().unwrap().columns[0].energies_ev = vec![-10., -5., -10.];
    assert_eq!(read_native(g).unwrap_err(), "Invalid MO diagram columns");
}

#[test]
fn native_read_requires_a_finite_nonsingular_frame() {
    let mut g = placed(benzene(), &style::DEFAULT);
    let origin = g.origin;
    g.map_positions(|p| p.turned(origin, 37.));
    assert!(read_native(g.clone()).is_ok());
    g.map_positions(|p| Point::new(-p.x, p.y));
    assert!(g.frame_determinant() < 0.);
    assert!(read_native(g.clone()).is_ok());
    assert!(
        read_native(Graphic {
            axis_x: Point::new(1., 0.),
            axis_y: Point::new(0.8, 0.6),
            ..g.clone()
        })
        .is_ok()
    );

    for (description, origin, axis_x, axis_y) in [
        ("zero axis", origin, Point::default(), Point::new(0., 1.)),
        (
            "tiny axis",
            origin,
            Point::new(1e-4, 0.),
            Point::new(0., 1.),
        ),
        (
            "collinear",
            origin,
            Point::new(2., 2.),
            Point::new(-1., -1.),
        ),
        (
            "nearly parallel",
            origin,
            Point::new(1e4, 0.),
            Point::new(1e4, 1e-3),
        ),
        (
            "overflowing length",
            origin,
            Point::new(1., 0.),
            Point::new(3e38, 3e38),
        ),
        (
            "overflowing determinant",
            origin,
            Point::new(1e20, 0.),
            Point::new(0., 1e20),
        ),
        (
            "overflowing corner",
            Point::new(f32::MAX, 0.),
            Point::new(1e38, 0.),
            Point::new(0., 1.),
        ),
    ] {
        let invalid = Graphic {
            origin,
            axis_x,
            axis_y,
            ..g.clone()
        };
        assert!(
            read_native(invalid)
                .unwrap_err()
                .contains("independent axes"),
            "{description}"
        );
    }
}

#[test]
fn a_finite_wide_frame_keeps_a_finite_picture_scale() {
    let mut g = placed(benzene(), &style::DEFAULT);
    g.axis_x = Point::new(3e38, 0.);
    g.axis_y = Point::new(0., 1.);
    assert!(read_native(g.clone()).is_ok());
    let layout = Layout::new(g.mo.as_deref().unwrap(), &style::DEFAULT);
    let side = layout.picture_world_side(&g);
    assert!(side.is_finite() && side > 0.);
}

#[test]
fn a_group_below_the_homo_is_named_by_its_level_nearest_the_gap() {
    let mo = MoDiagram::new(
        1,
        "old".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-11.47, -11.47, -10.95, -10.95, -6.02, -6.02, -2.45],
            4,
        )],
    );
    let (_, labels) = placed(mo, &style::DEFAULT).mo_parts(&style::DEFAULT);
    let texts: Vec<_> = labels.iter().map(|a| a.text.as_str()).collect();
    assert!(texts.contains(&"HOMO−2  −11.47 · 2-fold"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("HOMO−3")));
}

#[test]
fn shared_open_shell_orbitals_take_the_alpha_gap() {
    // Triplet O2 in GFN2-xTB: both spins share the levels; α fills the π* pair.
    let energies = [-20.1, -17.37, -17.37, -12.05, -12.05, 3.36];
    let mo = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &energies, 5),
            column(Spin::Alpha, "β", &energies, 3),
        ],
    );
    let (_, labels) = placed(mo, &style::DEFAULT).mo_parts(&style::DEFAULT);
    let texts: Vec<_> = labels.iter().map(|a| a.text.as_str()).collect();
    assert!(texts.contains(&"ΔE = 15.41 eV"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("−0.00")));
}

#[test]
fn the_gap_follows_the_summary_rule_for_separate_spins() {
    let gap = |mo: MoDiagram| -> Option<String> {
        let (_, labels) = placed(mo, &style::DEFAULT).mo_parts(&style::DEFAULT);
        labels
            .into_iter()
            .find(|a| a.text.starts_with("ΔE"))
            .map(|a| a.text)
    };
    let ev = [-16.33, -10.88, 5.44];
    let unrestricted = |alpha: usize, beta: Option<usize>| {
        let mut b = column(Spin::Beta, "β", &ev, beta.unwrap_or(0));
        b.occupied = beta;
        MoDiagram::new(
            1,
            "old".into(),
            vec![column(Spin::Alpha, "α", &ev, alpha), b],
        )
    };
    // Equal energies but separate spins: the extremes of both.
    assert_eq!(
        gap(unrestricted(2, Some(1))).as_deref(),
        Some("ΔE = 0.00 eV")
    );
    // xtb68 conventions take the α frontier.
    let mut mo = unrestricted(2, Some(1));
    mo.alpha_gap = true;
    assert_eq!(gap(mo).as_deref(), Some("ΔE = 16.32 eV"));
    // A spin without occupations: no gap, as the Summary omits it.
    assert_eq!(gap(unrestricted(2, None)), None);
    // An H atom: α's only level filled, β's empty; neither spin has a whole frontier.
    let h = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-13.6], 1),
            column(Spin::Beta, "β", &[-10.88], 0),
        ],
    );
    assert_eq!(gap(h), None);
}

#[test]
fn electrons_cross_their_bar_up_left_and_down_right() {
    let mut explicit_occupations = benzene();
    // The occupied-count fallback would fill the first three levels with pairs.
    explicit_occupations.columns[0].occupations = vec![2., 1., 0., 1., 0., 0.];
    let open_shell = MoDiagram::new(
        1,
        "old".into(),
        vec![
            column(Spin::Alpha, "α", &[-12., -10., -8., -3.], 2),
            column(Spin::Beta, "β", &[-13., -9., -4., -2.], 1),
        ],
    );
    for (name, mo, counts) in [
        ("closed shell", benzene(), vec![vec![2, 2, 2, 0, 0, 0]]),
        (
            "explicit occupations",
            explicit_occupations,
            vec![vec![2, 1, 0, 1, 0, 0]],
        ),
        (
            "open shell",
            open_shell,
            vec![vec![1, 1, 0, 0], vec![1, 0, 0, 0]],
        ),
    ] {
        let layout = Layout::new(&mo, &style::DEFAULT);
        for transformed in [false, true] {
            let mut g = placed(mo.clone(), &style::DEFAULT);
            if transformed {
                // Rotate both axes, with different horizontal and vertical scales.
                g.origin = Point::new(-27., 43.);
                g.axis_x = Point::new(layout.width * 1.2, layout.width * 0.9);
                g.axis_y = Point::new(-layout.height * 0.45, layout.height * 0.6);
            }
            let context = format!("{name}, transformed={transformed}");
            let (parts, _) = g.mo_parts(&style::DEFAULT);
            let local = |p| {
                let p = g.world_to_local(p, g.frame_determinant());
                Point::new(p.x * layout.width, p.y * layout.height)
            };
            let same = |a: Point, b: Point| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3;
            let segment = |part: &Part| match part.commands.as_slice() {
                [PathCommand::Move(a), PathCommand::Line(b)] => Some((local(*a), local(*b))),
                _ => None,
            };
            let bars: Vec<_> = parts
                .iter()
                .filter(|p| p.style.flat_caps)
                .filter_map(segment)
                .filter(|(a, b)| (a.y - b.y).abs() < 1e-3)
                .collect();
            let shafts: Vec<_> = parts
                .iter()
                .filter_map(segment)
                .filter(|(a, b)| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() > 1e-3)
                // The energy axis is vertical too; electrons lie within a bar.
                .filter(|(a, _)| bars.iter().any(|(l, r)| a.x > l.x && a.x < r.x))
                .collect();
            let heads: Vec<_> = parts
                .iter()
                .filter_map(|part| match part.commands.as_slice() {
                    [PathCommand::Move(barb), PathCommand::Line(tip)] => {
                        let (barb, tip) = (local(*barb), local(*tip));
                        ((barb.x - tip.x).abs() > 1e-3
                            && (barb.y - tip.y).abs() > 1e-3
                            && bars.iter().any(|(l, r)| tip.x > l.x && tip.x < r.x))
                        .then_some((barb, tip))
                    }
                    _ => None,
                })
                .collect();
            let electrons = counts.iter().flatten().copied().sum::<usize>();
            assert_eq!(
                bars.len(),
                counts.iter().map(Vec::len).sum::<usize>(),
                "{context}"
            );
            assert_eq!(shafts.len(), electrons, "{context}: total shafts");
            assert_eq!(heads.len(), electrons, "{context}: total heads");
            for c in &layout.columns {
                for group in &c.groups {
                    for (index, left, right) in c.bars(group, layout.font.size()) {
                        let context = format!("{context}, column={}, level={index}", c.index);
                        let y = group.bar_y(index);
                        assert_eq!(
                            bars.iter()
                                .filter(|(a, b)| {
                                    same(*a, Point::new(left, y)) && same(*b, Point::new(right, y))
                                })
                                .count(),
                            1,
                            "{context}: level bar"
                        );
                        let mut on: Vec<_> = shafts
                            .iter()
                            .copied()
                            .filter(|(tail, tip)| {
                                tail.x > left
                                    && tail.x < right
                                    && tail.y.min(tip.y) < y
                                    && tail.y.max(tip.y) > y
                            })
                            .collect();
                        let expected = counts[usize::from(c.index)][index];
                        assert_eq!(on.len(), expected, "{context}: shafts on this bar");
                        assert_eq!(
                            heads
                                .iter()
                                .filter(|(_, tip)| on.iter().any(|(_, end)| same(*tip, *end)))
                                .count(),
                            expected,
                            "{context}: heads on this bar"
                        );
                        on.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x));
                        let centre = (left + right) / 2.;
                        for (arrow, (tail, tip)) in on.iter().enumerate() {
                            assert!(
                                ((tail.y + tip.y) / 2. - y).abs() < 1e-3,
                                "{context}: centred on the bar"
                            );
                            let down = if expected == 2 {
                                arrow == 1
                            } else {
                                c.index == 1
                            };
                            // Local screen y grows downward: ↿ has its tip above its tail.
                            assert_eq!(tip.y > tail.y, down, "{context}: arrow direction");
                            if expected == 1 {
                                assert!(
                                    (tail.x - centre).abs() < 1e-3,
                                    "{context}: centred single"
                                );
                            } else {
                                assert_eq!(tail.x > centre, down, "{context}: side of the pair");
                            }
                            let attached: Vec<_> = heads
                                .iter()
                                .filter(|(_, head_tip)| same(*head_tip, *tip))
                                .collect();
                            assert_eq!(attached.len(), 1, "{context}: one barb at each shaft tip");
                            let (barb, _) = attached[0];
                            assert!(
                                left < barb.x && barb.x < right,
                                "{context}: barb stays inside the bar"
                            );
                            // Up-spin harpoon barb points left; down-spin barb points right.
                            assert_eq!(barb.x > tip.x, down, "{context}: outward harpoon barb");
                            assert!(
                                barb.y > tail.y.min(tip.y) && barb.y < tail.y.max(tip.y),
                                "{context}: barb points back along the shaft"
                            );
                        }
                        if let [(up_tail, _), (down_tail, _)] = on.as_slice() {
                            assert!(
                                ((centre - up_tail.x) - (down_tail.x - centre)).abs() < 1e-3,
                                "{context}: symmetric pair"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn new_diagrams_align_crowded_levels_and_use_a_tighter_axis() {
    // Teaching-site 1-ethylcyclopentene, matching the seven displayed levels
    // in the version-50 fixture.
    let mut mo = MoDiagram::new(
        1,
        "ethylcyclopentene".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-10.8992, -10.7039, -10.353, -8.9093, 1.6281, 7.3399, 7.7837],
            4,
        )],
    );
    mo.below = 3;
    let style = &style::DEFAULT;
    let layout = Layout::new(&mo, style);
    let column = &layout.columns[0];
    let bars: Vec<_> = column
        .groups
        .iter()
        .flat_map(|g| column.bars(g, layout.font.size()))
        .collect();
    assert_eq!(bars.len(), 7);
    assert!(
        bars.iter()
            .all(|&(_, left, right)| (left, right) == (bars[0].1, bars[0].2)),
        "nearby distinct energies share the same bar column"
    );
    assert!(
        layout
            .labels
            .iter()
            .any(|label| label.text == "Energy (eV)")
    );
    assert!(
        layout.labels.iter().any(|label| label.text == "−12")
            && layout.labels.iter().any(|label| label.text == "8")
            && !layout.labels.iter().any(|label| label.text == "−20")
    );
    assert!(
        layout
            .labels
            .iter()
            .filter(|label| label.orbital.is_some())
            .all(|label| !label.text.contains("eV"))
    );
    let graphic = placed(mo.clone(), style);
    for group in &column.groups {
        for (index, left, right) in column.bars(group, layout.font.size()) {
            let point = layout.world(
                &graphic,
                Point::new((left + right) / 2., group.bar_y(index)),
            );
            assert_eq!(
                mo.level_at_with_style(&graphic, point, style),
                Some((0, index))
            );
        }
    }
}

#[test]
fn grouping_nearby_levels_preserves_their_energies_and_frontier_bars() {
    let mut mo = MoDiagram::new(
        1,
        "ethylcyclopentene".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-10.8992, -10.7039, -10.353, -8.9093, 1.6281, 7.3399, 7.7837],
            4,
        )],
    );
    mo.below = 3;
    let style = &style::DEFAULT;
    let aligned = Layout::new(&mo, style);
    mo.layout = MoLayout::Grouped;
    let grouped = Layout::new(&mo, style);
    for (old, new) in aligned.columns[0]
        .groups
        .iter()
        .zip(&grouped.columns[0].groups)
    {
        assert_eq!(
            new.bar_ys, old.bar_ys,
            "grouping preserves the plotted energy"
        );
    }
    let column = &grouped.columns[0];
    for (members, orbitals) in [
        (&column.groups[..2], &[6, 5][..]),
        (&column.groups[4..], &[2, 1, 0][..]),
    ] {
        let y = members[0].cluster_label_y.unwrap();
        for (slot, (group, &index)) in members.iter().zip(orbitals).enumerate() {
            assert_eq!(group.levels, index..=index);
            assert_eq!(group.first_slot, slot);
            assert_eq!(group.cluster_label_y, Some(y));
        }
    }
    assert!(
        column.groups[2..=3]
            .iter()
            .all(|g| g.cluster_label_y.is_none())
    );
    for group in &column.groups[2..=3] {
        assert_eq!(group.label_y, group.bar_y(*group.levels.start()));
    }
    assert_eq!(mo.file_version(), MO_GROUPED_LAYOUT);
    assert!(
        grouped
            .labels
            .iter()
            .any(|label| label.text == "HOMO−2\n−10.70")
    );
}

#[test]
fn grouped_frontier_labels_clear_bars_and_keep_their_hit_target() {
    let mut mo = MoDiagram::new(
        1,
        "crowded frontier".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-20., -10.70, -10.40, -10.25, 1., 1.2, 1.4, 9.],
            4,
        )],
    );
    mo.layout = MoLayout::Grouped;
    mo.below = 3;
    mo.above = 3;
    let style = &style::DEFAULT;
    let graphic = placed(mo.clone(), style);
    let layout = Layout::new(&mo, style);
    let em = layout.font.size();
    let column = &layout.columns[0];
    for index in [3, 4] {
        let label = layout
            .labels
            .iter()
            .find(|label| label.orbital == Some((0, index)))
            .unwrap();
        let point = layout.world(&graphic, label.left.offset(em * 0.35, 0.));
        assert_eq!(
            mo.level_at_with_style(&graphic, point, style),
            Some((0, index))
        );
        let neighbours: Vec<_> = column
            .groups
            .iter()
            .filter(|group| {
                group.cluster_label_y.is_some()
                    && (group.bar_y(*group.levels.start()) - label.left.y).abs() < em * 0.6
            })
            .collect();
        assert_eq!(neighbours.len(), 2, "keep the close neighbours grouped");
        assert!(
            neighbours
                .iter()
                .all(|g| column.bar_span(g, 0, em).1 < label.left.x)
        );
    }
}

#[test]
fn grouped_level_hit_boxes_have_disjoint_interiors_and_pick_bar_edges() {
    for (energies, occupied) in [
        (&[-20., -10.70, -10.40, -10.25, 1., 1.2, 1.4, 9.][..], 4),
        (&[-16., -10.4, -10.4, -10.2, -10., 8., 8.2, 8.4, 20.][..], 5),
        (
            &[-18., -10.55, -10.3, -10.15, -10., 4., 4.15, 4.35, 4.5, 16.][..],
            5,
        ),
    ] {
        let mut mo = MoDiagram::new(
            1,
            "close levels".into(),
            vec![column(Spin::Alpha, "", energies, occupied)],
        );
        mo.layout = MoLayout::Grouped;
        mo.below = 8;
        mo.above = 8;
        let style = &style::DEFAULT;
        let graphic = placed(mo.clone(), style);
        let layout = Layout::new(&mo, style);
        let em = layout.font.size();
        let column = &layout.columns[0];
        assert!(
            column
                .groups
                .iter()
                .any(|group| group.cluster_label_y.is_some()),
            "{energies:?}: keep at least one cluster in the hit-box fixture",
        );
        let mut boxes = vec![];
        for group in &column.groups {
            for index in group.levels.clone() {
                let (left, right, top, bottom) = layout.level_box(column, group, index);
                for &(other, l, r, t, b) in &boxes {
                    assert!(
                        right.min(r) - left.max(l) <= em * 1e-5
                            || bottom.min(b) - top.max(t) <= em * 1e-5,
                        "{energies:?}: levels {index} and {other} have overlapping hit boxes"
                    );
                }
                boxes.push((index, left, right, top, bottom));
                for x in [left + em * 0.05, right - em * 0.05] {
                    for y in [top + (bottom - top) * 0.08, bottom - (bottom - top) * 0.08] {
                        let p = layout.world(&graphic, Point::new(x, y));
                        assert_eq!(mo.level_at_with_style(&graphic, p, style), Some((0, index)));
                    }
                }
            }
        }
        for label in layout
            .labels
            .iter()
            .filter(|label| label.orbital.is_some() && !label.text.contains('\n'))
        {
            let bounds = layout.annotation(&graphic, label).bounds();
            for &(index, left, right, top, bottom) in &boxes {
                let hit_box = (
                    layout.world(&graphic, Point::new(left, top)),
                    layout.world(&graphic, Point::new(right, bottom)),
                );
                assert!(
                    !boxes_overlap(bounds, hit_box),
                    "{energies:?}: {:?} overlaps bar {index}",
                    label.text,
                );
            }
        }
    }
}

fn boxes_overlap((lo, hi): (Point, Point), (other_lo, other_hi): (Point, Point)) -> bool {
    hi.x.min(other_hi.x) - lo.x.max(other_lo.x) > 1e-4
        && hi.y.min(other_hi.y) - lo.y.max(other_lo.y) > 1e-4
}

#[test]
fn grouped_labels_clear_side_labels_and_level_hit_boxes() {
    for outer in [7., 9.] {
        let energies = [-20., -10.70, -10.40, -10.25, 1., 1.2, 1.4, outer];
        let mirrored = energies
            .map(|energy| -energy)
            .into_iter()
            .rev()
            .collect::<Vec<_>>();
        for energies in [energies.as_slice(), mirrored.as_slice()] {
            let mut mo = MoDiagram::new(
                1,
                "cluster label clearance".into(),
                vec![column(Spin::Alpha, "", energies, 4)],
            );
            mo.layout = MoLayout::Grouped;
            mo.below = 3;
            mo.above = 3;
            let style = &style::DEFAULT;
            let graphic = placed(mo.clone(), style);
            let layout = Layout::new(&mo, style);
            let c = &layout.columns[0];
            let labels: Vec<_> = layout
                .labels
                .iter()
                .filter(|label| label.orbital.is_some())
                .map(|label| (label, layout.annotation(&graphic, label).bounds()))
                .collect();
            let (clustered, side): (Vec<_>, Vec<_>) = labels
                .into_iter()
                .partition(|(label, _)| label.text.contains('\n'));
            assert!(!clustered.is_empty());
            for &(label, bounds) in &clustered {
                for &(other, other_bounds) in &side {
                    assert!(
                        !boxes_overlap(bounds, other_bounds),
                        "{energies:?}: {:?} overlaps {:?}",
                        label.text,
                        other.text,
                    );
                }
            }
            for (label, bounds) in clustered {
                for group in &c.groups {
                    for index in group.levels.clone() {
                        let (left, right, top, bottom) = layout.level_box(c, group, index);
                        let hit_box = (
                            layout.world(&graphic, Point::new(left, top)),
                            layout.world(&graphic, Point::new(right, bottom)),
                        );
                        assert!(
                            !boxes_overlap(bounds, hit_box),
                            "{energies:?}: {:?} overlaps hit box {index}",
                            label.text,
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn grouped_rows_limit_the_span_and_number_of_levels() {
    for (middle, expected) in [
        (&[-10.8, -10.4, -10.0][..], 2),
        (&[-10.5, -10.35, -10.2, -10.05][..], 3),
    ] {
        let mut energies = vec![-22.];
        energies.extend_from_slice(middle);
        energies.extend([-6., 2.]);
        let mut mo = MoDiagram::new(
            1,
            "cluster limit".into(),
            vec![column(Spin::Alpha, "", &energies, energies.len() - 1)],
        );
        mo.layout = MoLayout::Grouped;
        mo.below = 8;
        let layout = Layout::new(&mo, &style::DEFAULT);
        let max_slot = layout.columns[0]
            .groups
            .iter()
            .filter(|g| g.cluster_label_y.is_some())
            .map(|g| g.first_slot)
            .max();
        assert_eq!(max_slot.map(|slot| slot + 1), Some(expected), "{middle:?}");
    }
}

#[test]
fn frontier_labels_keep_each_level_selectable_and_named() {
    let mut doc = Document::from_json(include_bytes!(
        "../../../../../tests/fixtures/mo-layout/ethylcyclopentene-v50.rsk"
    ))
    .unwrap();
    let style = &doc.drawing_style;
    let graphic = &mut doc.graphics[0];
    let mo = graphic.mo.as_deref_mut().unwrap();
    mo.layout = MoLayout::Aligned;
    let aligned = Layout::new(mo, style);
    mo.layout = MoLayout::Frontier;
    let layout = Layout::new(mo, style);
    let column = &layout.columns[0];
    let em = layout.font.size();
    for (group, aligned_group) in column.groups.iter().zip(&aligned.columns[0].groups) {
        assert!(group.cluster_label_y.is_none());
        assert_eq!(group.bar_ys, aligned_group.bar_ys);
        assert_eq!(group.first_slot, aligned_group.first_slot);
        for (_, left, right) in column.bars(group, em) {
            assert_eq!(left, column.left);
            assert!((right - left - 4.25 * em).abs() < 1e-4);
        }
    }
    let displayed: Vec<_> = mo.visible_levels().collect();
    assert_eq!(
        displayed,
        (16..=22).rev().map(|index| (0, index)).collect::<Vec<_>>()
    );
    assert_eq!(
        mo.level_description(0, 17).as_deref(),
        Some("HOMO−2, −10.70 eV")
    );
    assert!(mo.level_description(0, 15).is_none());
    assert_eq!(
        layout
            .labels
            .iter()
            .filter_map(|label| label.orbital)
            .collect::<Vec<_>>(),
        vec![(0, 20), (0, 19)]
    );
    let (parts, _) = graphic.mo_parts(style);
    assert_eq!(
        parts.iter().filter(|part| part.style.flat_caps).count(),
        displayed.len()
    );
    let mo = graphic.mo.as_deref().unwrap();
    for column in &layout.columns {
        for group in &column.groups {
            for index in group.levels.clone() {
                let (left, right, top, bottom) = layout.level_box(column, group, index);
                for x in [left + em * 0.05, right - em * 0.05] {
                    for y in [top + (bottom - top) * 0.08, bottom - (bottom - top) * 0.08] {
                        let point = layout.world(graphic, Point::new(x, y));
                        assert_eq!(
                            mo.level_at_with_style(graphic, point, style),
                            Some((column.index, index))
                        );
                    }
                }
            }
        }
    }
    assert_eq!(doc.file_version(), MO_FRONTIER_LABELS);
}

#[test]
fn changing_the_saved_style_rebuilds_the_cached_plot() {
    let doc = Document::default();
    let mut mo = diels_alder();
    mo.layout = MoLayout::Legacy;
    let graphic = placed(mo.clone(), &doc.drawing_style);
    let mut entries = Default::default();
    let (_, labels, _) = CachedLayout::draw(&mut entries, &mo, &graphic, &doc.drawing_style, &doc);
    assert_eq!(labels[0].text, "eV");
    mo.layout = MoLayout::Aligned;
    let (_, labels, _) = CachedLayout::draw(&mut entries, &mo, &graphic, &doc.drawing_style, &doc);
    assert_eq!(labels[0].text, "Energy (eV)");
}

/// The text of a level's label runs, joined.
fn texts(ink: &[Primitive]) -> String {
    ink.iter()
        .map(|p| match p {
            Primitive::Text { text, .. } => text.clone(),
            Primitive::Rotated { primitives, .. } => texts(primitives),
            _ => String::new(),
        })
        .collect()
}

#[test]
fn each_level_draws_in_its_own_group_with_its_bar_label_and_leader() {
    for mo in [benzene(), diels_alder()] {
        let g = placed(mo.clone(), &style::DEFAULT);
        let doc = Document {
            graphics: vec![g.clone()],
            ..Document::default()
        };
        let layout = Layout::new(&mo, &style::DEFAULT);
        let em = layout.font.size();
        let (shared, labels, drawn) = mo.draw(&g, &style::DEFAULT, &doc);
        let levels: Vec<_> = drawn
            .iter()
            .filter_map(|p| match p {
                Primitive::MoLevel { level, primitives } => Some((level, primitives)),
                _ => None,
            })
            .collect();
        // Every shown bar, once, in bar order, named and placed as drawn.
        let c = &layout.columns[0];
        let bars: Vec<_> = (c.groups.iter())
            .flat_map(|group| c.bars(group, em).map(move |bar| (group, bar)))
            .collect();
        assert_eq!(levels.len(), bars.len());
        for ((level, ink), (group, (index, left, right))) in levels.iter().zip(&bars) {
            assert_eq!((level.column, level.index, level.spin), (0, *index, None));
            assert_eq!(level.label, mo.columns[0].name(*index));
            assert_eq!(level.energy_ev, mo.columns[0].energies_ev[*index]);
            let y = group.bar_y(*index);
            let bar = [
                PathCommand::Move(layout.world(&g, Point::new(*left, y))),
                PathCommand::Line(layout.world(&g, Point::new(*right, y))),
            ];
            assert!(ink.iter().any(
                |p| matches!(p, Primitive::Path { commands, .. } if commands.as_slice() == bar)
            ));
            // The hit box spans the bar: its ends lie on the box's sides.
            let [a, b, c, d] = level.hit;
            let on = |p: Point, q: Point, end: Point| {
                (p.distance(end) + end.distance(q) - p.distance(q)).abs() < 1e-3
            };
            assert!(on(a, d, bar_end(&bar, 0)));
            assert!(on(b, c, bar_end(&bar, 1)));
        }
        assert_no_overlapping_hit_boxes(levels.iter().map(|(level, _)| level.hit));
        // A level's label goes with it; the axis, gap and headers stay out.
        let unowned: Vec<_> = (layout.labels.iter())
            .filter(|l| l.orbital.is_none())
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(
            labels.iter().map(|a| a.text.as_str()).collect::<Vec<_>>(),
            unowned
        );
        for label in layout.labels.iter().filter(|l| l.orbital.is_some()) {
            let (_, ink) = (levels.iter())
                .find(|(l, _)| Some((l.column, l.index)) == label.orbital)
                .unwrap();
            let start: String = label.text.chars().take(4).collect();
            assert!(
                texts(ink).contains(&start),
                "{} in {}",
                label.text,
                texts(ink)
            );
        }
        // So does the leader from a bar to its label.
        assert_eq!(layout.leader_levels.len(), layout.label_leaders.len());
        for (leader, &(column, index)) in layout.label_leaders.iter().zip(&layout.leader_levels) {
            let (_, ink) = (levels.iter())
                .find(|(l, _)| (l.column, l.index) == (column, index))
                .unwrap();
            let start = PathCommand::Move(layout.world(&g, leader[0]));
            assert!(ink.iter().any(
                |p| matches!(p, Primitive::Path { commands, .. } if commands.first() == Some(&start))
            ));
            assert!(!shared.iter().any(|p| p.commands.first() == Some(&start)));
        }
        // Editable exports still take every stroke and label, ungrouped.
        let (parts, all_labels) = g.mo_parts(&style::DEFAULT);
        let grouped: usize = levels
            .iter()
            .flat_map(|(_, ink)| ink.iter())
            .filter(|p| matches!(p, Primitive::Path { .. }))
            .count();
        assert_eq!(parts.len(), shared.len() + grouped);
        assert_eq!(all_labels.len(), layout.labels.len());
    }
}

/// No point lies inside two boxes: two boxes that share x share no y.
fn assert_no_overlapping_hit_boxes(boxes: impl Iterator<Item = [Point; 4]>) {
    let spans: Vec<_> = boxes
        .map(|corners| {
            let span = |f: fn(&Point) -> f32| {
                let v = corners.iter().map(f);
                (
                    v.clone().fold(f32::MAX, f32::min),
                    v.fold(f32::MIN, f32::max),
                )
            };
            (span(|p| p.x), span(|p| p.y))
        })
        .collect();
    for (i, (x, y)) in spans.iter().enumerate() {
        for (u, v) in &spans[i + 1..] {
            let apart = |a: &(f32, f32), b: &(f32, f32)| a.1 <= b.0 + 1e-3 || b.1 <= a.0 + 1e-3;
            assert!(
                apart(x, u) || apart(y, v),
                "{x:?} {y:?} overlaps {u:?} {v:?}"
            );
        }
    }
}

#[test]
fn level_labels_keep_their_ink_boxes_for_canvas_overlays() {
    // Rotation readouts and result badges keep off every label's ink, as
    // they did when the labels were drawn ungrouped.
    fn flat(primitives: &[Primitive]) -> Vec<Primitive> {
        primitives
            .iter()
            .flat_map(|p| match p {
                Primitive::MoLevel { primitives, .. } => flat(primitives),
                p => vec![p.clone()],
            })
            .collect()
    }
    let doc = Document {
        graphics: vec![placed(benzene(), &style::DEFAULT)],
        ..Document::default()
    };
    let scene = crate::scene::primitives(&doc);
    assert!(scene.iter().any(|p| matches!(p, Primitive::MoLevel { .. })));
    let sorted = |mut boxes: Vec<(Point, Point)>| {
        boxes.sort_by(|a, b| {
            (a.0.x, a.0.y, a.1.x, a.1.y)
                .partial_cmp(&(b.0.x, b.0.y, b.1.x, b.1.y))
                .unwrap()
        });
        boxes
    };
    let grouped = sorted(crate::scene::label_ink_boxes(&scene));
    let ungrouped = sorted(crate::scene::label_ink_boxes(&flat(&scene)));
    assert!(!grouped.is_empty());
    assert_eq!(grouped, ungrouped);
    // The levels' own labels are among them.
    assert!(
        scene
            .iter()
            .any(|p| matches!(p, Primitive::MoLevel { primitives, .. }
        if !crate::scene::label_ink_boxes(primitives).is_empty()))
    );
}

#[test]
fn close_levels_split_the_gap_between_their_hit_boxes() {
    // The two lowest aligned bars sit less than 1.1 em apart, closer than two ±0.55 em
    // boxes; each box ends halfway, so a click picks the nearer bar.
    let mo = MoDiagram::new(
        1,
        "close".into(),
        vec![column(Spin::Alpha, "", &[0., 0.5, 4., 6., 8.], 2)],
    );
    let g = placed(mo.clone(), &style::DEFAULT);
    let doc = Document {
        graphics: vec![g.clone()],
        ..Document::default()
    };
    let (_, _, drawn) = mo.draw(&g, &style::DEFAULT, &doc);
    let boxes: Vec<_> = (drawn.iter())
        .filter_map(|p| match p {
            Primitive::MoLevel { level, .. } => Some((level.index, level.hit)),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 5);
    assert_no_overlapping_hit_boxes(boxes.iter().map(|(_, hit)| *hit));
    let height = |index: usize| {
        let [a, _, _, d] = boxes.iter().find(|(i, _)| *i == index).unwrap().1;
        a.distance(d)
    };
    let em = Layout::new(&mo, &style::DEFAULT).font.size();
    // The lowest pair is split; a lone level keeps the full band.
    assert!(height(0) < em * 1.1 - 1e-3, "{}", height(0));
    assert!(height(1) < em * 1.1 - 1e-3, "{}", height(1));
    assert!((height(3) - em * 1.1).abs() < 1e-3, "{}", height(3));
}

fn bar_end(bar: &[PathCommand; 2], end: usize) -> Point {
    match bar[end] {
        PathCommand::Move(p) | PathCommand::Line(p) => p,
        _ => unreachable!(),
    }
}

#[test]
fn svg_click_boxes_match_the_canvas_level_boxes() {
    for mode in [
        MoLayout::Legacy,
        MoLayout::Aligned,
        MoLayout::Grouped,
        MoLayout::Frontier,
    ] {
        let mut mo = MoDiagram::new(
            1,
            "crowded levels".into(),
            vec![column(
                Spin::Alpha,
                "",
                &[-20., -10.70, -10.40, -10.25, 1., 1.2, 1.4, 9.],
                4,
            )],
        );
        mo.layout = mode;
        mo.below = 3;
        mo.above = 3;
        let mut doc = Document::default();
        let layout = Layout::new(&mo, &doc.drawing_style);
        let graphic = placed(mo, &doc.drawing_style);
        let mut expected = std::collections::HashMap::new();
        for c in &layout.columns {
            for group in &c.groups {
                for index in group.levels.clone() {
                    let (left, right, top, bottom) = layout.level_box(c, group, index);
                    let corners = [(left, top), (right, top), (right, bottom), (left, bottom)]
                        .map(|(x, y)| layout.world(&graphic, Point::new(x, y)));
                    expected.insert((c.index, index), corners);
                }
            }
        }
        assert_no_overlapping_hit_boxes(expected.values().copied());
        doc.graphics.push(graphic);
        let svg = crate::scene::svg(&doc);
        let tree = roxmltree::Document::parse(&svg).unwrap();
        for group in tree
            .descendants()
            .filter(|node| node.has_tag_name("g") && node.attribute("class") == Some("mo-level"))
        {
            let column = group.attribute("data-column").unwrap().parse().unwrap();
            let index = group.attribute("data-index").unwrap().parse().unwrap();
            let hit = group.first_element_child().unwrap();
            assert_eq!(hit.attribute("pointer-events"), Some("all"));
            let corners: Vec<_> = hit
                .attribute("d")
                .unwrap()
                .split(['M', 'L', 'Z'])
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let (x, y) = part.split_once(' ').unwrap();
                    Point::new(x.parse().unwrap(), y.parse().unwrap())
                })
                .collect();
            assert_eq!(corners.len(), 4);
            let bounds = expected.remove(&(column, index)).unwrap();
            for (point, expected) in corners.iter().zip(bounds) {
                // The SVG path coordinates are rounded to hundredths.
                assert!(
                    (point.x - expected.x).abs() <= 0.0051
                        && (point.y - expected.y).abs() <= 0.0051,
                    "{mode:?}, level {column}:{index}: {point:?} differs from {expected:?}",
                );
            }
        }
        assert!(expected.is_empty(), "{mode:?}: missing SVG level boxes");
    }
}

#[test]
fn svg_marks_each_level_with_the_orbital_a_viewer_shows() {
    let attr = |tag: &str, name: &str| {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_owned())
    };
    let svg_of = |mo: MoDiagram| {
        let doc = Document {
            graphics: vec![placed(mo, &style::DEFAULT)],
            ..Document::default()
        };
        crate::scene::svg(&doc)
    };
    // A faded diagram fades each stroke, not the level as one layer.
    let mut faded = placed(benzene(), &style::DEFAULT);
    faded.style.effects.opacity = Some(0.5);
    let faded = crate::scene::svg(&Document {
        graphics: vec![faded],
        ..Document::default()
    });
    assert_eq!(faded.matches("<g class=\"mo-level\"").count(), 6);
    assert!(!faded.contains("<g opacity=\"0.5\"><g class=\"mo-level\""));
    assert!(faded.contains("<g class=\"mo-level\"") && faded.contains("<g opacity=\"0.5\">"));
    let svg = svg_of(benzene());
    let tags: Vec<_> = svg
        .split("<g class=\"mo-level\"")
        .skip(1)
        .map(|rest| rest.split('>').next().unwrap().to_owned())
        .collect();
    let mut indices: Vec<_> = tags
        .iter()
        .map(|tag| attr(tag, "data-index").unwrap())
        .collect();
    indices.sort();
    assert_eq!(indices, ["0", "1", "2", "3", "4", "5"]);
    assert!(svg.contains(
        "<g class=\"mo-level\" tabindex=\"0\" role=\"button\" aria-label=\"HOMO, \u{2212}10.95 eV\" data-column=\"0\" data-index=\"2\" data-label=\"HOMO\" data-energy-ev=\"-10.95\" data-occupation=\"2\" data-degenerate=\"1 2\"><path d=\"M"
    ));
    assert!(svg.contains(
        "data-index=\"3\" data-label=\"LUMO\" data-energy-ev=\"-6.02\" data-occupation=\"0\""
    ));
    // The hit box comes first, under the ink, and paints nothing.
    for group in svg.split("<g class=\"mo-level\"").skip(1) {
        let hit = group.split("/>").next().unwrap();
        assert!(
            hit.ends_with("Z\" fill=\"none\" pointer-events=\"all\""),
            "{hit}"
        );
    }
    assert!(!tags.iter().any(|tag| tag.contains("data-spin")));
    // Each member of a degenerate pair names the pair; a lone level doesn't.
    for tag in &tags {
        let set = match attr(tag, "data-index").unwrap().as_str() {
            "1" | "2" => Some("1 2"),
            "3" | "4" => Some("3 4"),
            _ => None,
        };
        assert_eq!(attr(tag, "data-degenerate").as_deref(), set, "{tag}");
    }
    // An open shell's levels name their spin, as the viewer's `beta:` prefix does.
    let svg = svg_of(MoDiagram::new(
        1,
        "open-shell".into(),
        vec![
            column(Spin::Alpha, "α", &[-12., -9.07, -9.01, 0.53, 1.22, 4.54], 3),
            column(Spin::Beta, "β", &[-12.03, -9.065, -9., 0.79, 1.23, 4.58], 2),
        ],
    ));
    assert!(
        svg.contains(
            "data-column=\"0\" data-index=\"2\" data-spin=\"alpha\" data-label=\"α HOMO\""
        )
    );
    assert!(
        svg.contains("data-column=\"1\" data-index=\"2\" data-spin=\"beta\" data-label=\"β LUMO\"")
    );
    assert!(svg.contains("aria-label=\"α HOMO, \u{2212}9.01 eV\""));
    assert!(svg.contains("data-label=\"α HOMO\" data-energy-ev=\"-9.01\" data-occupation=\"1\""));
}

#[test]
fn mo_diagram_rotation_overrides_model_rotation_and_hits_pictures() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(30., 0.));
    doc.add_bond(a, b, 1, "plain");
    let model = models3d::Model3d::new(
        &doc,
        vec![
            models3d::Placed {
                id: a,
                xyz: [-0.7, 0., 0.],
            },
            models3d::Placed {
                id: b,
                xyz: [0.7, 0., 0.],
            },
        ],
        vec![],
        models3d::ForceField::Mmff94s,
    );
    doc.models.push(model);
    let mut mo = benzene();
    mo.molecule = Some(a);
    mo.pictures.push(MoPicture {
        column: 0,
        figure: Figure {
            orbital: crate::models3d::surface::OrbitalRef {
                result: "old".into(),
                spin: Spin::Alpha,
                index: 2,
                localized: false,
            },
            iso: 0.04,
            look: Default::default(),
            snapshot: None,
        },
    });
    let g = placed(mo.clone(), &style::DEFAULT);
    assert!(mo.validate(&g).is_ok());
    assert_eq!(mo.effective_rotation(&doc), Some(doc.models[0].rotation));
    let turned = [0.70710677, 0.70710677, 0., 0.];
    mo.rotation = Some(turned);
    assert!(mo.validate(&g).is_ok());
    assert_eq!(mo.effective_rotation(&doc), Some(turned));
    let pic_model = mo.picture_model(&doc, 0).unwrap();
    assert_eq!(pic_model.rotation, turned);
    let layout = Layout::new(&mo, &style::DEFAULT);
    let centre = layout.world(&g, layout.pictures[0].centre);
    assert_eq!(mo.picture_hit(&g, &style::DEFAULT, centre), Some(0));
    assert_eq!(
        mo.picture_hit(&g, &style::DEFAULT, Point::new(-500., -500.)),
        None
    );
    // Reject non-unit quaternion.
    mo.rotation = Some([2., 0., 0., 0.]);
    assert!(mo.validate(&g).is_err());
}

#[test]
fn crowded_aligned_electron_arrows_never_overlap_each_other() {
    let mut mo = MoDiagram::new(
        1,
        "crowded-aligned".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-10.90, -10.70, -10.35, -8.91, 1.63, 7.34, 7.78],
            4,
        )],
    );
    mo.below = 3;
    let graphic = placed(mo.clone(), &style::DEFAULT);
    let layout = Layout::new(&mo, &style::DEFAULT);
    let em = layout.font.size();
    let (parts, _) = layout.ink(&graphic, &mo);
    let shafts: Vec<_> = parts
        .iter()
        .filter(|(_, p)| p.style.width_pt == graphic.style.width_pt * 0.78)
        .filter_map(|(level, p)| match p.commands.as_slice() {
            [PathCommand::Move(a), PathCommand::Line(b)] if (a.x - b.x).abs() < 1e-3 => {
                Some((level.unwrap(), a.x, a.y.min(b.y), a.y.max(b.y)))
            }
            _ => None,
        })
        .collect();
    // 4 occupied levels × 2 electrons = 8 arrows.
    assert_eq!(shafts.len(), 8);
    // No two shafts from different levels overlap in both x and y.
    for (i, &(lvl_a, xa, ya0, ya1)) in shafts.iter().enumerate() {
        for &(lvl_b, xb, yb0, yb1) in &shafts[i + 1..] {
            if lvl_a == lvl_b {
                continue;
            }
            let y_overlap = ya0 < yb1 && yb0 < ya1;
            if y_overlap {
                assert!(
                    (xa - xb).abs() > em * 0.25,
                    "arrows from {lvl_a:?} and {lvl_b:?} overlap: xa={xa}, xb={xb}"
                );
            }
        }
    }
}

#[test]
fn centered_degenerate_bars_and_dotted_bridges_keep_harpoons_clear() {
    // Scenario 1: 2-fold HOMO & LUMO+1 with close 1-fold HOMO-2 & LUMO.
    let two_fold = MoDiagram::new(
        1,
        "two-fold".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-11.34, -11.13, -11.13, 2.53, 2.78, 2.78],
            3,
        )],
    );
    let layout = Layout::new(&two_fold, &style::DEFAULT);
    let em = layout.font.size();
    let c = &layout.columns[0];
    let homo_group = c.groups.iter().find(|g| g.levels == (1..=2)).unwrap();
    let homo2_group = c.groups.iter().find(|g| g.levels == (0..=0)).unwrap();
    let (_, h_left0, h_right0) = c.bars(homo_group, em).next().unwrap();
    let (_, h_left1, h_right1) = c.bars(homo_group, em).nth(1).unwrap();
    let (_, s_left, s_right) = c.bars(homo2_group, em).next().unwrap();
    // Generous 1.00 em degenerate gap and centered 1-fold bar.
    assert!(((h_left1 - h_right0) - em * 1.00).abs() < 1e-3);
    let pair_mid = (h_left0 + h_right1) / 2.;
    let single_mid = (s_left + s_right) / 2.;
    assert!((pair_mid - single_mid).abs() < 1e-3);
    // All three occupied bars stay centred at 50% (no collision inside the 1.0 em gap).
    assert_eq!(homo_group.arrow_x_frac(1), 0.5);
    assert_eq!(homo_group.arrow_x_frac(2), 0.5);
    assert_eq!(homo2_group.arrow_x_frac(0), 0.5);

    // Scenario 3: 3-fold HOMO + close 1-fold HOMO-3 + 2-fold LUMO + 1-fold LUMO+2.
    let mut three_fold = MoDiagram::new(
        1,
        "three-fold".into(),
        vec![column(
            Spin::Alpha,
            "",
            &[-12.25, -11.95, -11.95, -11.95, -7.10, -7.10, -4.60],
            4,
        )],
    );
    three_fold.below = 3;
    let g3 = placed(three_fold.clone(), &style::DEFAULT);
    let layout3 = Layout::new(&three_fold, &style::DEFAULT);
    let c3 = &layout3.columns[0];
    // Centered same-y indented bars (LUMO+2, LUMO) use dotted bridges instead of solid lines.
    assert!(
        layout3.leader_dotted.iter().any(|&d| d),
        "indented same-y levels should use dotted bridge hairlines"
    );
    let (parts3, _) = layout3.ink(&g3, &three_fold);
    assert!(
        parts3
            .iter()
            .any(|(_, p)| p.style.pattern == LinePattern::Dotted),
        "expected dotted bridge part in ink output"
    );
    // Middle 3-fold HOMO bar (index 2) and centered HOMO-3 (index 0) stagger horizontally.
    let t2g = c3.groups.iter().find(|g| g.levels == (1..=3)).unwrap();
    let a1g = c3.groups.iter().find(|g| g.levels == (0..=0)).unwrap();
    assert!((t2g.arrow_x_frac(2) - a1g.arrow_x_frac(0)).abs() > 0.4);
}
