//! The text panel's background section: the box behind the selected
//! captions, carrying a rectangle's full style — stroke, fill, effects and
//! corner — plus the padding around the text. It drives the same
//! [`GraphicChange`]s and renders through the graphic pane's shared style
//! controls, so a textbox background is edited exactly like the rectangle
//! it is drawn as.
use super::*;
use crate::app::color_pick;
use crate::app::graphics::style_controls::{Control, StyleControls};
use crate::app::{graphics, graphics::GradientChoice, workspace::hover_hint};
use iced::widget::{Row, column, row, text, tooltip};
use reshiki::document::{Annotation, TextboxBackground};
use reshiki::graphics::GraphicChange;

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
    Width(String),
    ApplyWidth,
    Stroke(String),
    ApplyStroke,
    Fill(String),
    ApplyFill,
    Gradient(GradientChoice),
    Padding(String),
    ApplyPadding,
    Opacity(String),
    ApplyOpacity,
    GradientFrom(String),
    ApplyGradientFrom,
    Angle(String),
    ApplyAngle,
    Corner(String),
    ApplyCorner,
    /// Arm or disarm this pane's eyedropper for a stroke, fill, or
    /// stroke-settings sample.
    Pick(color_pick::Field),
}
impl From<Control> for Action {
    fn from(control: Control) -> Self {
        match control {
            Control::Style(change) => Self::Style(change),
            Control::Width(s) => Self::Width(s),
            Control::ApplyWidth => Self::ApplyWidth,
            Control::Stroke(s) => Self::Stroke(s),
            Control::ApplyStroke => Self::ApplyStroke,
            Control::Fill(s) => Self::Fill(s),
            Control::ApplyFill => Self::ApplyFill,
            Control::Gradient(choice) => Self::Gradient(choice),
            Control::GradientFrom(s) => Self::GradientFrom(s),
            Control::ApplyGradientFrom => Self::ApplyGradientFrom,
            Control::Angle(s) => Self::Angle(s),
            Control::ApplyAngle => Self::ApplyAngle,
            Control::Opacity(s) => Self::Opacity(s),
            Control::ApplyOpacity => Self::ApplyOpacity,
            Control::Corner(s) => Self::Corner(s),
            Control::ApplyCorner => Self::ApplyCorner,
            Control::Pick(field) => Self::Pick(field),
        }
    }
}

/// The background section's message for a shared style control.
fn background_control(control: Control) -> Message {
    Message::TextBackground(Action::from(control))
}

/// The background saves only while every choice is at its default: a plain,
/// transparent, unpadded, default-styled box stores as no background at all.
/// A non-default stroke, pattern, corner or effect survives ahead of a fill
/// or width, so a border or corner picked before the box paints anything
/// stays in the draft instead of being normalized away.
fn normalized(background: TextboxBackground) -> Option<TextboxBackground> {
    if background == TextboxBackground::default() {
        None
    } else {
        Some(background)
    }
}

/// Applies a rectangle's style change to a background's whole style. A
/// borderless box keeps its zero width when its fill goes: the graphic
/// panel's rule that an unfilled shape gains an outline would otherwise
/// draw a hairline around the text.
fn apply_background_change(change: &GraphicChange, background: &mut TextboxBackground) {
    let borderless = background.style.width_pt == 0.;
    change.apply(&mut background.style);
    if borderless && matches!(change, GraphicChange::Fill(None)) {
        background.style.width_pt = 0.;
    }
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
    /// change applies to every selected caption. Every style row comes from
    /// the graphic pane's shared [`StyleControls`].
    pub(super) fn text_background_section(&self) -> Element<'_, Message> {
        let background = self.tab.text_background.clone();
        // The same palette rows as the graphic panel, on the canvas color.
        let palette = Palette::of(&self.tab.doc);
        let hues = reshiki::palette::Hues::of(&self.tab.doc);
        let controls = StyleControls {
            to_message: background_control,
            palette,
            hues,
            canvas_theme: self.tab.doc.canvas_theme,
            style: &background.style,
            width_input: &self.tab.text_background_width_input,
            stroke_input: &self.tab.text_background_stroke_input,
            fill_input: &self.tab.text_background_fill_input,
            gradient_input: &self.tab.text_background_gradient_input,
            angle_input: &self.tab.text_background_angle_input,
            opacity_input: &self.tab.text_background_opacity_input,
            corner_input: &self.tab.text_background_corner_input,
            errors: &self.tab.text_background_color_errors,
            picking: self
                .tab
                .color_pick
                .filter(|pick| pick.pane == color_pick::Pane::TextBackground)
                .map(|pick| pick.field),
            prefix: "text-background",
            width_name: "Background line width (pt)",
            // A textbox starts borderless: 0 removes its line.
            width_placeholder: "0",
            patterns: Some(reshiki::graphics::LinePattern::ALL.as_slice()),
            pattern: background.style.pattern,
            fill_label: "Fill color",
            fill_swatches: true,
            shadow: true,
            corner: true,
            opacity_hint: "Enter applies · fades the box behind the text",
        };
        let mut panel = column![section("Background")].spacing(9);
        panel = controls.push_line(panel);
        panel = controls.push_stroke(panel);
        panel = controls.push_fill(panel);
        panel = controls.push_opacity(panel);
        panel = controls.push_corner(panel);
        panel
            .push(
                text("Enter applies typed numbers and colors.")
                    .size(11)
                    .style(muted_text),
            )
            .into()
    }

    /// The padding row, which the text panel places right below the wrap
    /// width, ahead of the Background section.
    pub(super) fn text_background_padding_control(&self) -> Row<'_, Message> {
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
        .align_y(Alignment::Center)
    }

    pub(crate) fn text_background_action(&mut self, action: Action) {
        match action {
            Action::Style(change) => self.apply_text_background(change),
            Action::Width(value) => self.tab.text_background_width_input = value,
            Action::ApplyWidth => self.apply_text_background_width(),
            Action::Stroke(value) => {
                self.tab.text_background_stroke_input = value;
                self.tab.text_background_color_errors.stroke = false;
            }
            Action::ApplyStroke => self.apply_text_background_stroke(),
            Action::Fill(value) => {
                self.tab.text_background_fill_input = value;
                self.tab.text_background_color_errors.fill = false;
            }
            Action::ApplyFill => self.apply_text_background_fill(),
            Action::Gradient(choice) => self.apply_text_background(GraphicChange::GradientKind(
                graphics::gradient_kind(choice),
            )),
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
            Action::Corner(value) => self.tab.text_background_corner_input = value,
            Action::ApplyCorner => self.apply_text_background_corner(),
            Action::Pick(field) => {
                self.arm_color_pick(color_pick::Pane::TextBackground, field);
            }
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
            .and_then(|a| a.background.clone());
        self.tab.text_background = current.unwrap_or_default();
        let palette = Palette::of(&self.tab.doc);
        let hex = |color| reshiki::palette::hex(palette.rgb(color));
        let style = self.tab.text_background.style.clone();
        if let Some(color) = style.fill {
            self.tab.text_background_fill_input = hex(color);
        }
        self.tab.text_background_width_input = graphics::points(style.width_pt);
        self.tab.text_background_stroke_input = hex(style.stroke);
        self.tab.text_background_corner_input =
            style.corner_pt.map(graphics::points).unwrap_or_default();
        self.tab.text_background_padding_input =
            graphics::points(self.tab.text_background.padding_pt);
        self.tab.text_background_opacity_input = style
            .effects
            .opacity
            .map_or(100., |alpha| (alpha * 1000.).round() / 10.)
            .to_string();
        if let Some(gradient) = style.effects.gradient {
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

    pub(in crate::app) fn apply_text_background(&mut self, change: GraphicChange) {
        self.apply_text_background_styles(std::slice::from_ref(&change));
    }

    /// Applies every change in `changes` to every selected caption's
    /// background as ONE undo step, each change under the same borderless
    /// rule a single change gets. When the result is still the default box
    /// it becomes `None`, so nothing draws and nothing serializes.
    pub(in crate::app) fn apply_text_background_styles(&mut self, changes: &[GraphicChange]) {
        for change in changes {
            apply_background_change(change, &mut self.tab.text_background);
        }
        let before = self.tab.doc.clone();
        for annotation in self.selected_annotations_mut() {
            let mut background = annotation.background.clone().unwrap_or_default();
            for change in changes {
                apply_background_change(change, &mut background);
            }
            annotation.background = normalized(background);
        }
        match changes {
            [GraphicChange::Stroke(color)] | [GraphicChange::Fill(Some(color))] => {
                self.remember_custom(Some(*color), &before)
            }
            _ => {}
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

    pub(super) fn apply_text_background_width(&mut self) {
        // A textbox's border may sit at zero width: 0 removes the line.
        match self.tab.text_background_width_input.trim().parse::<f32>() {
            Ok(width) if width.is_finite() && (0. ..=12.0).contains(&width) => {
                self.apply_text_background(GraphicChange::Width(width))
            }
            _ => {
                self.error = true;
                self.status = "Line width must be 0–12 pt".into();
            }
        }
    }

    pub(super) fn apply_text_background_stroke(&mut self) {
        if let Some(rgb) = graphics::parse_color(&self.tab.text_background_stroke_input) {
            self.apply_text_background(GraphicChange::Stroke(Paint::Custom(rgb)));
        } else {
            self.tab.text_background_color_errors.stroke = true;
        }
    }

    pub(super) fn apply_text_background_corner(&mut self) {
        let input = self.tab.text_background_corner_input.trim();
        match input.parse::<f32>() {
            _ if input.is_empty() => self.apply_text_background(GraphicChange::Corner(None)),
            Ok(radius)
                if radius.is_finite()
                    && (0. ..=reshiki::graphics::MAX_CORNER_PT).contains(&radius) =>
            {
                self.apply_text_background(GraphicChange::Corner(Some(radius)))
            }
            _ => {
                self.error = true;
                self.status = "Corner radius must be 0–1000 pt".into();
            }
        }
    }

    pub(super) fn apply_text_background_padding(&mut self) {
        match self.tab.text_background_padding_input.trim().parse::<f32>() {
            Ok(padding) if padding.is_finite() && (0. ..=MAX_PADDING_PT).contains(&padding) => {
                let before = self.tab.doc.clone();
                for annotation in self.selected_annotations_mut() {
                    let mut background = annotation.background.clone().unwrap_or_default();
                    background.padding_pt = padding;
                    // Padding alone draws nothing, but it lives on so a
                    // later fill grows the box from the start.
                    annotation.background = normalized(background);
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
