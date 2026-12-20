//! Editable isotope results. Each insertion is one ordinary drawing group.
use super::{InsertKind, Ion, PEAK_REFERENCE, Signal};
use reshiki::{
    document::{Document, Point},
    graphics::{
        Graphic, GraphicKind, GraphicStyle, Journal,
        table::{self, Side},
    },
    palette::{Color, Hue, Row},
    path_orbitals::figure::annotation,
    typography::{TextAlign, TextFormat, TextStyle, layout},
};

const HEADER_PT: f32 = 27.;
const PLOT_PT: f32 = 94.;
const ROW_PT: f32 = 12.;
const PAD_PT: f32 = 2.;

fn font(doc: &Document, size_pt: f32, bold: bool) -> TextFormat {
    let (family, ..) = Journal::for_style(&doc.drawing_style).metrics();
    TextFormat {
        style: TextStyle {
            family: family.into(),
            size_pt,
            bold,
            ..Default::default()
        },
        ..Default::default()
    }
}

pub(super) fn size(doc: &Document, title: &str, signal: &Signal, mode: InsertKind) -> (f32, f32) {
    let drawing = &doc.drawing_style;
    let heading = font(doc, 9., true);
    let mut width = layout(title, &heading).width;
    if signal.ion != Ion::AsDrawn {
        width += drawing.world(8.) + layout(&signal.ion.to_string(), &heading).width;
    }
    let width = width.max(drawing.world(150.));
    let mut height_pt = HEADER_PT + 2. * PAD_PT;
    if mode != InsertKind::Table {
        height_pt += PLOT_PT;
    }
    if mode != InsertKind::Spectrum {
        height_pt += ROW_PT * (signal.peaks.len() + 2) as f32;
    }
    (width + drawing.world(2. * PAD_PT), drawing.world(height_pt))
}

pub(super) fn insert(
    doc: &mut Document,
    top_left: Point,
    title: &str,
    signal: &Signal,
    threshold: u8,
    mode: InsertKind,
) -> Result<Vec<u64>, String> {
    if signal.peaks.is_empty() {
        return Err("There are no isotope peaks to insert.".into());
    }
    let first = doc.next_id();
    let mut next = first;
    let mut id = || {
        let current = next;
        next = next.saturating_add(1);
        current
    };
    let unit = doc.drawing_style.world(1.);
    let width = size(doc, title, signal, mode).0 - 2. * PAD_PT * unit;
    let origin = top_left.offset(PAD_PT * unit, PAD_PT * unit);
    let has_ion = signal.ion != Ion::AsDrawn;
    for (text, format, y) in [
        (title.to_owned(), font(doc, 9., true), 5.5),
        (
            if has_ion {
                signal.value(signal.mass)
            } else {
                format!("Exact mass  {:.6} Da", signal.mass)
            },
            font(doc, 8., false),
            17.,
        ),
    ] {
        let x = if has_ion {
            layout(&text, &format).width / 2.
        } else {
            width / 2.
        };
        doc.annotations.push(annotation(
            id(),
            text,
            format,
            origin.offset(x, y * unit),
            0.,
        ));
    }

    // Give each half of a combined figure an independent, editable ion label.
    if has_ion {
        let ion = signal.ion.to_string();
        let bold = font(doc, 9., true);
        let x = width - layout(&ion, &bold).width / 2.;
        let rows: &[f32] = if mode == InsertKind::Both {
            &[5.5, HEADER_PT + PLOT_PT + ROW_PT / 2.]
        } else {
            &[5.5]
        };
        for &y in rows {
            doc.annotations.push(annotation(
                id(),
                ion.clone(),
                bold.clone(),
                origin.offset(x, y * unit),
                0.,
            ));
        }
    }

    let mut at = origin.offset(0., HEADER_PT * unit);
    if mode != InsertKind::Table {
        spectrum(doc, &mut id, at, width, signal, threshold);
        at = at.offset(0., PLOT_PT * unit);
    }
    if mode != InsertKind::Spectrum {
        let caption = font(doc, 8., false);
        let x = layout(PEAK_REFERENCE, &caption).width / 2.;
        doc.annotations.push(annotation(
            id(),
            PEAK_REFERENCE.into(),
            caption,
            at.offset(x, ROW_PT * unit / 2.),
            0.,
        ));
        peak_table(doc, &mut id, at.offset(0., ROW_PT * unit), width, signal)?;
    }
    doc.group_selection(&(first..next).collect::<Vec<_>>())
}

fn peak_table(
    doc: &mut Document,
    id: &mut impl FnMut() -> u64,
    at: Point,
    width: f32,
    signal: &Signal,
) -> Result<(), String> {
    let peaks = &*signal.peaks;
    let height = doc.drawing_style.world(ROW_PT) * (peaks.len() + 1) as f32;
    let mut graphic = table::editor::dragged(
        id(),
        at,
        at.offset(width, height),
        [peaks.len() + 1, 3],
        0.6,
    )?;
    let mut grid = graphic
        .table
        .take()
        .ok_or("Could not create the isotope table.")?;
    let header = ["Peak", signal.column(), "Intensity (%)"].map(str::to_owned);
    let rows = std::iter::once(header).chain(signal.labelled_peaks().map(|(peak, label)| {
        [
            label,
            format!("{:.6}", peak.mass),
            format!("{:.3}", peak.relative),
        ]
    }));
    for (row, (values, cells)) in rows.zip(grid.cells.as_chunks_mut::<3>().0).enumerate() {
        let mut format = font(doc, 8., row == 0);
        for ((value, cell), (left, right)) in
            values
                .into_iter()
                .zip(cells)
                .zip([(0., 0.21), (0.21, 0.63), (0.63, 1.)])
        {
            cell.lo.x = left;
            cell.hi.x = right;
            // Use horizontal rules at the header and foot of the table.
            cell.borders.retain(|b| match b.side {
                Side::Top => row == 0,
                Side::Bottom => row == 0 || row == peaks.len(),
                _ => false,
            });
            let frame = cell.frame(&graphic).ok_or("Invalid isotope cell frame.")?;
            format.width_pt = Some(0.9 * frame.axis_x.x * doc.drawing_style.points_per_world());
            format.alignment = if left == 0. {
                TextAlign::Left
            } else {
                TextAlign::Right
            };
            let text = table::editor::new_text(id(), frame, value, format.clone())?;
            cell.members.push(text.id);
            doc.annotations.push(text);
        }
    }
    graphic.table = Some(grid);
    doc.graphics.push(graphic);
    Ok(())
}

fn spectrum(
    doc: &mut Document,
    id: &mut impl FnMut() -> u64,
    at: Point,
    width: f32,
    signal: &Signal,
    threshold: u8,
) {
    let peaks = &*signal.peaks;
    let (Some(first), Some(last)) = (peaks.first(), peaks.last()) else {
        return;
    };
    let (_, _, tick_size, line_width) = Journal::for_style(&doc.drawing_style).metrics();
    let tick = font(doc, tick_size, false);
    let mut label = font(doc, tick_size, true);
    label.alignment = TextAlign::Center;
    let unit = doc.drawing_style.world(1.);
    let pt = |v: f32| v * unit;
    let (left, right, base, top) = (pt(23.), width - pt(10.), pt(76.), pt(21.));
    let padding = (2. - (last.mass - first.mass) / 2.).max(1.);
    let (low, high) = (first.mass - padding, last.mass + padding);
    let scale = f64::from(right - left) / (high - low);
    let x = |mass| left + ((mass - low) * scale) as f32;
    let y = |rel: f64| base - ((base - top) * rel as f32 / 100.).max(pt(0.65));
    let mut line = |id, from: Point, to: Point, stroke, width_pt| {
        doc.graphics.push(Graphic::dragged(
            id,
            GraphicKind::Line,
            from,
            to,
            GraphicStyle {
                stroke,
                width_pt,
                flat_caps: true,
                ..Default::default()
            },
            Default::default(),
            false,
        ));
    };
    let mut axis = |id, a, b| line(id, a, b, Color::Ink, line_width * 0.75);
    axis(id(), at.offset(left, top), at.offset(left, base));
    axis(id(), at.offset(left, base), at.offset(right, base));
    for (text, height) in [("100%", top), ("50", (top + base) / 2.), ("0", base)] {
        axis(
            id(),
            at.offset(left - pt(2.), height),
            at.offset(left, height),
        );
        let centre = left - pt(3.) - layout(text, &tick).width / 2.;
        doc.annotations.push(annotation(
            id(),
            text.into(),
            tick.clone(),
            at.offset(centre, height),
            0.,
        ));
    }

    let spacing = layout(&format!("{high:.0}"), &tick).width + pt(4.);
    let step = [1, 2, 5, 10, 20, 50, 100]
        .into_iter()
        .find(|step| scale * *step as f64 >= f64::from(spacing))
        .unwrap_or(100);
    let margin = f64::from(spacing / 2.) / scale;
    let start = ((low + margin).max(0.) / step as f64).ceil() as usize * step;
    for mass in (start..=(high - margin).floor() as usize).step_by(step) {
        let pos = x(mass as f64);
        axis(id(), at.offset(pos, base), at.offset(pos, base + pt(2.)));
        doc.annotations.push(annotation(
            id(),
            mass.to_string(),
            tick.clone(),
            at.offset(pos, base + pt(8.)),
            0.,
        ));
    }
    doc.annotations.push(annotation(
        id(),
        if signal.ion == Ion::AsDrawn {
            "Da"
        } else {
            "m/z"
        }
        .into(),
        tick,
        at.offset(width - pt(5.), base + pt(8.)),
        0.,
    ));

    let mut occupied = Vec::new();
    for peak in peaks {
        let (cx, cy) = (x(peak.mass), y(peak.relative));
        line(
            id(),
            at.offset(cx, base),
            at.offset(cx, cy),
            Color::Palette(Hue::Blue, Row::Strong),
            1.,
        );
        occupied.push(iced::Rectangle {
            x: cx - pt(1.),
            y: cy,
            width: pt(2.),
            height: base - cy,
        });
    }

    // A label may be omitted for space. Its stick and table entry always remain.
    let mut major: Vec<_> = peaks
        .iter()
        .filter(|p| p.relative >= f64::from(threshold))
        .collect();
    major.sort_by(|a, b| b.relative.total_cmp(&a.relative));
    for peak in major {
        let precision = if peak.relative < 0.1 { 3 } else { 1 };
        let text = format!("{:.3}\n{:.precision$}%", peak.mass, peak.relative);
        let measured = layout(&text, &label);
        let w = measured.width + pt(2.);
        let h = measured.height + pt(2.);
        // Close doublets can fit side by side if the second label shifts
        // a little. Keep its stick under the middle two thirds of the text.
        let cx = x(peak.mass);
        let centered = cx - w / 2.;
        let candidates =
            std::iter::once(centered).chain(occupied.iter().flat_map(|r| [r.x + r.width, r.x - w]));
        let Some(bounds) = candidates
            .map(|pos| iced::Rectangle {
                x: pos.clamp(left, width - w),
                y: y(peak.relative) - h - pt(1.),
                width: w,
                height: h,
            })
            .filter(|bounds| {
                (bounds.center_x() - cx).abs() <= w / 3.
                    && !occupied.iter().any(|r| bounds.intersects(r))
            })
            .min_by(|a, b| (a.x - centered).abs().total_cmp(&(b.x - centered).abs()))
        else {
            continue;
        };
        occupied.push(bounds);
        doc.annotations.push(annotation(
            id(),
            text,
            label.clone(),
            at.offset(bounds.center_x(), bounds.center_y()),
            0.,
        ));
    }
}

#[cfg(test)]
mod tests;
