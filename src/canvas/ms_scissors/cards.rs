//! Screen-sized callouts, attached to the original atoms. Keep them outside
//! the drawing, the cutter and the other readouts whenever space permits.
use super::{Analysis, Frame, Ion, Line, Piece, World};
use crate::canvas::isotope_envelope;
use crate::canvas::overlay::{nearest_point, padded, segment_crosses};
use iced::{
    Color, Font, Point, Rectangle, Size, Vector, alignment,
    widget::canvas::{LineCap, LineDash, Path, Stroke, Text},
};

const TEXT: Color = Color::from_rgb8(26, 38, 51);
const MUTED: Color = Color::from_rgb8(80, 96, 110);
const RED: Color = Color::from_rgb8(213, 39, 54);

fn stroke(color: Color, width: f32) -> Stroke<'static> {
    Stroke::default()
        .with_color(color)
        .with_width(width)
        .with_line_cap(LineCap::Round)
}

fn text(content: impl Into<String>, position: Point, size: f32, color: Color) -> Text {
    Text {
        content: content.into(),
        position,
        size: size.into(),
        color,
        align_y: alignment::Vertical::Center,
        ..Default::default()
    }
}

fn centered(content: impl Into<String>, at: Point, size: f32, color: Color) -> Text {
    Text {
        align_x: alignment::Horizontal::Center.into(),
        ..text(content, at, size, color)
    }
}

pub(super) struct Card {
    pub(super) index: usize,
    pub(super) rect: Rectangle,
    anchor: Point,
    badge: Option<Point>,
    leader: Option<Point>,
    color: Color,
    ion_width: f32,
}

pub(super) fn place(
    data: &Analysis,
    lines: &[(Point, Point)],
    screen: impl Fn(World) -> Point + Copy,
    size: Size,
    reserved: &[Rectangle],
) -> Vec<Card> {
    // Anchor the row to the whole parent. A different cut of the same molecule
    // changes the pieces, but their combined bounds stay in the same place.
    let mut order = Vec::new();
    let colors = super::COLORS.into_iter().cycle().map(crate::canvas::rgb);
    for ((index, piece), color) in data.pieces.iter().enumerate().zip(colors) {
        let bounds = piece
            .points
            .iter()
            .copied()
            .map(|p| Rectangle::new(screen(p), Size::ZERO))
            .reduce(|a, b| a.union(&b));
        if let Some(bounds) = bounds {
            order.push((bounds, index, piece, color));
        }
    }
    let count = order.len();
    let Some(parent) = order
        .iter()
        .map(|(rect, ..)| *rect)
        .reduce(|a, b| a.union(&b))
    else {
        return vec![];
    };
    order.sort_by(|(a, ..), (b, ..)| {
        a.center_x()
            .total_cmp(&b.center_x())
            .then(a.center_y().total_cmp(&b.center_y()))
    });
    let labels: Vec<_> = data
        .obstacles
        .iter()
        .map(|&(lo, hi)| {
            let (a, b) = (screen(lo), screen(hi));
            padded(Rectangle::new(a, Size::new(b.x - a.x, b.y - a.y)), 10.)
        })
        .collect();
    let bonds: Vec<_> = data
        .bonds
        .iter()
        .map(|(_, line)| (screen(line.a), screen(line.b)))
        .collect();
    const EDGE: f32 = 8.;
    const GAP: f32 = 10.;
    let dense = count > 5;
    let minimum = if dense && data.ion == Ion::AsDrawn {
        138.
    } else {
        184.
    };
    let available = size.width - 2. * EDGE + GAP;
    let capacity = (available / (minimum + GAP)).floor().max(1.) as usize;
    let columns = count.min(capacity);
    let width = ((available / columns as f32).floor() - GAP).min(244.);
    let height = if dense || size.height < 560. {
        124.
    } else {
        148.
    } + isotope_envelope::ion_row(data.ion, width);
    if width < 100. || height > size.height - 2. * EDGE {
        return vec![];
    }
    // Keep the end slots when a drag splits off a third, middle fragment.
    // Only reserve that space if all three fit at full size.
    let pitch = width + GAP;
    let span = if columns == 2 && available >= 3. * pitch {
        3
    } else {
        columns
    };
    let row_width = span as f32 * pitch - GAP;
    let left = (parent.center_x() - row_width / 2.)
        .max(EDGE)
        .min(size.width - EDGE - row_width);
    // When the molecule is off to one side, keep the two adjacent cards
    // closest to it and leave the far slot for a possible third fragment.
    let offset = parent.center_x() - (left + row_width / 2.);
    let spare_column = if offset < -pitch / 4. {
        2
    } else if offset > pitch / 4. {
        0
    } else {
        1
    };
    let bottom = size.height - EDGE - height;
    // Leave space for the numbered badges between the molecule and its cards.
    // Large sets use the outer edges to keep the centre clear for the drawing.
    let capacity_at =
        |top: f32| ((size.height - EDGE - top + GAP) / (height + GAP)).floor() as usize;
    let top = if !data.notices.is_empty() || capacity_at(EDGE) * span < count {
        EDGE + 32. // Keep the notice clear of the top row.
    } else {
        EDGE
    };
    let single_row = count <= columns;
    let positions = if single_row {
        let below = (parent.y + parent.height + 42.).min(bottom).max(top);
        let above = (parent.y - 42. - height).max(top).min(bottom);
        vec![below, bottom, above, top]
    } else {
        (0..capacity_at(top))
            .map(|row| {
                let depth = (row / 2) as f32 * (height + GAP);
                if row % 2 == 0 {
                    bottom - depth
                } else {
                    top + depth
                }
            })
            .collect()
    };
    let mut candidates = Vec::new();
    for col in 0..span {
        let x = left + col as f32 * pitch;
        let mut column = Vec::new();
        for (row, &y) in positions.iter().enumerate() {
            let rect = Rectangle::new(Point::new(x, y), Size::new(width, height));
            let margin = padded(rect, EDGE);
            let handles = lines
                .iter()
                .any(|&(a, b)| margin.contains(a) || margin.contains(b));
            let overlap = labels
                .iter()
                .chain(reserved)
                .filter(|r| margin.intersects(r))
                .count()
                + bonds
                    .iter()
                    .filter(|&&(a, b)| segment_crosses(margin, a, b))
                    .count();
            column.push((handles, overlap, row, rect));
        }
        // Keep all results visible at high zoom even if every slot has
        // some ink in it. Prefer the least obstructed slots in that case.
        column.sort_by_key(|&(handles, overlap, ..)| (handles, overlap));
        if single_row {
            column.truncate(1);
        }
        for (rank, (handles, overlap, row, rect)) in column.into_iter().enumerate() {
            let spare = span != columns && col == spare_column;
            candidates.push(((handles, overlap, rank, row, spare), rect));
        }
    }
    candidates.sort_by_key(|&(priority, _)| priority);
    let mut slots: Vec<_> = candidates
        .into_iter()
        .take(count)
        .map(|(_, rect)| rect)
        .collect();
    slots.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));

    // Keep the molecule and card numbering in drawing order even if the
    // structure was drawn from right to left. Badges stay close to the atom.
    let mid_y = parent.center_y();
    let mut placed = Vec::<Card>::new();
    for (&rect, (_, index, piece, color)) in slots.iter().zip(order) {
        let Some(anchor) = piece.points.iter().copied().map(screen).min_by(|a, b| {
            a.distance(rect.center())
                .total_cmp(&b.distance(rect.center()))
        }) else {
            continue;
        };
        let delta = nearest_point(padded(rect, -8.), anchor) - anchor;
        let length = delta.x.hypot(delta.y).max(1.);
        // In a dense zigzag, point badges out from the chain so they do
        // not cover adjacent atoms or pass through the cut to reach a card.
        let vertical = Vector::new(0., if dense { anchor.y - mid_y } else { delta.y }.signum());
        let toward = delta * (1. / length);
        // Try the outside of a ring before putting a badge over its inner bonds.
        let outward = Vector::new((anchor.x - parent.center_x()).signum(), 0.);
        let badge = [
            if dense { vertical } else { toward },
            if dense { toward } else { vertical },
            outward,
            -outward,
            -vertical,
        ]
        .into_iter()
        .flat_map(|v| (23..=53).step_by(5).map(move |d| anchor + v * d as f32))
        .find(|&p| {
            let area = padded(Rectangle::new(p, Size::ZERO), 9.);
            area.is_within(&Rectangle::with_size(size))
                && !labels.iter().any(|r| r.contains(p))
                && !reserved.iter().chain(&slots).any(|r| r.intersects(&area))
                && !bonds
                    .iter()
                    .chain(lines)
                    .any(|&(a, b)| segment_crosses(area, a, b))
                && !placed
                    .iter()
                    .any(|c| c.badge.is_some_and(|b| b.distance(p) < 19.))
        });
        let leader = badge.and_then(|badge| {
            let end = nearest_point(padded(rect, -8.), badge);
            ((!dense || (end.y - badge.y) * vertical.y >= 0.)
                && !labels
                    .iter()
                    .chain(reserved)
                    .chain(&slots)
                    .any(|&r| r != rect && segment_crosses(r, badge, end)))
            .then_some(end)
        });
        let ion_width = match &piece.signal {
            Ok(signal) if signal.ion != Ion::AsDrawn => {
                crate::app::text_width(&signal.ion.to_string(), 14.) + 12.
            }
            _ => 0.,
        };
        placed.push(Card {
            index,
            rect,
            anchor,
            badge,
            leader,
            color,
            ion_width,
        });
    }
    placed.sort_by_key(|card| card.index);
    placed
}

fn draw_card(
    frame: &mut Frame<'_>,
    card: &Card,
    piece: &Piece,
    cursor: Option<Point>,
    active: bool,
    threshold: u8,
) {
    let (r, ink) = (card.rect, card.color);
    let at = |x, y| r.position() + Vector::new(x, y);
    let shadow = Path::rounded_rectangle(at(0., 2.), r.size(), 9.into());
    frame.fill(&shadow, TEXT.scale_alpha(0.08));
    let body = Path::rounded_rectangle(r.position(), r.size(), 9.into());
    frame.fill(&body, Color::WHITE);
    if active {
        frame.stroke(&body, stroke(ink, 2.2));
    } else {
        frame.stroke(&body, stroke(ink.scale_alpha(0.7), 1.));
    }
    frame.fill(
        &Path::rounded_rectangle(at(9., 8.), Size::new(18., 18.), 5.into()),
        ink,
    );
    frame.fill_text(centered(
        (card.index + 1).to_string(),
        at(18., 17.),
        11.,
        Color::WHITE,
    ));
    let f = &piece.fragment;
    let kind = piece.kind();
    let width = crate::app::text_width(&f.formula, 15.);
    let available = (r.width - card.ion_width - 51. - crate::app::text_width(&kind, 11.)).max(1.);
    let formula_size = 15. * (available / width).min(1.);
    frame.fill_text(text(&f.formula, at(33., 17.), formula_size, ink));
    frame.fill_text(Text {
        align_x: alignment::Horizontal::Right.into(),
        ..text(kind, at(r.width - 9. - card.ion_width, 17.), 11., ink)
    });
    let hover = cursor.is_some_and(|p| r.contains(p) && p.y <= r.y + 45.);
    let mass = if hover {
        format!("{:.6} Da", f.exact_mass)
    } else {
        format!("{:.4} Da", f.exact_mass)
    };
    let adduct = piece.signal.as_ref().ok().filter(|s| s.ion != Ion::AsDrawn);
    frame.fill_text(Text {
        font: Font::MONOSPACE,
        ..text(
            mass,
            at(10., 38.),
            if adduct.is_some() { 12. } else { 14.5 },
            TEXT,
        )
    });
    if let Some(signal) = adduct {
        frame.fill_text(isotope_envelope::ion_label(
            signal.ion,
            at(r.width - 9., 17.),
            ink,
        ));
        let label = format!("m/z {:.4}", signal.mass);
        let extra = isotope_envelope::ion_row(signal.ion, r.width);
        frame.fill_text(Text {
            align_x: alignment::Horizontal::Right.into(),
            ..text(label, at(r.width - 9., 38. + extra), 12., ink)
        });
    }
    match &piece.signal {
        Ok(signal) => isotope_envelope::envelope(frame, signal, r, ink, cursor, threshold),
        Err(problem) => {
            let mut line = String::new();
            let mut y = 64.;
            for word in problem.split_whitespace() {
                let next = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if crate::app::text_width(&next, 11.) > r.width - 20. && !line.is_empty() {
                    frame.fill_text(text(line, at(10., y), 11., MUTED));
                    y += 14.;
                    line = word.to_owned();
                } else {
                    line = next;
                }
            }
            frame.fill_text(text(line, at(10., y), 11., MUTED));
        }
    }
}

pub(super) fn draw(
    frame: &mut Frame<'_>,
    data: &Analysis,
    lines: &[Line],
    screen: impl Fn(World) -> Point + Copy,
    size: Size,
    cursor: Option<Point>,
    threshold: u8,
) -> Vec<Card> {
    let lines: Vec<_> = lines
        .iter()
        .map(|line| (screen(line.a), screen(line.b)))
        .collect();
    let cards = place(data, &lines, screen, size, frame.overlay_obstacles());
    frame.split();
    let active = cursor.and_then(|at| {
        if let Some(card) = cards.iter().find(|card| {
            card.rect.contains(at) || card.badge.is_some_and(|p| at.distance(p) <= 10.)
        }) {
            return Some(card.index);
        }
        let point = World::new(at.x, at.y);
        let to_point = |p| {
            let p = screen(p);
            World::new(p.x, p.y)
        };
        data.pieces
            .iter()
            .enumerate()
            .map(|(i, piece)| {
                let nearest = piece
                    .points
                    .iter()
                    .map(|&p| screen(p).distance(at))
                    .chain(piece.bonds.iter().map(|line| {
                        super::hit::distance_to_segment(point, to_point(line.a), to_point(line.b))
                    }))
                    .fold(f32::INFINITY, f32::min);
                (i, nearest)
            })
            .filter(|&(_, d)| d <= 14.)
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i)
    });
    for card in &cards {
        if let Some(piece) = data.pieces.get(card.index) {
            if active == Some(card.index) {
                for line in &piece.bonds {
                    frame.stroke(
                        &Path::line(screen(line.a), screen(line.b)),
                        stroke(card.color.scale_alpha(0.17), 13.),
                    );
                }
                for &position in &piece.points {
                    frame.fill(
                        &Path::circle(screen(position), 10.),
                        card.color.scale_alpha(0.18),
                    );
                }
            }
            // An isolated skeletal carbon has no surviving bond or letter to
            // colour, so mark the vertex itself in the fragment colour.
            if let [at] = piece.points.as_slice()
                && piece
                    .fragment
                    .atoms
                    .first()
                    .is_some_and(|a| a.atomic_number == 6)
            {
                frame.fill(&Path::circle(screen(*at), 4.5), card.color);
            }
        }
        let Some(badge) = card.badge else { continue };
        let delta = badge - card.anchor;
        let length = delta.x.hypot(delta.y).max(1.);
        let start = card.anchor + delta * (9. / length);
        let ink = card.color;
        let lead = stroke(ink.scale_alpha(0.72), 1.15);
        frame.stroke(&Path::line(start, badge), lead);
        if let Some(p) = card.leader {
            frame.stroke(&Path::line(badge, p), lead);
        }
        frame.fill(&Path::circle(badge, 9.), Color::WHITE);
        frame.fill(&Path::circle(badge, 8.), ink);
        frame.fill_text(centered(
            (card.index + 1).to_string(),
            badge,
            10.,
            Color::WHITE,
        ));
    }
    for (a, b) in lines {
        let path = Path::line(a, b);
        frame.stroke(
            &path,
            Stroke {
                line_dash: LineDash {
                    segments: &[0.6, 6.],
                    offset: 0,
                },
                ..stroke(RED, 2.65)
            },
        );
        for end in [a, b] {
            frame.fill(&Path::circle(end, 4.5), Color::WHITE);
            frame.stroke(&Path::circle(end, 4.5), stroke(RED, 1.9));
        }
    }
    for &hit in &data.hits {
        frame.fill(&Path::circle(screen(hit), 4.5), Color::WHITE);
        frame.fill(&Path::circle(screen(hit), 3.25), RED);
    }
    for card in &cards {
        if let Some(piece) = data.pieces.get(card.index) {
            draw_card(
                frame,
                card,
                piece,
                cursor,
                active == Some(card.index),
                threshold,
            );
        }
    }
    let mut notes = data.notices.clone();
    if data.pieces.len() > cards.len() {
        notes.push(format!(
            "Showing {} of {} fragments · See all in Properties → Last cut",
            cards.len(),
            data.pieces.len()
        ));
    }
    if !notes.is_empty() {
        let label = notes.join("  ·  ");
        let w = crate::app::text_width(&label, 12.) + 24.;
        let at = Point::new(size.width * 0.5, 20.);
        let bg =
            Path::rounded_rectangle(at - Vector::new(w / 2., 13.), Size::new(w, 26.), 8.into());
        frame.fill(&bg, Color::WHITE);
        frame.stroke(&bg, stroke(MUTED.scale_alpha(0.4), 1.));
        frame.fill_text(centered(label, at, 12., TEXT));
    }
    cards
}
