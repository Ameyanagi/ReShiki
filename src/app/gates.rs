//! Modal gates that run before message dispatch. Their order decides which modal surface wins.
use super::{
    App, InspectorTab, Message, atom_text, cleanup, color_popover, document_styles, generic,
    import, inline_text, joining, object_toolbar, optimization, results, tabs, template_library,
    theme_generator, updates, view_settings,
};
use crate::canvas::{self, Edit, Tool};
use iced::Task;
use std::ops::ControlFlow::{self, Break, Continue};

pub(super) type Gate = ControlFlow<Task<Message>, Message>;

impl App {
    /// The canvas owns the cut history. Drawing commands from menus and
    /// buttons must not act on the selection hidden behind the preview.
    pub(super) fn scissors_blocked_edit(&self, message: &Message) -> Option<&'static str> {
        (self.tool == Tool::MsScissors
            && matches!(
                message,
                Message::Undo
                    | Message::Redo
                    | Message::Delete
                    | Message::Shortcut(super::shortcuts::Action::DeleteKey)
                    | Message::Copy(true)
            ))
        .then_some("Finish MS Scissors with Done or Esc to edit the drawing")
    }

    pub(super) fn gate(&mut self, message: Message) -> Gate {
        if matches!(message, Message::Canvas(Edit::RevealSelection(_))) && self.modal_dialog_open()
        {
            return Break(Task::none());
        }
        // A stale Properties action cannot commit the current inline text draft.
        if let Message::IrFigure(
            super::ir_figure::Action::Draft(target, ..) | super::ir_figure::Action::Edit(target, _),
        ) = &message
            && self.current_ir_figure(*target).is_none()
        {
            return Break(Task::none());
        }
        let message = self.early_results_gate(message)?;
        let message = self.exit_gate(message)?;
        #[cfg(any(windows, target_os = "linux"))]
        let message = self.desktop_opening_gate(message)?;
        let message = self.background_results_gate(message)?;
        if let Message::Xtb(action @ super::xtb::Action::Cancel) = message {
            return Break(self.xtb_action(action));
        }
        // The import sheet sits above every modal tool; it only opens a tab.
        if let Message::CifImport(action) = message {
            return Break(self.cif_action(action));
        }
        if let Message::FramesImport(action) = message {
            return Break(self.frames_import_action(action));
        }
        if let Some(task) = self.optimization_gate(&message) {
            return Break(task);
        }
        let message = self.file_prepared_gate(message)?;
        #[cfg(not(target_arch = "wasm32"))]
        let message = self.gif_export_gate(message)?;
        if let Some(task) = self.cycle_proposal_gate(&message) {
            return Break(task);
        }
        if let Some(task) = self.equipment_authoring_gate(&message) {
            return Break(task);
        }
        if let Some(task) = self.tube_bend_gate(&message) {
            return Break(task);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.compound_batch.open() {
            use super::compound_numbers::batch::Action;
            match message {
                Message::CompoundBatch(action) => return Break(self.compound_batch_action(action)),
                Message::Escape => return Break(self.compound_batch_action(Action::Close)),
                Message::Imports(import::Action::Dropped(path)) => {
                    return Break(self.compound_batch_action(Action::Drop(path)));
                }
                _ if !atom_text::background(&message) && !self.answers_save_dialog(&message) => {
                    return Break(Task::none());
                }
                _ => {}
            }
        }
        if self.compound_labels.open() {
            match &message {
                Message::CompoundLabels(_) => {}
                Message::Escape => {
                    return Break(
                        self.compound_labels_action(super::compound_numbers::Action::Close),
                    );
                }
                _ if !atom_text::background(&message) && !self.answers_save_dialog(&message) => {
                    return Break(Task::none());
                }
                _ => {}
            }
        }
        if self.recovery_manager.open() {
            match &message {
                Message::Recovery(_) => {}
                Message::Escape => {
                    return Break(self.recovery_action(super::recovery_manager::Action::Close));
                }
                _ if !atom_text::background(&message) && !self.answers_save_dialog(&message) => {
                    return Break(Task::none());
                }
                _ => {}
            }
        }
        let message = self.updates_dialog_gate(message)?;
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        let message = self.github_dialog_gate(message)?;
        let Some(message) = self.prepare_molecule_shortcut(message) else {
            return Break(Task::none());
        };
        let message = self.restart_gate(message)?;
        let message = self.generic_join_gate(message)?;
        let message = self.style_menu_gate(message)?;
        let message = self.import_drag_gate(message)?;
        let message = self.atom_text_gate(message)?;
        let message = self.overlay_escape_gate(message)?;
        // Global dialogs and overlays own Escape before Studio's local tools.
        if let Some(task) = self.studio3d_gate(&message) {
            return Break(task);
        }
        self.close_transient_menus(&message);
        let message = self.panel_routing_gate(message)?;
        if self.runs_unavailable_command(&message) {
            // The palette says why; Help's Run button already does.
            return Break(match message {
                Message::Commands(action) => self.commands_action(action),
                _ => Task::none(),
            });
        }
        let message = self.joining_gate(message)?;
        let message = self.inline_text_routing_gate(message)?;
        if matches!(message, Message::Undo | Message::Redo) && self.editing_theme_draft() {
            let action = if matches!(message, Message::Undo) {
                theme_generator::Action::Undo
            } else {
                theme_generator::Action::Redo
            };
            return Break(self.theme_generator_action(action));
        }
        let message = self.escape_gate(message)?;
        let message = self.inline_text_gate(message)?;
        if let Some(reason) = self.scissors_blocked_edit(&message) {
            self.status = reason.into();
            self.error = false;
            return Break(Task::none());
        }
        let message = self.palette_assistant_gate(message)?;
        self.abbreviation_member_gate(message)
    }

    /// Why an agent edit to tab `id` must wait. This is the one place that
    /// says when the user has an uncommitted interaction: a dialog or modal
    /// surface owns input, or the drawing is mid-gesture, mid-placement or
    /// showing a preview that a Cancel would take back. The edit is answered
    /// Busy; nothing is queued. A new interaction that edits the drawing
    /// before it commits belongs here.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn agent_busy(&self, id: super::document_tab::TabId) -> Option<&'static str> {
        if self.exit.frozen() || self.updates.restarting {
            return Some("ReShiki is closing");
        }
        #[cfg(any(windows, target_os = "linux"))]
        if self.desktop.opening {
            return Some("ReShiki is opening drawings");
        }
        if self.pending.is_some()
            || self.prompt.is_some()
            || self.recovery_manager.open()
            || self.updates.open
            || self.github_dialog()
            || !self.cif_imports.is_empty()
            || self.frames_import.is_some()
            || self.qc_export.is_some()
            || self.numbering_open()
            || (self.gif_export.is_some() && id == self.tab.id)
        {
            return Some("A dialog is open in ReShiki");
        }
        if self.file_io.saving && self.file_io.saving_tab == Some(id) {
            return Some("ReShiki is saving the drawing");
        }
        // Front-tab interactions: a pointer gesture, the color popover (whose
        // hue session recolors the drawing until Done or Cancel) and a context
        // menu, whose items act on what the pointer touched.
        if id == self.tab.id
            && (self.canvas_pointer.held()
                || self.style_menu.is_some()
                || self.context_menu.is_some())
        {
            return Some("The drawing is being edited in ReShiki");
        }
        if self.tabs.opening.iter().any(|(tab, _)| *tab == id) {
            return Some("The drawing is still opening");
        }
        let tab = self.strip().find(|tab| tab.id == id)?;
        // A slider drag continues one Undo step only at its own revision.
        let sliding = tab
            .piece_sliding
            .as_ref()
            .is_some_and(|slide| slide.0 == tab.revision)
            || tab
                .model_sliding
                .is_some_and(|slide| slide.0 == tab.revision);
        let gesture = tab.drawing_edit_active()
            || tab.tube_bend.is_some()
            || sliding
            || tab.erase_stroke
            || tab.busy
            || tab.cycle_inputs.proposal.is_some()
            // The first click of a two-click placement.
            || tab.arrows.source().is_some()
            || tab.connect.is_some();
        gesture.then_some("The drawing is being edited in ReShiki")
    }

    /// Join admission precedes hue/text commits and preview cancellation.
    /// Modal atom text/cleanup ownership and unrelated commands are unchanged.
    fn generic_join_gate(&mut self, message: Message) -> Gate {
        if self.generic_join_rejection(&message) {
            self.status = reshiki::generic::JOIN_NOTICE.into();
            self.error = true;
            return Break(Task::none());
        }
        Continue(message)
    }

    fn early_results_gate(&mut self, message: Message) -> Gate {
        if let Message::Cube(action @ super::cube::Action::Built(..)) = message {
            return Break(self.cube_action(action));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Message::GifExport(
            action @ (super::gif_export::Action::Finished(..)
            | super::gif_export::Action::CloseTimeout(..)),
        ) = message
        {
            return Break(self.gif_export_action(action));
        }
        if let Message::Stereo(action @ super::stereo::Action::Pulse) = message {
            self.stereo_action(action);
            return Break(Task::none());
        }
        if let Message::Generic(generic::Action::Expanded { source, epoch, .. }) = &message
            && self.generic_expansion_blocked()
        {
            self.discard_generic_expansion(*source, *epoch);
            return Break(Task::none());
        }
        // Only sets the file message, which stays inert behind an open modal.
        #[cfg(feature = "desktop-lite")]
        if let Message::FileFeedback(action @ super::files::feedback::Action::FullOpened(..)) =
            message
        {
            return Break(self.file_feedback_action(action));
        }
        if let Message::Autosaved(key, result) = message {
            return Break(self.autosaved(key, result));
        }
        if let Message::Saved(epoch, snapshot, result) = message {
            return Break(self.file_saved(epoch, snapshot, result));
        }
        if let Message::Studio3d(super::studio3d::Action::SavedStudioDoc(
            tab_id,
            saved_state_id,
            result,
        )) = message
        {
            return Break(self.finish_studio3d_save(tab_id, saved_state_id, result));
        }
        if let Message::Templates(template_library::Action::Finished(serial, result)) = message {
            return Break(self.template_finished(serial, result));
        }
        if let Message::Templates(template_library::Action::WarningAcknowledged(serial)) = message {
            return Break(self.template_warning_acknowledged(serial));
        }
        if let Message::Templates(action @ template_library::Action::Imported(_)) = message {
            return Break(self.template_message(action));
        }
        Continue(message)
    }

    fn exit_gate(&mut self, message: Message) -> Gate {
        if self.exit.frozen()
            && !matches!(
                message,
                Message::Updates(updates::Action::RecoveryCleared | updates::Action::Restarted(_))
            )
        {
            if tabs::document_result(&message) {
                self.defer_document_result(self.tab.id, message);
            }
            return Break(Task::none());
        }
        Continue(message)
    }

    /// While the editor reads drawings a desktop launch handed over, closing
    /// the window or a tab and installing an update wait.
    #[cfg(any(windows, target_os = "linux"))]
    fn desktop_opening_gate(&mut self, message: Message) -> Gate {
        if self.desktop.opening
            && matches!(
                message,
                Message::Close(_)
                    | Message::Tabs(tabs::Action::Close(_))
                    | Message::Updates(updates::Action::Install)
            )
        {
            self.status = "Wait for the drawings to open, then close the editor".into();
            return Break(Task::none());
        }
        Continue(message)
    }

    /// Installs front-tab label refreshes and mapping proposals before any modal gate.
    /// exit_gate, which runs first, still defers them.
    fn background_results_gate(&mut self, message: Message) -> Gate {
        // Before a preview's gate can refuse the files.
        if let Message::Imports(action) = &message {
            self.end_read(action);
        }
        if let Message::Mapping(action @ super::reaction_mapping::Action::Ready(..)) = message {
            return Break(self.mapping_action(action));
        }
        if let Message::Xtb(
            action @ super::xtb::Action::Ts(super::xtb::ts::Action::ReviewSheet(
                super::xtb::ts::review::Action::Ready(..),
            )),
        ) = message
        {
            return Break(self.xtb_action(action));
        }
        if let Message::LabelsReady(key, result) = message {
            self.labels_ready(key, result);
            return Break(Task::none());
        }
        Continue(message)
    }

    fn file_prepared_gate(&mut self, message: Message) -> Gate {
        #[cfg(not(target_arch = "wasm32"))]
        if let Message::Orca(action) = message {
            return Break(self.orca_action(action));
        }
        if let Message::FilePrepared(opened) = message {
            return Break(self.file_prepared(opened));
        }
        Continue(message)
    }

    fn updates_dialog_gate(&mut self, message: Message) -> Gate {
        if self.updates.open {
            match message {
                Message::Updates(action) => return Break(self.update_action(action)),
                Message::Escape => return Break(self.update_action(updates::Action::Show(false))),
                _ if !updates::background(&message) && !self.answers_save_dialog(&message) => {
                    return Break(Task::none());
                }
                _ => {}
            }
        }
        Continue(message)
    }

    /// A GitHub dialog owns input like the Updates dialog; its own messages
    /// never reach the gates (see `App::update`).
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    fn github_dialog_gate(&mut self, message: Message) -> Gate {
        if self.github.dialog_open() {
            match message {
                Message::Escape => {
                    return Break(self.github_action(super::github::Action::Close));
                }
                _ if !updates::background(&message) && !self.answers_save_dialog(&message) => {
                    return Break(Task::none());
                }
                _ => {}
            }
        }
        Continue(message)
    }

    fn restart_gate(&mut self, message: Message) -> Gate {
        if self.updates.restarting && !matches!(message, Message::Updates(_)) {
            return Break(Task::none());
        }
        Continue(message)
    }

    /// Before the atom label editor, which ignores other messages: it must
    /// never open under the popover.
    fn style_menu_gate(&mut self, message: Message) -> Gate {
        if self.style_menu.is_some() {
            if self.picking_studio_color() {
                match message {
                    Message::Escape | Message::Canvas(Edit::StopColorPick) => {
                        self.cancel_color_pick();
                        return Break(Task::none());
                    }
                    Message::Canvas(Edit::SampleColor(at, radius)) => {
                        // A sample changes only the draft. In particular it must
                        // not commit an inline caption or change the selection.
                        self.sample_color_pick(at, radius);
                        return Break(Task::none());
                    }
                    _ => {}
                }
            }
            if matches!(message, Message::Escape) {
                return Break(self.style_menu_action(self.style_menu_escape()));
            }
            if !color_popover::keeps_open(&message) {
                self.close_style_menu();
            }
        }
        Continue(message)
    }

    fn import_drag_gate(&mut self, message: Message) -> Gate {
        if let Message::Imports(
            action @ (import::Action::Hovered(_)
            | import::Action::Dropped(_)
            | import::Action::Left),
        ) = message
        {
            return Break(self.import_drag(action));
        }
        Continue(message)
    }

    fn atom_text_gate(&mut self, message: Message) -> Gate {
        if let Message::AtomText(action) = message {
            return Break(self.atom_text_action(action));
        }
        if self.tab.atom_text.is_some() {
            if matches!(message, Message::Escape) {
                return Break(self.atom_text_action(atom_text::Action::Cancel));
            }
            // The Text tool keeps the drawing clickable: another atom moves the
            // editor there and anywhere else commits the label.
            if let Message::Canvas(edit @ (Edit::Click(_) | Edit::RepeatLabel(_))) = &message
                && self.tool == Tool::Text
            {
                return Break(
                    self.text_tool_atom_click(edit)
                        .unwrap_or_else(|| self.atom_text_action(atom_text::Action::Apply)),
                );
            }
            if !atom_text::background(&message) && !self.answers_save_dialog(&message) {
                return Break(Task::none());
            }
        }
        Continue(message)
    }

    fn overlay_escape_gate(&mut self, message: Message) -> Gate {
        // An armed eyedropper ends on Escape without touching the drawing.
        if self.tab.color_pick.is_some() && matches!(message, Message::Escape) {
            self.cancel_color_pick();
            return Break(Task::none());
        }
        if self.status_style_open && matches!(message, Message::Escape) {
            return Break(self.status_style_action(super::status_style::Action::Close));
        }
        if self.help_open && matches!(message, Message::Escape | Message::ToggleHelp) {
            self.help_open = false;
            return Break(Task::none());
        }
        if self.commands.open && matches!(message, Message::Escape) {
            self.commands.open = false;
            return Break(Task::none());
        }
        if self.view_open && matches!(message, Message::Escape) {
            return Break(self.view_action(view_settings::Action::Close));
        }
        if let Message::ContextMenu(action) = message {
            return Break(self.context_action(action));
        }
        if self.context_menu.is_some() && matches!(message, Message::Escape) {
            return Break(self.context_action(super::context_menu::Action::Close));
        }
        if self.templates.add_menu_open && matches!(message, Message::Escape) {
            self.templates.add_menu_open = false;
            return Break(Task::none());
        }
        if self.inspector_open
            && self.inspector_tab == InspectorTab::Templates
            && self.templates.editor.is_some()
            && self.tab.inline_text.is_none()
            && self.tab.atom_text.is_none()
            && matches!(message, Message::Escape)
        {
            return Break(self.template_message(template_library::Action::CancelDetails));
        }
        if (self.imports.menu || self.imports.examples_menu) && matches!(message, Message::Escape) {
            self.imports.menu = false;
            self.imports.examples_menu = false;
            return Break(Task::none());
        }
        if self.tabs.menu && matches!(message, Message::Escape) {
            self.tabs.menu = false;
            return Break(Task::none());
        }
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        if self.inspector_open
            && self.inspector_tab == InspectorTab::Assistant
            && self.assistant.menu.is_some()
            && matches!(message, Message::Escape)
        {
            return Break(self.assistant_action(super::assistant::Action::Menu(None)));
        }
        if self.reaction_preview().is_some() && matches!(message, Message::Escape) {
            self.tab.reactions.preview = None;
            self.status = "Reaction preview hidden".into();
            self.error = false;
            return Break(super::focus_drawing());
        }
        if self.check_results && matches!(message, Message::Escape) {
            self.check_results = false;
            return Break(super::focus_drawing());
        }
        if self.cleanup_menu && matches!(message, Message::Escape) {
            self.cleanup_menu = false;
            return Break(super::focus_drawing());
        }
        Continue(message)
    }

    fn close_transient_menus(&mut self, message: &Message) {
        if !matches!(
            message,
            Message::Canvas(Edit::Hover(_) | Edit::PointerHover(_))
                | Message::Tick
                | Message::InspectorScroll(_)
                | Message::Icons(super::icon_browser::Action::Scrolled { .. })
                | Message::EngineDone { .. }
                | Message::EngineFinished { .. }
                | Message::InspectorAction(_)
                | Message::Viewport(_)
                | Message::Nmr(super::nmr::Action::RenderedSize(_))
                | Message::Updates(_)
                | Message::Imports(import::Action::Loaded(..))
                | Message::Naming(super::naming::Action::CaptionNamed(..))
        ) && !super::xtb::is_progress(message)
        {
            self.context_menu = None;
            self.tab.inspector_ui.close_menu();
            if !matches!(
                message,
                Message::Imports(import::Action::Menu(_) | import::Action::ExamplesMenu(_))
            ) {
                self.imports.menu = false;
                self.imports.examples_menu = false;
            }
            if !matches!(message, Message::Tabs(tabs::Action::Menu(_))) {
                self.tabs.menu = false;
            }
            // Its rows select and pulse findings; Check again keeps it open.
            if !matches!(message, Message::Stereo(_) | Message::Analyze) {
                self.check_results = false;
            }
            if !matches!(message, Message::Cleanup(cleanup::Action::Menu(_))) {
                self.cleanup_menu = false;
            }
        }
    }

    fn panel_routing_gate(&mut self, message: Message) -> Gate {
        if let Message::InspectorAction(action) = message {
            return Break(self.inspector_action(action));
        }
        if let Message::Updates(action) = message {
            return Break(self.update_action(action));
        }
        Continue(message)
    }

    fn joining_gate(&mut self, message: Message) -> Gate {
        if let Message::Join(action) = message {
            return Break(self.join_action(action));
        }
        if self.tab.joining.is_some()
            && matches!(message, Message::Escape | Message::TemplateNavigate(false))
        {
            return Break(self.join_action(joining::Action::Cancel));
        }
        if self.tab.joining.is_some() && joining::cancels_draft(&message) {
            self.cancel_join();
        }
        Continue(message)
    }

    fn inline_text_routing_gate(&mut self, message: Message) -> Gate {
        if let Message::InlineText(action) = message {
            return Break(self.inline_action(action));
        }
        Continue(message)
    }

    fn escape_gate(&mut self, message: Message) -> Gate {
        if matches!(message, Message::Escape) && self.inspector_tab == InspectorTab::ThemeGenerator
        {
            return Break(self.theme_generator_action(theme_generator::Action::Back));
        }
        if matches!(message, Message::Escape)
            && self.inspector_tab == InspectorTab::DrawingStyle
            && self.tab.styles.editor.is_some()
        {
            return Break(self.drawing_style_action(document_styles::Action::Cancel));
        }
        if matches!(message, Message::Escape) {
            self.tab.keyboard_drawing.set_chain_start(None);
            if self.tool == Tool::MsScissors {
                return Break(self.update(Message::Tool(Tool::Select)));
            }
            return Break(if self.tab.inline_text.is_some() {
                self.inline_action(inline_text::Action::Finish(false))
            } else if self.connecting().is_some() {
                self.equipment_action(super::equipment::Action::Cancel)
            } else if self.tab.optimization.is_some() {
                self.optimization_action(optimization::Action::Cancel)
            } else if self.inspector_tab == InspectorTab::Templates && self.cancel_add_name() {
                Task::none()
            } else if self.keyboard_drawing_active() && self.tab.keyboard_drawing.marked().is_some()
            {
                self.keyboard_drawing_action(super::keyboard_drawing::Action::ClearMark)
            } else if self.tab.engine_job.is_some() {
                self.cancel_engine_job();
                Task::none()
            } else if self.xtb_running() {
                self.xtb_cancel()
            } else if self.xtb_end_preview() {
                self.status = "Showing the xTB result geometry".into();
                Task::none()
            } else if let Some(task) = self.cancel_orca_on_escape() {
                task
            } else if self.cancel_model_generation() {
                Task::none()
            } else if self.selected_model_view().is_some() {
                self.set_selection(Vec::new());
                Task::none()
            } else if self.inspector_open
                && matches!(
                    self.inspector_tab,
                    InspectorTab::Names | InspectorTab::Assistant
                )
            {
                self.close_inspector_page()
            } else if self.inspector_open && self.inspector_tab == InspectorTab::IsotopeEnvelope {
                self.update(Message::Inspector(InspectorTab::Properties))
            } else if self.inspector_open
                && self.inspector_tab == InspectorTab::Properties
                && self.requested_molecular_properties()
            {
                self.dismiss_molecular_properties()
            } else if self.inspector_tab == InspectorTab::Icons {
                // Esc closes the Icons browser, even from its search.
                self.icon_action(super::icon_browser::Action::Close)
            } else if self.palette.is_some() {
                self.palette = None;
                Task::none()
            } else if self.assistant.menu.is_some() {
                self.assistant.menu = None;
                Task::none()
            } else if self.tab.arrows.source().is_some() {
                self.edit(Edit::CancelArrowSource);
                Task::none()
            } else if self.tool == Tool::EditPoints {
                self.update(Message::Tool(Tool::Select))
            } else {
                if !self.tab.selected.is_empty() {
                    self.set_selection(Vec::new());
                }
                self.update(Message::Tool(Tool::Select))
            });
        }
        Continue(message)
    }

    fn cancel_orca_on_escape(&mut self) -> Option<Task<Message>> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (id, _) = self.orca_progress()?;
            Some(self.orca_action(super::files::orca::Action::Cancel(id)))
        }
        #[cfg(target_arch = "wasm32")]
        None
    }

    fn inline_text_gate(&mut self, mut message: Message) -> Gate {
        if self.tab.inline_text.is_some() && matches!(message, Message::Undo | Message::Redo) {
            return Break(
                self.inline_action(inline_text::Action::Undo(matches!(message, Message::Redo))),
            );
        }
        if let Message::Canvas(Edit::BeginText(id)) = message {
            return Break(self.begin_text(id));
        }
        if let Message::Canvas(ref edit @ (Edit::Click(p) | Edit::RepeatLabel(p))) = message
            && self.tool == Tool::Text
        {
            if let Some(task) = self.text_tool_atom_click(edit) {
                return Break(task);
            }
            let id = canvas::hit_object(&self.tab.doc, p, 8. / self.tab.camera.zoom)
                .filter(|id| self.tab.doc.annotations.iter().any(|a| a.id == *id));
            return Break(self.inline_action(inline_text::Action::Begin(id, p)));
        }
        if inline_text::commits_draft(&message) && !self.opens_symbols(&message) {
            if let Message::Table(super::tables::Action::Edit(target, _)) = &mut message {
                let Some(current) = self.finish_table_inline(*target) else {
                    return Break(Task::none());
                };
                *target = current;
            } else if !self.finish_inline(true) {
                return Break(Task::none());
            }
        }
        Continue(message)
    }

    fn palette_assistant_gate(&mut self, message: Message) -> Gate {
        if let Message::Palette(action) = message {
            return Break(self.palette_action(action));
        }
        if self.palette.is_some() && matches!(message, Message::Tool(Tool::Select)) {
            self.palette = None;
            return Break(Task::none());
        }
        if self.assistant.menu.is_some() && matches!(message, Message::Tool(Tool::Select)) {
            self.assistant.menu = None;
            return Break(Task::none());
        }
        if let Message::Assistant(action) = message {
            return Break(self.assistant_action(action));
        }
        Continue(message)
    }

    fn abbreviation_member_gate(&mut self, message: Message) -> Gate {
        if matches!(
            &message,
            Message::Charge(_)
                | Message::AtomRadical(_)
                | Message::ApplyIsotope
                | Message::SetIsotope(_)
        ) && self
            .tab
            .doc
            .abbreviations
            .iter()
            .any(|g| g.members.iter().any(|id| self.tab.selected.contains(id)))
        {
            self.status = "Expand the abbreviation to change its atoms".into();
            self.error = true;
            return Break(Task::none());
        }
        Continue(message)
    }
}

/// View/window lifecycle and classified results the 3D preview lets through.
pub(super) fn preview_passthrough(message: &Message) -> bool {
    matches!(
        message,
        Message::Canvas(
            Edit::Pan(..)
                | Edit::Zoom(..)
                | Edit::Navigate(..)
                | Edit::Hover(_)
                | Edit::PointerHover(_)
        ) | Message::InspectorScroll(_)
            | Message::Viewport(_)
            | Message::Fit
            | Message::Zoom(_)
            | Message::ToggleInspector
            | Message::Inspector(_)
            | Message::Appearance(_)
            | Message::StatusStyle(_)
            | Message::View(
                view_settings::Action::Grid
                    | view_settings::Action::SmartGuides(_)
                    | view_settings::Action::TwoDecimalWeight(_)
                    | view_settings::Action::NameTypography(_)
                    | view_settings::Action::ExportEditableDrawing(_)
                    | view_settings::Action::ExportSvgLiveText(_)
                    | view_settings::Action::Rulers(_)
                    | view_settings::Action::Crosshair(_)
                    | view_settings::Action::RulerUnit(_)
                    | view_settings::Action::Toggle
                    | view_settings::Action::Close
                    | view_settings::Action::Choose(_)
                    | view_settings::Action::Focus(_)
            )
            | Message::ObjectToolbar(object_toolbar::Action::Visible(_))
            | Message::Tick
            | Message::CancelEngine(..)
            | Message::Close(_)
            | Message::Discard
            | Message::Cancel
            | Message::New
            | Message::Open
            | Message::Tabs(_)
    ) || results::admitted(results::Modal::Preview, message)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod result_tests;
