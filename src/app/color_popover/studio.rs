//! The rich picker and color library of the color popover, and the picker for
//! a custom background in Settings. Opening, browsing and dragging only change
//! a draft; Apply is one edit and one Undo step.
use super::super::color_editor::{self, Editor};
use super::super::document_tab::TabId;
use super::super::icons::{Glyph, Icon};
use super::super::theme_generator;
use super::super::typography::ColorScope;
use super::super::workspace::{control, hover_hint, muted_text};
use super::super::{App, Message, key_object};
use super::entry::Entry;
use super::{
    Action, INPUT, Menu, Presets, SWATCH, card, empty_border, hue_row, outline, paper, paper_text,
    swatch, swatch_body, swatch_key,
};
use iced::widget::{
    Space, button, canvas, column, container, mouse_area, row, scrollable, text, tooltip,
};
use iced::{Alignment, Color, Element, Length, Task, Theme};
use reshiki::canvas_theme::CanvasTheme;
use reshiki::color_contrast::Rgb;
use reshiki::palette::{Color as Paint, Hue, Hues, Palette, RECENT_LIMIT, Row, Tones, hex};
use reshiki::typography::StyleChange;
use std::cell::RefCell;
use std::rc::Rc;

const NAME: &str = "color-swatch-name";
const NAME_LIMIT: usize = 40;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Library {
    #[default]
    Recent,
    Document,
    Saved,
}

/// A color whose commands show under the swatches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Paint(Paint),
    Saved(Rgb),
}

/// What Apply changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The selection, at the current color scope.
    Selection,
    /// Every use of this color in the drawing.
    Uses(Paint),
    /// A saved swatch; artwork that used it keeps its color.
    Saved(Rgb),
    /// A panel's custom color field.
    Entry(Entry),
}

#[derive(Debug, Clone)]
pub enum StudioAction {
    /// Open the picker from the drawing for a scope, on `only` these objects
    /// or on the whole selection.
    Edit {
        scope: ColorScope,
        only: Option<Vec<u64>>,
    },
    /// Open the picker.
    Pick(Target),
    Editor(color_editor::Action),
    /// Use a color shown in the picker on its target, and finish.
    Preset(Paint),
    /// Remove the scope's fill or highlight there, and finish.
    Clear(ColorScope),
    /// Return an atom's label to its theme color.
    UseThemeColor(u64),
    /// Pick the clicked shape's other color, its line or its fill.
    Part(ColorScope),
    /// Take the next click on the drawing as the picker's color.
    Sample,
    Apply,
    /// Leave the picker without a change.
    Cancel,
    Library(Library),
    /// Show a swatch's commands without using it.
    Inspect(Item),
    /// Name this color to save it, or rename it.
    BeginSave(Rgb),
    Name(String),
    Save,
    Remove(Rgb),
    /// Leave the selected shapes unfilled.
    ClearFill,
    /// Exchange the selected shapes' line and fill colors.
    SwapShape,
    /// Open or close the picker for a custom background in Settings.
    Background,
    BackgroundEditor(color_editor::Action),
}

struct Session {
    editor: Editor,
    target: Target,
    /// Opened from the drawing's menu, so finishing returns to the drawing.
    direct: bool,
    /// The target's paint and the color it showed on opening. Applying that
    /// color again changes nothing, so theme links and mixed colors stay.
    opened: Option<(Paint, Rgb)>,
    /// The paint the eyedropper took, until its color is edited.
    sampled: Option<Paint>,
    /// The picker to return to after this one.
    back: Option<Box<Session>>,
}

impl Session {
    /// The target's own paint, while the picker still shows its color.
    fn kept(&self) -> Option<Paint> {
        self.opened
            .filter(|(_, rgb)| self.sampled.is_none() && *rgb == self.editor.color())
            .map(|(paint, _)| paint)
    }
}

/// What a drawing menu's picker changed for its target alone.
struct Restore {
    scope: ColorScope,
    selection: Option<(Vec<u64>, SelectedBond, key_object::State)>,
}
type SelectedBond = Option<((u64, u64), u64)>;

type UsesKey = (TabId, u64, u64);
type Uses = Rc<[(Paint, usize)]>;

#[derive(Default)]
pub(in crate::app) struct Studio {
    session: Option<Session>,
    library: Library,
    /// The inspected swatch and the revision it was inspected at: using a
    /// color shows the current one's commands again.
    inspect: Option<(Item, u64)>,
    naming: Option<(String, Rgb)>,
    /// Put back when the picker closes, however it closes.
    restore: Option<Restore>,
    /// The last picker. Whether lightness is locked, and the color model, carry over.
    editor: Option<Editor>,
    /// The drawing's colors at one revision.
    uses: RefCell<Option<(UsesKey, Uses)>>,
    background: Option<Editor>,
}
impl Studio {
    /// End the open picker, keeping how it was set up for the next one.
    fn finish(&mut self) -> Option<Session> {
        let session = self.session.take()?;
        self.editor = Some(session.editor.clone());
        Some(session)
    }
    pub(super) fn picking(&self) -> bool {
        self.session.is_some()
    }
    /// The panel field being picked for, also while a color is edited from its
    /// library.
    pub(super) fn entry(&self) -> Option<Entry> {
        let mut session = self.session.as_ref()?;
        while let Some(back) = &session.back {
            session = back;
        }
        match session.target {
            Target::Entry(entry) => Some(entry),
            _ => None,
        }
    }
    pub(super) fn nested(&self) -> bool {
        self.picking() || self.naming.is_some()
    }
    pub(in crate::app) fn close_background(&mut self) {
        self.background = None;
    }
}

pub(in crate::app) fn fillable(graphic: &reshiki::graphics::Graphic) -> bool {
    graphic.closed_shape() && graphic.cycle.is_none()
}

fn studio(action: StudioAction) -> Message {
    Message::ColorStudio(action)
}
fn pick(paint: Paint) -> Message {
    Message::TextStyle(StyleChange::Color(paint))
}
fn uses_label(count: usize) -> String {
    format!("{count} use{}", if count == 1 { "" } else { "s" })
}

impl App {
    pub(in crate::app) fn color_studio_action(&mut self, action: StudioAction) -> Task<Message> {
        match action {
            StudioAction::Edit { scope, only } => {
                self.close_style_menu();
                self.color_studio.restore = Some(Restore {
                    scope: self.tab.color_scope,
                    selection: only.is_some().then(|| {
                        (
                            self.tab.selected.clone(),
                            self.tab.selected_bond,
                            self.tab.key_object.clone(),
                        )
                    }),
                });
                if let Some(ids) = only {
                    let bond = match ids.as_slice() {
                        [a, b] => self.tab.doc.bonds.iter().find(|bond| bond.connects(*a, *b)),
                        _ => None,
                    }
                    .map(|bond| ((bond.a, bond.b), self.tab.file_epoch));
                    self.set_selection(ids);
                    self.tab.selected_bond = bond;
                }
                self.set_color_scope(scope);
                self.open_picker(Target::Selection, true);
            }
            StudioAction::Pick(target) => {
                if matches!(target, Target::Entry(_)) {
                    self.close_style_menu();
                }
                let direct = !matches!(self.style_menu, Some(Menu::Color { .. }));
                self.open_picker(target, direct);
            }
            StudioAction::Editor(action) => {
                if let Some(session) = &mut self.color_studio.session
                    && session.editor.update(action).is_some()
                {
                    session.sampled = None;
                }
            }
            StudioAction::Preset(paint) => {
                let task = match self.color_studio.session.as_ref().map(|s| s.target) {
                    Some(Target::Entry(entry)) => return self.paint_entry(entry, paint),
                    Some(Target::Uses(old)) => {
                        self.replace_uses(old, paint);
                        Task::none()
                    }
                    _ => self.update(pick(paint)),
                };
                return Task::batch([task, self.leave_picker()]);
            }
            StudioAction::Clear(scope) => {
                let task = self.update(match scope {
                    ColorScope::Rings => Message::ClearRingFill,
                    ColorScope::Highlights => Message::ClearHighlights,
                    _ => studio(StudioAction::ClearFill),
                });
                return Task::batch([task, self.leave_picker()]);
            }
            StudioAction::UseThemeColor(id) => self.restore_atom_color(id),
            StudioAction::Part(scope) => {
                self.set_color_scope(scope);
                self.open_picker(Target::Selection, true);
            }
            StudioAction::Sample => {
                use super::super::color_pick::{Field, Pane};
                if let Some(session) = &self.color_studio.session {
                    let field = match self.theme_row(session.target) {
                        Row::Tint => Field::Fill,
                        Row::Strong => Field::Stroke,
                    };
                    self.arm_color_pick(Pane::Studio, field);
                }
            }
            StudioAction::Apply => return self.apply_picked_color(),
            StudioAction::Cancel => return self.leave_picker(),
            StudioAction::Library(library) => {
                self.color_studio.library = library;
                self.color_studio.inspect = None;
            }
            StudioAction::Inspect(item) => {
                self.color_studio.inspect = Some((item, self.tab.revision));
                self.color_studio.naming = None;
            }
            // Asking again must not reset the name being typed.
            StudioAction::BeginSave(rgb) if matches!(&self.color_studio.naming, Some((_, named)) if *named == rgb) =>
            {
                return iced::widget::operation::focus(NAME);
            }
            StudioAction::BeginSave(rgb) => {
                let name = self.saved_name(rgb).map_or_else(|| hex(rgb), str::to_owned);
                self.color_studio.naming = Some((name, rgb));
                return Task::batch([
                    iced::widget::operation::focus(NAME),
                    iced::widget::operation::select_all(NAME),
                ]);
            }
            StudioAction::Name(value) => {
                if let Some((name, _)) = &mut self.color_studio.naming {
                    *name = value.chars().take(NAME_LIMIT).collect();
                }
            }
            StudioAction::Save => self.save_named_color(),
            StudioAction::Remove(rgb) => {
                self.remove_saved_color(rgb);
                self.color_studio.inspect = None;
            }
            StudioAction::ClearFill => self.clear_shape_fill(),
            StudioAction::SwapShape => {
                self.swap_shape_colors();
                if self.color_studio.picking() {
                    return self.leave_picker();
                }
            }
            StudioAction::Background => {
                self.color_studio.background = match self.color_studio.background {
                    Some(_) => None,
                    None => Some(Editor::new(
                        self.appearance.custom_background,
                        self.tab.doc.canvas_theme,
                        self.theme_lightness(Row::Tint),
                    )),
                };
            }
            StudioAction::BackgroundEditor(action) => {
                if let Some(editor) = &mut self.color_studio.background {
                    editor.update(action);
                }
            }
        }
        Task::none()
    }

    fn open_picker(&mut self, target: Target, direct: bool) {
        let palette = Palette::of(&self.tab.doc);
        let paint = match target {
            Target::Selection => self.current_selection_color(),
            Target::Uses(paint) => Some(paint),
            Target::Saved(rgb) => Some(Paint::Custom(rgb)),
            Target::Entry(entry) => self.entry_paint(entry),
        };
        let shown = paint.map(|paint| palette.rgb(paint));
        // A field can hold a typed color that is not applied yet.
        let current = match target {
            Target::Entry(entry) => self.entry_color(entry),
            _ => shown,
        };
        let rgb = current
            .or(self.tab.doc.recent_colors.first().copied())
            .unwrap_or_else(|| palette.swatch(Hue::Blue, Row::Strong));
        if !matches!(self.style_menu, Some(Menu::Color { .. })) {
            self.style_menu = Some(Menu::Color {
                invalid: false,
                edit: None,
            });
        }
        let theme_l = self.theme_lightness(self.theme_row(target));
        let studio = &mut self.color_studio;
        studio.naming = None;
        studio.inspect = None;
        let back = studio
            .finish()
            .filter(|_| target != Target::Selection)
            .map(Box::new);
        let mode = self.tab.doc.canvas_theme;
        let mut editor = studio
            .editor
            .clone()
            .unwrap_or_else(|| Editor::new(rgb, mode, theme_l));
        editor.set_color(rgb, mode, theme_l);
        studio.session = Some(Session {
            editor,
            target,
            direct: direct || back.as_ref().is_some_and(|back| back.direct),
            opened: paint.zip(shown),
            sampled: None,
            back,
        });
    }

    /// Take a paint from the drawing, with exactly the color it shows. It keeps
    /// its theme link until it is edited.
    pub(in crate::app) fn sample_studio_paint(&mut self, paint: Paint) {
        let rgb = Palette::of(&self.tab.doc).rgb(paint);
        if let Some(session) = &mut self.color_studio.session {
            session
                .editor
                .update(color_editor::Action::HexInput(hex(rgb)));
            session.sampled = Some(paint);
        }
    }

    fn apply_picked_color(&mut self) -> Task<Message> {
        self.save_named_color();
        let Some(session) = &self.color_studio.session else {
            return Task::none();
        };
        let (target, rgb) = (session.target, session.editor.color());
        let (sampled, kept) = (session.sampled, session.kept());
        let paint = sampled.unwrap_or(Paint::Custom(rgb));
        let task = match target {
            Target::Selection | Target::Entry(_) if kept.is_some() => Task::none(),
            Target::Entry(entry) => return self.paint_entry(entry, paint),
            Target::Selection => self.update(pick(paint)),
            Target::Uses(old) => {
                if sampled.is_some() || Palette::of(&self.tab.doc).rgb(old) != rgb {
                    self.replace_uses(old, paint);
                }
                Task::none()
            }
            Target::Saved(old) => {
                // Another swatch has this color: stay, so it can be moved.
                if self.update_saved_color(old, rgb) {
                    Task::none()
                } else {
                    return Task::none();
                }
            }
        };
        let left = self.leave_picker();
        if let Target::Saved(_) = target {
            self.color_studio.inspect = Some((Item::Saved(rgb), self.tab.revision));
        }
        Task::batch([task, left])
    }

    /// Recolor every use of a color, which ends any picker it was opened from.
    fn replace_uses(&mut self, old: Paint, new: Paint) {
        self.replace_document_paint(old, new);
        self.sync_color_input();
        if let Some(session) = &mut self.color_studio.session {
            session.back = None;
        }
    }

    /// Save or rename the swatch being named, if any. A new swatch follows the
    /// picker, which may have moved on since the name was asked for.
    fn save_named_color(&mut self) {
        let Some((name, named)) = self.color_studio.naming.take() else {
            return;
        };
        let rgb = match &self.color_studio.session {
            Some(session) if self.saved_name(named).is_none() => session.editor.color(),
            _ => named,
        };
        let name = match name.trim() {
            typed if !typed.is_empty() && typed != hex(named) => typed.to_owned(),
            // An unnamed swatch must not rename one that has this color.
            _ => self.saved_name(rgb).map_or_else(|| hex(rgb), str::to_owned),
        };
        self.save_color(name, rgb);
        self.color_studio.library = Library::Saved;
        self.color_studio.inspect = Some((Item::Saved(rgb), self.tab.revision));
    }

    /// Back to the picker or swatches this one was opened from, or to the
    /// drawing when its menu opened it.
    pub(super) fn leave_picker(&mut self) -> Task<Message> {
        let studio = &mut self.color_studio;
        studio.naming = None;
        studio.inspect = None;
        let Some(session) = studio.finish() else {
            return Task::none();
        };
        if let Some(back) = session.back {
            studio.session = Some(*back);
        } else if session.direct {
            self.close_style_menu();
            return super::super::focus_drawing();
        }
        Task::none()
    }

    /// Escape leaves the name field first, then the picker.
    pub(super) fn leave_studio(&mut self) -> Task<Message> {
        if self.color_studio.naming.take().is_some() {
            return Task::none();
        }
        self.leave_picker()
    }

    pub(super) fn close_studio(&mut self) {
        if self.picking_studio_color() {
            self.cancel_color_pick();
        }
        let studio = &mut self.color_studio;
        studio.finish();
        studio.naming = None;
        studio.inspect = None;
        let Some(restore) = studio.restore.take() else {
            return;
        };
        self.tab.color_scope = restore.scope;
        if let Some((ids, bond, key)) = restore.selection {
            self.set_selection(ids);
            self.tab.selected_bond = bond;
            self.tab.key_object = key;
        }
        self.sync_color_input();
    }

    fn saved_name(&self, rgb: Rgb) -> Option<&str> {
        self.saved_colors()
            .iter()
            .find(|saved| saved.rgb == rgb)
            .map(|saved| saved.name.as_str())
    }

    /// The drawing's colors, scanned once for each revision.
    pub(in crate::app) fn color_uses(&self) -> Uses {
        let key = (self.tab.id, self.tab.file_epoch, self.tab.revision);
        let mut cached = self.color_studio.uses.borrow_mut();
        match &*cached {
            Some((at, uses)) if *at == key => uses.clone(),
            _ => {
                let uses: Uses = self.document_colors().into();
                *cached = Some((key, uses.clone()));
                uses
            }
        }
    }
    pub(in crate::app) fn uses_of(&self, paint: Paint) -> usize {
        self.color_uses()
            .iter()
            .find(|(color, _)| *color == paint)
            .map_or(0, |(_, count)| *count)
    }

    /// The fills of the selected shapes that can have one.
    fn selected_fills(&self) -> impl Iterator<Item = Option<Paint>> + '_ {
        self.selected_styled_graphics()
            .filter(|g| fillable(g))
            .map(|g| g.style.fill)
    }
    pub(super) fn shapes_unfilled(&self) -> bool {
        self.tab.color_scope == ColorScope::Fill && {
            let mut fills = self.selected_fills().peekable();
            fills.peek().is_some() && fills.all(|fill| fill.is_none())
        }
    }

    /// The theme row that suits a target: Tint for areas, Strong for lines and
    /// text. It sets the picker's lightness, swatches, contrast and samples.
    fn theme_row(&self, target: Target) -> Row {
        let fill = match target {
            Target::Uses(Paint::Palette(_, row)) => return row,
            Target::Entry(entry) => entry.is_fill(),
            _ => matches!(
                self.tab.color_scope,
                ColorScope::Fill | ColorScope::Rings | ColorScope::Highlights
            ),
        };
        if fill { Row::Tint } else { Row::Strong }
    }
    /// What Apply would show on the Light and Dark canvases, or None where only
    /// the current canvas is known.
    fn canvas_colors(&self, session: &Session) -> Option<[Rgb; 2]> {
        let doc = &self.tab.doc;
        let paint = match (session.target, session.sampled) {
            (Target::Selection | Target::Uses(_) | Target::Entry(_), Some(paint)) => paint,
            _ => match session.kept() {
                // Automatic colors follow the theme, but show as exact ones.
                Some(_) if matches!(session.target, Target::Entry(Entry::OrbitalPhase(..))) => {
                    return None;
                }
                Some(paint @ Paint::Custom(_))
                    if session.target == Target::Selection
                        && self.uses_of(paint) == 0
                        && doc.atoms.iter().any(|atom| {
                            self.tab.selected.contains(&atom.id) && self.atom_paint(atom) == paint
                        }) =>
                {
                    return None;
                }
                Some(paint) => paint,
                None => Paint::Custom(session.editor.color()),
            },
        };
        Some([CanvasTheme::Light, CanvasTheme::Dark].map(|c| Palette::in_mode(doc, c).rgb(paint)))
    }
    fn theme_lightness(&self, row: Row) -> f64 {
        Tones::of(&self.tab.doc, self.tab.doc.canvas_theme).lightness(row)
    }

    /// The line and fill of the shape being picked for, when it can have both.
    fn shape_parts(&self) -> Option<(Paint, Option<Paint>)> {
        if !matches!(self.tab.color_scope, ColorScope::Stroke | ColorScope::Fill) {
            return None;
        }
        self.selected_styled_graphics()
            .find(|g| fillable(g) && !g.is_fill_only_path())
            .map(|g| (g.style.stroke, g.style.fill))
    }

    /// Height left for a popover's scrolling part beside `fixed` other rows.
    pub(super) fn popover_room(&self, fixed: f32) -> f32 {
        (self.window_size.height - fixed).max(180.)
    }

    /// Uses a color: at once on the picker's target, or on the selection.
    fn use_paint(&self, paint: Paint) -> Message {
        if self.color_studio.picking() {
            studio(StudioAction::Preset(paint))
        } else {
            pick(paint)
        }
    }

    /// Recent, Document and Saved colors on the palette's paper.
    pub(super) fn color_library(&self, current: Option<Paint>) -> Element<'_, Message> {
        let canvas_theme = self.tab.doc.canvas_theme;
        let palette = Palette::of(&self.tab.doc);
        let picking = self.color_studio.picking();
        let shown = self.color_studio.library;
        let tabs = [
            (Library::Recent, "color-library-recent", "Recent"),
            (Library::Document, "color-library-document", "Document"),
            (Library::Saved, "color-library-saved", "Saved"),
        ]
        .map(|(library, id, label)| {
            let active = library == shown;
            reshiki::accessibility::button(id, format!("{label} colors"), text(label).size(11))
                .checked(active)
                .padding([2, 6])
                .style(move |theme: &Theme, _| button::Style {
                    text_color: paper_text(canvas_theme),
                    border: iced::Border {
                        width: if active { 1.5 } else { 0. },
                        ..outline(theme, active, 5.)
                    },
                    ..Default::default()
                })
                .on_press(studio(StudioAction::Library(library)))
                .into()
        });
        let mut head = row(tabs).spacing(2).align_y(Alignment::Center);
        // The picker has its own Save swatch command.
        if shown == Library::Saved && !picking {
            let unsaved = current
                .map(|paint| palette.rgb(paint))
                .filter(|&rgb| self.saved_name(rgb).is_none());
            head = head.push(Space::new().width(Length::Fill)).push(add_chip(
                canvas_theme,
                20.,
                "color-library-save",
                if unsaved.is_some() {
                    "Save the current color"
                } else if current.is_some() {
                    "The current color is already saved"
                } else {
                    "Select one color to save it"
                },
                unsaved.map(|rgb| studio(StudioAction::BeginSave(rgb))),
            ));
        }
        let entries: Vec<Element<'_, Message>> = match shown {
            Library::Recent => {
                let recent = &self.tab.doc.recent_colors;
                let add = (!picking).then(|| {
                    add_chip(
                        canvas_theme,
                        SWATCH,
                        "color-add-custom",
                        "Type a custom color below",
                        Some(Message::StyleMenu(Action::AddCustom)),
                    )
                });
                let chips = (0..RECENT_LIMIT).map(|i| match recent.get(i) {
                    Some(&rgb) => chip(
                        rgb,
                        current == Some(Paint::Custom(rgb)),
                        self.use_paint(Paint::Custom(rgb)),
                    ),
                    None => container(Space::new().width(SWATCH).height(SWATCH))
                        .style(|_| container::Style {
                            border: empty_border(),
                            ..Default::default()
                        })
                        .into(),
                });
                let chips = row(add.into_iter().chain(chips)).spacing(SWATCH / 4.);
                return column![head, chips].spacing(5).into();
            }
            Library::Document => self
                .color_uses()
                .iter()
                .map(|&(paint, count)| {
                    let kind = match paint {
                        Paint::Palette(..) => "linked to the theme",
                        _ => "stays exact",
                    };
                    let name = paint.name();
                    named_color(
                        canvas_theme,
                        palette.rgb(paint),
                        current == Some(paint),
                        format!("{name} · {kind} · {}", uses_label(count)),
                        (name, Some(count)),
                        self.use_paint(paint),
                        Item::Paint(paint),
                    )
                })
                .collect(),
            Library::Saved => self
                .saved_colors()
                .iter()
                .map(|saved| {
                    let paint = Paint::Custom(saved.rgb);
                    named_color(
                        canvas_theme,
                        saved.rgb,
                        current == Some(paint),
                        format!("{} · {}", saved.name, hex(saved.rgb)),
                        (saved.name.clone(), None),
                        self.use_paint(paint),
                        Item::Saved(saved.rgb),
                    )
                })
                .collect(),
        };
        let colors: Element<'_, Message> = if entries.is_empty() {
            text(if shown == Library::Saved {
                "No saved colors yet"
            } else {
                "Only ink so far"
            })
            .size(11)
            .height(SWATCH)
            .align_y(Alignment::Center)
            .color(paper_text(canvas_theme))
            .into()
        } else {
            let mut rows = column![].spacing(2);
            let mut entries = entries.into_iter();
            while let Some(first) = entries.next() {
                let second = entries
                    .next()
                    .unwrap_or_else(|| Space::new().width(Length::Fill).into());
                rows = rows.push(row![first, second].spacing(6));
            }
            // Part of the next row shows that there are more.
            container(scrollable(rows).spacing(4))
                .max_height(if picking { 60. } else { 88. })
                .into()
        };
        column![head, colors].spacing(5).into()
    }

    /// The swatch whose commands were asked for, until the drawing changes.
    fn inspected(&self) -> Option<Item> {
        let (item, at) = self.color_studio.inspect?;
        (at == self.tab.revision).then_some(item)
    }

    /// A color's name and its commands.
    fn item_commands(&self, item: Item, inspected: bool) -> (String, Vec<Element<'_, Message>>) {
        let mut links = vec![];
        let mut link = |id: &'static str, label: String, message: Message| {
            links.push(command_link(id, label, message));
        };
        let name = match item {
            Item::Paint(paint) => {
                if inspected {
                    link("color-use", "Use".into(), self.use_paint(paint));
                }
                let count = self.uses_of(paint);
                let editing = self
                    .color_studio
                    .session
                    .as_ref()
                    .is_some_and(|session| session.target == Target::Uses(paint));
                if !editing && (count > 1 || count == 1 && inspected) {
                    link(
                        "color-edit-uses",
                        format!("Edit {}…", uses_label(count)),
                        studio(StudioAction::Pick(Target::Uses(paint))),
                    );
                }
                match paint {
                    Paint::Palette(hue, row) => link(
                        "color-edit-theme",
                        "Edit in theme…".into(),
                        edit_in_theme(theme_generator::Target::Swatch(hue, row)),
                    ),
                    // The picker saves its own color, not this one.
                    Paint::Custom(rgb)
                        if self.saved_name(rgb).is_none() && !self.color_studio.picking() =>
                    {
                        link(
                            "color-save",
                            "Save…".into(),
                            studio(StudioAction::BeginSave(rgb)),
                        )
                    }
                    _ => {}
                }
                paint.name()
            }
            Item::Saved(rgb) => {
                link(
                    "color-use",
                    "Use".into(),
                    self.use_paint(Paint::Custom(rgb)),
                );
                link(
                    "color-edit-saved",
                    "Edit…".into(),
                    studio(StudioAction::Pick(Target::Saved(rgb))),
                );
                link(
                    "color-rename",
                    "Rename…".into(),
                    studio(StudioAction::BeginSave(rgb)),
                );
                link(
                    "color-remove",
                    "Remove".into(),
                    studio(StudioAction::Remove(rgb)),
                );
                self.saved_name(rgb).unwrap_or_default().to_owned()
            }
        };
        (name, links)
    }

    /// The commands of the inspected or current color.
    pub(super) fn color_commands(&self, current: Option<Paint>) -> Element<'_, Message> {
        let inspected = self.inspected();
        let (label, mut links) = match inspected.or(current.map(Item::Paint)) {
            Some(item) => self.item_commands(item, inspected.is_some()),
            None => (String::from("Mixed or no color"), vec![]),
        };
        if matches!(self.tab.color_scope, ColorScope::Stroke | ColorScope::Fill)
            && self.selected_fills().any(|fill| fill.is_some())
        {
            links.push(command_link(
                "color-swap",
                "Swap line and fill".into(),
                studio(StudioAction::SwapShape),
            ));
        }
        let picker = reshiki::accessibility::button(
            "color-picker-open",
            "Open the color picker",
            text("Color picker…").size(12),
        )
        .padding([5, 9])
        .style(crate::appearance::secondary)
        .on_press(studio(StudioAction::Pick(Target::Selection)));
        let mut body = column![
            row![
                text(label).size(12).width(Length::Fill),
                hover_hint(
                    picker,
                    "Choose any custom color; nothing changes until Apply",
                    tooltip::Position::Top
                )
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        ]
        .spacing(4);
        if let Some(naming) = self.naming_row() {
            body = body.push(naming);
        } else if !links.is_empty() {
            body = body.push(row(links).spacing(8).wrap());
        }
        body.into()
    }

    fn naming_row(&self) -> Option<Element<'_, Message>> {
        let (name, _) = self.color_studio.naming.as_ref()?;
        Some(
            row![
                reshiki::accessibility::text_input(NAME, "Swatch name", "Name", name)
                    .style(crate::appearance::input_style)
                    .on_input(|name| studio(StudioAction::Name(name)))
                    .on_submit(studio(StudioAction::Save))
                    .size(12)
                    .padding(6)
                    .width(Length::Fill),
                reshiki::accessibility::button(
                    "color-save-name",
                    "Save this swatch",
                    text("Save").size(12)
                )
                .padding([6, 10])
                .style(crate::appearance::secondary)
                .on_press(studio(StudioAction::Save)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        )
    }

    /// The rich picker, or None while the swatches show.
    pub(super) fn picker_card(&self) -> Option<Element<'_, Message>> {
        let session = self.color_studio.session.as_ref()?;
        let (title, detail, apply) = match session.target {
            Target::Selection => (
                "Custom color",
                self.tab.color_scope.to_string(),
                String::from("Apply"),
            ),
            Target::Uses(paint) => {
                let uses = uses_label(self.uses_of(paint));
                (
                    "Edit every use",
                    format!("{} · {uses}", paint.name()),
                    format!("Apply to {uses}"),
                )
            }
            Target::Saved(rgb) => (
                "Edit swatch",
                self.saved_name(rgb).unwrap_or_default().to_owned(),
                String::from("Save"),
            ),
            Target::Entry(entry) => (entry.title(), String::new(), String::from("Apply")),
        };
        let save: Element<'_, Message> =
            if matches!(session.target, Target::Selection | Target::Entry(_))
                && self.color_studio.naming.is_none()
            {
                command_link(
                    "color-picker-save",
                    "Save swatch…".into(),
                    studio(StudioAction::BeginSave(session.editor.color())),
                )
            } else {
                Space::new().into()
            };
        // The toolbar's picker is one step from the same swatches.
        let library = (matches!(session.target, Target::Uses(_) | Target::Entry(_))
            || session.direct && session.target == Target::Selection)
            .then(|| self.picker_library(session.target));
        let parts = self
            .shape_parts()
            .filter(|_| session.direct && session.target == Target::Selection);
        let head: Element<'_, Message> = match parts {
            Some((line, fill)) => self.part_row(line, fill),
            None => row![
                text(title).size(13),
                text(detail).size(12).style(muted_text).width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into(),
        };
        let commands = self
            .inspected()
            .filter(|_| library.is_some() && self.color_studio.naming.is_none())
            .map(|item| {
                let (name, links) = self.item_commands(item, true);
                let name: Element<'_, Message> = text(name).size(12).style(muted_text).into();
                row(std::iter::once(name).chain(links))
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .wrap()
            });
        let naming = self.naming_row();
        // A theme color's uses become exact; editing the theme keeps them linked.
        let unlinks = match session.target {
            Target::Uses(Paint::Palette(hue, tone)) => Some(
                row![
                    text("An exact color unlinks these from the theme")
                        .size(11)
                        .style(muted_text)
                        .width(Length::Fill),
                    command_link(
                        "color-uses-theme",
                        "Edit in theme…".into(),
                        edit_in_theme(theme_generator::Target::Swatch(hue, tone)),
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            ),
            _ => None,
        };
        // Everything but the editor, which scrolls in the height left, so that
        // Apply stays visible at the smallest window size.
        let mut fixed = 112.;
        if library.is_some() {
            fixed += 142.;
        }
        match session.target {
            Target::Uses(_) => fixed += 31.,
            Target::Entry(entry) if !entry.needs_presets() => fixed -= 31.,
            _ => {}
        }
        if unlinks.is_some() {
            fixed += 40.;
        }
        // The commands can take two lines.
        if commands.is_some() {
            fixed += 62.;
        }
        if naming.is_some() {
            fixed += 38.;
        }
        let body = column![
            row![
                container(head).width(Length::Fill),
                hover_hint(
                    reshiki::accessibility::button(
                        "color-picker-sample",
                        "Pick a color from the drawing",
                        canvas(Glyph(Icon::Eyedropper, true)).width(20).height(20),
                    )
                    .padding(3)
                    .style(control(false))
                    .on_press(studio(StudioAction::Sample)),
                    "Pick a color from the drawing",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .push(library)
        .push(commands)
        .push(unlinks)
        .push(
            container(scrollable(
                self.canvas_colors(session)
                    .map_or_else(
                        || session.editor.view(),
                        |colors| {
                            let fill = self.theme_row(session.target) == Row::Tint;
                            session.editor.view_on_both(fill, colors)
                        },
                    )
                    .map(|action| studio(StudioAction::Editor(action))),
            ))
            .max_height(self.popover_room(fixed)),
        )
        .push(naming)
        .push(picker_foot(
            save,
            studio(StudioAction::Cancel),
            ("color-picker-apply", apply, studio(StudioAction::Apply)),
        ))
        .spacing(10);
        Some(card(body))
    }

    /// A shape's line and fill, each picked in turn, and what can be done with
    /// a fill in one click.
    fn part_row(&self, line: Paint, fill: Option<Paint>) -> Element<'_, Message> {
        let palette = Palette::of(&self.tab.doc);
        let part =
            |id: &'static str, label: &'static str, scope: ColorScope, paint: Option<Paint>| {
                let active = self.tab.color_scope == scope;
                reshiki::accessibility::button(
                    id,
                    format!("{label} color"),
                    row![
                        dot(paint.map(|paint| palette.rgb(paint)), 14.),
                        text(label).size(12)
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .checked(active)
                .padding([4, 7])
                .style(control(active))
                .on_press(studio(StudioAction::Part(scope)))
            };
        let mut parts = row![
            part("color-part-line", "Line", ColorScope::Stroke, Some(line)),
            part("color-part-fill", "Fill", ColorScope::Fill, fill),
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        if fill.is_some() {
            parts = parts
                .push(command_link(
                    "color-part-swap",
                    "Swap".into(),
                    studio(StudioAction::SwapShape),
                ))
                .push(command_link(
                    "color-part-remove",
                    "Remove fill".into(),
                    studio(StudioAction::Clear(ColorScope::Fill)),
                ));
        }
        parts.into()
    }

    /// The theme's colors and the library: one click colors the target and
    /// finishes. Only the scope's row shows, or both for every use of a color,
    /// or none where the panel already has it.
    fn picker_library(&self, target: Target) -> Element<'_, Message> {
        let (current, uses) = match target {
            Target::Uses(paint) => (Some(paint), true),
            Target::Entry(entry) => (self.entry_paint(entry), false),
            _ => (self.current_selection_color(), false),
        };
        let scope = self.tab.color_scope;
        let palette = Palette::of(&self.tab.doc);
        let preset = |paint| {
            (
                current == Some(paint),
                Some(studio(StudioAction::Preset(paint))),
            )
        };
        let tint = self.theme_row(target) == Row::Tint;
        let clear = match target {
            Target::Uses(_) => (false, None),
            // A gradient can start from the canvas color.
            Target::Entry(_) => preset(Paint::Paper),
            _ => (
                self.rings_unfilled() || self.highlights_empty() || self.shapes_unfilled(),
                Some(studio(StudioAction::Clear(scope))),
            ),
        };
        let rows = !matches!(target, Target::Entry(entry) if !entry.needs_presets());
        let presets = |row: Row, first| {
            hue_row(
                &palette,
                row,
                Hues::of(&self.tab.doc),
                SWATCH,
                first,
                Presets::Direct,
                |hue| preset(Paint::Palette(hue, row)),
            )
        };
        paper(
            column![]
                .push((rows && (uses || !tint)).then(|| presets(Row::Strong, preset(Paint::Ink))))
                .push((rows && (uses || tint)).then(|| presets(Row::Tint, clear)))
                .push(self.color_library(current))
                .spacing(5),
            self.tab.doc.canvas_theme,
        )
        .into()
    }

    /// Settings' picker for a new background color, while it is open.
    pub(in crate::app) fn background_picker(&self) -> Option<Element<'_, Message>> {
        use super::super::settings_page::Action as Settings;
        let editor = self.color_studio.background.as_ref()?;
        Some(card(
            column![
                text("New background color").size(13),
                container(scrollable(
                    editor
                        .view_for_background()
                        .map(|action| studio(StudioAction::BackgroundEditor(action)))
                ))
                .max_height(self.popover_room(150.)),
                picker_foot(
                    Space::new().into(),
                    studio(StudioAction::Background),
                    (
                        "settings-picker-add",
                        "Add".into(),
                        Message::Settings(Settings::PickColor(editor.color())),
                    ),
                ),
            ]
            .spacing(10),
        ))
    }
}

pub(in crate::app) fn edit_in_theme(target: theme_generator::Target) -> Message {
    Message::ThemeGenerator(theme_generator::Action::EditColor(target))
}

fn picker_foot<'a>(
    start: Element<'a, Message>,
    cancel: Message,
    (id, label, apply): (&'static str, String, Message),
) -> Element<'a, Message> {
    row![
        start,
        Space::new().width(Length::Fill),
        reshiki::accessibility::button(
            "color-picker-cancel",
            "Cancel color change",
            text("Cancel").size(12)
        )
        .padding([6, 10])
        .style(crate::appearance::secondary)
        .on_press(cancel),
        reshiki::accessibility::button(id, label.clone(), text(label).size(12))
            .padding([6, 12])
            .style(crate::appearance::primary)
            .on_press(apply),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

pub(in crate::app) fn command_link<'a>(
    id: &'static str,
    label: String,
    message: Message,
) -> Element<'a, Message> {
    reshiki::accessibility::button(id, label.clone(), text(label).size(12))
        .padding([4, 4])
        .style(super::link_style)
        .on_press(message)
        .into()
}

/// A small square of a color, or "no color".
fn dot<'a>(rgb: Option<Rgb>, size: f32) -> Element<'a, Message> {
    container(swatch_body(rgb, size, true))
        .style(move |theme| container::Style {
            background: rgb.map(|rgb| crate::appearance::from_rgb(rgb).into()),
            border: outline(theme, false, 4.),
            ..Default::default()
        })
        .into()
}

/// A recent custom color. A secondary click shows its commands.
fn chip<'a>(rgb: Rgb, current: bool, message: Message) -> Element<'a, Message> {
    let swatch = swatch(
        Some(format!("color-chip-{}", hex(rgb))),
        Some(rgb),
        CanvasTheme::Light,
        SWATCH,
        current,
        format!("Custom {} · stays exact", hex(rgb)),
        Some(message),
    );
    inspectable(swatch, Item::Paint(Paint::Custom(rgb)))
}

/// A document or saved color with its name and number of uses. A click uses
/// it; the button beside it, or a secondary click, shows its commands.
fn named_color<'a>(
    canvas_theme: CanvasTheme,
    rgb: Rgb,
    current: bool,
    hint: String,
    (label, uses): (String, Option<usize>),
    message: Message,
    item: Item,
) -> Element<'a, Message> {
    let id = match item {
        // A linked and an exact color can look the same.
        Item::Paint(Paint::Palette(hue, row)) => format!("color-chip-{}", swatch_key(hue, row)),
        Item::Paint(_) => format!("color-chip-{}", hex(rgb)),
        Item::Saved(_) => format!("color-saved-{}", hex(rgb)),
    };
    // Full strength: thin 11 px names fade at the labels' strength.
    let ink = Color {
        a: 1.,
        ..paper_text(canvas_theme)
    };
    let small = move |content: String| {
        text(content)
            .size(11)
            .wrapping(text::Wrapping::None)
            .color(ink)
    };
    let more = reshiki::accessibility::button(
        format!("{id}-more"),
        format!("Commands for {label}"),
        small("…".into()).size(14).line_height(1.),
    )
    .padding([3, 5])
    .style(super::link_style)
    .on_press(studio(StudioAction::Inspect(item)));
    let color = reshiki::accessibility::button(
        id,
        hint.clone(),
        row![
            dot(Some(rgb), 16.),
            container(small(label)).width(Length::Fill).clip(true),
        ]
        .push(uses.map(|uses| small(uses.to_string())))
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .checked(current)
    .width(Length::Fill)
    .padding([3, 4])
    .style(move |theme: &Theme, _| button::Style {
        border: iced::Border {
            width: if current { 1.5 } else { 0. },
            ..outline(theme, current, 5.)
        },
        ..Default::default()
    })
    .on_press(message);
    inspectable(
        row![hover_hint(color, hint, tooltip::Position::Bottom), more]
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .into(),
        item,
    )
}

pub(super) fn inspectable(content: Element<'_, Message>, item: Item) -> Element<'_, Message> {
    mouse_area(content)
        .on_right_press(studio(StudioAction::Inspect(item)))
        .into()
}

/// The "+" that adds a color to a library.
fn add_chip<'a>(
    canvas_theme: CanvasTheme,
    size: f32,
    id: &'static str,
    name: &'static str,
    message: Option<Message>,
) -> Element<'a, Message> {
    let strength = if message.is_some() { 1. } else { 0.4 };
    let color = paper_text(canvas_theme).scale_alpha(strength);
    hover_hint(
        reshiki::accessibility::button(
            id,
            name,
            text("+")
                .size(16)
                .center()
                .width(size)
                .height(size)
                .color(color),
        )
        .padding(0)
        .style(move |_, _| button::Style {
            border: empty_border(),
            ..Default::default()
        })
        .on_press_maybe(message),
        name,
        // Above, so it never covers the box being typed in.
        tooltip::Position::Top,
    )
    .into()
}

/// The typed color box, focused by the add button.
pub(super) fn focus_input() -> Task<Message> {
    Task::batch([
        iced::widget::operation::focus(INPUT),
        iced::widget::operation::select_all(INPUT),
    ])
}

#[cfg(test)]
mod tests;
