//! A linear mass scale with ticks independent of the fragment's isotope peaks.
use super::{Color, Frame, MUTED, Path, Peak, Point, Rectangle, Size, TEXT, centered, stroke};

struct Axis {
    plot: Rectangle,
    origin: f64,
    pixels_per_da: f64,
    step: usize,
    stagger: bool,
    ticks: std::ops::RangeInclusive<i32>,
}

impl Axis {
    fn new(rect: Rectangle, first: f64, last: f64) -> Self {
        let width = (rect.width - 44.).max(1.);
        // Leave air beyond the outer sticks. Keep a single isotope centred.
        let padding = (2. - (last - first) / 2.).max(1.);
        let origin = first - padding;
        let end = last + padding;
        let pixels_per_da = f64::from(width) / (end - origin);
        let label_width = f64::from(crate::app::text_width(&format!("{end:.0}"), 9.) + 4.);
        // Each long tick must clear the neighbouring first-row labels.
        let step = [1, 2, 5, 10, 20, 50, 100]
            .into_iter()
            .find(|&s| pixels_per_da * s as f64 >= label_width / 2. + 1.)
            .unwrap_or(100);
        let stagger = pixels_per_da * (step as f64) < label_width;
        let margin = label_width / (2. * pixels_per_da);
        let start = ((origin + margin).max(0.) / step as f64).ceil() as i32 * step as i32;
        let ticks = start..=(end - margin).floor() as i32;
        let top = rect.y + 73.;
        let base = rect.y + rect.height - if stagger { 30. } else { 19. };
        let plot = Rectangle::new(Point::new(rect.x + 34., top), Size::new(width, base - top));
        Self {
            plot,
            origin,
            pixels_per_da,
            step,
            stagger,
            ticks,
        }
    }

    // Preserve the mass defect even at high absolute masses.
    fn x(&self, mass: f64) -> f32 {
        self.plot.x + ((mass - self.origin) * self.pixels_per_da) as f32
    }

    fn stick(&self, peak: &Peak) -> Rectangle {
        let height = (self.plot.height * peak.relative as f32 / 100.).max(1.);
        Rectangle::new(
            Point::new(
                self.x(peak.mass) - 0.95,
                self.plot.y + self.plot.height - height,
            ),
            Size::new(1.9, height),
        )
    }
}

// Reserve both lines together, starting with the strongest signals. Include
// neighbouring sticks and the y-axis numbers in the collision check.
fn labels(
    axis: &Axis,
    peaks: &[Peak],
    rect: Rectangle,
    threshold: u8,
) -> Vec<(Rectangle, String, String)> {
    let mut major: Vec<_> = peaks
        .iter()
        .filter(|p| p.relative >= f64::from(threshold))
        .collect();
    major.sort_by(|a, b| b.relative.total_cmp(&a.relative));
    let mut occupied: Vec<_> = peaks.iter().map(|p| axis.stick(p)).collect();
    occupied.push(Rectangle::new(
        Point::new(rect.x, axis.plot.y - 6.),
        Size::new(axis.plot.x - rect.x + 1., axis.plot.height + 12.),
    ));
    let mut result = Vec::new();
    for peak in major {
        let mass = format!("{:.3}", peak.mass);
        let intensity = if peak.relative >= 99.95 {
            "100%".to_owned()
        } else if peak.relative < 0.1 {
            format!("{:.3}%", peak.relative)
        } else {
            format!("{:.1}%", peak.relative)
        };
        let width =
            crate::app::text_width(&mass, 9.5).max(crate::app::text_width(&intensity, 9.)) + 3.;
        let stick = axis.stick(peak);
        let left = (stick.center_x() - width / 2.)
            .min(rect.x + rect.width - width - 3.)
            .max(axis.plot.x + 1.);
        let bounds = Rectangle::new(Point::new(left, stick.y - 24.), Size::new(width, 22.));
        if bounds.is_within(&rect) && !occupied.iter().any(|r| r.intersects(&bounds)) {
            occupied.push(bounds);
            result.push((bounds, mass, intensity));
        }
    }
    result
}

pub(super) fn envelope(
    frame: &mut Frame<'_>,
    peaks: &[Peak],
    rect: Rectangle,
    color: Color,
    cursor: Option<Point>,
    threshold: u8,
) {
    let (Some(first), Some(last)) = (peaks.first(), peaks.last()) else {
        return;
    };
    let axis = Axis::new(rect, first.mass, last.mass);
    let plot = axis.plot;
    let base = plot.y + plot.height;
    let line = |frame: &mut Frame<'_>, a, b| frame.stroke(&Path::line(a, b), stroke(MUTED, 0.9));
    line(frame, plot.position(), Point::new(plot.x, base));
    line(
        frame,
        Point::new(plot.x, base),
        Point::new(plot.x + plot.width, base),
    );
    for (y, label) in [(plot.y, "100%"), (base, "0")] {
        line(frame, Point::new(plot.x - 3., y), Point::new(plot.x, y));
        let x = plot.x - 6. - crate::app::text_width(label, 9.) / 2.;
        frame.fill_text(centered(label, Point::new(x, y), 9., MUTED));
    }
    for (i, tick) in axis.ticks.clone().step_by(axis.step).enumerate() {
        let x = axis.x(f64::from(tick));
        let drop = if axis.stagger && i % 2 == 1 { 11. } else { 0. };
        line(frame, Point::new(x, base), Point::new(x, base + 3. + drop));
        frame.fill_text(centered(
            tick.to_string(),
            Point::new(x, base + 10. + drop),
            9.,
            TEXT,
        ));
    }
    for peak in peaks {
        let stick = axis.stick(peak);
        frame.fill_rectangle(stick.position(), stick.size(), color);
    }
    let hovered = cursor
        .filter(|&p| rect.contains(p) && p.y > rect.y + 45.)
        .and_then(|p| {
            let distance = |peak: &Peak| (axis.x(peak.mass) - p.x).abs();
            peaks
                .iter()
                .min_by(|a, b| distance(a).total_cmp(&distance(b)))
                .filter(|peak| distance(peak) <= 9.)
        });
    if let Some(peak) = hovered {
        let info = format!("{:.6} Da   {:.3}%", peak.mass, peak.relative);
        frame.fill_text(centered(
            info,
            Point::new(rect.center_x(), rect.y + 57.),
            10.,
            TEXT,
        ));
        let stick = axis.stick(peak);
        frame.fill(
            &Path::circle(Point::new(stick.center_x(), stick.y), 3.),
            color,
        );
    } else {
        for (bounds, mass, intensity) in labels(&axis, peaks, rect, threshold) {
            frame.fill_text(centered(
                mass,
                Point::new(bounds.center_x(), bounds.y + 5.5),
                9.5,
                TEXT,
            ));
            frame.fill_text(centered(
                intensity,
                Point::new(bounds.center_x(), bounds.y + 16.5),
                9.,
                MUTED,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_uses_mass_defects_and_centres_a_single_isotope() {
        let rect = Rectangle::new(Point::new(50., 10.), Size::new(188., 148.));
        let heavy = 13.003_354_84;
        let axis = Axis::new(rect, 12., 14.003_241_99);
        assert_eq!(axis.step, 1);
        assert!(axis.x(heavy) > axis.x(13.));
        assert!((axis.x(14.) - axis.x(13.) - (axis.x(13.) - axis.x(12.))).abs() < 0.001);
        let single = Axis::new(rect, heavy, heavy);
        assert_eq!(single.x(heavy), single.plot.center_x());
    }

    #[test]
    fn chlorine_cutoff_keeps_both_large_signals_and_all_minor_sticks() {
        use reshiki_chemistry::{AtomFacts, isotopes};
        let atom = |atomic_number| AtomFacts {
            atomic_number,
            isotope: 0,
            charge: 0,
            hydrogens: 0,
            radical_electrons: 0,
        };
        for chlorine in [2, 3] {
            let mut atoms = vec![atom(6); 6];
            atoms[0].hydrogens = 5 - chlorine;
            atoms.extend((0..chlorine).map(|_| atom(17)));
            let peaks = isotopes::envelope(&atoms).unwrap();
            let rect = Rectangle::new(Point::ORIGIN, Size::new(244., 148.));
            let axis = Axis::new(rect, peaks[0].mass, peaks.last().unwrap().mass);
            let major = labels(&axis, &peaks, rect, 50);
            assert_eq!(major.len(), 2);
            assert_eq!(major[0].1, format!("{:.3}", peaks[0].mass));
            assert_eq!(major[1].1, format!("{:.3}", peaks[2].mass));
            assert_eq!(major[0].2, "100%");
            assert!(!major[0].0.intersects(&major[1].0));
            assert_eq!(labels(&axis, &peaks, rect, 100).len(), 1);
            for peak in &peaks {
                let stick = axis.stick(peak);
                assert!(stick.height >= 1.);
                assert!((stick.center_x() - axis.x(peak.mass)).abs() < 0.001);
                assert!(major.iter().all(|(r, _, _)| !r.intersects(&stick)));
            }
        }
    }

    #[test]
    fn compact_ticks_and_major_labels_do_not_overlap_at_the_cutoff() {
        let rect = Rectangle::new(Point::ORIGIN, Size::new(138., 124.));
        let peaks: Vec<_> = [100., 50., 49.99, 5., 1., 0.2, 0.1]
            .into_iter()
            .enumerate()
            .map(|(i, relative)| Peak {
                offset: i as i32,
                mass: 178.9 + i as f64,
                relative,
            })
            .collect();
        let axis = Axis::new(rect, 178.9, 184.9);
        let spacing = axis.pixels_per_da * axis.step as f64;
        let rows = if axis.stagger { 2. } else { 1. };
        for tick in axis.ticks.clone().step_by(axis.step) {
            assert!(spacing * rows > f64::from(crate::app::text_width(&tick.to_string(), 9.)));
        }
        let labelled = labels(&axis, &peaks, rect, 50);
        assert_eq!(labelled.len(), 1);
        assert_eq!(labelled[0].2, "100%");
        let wide = Rectangle::new(Point::ORIGIN, Size::new(244., 148.));
        let spread = Axis::new(wide, 178.9, 180.9);
        let labelled = labels(&spread, &peaks[..3], wide, 50);
        assert_eq!(labelled.len(), 2);
        assert_eq!(labelled[1].2, "50.0%");
    }
}
