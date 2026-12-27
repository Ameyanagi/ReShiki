//! A linear mass scale shared by compact cards and the molecular inspector.
use super::{
    layered::{Frame, FrameKey, RetainedGeometry},
    overlay::ACCENT,
};
use iced::{
    Color, Event, Font, Point, Rectangle, Renderer, Size, Theme, alignment, mouse,
    widget::canvas::{self, LineCap, Path, Stroke, Text},
};
use reshiki_chemistry::{
    AtomFacts,
    isotopes::{self, Ion, Peak},
    properties,
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};

const TEXT: Color = Color::from_rgb8(26, 38, 51);
const MUTED: Color = Color::from_rgb8(80, 96, 110);

#[derive(Clone, Copy)]
struct Style {
    header: f32,
    left: f32,
    font: f32,
    percentages: &'static [(f32, &'static str)],
}

const CARD: Style = Style {
    header: 45.,
    left: 34.,
    font: 9.,
    percentages: &[(1., "100%"), (0., "0")],
};

const INSPECTOR: Style = Style {
    header: 0.,
    left: 39.,
    font: 11.,
    percentages: &[(1., "100%"), (0.5, "50%"), (0., "0")],
};

fn centered(content: impl Into<String>, position: Point, size: f32, color: Color) -> Text {
    Text {
        content: content.into(),
        position,
        size: size.into(),
        color,
        align_x: alignment::Horizontal::Center.into(),
        align_y: alignment::Vertical::Center,
        ..Default::default()
    }
}

/// The mass, plotted peaks and units always describe the same composition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Signal {
    pub ion: Ion,
    pub mass: f64,
    pub peaks: Arc<[Peak]>,
}

impl Signal {
    pub fn measure(ion: Ion, atoms: &[AtomFacts], drawn_mass: f64) -> Result<Self, String> {
        let adjusted;
        let (atoms, mass) = if ion == Ion::AsDrawn {
            (atoms, drawn_mass)
        } else {
            // The presets produce singly charged ions of neutral inputs.
            // Use the new atom counts for abundances as well as the m/z.
            adjusted = ion.apply(atoms)?;
            let mass = properties(&adjusted)?.exact_mass;
            (adjusted.as_slice(), mass)
        };
        Ok(Self {
            ion,
            mass,
            peaks: isotopes::envelope(atoms)?.into(),
        })
    }

    pub fn column(&self) -> &'static str {
        if self.ion == Ion::AsDrawn {
            "Mass (Da)"
        } else {
            "m/z"
        }
    }

    /// The table uses the base peak as M. Keep the chemistry offsets intact
    /// so a missing nominal peak still leaves a gap in the displayed series.
    pub fn labelled_peaks(&self) -> impl Iterator<Item = (&Peak, String)> {
        let base = self
            .peaks
            .iter()
            .min_by(|a, b| b.relative.total_cmp(&a.relative))
            .map_or(0, |peak| peak.offset);
        self.peaks.iter().map(move |peak| {
            let label = match peak.offset - base {
                0 => "M".into(),
                delta if delta < 0 => format!("M−{}", -delta),
                delta => format!("M+{delta}"),
            };
            (peak, label)
        })
    }

    pub fn value(&self, mass: f64) -> String {
        if self.ion == Ion::AsDrawn {
            format!("{mass:.6} Da")
        } else {
            format!("m/z {mass:.6}")
        }
    }
}

pub(crate) struct Plot {
    pub(crate) signal: Signal,
    pub(crate) threshold: u8,
}

#[derive(Default)]
pub(crate) struct PlotState {
    chart: RefCell<Option<Chart>>,
    hovered: Cell<Option<usize>>,
    #[cfg(test)]
    builds: Cell<usize>,
}

struct Chart {
    size: Size,
    ion: Ion,
    peaks: Arc<[Peak]>,
    threshold: u8,
    fonts: usize,
    axis: Axis,
    layers: Option<Layers>,
}

struct Layers {
    key: FrameKey,
    sticks: Vec<RetainedGeometry>,
    labels: Vec<RetainedGeometry>,
}

impl Plot {
    fn chart<'a>(&self, cached: &'a mut Option<Chart>, size: Size) -> Option<&'a mut Chart> {
        let signal = &self.signal;
        let fonts = reshiki::style::font_generation();
        if cached.as_ref().is_some_and(|c| {
            c.size != size
                || c.ion != signal.ion
                || !Arc::ptr_eq(&c.peaks, &signal.peaks)
                || c.threshold != self.threshold
                || c.fonts != fonts
        }) {
            *cached = None;
        }
        let (first, last) = (signal.peaks.first()?, signal.peaks.last()?);
        Some(cached.get_or_insert_with(|| {
            let mut style = INSPECTOR;
            if signal.ion != Ion::AsDrawn {
                style.header = 19.;
            }
            Chart {
                size,
                ion: signal.ion,
                peaks: Arc::clone(&signal.peaks),
                threshold: self.threshold,
                fonts,
                axis: Axis::new(Rectangle::with_size(size), first.mass, last.mass, style),
                layers: None,
            }
        }))
    }
}

impl<M> canvas::Program<M> for Plot {
    type State = PlotState;

    fn update(
        &self,
        state: &mut PlotState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<M>> {
        // The enclosing scroller translates the cursor, not the raw event.
        let hovered = match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                cursor.position_in(bounds).and_then(|p| {
                    let chart = self.chart(state.chart.get_mut(), bounds.size())?;
                    chart
                        .axis
                        .hovered(&chart.peaks, Rectangle::with_size(bounds.size()), p)
                })
            }
            Event::Mouse(mouse::Event::CursorLeft) => None,
            _ => return None,
        };
        (state.hovered.replace(hovered) != hovered).then(canvas::Action::request_redraw)
    }

    fn draw(
        &self,
        state: &PlotState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use iced::advanced::graphics::cache::{Cached, Group};
        let rect = Rectangle::with_size(bounds.size());
        let layer = || Frame::new(renderer, rect.size()).with_theme(theme);
        let mut frame = layer();
        let mut cached = state.chart.borrow_mut();
        let Some(chart) = self.chart(&mut cached, rect.size()) else {
            state.hovered.set(None);
            return frame.finish();
        };
        let axis = &chart.axis;
        let key = frame.key();
        if chart.layers.as_ref().is_some_and(|l| l.key != key) {
            chart.layers = None;
        }
        let layers = chart.layers.get_or_insert_with(|| {
            #[cfg(test)]
            state.builds.set(state.builds.get() + 1);
            let retain = |frame: Frame<'_>| {
                frame
                    .finish()
                    .into_iter()
                    .map(|geometry| geometry.cache(Group::unique(), None))
                    .collect()
            };
            let mut sticks = layer();
            if chart.ion != Ion::AsDrawn {
                sticks.fill_text(ion_label(
                    chart.ion,
                    Point::new(rect.width - 3., axis.style.header / 2.),
                    ACCENT,
                ));
            }
            draw_sticks(&mut sticks, axis, &chart.peaks, ACCENT);
            let mut labels = layer();
            draw_labels(&mut labels, axis, &chart.peaks, rect, chart.threshold);
            Layers {
                key,
                sticks: retain(sticks),
                labels: retain(labels),
            }
        });
        frame.retained(&layers.sticks, iced::Vector::ZERO);
        // Scrolling and resizing can change the hit without a mouse event.
        let hovered = cursor
            .position_in(bounds)
            .and_then(|p| axis.hovered(&chart.peaks, rect, p));
        state.hovered.set(hovered);
        if let Some(peak) = hovered.and_then(|index| chart.peaks.get(index)) {
            draw_readout(&mut frame, axis, &self.signal, rect, ACCENT, peak);
        } else {
            frame.retained(&layers.labels, iced::Vector::ZERO);
        }
        frame.finish()
    }
}

struct Axis {
    style: Style,
    plot: Rectangle,
    origin: f64,
    pixels_per_da: f64,
    step: usize,
    stagger: bool,
    ticks: std::ops::RangeInclusive<i32>,
}

impl Axis {
    fn new(rect: Rectangle, first: f64, last: f64, style: Style) -> Self {
        let width = (rect.width - (style.left + 10.)).max(1.);
        // Leave air beyond the outer sticks. Keep a single isotope centred.
        let padding = (2. - (last - first) / 2.).max(1.);
        let origin = first - padding;
        let end = last + padding;
        let pixels_per_da = f64::from(width) / (end - origin);
        let label_width = f64::from(crate::app::text_width(&format!("{end:.0}"), style.font) + 4.);
        // Each long tick must clear the neighbouring first-row labels.
        let step = [1, 2, 5, 10, 20, 50, 100]
            .into_iter()
            .find(|&s| pixels_per_da * s as f64 >= label_width / 2. + 1.)
            .unwrap_or(100);
        let stagger = pixels_per_da * (step as f64) < label_width;
        let margin = label_width / (2. * pixels_per_da);
        let start = ((origin + margin).max(0.) / step as f64).ceil() as i32 * step as i32;
        let ticks = start..=(end - margin).floor() as i32;
        // Two lines for the tallest peak, plus one or two rows of ticks.
        let row = style.font + 2.;
        let top = rect.y + (style.header + 2. * row + 6.);
        let base = rect.y + rect.height - (8. + if stagger { 2. * row } else { row });
        let plot = Rectangle::new(
            Point::new(rect.x + style.left, top),
            Size::new(width, base - top),
        );
        Self {
            style,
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

    fn hovered(&self, peaks: &[Peak], rect: Rectangle, p: Point) -> Option<usize> {
        if !rect.contains(p) || p.y <= rect.y + self.style.header {
            return None;
        }
        let distance = |peak: &Peak| (self.x(peak.mass) - p.x).abs();
        peaks
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
            .filter(|(_, peak)| distance(peak) <= 9.)
            .map(|(index, _)| index)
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

/// Keep a peak's mass and intensity together above its stick. A wide font
/// can put two labels a few pixels into each other, so try the nearest free
/// edge while keeping the stick under the middle two thirds of its label.
pub(crate) fn peak_label_bounds(
    top_center: Point,
    size: Size,
    left: f32,
    right: f32,
    occupied: &[Rectangle],
) -> Option<Rectangle> {
    let centered = top_center.x - size.width / 2.;
    let last = right - size.width;
    if last < left {
        return None;
    }
    std::iter::once(centered)
        .chain(
            occupied
                .iter()
                .flat_map(|r| [r.x + r.width, r.x - size.width]),
        )
        .map(|x| Rectangle::new(Point::new(x.clamp(left, last), top_center.y), size))
        .filter(|bounds| {
            (bounds.center_x() - top_center.x).abs() <= size.width / 3.
                && !occupied.iter().any(|r| bounds.intersects(r))
        })
        .min_by(|a, b| (a.x - centered).abs().total_cmp(&(b.x - centered).abs()))
}

// Reserve both lines together, starting with the strongest signals. Include
// neighbouring sticks and the y-axis numbers in the collision check.
fn labels(
    axis: &Axis,
    peaks: &[Peak],
    rect: Rectangle,
    threshold: u8,
) -> Vec<(Rectangle, String, String)> {
    let font = axis.style.font;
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
        let width = crate::app::text_width(&mass, font + 0.5)
            .max(crate::app::text_width(&intensity, font))
            + 3.;
        let stick = axis.stick(peak);
        let height = 2. * (font + 2.);
        if let Some(bounds) = peak_label_bounds(
            Point::new(stick.center_x(), stick.y - height - 2.),
            Size::new(width, height),
            axis.plot.x + 1.,
            rect.x + rect.width - 3.,
            &occupied,
        ) && bounds.is_within(&rect)
        {
            occupied.push(bounds);
            result.push((bounds, mass, intensity));
        }
    }
    result
}

pub(super) fn ion_label(ion: Ion, position: Point, color: Color) -> Text {
    Text {
        font: Font {
            weight: iced::font::Weight::Bold,
            ..Font::DEFAULT
        },
        align_x: alignment::Horizontal::Right.into(),
        ..centered(ion.to_string(), position, 14., color)
    }
}

/// Narrow cards stack the two measurements below the formula and adduct.
pub(super) fn ion_row(ion: Ion, width: f32) -> f32 {
    if ion != Ion::AsDrawn && width < 210. {
        16.
    } else {
        0.
    }
}

pub(super) fn envelope(
    frame: &mut Frame<'_>,
    signal: &Signal,
    rect: Rectangle,
    color: Color,
    cursor: Option<Point>,
    threshold: u8,
) {
    let style = Style {
        header: CARD.header + ion_row(signal.ion, rect.width),
        ..CARD
    };
    let peaks = &*signal.peaks;
    let (Some(first), Some(last)) = (peaks.first(), peaks.last()) else {
        return;
    };
    let axis = Axis::new(rect, first.mass, last.mass, style);
    draw_sticks(frame, &axis, peaks, color);
    if let Some(peak) = cursor
        .and_then(|p| axis.hovered(peaks, rect, p))
        .and_then(|i| peaks.get(i))
    {
        draw_readout(frame, &axis, signal, rect, color, peak);
    } else {
        draw_labels(frame, &axis, peaks, rect, threshold);
    }
}

fn draw_sticks(frame: &mut Frame<'_>, axis: &Axis, peaks: &[Peak], color: Color) {
    let style = axis.style;
    let font = style.font;
    let plot = axis.plot;
    let base = plot.y + plot.height;
    let line = |frame: &mut Frame<'_>, a, b| {
        frame.stroke(
            &Path::line(a, b),
            Stroke::default()
                .with_color(MUTED)
                .with_width(0.9)
                .with_line_cap(LineCap::Round),
        )
    };
    line(frame, plot.position(), Point::new(plot.x, base));
    line(
        frame,
        Point::new(plot.x, base),
        Point::new(plot.x + plot.width, base),
    );
    for &(fraction, label) in style.percentages {
        let y = base - fraction * plot.height;
        line(frame, Point::new(plot.x - 3., y), Point::new(plot.x, y));
        let x = plot.x - 6. - crate::app::text_width(label, font) / 2.;
        frame.fill_text(centered(label, Point::new(x, y), font, MUTED));
    }
    for (i, tick) in axis.ticks.clone().step_by(axis.step).enumerate() {
        let x = axis.x(f64::from(tick));
        let drop = if axis.stagger && i % 2 == 1 {
            font + 2.
        } else {
            0.
        };
        line(frame, Point::new(x, base), Point::new(x, base + 3. + drop));
        frame.fill_text(centered(
            tick.to_string(),
            Point::new(x, base + (font + 1.) + drop),
            font,
            TEXT,
        ));
    }
    for peak in peaks {
        let stick = axis.stick(peak);
        frame.fill_rectangle(stick.position(), stick.size(), color);
    }
}

fn draw_readout(
    frame: &mut Frame<'_>,
    axis: &Axis,
    signal: &Signal,
    rect: Rectangle,
    color: Color,
    peak: &Peak,
) {
    let style = axis.style;
    let font = style.font;
    let info = format!("{}   {:.3}%", signal.value(peak.mass), peak.relative);
    frame.fill_text(centered(
        info,
        Point::new(rect.center_x(), rect.y + (style.header + font + 3.)),
        font + 1.,
        TEXT,
    ));
    let stick = axis.stick(peak);
    frame.fill(
        &Path::circle(Point::new(stick.center_x(), stick.y), 3.),
        color,
    );
}

fn draw_labels(frame: &mut Frame<'_>, axis: &Axis, peaks: &[Peak], rect: Rectangle, threshold: u8) {
    let font = axis.style.font;
    for (bounds, mass, intensity) in labels(axis, peaks, rect, threshold) {
        frame.fill_text(centered(
            mass,
            Point::new(bounds.center_x(), bounds.y + bounds.height * 0.25),
            font + 0.5,
            TEXT,
        ));
        frame.fill_text(centered(
            intensity,
            Point::new(bounds.center_x(), bounds.y + bounds.height * 0.75),
            font,
            MUTED,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_names_follow_the_base_peak_of_each_ion_and_skip_missing_bins() {
        let atom = |atomic_number| AtomFacts {
            atomic_number,
            isotope: 0,
            charge: 0,
            hydrogens: 0,
            radical_electrons: 0,
        };
        let mut atoms = vec![atom(6); 12];
        for carbon in &mut atoms[..5] {
            carbon.hydrogens = 1;
        }
        atoms.extend([atom(17); 5]);
        let mass = properties(&atoms).unwrap().exact_mass;
        for ion in Ion::ALL {
            let signal = Signal::measure(ion, &atoms, mass).unwrap();
            let rows: Vec<_> = signal.labelled_peaks().collect();
            assert_eq!(rows[0].1, "M−2");
            assert_eq!(rows[1].1, "M−1");
            assert_eq!(rows[2].1, "M");
            assert_eq!(rows[2].0.relative, 100.);
            assert_eq!(rows[3].1, "M+1");
            assert_eq!(rows[0].0.mass, signal.mass);
            if ion == Ion::AsDrawn {
                assert_eq!(signal.value(rows[2].0.mass), "325.880485 Da");
            }
        }
        let bromine = [atom(35); 2];
        let mass = properties(&bromine).unwrap().exact_mass;
        let br2 = Signal::measure(Ion::AsDrawn, &bromine, mass).unwrap();
        let names: Vec<_> = br2.labelled_peaks().map(|(_, name)| name).collect();
        assert_eq!(names, ["M−2", "M", "M+2"]);
    }

    #[test]
    fn axis_uses_mass_defects_and_centres_a_single_isotope() {
        let rect = Rectangle::new(Point::new(50., 10.), Size::new(188., 148.));
        let heavy = 13.003_354_84;
        let axis = Axis::new(rect, 12., 14.003_241_99, CARD);
        assert_eq!(axis.step, 1);
        assert!(axis.x(heavy) > axis.x(13.));
        assert!((axis.x(14.) - axis.x(13.) - (axis.x(13.) - axis.x(12.))).abs() < 0.001);
        let single = Axis::new(rect, heavy, heavy, CARD);
        assert_eq!(single.x(heavy), single.plot.center_x());
    }

    #[test]
    fn wide_mass_labels_clear_their_neighbour_without_moving_to_another_peak() {
        let size = Size::new(42., 22.);
        let first = Rectangle::new(Point::new(35., 49.), size);
        let place = |x| peak_label_bounds(Point::new(x, 51.), size, 35., 241., &[first]);
        let second = place(94.).unwrap();
        assert_eq!(second.x, first.x + first.width);
        assert!(!first.intersects(&second));
        assert!(place(74.).is_none());
        assert_eq!(place(110.).unwrap().center_x(), 110.);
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
            let axis = Axis::new(rect, peaks[0].mass, peaks.last().unwrap().mass, CARD);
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
    fn inspector_uses_the_card_header_space_and_clears_the_axes_at_each_width() {
        let peaks: Vec<_> = [100., 6., 75., 4., 22., 1., 0.2]
            .into_iter()
            .enumerate()
            .map(|(i, relative)| Peak {
                offset: i as i32,
                mass: 144.961 + i as f64,
                relative,
            })
            .collect();
        for width in [210., 275., 550.] {
            let rect = Rectangle::with_size(Size::new(width, 176.));
            let axis = Axis::new(rect, peaks[0].mass, peaks[6].mass, INSPECTOR);
            let major = labels(&axis, &peaks, rect, 50);
            assert_eq!(major.len(), 2);
            assert!(major[0].0.y < CARD.header);
            assert!(axis.plot.height >= 110.);
            assert_eq!(axis.step, 1);
            assert!(!major[0].0.intersects(&major[1].0));
            for (bounds, _, _) in major {
                assert!(bounds.is_within(&rect));
                assert!(bounds.x > axis.plot.x);
                assert!(peaks.iter().all(|p| !bounds.intersects(&axis.stick(p))));
            }
            let spacing = axis.pixels_per_da * if axis.stagger { 2. } else { 1. };
            for tick in axis.ticks.clone() {
                assert!(
                    spacing > f64::from(crate::app::text_width(&tick.to_string(), INSPECTOR.font))
                );
            }
        }
    }

    #[tokio::test]
    #[ignore = "Opt-in isotope plot renderer and cache regression"]
    async fn isotope_layers_follow_the_signal_and_style_but_survive_hover() {
        use iced::advanced::{
            Renderer as _, graphics::geometry::Renderer as _, renderer::Headless,
        };
        let mut renderer =
            <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
                .await
                .unwrap();
        let mut plot = Plot {
            signal: Signal {
                ion: Ion::AsDrawn,
                mass: 100.,
                peaks: Arc::from([
                    Peak {
                        offset: 0,
                        mass: 100.,
                        relative: 100.,
                    },
                    Peak {
                        offset: 2,
                        mass: 102.,
                        relative: 35.,
                    },
                ]),
            },
            threshold: 5,
        };
        let state = PlotState::default();
        let mut render = |plot: &Plot, width: u32, theme: Theme, hover: bool| {
            let bounds = Rectangle::with_size(Size::new(width as f32, 176.));
            let cursor = if hover {
                let axis = Axis::new(bounds, 100., 102., INSPECTOR);
                mouse::Cursor::Available(Point::new(axis.x(100.), 80.))
            } else {
                mouse::Cursor::Unavailable
            };
            renderer.reset(bounds);
            for g in
                <Plot as canvas::Program<()>>::draw(plot, &state, &renderer, &theme, bounds, cursor)
            {
                renderer.draw_geometry(g);
            }
            Headless::screenshot(&mut renderer, Size::new(width, 176), 1., Color::WHITE)
        };
        let first = render(&plot, 276, Theme::Light, false);
        assert_ne!(first, render(&plot, 276, Theme::Light, true));
        assert_eq!(first, render(&plot, 276, Theme::Light, false));
        assert_eq!(state.builds.get(), 1);
        render(&plot, 276, Theme::Dark, false);
        let wide = render(&plot, 370, Theme::Dark, false);
        assert_eq!(state.builds.get(), 3);
        plot.threshold = 60;
        let high = render(&plot, 370, Theme::Dark, false);
        assert_ne!(wide, high);
        plot.signal.ion = Ion::Protonated;
        let ion = render(&plot, 370, Theme::Dark, false);
        assert_ne!(high, ion);
        plot.signal.peaks = plot.signal.peaks[..1].into();
        assert_ne!(ion, render(&plot, 370, Theme::Dark, false));
        assert_eq!(state.builds.get(), 6);
    }

    #[test]
    fn inspector_hover_redraws_only_for_a_new_peak_or_exit() {
        let plot = Plot {
            signal: Signal {
                ion: Ion::AsDrawn,
                mass: 100.,
                peaks: Arc::from([
                    Peak {
                        offset: 0,
                        mass: 100.,
                        relative: 100.,
                    },
                    Peak {
                        offset: 2,
                        mass: 102.,
                        relative: 35.,
                    },
                ]),
            },
            threshold: 50,
        };
        let bounds = Rectangle::new(Point::new(37., 82.), Size::new(275., 176.));
        let axis = Axis::new(Rectangle::with_size(bounds.size()), 100., 102., INSPECTOR);
        let over = |mass, dx| {
            mouse::Cursor::Available(Point::new(bounds.x + axis.x(mass) + dx, bounds.center_y()))
        };
        let mut state = Default::default();
        let mut redraw = |cursor| {
            // The raw event position can be outside a scrolled inspector.
            let event = Event::Mouse(mouse::Event::CursorMoved {
                position: Point::ORIGIN,
            });
            <Plot as canvas::Program<()>>::update(&plot, &mut state, &event, bounds, cursor)
                .is_some()
        };
        assert!(!redraw(mouse::Cursor::Unavailable));
        assert!(redraw(over(100., 0.)));
        assert!(!redraw(over(100., 5.)));
        assert!(redraw(over(102., 0.)));
        assert!(redraw(over(101., 0.)));
        assert!(!redraw(over(101., 4.)));
        assert!(redraw(over(102., 0.)));
        assert!(redraw(mouse::Cursor::Unavailable));
        assert!(!redraw(mouse::Cursor::Unavailable));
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
        let axis = Axis::new(rect, 178.9, 184.9, CARD);
        let spacing = axis.pixels_per_da * axis.step as f64;
        let rows = if axis.stagger { 2. } else { 1. };
        for tick in axis.ticks.clone().step_by(axis.step) {
            assert!(spacing * rows > f64::from(crate::app::text_width(&tick.to_string(), 9.)));
        }
        let labelled = labels(&axis, &peaks, rect, 50);
        assert_eq!(labelled.len(), 1);
        assert_eq!(labelled[0].2, "100%");
        let wide = Rectangle::new(Point::ORIGIN, Size::new(244., 148.));
        let spread = Axis::new(wide, 178.9, 180.9, CARD);
        let labelled = labels(&spread, &peaks[..3], wide, 50);
        assert_eq!(labelled.len(), 2);
        assert_eq!(labelled[1].2, "50.0%");
    }
}
