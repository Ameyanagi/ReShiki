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
    color: Color,
}

fn place(
    data: &Analysis,
    lines: &[(Point, Point)],
    screen: impl Fn(World) -> Point + Copy,
    size: Size,
    reserved: &[Rectangle],
) -> Vec<Card> {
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
    let mut placed = Vec::<Card>::new();
    let compact = data.pieces.len() > 5;
    let union = data
        .pieces
        .iter()
        .flat_map(|piece| piece.points.iter().copied())
        .map(|p| Rectangle::new(screen(p), Size::ZERO))
        .reduce(|left, right| left.union(&right))
        .unwrap_or_default();
    for ((index, piece), color) in data
        .pieces
        .iter()
        .enumerate()
        .zip(super::COLORS.into_iter().cycle().map(crate::canvas::rgb))
    {
        let points: Vec<_> = piece.points.iter().copied().map(screen).collect();
        let Some(&first) = points.first() else {
            continue;
        };
        let (mut lo, mut hi) = (first, first);
        for p in &points {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
        let center = lo + (hi - lo) * 0.5;
        let w = (crate::app::text_width(&piece.fragment.formula, 15.)
            + crate::app::text_width(&piece.kind(), 11.)
            + 54.)
            .max(if compact {
                138.
            } else if data.pieces.len() <= 3
                && piece.signal.as_ref().is_ok_and(|s| s.peaks.len() > 6)
            {
                244.
            } else {
                188.
            })
            .min(290.)
            .min((size.width - 16.).max(1.));
        // Keep the card by its own fragment on short canvases. Reserve the
        // outer margin and the gap for the numbered badge before sizing the plot.
        let h = if compact {
            124.
        } else {
            (lo.y.max(size.height - hi.y) - 8. - 38.).clamp(124., 148.)
        };
        let h = h + isotope_envelope::ion_row(data.ion, w);
        let half = Vector::new(w / 2., h / 2.);
        // Give a comb of closely spaced fragments alternating rows. Distribute
        // the outer rows between neighbours, keeping their order on the paper.
        let rows = data.pieces.len() >= 3 && union.width > union.height;
        let target = if rows {
            let side = index % 2;
            let count = (data.pieces.len() - side).div_ceil(2);
            let columns = ((size.width - 6.) / (w + 10.)).floor().max(1.) as usize;
            let depth = count.div_ceil(columns);
            let row = (index / 2) % depth;
            let n = (count - row).div_ceil(depth) as f32;
            let spread = n * (w + 10.) - 10.;
            let left =
                (union.center_x() - spread / 2.).clamp(8., (size.width - spread - 8.).max(8.));
            let column = (index / 2) / depth;
            let gap = 38. + half.y + row as f32 * (h + 10.);
            Point::new(
                left + half.x + column as f32 * (w + 10.),
                if side == 0 {
                    union.y - gap
                } else {
                    union.y + union.height + gap
                },
            )
        } else {
            center
        };
        let mut best = None;
        let mut score = f32::INFINITY;
        let mut consider = |at: Point| {
            let pos = Point::new(
                (at.x - half.x).clamp(8., (size.width - w - 8.).max(8.)),
                (at.y - half.y).clamp(8., (size.height - h - 8.).max(8.)),
            );
            let r = Rectangle::new(pos, Size::new(w, h));
            let margin = padded(r, 8.);
            if placed.iter().any(|card| margin.intersects(&card.rect)) {
                return;
            }
            let mut cost = r.center().distance(target);
            if cost >= score {
                return;
            }
            if labels
                .iter()
                .chain(reserved)
                .any(|other| margin.intersects(other))
                || bonds.iter().any(|&(a, b)| segment_crosses(margin, a, b))
            {
                cost += 10000.;
            }
            if lines.iter().any(|&(a, b)| segment_crosses(margin, a, b)) {
                cost += 4000.;
            }
            if cost < score {
                best = Some(r);
                score = cost;
            }
        };
        if rows {
            consider(target);
        }
        // Start beside this fragment; alternate sides of a chain to leave
        // space for neighbours, then try further rows for crowded drawings.
        for gap in [38., 62., 86., 48. + h, 58. + 2. * h] {
            for offset in [0., -0.5, 0.5, -1., 1.] {
                let x = center.x + offset * (w + 10.);
                let above = Point::new(x, lo.y - gap - half.y);
                let below = Point::new(x, hi.y + gap + half.y);
                if index % 2 == 0 {
                    consider(above);
                    consider(below);
                } else {
                    consider(below);
                    consider(above);
                }
            }
            for y in [center.y, center.y - h - 10., center.y + h + 10.] {
                consider(Point::new(lo.x - gap - half.x, y));
                consider(Point::new(hi.x + gap + half.x, y));
            }
        }
        // Dense, nearly collinear cuts can need every free space near an edge.
        if data.pieces.len() > 3 {
            let mut y = half.y + 8.;
            while y + half.y <= size.height {
                let mut x = half.x + 8.;
                while x + half.x <= size.width {
                    consider(Point::new(x, y));
                    x += w + 10.;
                }
                y += h + 10.;
            }
        }
        let Some(rect) = best else { continue };
        let anchor = points
            .into_iter()
            .min_by(|a, b| {
                a.distance(rect.center())
                    .total_cmp(&b.distance(rect.center()))
            })
            .unwrap_or(first);
        let mut end = nearest_point(padded(rect, -8.), anchor);
        if rows {
            end.x = anchor.x;
        }
        let delta = end - anchor;
        let length = delta.x.hypot(delta.y).max(1.);
        let badge = (23..=95)
            .step_by(5)
            .map(|d| d as f32)
            .take_while(|d| *d < length - 10.)
            .map(|d| anchor + delta * (d / length))
            .find(|&p| {
                let area = padded(Rectangle::new(p, Size::ZERO), 9.);
                !labels.iter().any(|r| r.contains(p))
                    && !bonds
                        .iter()
                        .chain(lines)
                        .any(|&(a, b)| segment_crosses(area, a, b))
                    && !placed.iter().any(|c| {
                        c.rect.intersects(&area) || c.badge.is_some_and(|b| b.distance(p) < 19.)
                    })
            });
        placed.push(Card {
            index,
            rect,
            anchor,
            badge,
            color,
        });
    }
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
    let available = (r.width - 51. - crate::app::text_width(&kind, 11.)).max(1.);
    let formula_size = 15. * (available / width).min(1.);
    frame.fill_text(text(&f.formula, at(33., 17.), formula_size, ink));
    frame.fill_text(Text {
        align_x: alignment::Horizontal::Right.into(),
        ..text(kind, at(r.width - 9., 17.), 11., ink)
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
        let label = format!("{}  m/z {:.4}", signal.ion, signal.mass);
        let extra = isotope_envelope::ion_row(signal.ion, r.width);
        let left = if extra == 0. { 112. } else { 10. };
        let size = 12. * ((r.width - left - 10.) / crate::app::text_width(&label, 12.)).min(1.);
        frame.fill_text(text(label, at(left, 38. + extra), size, ink));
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
        let p = nearest_point(padded(card.rect, -8.), badge);
        let delta = badge - card.anchor;
        let length = delta.x.hypot(delta.y).max(1.);
        let start = card.anchor + delta * (9. / length);
        let ink = card.color;
        let lead = stroke(ink.scale_alpha(0.72), 1.15);
        frame.stroke(&Path::line(start, badge), lead);
        if p.distance(badge) < 88.
            && !cards
                .iter()
                .any(|other| other.index != card.index && segment_crosses(other.rect, badge, p))
        {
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
            "Showing {} of {} fragments · Zoom out or enlarge the canvas",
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
