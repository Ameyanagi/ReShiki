//! The graphic pane's style rows as one reusable widget set: the graphic
//! panel and the text panel's Background section both render their
//! [`GraphicStyle`] controls through it, so a textbox background is edited
//! exactly like the rectangle it is drawn as.
use super::super::color_pick::Field;
use super::super::color_popover::{Entry, Part};
use super::super::workspace::{hover_hint, muted_text};
use super::*;
use super::{ColorErrors, GradientChoice, color_entry_hint, color_entry_style};
use iced::widget::{Column, button, checkbox, row, text, tooltip};
use reshiki::graphics::{GraphicChange, LinePattern};

/// One style control's action. Each pane maps it into its own message with
/// a `From` impl, so both panes commit through their existing apply paths.
#[derive(Debug, Clone)]
pub enum Control {
    Style(GraphicChange),
    Width(String),
    ApplyWidth,
    Stroke(String),
    ApplyStroke,
    Fill(String),
    ApplyFill,
    Gradient(GradientChoice),
    GradientFrom(String),
    ApplyGradientFrom,
    Angle(String),
    ApplyAngle,
    Opacity(String),
    ApplyOpacity,
    Corner(String),
    ApplyCorner,
    /// Arm or disarm the pane's eyedropper for a stroke, fill, or
    /// stroke-settings sample.
    Pick(Field),
}

/// The rows both panes share, read from one [`GraphicStyle`] and committed
/// through the pane's `to_message`. Every widget closure here is `'static`
/// (the fn pointer and the data are copied or owned), so a pane builds one
/// of these beside its own drafts and pushes the rows it shows.
pub struct StyleControls<'a, 'app> {
    /// Shows the rich picker beside each color entry.
    pub app: &'app App,
    /// This pane's color fields.
    pub entry: fn(Part) -> Entry,
    /// Wraps each control action into the pane's own message.
    pub to_message: fn(Control) -> Message,
    pub palette: Palette,
    pub hues: reshiki::palette::Hues,
    pub canvas_theme: reshiki::canvas_theme::CanvasTheme,
    /// The style the controls show; every control edits it.
    pub style: &'a reshiki::graphics::GraphicStyle,
    /// The pane's typed drafts and entry errors, read here and applied by
    /// the pane.
    pub width_input: &'a str,
    pub stroke_input: &'a str,
    pub fill_input: &'a str,
    pub gradient_input: &'a str,
    pub angle_input: &'a str,
    pub opacity_input: &'a str,
    pub corner_input: &'a str,
    pub errors: &'a ColorErrors,
    /// This pane's armed eyedropper target, if its pick is waiting on the
    /// canvas; the other pane's arm shows no pickup here.
    pub picking: Option<Field>,
    /// The accessibility id prefix, "graphic" or "text-background".
    pub prefix: &'a str,
    /// The line width entry's accessibility name and placeholder: the
    /// graphic panel's default line, or a textbox's zero border.
    pub width_name: &'a str,
    pub width_placeholder: &'a str,
    /// The line patterns the pane's shapes may pick; `None` shows no
    /// pattern picker.
    pub patterns: Option<&'static [LinePattern]>,
    /// The pattern the picker shows: the graphic pane pairs it with the
    /// shape that chose the available patterns (the first selected
    /// non-MO/non-energy shape), the text pane with its background's style.
    pub pattern: LinePattern,
    /// The fill row's label; a graphic panel calls a panel's fill custom
    /// and drops its swatches.
    pub fill_label: &'static str,
    pub fill_swatches: bool,
    /// The shadow checkbox; a panel's card keeps its own.
    pub shadow: bool,
    /// The corner radius row; a pane's rounded box only.
    pub corner: bool,
    /// The opacity row's hint, which differs per pane.
    pub opacity_hint: &'a str,
}

impl<'app> StyleControls<'_, 'app> {
    fn message(&self, control: Control) -> Message {
        (self.to_message)(control)
    }

    /// The line's width entry, the stroke-settings eyedropper before it, and,
    /// when the pane's shapes may pick one, the pattern picker.
    pub fn push_line<'panel>(&self, panel: Column<'panel, Message>) -> Column<'panel, Message> {
        let to_message = self.to_message;
        let mut line = row![
            self.stroke_settings_eyedropper(),
            text("Line (pt)").size(11),
            reshiki::accessibility::text_input(
                format!("{}-line-width", self.prefix),
                self.width_name,
                self.width_placeholder,
                self.width_input,
            )
            .style(crate::appearance::input_style)
            .on_input(move |width| to_message(Control::Width(width)))
            .on_submit(self.message(Control::ApplyWidth))
            .size(12)
            .padding(5)
            .width(48),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if let Some(patterns) = self.patterns {
            line = line.push(
                crate::appearance::pick_list(patterns, Some(self.pattern), move |p| {
                    to_message(Control::Style(GraphicChange::Pattern(p)))
                })
                .text_size(12)
                .padding(5),
            );
        }
        let line = line.push(self.picking_label(Field::StrokeSettings));
        panel.push(line)
    }

    /// The square eyedropper icon button that sits beside one color's
    /// `#RRGGBB` entry: arming it lets the next click on the drawing sample
    /// that color from the artwork; pressing the armed control again
    /// disarms it.
    fn eyedropper(
        &self,
        field: Field,
        name: &'static str,
        what: &'static str,
    ) -> tooltip::Tooltip<'static, Message> {
        let to_message = self.to_message;
        let armed = self.picking == Some(field);
        let base = if armed {
            crate::appearance::primary
        } else {
            crate::appearance::secondary
        };
        hover_hint(
            reshiki::accessibility::button(
                format!("{}-{}-eyedropper", self.prefix, name),
                if armed {
                    "Stop picking a color from the drawing"
                } else {
                    "Pick a color from the drawing"
                },
                iced::widget::canvas(crate::app::icons::Glyph(
                    crate::app::icons::Icon::Eyedropper,
                    true,
                ))
                .width(16)
                .height(16),
            )
            .padding([5, 5])
            .style(base)
            .on_press(to_message(Control::Pick(field))),
            format!(
                "Eyedropper color picker - click on an object in the canvas to copy its {what} color"
            ),
            tooltip::Position::Bottom,
        )
    }

    /// The square eyedropper icon button that sits before the "Line (pt)"
    /// control: arming it lets the next click on the drawing sample that
    /// object's border stroke settings — its line width and pattern; pressing
    /// the armed control again disarms it.
    fn stroke_settings_eyedropper(&self) -> tooltip::Tooltip<'static, Message> {
        let to_message = self.to_message;
        let armed = self.picking == Some(Field::StrokeSettings);
        let base = if armed {
            crate::appearance::primary
        } else {
            crate::appearance::secondary
        };
        hover_hint(
            reshiki::accessibility::button(
                format!("{}-stroke-settings-eyedropper", self.prefix),
                if armed {
                    "Stop picking border stroke settings from the drawing"
                } else {
                    "Pick border stroke settings from the drawing"
                },
                iced::widget::canvas(crate::app::icons::Glyph(
                    crate::app::icons::Icon::Eyedropper,
                    true,
                ))
                .width(16)
                .height(16),
            )
            .padding([5, 5])
            .style(base)
            .on_press(to_message(Control::Pick(Field::StrokeSettings))),
            "Eyedropper - click on an object in the canvas to copy its border stroke settings (line width and style)",
            tooltip::Position::Bottom,
        )
    }

    /// The armed "Picking…" feedback beside the entry the eyedropper armed;
    /// a disarmed field shows nothing.
    fn picking_label(&self, field: Field) -> Option<Element<'static, Message>> {
        (self.picking == Some(field)).then(|| text("Picking…").size(11).style(muted_text).into())
    }

    /// The "Stroke color" label, its swatch row, the eyedropper inline with
    /// the `#RRGGBB` entry, and the entry's error hint.
    pub fn push_stroke<'panel>(&self, panel: Column<'panel, Message>) -> Column<'panel, Message>
    where
        'app: 'panel,
    {
        let to_message = self.to_message;
        panel
            .push(text("Stroke color").size(11).style(muted_text))
            .push(
                color_popover::paper(
                    color_popover::palette_row(
                        &self.palette,
                        Row::Strong,
                        self.hues,
                        20.,
                        (
                            self.style.stroke == Paint::Ink,
                            Some(self.message(Control::Style(GraphicChange::Stroke(Paint::Ink)))),
                        ),
                        |hue| {
                            let color = Paint::Palette(hue, Row::Strong);
                            (
                                self.style.stroke == color,
                                Some(self.message(Control::Style(GraphicChange::Stroke(color)))),
                            )
                        },
                    ),
                    self.canvas_theme,
                )
                .padding([6, 6]),
            )
            .push(
                row![
                    self.eyedropper(Field::Stroke, "stroke", "stroke"),
                    crate::appearance::text_input("#RRGGBB", self.stroke_input)
                        .style(color_entry_style(self.errors.stroke))
                        .on_input(move |stroke| to_message(Control::Stroke(stroke)))
                        .on_submit(self.message(Control::ApplyStroke))
                        .size(12)
                        .padding(6)
                        .width(Length::Fill),
                    self.app.color_well((self.entry)(Part::Stroke)),
                    self.picking_label(Field::Stroke),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .push(
                self.errors
                    .stroke
                    .then(|| color_entry_hint("Use a six-digit color, such as #117E6C")),
            )
    }

    /// The "Document background" choice above the palette: a canvas-colored
    /// box whose label names it, setting the fill to [`Paint::Paper`] — the
    /// document's own background color.
    fn push_document_background<'panel>(
        &self,
        panel: Column<'panel, Message>,
    ) -> Column<'panel, Message> {
        let current = self.style.fill == Some(Paint::Paper);
        let background = crate::appearance::from_rgb(self.palette.rgb(Paint::Paper));
        let text_color = color_popover::paper_text(self.canvas_theme);
        panel.push(hover_hint(
            reshiki::accessibility::button(
                format!("{}-document-background-fill", self.prefix),
                "Fill with the document background",
                text("Document background").size(12),
            )
            .width(Length::Fill)
            .padding([5, 10])
            .style(move |theme: &Theme, status| button::Style {
                text_color,
                background: Some(match status {
                    button::Status::Disabled => iced::Color {
                        a: 0.3,
                        ..background
                    }
                    .into(),
                    _ => background.into(),
                }),
                border: color_popover::outline(theme, current, 6.),
                ..Default::default()
            })
            .on_press(self.message(Control::Style(GraphicChange::Fill(Some(Paint::Paper))))),
            "Fill with the document (canvas) background color",
            tooltip::Position::Top,
        ))
    }

    /// The fill row: its label and swatches, the eyedropper inline with the
    /// `#RRGGBB` entry, the Shaded and Shadow checkboxes, and the gradient
    /// picker with its From and Angle entries.
    pub fn push_fill<'panel>(&self, panel: Column<'panel, Message>) -> Column<'panel, Message>
    where
        'app: 'panel,
    {
        // The widget closures below must outlive the row, so they capture
        // the Copy fn pointer rather than `self`.
        let to_message = self.to_message;
        let mut panel = panel.push(text(self.fill_label).size(11).style(muted_text));
        if self.fill_swatches {
            panel = self.push_document_background(panel);
        }
        if self.fill_swatches {
            panel = panel.push(
                color_popover::paper(
                    color_popover::palette_row(
                        &self.palette,
                        Row::Tint,
                        self.hues,
                        20.,
                        (
                            self.style.fill.is_none(),
                            Some(self.message(Control::Style(GraphicChange::Fill(None)))),
                        ),
                        |hue| {
                            let color = Paint::Palette(hue, Row::Tint);
                            (
                                self.style.fill == Some(color),
                                Some(
                                    self.message(Control::Style(GraphicChange::Fill(Some(color)))),
                                ),
                            )
                        },
                    ),
                    self.canvas_theme,
                )
                .padding([6, 6]),
            );
        }
        let mut panel = panel
            .push(
                row![
                    self.eyedropper(Field::Fill, "fill", "fill"),
                    crate::appearance::text_input("#RRGGBB", self.fill_input)
                        .style(color_entry_style(self.errors.fill))
                        .on_input(move |fill| to_message(Control::Fill(fill)))
                        .on_submit(self.message(Control::ApplyFill))
                        .size(12)
                        .padding(6)
                        .width(Length::Fill),
                    self.app.color_well((self.entry)(Part::Fill)),
                    self.picking_label(Field::Fill),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .push(
                self.errors
                    .fill
                    .then(|| color_entry_hint("Use a six-digit color, such as #DCEFE9")),
            )
            .push({
                let mut effects = row![hover_hint(
                    checkbox(self.style.effects.shaded)
                        .label("Shaded")
                        .on_toggle(move |on| {
                            to_message(Control::Style(GraphicChange::Shaded(on)))
                        })
                        .size(14)
                        .text_size(12),
                    "Fill from white at the upper left to the fill color, as ChemDraw shades",
                    tooltip::Position::Top,
                )]
                .spacing(14);
                if self.shadow {
                    effects = effects.push(hover_hint(
                        checkbox(self.style.effects.shadow_pt.is_some())
                            .label("Shadow")
                            .on_toggle(move |on| {
                                to_message(Control::Style(GraphicChange::Shadow(
                                    on.then_some(reshiki::graphics::Effects::SHADOW_PT),
                                )))
                            })
                            .size(14)
                            .text_size(12),
                        "A grey drop shadow below and to the right",
                        tooltip::Position::Top,
                    ));
                }
                effects
            })
            .push(
                row![
                    text("Gradient").size(11),
                    crate::appearance::pick_list(
                        GradientChoice::ALL,
                        Some(GradientChoice::of(self.style)),
                        move |choice| to_message(Control::Gradient(choice)),
                    )
                    .text_size(12)
                    .padding(5)
                    .width(Length::Fill),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        if let Some(gradient) = self.style.effects.gradient {
            let mut controls = row![
                text("From").size(11),
                hover_hint(
                    reshiki::accessibility::text_input(
                        format!("{}-gradient-from", self.prefix),
                        "Gradient start color",
                        "Paper",
                        self.gradient_input,
                    )
                    .style(color_entry_style(self.errors.gradient))
                    .on_input(move |value| to_message(Control::GradientFrom(value)))
                    .on_submit(self.message(Control::ApplyGradientFrom))
                    .size(12)
                    .padding(5)
                    .width(76),
                    "Paper (the canvas color) or a color · Enter applies · the gradient ends at the fill color",
                    tooltip::Position::Top,
                ),
            ]
            .push(self.app.color_well((self.entry)(Part::Gradient)))
            .spacing(6)
            .align_y(Alignment::Center);
            if matches!(
                gradient.kind,
                reshiki::graphics::GradientKind::Linear { .. }
            ) {
                controls = controls.push(text("Angle (°)").size(11)).push(hover_hint(
                    reshiki::accessibility::text_input(
                        format!("{}-gradient-angle", self.prefix),
                        "Gradient angle (degrees)",
                        "90",
                        self.angle_input,
                    )
                    .style(crate::appearance::input_style)
                    .on_input(move |value| to_message(Control::Angle(value)))
                    .on_submit(self.message(Control::ApplyAngle))
                    .size(12)
                    .padding(5)
                    .width(48),
                    "Enter applies · 0 runs left to right, 90 top to bottom",
                    tooltip::Position::Top,
                ));
            }
            // Angle moves below in a narrow panel.
            panel = panel.push(controls.wrap()).push(
                self.errors
                    .gradient
                    .then(|| color_entry_hint("Use Paper or a six-digit color, such as #FFFFFF")),
            );
        }
        panel
    }

    /// The opacity entry, which fades the fill or the lines of a shape
    /// without one.
    pub fn push_opacity<'panel>(&self, panel: Column<'panel, Message>) -> Column<'panel, Message> {
        let to_message = self.to_message;
        panel.push(
            row![
                text("Opacity (%)").size(11),
                hover_hint(
                    reshiki::accessibility::text_input(
                        format!("{}-opacity", self.prefix),
                        "Opacity (%)",
                        "100",
                        self.opacity_input,
                    )
                    .style(crate::appearance::input_style)
                    .on_input(move |value| to_message(Control::Opacity(value)))
                    .on_submit(self.message(Control::ApplyOpacity))
                    .size(12)
                    .padding(5)
                    .width(48),
                    self.opacity_hint.to_owned(),
                    tooltip::Position::Top,
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
    }

    /// The corner radius entry; empty rounds to the shape, as the graphic
    /// panel's does.
    pub fn push_corner<'panel>(&self, panel: Column<'panel, Message>) -> Column<'panel, Message> {
        let to_message = self.to_message;
        if !self.corner {
            return panel;
        }
        panel.push(
            row![
                text("Corner (pt)").size(11),
                hover_hint(
                    reshiki::accessibility::text_input(
                        format!("{}-corner-radius", self.prefix),
                        "Corner radius (pt)",
                        "Auto",
                        self.corner_input,
                    )
                    .style(crate::appearance::input_style)
                    .on_input(move |value| to_message(Control::Corner(value)))
                    .on_submit(self.message(Control::ApplyCorner))
                    .size(12)
                    .padding(5)
                    .width(56),
                    "Enter applies · empty rounds to the shape",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
    }
}
