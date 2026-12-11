//! Properties for a placed IR figure; every edit applies as it is made.
use super::*;
use crate::app::widgets::{BandWidth, Fit, NumberField, Segment, SpectrumEditor, segmented};
use crate::app::workspace::{accessible_checkbox, accessible_command, muted_text, section};
use crate::app::xtb::vibrations::{FWHM_SLIDER, band_shape};
use iced::widget::{column, row, text, toggler};
use iced::{Alignment, Element, Length};
use std::rc::Rc;

impl App {
    pub(in crate::app) fn ir_figure_card(&self) -> Option<Element<'_, Message>> {
        let target = self.tab.ir_figure.target?;
        let (figure, _) = self.current_ir_figure(target)?;
        let mut body = column![
            section("IR spectrum"),
            choices(
                target,
                "Y axis",
                figure.y,
                [
                    (YAxis::Transmittance, "transmittance", "Transmittance"),
                    (YAxis::Absorbance, "absorbance", "Absorbance"),
                ],
                Edit::Y,
            ),
            self.ir_figure_editor(target, figure),
            accessible_checkbox(
                "ir-figure-minor-ticks",
                "Minor ticks",
                figure.minor_ticks,
                Some(Message::IrFigure(Action::Edit(
                    target,
                    Edit::MinorTicks(!figure.minor_ticks),
                ))),
            ),
            choices(
                target,
                "Frame",
                figure.frame,
                [
                    (Frame::Box, "box", "Box"),
                    (Frame::Axes, "axes", "Axes"),
                    (Frame::Baseline, "baseline", "Baseline"),
                ],
                Edit::Frame,
            ),
            // A limit: weak or crowded peaks stay unlabeled.
            row![
                text("Max peak labels").size(11).width(Length::Fill),
                accessible_command("ir-figure-labels-less", "Fewer peak labels", "−")
                    .padding([3, 8])
                    .on_press_maybe((figure.labels > 0).then(|| {
                        Message::IrFigure(Action::Edit(target, Edit::Labels(figure.labels - 1)))
                    })),
                text(figure.labels.to_string()).size(12).width(20).center(),
                accessible_command("ir-figure-labels-more", "More peak labels", "+")
                    .padding([3, 8])
                    .on_press_maybe((figure.labels < IrFigure::MAX_LABELS).then(|| {
                        Message::IrFigure(Action::Edit(target, Edit::Labels(figure.labels + 1)))
                    })),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            choices(
                target,
                "Label direction",
                figure.vertical_labels,
                [
                    (false, "horizontal", "Horizontal"),
                    (true, "vertical", "Vertical"),
                ],
                Edit::VerticalLabels,
            ),
        ]
        .spacing(9);
        let labeled = self.tab.ir_figure.peaks.len();
        if labeled < usize::from(figure.labels) {
            body = body.push(
                text(format!(
                    "{labeled} of up to {} labeled: the other peaks are too weak or crowded.",
                    figure.labels
                ))
                .size(11)
                .style(muted_text),
            );
        }
        for &(key, printed) in &self.tab.ir_figure.peaks {
            let visible = !figure.hidden_labels.contains(&key);
            let label = format!("{printed} cm⁻¹");
            body = body.push(
                reshiki::accessibility::button(
                    format!("ir-figure-peak-{key}"),
                    label.clone(),
                    toggler(visible)
                        .label(label)
                        .size(14)
                        .text_size(12)
                        .spacing(8)
                        .on_toggle(move |visible| {
                            Message::IrFigure(Action::Edit(target, Edit::Peak(key, visible)))
                        }),
                )
                .checked(visible)
                .on_press(Message::IrFigure(Action::Edit(
                    target,
                    Edit::Peak(key, !visible),
                )))
                .padding(0)
                .style(|theme, _| iced::widget::button::Style {
                    text_color: theme.palette().text,
                    ..Default::default()
                }),
            );
        }
        Some(
            body.push(accessible_checkbox(
                "ir-figure-method-line",
                "Method line",
                figure.method_line,
                Some(Message::IrFigure(Action::Edit(
                    target,
                    Edit::MethodLine(!figure.method_line),
                ))),
            ))
            .push(choices(
                target,
                "Style",
                figure.journal,
                [
                    (Journal::Acs, "acs", "ACS"),
                    (Journal::Rsc, "rsc", "RSC"),
                    (Journal::Wiley, "wiley", "Wiley"),
                ],
                Edit::Journal,
            ))
            .push(choices(
                target,
                "Size",
                figure.columns,
                [
                    (Columns::One, "one-column", "1 column"),
                    (Columns::Two, "two-columns", "2 columns"),
                ],
                Edit::Columns,
            ))
            .push(
                accessible_command(
                    "ir-figure-copy-caption",
                    "Copy the IR caption",
                    "Copy caption",
                )
                .padding([5, 8])
                .on_press(Message::IrFigure(Action::CopyCaption(target))),
            )
            .into(),
        )
    }

    /// Bands, range, FWHM and scale, as the Vibrations tab edits them.
    fn ir_figure_editor(&self, target: Target, figure: &IrFigure) -> Element<'_, Message> {
        let state = &self.tab.ir_figure;
        let field = |field: Field, name| NumberField {
            name,
            value: state.fields.get(field.index()).cloned().unwrap_or_default(),
            placeholder: String::new(),
            on: Rc::new(move |value| Message::IrFigure(Action::Draft(target, field, value))),
        };
        let edit = move |edit| Message::IrFigure(Action::Edit(target, edit));
        let fwhm = figure.fwhm as f32;
        SpectrumEditor {
            id: "ir-figure",
            lorentzian: figure.shape == BandShape::Lorentzian,
            shape: Rc::new(move |lorentzian| edit(Edit::Shape(band_shape(lorentzian)))),
            range: [
                field(Field::From, "From wavenumber (cm⁻¹)"),
                field(Field::To, "To wavenumber (cm⁻¹)"),
            ],
            unit: "cm⁻¹",
            width: BandWidth {
                name: "FWHM",
                value: fwhm,
                range: FWHM_SLIDER,
                step: 1.,
                shown: format!("{fwhm:.0} cm⁻¹"),
            },
            on_width: Rc::new(move |v| edit(Edit::Fwhm(v))),
            scale: Some(field(Field::Scale, "Frequency scale factor")),
            errors: state
                .errors
                .iter()
                .flatten()
                .map(|e| (*e).to_owned())
                .collect(),
        }
        .view()
    }
}

fn choices<T: Copy + PartialEq + 'static, const N: usize>(
    target: Target,
    label: &'static str,
    selected: T,
    options: [(T, &'static str, &'static str); N],
    edit: fn(T) -> Edit,
) -> Element<'static, Message> {
    column![
        text(label).size(11),
        segmented(
            options.map(|(value, id, name)| {
                Segment::new(
                    format!("ir-figure-{id}"),
                    name,
                    selected == value,
                    Some(Message::IrFigure(Action::Edit(target, edit(value)))),
                )
            }),
            Fit::Fill,
        ),
    ]
    .spacing(3)
    .into()
}
