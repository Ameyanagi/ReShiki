//! The message dispatch table: one handler per Message variant after the modal gates.
use super::{App, InspectorTab, Message, files};
use crate::branding::LITE;
use crate::canvas::{Edit, Tool};
use iced::Task;

impl App {
    pub(super) fn reveals_inspector(&self, message: &Message) -> bool {
        matches!(
            message,
            Message::Inspector(_)
                | Message::Canvas(Edit::RevealSelection(_))
                | Message::InsertTemplate(_)
                | Message::Tool(
                    Tool::Arrow
                        | Tool::Graphic(_)
                        | Tool::RingPreset(_)
                        | Tool::Equipment
                        | Tool::Icons
                )
        ) || (matches!(message, Message::Tool(Tool::EditPoints))
            && !(self.inspector_open && self.inspector_tab == InspectorTab::Properties))
            || (self.inspector_tab != InspectorTab::Templates
                && matches!(message, Message::Canvas(Edit::Select(ids) | Edit::SelectAt(ids, _)) if ids.iter().any(|id| self.tab.doc.annotations.iter().any(|a| a.id == *id) || self.tab.doc.graphics.iter().any(|g|g.id==*id))))
    }

    pub(super) fn dispatch_message(&mut self, message: Message) -> Option<Task<Message>> {
        use reshiki::editing::Transform;
        if matches!(
            message,
            Message::Tool(Tool::Tilt)
                | Message::Transform(Transform::TiltX(_) | Transform::TiltY(_))
        ) && !self.show_tilt()
        {
            self.status = if LITE {
                "Tilt works on drawings with a 3D model"
            } else {
                "Click 2D in the toolbar to show all tools before tilting"
            }
            .into();
            self.error = false;
            return Some(Task::none());
        }
        if self.drawing_focus()
            && (matches!(
                message,
                Message::Optimization(super::optimization::Action::Begin)
            ) || (matches!(
                message,
                Message::Xtb(super::xtb::Action::Entry(super::xtb::Entry::Rerun))
            ) && !self.xtb_has_work_or_results()))
        {
            self.status = if LITE {
                "This calculation is not available in ReShiki Lite"
            } else {
                "Click 2D in the toolbar to enable calculations"
            }
            .into();
            self.error = false;
            return Some(Task::none());
        }
        // ReShiki Lite shows saved models. Editing them in Studio needs the full app.
        #[cfg(feature = "desktop-lite")]
        {
            use super::studio3d::Action::{OpenLinkedFromSelection, OpenLinkedModel, ToggleStudio};
            if matches!(
                message,
                Message::Studio3d(OpenLinkedFromSelection | OpenLinkedModel(_))
            ) || (matches!(message, Message::Studio3d(ToggleStudio))
                && !self.active_is_studio3d())
            {
                return Some(self.file_feedback_action(files::feedback::Action::OpenInFull));
            }
        }
        match message {
            // Routed by the gates or update_front before dispatch.
            // Autosaved: handled before editor/modal guards.
            Message::Accessibility(_)
            | Message::ModifiersChanged(_)
            | Message::ReactionBondHover(..)
            | Message::WindowSize(_)
            | Message::ResizeInspector(_)
            | Message::CanvasInput(..)
            | Message::CopyFrame(_)
            | Message::Assistant(_)
            | Message::Updates(_)
            | Message::Star(_)
            | Message::Phone(_)
            | Message::Palette(_)
            | Message::InlineText(_)
            | Message::AtomText(_)
            | Message::Join(_)
            | Message::Escape
            | Message::LabelsReady(..)
            | Message::InspectorAction(_)
            | Message::ContextMenu(_)
            | Message::Tab(..)
            | Message::Autosaved(..)
            | Message::FilePrepared(..)
            | Message::OfficePrepared(..)
            | Message::Saved(..)
            | Message::DownloadName(_) => {}
            #[cfg(any(windows, target_os = "linux"))]
            Message::Desktop(_) => {}
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            Message::GitHub(_) | Message::Agent(_) => {}
            #[cfg(not(target_arch = "wasm32"))]
            Message::Disk(_) => {}
            #[cfg(target_arch = "wasm32")]
            Message::Host(_) | Message::SaveDownload(_) | Message::Opening => {}
            #[cfg(not(target_arch = "wasm32"))]
            Message::Orca(_) | Message::SaveAsPicked(..) => {}
            Message::Cube(action) => return Some(self.cube_action(action)),
            Message::KeyboardDrawing(action) => return Some(self.keyboard_drawing_action(action)),
            Message::Optimization(action) => return Some(self.optimization_action(action)),
            Message::Models3d(action) => return Some(self.models3d_action(action)),
            Message::Studio3d(action) => return Some(self.studio3d_action(action)),
            Message::DepthAppearance(action) => return Some(self.depth_appearance_action(action)),
            Message::DrawingStyle(action) => return Some(self.drawing_style_action(action)),
            Message::Imports(action) => return Some(self.import_action(action)),
            Message::Naming(action) => return Some(self.naming_action(action)),
            Message::Pages(action) => return Some(self.page_action(action)),
            Message::Printing(action) => return Some(self.print_action(action)),
            Message::Pictures(action) => return Some(self.picture_action(action)),
            Message::ContextKey(key) => return Some(self.context_key(&key)),
            Message::StyleMenu(action) => return Some(self.style_menu_action(action)),
            Message::ColorStudio(action) => return Some(self.color_studio_action(action)),
            Message::Shortcut(action) => return Some(self.shortcut_action(action)),
            Message::AromaticDisplay => return Some(self.request_aromatic_display()),
            Message::CancelEngine(key) => self.cancel_engine_request(key),
            Message::Abbreviations(action) => return Some(self.abbreviation_action(action)),
            Message::Generic(action) => return Some(self.generic_action(action)),
            Message::Labels(action) => return Some(self.label_action(action)),
            Message::InspectorScroll(y) => self.scroll_templates(y),
            Message::TemplateNavigate(forward) => return Some(self.navigate_templates(forward)),
            Message::Reaction(action) => return Some(self.reaction_action(action)),
            Message::Mapping(action) => return Some(self.mapping_action(action)),
            Message::Templates(action) => return Some(self.template_message(action)),
            Message::Equipment(action) => return Some(self.equipment_action(action)),
            Message::EquipmentAuthoring(action) => {
                return Some(self.equipment_authoring_action(action));
            }
            Message::Icons(action) => return Some(self.icon_action(action)),
            Message::ResetBondDrawing => self.reset_bond_drawing(),
            Message::FixedLength(on) => self.tab.bond_drawing.fixed_length = on,
            Message::FixedAngles(on) => self.tab.bond_drawing.fixed_angles = on,
            Message::DrawingLength(value) => self.set_drawing_length(value),
            Message::ChainAtoms(value) => self.set_chain_atoms(value),
            Message::ChainAngle(value) => self.set_chain_angle(value),
            Message::ApplyBondPreset(preset) => self.apply_bond_preset(preset),
            Message::SetBondDative(enabled) => self.set_bond_dative(enabled),
            Message::BondPosition(position) => self.set_double_position(position),
            Message::BondColor(value) => self.tab.bond_color_input = value,
            Message::ApplyBondColor => self.apply_bond_color(),
            Message::AddFrame(kind) => self.add_frame(kind),
            Message::BracketIon => self.bracket_ion(),
            Message::DrawChargeSeparated(ids) => self.draw_charge_separated(&ids),
            Message::NormalizeDepiction => self.normalize_depiction(),
            Message::Group => self.group_selected(),
            Message::Ungroup => self.ungroup_selected(),
            Message::IntegralGroup(integral) => self.set_integral_groups(integral),
            Message::InvertSelection => self.invert_selection(),
            Message::Arc(action) => self.update_arc(action),
            Message::Graphics(action) => self.graphic_action(action),
            Message::Tlc(action) => self.tlc_action(action),
            Message::IrFigure(action) => return Some(self.ir_figure_action(action)),
            Message::Figure(action) => {
                let wrap = matches!(action, super::figure_panels::Action::Wrap);
                self.figure_action(action);
                if wrap && !self.error {
                    return Some(self.reveal_panel_card());
                }
            }
            Message::Cycle(action) => return Some(self.cycle_action(action)),
            Message::Table(action) => self.table_action(action),
            Message::RotateMark(id, index) => self.rotate_mark(id, index),
            Message::RemoveMark(id, index) => self.remove_mark(id, index),
            Message::AtomRadical(value) => self.set_radical(value),
            Message::AtomSinglet(value) => self.set_singlet(value),
            Message::ToggleInspector => return Some(self.toggle_inspector()),
            Message::Inspector(tab) => {
                if tab == InspectorTab::Predict && self.xtb.page == super::xtb::Page::Nmr {
                    if self.drawing_focus()
                        && self.xtb_has_work_or_results()
                        && !self.nmr_has_report()
                        && !self.tab.nmr.is_pending()
                    {
                        self.xtb.page = super::xtb::Page::Xtb;
                    } else {
                        return Some(self.nmr_action(super::nmr::Action::Dock));
                    }
                }
                if let Some(task) = self.show_inspector_tab(tab) {
                    return Some(task);
                }
            }
            Message::InsertInput => return Some(self.insert_input()),
            Message::ToggleHelp => return Some(self.toggle_help()),
            Message::Help(action) => return Some(self.help_action(action)),
            Message::Commands(action) => return Some(self.commands_action(action)),
            Message::OpenShortcutExamples if self.pending.is_some() => {}
            Message::OpenShortcutExamples => return Some(self.open_shortcut_examples()),
            Message::OpenScanExample(_) if self.pending.is_some() => {}
            Message::OpenScanExample(example) => return Some(self.open_scan_example(example)),
            Message::Viewport(size) => self.set_viewport(size),
            Message::Tool(tool) => self.select_tool(tool),
            Message::MsLabelThreshold(percent) => self.toolbar.ms_label_threshold = percent,
            Message::Element(e) => self.choose_element(e),
            Message::CaptionAction(action) => {
                // Selection and formatting stay in Properties. A text edit
                // must keep the live number separate from its surrounding text.
                if action.is_edit()
                    && self.tab.inline_text.is_none()
                    && let Some(id) = self
                        .tab
                        .caption_target
                        .filter(|id| self.tab.selected.contains(id))
                    && let Some(editor) = self.compound_caption_editor(id)
                {
                    return Some(self.edit_compound_caption(editor, action));
                }
                self.caption_action(action);
            }
            Message::TextStyle(change) => self.apply_text_style(change),
            Message::FormatChemicalName => self.format_chemical_name(),
            Message::AddCallout => return Some(self.add_callout()),
            Message::ToggleProperty(atoms, property) => self.toggle_property(&atoms, property),
            Message::ShowMasses(atoms) => self.show_masses(&atoms),
            Message::NumberCompound(atoms) => self.number_compound(&atoms),
            Message::CompoundLabels(action) => return Some(self.compound_labels_action(action)),
            #[cfg(not(target_arch = "wasm32"))]
            Message::CompoundBatch(action) => return Some(self.compound_batch_action(action)),
            Message::RenumberCompounds => self.renumber_compounds(),
            Message::PropertyPlaces(atoms, property, places) => {
                self.set_property_places(&atoms, property, places)
            }
            Message::FontSize(value) => self.tab.font_size_input = value,
            Message::ApplyFontSize => self.apply_font_size_input(),
            Message::ClearRingFill => self.apply_ring_color(None),
            Message::RingEffect(effect) => self.apply_ring_effect(effect),
            Message::HighlightStyle(style) => self.apply_highlight_style(style),
            Message::ClearHighlights => self.apply_highlight_color(None),
            Message::ColorScope(scope) => self.set_color_scope(scope),
            Message::TextColor(value) => self.set_text_color_input(value),
            Message::ApplyTextColor => self.apply_text_color_input(),
            Message::TextAlign(alignment) => self.apply_paragraph(Some(alignment), None, None),
            Message::LabelAlign(alignment) => self.apply_label_alignment(alignment),
            Message::TextSpacing(spacing) => self.apply_paragraph(None, Some(spacing), None),
            Message::TextWidth(value) => self.tab.text_width_input = value,
            Message::ApplyTextWidth => self.apply_text_width_input(),
            Message::TextBackground(action) => self.text_background_action(action),
            Message::Isotope(s) => self.tab.isotope = s,
            Message::RingSize(n) => self.set_ring_size(n),
            Message::AromaticRing(value) => self.set_aromatic_ring(value),
            Message::ToggleAromaticRing => return Some(self.toggle_aromatic_ring()),
            Message::ToggleSelectedRing => self.toggle_selected_ring(),
            Message::ArrowStyle(style) => self.set_arrow_style(style),
            Message::ArrowAction(action) => self.arrow_action(action),
            Message::ArrowLabelGap(action) => self.arrow_label_gap_action(action),
            Message::CustomElement(s) => {
                self.custom_element = s;
                self.custom_element_invalid = false;
            }
            Message::ApplyElement => self.apply_custom_element(),
            Message::CopyImage => return Some(self.copy_native(false, true, None)),
            Message::CopyForOffice => return Some(self.copy_for_office()),
            Message::CopyImageOn(background, editable) => {
                return Some(self.copy_native(false, true, Some((background, editable))));
            }
            Message::Settings(action) => return Some(self.settings_action(action)),
            Message::QcExport(action) => return Some(self.qc_export_action(action)),
            #[cfg(not(target_arch = "wasm32"))]
            Message::GifExport(action) => return Some(self.gif_export_action(action)),
            Message::ProfileAnimation(action) => {
                return Some(self.profile_animation_action(action));
            }
            Message::CifImport(action) => return Some(self.cif_action(action)),
            Message::FramesImport(action) => return Some(self.frames_import_action(action)),
            Message::Xtb(action) => return Some(self.xtb_action(action)),
            Message::CopyAs(format) => return Some(self.copy_as(format)),
            Message::Copy(cut) => return Some(self.copy_selection(cut)),
            Message::PastePicture => return Some(self.paste_native(true)),
            Message::Paste => {
                // A github.com link on the clipboard opens instead.
                #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                if let Some(task) = self.github_paste() {
                    return Some(task);
                }
                return Some(self.paste_clipboard());
            }
            Message::Duplicate => self.duplicate_selection(),
            Message::Transform(transform) => self.transform_selection(transform),
            Message::Nmr(action) => return Some(self.nmr_action(action)),
            Message::NumericTransform(action) => {
                return Some(self.numeric_transform_action(action));
            }
            Message::Arrange(arrange) => self.arrange_selection(arrange),
            Message::BondDepth(front) => self.layer_objects(front, false, true),
            Message::ReverseBonds => self.reverse_selected_bonds(),
            Message::Purpose(purpose) => self.set_purpose(purpose),
            Message::MakeIonic => self.make_ionic(),
            Message::CenterRingCharge => self.center_ring_charge(),
            Message::InsertTemplate(index) => self.insert_template(index),
            Message::Tick => self.request_drafts(),
            Message::FileFeedback(action) => return Some(self.file_feedback_action(action)),
            Message::Restore if self.pending.is_some() => {}
            Message::Restore => {
                return Some(self.recovery_action(super::recovery_manager::Action::RestoreAll));
            }
            Message::DismissRecovery => {
                self.dismiss_recovery();
                return Some(super::focus_drawing());
            }
            Message::Recovery(action) => return Some(self.recovery_action(action)),
            Message::Canvas(Edit::BeginTransform(field)) => {
                return Some(self.begin_numeric_transform(field));
            }
            Message::Canvas(edit) => {
                if let Some(task) = self.optimization_edit(edit.clone()) {
                    return Some(task);
                }
                self.edit(edit);
            }
            Message::Appearance(mode) => self.set_appearance(mode),
            Message::ColorTheme(theme) => self.apply_color_theme(theme),
            Message::CanvasTheme(theme) => self.set_canvas_theme(theme),
            Message::ThemeFile(action) => return Some(self.theme_file_action(action)),
            Message::ThemeGenerator(action) => return Some(self.theme_generator_action(action)),
            Message::QuickDrawingStyle(choice) => return Some(self.quick_drawing_style(choice)),
            Message::View(action) => return Some(self.view_action(action)),
            Message::StatusStyle(action) => return Some(self.status_style_action(action)),
            Message::ObjectToolbar(action) => self.object_toolbar_action(action),
            Message::Fit => self.fit(),
            Message::Zoom(factor) => self.zoom_by(factor),
            Message::Import => return Some(self.import_input()),
            Message::Example(smiles) => return Some(self.insert_example(smiles)),
            Message::Analyze => return Some(self.analyze_drawing()),
            // Closing the findings list hands the keys back to the drawing.
            Message::Stereo(super::stereo::Action::Results(false)) => {
                self.check_results = false;
                return Some(super::focus_drawing());
            }
            Message::Stereo(action) => self.stereo_action(action),
            Message::Cleanup(action) => return Some(self.cleanup_action(action)),
            Message::Undo => self.step_history(false),
            Message::Redo => self.step_history(true),
            Message::Delete => self.delete_selection(),
            Message::SelectAll => self.select_all_objects(),
            Message::Charge(delta) => self.change_charge(delta),
            Message::ApplyIsotope => self.apply_isotope(),
            Message::SetIsotope(value) => {
                self.tab.isotope = value.to_string();
                self.apply_isotope();
            }
            Message::CopySmiles => return Some(self.copy_smiles()),
            Message::CopyAnalysis => return Some(self.copy_analysis()),
            Message::CopyChemicalText => return Some(self.copy_chemical_text()),
            // Tabs wait while the save dialog asks about the tab in front.
            Message::New | Message::Open if self.pending.is_some() => {}
            Message::New => return Some(self.new_document()),
            Message::Open => {
                return Some(super::files::open_dialog(
                    #[cfg(target_arch = "wasm32")]
                    self.browser_file_handles(),
                ));
            }
            Message::Tabs(action) => return Some(self.tab_action(action)),
            Message::Close(window) => {
                if self.pending.is_none() {
                    return Some(self.close_window(window, vec![]));
                }
            }
            #[cfg(target_os = "linux")]
            Message::LinuxClipboardWindow(window) => {
                return Some(
                    iced::window::run(window, |window| {
                        reshiki_linux::initialize_clipboard(window);
                    })
                    .discard(),
                );
            }
            Message::Cancel => self.pending = None,
            Message::Discard => return Some(self.discard_pending()),
            // Answered before routing; see App::update_untagged.
            Message::Prompt(_) => {}
            #[cfg(target_os = "macos")]
            Message::MacFiles(_) => {}
            #[cfg(any(target_os = "macos", test))]
            Message::MacMenu(_) => {}
            Message::Opened(file) => return Some(files::open_contents(file)),
            Message::Save => {
                // The tab a close question named comes to the front first.
                self.front_pending();
                // An old version from GitHub is saved as a copy, and a close
                // that asked waits for the user instead.
                #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                if self.github.old(self.tab.path.as_deref()).is_some() {
                    self.pending = None;
                    return Some(self.github_action(super::github::Action::SaveCopy));
                }
                return Some(self.save_drawing(None));
            }
            Message::SaveAs => return Some(self.save_as()),
            #[cfg(not(target_arch = "wasm32"))]
            Message::SaveAsPath(path) => return Some(self.save_as_path(path)),
            Message::SaveFormat(format) => return Some(self.save_drawing(Some(format))),
            Message::KeepFormat => return Some(self.keep_format()),
            Message::Export(format) => return Some(self.export_drawing(format)),
            Message::ExportAgain => return Some(self.export_again()),
            Message::ExportFigure(format, editable) => {
                return Some(self.export_panel_figure(format, editable, false));
            }
            Message::ExportSelectionFigure(format, editable) => {
                return Some(self.export_panel_figure(format, editable, true));
            }
            Message::FigureExported(result) => self.figure_exported(result),
            message @ (Message::EngineDone { .. }
            | Message::EngineFinished { .. }
            | Message::ClipboardWritten { .. }
            | Message::CopyAsPrepared(..)
            | Message::CopyAsWritten(..)
            | Message::ClipboardRead { .. }
            | Message::Pasted(_)
            | Message::ExportReady(_)
            | Message::SaveExport(..)
            | Message::Exported(_)) => return Some(self.update_document_result(message)),
        }
        None
    }

    /// Background delivery calls these handlers without front-tab input or focus handling.
    /// These arms must handle every Owner::Document completion in results.rs.
    pub(super) fn update_document_result(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Equipment(action @ super::equipment::Action::PartsListCopied { .. }) => {
                return self.equipment_action(action);
            }
            Message::Labels(action) => return self.label_action(action),
            Message::Optimization(action) => return self.optimization_action(action),
            Message::Models3d(action) => return self.models3d_action(action),
            Message::Studio3d(action) => return self.studio3d_action(action),
            Message::Nmr(action) => return self.nmr_action(action),
            Message::Xtb(action) => return self.xtb_action(action),
            Message::IrFigure(action) => return self.ir_figure_action(action),
            Message::LabelsReady(key, result) => self.labels_ready(key, result),
            Message::Mapping(action) => return self.mapping_action(action),
            Message::Reaction(action @ super::reactions::Action::NotebookRead(..)) => {
                return self.reaction_action(action);
            }
            Message::FigureExported(result) => self.figure_exported(result),
            Message::FileFeedback(action) => return self.file_feedback_action(action),
            Message::ExportReady(export) => {
                return self.export_ready(export, cfg!(target_arch = "wasm32"));
            }
            Message::SaveExport(name, export) => return export.save(name),
            Message::Printing(action) => return self.print_action(action),
            Message::DrawingStyle(action) => return self.drawing_style_action(action),
            Message::Assistant(action) => return self.assistant_action(action),
            Message::InspectorAction(action) => return self.inspector_action(action),
            Message::Pictures(action) => return self.picture_action(action),
            // Only background tabs reach this arm. The front tab ends the read in the gate.
            Message::Imports(action) => {
                self.end_read(&action);
                return self.import_action(action);
            }
            Message::Naming(action) => return self.naming_action(action),
            Message::Shortcut(action) => return self.shortcut_action(action),
            Message::CopyAsPrepared(key, result) => return self.copy_as_prepared(key, *result),
            Message::CopyAsWritten(key, result) => self.copy_as_written(key, result),
            Message::ClipboardWritten {
                epoch,
                revision,
                cut_ids,
                result,
            } => self.clipboard_written(epoch, revision, cut_ids, result),
            Message::ClipboardRead {
                epoch,
                revision,
                result,
            } => self.clipboard_read(epoch, revision, *result),
            Message::Pasted(contents) => return self.pasted(contents),
            Message::EngineDone {
                revision,
                kind,
                result,
            } => return self.engine_done(revision, kind, *result),
            Message::EngineFinished { key, result } => return self.engine_finished(key, *result),
            Message::Exported(result) => self.structure_exported(result),
            Message::QcExport(action) => return self.qc_export_action(action),
            other => debug_assert!(
                !super::tabs::document_result(&other),
                "Missing background handler for a document completion"
            ),
        }
        Task::none()
    }
}
