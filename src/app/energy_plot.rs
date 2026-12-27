//! A small energy diagram shared by the import sheet and the Conformers
//! tab: levels of an ensemble sorted by energy, or energy against frame for
//! an ordered trajectory. The selected item is highlighted; a click selects
//! the nearest one.
use super::Message;
use crate::appearance::EnergyUnit;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Theme, mouse};

pub(crate) mod profile;
pub(super) mod scale;

/// How the items are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// An ensemble: one short level per item, sorted by energy.
    Levels,
    /// A trajectory: energy against item, in order, joined by a line.
    Line,
}

pub(crate) struct EnergyPlot {
    /// Energy above the lowest in kcal/mol, one per item in item order.
    pub delta_kcal: Vec<f64>,
    pub unit: EnergyUnit,
    pub layout: Layout,
    pub selected: Option<usize>,
    /// A short note under each level (its Boltzmann share), in item order;
    /// empty for none.
    pub notes: Vec<String>,
    /// The message that selects an item; `None` while selecting is off.
    pub select: Option<fn(usize) -> Message>,
    /// Source trajectory steps, when the plot omits frames.
    pub steps: Vec<usize>,
}

// A drag in the import preview repaints the sheet without changing the
// energy plot. Keep the drawing local to this canvas. The cache also checks
// its size, and clicks always use the live mapping to trajectory steps.
#[derive(Default)]
pub(crate) struct PlotState {
    geometry: canvas::Cache,
    #[cfg(test)]
    builds: std::cell::Cell<usize>,
    rendered: std::cell::RefCell<Option<RenderedPlot>>,
}

#[derive(PartialEq)]
struct PlotStyle {
    unit: EnergyUnit,
    layout: Layout,
    selected: Option<usize>,
    colors: [Color; 3],
    fonts: usize,
}

struct RenderedPlot {
    style: PlotStyle,
    delta_kcal: Vec<f64>,
    notes: Vec<String>,
}

const LEFT: f32 = 44.;
const RIGHT: f32 = 8.;
const TOP: f32 = 16.;
const BOTTOM: f32 = 16.;

impl EnergyPlot {
    fn axis_title(&self) -> String {
        format!("ΔE ({})", self.unit.label())
    }

    fn axis_top(&self, top: f64) -> String {
        let top = self.unit.convert_kcal(top);
        if top >= 1e4 {
            return format!("{top:.0e}");
        }
        let digits = if self.unit == EnergyUnit::Ev { 3 } else { 1 };
        format!("{top:.digits$}")
    }

    /// Items in drawing order, left to right.
    fn order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.delta_kcal.len()).collect();
        if self.layout == Layout::Levels {
            order.sort_by(|&a, &b| {
                let energy = |i: usize| self.delta_kcal.get(i).copied().unwrap_or(0.);
                energy(a).total_cmp(&energy(b))
            });
        }
        order
    }

    /// The x of the `slot`-th item drawn, and the width of one level.
    fn x(&self, slot: usize, bounds: Rectangle) -> (f32, f32) {
        let width = (bounds.width - LEFT - RIGHT).max(1.);
        let count = self.delta_kcal.len().max(1);
        match self.layout {
            Layout::Levels => {
                let step = width / count as f32;
                (LEFT + step * (slot as f32 + 0.5), (step * 0.7).min(28.))
            }
            Layout::Line => {
                let x = LEFT + width * slot as f32 / count.saturating_sub(1).max(1) as f32;
                (x, 0.)
            }
        }
    }

    /// The highest level drawn, from the finite ones.
    fn top(&self) -> f64 {
        self.delta_kcal
            .iter()
            .copied()
            .filter(|d| d.is_finite())
            .fold(0.1, f64::max)
    }

    /// Where item `item`, drawn in `slot`, sits.
    fn point(&self, slot: usize, item: usize, bounds: Rectangle, top: f64) -> Point {
        let delta = self.delta_kcal.get(item).copied().unwrap_or(0.);
        Point::new(self.x(slot, bounds).0, Self::y(delta, bounds, top))
    }

    fn y(delta: f64, bounds: Rectangle, top: f64) -> f32 {
        let bottom = bounds.height - BOTTOM;
        let ratio = delta / top;
        let ratio = if ratio.is_finite() {
            ratio.clamp(0., 1.)
        } else {
            1.
        };
        bottom - (bottom - TOP).max(1.) * ratio as f32
    }
}

impl canvas::Program<Message> for EnergyPlot {
    type State = PlotState;

    fn update(
        &self,
        _: &mut PlotState,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event else {
            return None;
        };
        let select = self.select?;
        let point = cursor.position_in(bounds)?;
        // The nearest level by x; the nearest point of a line in the plane.
        let order = self.order();
        let top = self.top();
        let (item, _) = order
            .into_iter()
            .enumerate()
            .map(|(slot, item)| {
                let distance = match self.layout {
                    Layout::Levels => (self.x(slot, bounds).0 - point.x).abs(),
                    Layout::Line => self.point(slot, item, bounds, top).distance(point),
                };
                (item, distance)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        let step = if self.steps.is_empty() {
            item
        } else {
            *self.steps.get(item)?
        };
        Some(canvas::Action::publish(select(step)).and_capture())
    }

    fn mouse_interaction(
        &self,
        _: &PlotState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.select.is_some() && cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        state: &PlotState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let colors = [
            crate::appearance::muted(theme),
            theme.palette().text,
            theme.palette().primary,
        ];
        let style = PlotStyle {
            unit: self.unit,
            layout: self.layout,
            selected: self.selected,
            colors,
            fonts: reshiki::style::font_generation(),
        };
        let mut rendered = state.rendered.borrow_mut();
        if !rendered.as_ref().is_some_and(|last| {
            last.style == style && last.delta_kcal == self.delta_kcal && last.notes == self.notes
        }) {
            state.geometry.clear();
            *rendered = Some(RenderedPlot {
                style,
                delta_kcal: self.delta_kcal.clone(),
                notes: self.notes.clone(),
            });
        }
        vec![state.geometry.draw(renderer, bounds.size(), |frame| {
            #[cfg(test)]
            state.builds.set(state.builds.get() + 1);
            self.paint(frame, bounds, colors);
        })]
    }
}

impl EnergyPlot {
    fn paint(&self, frame: &mut Frame, bounds: Rectangle, [muted, ink, accent]: [Color; 3]) {
        let bottom = bounds.height - BOTTOM;
        let top = self.top();
        let y = |delta: f64| Self::y(delta, bounds, top);
        let label = |frame: &mut Frame, text: String, at: Point, color: Color| {
            frame.fill_text(Text {
                content: text,
                position: at,
                color,
                size: 10.0.into(),
                ..Text::default()
            });
        };
        // The axis: the selected unit from zero up to the highest item.
        frame.stroke(
            &Path::line(Point::new(LEFT - 4., TOP), Point::new(LEFT - 4., bottom)),
            Stroke::default()
                .with_color(Color { a: 0.5, ..muted })
                .with_width(1.),
        );
        // Ticks end just left of the axis line.
        for (tick, y) in [(self.axis_top(top), TOP), ("0".into(), bottom)] {
            frame.fill_text(Text {
                content: tick,
                position: Point::new(LEFT - 7., y - 6.),
                color: muted,
                size: 10.0.into(),
                align_x: iced::alignment::Horizontal::Right.into(),
                ..Text::default()
            });
        }
        label(frame, self.axis_title(), Point::new(LEFT, 0.), muted);
        let order = self.order();
        match self.layout {
            Layout::Levels => {
                for (slot, &item) in order.iter().enumerate() {
                    let Some(&delta) = self.delta_kcal.get(item) else {
                        continue;
                    };
                    let (x, width) = self.x(slot, bounds);
                    let chosen = self.selected == Some(item);
                    let level = y(delta);
                    frame.stroke(
                        &Path::line(
                            Point::new(x - width / 2., level),
                            Point::new(x + width / 2., level),
                        ),
                        Stroke::default()
                            .with_color(if chosen { accent } else { ink })
                            .with_width(if chosen { 4. } else { 2. }),
                    );
                    if let Some(note) = self.notes.get(item).filter(|_| width >= 20.) {
                        label(
                            frame,
                            note.clone(),
                            Point::new(x - width / 2., bottom + 3.),
                            if chosen { accent } else { muted },
                        );
                    }
                }
            }
            Layout::Line => {
                let points: Vec<Point> = order
                    .iter()
                    .enumerate()
                    .filter_map(|(slot, &item)| {
                        let delta = *self.delta_kcal.get(item)?;
                        Some(Point::new(self.x(slot, bounds).0, y(delta)))
                    })
                    .collect();
                let path = Path::new(|builder| {
                    for (i, point) in points.iter().enumerate() {
                        if i == 0 {
                            builder.move_to(*point);
                        } else {
                            builder.line_to(*point);
                        }
                    }
                });
                frame.stroke(&path, Stroke::default().with_color(ink).with_width(1.5));
                for (item, point) in points.iter().enumerate() {
                    let chosen = self.selected == Some(item);
                    frame.fill(
                        &Path::circle(*point, if chosen { 4.5 } else { 2. }),
                        if chosen { accent } else { ink },
                    );
                }
                label(
                    frame,
                    format!("frame 1 … {}", points.len()),
                    Point::new(LEFT, bottom + 3.),
                    muted,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot(delta_kcal: Vec<f64>, layout: Layout) -> EnergyPlot {
        EnergyPlot {
            delta_kcal,
            unit: EnergyUnit::default(),
            layout,
            selected: None,
            notes: vec![],
            select: None,
            steps: vec![],
        }
    }

    #[test]
    fn levels_sort_by_energy_and_huge_values_stay_on_the_chart() {
        let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(300., 120.));
        let levels = plot(vec![2., 0., f64::INFINITY], Layout::Levels);
        assert_eq!(levels.order(), [1, 0, 2]);
        for (slot, &item) in levels.order().iter().enumerate() {
            let at = levels.point(slot, item, bounds, levels.top());
            assert!(at.x.is_finite() && at.y.is_finite(), "{at:?}");
            assert!((TOP..=bounds.height - BOTTOM).contains(&at.y));
        }
        // A trajectory keeps file order; its lowest sits on the axis.
        let line = plot(vec![3., 0., 1.], Layout::Line);
        assert_eq!(line.order(), [0, 1, 2]);
        assert_eq!(
            line.point(1, 1, bounds, line.top()).y,
            bounds.height - BOTTOM
        );
        assert_eq!(line.point(0, 0, bounds, line.top()).y, TOP);
    }

    #[tokio::test]
    async fn repeated_draws_reuse_the_chart_but_clicks_use_the_live_steps() {
        use crate::app::frames_import::{Action, Choice};
        use canvas::Program;
        use iced::advanced::renderer::Headless;
        let renderer = <Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            Some("tiny-skia"),
        )
        .await
        .unwrap();
        let mut state = PlotState::default();
        let mut plot = plot(vec![2., 0., 1.], Layout::Levels);
        plot.select = Some(|i| Message::FramesImport(Action::Choose(Choice::Frame(i))));
        let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(360., 130.));
        let click = |state: &mut PlotState, plot: &EnergyPlot, at| {
            let message = plot
                .update(
                    state,
                    &iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    bounds,
                    mouse::Cursor::Available(at),
                )
                .unwrap()
                .into_inner()
                .0;
            let Some(Message::FramesImport(Action::Choose(Choice::Frame(i)))) = message else {
                panic!("expected a frame selection");
            };
            i
        };
        let draw = |state: &PlotState, plot: &EnergyPlot, theme: &Theme| {
            plot.draw(state, &renderer, theme, bounds, mouse::Cursor::Unavailable);
            state.builds.get()
        };
        let left = plot.point(0, 1, bounds, plot.top());
        assert_eq!(draw(&state, &plot, &Theme::Dark), 1);
        assert_eq!(click(&mut state, &plot, left), 1);
        plot.steps = vec![4, 9, 15];
        assert_eq!(draw(&state, &plot, &Theme::Dark), 1);
        assert_eq!(click(&mut state, &plot, left), 9);
        plot.selected = Some(1);
        assert_eq!(draw(&state, &plot, &Theme::Dark), 2);
        plot.notes.push("20%".into());
        assert_eq!(draw(&state, &plot, &Theme::Dark), 3);
        plot.unit = EnergyUnit::Ev;
        assert_eq!(draw(&state, &plot, &Theme::Dark), 4);
        assert_eq!(draw(&state, &plot, &Theme::Light), 5);
        plot.delta_kcal.swap(0, 1);
        assert_eq!(draw(&state, &plot, &Theme::Light), 6);
        assert_eq!(click(&mut state, &plot, left), 4);
        plot.layout = Layout::Line;
        assert_eq!(draw(&state, &plot, &Theme::Light), 7);
        let right = plot.point(2, 2, bounds, plot.top());
        assert_eq!(click(&mut state, &plot, right), 15);
        assert_eq!(draw(&state, &plot, &Theme::Light), 7);
    }

    #[test]
    fn changing_energy_units_keeps_levels_in_place_and_updates_the_axis() {
        let bounds = Rectangle::new(Point::ORIGIN, iced::Size::new(300., 120.));
        let mut levels = plot(vec![0., 2.], Layout::Levels);
        let position = levels.point(1, 1, bounds, levels.top());
        levels.unit = EnergyUnit::KjPerMol;
        assert_eq!(levels.axis_title(), "ΔE (kJ/mol)");
        assert_eq!(levels.point(1, 1, bounds, levels.top()), position);
        assert_eq!(levels.axis_top(levels.top()), "8.4");
        levels.unit = EnergyUnit::Ev;
        levels.delta_kcal[1] = 0.2;
        assert_eq!(levels.axis_top(levels.top()), "0.009");
    }
}
