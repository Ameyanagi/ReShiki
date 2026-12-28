//! Document tabs: the strip in the header, switching and closing, and the
//! results of work that a tab started before it left the front.
use super::document_tab::{DocumentTab, TabId};
use super::workspace::{caret, control, hover_hint, text_width};
use super::{App, Job, Message, Pending};
use crate::session::same_file;
use iced::widget::{Space, button, column, container, hover, row, scrollable, text, tooltip};
use iced::{Alignment, Border, Element, Length, Task, Theme};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub enum Action {
    /// Open a new blank 2D tab in the strip.
    New,
    Select(TabId),
    /// ⌃Tab or ⌃⇧Tab: the next or previous tab, wrapping around.
    Cycle(bool),
    /// ⌘1–⌘8 bring that tab to the front, ⌘9 the last one.
    Number(usize),
    /// Close this tab, or the one in front.
    Close(Option<TabId>),
    /// Open or close the ▾ list of all tabs.
    Menu(bool),
    /// Open (right-click on a GitHub tab) or close a tab's Color menu.
    ColorMenu(Option<TabId>),
}

/// A GitHub tab's repository: its badge, the line under it in front, its
/// tooltip, what assistive technology says, and its Color menu when open.
pub(super) struct RepoBadge<'a> {
    pub(super) badge: Element<'a, Message>,
    pub(super) underline: Element<'a, Message>,
    pub(super) hint: String,
    pub(super) spoken: String,
    pub(super) menu: Option<Element<'a, Message>>,
}

#[derive(Default)]
pub(super) struct State {
    /// The other tabs. The strip is `background[..active]`, the tab in
    /// front, then `background[active..]`.
    pub(super) background: Vec<DocumentTab>,
    pub(super) active: usize,
    /// Changes when a tab switch, file replacement or history step ends a gesture.
    pub(super) canvas_generation: u64,
    /// Changes whenever another tab comes to the front, even one that was
    /// in front before.
    pub(super) switches: u64,
    next: u64,
    epochs: u64,
    pub(super) menu: bool,
    /// The tab whose Color menu is open.
    pub(super) color_menu: Option<TabId>,
    /// Last explicit Molecular header choice, used only to seed fresh drawings.
    pub(super) molecular_expanded: Option<bool>,
    /// Where new tabs keep their recovery drafts.
    pub(super) recovery_root: Option<PathBuf>,
    /// Closed tabs whose draft is removed once its last write finishes.
    pub(super) retiring: Vec<super::autosave::Retired>,
    /// Results held while an exit can still fail; replayed if it is cancelled.
    pub(super) deferred_results: Vec<(TabId, Message)>,
    /// Temporary background routing never changes the visible drawing context.
    pub(super) temporary_depth: usize,
    /// Tabs added to hold a file that is still opening, with their file epoch.
    pub(super) opening: Vec<(TabId, u64)>,
    /// Last active 2D drawing tab and 3D Studio tab for toggling via the header button.
    pub(super) last_2d_tab: Option<TabId>,
    pub(super) last_3d_tab: Option<TabId>,
    /// The budget of a [`App::trim_histories`] asked for during that routing.
    pending_trim: Option<usize>,
}

impl State {
    pub(super) fn new(recovery_root: Option<PathBuf>) -> Self {
        Self {
            recovery_root,
            ..Self::default()
        }
    }
}

/// Estimated bytes of undo and redo history that all tabs keep together. One
/// tab alone keeps at most half of it (`History::default`).
pub(super) const HISTORY_BYTES: usize = 256 << 20;
/// Undo and redo steps a tab behind the front keeps however large its
/// drawing. The tab in front keeps `History::MIN_STEPS`.
pub(super) const BACKGROUND_STEPS: usize = 5;

const TAB_HEIGHT: f32 = 30.;
const TAB_PADDING: f32 = 8.;
/// Keep enough room for the name, unsaved mark and close button.
const TAB_MIN: f32 = 130.;
/// The narrowest the tab in front gets when it alone shows.
const TAB_FLOOR: f32 = 64.;
const TAB_MAX: f32 = 200.;
const TAB_GAP: f32 = 2.;
const CLOSE: f32 = 14.;
const DOT: f32 = 7.;
/// A GitHub tab's repository badge.
const BADGE: f32 = 16.;
const SPACING: f32 = 6.;
/// The width of the ▾ button.
const BUTTON: f32 = 24.;
/// The size of the + new-tab button.
const NEW_BUTTON: f32 = 26.;

/// Which tabs show when the strip is `room` wide, and the width limit for
/// tabs of natural widths `widths`. Wide tabs shrink first. Below the minimum
/// width, keep the active tab in view and reserve room for the all-tabs list.
fn fit(widths: &[f32], active: usize, room: f32) -> (std::ops::Range<usize>, f32) {
    let gaps = |n: usize| n.saturating_sub(1) as f32 * TAB_GAP;
    let n = widths.len();
    if widths.iter().sum::<f32>() + gaps(n) <= room {
        return (0..n, f32::INFINITY);
    }
    if n as f32 * TAB_MIN + gaps(n) <= room {
        return (0..n, cap(widths, room - gaps(n)));
    }
    if n == 1 && room >= TAB_FLOOR {
        return (0..1, room);
    }
    let room = room - BUTTON - SPACING;
    if room < TAB_MIN {
        let shown = if room < TAB_FLOOR { 0 } else { 1 };
        return (active..active + shown, room);
    }
    let shown = (((room + TAB_GAP) / (TAB_MIN + TAB_GAP)).floor() as usize).clamp(1, n);
    let start = (active + 1).saturating_sub(shown).min(n - shown);
    let visible = start..start + shown;
    let widths = widths.get(visible.clone()).unwrap_or_default();
    (visible, cap(widths, room - gaps(shown)).max(TAB_MIN))
}

/// The largest width limit under which `widths` add up to at most `room`.
fn cap(widths: &[f32], room: f32) -> f32 {
    let mut sorted = widths.to_vec();
    sorted.sort_by(f32::total_cmp);
    let mut used = 0.;
    for (i, width) in sorted.iter().enumerate() {
        let rest = (sorted.len() - i) as f32;
        if used + width * rest > room {
            return (room - used) / rest;
        }
        used += width;
    }
    f32::INFINITY
}

/// `name` shortened with an ellipsis to fit `width` at the tab text size.
pub(super) fn elide(name: &str, width: f32) -> String {
    let width = width + 0.5;
    if text_width(name, 12.) <= width {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let short = |n: usize| chars.iter().take(n).chain(['…'].iter()).collect::<String>();
    // The longest start of the name that fits beside the ellipsis.
    let (mut fits, mut over) = (0, chars.len());
    while over - fits > 1 {
        let middle = (fits + over) / 2;
        if text_width(&short(middle), 12.) <= width {
            fits = middle;
        } else {
            over = middle;
        }
    }
    short(fits)
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn open_file_paths(&self) -> Vec<(TabId, PathBuf)> {
        self.strip()
            .filter_map(|tab| tab.display_path().map(|path| (tab.id, path.to_owned())))
            .collect()
    }

    pub(super) fn save_conflict(&mut self, owner: TabId) {
        let name = self
            .strip()
            .find(|tab| tab.id == owner)
            .map(DocumentTab::name);
        if let Some(name) = name {
            self.prompt = Some(super::prompt::Prompt::SaveConflict { owner, name });
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn browser_file_handles(&self) -> Vec<(TabId, wasm_bindgen::JsValue)> {
        self.strip()
            .filter_map(|tab| tab.file_handle.clone().map(|handle| (tab.id, handle)))
            .collect()
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) fn open_browser_duplicate(&mut self, duplicate: Option<TabId>) -> bool {
        let Some(index) = duplicate.and_then(|id| self.tab_index(id)) else {
            return false;
        };
        if self.tabs.temporary_depth == 0 {
            self.select_tab(index);
            self.status = format!("{} is already open", self.document_name());
        } else {
            self.status = "File is already open".into();
        }
        true
    }

    /// Every tab in strip order.
    pub(super) fn strip(&self) -> impl Iterator<Item = &DocumentTab> {
        let (before, after) = self
            .tabs
            .background
            .split_at(self.tabs.active.min(self.tabs.background.len()));
        before.iter().chain([&self.tab]).chain(after)
    }

    /// What an attached agent may do with this tab, for its accessible name.
    fn agent_access(&self, id: TabId) -> Option<String> {
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        return self.agent_tab_access(id);
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        {
            let _ = id;
            None
        }
    }

    /// Whether an attached agent may use this tab.
    fn shared_with_agent(&self, id: TabId) -> bool {
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        return self.agent_shared(id).is_some();
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        {
            let _ = id;
            false
        }
    }

    /// Whether a tab has unsaved changes; tabs behind the front remember theirs.
    pub(super) fn edited(&self, tab: &DocumentTab) -> bool {
        if tab.id == self.tab.id {
            self.dirty()
        } else {
            tab.edited
        }
    }

    /// [`Self::edited`] for the tab strip, which asks on every view.
    pub(super) fn shown_edited(&self, tab: &DocumentTab) -> bool {
        if tab.id == self.tab.id {
            self.tab.shown_dirty()
        } else {
            tab.edited
        }
    }

    /// Whether any tab has unsaved changes, which leaving the page would lose.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn unsaved(&self) -> bool {
        self.strip().any(|tab| self.edited(tab))
    }

    pub(super) fn tab_index(&self, id: TabId) -> Option<usize> {
        self.strip().position(|tab| tab.id == id)
    }

    /// Document epochs are unique across tabs, so an epoch check also rejects
    /// another tab's result.
    pub(super) fn next_epoch(&mut self) -> u64 {
        self.tabs.epochs += 1;
        self.tabs.epochs
    }

    /// Keeps the undo and redo history of all tabs within `budget` estimated
    /// bytes. A tab gives up its oldest undo steps first, then its redo steps
    /// furthest ahead. The tabs behind give way first, the largest history
    /// first, down to [`BACKGROUND_STEPS`]. The tab in front is last and
    /// keeps `History::MIN_STEPS`. A change routed to a tab behind the front
    /// trims once the tab in front is back in its place.
    pub(super) fn trim_histories(&mut self, budget: usize) {
        if self.tabs.temporary_depth != 0 {
            self.tabs.pending_trim = Some(budget);
            return;
        }
        let mut histories: Vec<_> = self
            .tabs
            .background
            .iter_mut()
            .map(|tab| (&mut tab.history, BACKGROUND_STEPS))
            .collect();
        histories.sort_by_cached_key(|(history, _)| std::cmp::Reverse(history.bytes()));
        histories.push((&mut self.tab.history, super::History::MIN_STEPS));
        let total: usize = histories.iter().map(|(history, _)| history.bytes()).sum();
        let mut over = total.saturating_sub(budget);
        for (history, keep) in histories {
            if over == 0 {
                break;
            }
            over = over.saturating_sub(history.release(over, keep));
        }
    }

    /// Initialize only a newly created blank drawing. Switching tabs and
    /// opening files must preserve the drawing and its tool settings.
    pub(super) fn initialize_blank_drawing(&mut self) {
        use crate::appearance::{ColorThemeDefault, JournalPresetDefault};
        let prefs = &self.appearance;
        let doc = &mut self.tab.doc;
        doc.drawing_style = match &prefs.default_journal_preset {
            Some(JournalPresetDefault::Builtin(preset)) => preset.style(),
            Some(JournalPresetDefault::Custom(_)) => self
                .style_library
                .default_style(prefs)
                .or(prefs.last_drawing_style.as_ref())
                .cloned()
                .unwrap_or_default(),
            None => prefs.last_drawing_style.clone().unwrap_or_default(),
        };
        match prefs
            .default_color_theme
            .as_ref()
            .or(prefs.last_color_theme.as_ref())
        {
            Some(ColorThemeDefault::Builtin(theme)) => theme.apply(doc),
            Some(ColorThemeDefault::Library { id, .. }) => {
                if let Some(theme) = self
                    .theme_library
                    .themes()
                    .iter()
                    .find(|theme| theme.id == *id)
                    && let Err(error) = theme.clone().apply(doc)
                {
                    self.status = error;
                    self.error = true;
                }
            }
            None => {}
        }
        self.tab.saved = doc.clone();
        self.sync_drawing_defaults();
    }

    /// A new empty tab with its own draft file, not yet in the strip.
    pub(super) fn fresh_tab(&mut self) -> DocumentTab {
        let recovery = self
            .tabs
            .recovery_root
            .as_deref()
            .and_then(|root| reshiki::recovery::Recovery::in_directory(root).ok());
        let mut tab = DocumentTab::new(recovery, self.appearance.canvas_theme);
        self.tabs.next += 1;
        tab.id = TabId(self.tabs.next);
        tab.file_epoch = self.next_epoch();
        // Every tab in the window holds the same choice.
        tab.keyboard_drawing
            .set_enabled(self.tab.keyboard_drawing.enabled());
        tab.inspector_ui
            .seed_molecular(self.tabs.molecular_expanded);
        tab
    }

    /// Adds an empty tab at the end of the strip and brings it to the front.
    pub(super) fn add_tab(&mut self) {
        let tab = self.fresh_tab();
        self.tabs.background.push(tab);
        self.select_tab(self.tabs.background.len());
        self.initialize_blank_drawing();
    }

    /// Opening a drawing takes over the front tab if it is an unchanged empty
    /// Untitled drawing, and otherwise adds a tab.
    pub(super) fn target_tab(&mut self) {
        if !self.tab.reusable() {
            self.add_tab();
        }
    }

    /// Starts the front tab over as a new drawing. Late results for its old
    /// drawing meet a new epoch and revision.
    pub(super) fn reset_tab(&mut self) {
        self.cancel_canvas_gesture();
        if self.tabs.temporary_depth == 0 {
            self.view_open = false;
            self.status_style_open = false;
        }
        self.sync_drawing_panel_context();
        // An Office tab still owns its host session and any pending writes.
        // Replacing its drawing must instead use a separate ordinary tab.
        if self.tab.office.is_some() {
            self.add_tab();
        }
        self.cancel_reference_stretch();
        self.nmr_leave_tab();
        self.xtb_clear_palette_status(None);
        self.retire_assistant(self.tab.id);
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        self.agent_forget_tab(self.tab.id);
        let old = std::mem::replace(
            &mut self.tab,
            DocumentTab::new(None, self.appearance.canvas_theme),
        );
        self.initialize_blank_drawing();
        self.tab
            .keyboard_drawing
            .set_enabled(old.keyboard_drawing.enabled());
        self.tab.id = old.id;
        self.tab.recovery = old.recovery;
        self.tab.autosave = old.autosave;
        self.tab.revision = old.revision.wrapping_add(1);
        self.tab.file_epoch = self.next_epoch();
        self.sync_drawing_panel_context();
        self.tab
            .inspector_ui
            .seed_molecular(self.tabs.molecular_expanded);
        self.clear_recovery();
    }

    /// Brings the tab at this strip index to the front. Menus belong to the
    /// drawing they were opened on, so they close.
    pub(super) fn select_tab(&mut self, index: usize) {
        let active = self.tabs.active;
        if index == active || index > self.tabs.background.len() {
            return;
        }
        if self.tabs.temporary_depth == 0 {
            if self.tab.studio3d.is_some() {
                self.tabs.last_3d_tab = Some(self.tab.id);
            } else {
                self.tabs.last_2d_tab = Some(self.tab.id);
            }
        }
        self.sync_drawing_panel_context();
        self.leave_tab();
        let next = self
            .tabs
            .background
            .remove(if index < active { index } else { index - 1 });
        let mut previous = self.replace_front(next);
        previous.edited = previous.dirty();
        previous.hover = None;
        self.tabs
            .background
            .insert(if active < index { active } else { active - 1 }, previous);
        self.tabs.active = index;
        self.enter_tab();
    }

    fn leave_tab(&mut self) {
        self.end_studio_gesture();
        self.clear_recovery_receipt();
        self.profile_animation = None;
        self.end_path_animation();
        // These dialogs refer to this tab's atoms.
        self.qc_export = None;
        self.compound_labels.close();
        // Check drawing findings stay with their tab until its drawing changes.
        self.tab.pulse = None;
        self.check_results = false;
        self.clear_bond_text_hint();
        self.tab.arrows.cancel_source();
        self.cancel_canvas_gesture();
        self.cancel_reference_stretch();
        self.nmr_leave_tab();
        self.xtb_vibrations_leave();
        self.xtb_irc_leave();
        self.xtb_keep_bond_hover(None);
        self.xtb_clear_bond_hover();
        self.xtb_clear_palette_status(None);
        self.xtb_esp_cancel();
        self.pause_optimization();
        if self.style_menu.is_some() {
            self.close_style_menu();
        }
        self.palette = None;
        self.context_menu = None;
        self.tab.inspector_ui.close_menu();
        self.imports.menu = false;
        self.tabs.menu = false;
        self.theme_library.leave_editor();
        self.assistant.menu = None;
        // A question about the save format is about the tab it was asked on:
        // a file opened from Finder meanwhile cancels it, and its close.
        if matches!(self.prompt, Some(super::prompt::Prompt::KeepFormat(_))) {
            self.prompt = None;
            self.pending = None;
        }
    }

    fn enter_tab(&mut self) {
        self.sync_drawing_panel_context();
        self.sync_drawing_style_unit();
        self.show_repeat_label_offset();
        self.sync_drawing_focus();
        if self.nmr_enter_tab() {
            return;
        }
        if let Some(index) = self.tab.pages.fit {
            self.fit_pages(index);
        } else if self.tab.fit_to_view {
            self.fit();
        }
    }

    /// Takes the front tab out of the strip and brings its right neighbor, or
    /// else its left one, to the front. The last tab gives way to an empty one.
    fn remove_active(&mut self) -> DocumentTab {
        self.sync_drawing_panel_context();
        self.leave_tab();
        let active = self.tabs.active;
        let last = self.tabs.background.is_empty();
        let next = if active < self.tabs.background.len() {
            self.tabs.background.remove(active)
        } else if active > 0 {
            self.tabs.active -= 1;
            self.tabs.background.remove(active - 1)
        } else {
            self.fresh_tab()
        };
        let closed = self.replace_front(next);
        if last {
            self.initialize_blank_drawing();
        }
        self.enter_tab();
        closed
    }

    /// Closes the front tab without asking and removes its draft.
    pub(super) fn close_active_tab(&mut self) -> Task<Message> {
        // A drawing saved here but not on GitHub asks Send or Later first.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        if let Some(ask) = self.github_before_close(self.tab.id) {
            return ask;
        }
        let closed = self.remove_active();
        self.retire(closed)
    }

    fn replace_front(&mut self, next: DocumentTab) -> DocumentTab {
        if self.tabs.temporary_depth == 0 {
            self.view_open = false;
            self.status_style_open = false;
        }
        self.tabs.switches = self.tabs.switches.wrapping_add(1);
        let mut previous = std::mem::replace(&mut self.tab, next);
        previous.status = std::mem::replace(&mut self.status, std::mem::take(&mut self.tab.status));
        previous.error = std::mem::replace(&mut self.error, self.tab.error);
        previous
    }

    /// Runs `f` with the tab `id` in front, without the effects of switching.
    pub(super) fn in_tab<R>(&mut self, id: TabId, f: impl FnOnce(&mut Self) -> R) -> Option<R> {
        if id == self.tab.id {
            return Some(f(self));
        }
        let index = self.tabs.background.iter().position(|tab| tab.id == id)?;
        let swap = |app: &mut Self| {
            if let Some(previous) = app.tabs.background.get_mut(index) {
                std::mem::swap(&mut app.tab, previous);
                std::mem::swap(&mut app.status, &mut previous.status);
                std::mem::swap(&mut app.status, &mut app.tab.status);
                std::mem::swap(&mut app.error, &mut previous.error);
                std::mem::swap(&mut app.error, &mut app.tab.error);
            }
        };
        let previous_depth = self.tabs.temporary_depth;
        self.tabs.temporary_depth = previous_depth.saturating_add(1);
        swap(self);
        let result = f(self);
        self.tab.edited = self.tab.dirty();
        swap(self);
        self.tabs.temporary_depth = previous_depth;
        if previous_depth == 0
            && let Some(budget) = self.tabs.pending_trim.take()
        {
            self.trim_histories(budget);
        }
        Some(result)
    }

    /// Runs `f` for every tab in turn, the front one first.
    pub(super) fn each_tab(&mut self, mut f: impl FnMut(&mut Self)) {
        f(self);
        let ids: Vec<_> = self.tabs.background.iter().map(|tab| tab.id).collect();
        for id in ids {
            self.in_tab(id, &mut f);
        }
    }

    pub(super) fn tab_action(&mut self, action: Action) -> Task<Message> {
        let count = self.tabs.background.len() + 1;
        match action {
            Action::Menu(open) => self.tabs.menu = open,
            Action::ColorMenu(tab) => self.tabs.color_menu = tab,
            // The save dialog is about the tab in front.
            _ if self.pending.is_some() => {}
            Action::New => {
                self.add_tab();
                self.tool = super::Tool::Select;
                self.sync_typography();
                self.error = false;
            }
            Action::Select(id) => {
                if let Some(index) = self.tab_index(id) {
                    self.select_tab(index);
                }
            }
            Action::Cycle(forward) => {
                let active = self.tabs.active;
                self.select_tab(if forward {
                    (active + 1) % count
                } else {
                    (active + count - 1) % count
                });
            }
            Action::Number(n) => {
                if n >= 9 {
                    self.select_tab(count - 1);
                } else if (1..=count).contains(&n) {
                    self.select_tab(n - 1);
                }
            }
            Action::Close(id) => {
                let id = id.unwrap_or(self.tab.id);
                if self.file_io.saving
                    && self.file_io.saving_tab == Some(id)
                    && self.strip().any(|tab| tab.id == id && tab.office.is_some())
                {
                    if !self.office.closing.contains(&id) {
                        self.office.closing.push(id);
                    }
                    self.status = "Closing the Office tab after its save finishes…".into();
                    return Task::none();
                }
                if let Some(index) = self.tabs.background.iter().position(|tab| tab.id == id)
                    && !self
                        .tabs
                        .background
                        .get(index)
                        .is_some_and(|tab| tab.edited)
                {
                    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                    if let Some(ask) = self.github_before_close(id) {
                        return ask;
                    }
                    // A saved tab behind the front one closes where it is.
                    let closed = self.tabs.background.remove(index);
                    if index < self.tabs.active {
                        self.tabs.active -= 1;
                    }
                    self.tabs.menu = false;
                    return self.retire(closed);
                }
                let Some(index) = self.tab_index(id) else {
                    return Task::none();
                };
                if id == self.tab.id {
                    self.end_studio_gesture();
                }
                self.select_tab(index);
                if self.dirty() {
                    return self.ask(Pending::CloseTab(id));
                }
                return self.close_active_tab();
            }
        }
        Task::none()
    }

    /// Closes the window after the save dialog for each unsaved tab in strip
    /// order, skipping the tabs whose changes were already discarded.
    pub(super) fn close_window(
        &mut self,
        window: iced::window::Id,
        discarded: Vec<TabId>,
    ) -> Task<Message> {
        self.end_studio_gesture();
        let unsaved = self
            .strip()
            .position(|tab| !discarded.contains(&tab.id) && self.edited(tab));
        let Some(index) = unsaved else {
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            if let Some(ask) = self.github_before_quit(window, &discarded) {
                return ask;
            }
            return self.close_after_recovery(window);
        };
        self.select_tab(index);
        self.ask(Pending::CloseWindow(window, self.tab.id, discarded))
    }

    /// Async results land in their originating tab with its normal guards and
    /// history. UI controls stay in front; follow-up tasks keep the tab tag.
    /// Closed tabs discard document results, but finish save/draft bookkeeping.
    pub(super) fn background_result(&mut self, id: TabId, message: Message) -> Task<Message> {
        if self.tab_index(id).is_none() {
            return match message {
                Message::Studio3d(action @ super::studio3d::Action::HpcSubmitted(..)) => {
                    self.studio3d_action(action)
                }
                Message::Autosaved(key, result) => self.retired(id, key, result),
                Message::Saved(_, _, result) => {
                    self.file_io.saving = false;
                    if let Err(error) = result {
                        self.status = format!("Could not save a closed drawing: {error}");
                        self.error = true;
                    }
                    // A Send waiting for the save slot goes on.
                    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                    return Task::done(Message::GitHub(super::github::Action::SaveNext));
                    #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
                    Task::none()
                }
                Message::EngineDone {
                    kind: Job::Export(format),
                    result,
                    ..
                } => export_result(*result, format),
                Message::FigureExported(result) => {
                    self.figure_exporting = None;
                    if let Ok(Some(saved)) = result
                        && let Some(recent) = saved.recent
                    {
                        let _ = self.remember_export(recent);
                    }
                    Task::none()
                }
                Message::ExportReady(super::figure_export::Prepared {
                    kind: super::figure_export::Kind::Figure,
                    ..
                }) => {
                    self.figure_exporting = None;
                    Task::none()
                }
                Message::FileFeedback(super::files::feedback::Action::ExportWriteFailed(
                    _,
                    export,
                )) if matches!(export.kind, super::figure_export::Kind::Figure) => {
                    self.figure_exporting = None;
                    Task::none()
                }
                Message::CopyAsPrepared(..)
                | Message::CopyAsWritten(..)
                | Message::IrFigure(super::ir_figure::Action::CaptionCopied(..))
                | Message::Equipment(super::equipment::Action::PartsListCopied { .. })
                | Message::Xtb(super::xtb::Action::Vibrations(
                    super::xtb::VibrationsAction::CaptionCopied(..),
                ))
                | Message::InspectorAction(super::inspector::Action::IdentityCopied(..)) => {
                    self.copy_as_busy = false;
                    Task::none()
                }
                Message::ClipboardWritten { .. } => {
                    self.native_copy_busy = false;
                    Task::none()
                }
                Message::Printing(action) => {
                    self.discard_print_result(action);
                    Task::none()
                }
                message if document_result(&message) => Task::none(),
                message => self.update(message),
            };
        }
        let done = |task: Option<Task<Message>>| task.unwrap_or_else(Task::none);
        match message {
            Message::Autosaved(key, result) => {
                done(self.in_tab(id, |app| app.autosaved(key, result)))
            }
            Message::Saved(epoch, snapshot, result) => {
                // The save that the dialog asked for continues the dialog's
                // action, which acts on the tab in front.
                if let Some(Pending::CloseTab(asked) | Pending::CloseWindow(_, asked, _)) =
                    self.pending
                    && asked == id
                {
                    self.front_pending();
                    return self.file_saved(epoch, snapshot, result);
                }
                // A save dialog open now is about the tab in front.
                let pending = self.pending.take();
                let task = self.in_tab(id, |app| app.file_saved(epoch, snapshot, result));
                self.pending = pending;
                done(task)
            }
            // Freeze edits until exit succeeds, but keep a job's completion
            // available if recovery or a library write cancels the close.
            message if self.exit.frozen() && document_result(&message) => {
                self.defer_document_result(id, message);
                Task::none()
            }
            message if document_result(&message) => done(self.in_tab(id, |app| {
                let (tool, inspector_open, inspector_tab) =
                    (app.tool, app.inspector_open, app.inspector_tab);
                let task = app.update_front(message, true);
                (app.tool, app.inspector_open, app.inspector_tab) =
                    (tool, inspector_open, inspector_tab);
                task
            })),
            message => self.update(message),
        }
    }

    pub(super) fn defer_document_result(&mut self, id: TabId, message: Message) {
        // Polls resume through the timer, so a slow close cannot accumulate
        // an unbounded queue of identical polls.
        if !self.exit.committed()
            && !matches!(message, Message::Assistant(super::assistant::Action::Poll))
        {
            self.tabs.deferred_results.push((id, message));
        }
    }

    /// Makes room in front for an opened file, or brings the tab that already
    /// shows it to the front. Returns whether to go on opening it.
    pub(super) fn open_target(&mut self, path: Option<&Path>) -> bool {
        // Browser duplicates are checked by handle before FilePrepared.
        // Bare names cannot identify two different Drawing.rsk files.
        let open = path
            .filter(|_| !cfg!(target_arch = "wasm32"))
            .and_then(|path| {
                self.strip()
                    .position(|tab| tab.display_path().is_some_and(|p| same_file(p, path)))
            });
        if let Some(index) = open {
            self.select_tab(index);
            self.status = format!("{} is already open", self.document_name());
            return false;
        }
        // An untouched empty Untitled tab, even behind the front one, gives way.
        let untouched = self
            .strip()
            .position(|tab| tab.id != self.tab.id && tab.reusable());
        if let Some(index) = untouched.filter(|_| !self.tab.reusable()) {
            self.select_tab(index);
        }
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let tabs = self.strip().count();
        self.target_tab();
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        if let Some(path) = path
            && self.strip().count() > tabs
        {
            self.github_place_tab(path);
        }
        true
    }

    /// A GitHub tab's repository, on the desktop.
    fn repo_badge(&self, tab: &DocumentTab) -> Option<RepoBadge<'_>> {
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        return self.github_tab(tab, self.tabs.color_menu == Some(tab.id));
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        {
            let _ = tab;
            None
        }
    }

    /// The visible tabs and, when crowded, a ▾ list of all open tabs.
    pub(super) fn tab_strip(&self, width: f32) -> Element<'_, Message> {
        let tabs: Vec<_> = self.strip().collect();
        let widths: Vec<f32> = tabs
            .iter()
            .map(|tab| {
                let dot = if self.shown_edited(tab) {
                    DOT + SPACING
                } else {
                    0.
                } + if self.shared_with_agent(tab.id) {
                    DOT + SPACING
                } else {
                    0.
                };
                let badge = if self.repo_badge(tab).is_some() {
                    BADGE + SPACING
                } else if tab.studio3d.is_some() {
                    24. + SPACING
                } else {
                    0.
                };
                (2. * TAB_PADDING + text_width(&tab.label(), 12.) + dot + badge + SPACING + CLOSE)
                    .clamp(TAB_MIN, TAB_MAX)
            })
            .collect();
        let (visible, limit) = fit(
            &widths,
            self.tabs.active,
            (width - NEW_BUTTON - SPACING).max(0.),
        );
        let mut strip = row![].spacing(TAB_GAP).align_y(Alignment::Center);
        for (index, (tab, natural)) in tabs.iter().zip(&widths).enumerate() {
            if visible.contains(&index) {
                strip = strip.push(self.tab_button(tab, natural.min(limit)));
            }
        }
        let add_btn = hover_hint(
            reshiki::accessibility::button(
                "document-tabs-new",
                "New tab",
                text("+").size(16).center(),
            )
            .width(NEW_BUTTON)
            .height(NEW_BUTTON)
            .padding(0)
            .style(control(false))
            .on_press(Message::Tabs(Action::New)),
            "New tab",
            tooltip::Position::Bottom,
        );
        if visible.len() == tabs.len() {
            row![strip, add_btn]
                .spacing(SPACING)
                .align_y(Alignment::Center)
                .into()
        } else {
            row![strip, add_btn, self.tab_list(&tabs)]
                .spacing(SPACING)
                .align_y(Alignment::Center)
                .into()
        }
    }

    fn tab_button<'a>(&'a self, tab: &'a DocumentTab, width: f32) -> Element<'a, Message> {
        let active = tab.id == self.tab.id;
        let edited = self.shown_edited(tab);
        let repo = self.repo_badge(tab);
        let is_3d = tab.studio3d.is_some();
        let badge_w = if repo.is_some() {
            BADGE + SPACING
        } else if is_3d {
            24. + SPACING
        } else {
            0.
        };
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let shared = self.agent_tab_mark(tab.id);
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        let shared: Option<(Element<'a, Message>, String)> = None;
        let room = width
            - 2. * TAB_PADDING
            - SPACING
            - CLOSE
            - badge_w
            - if edited { DOT + SPACING } else { 0. }
            - if shared.is_some() { DOT + SPACING } else { 0. };
        let (shared_mark, shared_hint) = shared.unzip();
        let (badge, underline, hint, spoken, menu) = match repo {
            Some(repo) => (
                Some(repo.badge),
                Some(repo.underline),
                Some(repo.hint),
                Some(repo.spoken),
                repo.menu,
            ),
            None if is_3d => (Some(studio3d_tab_badge()), None, None, None, None),
            None => (None, None, None, None, None),
        };
        let mut label = row![]
            .push(badge)
            .push(shared_mark)
            .push(
                text(elide(&tab.label(), room))
                    .size(12)
                    .wrapping(text::Wrapping::None),
            )
            .spacing(SPACING)
            .align_y(Alignment::Center);
        if edited {
            label = label.push(dot());
        }
        let close = || {
            reshiki::accessibility::button(
                format!("document-tab-close-{}", tab.id.0),
                format!("Close {}", spoken_tab_name(tab)),
                text("×").size(15).center(),
            )
            .width(CLOSE)
            .height(CLOSE)
            .padding(0)
            .style(close_style)
            .on_press(Message::Tabs(Action::Close(Some(tab.id))))
        };
        // Close sits inside the tab button, whose press then focuses only
        // Close. The button keeps its place in the widget tree when the tab
        // comes to the front, so keyboard focus stays on it.
        let with_slot = |slot: Element<'a, Message>| {
            container(
                row![container(label).width(Length::Fill), slot]
                    .spacing(SPACING)
                    .height(Length::Fill)
                    .align_y(Alignment::Center),
            )
            .padding([0., TAB_PADDING])
        };
        let content: Element<'a, Message> = if active {
            let content = with_slot(close().into());
            // The front tab of a repository is underlined in its color.
            match underline {
                Some(underline) => iced::widget::stack![
                    content,
                    container(underline)
                        .padding([0., TAB_PADDING])
                        .align_bottom(TAB_HEIGHT)
                ]
                .into(),
                None => content.into(),
            }
        } else {
            // The × of a tab behind the front one shows while the pointer is on it.
            hover(
                with_slot(Space::new().width(CLOSE).into()),
                container(close())
                    .padding([0., TAB_PADDING])
                    .align_right(Length::Fill)
                    .center_y(Length::Fill),
            )
        };
        let body = reshiki::accessibility::button(
            format!("document-tab-{}", tab.id.0),
            self.tab_label(tab, spoken.as_deref()),
            content,
        )
        .width(width)
        .height(TAB_HEIGHT)
        .padding(0)
        .style(tab_style(active))
        .on_press(Message::Tabs(Action::Select(tab.id)));
        let mut hint = hint.unwrap_or_else(|| match tab.display_path() {
            Some(path) => path.display().to_string(),
            None => format!("{} · Not saved to a file", tab.name()),
        });
        if is_3d {
            hint.push_str(" · 3D Studio");
        }
        if edited {
            hint.push_str(" · Edited");
        }
        if let Some(shared) = shared_hint {
            hint.push_str(" · ");
            hint.push_str(&shared);
        }
        if active && self.office_document() {
            hint.push_str(&format!(
                " · {} updates {}",
                super::shortcuts::label(&Message::Save).unwrap_or_default(),
                self.tab
                    .office
                    .as_ref()
                    .map_or("Office", |binding| binding.host.label()),
            ));
        }
        let body: Element<'a, Message> = hover_hint(body, hint, tooltip::Position::Bottom).into();
        if self.repo_badge(tab).is_none() {
            return body;
        }
        // Right-click: the repository's Color.
        let body = iced::widget::mouse_area(body)
            .on_right_press(Message::Tabs(Action::ColorMenu(Some(tab.id))));
        Element::new(super::popover::popover(
            body,
            menu,
            Message::Tabs(Action::ColorMenu(None)),
        ))
    }

    /// A tab's accessible name, such as "aldol.rsk tab, edited, selected";
    /// a GitHub tab names its repository after "tab".
    fn tab_label(&self, tab: &DocumentTab, repo: Option<&str>) -> String {
        format!(
            "{} tab{}{}{}{}",
            spoken_tab_name(tab),
            repo.map(|repo| format!(", {repo}")).unwrap_or_default(),
            if self.shown_edited(tab) {
                ", edited"
            } else {
                ""
            },
            self.agent_access(tab.id)
                .map(|what| format!(", {what}"))
                .unwrap_or_default(),
            if tab.id == self.tab.id {
                ", selected"
            } else {
                ""
            }
        )
    }

    /// All tabs in strip order, with the front tab checked.
    fn tab_list<'a>(&'a self, tabs: &[&'a DocumentTab]) -> Element<'a, Message> {
        let anchor =
            reshiki::accessibility::button("document-tabs-more", "All tabs", caret(12.).center())
                .width(BUTTON)
                .height(28)
                .padding(0)
                .style(control(self.tabs.menu))
                .expanded(self.tabs.menu)
                .on_press(Message::Tabs(Action::Menu(!self.tabs.menu)));
        let popup = self.tabs.menu.then(|| {
            let mut items = column![].spacing(1);
            for tab in tabs {
                let active = tab.id == self.tab.id;
                let mut label = row![]
                    .push(tab.studio3d.is_some().then(studio3d_tab_badge))
                    .push(text(tab.label()).size(12).width(Length::Fill))
                    .spacing(SPACING)
                    .align_y(Alignment::Center);
                if self.shown_edited(tab) {
                    label = label.push(dot());
                }
                if active {
                    label = label.push(text("✓").size(12));
                }
                items = items.push(
                    reshiki::accessibility::button(
                        format!("document-tab-menu-{}", tab.id.0),
                        self.tab_label(tab, None),
                        label,
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(control(active))
                    .checked(active)
                    .on_press(Message::Tabs(Action::Select(tab.id))),
                );
            }
            container(scrollable(items))
                .width(260)
                .max_height(360)
                .padding(5)
                .style(super::color_popover::surface)
                .into()
        });
        let anchor = if self.tabs.menu {
            Element::from(anchor)
        } else {
            hover_hint(anchor, "All tabs", tooltip::Position::Bottom).into()
        };
        Element::new(super::popover::popover(
            anchor,
            popup,
            Message::Tabs(Action::Menu(false)),
        ))
    }
}

/// Results owned by a drawing (see `results`): delivered to their tab, dropped for a closed tab.
pub(super) fn document_result(message: &Message) -> bool {
    super::results::async_result(message) == Some(super::results::Owner::Document)
}

/// An exported structure file is written even after its tab left the front.
fn export_result(
    result: Result<reshiki::engine::Response, String>,
    format: &'static str,
) -> Task<Message> {
    match result {
        Ok(response) => super::export_file(
            response.output.unwrap_or_default(),
            format,
            None,
            response.warnings,
        ),
        Err(_) => Task::none(),
    }
}

/// The unsaved-changes dot, in the accent color.
fn dot<'a>() -> Element<'a, Message> {
    container(Space::new().width(DOT).height(DOT))
        .style(|theme: &Theme| container::Style {
            background: Some(theme.palette().primary.into()),
            border: Border {
                radius: (DOT / 2.).into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

pub(super) fn tab_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = crate::appearance::panel_colors(theme);
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if active {
                Some(colors.selected_segment.into())
            } else if hovered {
                Some(colors.hover.into())
            } else {
                None
            },
            text_color: if active {
                theme.palette().text
            } else if hovered {
                colors.segment_muted_text
            } else {
                crate::appearance::muted(theme)
            },
            border: Border {
                color: colors.border,
                width: 1.,
                radius: 7.0.into(),
            },
            ..Default::default()
        }
    }
}

fn close_style(theme: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then(|| crate::appearance::panel_colors(theme).hover.into()),
        text_color: if hovered {
            theme.palette().text
        } else {
            crate::appearance::muted(theme)
        },
        border: Border {
            radius: 4.0.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

// A Studio structure and its 2D drawing can share a file name.
fn spoken_tab_name(tab: &DocumentTab) -> String {
    let mut name = tab.name();
    if tab.studio3d.is_some() {
        name.push_str(" (3D Studio)");
    }
    name
}

fn studio3d_tab_badge() -> Element<'static, Message> {
    container(text("3D").size(9.5).wrapping(text::Wrapping::None))
        .padding([1, 4])
        .style(|theme: &Theme| {
            let dark = crate::appearance::is_dark(theme);
            let p = theme.palette();
            let base = if dark {
                p.background
            } else {
                iced::Color::WHITE
            };
            let mix = |t: f32| iced::Color {
                r: base.r + (p.primary.r - base.r) * t,
                g: base.g + (p.primary.g - base.g) * t,
                b: base.b + (p.primary.b - base.b) * t,
                a: 1.0,
            };
            container::Style {
                background: Some(mix(if dark { 0.22 } else { 0.14 }).into()),
                text_color: Some(p.primary),
                border: Border {
                    color: mix(if dark { 0.55 } else { 0.45 }),
                    width: 1.,
                    radius: 4.0.into(),
                },
                ..Default::default()
            }
        })
        .into()
}

#[cfg(test)]
pub(super) mod tests;
