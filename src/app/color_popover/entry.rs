//! The rich picker beside a panel's custom color field. A color goes to that
//! field as a panel's swatch would send it, so each panel keeps its own rules,
//! tool defaults, theme links and Undo step.
use super::studio::{StudioAction, Target};
use super::{Action, outline};
use crate::app::graphics;
use crate::app::popover::popover;
use crate::app::typography::background;
use crate::app::workspace::hover_hint;
use crate::app::xtb::orbitals;
use crate::app::{App, Message, arrows, tlc};
use iced::widget::{Space, button, tooltip};
use iced::{Element, Task, Theme};
use reshiki::color_contrast::Rgb;
use reshiki::graphics::GraphicChange;
use reshiki::palette::Color as Paint;

/// A color of a graphic style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Stroke,
    Fill,
    Gradient,
}
impl Part {
    fn change(self, paint: Paint) -> GraphicChange {
        match self {
            Self::Stroke => GraphicChange::Stroke(paint),
            Self::Fill => GraphicChange::Fill(Some(paint)),
            Self::Gradient => GraphicChange::GradientFrom(paint),
        }
    }
}

/// A panel's custom color field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Bond,
    Arrow,
    Shape(Part),
    TextBackground(Part),
    TlcPlate(tlc::Target),
    TlcSpot(tlc::Target),
    /// The + (0) or − (1) lobe of the shown orbital, and its color now.
    OrbitalPhase(usize, Rgb),
    /// The panel labels of an orbital model, and their color now.
    PanelLabel(usize, Rgb),
}
impl Entry {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Bond => "Bond color",
            Self::Arrow => "Arrow color",
            Self::Shape(Part::Stroke) => "Stroke color",
            Self::Shape(Part::Fill) => "Fill color",
            Self::TextBackground(Part::Stroke) => "Text background stroke",
            Self::TextBackground(Part::Fill) => "Text background fill",
            Self::Shape(Part::Gradient) | Self::TextBackground(Part::Gradient) => {
                "Gradient start color"
            }
            Self::TlcPlate(_) => "Plate color",
            Self::TlcSpot(_) => "Spot color",
            Self::OrbitalPhase(0, _) => "+ phase color",
            Self::OrbitalPhase(..) => "− phase color",
            Self::PanelLabel(..) => "Label color",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Bond => "bond-color-picker",
            Self::Arrow => "arrow-color-picker",
            Self::Shape(Part::Stroke) => "graphic-stroke-picker",
            Self::Shape(Part::Fill) => "graphic-fill-picker",
            Self::Shape(Part::Gradient) => "graphic-gradient-picker",
            Self::TextBackground(Part::Stroke) => "text-background-stroke-picker",
            Self::TextBackground(Part::Fill) => "text-background-fill-picker",
            Self::TextBackground(Part::Gradient) => "text-background-gradient-picker",
            Self::TlcPlate(_) => "tlc-plate-color-picker",
            Self::TlcSpot(_) => "tlc-spot-color-picker",
            Self::OrbitalPhase(..) => "xtb-orbital-phase-picker",
            Self::PanelLabel(..) => "model-orbital-label-color-picker",
        }
    }
    /// Whether the theme's Tint row suits the field. Plates and spots, orbital
    /// phases and labels use its Strong row, as their swatches do.
    pub(super) fn is_fill(self) -> bool {
        matches!(
            self,
            Self::Shape(Part::Fill | Part::Gradient)
                | Self::TextBackground(Part::Fill | Part::Gradient)
        )
    }
    /// Whether the panel itself lacks a row of theme colors for the field.
    pub(super) fn needs_presets(self) -> bool {
        matches!(
            self,
            Self::Bond
                | Self::Arrow
                | Self::Shape(Part::Gradient)
                | Self::TextBackground(Part::Gradient)
        )
    }
}

impl App {
    /// The field's color, or None while its text is not a color.
    pub(super) fn entry_color(&self, entry: Entry) -> Option<Rgb> {
        let tab = &self.tab;
        let value: &str = match entry {
            Entry::Bond => &tab.bond_color_input,
            Entry::Arrow => &tab.arrows.color,
            Entry::Shape(Part::Stroke) => &tab.graphic_stroke_input,
            Entry::Shape(Part::Fill) => &tab.graphic_fill_input,
            Entry::Shape(Part::Gradient) => &tab.graphic_gradient_input,
            Entry::TextBackground(Part::Stroke) => &tab.text_background_stroke_input,
            Entry::TextBackground(Part::Fill) => &tab.text_background_fill_input,
            Entry::TextBackground(Part::Gradient) => &tab.text_background_gradient_input,
            Entry::TlcPlate(_) => tab.tlc.input(tlc::Field::PlateColor),
            Entry::TlcSpot(_) => tab.tlc.input(tlc::Field::SpotColor),
            Entry::OrbitalPhase(_, shown) | Entry::PanelLabel(_, shown) => return Some(shown),
        };
        if value.trim().eq_ignore_ascii_case("paper") {
            Some(tab.doc.canvas_theme.background())
        } else {
            graphics::parse_color(value)
        }
    }

    /// The paint behind the field: the first selected object's, or the tool's.
    /// None where it has no color.
    pub(super) fn entry_paint(&self, entry: Entry) -> Option<Paint> {
        let tab = &self.tab;
        let part = |style: &reshiki::graphics::GraphicStyle, of: Part| match of {
            Part::Stroke => Some(style.stroke),
            Part::Fill => style.fill,
            Part::Gradient => style.effects.gradient.map(|gradient| gradient.from),
        };
        let plate = |at: tlc::Target| {
            let (id, ..) = at.accessibility_identity();
            tab.doc.graphics.iter().find(|g| g.id == id)
        };
        match entry {
            Entry::Bond => tab
                .doc
                .bonds
                .iter()
                .find(|b| tab.selected.contains(&b.a) && tab.selected.contains(&b.b))
                .map(|b| b.color),
            Entry::Arrow => Some(tab.arrows.style.color),
            Entry::Shape(of) => part(&tab.graphic_style, of),
            Entry::TextBackground(of) => part(&tab.text_background.style, of),
            Entry::TlcPlate(at) => plate(at).map(|g| g.style.stroke),
            Entry::TlcSpot(at) => {
                let (_, lane, spot) = at.accessibility_identity();
                let lane = plate(at)?.tlc.as_ref()?.lanes.get(lane)?;
                Some(lane.spots.get(spot?)?.style.stroke)
            }
            Entry::OrbitalPhase(_, shown) => Some(Paint::Custom(shown)),
            Entry::PanelLabel(model, _) => tab.doc.models.get(model).map(|m| m.panel_label_color),
        }
    }

    /// Color the field alone and close its picker. The paint keeps its link to
    /// the theme.
    pub(super) fn paint_entry(&mut self, entry: Entry, paint: Paint) -> Task<Message> {
        let left = self.leave_picker();
        let message = match entry {
            Entry::Bond => {
                self.set_bond_color(paint);
                return left;
            }
            Entry::Arrow => Message::ArrowAction(arrows::Action::Paint(paint)),
            Entry::Shape(part) => Message::Graphics(graphics::Action::Style(part.change(paint))),
            Entry::TextBackground(part) => {
                Message::TextBackground(background::Action::Style(part.change(paint)))
            }
            Entry::TlcPlate(at) => {
                Message::Tlc(tlc::Action::Paint(at, tlc::PaintScope::Plate, paint))
            }
            Entry::TlcSpot(at) => {
                Message::Tlc(tlc::Action::Paint(at, tlc::PaintScope::Spot, paint))
            }
            Entry::OrbitalPhase(phase, _) => orbitals::Action::PhaseColor(phase, paint).into(),
            Entry::PanelLabel(model, _) => orbitals::Action::PanelLabelColor(model, paint).into(),
        };
        let edit = self.update(message);
        Task::batch([edit, left])
    }

    /// The color well beside a field. Its picker opens at the well, so it
    /// needs neither a selection nor the style bar.
    pub(in crate::app) fn color_well(&self, entry: Entry) -> Element<'_, Message> {
        let open = self.color_studio.entry() == Some(entry) && !self.picking_studio_color();
        let fill = self.entry_color(entry).map(crate::appearance::from_rgb);
        let title = entry.title();
        let well = hover_hint(
            reshiki::accessibility::button(
                entry.id(),
                format!("Open the color picker: {title}"),
                Space::new().width(24).height(24),
            )
            .expanded(open)
            .padding(0)
            .style(move |theme: &Theme, status| button::Style {
                background: fill.map(Into::into),
                border: outline(
                    theme,
                    open || matches!(status, button::Status::Hovered | button::Status::Pressed),
                    6.,
                ),
                ..Default::default()
            })
            .on_press(Message::ColorStudio(StudioAction::Pick(Target::Entry(
                entry,
            )))),
            format!("{title}: open the color picker"),
            tooltip::Position::Top,
        );
        let popup = open.then(|| self.picker_card()).flatten();
        Element::new(
            popover(well, popup, Message::StyleMenu(Action::Close))
                .on_escape(Message::StyleMenu(self.style_menu_escape()))
                .align_end()
                .capture_plain_keys(),
        )
    }
}
