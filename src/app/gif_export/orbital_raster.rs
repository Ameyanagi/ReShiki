//! Labeled orbital panels sharing one synchronized raster animation frame.
use super::*;
use crate::app::models3d::thumbnail::raster_animation_frame;
use reshiki::document::Point;

const MARGIN: f32 = 24.;
const GAP: f32 = 16.;
const PANEL_BOTTOM: f32 = 640.;
const LABEL_HEIGHT: f32 = 70.;

pub(super) struct Slot {
    pub(super) center: Point,
    pub(super) side: f32,
    pub(super) width: f32,
    pub(super) label_y: f32,
    pub(super) label_height: f32,
    pub(super) leading: f32,
}

/// Keep short selections side by side; larger selections use a square grid.
/// A partial final row is centered as a group instead of hugging one edge.
pub(super) fn layout(count: usize) -> Vec<Slot> {
    if count == 0 {
        return Vec::new();
    }
    let columns = if count <= 3 {
        count
    } else {
        (count as f32).sqrt().ceil() as usize
    };
    let rows = count.div_ceil(columns);
    let gap = GAP.min((720. - 2. * MARGIN) / (columns.max(rows) as f32 * 8.));
    let width = (720. - 2. * MARGIN - gap * (columns - 1) as f32) / columns as f32;
    let height = (PANEL_BOTTOM - MARGIN - gap * (rows - 1) as f32) / rows as f32;
    let label_height = LABEL_HEIGHT.min(height * 0.3);
    let leading = 21_f32.min(label_height / 3.4);
    let side = width.min(height - label_height);
    (0..count)
        .map(|index| {
            let row = index / columns;
            let column = index % columns;
            let in_row = columns.min(count - row * columns);
            let row_width = in_row as f32 * width + (in_row - 1) as f32 * gap;
            let center = Point::new(
                (720. - row_width) / 2. + width / 2. + column as f32 * (width + gap),
                MARGIN + row as f32 * (height + gap) + (height - label_height) / 2.,
            );
            Slot {
                center,
                side,
                width,
                label_y: center.y + side / 2. + (label_height - 3. * leading) / 2. + leading * 0.8,
                label_height,
                leading,
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn save(
    panels: &[OrbitalPanel],
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    spin: f32,
    work: &Work,
    destination: &Path,
) -> Result<bool, String> {
    let mut draw =
        match renderer_for_sequence(panels, source, options, format, sequence, spin, work) {
            Ok(draw) => draw,
            Err(_) if work.state.load(Relaxed) == CANCELED => return Ok(false),
            Err(error) => return Err(error),
        };
    let render = |i, index| {
        let svg = draw(i, index)?;
        #[cfg(test)]
        let start = std::time::Instant::now();
        let pixels = raster_animation_frame(svg, u32::from(options.size), 720., true);
        #[cfg(test)]
        work.paint_nanos
            .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        pixels
    };
    let result = placed::save_raster(
        source,
        options,
        format,
        sequence,
        spin,
        work,
        destination,
        render,
    );
    if work.state.load(Relaxed) == CANCELED {
        Ok(false)
    } else {
        result
    }
}

/// Render a full sample sequence for the xTB orbital raster tests.
#[cfg(all(test, feature = "xtb"))]
pub(super) fn renderer<'a>(
    panels: &'a [OrbitalPanel],
    source: &Source,
    options: Options,
    format: Format,
    spin: f32,
    work: &'a Work,
) -> Result<impl FnMut(usize, usize) -> Result<String, String> + use<'a>, String> {
    let first = panels
        .first()
        .ok_or("Select an orbital with saved frames.")?;
    let sequence: Vec<_> = if options.turntable {
        vec![first.path.animation.ts]
    } else {
        (0..first.path.animation.frames()).collect()
    };
    renderer_for_sequence(panels, source, options, format, &sequence, spin, work)
}

#[allow(clippy::too_many_arguments)]
fn renderer_for_sequence<'a>(
    panels: &'a [OrbitalPanel],
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    spin: f32,
    work: &'a Work,
) -> Result<impl FnMut(usize, usize) -> Result<String, String> + use<'a>, String> {
    let first = panels
        .first()
        .ok_or("Select an orbital with saved frames.")?;
    if format == Format::Glb {
        return Err("Choose GIF or MP4 for orbital raster panels.".into());
    }
    let slots = layout(panels.len());
    if slots.iter().any(|slot| slot.side <= 0.) {
        return Err("There are too many orbital panels for one movie frame.".into());
    }
    let doc = placed::drawing_document(source, options.background);
    let mut painters: Vec<_> = panels
        .iter()
        .zip(&slots)
        .map(|(panel, slot)| {
            let mut prepared = placed::prepare_artwork(&panel.path, sequence, work)?;
            // Fit the orbital surface first. Labels and panel clipping stay fixed.
            prepared.reach /= source.zoom;
            let show_orbital = panel.path.has_orbital() && panel.path.animation.orbital.is_some();
            Ok(placed::artwork_prepared(
                &panel.path,
                doc.clone(),
                Options {
                    orbital: show_orbital,
                    ..options
                },
                format,
                spin,
                work,
                slot.center,
                slot.side,
                prepared,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut labels = String::new();
    for (panel, slot) in panels.iter().zip(&slots) {
        if panel.path.animation.show_labels && !panel.label.is_empty() {
            labels.push_str(&label_svg(&panel.label, slot, options.background));
        }
    }
    Ok(move |ordinal, index| {
        if work.state.load(Relaxed) == CANCELED {
            return Err("The animation export was canceled.".into());
        }
        let mut artwork = Vec::new();
        for (painter, slot) in painters.iter_mut().zip(&slots) {
            if work.state.load(Relaxed) == CANCELED {
                return Err("The animation export was canceled.".into());
            }
            let half = slot.side / 2.;
            let lo = slot.center.offset(-half, -half);
            let hi = slot.center.offset(half, half);
            artwork.push(reshiki::scene::Primitive::Clip {
                corners: [lo, Point::new(hi.x, lo.y), hi, Point::new(lo.x, hi.y)],
                primitives: painter(ordinal, index)?,
            });
        }
        #[cfg(test)]
        let start = std::time::Instant::now();
        let mut annotation = labels.clone();
        if options.plot {
            let mut readout = if first.path.has_energy() {
                first.path.readout(index).ok_or("Missing path energy.")?
            } else {
                format!("Frame {} / {}", index + 1, first.path.animation.frames())
            };
            if options.turntable {
                readout = format!("TS‡ · {readout}");
            }
            annotation.push_str(&placed::text_line(
                &readout,
                360.,
                688.,
                20.,
                options.background,
            ));
        }
        let svg = placed::frame_svg(&artwork, options.background, &annotation);
        #[cfg(test)]
        work.paint_nanos
            .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        svg
    })
}

/// Wrap at word boundaries, splitting an exceptionally long token only when
/// needed. Three lines leave the molecule and the common readout unobscured.
fn label_lines(label: &str, width: f32, size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in label.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if reshiki::style::text_width(&candidate, size) <= width {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for character in word.chars() {
            let mut candidate = line.clone();
            candidate.push(character);
            if !line.is_empty() && reshiki::style::text_width(&candidate, size) > width {
                lines.push(std::mem::take(&mut line));
            }
            line.push(character);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    if lines.len() > 3 {
        let remainder = lines.split_off(2).join(" ");
        lines.push(remainder);
    }
    lines
}

/// Keep the complete track text within its own row, even for a dense grid.
/// textLength compresses an unusually long final line instead of dropping it.
pub(super) fn label_svg(label: &str, slot: &Slot, background: Background) -> String {
    let size = 20_f32.min(slot.leading * 0.95);
    let width = (slot.width - 12.).max(slot.width * 0.8);
    let lines = label_lines(label, width, size);
    let left = slot.center.x - slot.width / 2.;
    let top = slot.center.y + slot.side / 2.;
    let mut svg = format!(
        r#"<svg x="{left}" y="{top}" width="{}" height="{}" viewBox="{left} {top} {} {}" overflow="hidden">"#,
        slot.width, slot.label_height, slot.width, slot.label_height
    );
    for (line, text) in lines.iter().enumerate() {
        let length = reshiki::style::text_width(text, size).min(width);
        let text = placed::text_line(
            text,
            slot.center.x,
            slot.label_y + line as f32 * slot.leading,
            size,
            background,
        )
        .replacen(
            "<text ",
            &format!(r#"<text textLength="{length}" lengthAdjust="spacingAndGlyphs" "#),
            1,
        );
        svg.push_str(&text);
    }
    svg.push_str("</svg>");
    svg
}
