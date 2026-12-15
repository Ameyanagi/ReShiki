//! The text panel's background section: the filled box, padding and effects
//! behind the selected captions. It drives the same [`GraphicChange`]s and
//! reuses the graphic panel's widgets, so a textbox background paints exactly
//! like a rectangle carrying the same fill and effects.
use super::*;
use crate::app::{color_popover, graphics, graphics::GradientChoice, workspace::hover_hint};
use iced::widget::{checkbox, column, row, text, tooltip};
use reshiki::document::{Annotation, TextboxBackground};
use reshiki::graphics::{GraphicChange, GraphicStyle};
use reshiki::palette::Row;

#[cfg(test)]
mod tests;

/// The largest background padding, beyond any page's boxed caption.
const MAX_PADDING_PT: f32 = 100.;

/// The text panel's background controls, nested under
/// `Message::TextBackground`. Swatches, checkboxes and the gradient pick-list
/// commit inline like the graphic panel's; typed numbers and colors join
/// drafts until Enter applies them.
#[derive(Debug, Clone)]
pub enum Action {
    Style(GraphicChange),
    Fill(String),
    ApplyFill,
    Padding(String),
    ApplyPadding,
    Opacity(String),
    ApplyOpacity,
    GradientFrom(String),
    ApplyGradientFrom,
    Angle(String),
    ApplyAngle,
}

/// The background draws and saves only when it has a fill or an effect; a
/// plain transparent box is stored as no background at all.
fn is_drawn(background: &TextboxBackground) -> bool {
    background.fill.is_some() || !background.effects.is_plain()
}

/// Applies a rectangle's style change to a background's fill and effects. The
/// box carries no stroke or line of its own, so a change that paints the fill
/// from the stroke (shading, a new gradient) takes the default stroke's color,
/// exactly as a borderless shape does.
fn apply_background_change(change: &GraphicChange, background: &mut TextboxBackground) {
    let mut style = GraphicStyle {
        fill: background.fill,
        effects: background.effects,
        ..GraphicStyle::default()
    };
    change.apply(&mut style);
    background.fill = style.fill;
    background.effects = style.effects;
}

impl App {
    /// The selected text annotations, the targets of the background controls.
    pub(super) fn selected_annotations(&self) -> impl Iterator<Item = &Annotation> + '_ {
        self.tab
            .doc
            .annotations
            .iter()
            .filter(|a| self.tab.selected.contains(&a.id))
    }

    fn selected_annotations_mut(&mut self) -> impl Iterator<Item = &mut Annotation> + '_ {
        let selected = &self.tab.selected;
        self.tab
            .doc
            .annotations
            .iter_mut()
            .filter(move |a| selected.contains(&a.id))
    }

    /// The section the text panel shows for selected captions. The first
    /// selected caption leads the controls, as the graphic panel's do; a
    /// change applies to every selected caption.
    pub(super) fn text_background_section(&self) -> Element<'_, Message> {
        let background = self.tab.text_background;
        let errors = &self.tab.text_background_color_errors;
        // The same palette rows as the graphic panel, on the canvas color.
        let palette = Palette::of(&self.tab.doc);
        let hues = reshiki::palette::Hues::of(&self.tab.doc);
        // Only the box's fill and effects matter; its stroke and line do not.
        let style = GraphicStyle {
            fill: background.fill,
            effects: background.effects,
            ..GraphicStyle::default()
        };
        let fill = |color: Option<Paint>| {
            Some(Message::TextBackground(Action::Style(GraphicChange::Fill(
                color,
            ))))
        };
        let swatch_row = |row: Row, first: (bool, Option<Message>)| {
            color_popover::paper(
                color_popover::palette_row(&palette, row, hues, 20., first, |hue| {
                    let color = Paint::Palette(hue, row);
                    (background.fill == Some(color), fill(Some(color)))
                }),
                self.tab.doc.canvas_theme,
            )
            .padding([6, 6])
        };
        let mut panel = column![section("Background")]
            .push(
                row![
                    text("Fill color")
                        .size(11)
                        .style(muted_text)
                        .width(Length::Fill),
                    color_popover::swatch(
                        Some(palette.rgb(Paint::Paper)),
                        self.tab.doc.canvas_theme,
                        20.,
                        background.fill == Some(Paint::Paper),
                        "Match paper · the canvas color".to_owned(),
                        fill(Some(Paint::Paper)),
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .push(swatch_row(
                Row::Tint,
                (background.fill.is_none(), fill(None)),
            ))
            .push(swatch_row(
                Row::Strong,
                (background.fill == Some(Paint::Ink), fill(Some(Paint::Ink))),
            ))
            .push(
                crate::appearance::text_input("#RRGGBB", &self.tab.text_background_fill_input)
                    .style(graphics::color_entry_style(errors.fill))
                    .on_input(|fill| Message::TextBackground(Action::Fill(fill)))
                    .on_submit(Message::TextBackground(Action::ApplyFill))
                    .size(12)
                    .padding(6),
            )
            .push(
                errors
                    .fill
                    .then(|| graphics::color_entry_hint("Use a six-digit color, such as #DCEFE9")),
            )
            .push(
                row![
                    text("Padding (pt)").size(11),
                    hover_hint(
                        reshiki::accessibility::text_input(
                            "text-background-padding",
                            "Background padding (pt)",
                            "0",
                            &self.tab.text_background_padding_input,
                        )
                        .style(crate::appearance::input_style)
                        .on_input(|value| Message::TextBackground(Action::Padding(value)))
                        .on_submit(Message::TextBackground(Action::ApplyPadding))
                        .size(12)
                        .padding(5)
                        .width(48),
                        "Enter applies · the space added around the text on every side",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .push(
                row![
                    hover_hint(
                        checkbox(background.effects.shaded)
                            .label("Shaded")
                            .on_toggle(|on| {
                                Message::TextBackground(Action::Style(GraphicChange::Shaded(on)))
                            })
                            .size(14)
                            .text_size(12),
                        "Fill from white at the upper left to the fill color, as ChemDraw shades",
                        tooltip::Position::Top,
                    ),
                    hover_hint(
                        checkbox(background.effects.shadow_pt.is_some())
                            .label("Shadow")
                            .on_toggle(|on| {
                                Message::TextBackground(Action::Style(GraphicChange::Shadow(
                                    on.then_some(reshiki::graphics::Effects::SHADOW_PT),
                                )))
                            })
                            .size(14)
                            .text_size(12),
                        "A grey drop shadow below and to the right",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(14),
            )
            .push(
                row![
                    text("Gradient").size(11),
                    crate::appearance::pick_list(
                        GradientChoice::ALL,
                        Some(GradientChoice::of(&style)),
                        |choice| {
                            Message::TextBackground(Action::Style(GraphicChange::GradientKind(
                                graphics::gradient_kind(choice),
                            )))
                        },
                    )
                    .text_size(12)
                    .padding(5)
                    .width(Length::Fill),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        if let Some(gradient) = background.effects.gradient {
            panel = panel.push(
                row![
                    text("From").size(11),
                    hover_hint(
                        reshiki::accessibility::text_input(
                            "text-background-gradient-from",
                            "Background gradient start color",
                            "Paper",
                            &self.tab.text_background_gradient_input,
                        )
                        .style(graphics::color_entry_style(errors.gradient))
                        .on_input(|value| {
                            Message::TextBackground(Action::GradientFrom(value))
                        })
                        .on_submit(Message::TextBackground(Action::ApplyGradientFrom))
                        .size(12)
                        .padding(5)
                        .width(76),
                        "Paper (the canvas color) or a color · Enter applies · the gradient ends at the fill color",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
            if matches!(
                gradient.kind,
                reshiki::graphics::GradientKind::Linear { .. }
            ) {
                panel = panel.push(
                    row![
                        text("Angle (°)").size(11),
                        hover_hint(
                            reshiki::accessibility::text_input(
                                "text-background-gradient-angle",
                                "Background gradient angle (degrees)",
                                "90",
                                &self.tab.text_background_angle_input,
                            )
                            .style(crate::appearance::input_style)
                            .on_input(|value| Message::TextBackground(Action::Angle(value)))
                            .on_submit(Message::TextBackground(Action::ApplyAngle))
                            .size(12)
                            .padding(5)
                            .width(48),
                            "Enter applies · 0 runs left to right, 90 top to bottom",
                            tooltip::Position::Top,
                        ),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            }
            panel = panel.push(errors.gradient.then(|| {
                graphics::color_entry_hint("Use Paper or a six-digit color, such as #FFFFFF")
            }));
        }
        panel
            .push(
                row![
                    text("Opacity (%)").size(11),
                    hover_hint(
                        reshiki::accessibility::text_input(
                            "text-background-opacity",
                            "Background opacity (%)",
                            "100",
                            &self.tab.text_background_opacity_input,
                        )
                        .style(crate::appearance::input_style)
                        .on_input(|value| Message::TextBackground(Action::Opacity(value)))
                        .on_submit(Message::TextBackground(Action::ApplyOpacity))
                        .size(12)
                        .padding(5)
                        .width(48),
                        "Enter applies · fades the box behind the text",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .push(
                text("Enter applies typed numbers and colors.")
                    .size(11)
                    .style(muted_text),
            )
            .into()
    }

    pub(crate) fn text_background_action(&mut self, action: Action) {
        match action {
            Action::Style(change) => self.apply_text_background(change),
            Action::Fill(value) => {
                self.tab.text_background_fill_input = value;
                self.tab.text_background_color_errors.fill = false;
            }
            Action::ApplyFill => self.apply_text_background_fill(),
            Action::Padding(value) => self.tab.text_background_padding_input = value,
            Action::ApplyPadding => self.apply_text_background_padding(),
            Action::Opacity(value) => self.tab.text_background_opacity_input = value,
            Action::ApplyOpacity => self.apply_text_background_opacity(),
            Action::GradientFrom(value) => {
                self.tab.text_background_gradient_input = value;
                self.tab.text_background_color_errors.gradient = false;
            }
            Action::ApplyGradientFrom => self.apply_text_background_gradient_from(),
            Action::Angle(value) => self.tab.text_background_angle_input = value,
            Action::ApplyAngle => self.apply_text_background_angle(),
        }
    }

    /// Reads the selected captions' background into the section's controls,
    /// as `sync_graphics` does for the first selected shape. A selection
    /// without a background edits from a plain transparent one.
    pub(super) fn sync_text_background(&mut self) {
        self.tab.text_background_color_errors = graphics::ColorErrors::default();
        let current = self
            .selected_annotations()
            .next()
            .and_then(|a| a.background);
        self.tab.text_background = current.unwrap_or_default();
        let palette = Palette::of(&self.tab.doc);
        let hex = |color| reshiki::palette::hex(palette.rgb(color));
        let background = &self.tab.text_background;
        if let Some(color) = background.fill {
            self.tab.text_background_fill_input = hex(color);
        }
        self.tab.text_background_padding_input = graphics::points(background.padding_pt);
        self.tab.text_background_opacity_input = background
            .effects
            .opacity
            .map_or(100., |alpha| (alpha * 1000.).round() / 10.)
            .to_string();
        if let Some(gradient) = background.effects.gradient {
            self.tab.text_background_gradient_input = if gradient.from == Paint::Paper {
                "Paper".into()
            } else {
                hex(gradient.from)
            };
            if let reshiki::graphics::GradientKind::Linear { angle } = gradient.kind {
                self.tab.text_background_angle_input = graphics::points(angle);
            }
        }
    }

    /// Applies one graphic-panel style change to every selected caption's
    /// background as ONE undo step. When the result is a transparent box with
    /// plain effects it becomes `None`, so nothing draws and nothing
    /// serializes.
    pub(super) fn apply_text_background(&mut self, change: GraphicChange) {
        apply_background_change(&change, &mut self.tab.text_background);
        let before = self.tab.doc.clone();
        for annotation in self.selected_annotations_mut() {
            let mut background = annotation.background.unwrap_or_default();
            apply_background_change(&change, &mut background);
            annotation.background = is_drawn(&background).then_some(background);
        }
        if let GraphicChange::Fill(Some(color)) = change {
            self.remember_custom(Some(color), &before);
        }
        self.changed(before);
        self.sync_text_background();
    }

    pub(super) fn apply_text_background_fill(&mut self) {
        if let Some(rgb) = graphics::parse_color(&self.tab.text_background_fill_input) {
            self.apply_text_background(GraphicChange::Fill(Some(Paint::Custom(rgb))));
        } else {
            self.tab.text_background_color_errors.fill = true;
        }
    }

    pub(super) fn apply_text_background_padding(&mut self) {
        match self.tab.text_background_padding_input.trim().parse::<f32>() {
            Ok(padding) if padding.is_finite() && (0. ..=MAX_PADDING_PT).contains(&padding) => {
                let before = self.tab.doc.clone();
                for annotation in self.selected_annotations_mut() {
                    let mut background = annotation.background.unwrap_or_default();
                    background.padding_pt = padding;
                    // Padding alone draws nothing, so it only lives on a
                    // background that has a fill or an effect.
                    annotation.background = is_drawn(&background).then_some(background);
                }
                self.changed(before);
                self.sync_text_background();
            }
            _ => {
                self.error = true;
                self.status = format!("Padding must be 0–{MAX_PADDING_PT} pt");
            }
        }
    }

    pub(super) fn apply_text_background_opacity(&mut self) {
        let input = self
            .tab
            .text_background_opacity_input
            .trim()
            .trim_end_matches('%');
        match input.trim().parse::<f32>() {
            Ok(100.) => self.apply_text_background(GraphicChange::Opacity(None)),
            // ChemDraw's FadePercent keeps tenths of a percent.
            Ok(percent) if percent.is_finite() && (1. ..=99.).contains(&percent) => self
                .apply_text_background(GraphicChange::Opacity(Some(
                    (percent * 10.).round() / 1000.,
                ))),
            _ => {
                self.error = true;
                self.status = "Opacity must be 1–99%, or 100 for none".into();
            }
        }
    }

    pub(super) fn apply_text_background_gradient_from(&mut self) {
        let input = self.tab.text_background_gradient_input.trim();
        let from = if input.eq_ignore_ascii_case("paper") {
            Some(Paint::Paper)
        } else {
            graphics::parse_color(input).map(Paint::Custom)
        };
        match from {
            Some(from) => self.apply_text_background(GraphicChange::GradientFrom(from)),
            None => self.tab.text_background_color_errors.gradient = true,
        }
    }

    pub(super) fn apply_text_background_angle(&mut self) {
        match self.tab.text_background_angle_input.trim().parse::<f32>() {
            Ok(angle) if angle.is_finite() && angle.abs() <= 360. => {
                self.apply_text_background(GraphicChange::GradientAngle(angle))
            }
            _ => {
                self.error = true;
                self.status = "Angle must be within ±360°".into();
            }
        }
    }
}
