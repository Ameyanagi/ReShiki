//! Style bar menus: text alignment and the color popover, which holds the theme
//! palette, recent custom colors, a typed color box and the hue editor.
use super::icons::{Glyph, Icon};
use super::popover::popover;
use super::typography::ColorScope;
use super::workspace::{caret, control, hover_hint, muted_text};
use super::{App, Message};
use iced::widget::{Space, button, canvas, column, container, row, text, tooltip};
use iced::{Alignment, Border, Color, Element, Length, Point, Rectangle, Renderer, Task, Theme};
use reshiki::abbreviations::LabelAlignment;
use reshiki::canvas_theme::CanvasTheme;
use reshiki::color_contrast::{Rgb, contrast};
use reshiki::palette::{Color as Paint, Hue, Hues, Palette, Row, Tones};
use reshiki::theme_files::ThemeFile;
use reshiki::typography::{StyleChange, TextAlign};

mod entry;
mod studio;
pub(super) use entry::{Entry, Part};
#[cfg(test)]
pub(super) use studio::Library;
pub use studio::StudioAction;
pub(super) use studio::{Studio, Target, command_link, edit_in_theme, fillable};

const INPUT: &str = "color-input";
const WIDTH: f32 = 336.;
const SWATCH: f32 = 26.;
pub(super) const HINT: &str = "Use #1F4E79, 31, 78, 121 or oklch(0.42 0.09 250)";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Open or close the alignment menu.
    Align,
    /// Open or close the color popover.
    Color,
    /// Open the color popover for ring interiors.
    RingColor,
    Close,
    /// Focus the color box to type a custom color.
    AddCustom,
    EditHues,
    Slot(Hue),
    /// A chip of the hue strip, −6 to 6 from its middle.
    Chip(i32),
    /// Shift the strip by this many 10° chips.
    Page(i32),
    /// Move the hue by this many 10° steps.
    Step(i32),
    ResetHue,
    RestoreHues,
    Cancel,
    /// Save the edited hues as a theme.
    Done,
    /// Open or close the symbol picker.
    Symbols,
    /// Insert this symbol at the text cursor.
    Insert(&'static str),
    /// Show this symbol's name and shortcut.
    Hover(&'static reshiki::symbols::Symbol),
}

pub(super) enum Menu {
    Align,
    Symbols {
        hovered: Option<&'static reshiki::symbols::Symbol>,
    },
    Color {
        /// The typed color could not be read.
        invalid: bool,
        edit: Option<HueEdit>,
    },
}

/// One Edit hues… session: the theme it started from and the working hues.
pub(super) struct HueEdit {
    theme: Option<Box<ThemeFile>>,
    version: u32,
    original: Hues,
    hues: Hues,
    slot: Hue,
    /// Chips the strip is shifted from the current hue.
    shift: i32,
}

/// Messages from the popover itself and background updates keep it open.
pub(super) fn keeps_open(message: &Message) -> bool {
    super::xtb::is_progress(message)
        || matches!(
            message,
            Message::StyleMenu(_)
                | Message::ColorStudio(_)
                | Message::ColorScope(_)
                | Message::TextColor(_)
                | Message::ApplyTextColor
                | Message::ClearRingFill
                | Message::RingEffect(_)
                | Message::HighlightStyle(_)
                | Message::ClearHighlights
                | Message::TextStyle(StyleChange::Color(_))
                | Message::Canvas(
                    crate::canvas::Edit::Hover(_) | crate::canvas::Edit::PointerHover(_)
                )
                | Message::InspectorScroll(_)
                | Message::Icons(super::icon_browser::Action::Scrolled { .. })
                | Message::Nmr(super::nmr::Action::RenderedSize(_))
                | Message::InspectorAction(
                    super::inspector::Action::RefreshProperties
                        | super::inspector::Action::PropertiesCalculated(..)
                        | super::inspector::Action::DrawnPropertiesCalculated(..)
                )
        )
        || super::atom_text::background(message)
}

fn edit_keys(key: &iced::keyboard::Key) -> Option<Message> {
    use iced::keyboard::{Key, key::Named};
    match key {
        Key::Named(Named::ArrowLeft) => Some(Message::StyleMenu(Action::Step(-1))),
        Key::Named(Named::ArrowRight) => Some(Message::StyleMenu(Action::Step(1))),
        _ => None,
    }
}

impl App {
    pub(super) fn style_menu_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Align | Action::Color => {
                let open = matches!(
                    (&self.style_menu, action),
                    (Some(Menu::Align), Action::Align) | (Some(Menu::Color { .. }), Action::Color)
                );
                self.close_style_menu();
                if !open {
                    self.style_menu = Some(if action == Action::Align {
                        Menu::Align
                    } else {
                        Menu::Color {
                            invalid: false,
                            edit: None,
                        }
                    });
                    self.sync_color_input();
                }
            }
            Action::RingColor => {
                self.close_style_menu();
                let _ = self.update(Message::ColorScope(ColorScope::Rings));
                self.style_menu = Some(Menu::Color {
                    invalid: false,
                    edit: None,
                });
            }
            Action::Close => {
                let symbols = matches!(self.style_menu, Some(Menu::Symbols { .. }));
                self.close_style_menu();
                if symbols {
                    return self.focus_draft();
                }
            }
            Action::Symbols => return self.open_symbols(),
            Action::Insert(symbol) => return self.insert_symbol(symbol),
            Action::Hover(symbol) => {
                if let Some(Menu::Symbols { hovered }) = &mut self.style_menu {
                    *hovered = Some(symbol);
                }
            }
            Action::AddCustom => {
                return studio::focus_input();
            }
            Action::EditHues => {
                let current = self.current_selection_color();
                let hues = Hues::of(&self.tab.doc);
                let _ = self.leave_studio();
                if let Some(Menu::Color { edit, .. }) = &mut self.style_menu {
                    *edit = Some(HueEdit {
                        theme: self.tab.doc.custom_theme.clone(),
                        version: self.tab.doc.version,
                        original: hues,
                        hues,
                        slot: match current {
                            Some(Paint::Palette(hue, _)) => hue,
                            _ => Hue::Blue,
                        },
                        shift: 0,
                    });
                }
            }
            Action::Cancel if self.color_studio.nested() => return self.leave_studio(),
            Action::Cancel => {
                self.cancel_hue_edit();
            }
            Action::Done => self.save_hue_edit(),
            action => {
                let Some(Menu::Color {
                    edit: Some(edit), ..
                }) = &mut self.style_menu
                else {
                    return Task::none();
                };
                let degrees = i32::from(edit.hues.get(edit.slot));
                let turn = |steps: i32| (degrees + steps * 10).rem_euclid(360) as u16;
                match action {
                    Action::Slot(hue) => {
                        edit.slot = hue;
                        edit.shift = 0;
                    }
                    // The strip stays in place: the clicked chip becomes current.
                    Action::Chip(k) => {
                        edit.hues.set(edit.slot, turn(k + edit.shift));
                        edit.shift = -k;
                    }
                    Action::Page(chips) => edit.shift += chips,
                    Action::Step(steps) => {
                        edit.hues.set(edit.slot, turn(steps));
                        edit.shift -= steps;
                        // Past either end, show the next six chips.
                        if edit.shift > 6 {
                            edit.shift -= 6;
                        } else if edit.shift < -6 {
                            edit.shift += 6;
                        }
                    }
                    Action::ResetHue => {
                        edit.hues.set(edit.slot, edit.slot.default_degrees());
                        edit.shift = 0;
                    }
                    Action::RestoreHues => {
                        edit.hues = Hues::default();
                        edit.shift = 0;
                    }
                    _ => {}
                }
                self.preview_hues();
            }
        }
        Task::none()
    }

    /// Escape leaves a name field, the picker or the hue editor first, then closes the menu.
    pub(super) fn style_menu_escape(&self) -> Action {
        match self.style_menu {
            Some(Menu::Color { edit: Some(_), .. }) => Action::Cancel,
            Some(Menu::Color { .. }) if self.color_studio.nested() => Action::Cancel,
            _ => Action::Close,
        }
    }

    /// Closing drops edited hues and a color that was not applied.
    pub(super) fn close_style_menu(&mut self) {
        self.cancel_hue_edit();
        self.close_studio();
        self.style_menu = None;
    }

    pub(super) fn flag_color_input(&mut self, invalid: bool) {
        if let Some(Menu::Color { invalid: flag, .. }) = &mut self.style_menu {
            *flag = invalid;
        }
    }

    /// Recolor the drawing with the working hues. Hues equal to those the
    /// session started with restore its theme exactly.
    fn preview_hues(&mut self) {
        let Some(Menu::Color {
            edit: Some(edit), ..
        }) = &self.style_menu
        else {
            return;
        };
        self.tab.doc.custom_theme = edit.theme.clone();
        self.tab.doc.version = edit.version;
        if edit.hues != edit.original {
            reshiki::palette::set_hues(&mut self.tab.doc, edit.hues);
        }
        self.sync_color_input();
    }

    /// Leave the hue editor with the theme it started from.
    fn cancel_hue_edit(&mut self) -> Option<HueEdit> {
        let Some(Menu::Color { edit, .. }) = &mut self.style_menu else {
            return None;
        };
        let edit = edit.take()?;
        self.tab.doc.custom_theme = edit.theme.clone();
        self.tab.doc.version = edit.version;
        self.sync_color_input();
        Some(edit)
    }

    /// Save the hues as a theme, one Undo step from the original drawing. The
    /// editor stays open with its preview when the theme could not be saved.
    fn save_hue_edit(&mut self) {
        let Some(edited) = self.cancel_hue_edit() else {
            return;
        };
        if edited.hues == edited.original || self.save_edited_hues(edited.hues) {
            return;
        }
        if let Some(Menu::Color { edit, .. }) = &mut self.style_menu {
            *edit = Some(edited);
        }
        self.preview_hues();
    }

    /// Ring interiors are the target and every selected ring is unfilled.
    fn rings_unfilled(&self) -> bool {
        self.tab.color_scope == ColorScope::Rings && {
            let fills = self.selected_ring_fills();
            !fills.is_empty() && fills.iter().all(Option::is_none)
        }
    }

    fn highlights_empty(&self) -> bool {
        self.tab.color_scope == ColorScope::Highlights && {
            let colors = reshiki::highlights::selected_colors(&self.tab.doc, &self.tab.selected);
            !colors.is_empty() && colors.iter().all(Option::is_none)
        }
    }

    fn theme_name(&self) -> String {
        self.tab
            .doc
            .custom_theme
            .as_ref()
            .map_or_else(|| self.tab.doc.color_theme.to_string(), |t| t.name.clone())
    }

    /// Atom and group labels alone offer Automatic and Stacked above, as
    /// ChemDraw's Text menu does; captions keep Justify.
    pub(super) fn alignment_menu(&self) -> Element<'_, Message> {
        const TEXT: [(&str, TextAlign); 4] = [
            ("Left", TextAlign::Left),
            ("Center", TextAlign::Center),
            ("Right", TextAlign::Right),
            ("Justify", TextAlign::Justified),
        ];
        let captions = self
            .tab
            .doc
            .annotations
            .iter()
            .any(|a| self.tab.selected.contains(&a.id));
        let label_alignment = if captions {
            None
        } else {
            self.selected_label_alignment()
        };
        let options: Vec<(&str, Icon, Message, bool)> = match label_alignment {
            Some(current) => LabelAlignment::ALL
                .into_iter()
                .map(|value| {
                    let name = match value {
                        LabelAlignment::Auto => "Automatic",
                        LabelAlignment::Left => "Left",
                        LabelAlignment::Center => "Center",
                        LabelAlignment::Right => "Right",
                        LabelAlignment::Above => "Stacked above",
                    };
                    let message = Message::LabelAlign(value);
                    (
                        name,
                        Icon::LabelAlign(value),
                        message,
                        current == Some(value),
                    )
                })
                .collect(),
            _ => {
                let current = self.toolbar_alignment();
                TEXT.into_iter()
                    .map(|(name, align)| {
                        let message = Message::TextAlign(align);
                        (
                            name,
                            Icon::TextAlign(align),
                            message,
                            current == Some(align),
                        )
                    })
                    .collect()
            }
        };
        let (name, glyph, known) = options.iter().find(|option| option.3).map_or(
            ("Mixed", Icon::TextAlign(TextAlign::Left), false),
            |option| (option.0, option.1, true),
        );
        let open = matches!(self.style_menu, Some(Menu::Align));
        let anchor = hover_hint(
            reshiki::accessibility::button(
                "style-alignment-menu",
                "Text alignment",
                row![canvas(Glyph(glyph, known)).width(24).height(24), caret(9.)]
                    .spacing(1)
                    .align_y(Alignment::Center),
            )
            .value(name)
            .expanded(open)
            .height(36)
            .padding([6, 3])
            .style(control(open))
            .on_press(Message::StyleMenu(Action::Align)),
            format!("Text alignment · {name}"),
            tooltip::Position::Bottom,
        );
        let popup = open.then(|| {
            let items = options.into_iter().map(|(label, icon, message, selected)| {
                reshiki::accessibility::button(
                    format!("style-alignment-{}", label.to_lowercase().replace(' ', "-")),
                    label,
                    row![
                        canvas(Glyph(icon, true)).width(24).height(24),
                        text(label).size(12)
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([3, 8])
                .checked(selected)
                .style(control(selected))
                .on_press(message)
                .into()
            });
            container(column(items).spacing(2))
                .width(160)
                .padding(5)
                .style(surface)
                .into()
        });
        Element::new(popover(anchor, popup, Message::StyleMenu(Action::Close)))
    }

    pub(super) fn color_button(&self) -> Element<'_, Message> {
        let palette = Palette::of(&self.tab.doc);
        let current = self.current_selection_color();
        let canvas_theme = self.tab.doc.canvas_theme;
        // A mixed selection shows an empty chip.
        let shown = current.map(|c| palette.rgb(c));
        let fill = crate::appearance::from_rgb(shown.unwrap_or(canvas_theme.background()));
        let anchor = hover_hint(
            reshiki::accessibility::button(
                "style-color-menu",
                "Text and object color",
                row![
                    container(Space::new().width(16).height(16)).style(move |_| {
                        container::Style {
                            background: Some(fill.into()),
                            border: Border {
                                color: Color::from_rgba8(128, 128, 128, 0.45),
                                width: 1.,
                                radius: 4.into(),
                            },
                            ..Default::default()
                        }
                    }),
                    caret(9.)
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([6, 8])
            .style(crate::appearance::secondary)
            .on_press(Message::StyleMenu(Action::Color)),
            format!(
                "Color · {} · Apply to {}",
                current.map_or_else(
                    || String::from(if self.highlights_empty() {
                        "No highlight"
                    } else if self.rings_unfilled() || self.shapes_unfilled() {
                        "No fill"
                    } else {
                        "Mixed"
                    }),
                    Paint::name
                ),
                self.tab.color_scope
            ),
            tooltip::Position::Bottom,
        );
        let (popup, escape, keys): (_, _, fn(&iced::keyboard::Key) -> Option<Message>) =
            match &self.style_menu {
                // The armed eyedropper needs the drawing below the popover.
                _ if self.picking_studio_color() => (None, Action::Close, |_| None),
                // A panel's own color well shows its picker.
                _ if self.color_studio.entry().is_some() => (None, Action::Close, |_| None),
                Some(Menu::Color {
                    edit: Some(edit), ..
                }) => (Some(self.hue_editor(edit)), Action::Cancel, edit_keys),
                Some(Menu::Color { invalid, .. }) => {
                    let popup = self
                        .picker_card()
                        .unwrap_or_else(|| self.color_picker(*invalid));
                    (Some(popup), self.style_menu_escape(), |_| None)
                }
                _ => (None, Action::Close, |_| None),
            };
        let menu = popover(anchor, popup, Message::StyleMenu(Action::Close))
            .on_escape(Message::StyleMenu(escape))
            .keys(keys);
        // An arrow key the picker leaves unused must not move the selection.
        Element::new(if self.color_studio.picking() {
            menu.capture_plain_keys()
        } else {
            menu
        })
    }

    fn color_picker(&self, invalid: bool) -> Element<'_, Message> {
        let palette = Palette::of(&self.tab.doc);
        let hues = Hues::of(&self.tab.doc);
        let canvas_theme = self.tab.doc.canvas_theme;
        let current = self.current_selection_color();
        let pick = |color: Paint| Message::TextStyle(StyleChange::Color(color));
        let chosen = |color: Paint| (current == Some(color), Some(pick(color)));
        let head = row![
            text("Apply to").size(12).style(muted_text),
            crate::appearance::pick_list(
                ColorScope::ALL,
                Some(self.tab.color_scope),
                Message::ColorScope
            )
            .text_size(12)
            .padding([5, 8])
            .width(Length::Fill)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let no_fill = (
            self.rings_unfilled() || self.highlights_empty() || self.shapes_unfilled(),
            match self.tab.color_scope {
                ColorScope::Rings => Some(Message::ClearRingFill),
                ColorScope::Highlights => Some(Message::ClearHighlights),
                ColorScope::Fill => Some(Message::ColorStudio(StudioAction::ClearFill)),
                _ => None,
            },
        );
        let swatches = palette_swatches(
            &palette,
            hues,
            [chosen(Paint::Ink), no_fill],
            chosen,
            Some(self.color_library(current)),
        );
        let input = color_box(
            (INPUT, "Custom color: hexadecimal, RGB or OKLCH"),
            &self.tab.text_color_input,
            invalid,
            Message::TextColor,
            Message::ApplyTextColor,
            ("style-color-apply", "Apply custom color", "Apply"),
        );
        let mut body = column![head, swatches, self.color_commands(current), input].spacing(10);
        if self.tab.color_scope == ColorScope::Highlights {
            body = body.push(
                row![
                    text("Highlight style").size(12).style(muted_text),
                    hover_hint(
                        crate::appearance::pick_list(
                            reshiki::highlights::HighlightStyle::ALL,
                            Some(self.tab.doc.highlight_style),
                            Message::HighlightStyle,
                        )
                        .text_size(12)
                        .padding([5, 8])
                        .width(Length::Fill),
                        "Every highlight in the drawing: flat, a soft glow or a disc",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if self.tab.color_scope == ColorScope::Rings
            && self.selected_ring_fills().iter().any(Option::is_some)
        {
            body = body.push(
                row![
                    text("Fill effect").size(12).style(muted_text),
                    hover_hint(
                        crate::appearance::pick_list(
                            reshiki::ring_fills::RingEffect::ALL,
                            self.selected_ring_effect(),
                            Message::RingEffect,
                        )
                        .placeholder("Mixed")
                        .text_size(12)
                        .padding([5, 8])
                        .width(Length::Fill),
                        "Choose a gradient, reduced opacity, soft glow or disc",
                        // Above, so it never covers the list's choices.
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if !invalid && let Some(Paint::Custom(rgb)) = current {
            let (near, distance) = palette.closest(rgb);
            body = body.push(
                row![
                    text(format!(
                        "Closest palette color: {} · ΔE {distance:.1}",
                        near.name()
                    ))
                    .size(11)
                    .style(muted_text)
                    .width(Length::Fill),
                    hover_hint(
                        link("Use", pick(near)),
                        format!("Use {} instead; it follows the theme", near.name()),
                        tooltip::Position::Bottom,
                    )
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
            // Rounded down, so a ratio shown as 3.0 always passes 3:1.
            let ratio = (contrast(rgb, canvas_theme.background()) * 10.).floor() / 10.;
            let side = canvas_theme.to_string().to_lowercase();
            if self.tab.color_scope == ColorScope::Highlights {
                // Highlight paint is a background. Its contrast with the paper
                // is not the legibility measure used for ordinary ink.
            } else if ratio < 3. {
                body = body.push(
                    text(format!(
                        "Low contrast on the {side} canvas · {ratio:.1}:1. Lines need 3:1, labels 4.5:1."
                    ))
                    .size(11)
                    .style(text::danger),
                );
            } else if ratio < 4.5 {
                body = body.push(
                    text(format!(
                        "Fine for bonds and lines on the {side} canvas ({ratio:.1}:1). Labels need 4.5:1."
                    ))
                    .size(11)
                    .style(muted_text),
                );
            }
        }
        body = body.push(
            row![
                text(format!("{} · {canvas_theme} canvas", self.theme_name()))
                    .size(11)
                    .style(muted_text)
                    .width(Length::Fill),
                hover_hint(
                    link("Edit hues…", Message::StyleMenu(Action::EditHues)),
                    "Move the theme's hues; the drawing recolors as you go",
                    tooltip::Position::Bottom,
                )
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        card(container(iced::widget::scrollable(body)).max_height(self.popover_room(60.)))
    }

    fn hue_editor(&self, edit: &HueEdit) -> Element<'_, Message> {
        let palette = Palette::of(&self.tab.doc);
        let canvas_theme = self.tab.doc.canvas_theme;
        let slot = edit.slot;
        let degrees = edit.hues.get(slot);
        let theme = edit
            .theme
            .as_ref()
            .map_or_else(|| self.tab.doc.color_theme.to_string(), |t| t.name.clone());
        let select = |hue: Hue| (hue == slot, Some(Message::StyleMenu(Action::Slot(hue))));
        let rows = paper(
            column![
                paper_label("STRONG", canvas_theme),
                palette_row(
                    &palette,
                    Row::Strong,
                    edit.hues,
                    SWATCH,
                    (false, None),
                    select
                ),
                paper_label("TINT", canvas_theme),
                palette_row(
                    &palette,
                    Row::Tint,
                    edit.hues,
                    SWATCH,
                    (false, None),
                    select
                ),
            ]
            .spacing(5),
            canvas_theme,
        );
        let default = slot.default_degrees();
        let detail = row![
            text(format!("{} · {degrees}°", slot.name()))
                .size(12)
                .width(Length::Fill),
            hover_hint(
                button(text(format!("↺ Default {default}°")).size(12))
                    .padding([5, 9])
                    .style(crate::appearance::secondary)
                    .on_press_maybe(
                        (degrees != default).then_some(Message::StyleMenu(Action::ResetHue))
                    ),
                format!("Reset {} to {default}°", slot.name()),
                tooltip::Position::Bottom,
            )
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let tones = Tones::of(&self.tab.doc, canvas_theme);
        let at = |k: i32| (i32::from(degrees) + (k + edit.shift) * 10).rem_euclid(360) as u16;
        let chips = (-6..=6).map(|k| {
            let hue = at(k);
            let band = |row: Row, portion: u16| {
                // A slot's own color shows until its hue moves.
                let rgb = if hue == degrees {
                    palette.swatch(slot, row)
                } else {
                    tones.rgb(row, hue)
                };
                container(
                    Space::new()
                        .width(Length::Fill)
                        .height(Length::FillPortion(portion)),
                )
                .style(move |_| flat(rgb))
            };
            let current = hue == degrees;
            hover_hint(
                button(column![band(Row::Strong, 3), band(Row::Tint, 2)])
                    .width(Length::Fill)
                    .height(34)
                    .padding(2)
                    .style(move |theme: &Theme, _| button::Style {
                        border: outline(theme, current, 3.),
                        ..Default::default()
                    })
                    .on_press(Message::StyleMenu(Action::Chip(k))),
                format!("{} → {hue}°", slot.name()),
                tooltip::Position::Bottom,
            )
            .into()
        });
        let nav = |label: &'static str, chips: i32, hint: &'static str| {
            hover_hint(
                button(text(label).size(14).center().width(Length::Fill))
                    .width(20)
                    .height(34)
                    .padding(0)
                    .style(crate::appearance::secondary)
                    .on_press(Message::StyleMenu(Action::Page(chips))),
                hint,
                tooltip::Position::Bottom,
            )
        };
        let strip = paper(
            row![
                nav("‹", -6, "Show hues 60° lower"),
                row(chips).spacing(3).width(Length::Fill),
                nav("›", 6, "Show hues 60° higher"),
            ]
            .spacing(3)
            .align_y(Alignment::Center),
            canvas_theme,
        )
        .padding(6);
        let degree = |k| text(format!("{}°", at(k))).size(11).style(muted_text);
        let scale = row![
            degree(-6),
            Space::new().width(Length::Fill),
            degree(0),
            Space::new().width(Length::Fill),
            degree(6)
        ]
        .padding([0, 26]);
        let preview = |canvas: CanvasTheme| {
            let palette = Palette::in_mode(&self.tab.doc, canvas);
            column![
                iced::widget::canvas(HuePreview {
                    background: canvas.background(),
                    strong: palette.swatch(slot, Row::Strong),
                    tint: palette.swatch(slot, Row::Tint),
                })
                .width(Length::Fill)
                .height(44),
                text(format!("{canvas} canvas")).size(11).style(muted_text),
            ]
            .spacing(3)
            .width(Length::Fill)
        };
        let saved = edit.theme.as_ref().is_some_and(|theme| {
            let library = self.theme_library.themes();
            library.iter().any(|t| t.id == theme.id)
        });
        let (save, note) = if saved {
            (
                "Update theme",
                "Updates this drawing and new ones. Other drawings keep their copy.",
            )
        } else {
            (
                "Create theme",
                "Used here and for new drawings. The original theme stays unchanged.",
            )
        };
        let foot = row![
            button(text("Default hues").size(12))
                .padding([6, 10])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    (!edit.hues.is_default()).then_some(Message::StyleMenu(Action::RestoreHues))
                ),
            Space::new().width(Length::Fill),
            button(text("Cancel").size(12))
                .padding([6, 10])
                .style(crate::appearance::secondary)
                .on_press(Message::StyleMenu(Action::Cancel)),
            reshiki::accessibility::button("color-hues-save", save, text(save).size(12))
                .padding([6, 12])
                .style(crate::appearance::primary)
                .on_press_maybe(
                    (edit.hues != edit.original).then_some(Message::StyleMenu(Action::Done))
                ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        container(
            column![
                row![
                    text("Edit hues").size(13),
                    text(theme).size(12).style(muted_text)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                rows,
                detail,
                column![strip, scale].spacing(3),
                row![preview(CanvasTheme::Light), preview(CanvasTheme::Dark)].spacing(6),
                foot,
                text(note).size(11).style(muted_text),
            ]
            .spacing(10),
        )
        .width(WIDTH)
        .padding(12)
        .style(surface)
        .into()
    }
}

/// The theme palette on its paper, with `first` before each row's hues (Ink,
/// then no fill) and an optional custom row below. Each entry is (current,
/// message); a missing message disables the swatch. With a custom row, a
/// secondary click on a hue shows its commands.
pub(super) fn palette_swatches<'a>(
    palette: &Palette,
    hues: Hues,
    [ink, no_fill]: [(bool, Option<Message>); 2],
    chosen: impl Fn(Paint) -> (bool, Option<Message>),
    custom: Option<Element<'a, Message>>,
) -> container::Container<'a, Message> {
    let canvas_theme = palette.canvas;
    let presets = if custom.is_some() {
        Presets::Toolbar
    } else {
        Presets::Plain
    };
    let rows = column![
        paper_label("STRONG", canvas_theme),
        hue_row(palette, Row::Strong, hues, SWATCH, ink, presets, |hue| {
            chosen(Paint::Palette(hue, Row::Strong))
        }),
        paper_label("TINT", canvas_theme),
        hue_row(palette, Row::Tint, hues, SWATCH, no_fill, presets, |hue| {
            chosen(Paint::Palette(hue, Row::Tint))
        }),
    ]
    .push(custom)
    .spacing(5);
    paper(rows, canvas_theme)
}

/// The box for typing a hexadecimal, RGB or OKLCH color, with its accessible
/// id and name, and its button's id, name and label.
pub(super) fn color_box<'a>(
    (id, name): (&'static str, &'static str),
    value: &'a str,
    invalid: bool,
    on_input: impl Fn(String) -> Message + 'a,
    submit: Message,
    (button_id, button_name, label): (&'static str, &'static str, &'static str),
) -> Element<'a, Message> {
    let input = row![
        text("Color").size(12).style(muted_text),
        reshiki::accessibility::text_input(id, name, "#1F4E79 · 31, 78, 121 · oklch(…)", value)
            .style(move |theme, status| {
                let mut style = crate::appearance::input_style(theme, status);
                if invalid {
                    style.border.color = theme.palette().danger;
                }
                style
            })
            .on_input(on_input)
            .on_submit(submit.clone())
            .size(12)
            .padding(6)
            .width(Length::Fill),
        reshiki::accessibility::button(button_id, button_name, text(label).size(12))
            .padding([6, 10])
            .style(crate::appearance::secondary)
            .on_press(submit),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    column![input]
        .push(invalid.then(|| text(HINT).size(11).style(text::danger)))
        .spacing(4)
        .into()
}

/// A color popover's card.
pub(super) fn card<'a>(body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(body)
        .width(WIDTH)
        .padding(12)
        .style(surface)
        .into()
}

/// Ink (Strong row) or no fill (Tint row), then the row's eight hues. Each
/// entry is (current, message); a missing message disables the swatch.
pub(super) fn palette_row<'a>(
    palette: &Palette,
    row: Row,
    hues: Hues,
    size: f32,
    first: (bool, Option<Message>),
    hue: impl Fn(Hue) -> (bool, Option<Message>),
) -> Element<'a, Message> {
    hue_row(palette, row, hues, size, first, Presets::Plain, hue)
}

/// Where a row of theme colors sits. Only one toolbar or direct popover is open
/// at a time, so their swatches can have fixed accessible ids; panels repeat
/// rows, so theirs have none.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Presets {
    Plain,
    /// The picker opened on a clicked object.
    Direct,
    /// Hues also show their commands on a secondary click.
    Toolbar,
}

/// A linked color in accessible ids, as "strong-teal".
fn swatch_key(hue: Hue, row: Row) -> String {
    format!("{}-{}", row.name(), hue.name()).to_lowercase()
}

/// [`palette_row`] for any place.
fn hue_row<'a>(
    palette: &Palette,
    row: Row,
    hues: Hues,
    size: f32,
    first: (bool, Option<Message>),
    presets: Presets,
    hue: impl Fn(Hue) -> (bool, Option<Message>),
) -> Element<'a, Message> {
    let canvas_theme = palette.canvas;
    let id = |key: &str| (presets != Presets::Plain).then(|| format!("color-preset-{key}"));
    let (active, message) = first;
    let first = match row {
        Row::Strong => swatch(
            id("ink"),
            Some(palette.rgb(Paint::Ink)),
            canvas_theme,
            size,
            active,
            "Ink · black on the light canvas, white on the dark one".into(),
            message,
        ),
        Row::Tint => {
            let paper = matches!(
                message,
                Some(Message::ColorStudio(StudioAction::Preset(Paint::Paper)))
            );
            let label = if paper {
                "Paper · the canvas color"
            } else if matches!(
                message,
                Some(
                    Message::ClearHighlights
                        | Message::ColorStudio(StudioAction::Clear(ColorScope::Highlights))
                )
            ) {
                "Clear highlights"
            } else {
                "No fill"
            };
            swatch(
                id(if paper { "paper" } else { "clear" }),
                paper.then(|| palette.rgb(Paint::Paper)),
                canvas_theme,
                size,
                active,
                label.into(),
                message,
            )
        }
    };
    let swatches = Hue::ALL.into_iter().map(|h| {
        let (active, message) = hue(h);
        let swatch = swatch(
            id(&swatch_key(h, row)),
            Some(palette.swatch(h, row)),
            canvas_theme,
            size,
            active,
            format!("{} · {} · {}°", h.name(), row.name(), hues.get(h)),
            message,
        );
        if presets == Presets::Toolbar {
            studio::inspectable(swatch, studio::Item::Paint(Paint::Palette(h, row)))
        } else {
            swatch
        }
    });
    iced::widget::row(std::iter::once(first).chain(swatches))
        .spacing(size / 4.)
        .into()
}

/// The palette sits on the canvas color, so Ink and tints read as in the drawing.
pub(super) fn paper<'a>(
    content: impl Into<Element<'a, Message>>,
    canvas_theme: CanvasTheme,
) -> container::Container<'a, Message> {
    let background = crate::appearance::from_rgb(canvas_theme.background());
    container(content)
        .padding([8, 9])
        .width(Length::Fill)
        .style(move |theme| container::Style {
            background: Some(background.into()),
            border: Border {
                color: crate::appearance::panel_colors(theme).border,
                width: 1.,
                radius: 8.into(),
            },
            ..Default::default()
        })
}

pub(super) fn paper_text(canvas_theme: CanvasTheme) -> Color {
    if canvas_theme.is_dark() {
        Color::from_rgba8(227, 235, 232, 0.75)
    } else {
        Color::from_rgba8(23, 33, 30, 0.7)
    }
}

fn paper_label(label: &str, canvas_theme: CanvasTheme) -> iced::widget::Text<'_> {
    text(label).size(10).color(paper_text(canvas_theme))
}

/// A color square; None draws "no color" on the canvas color.
fn swatch_body<'a>(rgb: Option<Rgb>, size: f32, enabled: bool) -> Element<'a, Message> {
    match rgb {
        Some(_) => Space::new().width(size).height(size).into(),
        None => canvas(NoColor(if enabled { 1. } else { 0.3 }))
            .width(size)
            .height(size)
            .into(),
    }
}

/// One color button; an `id` makes it reachable by keyboard and assistive tools.
fn swatch<'a>(
    id: Option<String>,
    rgb: Option<Rgb>,
    canvas_theme: CanvasTheme,
    size: f32,
    current: bool,
    name: String,
    message: Option<Message>,
) -> Element<'a, Message> {
    let fill = crate::appearance::from_rgb(rgb.unwrap_or(canvas_theme.background()));
    let body = swatch_body(rgb, size, message.is_some());
    let style = move |theme: &Theme, status: button::Status| button::Style {
        background: Some(
            if status == button::Status::Disabled {
                Color { a: 0.3, ..fill }
            } else {
                fill
            }
            .into(),
        ),
        border: outline(theme, current, 6.),
        ..Default::default()
    };
    let control: Element<'a, Message> = match id {
        Some(id) => reshiki::accessibility::button(id, name.clone(), body)
            .checked(current)
            .padding(0)
            .style(style)
            .on_press_maybe(message)
            .into(),
        None => button(body)
            .padding(0)
            .style(style)
            .on_press_maybe(message)
            .into(),
    };
    hover_hint(control, name, tooltip::Position::Bottom).into()
}

pub(super) fn outline(theme: &Theme, current: bool, radius: f32) -> Border {
    Border {
        color: if current {
            theme.palette().primary
        } else {
            Color::from_rgba8(128, 128, 128, 0.45)
        },
        width: if current { 2.5 } else { 1. },
        radius: radius.into(),
    }
}

fn empty_border() -> Border {
    Border {
        color: Color::from_rgba8(128, 128, 128, 0.35),
        width: 1.,
        radius: 6.into(),
    }
}

fn flat(rgb: Rgb) -> container::Style {
    container::Style {
        background: Some(crate::appearance::from_rgb(rgb).into()),
        ..Default::default()
    }
}

fn link(label: &str, message: Message) -> button::Button<'_, Message> {
    button(text(label).size(12))
        .padding([4, 4])
        .style(link_style)
        .on_press(message)
}

fn link_style(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        text_color: if status == button::Status::Hovered {
            theme.palette().text
        } else {
            theme.palette().primary
        },
        ..Default::default()
    }
}

pub(super) fn surface(theme: &Theme) -> container::Style {
    crate::appearance::panel_surface(
        theme,
        10.,
        iced::Shadow {
            color: Color::BLACK.scale_alpha(0.18),
            offset: iced::Vector::new(0., 5.),
            blur_radius: 18.,
        },
    )
}

/// A red diagonal at this opacity: no color.
struct NoColor(f32);
impl<M> canvas::Program<M> for NoColor {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        frame.stroke(
            &canvas::Path::line(Point::new(3., h - 3.), Point::new(w - 3., 3.)),
            canvas::Stroke::default()
                .with_width(1.5)
                .with_color(Color::from_rgba8(178, 58, 54, self.0)),
        );
        vec![frame.into_geometry()]
    }
}

/// A tint box, a bond and an N label in one hue on one canvas.
struct HuePreview {
    background: Rgb,
    strong: Rgb,
    tint: Rgb,
}
impl<M> canvas::Program<M> for HuePreview {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        use crate::appearance::from_rgb;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let strong = from_rgb(self.strong);
        let paper = canvas::Path::rounded_rectangle(
            Point::new(0.5, 0.5),
            iced::Size::new(bounds.width - 1., bounds.height - 1.),
            6.into(),
        );
        frame.fill(&paper, from_rgb(self.background));
        // Edged like the palette box, so the light canvas shows on the white popover.
        frame.stroke(
            &paper,
            canvas::Stroke::default()
                .with_width(1.)
                .with_color(crate::appearance::themed(
                    theme,
                    Color::from_rgb8(214, 220, 226),
                )),
        );
        frame.fill(
            &canvas::Path::rounded_rectangle(
                Point::new(8., 8.),
                iced::Size::new(44., 28.),
                4.into(),
            ),
            from_rgb(self.tint),
        );
        frame.stroke(
            &canvas::Path::line(Point::new(62., 30.), Point::new(88., 14.)),
            canvas::Stroke::default().with_width(3.).with_color(strong),
        );
        frame.fill_text(canvas::Text {
            content: "N".into(),
            position: Point::new(94., 10.),
            size: 20.into(),
            color: strong,
            ..Default::default()
        });
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests;
