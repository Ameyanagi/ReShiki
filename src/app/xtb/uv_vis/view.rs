//! The UV-Vis tab's widgets: the chart with ε on the left axis and
//! oscillator strength on the right, its controls and the chosen state's
//! orbital pairs; and the Properties card of a placed figure.
use super::super::SpectrumSource;
use super::plot::tick_text;
use super::{Action, Chart, FigureEdit, Link};
use crate::app::widgets::{
    BandWidth, Fit, NumberField, PlotCache, Segment, SpectrumEditor, segmented,
};
use crate::app::workspace::{accessible_command, hover_hint, section};
use crate::app::xtb::palette::Shown;
use crate::app::xtb::tone::{Tone, line};
use crate::app::{App, Message};
use iced::widget::{Column, canvas, column, container, row, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};
use reshiki::graphics::LineShape;
use reshiki::qcdata::{CalcResult, Settings};
use std::rc::Rc;
use std::sync::Arc;

const CHART_HEIGHT: f32 = 190.;
const DOCK_CHART_HEIGHT: f32 = 140.;
const CHART_WIDTH: f32 = 520.;
const CONTROLS_WIDTH: f32 = 280.;
/// From this width the dock keeps the chart, the chosen state, the
/// list and the controls in one row. Narrower, the chosen state stays beside
/// the chart and the list and controls go below, so nothing is squeezed.
const DOCK_ROW_MIN_WIDTH: f32 = 1400.;
/// The dock's padding and scroll bar, left and right.
const DOCK_MARGIN: f32 = 48.;
const GAP: f32 = 18.;
/// The inspector page's padding, left and right.
const INSPECTOR_MARGIN: f32 = 24.;
const FONT_SIZE: f32 = 10.;
/// A stick within this many pixels of the pointer is hovered or picked.
const PICK_PX: f32 = 8.;

impl App {
    pub(in crate::app::xtb) fn xtb_uv_vis_stacks_in_dock(&self) -> bool {
        self.canvas_column_width() < DOCK_ROW_MIN_WIDTH
    }

    pub(in crate::app::xtb) fn xtb_uv_vis<'a>(
        &'a self,
        shown: &Shown<'a>,
        inspector: bool,
    ) -> Element<'a, Message> {
        let result = &shown.stored.result;
        let chart = self.xtb_uv_chart(result);
        let settings = &self.tab.xtb.uv_vis;
        let selected = settings
            .selected
            .filter(|&i| i < result.excited_states.len());
        let plot = |height| {
            let description = "Sticks show oscillator strength (right axis). The curve shows molar absorptivity (left axis).";
            hover_hint(
                reshiki::accessibility::image(
                    "xtb-uv-plot",
                    description,
                    canvas(ChartView {
                        chart: Arc::clone(&chart),
                        selected,
                    })
                    .width(Length::Fill)
                    .height(height),
                ),
                description,
                iced::widget::tooltip::Position::Top,
            )
        };
        let controls = self.xtb_uv_controls(&chart);
        let dock = self.canvas_column_width();
        let one_row = !inspector && !self.xtb_uv_vis_stacks_in_dock();
        // The width the chosen state's panel gets, as the layout below gives it.
        let panel = if inspector {
            self.inspector_width() - INSPECTOR_MARGIN
        } else if one_row {
            let free = dock - DOCK_MARGIN - CONTROLS_WIDTH - 3. * GAP;
            (free - (free * 5. / 11.).min(CHART_WIDTH)) / 2.
        } else {
            (dock - DOCK_MARGIN - GAP) / 2.
        };
        let (chosen, list) = self.xtb_uv_panel(
            result,
            &chart,
            selected,
            self.xtb_uv_shape_hint(result),
            panel,
        );
        if inspector {
            column![plot(CHART_HEIGHT), controls, chosen, list]
                .spacing(8)
                .into()
        } else if one_row {
            row![
                container(plot(DOCK_CHART_HEIGHT))
                    .width(Length::FillPortion(5))
                    .max_width(CHART_WIDTH),
                container(chosen).width(Length::FillPortion(3)),
                container(list).width(Length::FillPortion(3)),
                container(controls).width(CONTROLS_WIDTH),
            ]
            .spacing(GAP)
            .align_y(Alignment::Start)
            .into()
        } else {
            column![
                row![
                    container(plot(DOCK_CHART_HEIGHT)).width(Length::FillPortion(1)),
                    container(chosen).width(Length::FillPortion(1)),
                ]
                .spacing(GAP)
                .align_y(Alignment::Start),
                row![
                    container(list).width(Length::Fill),
                    container(controls).width(CONTROLS_WIDTH),
                ]
                .spacing(GAP)
                .align_y(Alignment::Start),
            ]
            .spacing(8)
            .into()
        }
    }

    fn xtb_uv_controls(&self, chart: &Chart) -> Element<'_, Message> {
        let settings = &self.tab.xtb.uv_vis;
        let toggle = |id: &'static str, name: &'static str, active: bool, action| {
            Segment::new(id, name, active, Some(Message::from(action)))
        };
        let axis = segmented(
            [
                toggle("xtb-uv-nm", "nm", !settings.energy, Action::Energy(false)),
                toggle("xtb-uv-ev", "eV", settings.energy, Action::Energy(true)),
            ],
            Fit::Compact,
        );
        let field = |name, value: &str, fitted: f64, on: fn(String) -> Action| NumberField {
            name,
            value: value.into(),
            placeholder: format!("{fitted:.0}"),
            on: Rc::new(move |value| on(value).into()),
        };
        let editor = SpectrumEditor {
            id: "xtb-uv",
            lorentzian: settings.shape == LineShape::Lorentzian,
            shape: Rc::new(|lorentzian| Action::Shape(line_shape(lorentzian)).into()),
            range: [
                field(
                    "From wavelength (nm), blank fits the transitions",
                    &settings.from,
                    chart.figure.from_nm,
                    Action::From,
                ),
                field(
                    "To wavelength (nm), blank fits the transitions",
                    &settings.to,
                    chart.figure.to_nm,
                    Action::To,
                ),
            ],
            unit: "nm",
            width: width(settings.width),
            on_width: Rc::new(|v| Action::Width(v).into()),
            scale: None,
            errors: chart.range_error.into_iter().map(String::from).collect(),
        };
        let enabled = !chart.figure.bands.is_empty() && chart.range_error.is_none();
        let command = |id: &'static str, name: &'static str, label: &'static str, action| {
            accessible_command(id, name, label)
                .padding([2, 6])
                .on_press_maybe(enabled.then(|| Message::from(action)))
        };
        let mut controls = column![axis, editor.view()].spacing(6);
        if chart.off_plot > 0 {
            let states = if chart.off_plot == 1 {
                "state"
            } else {
                "states"
            };
            controls = controls.push(line(
                format!(
                    "{} {states} outside the plotted range · listed in Copy",
                    chart.off_plot
                ),
                Tone::Warning,
            ));
        }
        controls
            .push(
                row![
                    command(
                        "xtb-uv-copy",
                        "Copy the plot and its table",
                        "Copy",
                        Action::Copy
                    ),
                    crate::app::widgets::place_button(
                        "xtb-uv-place",
                        "Place UV–vis spectrum",
                        "Place UV–vis spectrum"
                    )
                    .on_press_maybe(enabled.then(|| Action::Place.into())),
                ]
                .spacing(4),
            )
            .push(
                row![text("Export").size(12)]
                    .extend(
                        [
                            ("svg", "SVG"),
                            ("png", "PNG"),
                            ("pdf", "PDF"),
                            ("csv", "CSV"),
                        ]
                        .map(|(format, label)| {
                            accessible_command(
                                format!("xtb-uv-export-{format}"),
                                format!("Export {label}…"),
                                format!("{label}…"),
                            )
                            .padding([4, 6])
                            .on_press_maybe(enabled.then(|| Action::Export(format).into()))
                            .into()
                        }),
                    )
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .wrap()
                    .vertical_spacing(4),
            )
            .into()
    }

    /// The selected placed figure's link, axis, band shape and range.
    pub(in crate::app) fn uv_figure_card(&self) -> Option<Element<'_, Message>> {
        let (id, figure, _) = self.selected_uv_figure()?;
        let edit = move |edit| -> Message { Action::Figure(id, edit).into() };
        let mut link = Column::new().spacing(4);
        match super::link(&self.tab.doc, figure, &self.tab.xtb.uv_vis.keys) {
            Link::Current(warning, total) => {
                link = link.push(text("Linked to the calculation").size(11));
                if let Some(warning) = warning {
                    link = link.push(line(warning, Tone::Warning));
                }
                if let Some(total) = total {
                    link = link.push(line(super::kept_text(total), Tone::Warning));
                }
            }
            Link::Outdated(why, newer) => {
                link = link.push(
                    row![
                        text(why).size(11).width(Length::Fill),
                        accessible_command(
                            "uv-figure-update",
                            "Update from the calculation",
                            "Update"
                        )
                        .padding([3, 8])
                        .on_press_maybe(newer.map(|_| edit(FigureEdit::Update))),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                );
            }
        }
        let (from, to) = self.uv_card_fields(id, figure);
        let error = super::card_range(&from, &to).err();
        let field = |name, value, make: fn(String) -> FigureEdit| NumberField {
            name,
            value,
            placeholder: String::new(),
            on: Rc::new(move |v| edit(make(v))),
        };
        let editor = SpectrumEditor {
            id: "uv-figure",
            lorentzian: figure.shape == LineShape::Lorentzian,
            shape: Rc::new(move |lorentzian| edit(FigureEdit::Shape(line_shape(lorentzian)))),
            range: [
                field("From wavelength (nm)", from, FigureEdit::From),
                field("To wavelength (nm)", to, FigureEdit::To),
            ],
            unit: "nm",
            width: width(figure.width_ev as f32),
            on_width: Rc::new(move |v| edit(FigureEdit::Width(v))),
            scale: None,
            errors: error.into_iter().map(String::from).collect(),
        };
        let axis = segmented(
            [(false, "uv-figure-nm", "nm"), (true, "uv-figure-ev", "eV")].map(
                |(energy, key, name)| {
                    Segment::new(
                        key,
                        name,
                        figure.energy_axis == energy,
                        Some(edit(FigureEdit::Energy(energy))),
                    )
                },
            ),
            Fit::Compact,
        );
        Some(
            column![
                section("UV-Vis spectrum"),
                link,
                axis,
                editor.view(),
                row![
                    accessible_command(
                        "uv-figure-fit",
                        "Fit the range to the transitions",
                        "Fit range"
                    )
                    .padding([3, 8])
                    .on_press_maybe((!figure.auto_range).then(|| edit(FigureEdit::Fit))),
                    accessible_command(
                        "uv-figure-from-file",
                        "Update from a Gaussian or ORCA output",
                        "Update from file…"
                    )
                    .padding([3, 8])
                    .on_press(Action::UpdateFromFile(id).into()),
                ]
                .spacing(6)
                .wrap()
                .vertical_spacing(4),
            ]
            .spacing(8)
            .into(),
        )
    }
}

/// The shape the editor's Lorentzian choice names.
fn line_shape(lorentzian: bool) -> LineShape {
    if lorentzian {
        LineShape::Lorentzian
    } else {
        LineShape::Gaussian
    }
}

/// The half-width slider, in eV, in the tab and a placed figure alike.
fn width(ev: f32) -> BandWidth {
    BandWidth {
        name: "Width",
        value: ev,
        range: 0.1..=1.0,
        step: 0.05,
        shown: format!("{ev:.2} eV"),
    }
}

/// One line naming the file that adds orbital shapes for this program.
pub(super) fn shape_hint(result: &CalcResult) -> &'static str {
    let program = result.provenance.program.to_ascii_lowercase();
    if program.contains("gaussian") {
        "For orbital pictures, put the .fchk file next to the .log and open it again."
    } else if program.contains("orca") {
        "For orbital pictures, put the .molden file next to the .out and open it again."
    } else if matches!(result.settings, Settings::Xtb(_)) {
        "This result has no orbital shapes."
    } else {
        "For orbital pictures, put the .molden or .fchk file next to the output and open it again."
    }
}

/// The chart: ε curve on the left axis, f sticks on the right, the hovered
/// stick's summary above the plot; a click chooses the nearest stick.
struct ChartView {
    chart: Arc<Chart>,
    selected: Option<usize>,
}

impl ChartView {
    const LEFT: f32 = 44.;
    const RIGHT: f32 = 40.;
    const TOP: f32 = 18.;
    const BOTTOM: f32 = 30.;

    fn plot(bounds: Rectangle) -> Rectangle {
        Rectangle {
            x: Self::LEFT,
            y: Self::TOP,
            width: (bounds.width - Self::LEFT - Self::RIGHT).max(0.),
            height: (bounds.height - Self::TOP - Self::BOTTOM).max(0.),
        }
    }

    fn x(&self, value: f64, plot: Rectangle) -> f32 {
        plot.x + plot.width * self.chart.plot.fraction(value) as f32
    }

    /// The band whose stick is nearest `point`: inside the plot, within the
    /// pick distance of the stick and no higher than just above its tip.
    pub(super) fn stick_at(&self, bounds: Rectangle, point: Point) -> Option<usize> {
        let plot = Self::plot(bounds);
        if !plot.contains(point) {
            return None;
        }
        let data = &self.chart.plot;
        let base = plot.y + plot.height;
        data.sticks
            .iter()
            .filter(|&&(_, f, _)| {
                let tip = base - plot.height * data.f_fraction(f).clamp(0., 1.) as f32;
                point.y >= tip - PICK_PX
            })
            .map(|&(value, _, band)| ((self.x(value, plot) - point.x).abs(), band))
            .filter(|&(distance, _)| distance <= PICK_PX)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, band)| band)
    }

    /// The bands drawn at the same position as `band`, such as degenerate states.
    fn stack(&self, band: usize) -> Vec<usize> {
        let data = &self.chart.plot;
        let Some(&(at, ..)) = data.sticks.iter().find(|s| s.2 == band) else {
            return vec![];
        };
        let tolerance = (data.hi - data.lo) * 1e-3;
        data.sticks
            .iter()
            .filter(|s| (s.0 - at).abs() <= tolerance)
            .map(|s| s.2)
            .collect()
    }

    /// The state a click on `band` chooses: the next of its stack after the
    /// chosen one, so clicking again steps through degenerate states.
    pub(super) fn clicked(&self, band: usize) -> Option<usize> {
        let states: Vec<_> = self
            .stack(band)
            .into_iter()
            .filter_map(|b| self.chart.states.get(b).copied())
            .collect();
        let next = self
            .selected
            .and_then(|chosen| states.iter().position(|&s| s == chosen))
            .map_or(0, |i| (i + 1) % states.len());
        states.get(next).copied()
    }
}

#[derive(Default)]
struct ChartState {
    hovered: Option<usize>,
    curve: PlotCache<SpectrumSource<Chart>>,
}

impl canvas::Program<Message> for ChartView {
    type State = ChartState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let iced::Event::Mouse(event) = event else {
            return None;
        };
        let at = cursor.position_in(bounds);
        let band = at.and_then(|point| self.stick_at(bounds, point));
        match event {
            mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft => {
                if state.hovered != band {
                    state.hovered = band;
                    return Some(canvas::Action::request_redraw());
                }
                None
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let state = self.clicked(band?)?;
                Some(canvas::Action::publish(Action::Pick(state).into()).and_capture())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &Self::State,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.hovered.is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let hovered = state.hovered;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let plot = Self::plot(bounds);
        if plot.width <= 0. || plot.height <= 0. {
            return vec![frame.into_geometry()];
        }
        let data = &self.chart.plot;
        let muted = crate::appearance::muted(theme);
        let ink = theme.palette().text;
        let axis_text = Color { a: 0.75, ..ink };
        let accent = theme.palette().primary;
        let stick_color = Color { a: 0.7, ..accent };
        let base = plot.y + plot.height;
        let y = |fraction: f64| base - plot.height * fraction.clamp(0., 1.) as f32;
        let small = |content: String, position: Point, color: Color, align| canvas::Text {
            content,
            position,
            color,
            size: FONT_SIZE.into(),
            font: iced::Font::with_name(reshiki::style::ui_font_family()),
            align_x: align,
            align_y: iced::alignment::Vertical::Center,
            ..Default::default()
        };
        use iced::widget::text::Alignment as Align;
        frame.stroke(
            &canvas::Path::rectangle(plot.position(), plot.size()),
            canvas::Stroke::default()
                .with_color(Color { a: 0.4, ..muted })
                .with_width(1.),
        );
        let tick = |frame: &mut canvas::Frame, a: Point, b: Point| {
            frame.stroke(
                &canvas::Path::line(a, b),
                canvas::Stroke::default().with_color(muted).with_width(1.),
            );
        };
        let mut last_right = f32::NEG_INFINITY;
        for &value in &data.x_ticks {
            let x = self.x(value, plot);
            tick(&mut frame, Point::new(x, base), Point::new(x, base + 4.));
            let label = tick_text(value, data.x_step);
            let half = crate::app::workspace::text_width(&label, FONT_SIZE) / 2.;
            if x - half > last_right + 6. && x + half <= bounds.width {
                last_right = x + half;
                frame.fill_text(small(
                    label,
                    Point::new(x, base + 11.),
                    axis_text,
                    Align::Center,
                ));
            }
        }
        frame.fill_text(small(
            data.x_title().into(),
            Point::new(plot.center_x(), bounds.height - 7.),
            axis_text,
            Align::Center,
        ));
        for (axis, left) in [(&data.eps, true), (&data.f, false)] {
            for &value in &axis.ticks {
                let ty = y(value / axis.max);
                let (edge, out) = if left {
                    (plot.x, plot.x - 4.)
                } else {
                    (plot.x + plot.width, plot.x + plot.width + 4.)
                };
                tick(&mut frame, Point::new(edge, ty), Point::new(out, ty));
                frame.fill_text(small(
                    tick_text(value, axis.step),
                    Point::new(if left { out - 2. } else { out + 2. }, ty),
                    axis_text,
                    if left { Align::Right } else { Align::Left },
                ));
            }
        }
        frame.fill_text(small(
            data.eps_title(),
            Point::new(2., Self::TOP - 9.),
            axis_text,
            Align::Left,
        ));
        frame.fill_text(small(
            "f".into(),
            Point::new(bounds.width - 2., Self::TOP - 9.),
            stick_color,
            Align::Right,
        ));
        if self.chart.figure.bands.is_empty() {
            frame.fill_text(small(
                "No transitions with oscillator strength".into(),
                Point::new(plot.center_x(), plot.center_y()),
                muted,
                Align::Center,
            ));
            return vec![frame.into_geometry()];
        }
        let selected_band = self
            .selected
            .and_then(|state| self.chart.states.iter().position(|&s| s == state));
        for &(value, f, band) in &data.sticks {
            let x = self.x(value, plot);
            let chosen = Some(band) == selected_band || Some(band) == hovered;
            frame.stroke(
                &canvas::Path::line(
                    Point::new(x, base),
                    Point::new(x, y(data.f_fraction(f)).min(base - 2.)),
                ),
                canvas::Stroke::default()
                    .with_color(if chosen { accent } else { stick_color })
                    .with_width(if chosen { 2.5 } else { 1.5 }),
            );
        }
        // Keep the sampled curve between pointer moves. Picking and the
        // selected sticks above still use the current pointer and axes.
        let source = SpectrumSource(Arc::downgrade(&self.chart));
        let curve = state
            .curve
            .draw(renderer, theme, bounds.size(), source, |frame| {
                frame.stroke(
                    &canvas::Path::new(|path| {
                        for (i, &[value, eps]) in data.curve.iter().enumerate() {
                            let point = Point::new(self.x(value, plot), y(data.eps_fraction(eps)));
                            if i == 0 {
                                path.move_to(point);
                            } else {
                                path.line_to(point);
                            }
                        }
                    }),
                    canvas::Stroke::default().with_color(ink).with_width(1.4),
                );
            });
        let sticks = frame.into_geometry();
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        // Degenerate states share a stick: the hover lists each of them.
        let shown = hovered.or(selected_band).map(|band| {
            if hovered.is_some() {
                self.stack(band)
            } else {
                vec![band]
            }
        });
        for (line, band) in shown.into_iter().flatten().enumerate() {
            let Some(summary) = self.chart.summaries.get(band) else {
                continue;
            };
            frame.fill_text(canvas::Text {
                max_width: (plot.width - 8.).max(1.),
                ..small(
                    fit(summary, plot.width - 8.),
                    Point::new(plot.x + 4., plot.y + 8. + 12. * line as f32),
                    accent,
                    Align::Left,
                )
            });
        }
        vec![sticks, curve, frame.into_geometry()]
    }
}

/// `summary` on one line within `width`: its trailing " · " parts dropped
/// until it fits, so it never wraps over the axis labels.
pub(super) fn fit(summary: &str, width: f32) -> String {
    let mut parts: Vec<&str> = summary.split(" · ").collect();
    while parts.len() > 1
        && crate::app::workspace::text_width(&parts.join(" · "), FONT_SIZE) > width
    {
        parts.pop();
    }
    parts.join(" · ")
}

#[cfg(test)]
pub(super) fn picked(chart: &Arc<Chart>, bounds: Rectangle, point: Point) -> Option<usize> {
    ChartView {
        chart: Arc::clone(chart),
        selected: None,
    }
    .stick_at(bounds, point)
}

#[cfg(test)]
pub(super) fn clicked(chart: &Arc<Chart>, selected: Option<usize>, band: usize) -> Option<usize> {
    ChartView {
        chart: Arc::clone(chart),
        selected,
    }
    .clicked(band)
}

/// Just above the baseline at the stick, inside the plot.
#[cfg(test)]
pub(super) fn stick_point(chart: &Arc<Chart>, band: usize, bounds: Rectangle) -> Point {
    let view = ChartView {
        chart: Arc::clone(chart),
        selected: None,
    };
    let plot = ChartView::plot(bounds);
    let value = chart.plot.sticks.iter().find(|s| s.2 == band).unwrap().0;
    Point::new(view.x(value, plot), plot.y + plot.height - 2.)
}
