use super::{App, Document, InspectorTab, Job, Message, Point, Tool, editing, input_request};
use iced::{Subscription, Task, time::Instant, window};
use reshiki::clipboard::{CopyFormat, CopyOutcome, PasteOutcome, PasteSource, PreparedCopy};

// Plain text goes through iced's clipboard, or the page's in the browser,
// where reshiki::clipboard otherwise copies and pastes every format.
use iced::clipboard::read as read_text;
#[cfg(not(target_arch = "wasm32"))]
use iced::clipboard::write as write_text;

#[cfg(target_arch = "wasm32")]
fn write_text<T: 'static>(text: String) -> Task<T> {
    Task::future(crate::web::write_text(text)).discard()
}

#[derive(Debug, Clone)]
pub struct CopyAsKey {
    pub epoch: u64,
    pub revision: u64,
    pub format: CopyFormat,
    pub selected: Vec<u64>,
    pub model: Option<usize>,
    /// What was copied, when it is not the selection or drawing.
    pub what: Option<String>,
}

#[derive(Default)]
pub(super) struct PdfCopy {
    serial: u64,
    pending: Option<PendingPdf>,
}

struct PendingPdf {
    serial: u64,
    tab: super::document_tab::TabId,
    key: CopyAsKey,
    snapshot: Document,
    window: Option<window::Id>,
    armed_at: Instant,
}

#[derive(Debug, Clone)]
pub enum FrameAction {
    Bound(u64, Option<window::Id>),
    Redrawn(u64, window::Id, Instant),
    Closed(u64, window::Id),
}

fn request_copy_frame() -> Task<Message> {
    iced_runtime::task::effect(iced_runtime::Action::Window(
        iced_runtime::window::Action::RedrawAll,
    ))
}

fn normalize_pasted_captions(doc: &mut Document) {
    for caption in &mut doc.annotations {
        let original = caption.text.clone();
        reshiki::typography::normalize_subscript_digits(&mut caption.text, &mut caption.format);
        if caption.text != original {
            for name in &mut doc.molecule_names {
                if name.annotation == caption.id && name.text == original {
                    name.text = caption.text.clone();
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyAction {
    Selection,
    Cut,
    Image,
    Office,
    Publication,
}

/// Capture the scope at dispatch. Selection and panel options may change
/// before the clipboard acknowledges the write.
#[derive(Debug, Clone)]
pub struct CopyReceipt {
    pub outcome: CopyOutcome,
    pub scope: &'static str,
    pub publication: bool,
}

impl App {
    pub(super) fn clipboard_working(&self) -> bool {
        self.copy_as_busy
            || self.native_copy_busy
            || self.tab.clipboard_busy
            || self.tabs.background.iter().any(|tab| tab.clipboard_busy)
    }

    pub(super) fn copy_as(&mut self, format: CopyFormat) -> Task<Message> {
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        if format.is_model_file() {
            let (index, output) = match self.model_copy_target(format) {
                Ok(target) => target,
                Err(reason) => {
                    self.status = reason.into();
                    self.error = true;
                    return Task::none();
                }
            };
            let mut key = self.start_copy_as(format);
            key.model = Some(index);
            key.what = Some("3D model".into());
            let doc = self.tab.doc.clone();
            return Task::perform(
                async move {
                    let bytes = super::model_export::encode_model(doc, index, output).await?;
                    reshiki::clipboard::prepare_model_file(format, bytes)
                },
                move |result| Message::CopyAsPrepared(key.clone(), Box::new(result)),
            );
        }
        let snapshot = reshiki::clipboard::selection_or_drawing(&self.tab.doc, &self.tab.selected);
        let snapshot = if format.is_chemical() {
            match reshiki::clipboard::chemical_snapshot(&self.tab.doc, &snapshot) {
                Ok(std::borrow::Cow::Owned(chemical)) => chemical,
                Ok(std::borrow::Cow::Borrowed(_)) => snapshot,
                Err(reason) => {
                    self.status = reason.into();
                    self.error = true;
                    return Task::none();
                }
            }
        } else {
            snapshot
        };
        self.copy_as_snapshot(snapshot, format, false)
    }

    pub(super) fn copy_name(&mut self, name: String) -> Task<Message> {
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        let key = self.start_copy_as(CopyFormat::Name);
        Task::done(Message::CopyAsPrepared(
            key,
            Box::new(Ok(reshiki::clipboard::prepare_name(name))),
        ))
    }

    pub(super) fn copy_chemical_text(&mut self) -> Task<Message> {
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        let snapshot = reshiki::clipboard::selection_or_drawing(&self.tab.doc, &self.tab.selected);
        let (format, snapshot) =
            match reshiki::clipboard::chemical_text_snapshot(&self.tab.doc, &snapshot) {
                Ok(chemical) => chemical,
                Err(reason) => {
                    self.status = reason.into();
                    self.error = true;
                    return Task::none();
                }
            };
        self.copy_as_snapshot(snapshot, format, true)
    }

    /// Copy a drawing made for one purpose, such as a cycle step's
    /// reaction, as `format`; `what` names it in the status.
    pub(super) fn copy_made(
        &mut self,
        snapshot: Document,
        format: CopyFormat,
        what: String,
    ) -> Task<Message> {
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        if let Some(reason) = format.unavailable_reason(&snapshot) {
            self.status = reason.into();
            self.error = true;
            return Task::none();
        }
        let mut key = self.start_copy_as(format);
        key.what = Some(what);
        self.queue_copy_as(key, snapshot, false)
    }

    fn copy_as_snapshot(
        &mut self,
        snapshot: Document,
        format: CopyFormat,
        chemical_text: bool,
    ) -> Task<Message> {
        if let Some(reason) = format.unavailable_reason_for_selection(&self.tab.doc, &snapshot) {
            self.status = reason.into();
            self.error = true;
            return Task::none();
        }
        let key = self.start_copy_as(format);
        self.queue_copy_as(key, snapshot, chemical_text)
    }

    fn queue_copy_as(
        &mut self,
        key: CopyAsKey,
        snapshot: Document,
        chemical_text: bool,
    ) -> Task<Message> {
        let format = key.format;
        if format == CopyFormat::Pdf {
            self.pdf_copy.serial = self.pdf_copy.serial.wrapping_add(1);
            let serial = self.pdf_copy.serial;
            let window = self.accessibility_window();
            self.pdf_copy.pending = Some(PendingPdf {
                serial,
                tab: self.tab.id,
                key,
                snapshot,
                window,
                armed_at: Instant::now(),
            });
            return if window.is_some() {
                request_copy_frame()
            } else {
                window::latest().map(move |id| Message::CopyFrame(FrameAction::Bound(serial, id)))
            };
        }
        self.prepare_copy_as(key, snapshot, chemical_text)
    }

    /// Admission and platform availability are checked before acquiring work.
    fn start_copy_as(&mut self, format: CopyFormat) -> CopyAsKey {
        self.copy_as_busy = true;
        self.tab.clipboard_busy = true;
        self.error = false;
        self.status = format!("Preparing {} for the clipboard…", format.label());
        CopyAsKey {
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            format,
            selected: self.tab.selected.clone(),
            model: None,
            what: None,
        }
    }

    fn prepare_copy_as(
        &self,
        key: CopyAsKey,
        snapshot: Document,
        chemical_text: bool,
    ) -> Task<Message> {
        let format = key.format;
        let engine = self.engine.clone();
        let pictures = self.copy_pictures(None);
        Task::perform(
            async move {
                if chemical_text {
                    reshiki::clipboard::prepare_chemical_text(engine, snapshot, format).await
                } else {
                    reshiki::clipboard::prepare_as(engine, snapshot, format, pictures).await
                }
            },
            move |result| Message::CopyAsPrepared(key.clone(), Box::new(result)),
        )
    }

    pub(super) fn pdf_copy_subscription(&self) -> Subscription<Message> {
        let Some(pending) = self
            .pdf_copy
            .pending
            .as_ref()
            .filter(|p| p.window.is_some())
        else {
            return Subscription::none();
        };
        // `frames()` drops the window ID and `listen_with` excludes redraws.
        // Preserve the real event ID; only its owner's post-request draw may
        // release preparation. The runtime dispatches this message after the
        // current redraw handler has drawn and attempted presentation.
        iced::event::listen_raw(|event, _, id| match event {
            iced::Event::Window(window::Event::RedrawRequested(at)) => Some((id, Some(at))),
            iced::Event::Window(window::Event::Closed) => Some((id, None)),
            _ => None,
        })
        .with(pending.serial)
        .map(|(serial, (id, at))| {
            Message::CopyFrame(match at {
                Some(at) => FrameAction::Redrawn(serial, id, at),
                None => FrameAction::Closed(serial, id),
            })
        })
    }

    pub(super) fn copy_frame(&mut self, action: FrameAction) -> Task<Message> {
        let Some(pending) = self.pdf_copy.pending.as_mut() else {
            return Task::none();
        };
        match action {
            FrameAction::Bound(serial, window) if serial == pending.serial => {
                // Bind once; an old binding result cannot re-arm this request.
                if pending.window.is_some() {
                    return Task::none();
                }
                if let Some(window) = window {
                    pending.window = Some(window);
                    pending.armed_at = Instant::now();
                    return request_copy_frame();
                }
                self.cancel_pending_pdf("The drawing window is unavailable")
            }
            FrameAction::Closed(serial, window)
                if serial == pending.serial && pending.window == Some(window) =>
            {
                self.cancel_pending_pdf("The drawing window closed")
            }
            FrameAction::Redrawn(serial, window, at)
                if serial == pending.serial
                    && pending.window == Some(window)
                    && at > pending.armed_at =>
            {
                let Some(pending) = self.pdf_copy.pending.take() else {
                    return Task::none();
                };
                let task = self.in_tab(pending.tab, |app| {
                    if pending.key.epoch != app.tab.file_epoch
                        || pending.key.revision != app.tab.revision
                        || pending.key.selected != app.tab.selected
                    {
                        return app.copy_as_prepared(pending.key, Err(String::new()));
                    }
                    app.prepare_copy_as(pending.key, pending.snapshot, false)
                });
                match task {
                    Some(task) => super::tagged(task, pending.tab),
                    None => {
                        self.copy_as_busy = false;
                        Task::none()
                    }
                }
            }
            _ => Task::none(),
        }
    }

    fn cancel_pending_pdf(&mut self, reason: &str) -> Task<Message> {
        let Some(pending) = self.pdf_copy.pending.take() else {
            return Task::none();
        };
        let _ = self.in_tab(pending.tab, |app| {
            app.copy_as_prepared(pending.key, Err(reason.into()))
        });
        self.copy_as_busy = false;
        Task::none()
    }

    fn finish_copy_as(&mut self) {
        self.copy_as_busy = false;
        self.tab.clipboard_busy = false;
    }

    pub(super) fn copy_as_prepared(
        &mut self,
        key: CopyAsKey,
        result: Result<PreparedCopy, String>,
    ) -> Task<Message> {
        if key.epoch != self.tab.file_epoch {
            self.finish_copy_as();
            return Task::none();
        }
        if key.revision != self.tab.revision
            || key.selected != self.tab.selected
            || key
                .model
                .is_some_and(|index| self.model_copy_index() != Some(index))
        {
            self.finish_copy_as();
            self.status = "Drawing changed · Copy again · Clipboard unchanged".into();
            self.error = false;
            return Task::none();
        }
        let copy = match result {
            Ok(copy) => copy,
            Err(error) => {
                self.finish_copy_as();
                // Engine errors carry generic Copy advice. Name the platform's
                // shortcut here, after the original snapshot checks have passed.
                let error = error
                    .strip_suffix(reshiki::exchange::drawing::TEXT_LABEL_COPY_ADVICE)
                    .map(|reason| {
                        format!(
                            "{reason}Try {} for an editable copy · Save as .rsk keeps everything",
                            super::shortcuts::keys(iced::keyboard::Modifiers::COMMAND, "C")
                        )
                    })
                    .unwrap_or(error);
                self.status = format!(
                    "Could not copy {}: {error} · Clipboard unchanged",
                    key.format.label()
                );
                self.error = true;
                return Task::none();
            }
        };
        if !reshiki::clipboard::available() {
            let Some(text) = copy.text().map(str::to_owned) else {
                self.finish_copy_as();
                self.status = "Native clipboard is unavailable; use Export for this format".into();
                self.error = true;
                return Task::none();
            };
            return write_text(text)
                .chain(Task::done(Message::CopyAsWritten(key, Ok(copy.notices))));
        }
        Task::perform(reshiki::clipboard::write_prepared(copy), move |result| {
            Message::CopyAsWritten(key.clone(), result)
        })
    }

    pub(super) fn copy_as_written(&mut self, key: CopyAsKey, result: Result<Vec<String>, String>) {
        self.finish_copy_as();
        // A document replacement cannot receive an old operation's receipt.
        if key.epoch != self.tab.file_epoch {
            return;
        }
        match result {
            Ok(notices) => {
                let scope = key.what.as_deref().unwrap_or(
                    match (
                        !key.selected.is_empty(),
                        key.revision == self.tab.revision && key.selected == self.tab.selected,
                    ) {
                        (true, true) => "Selection",
                        (false, true) => "Drawing",
                        (true, false) => "Previous selection",
                        (false, false) => "Previous drawing snapshot",
                    },
                );
                self.status = format!("{scope} copied as {}", key.format.label());
                if !notices.is_empty() {
                    self.status.push_str(" · Review details\n");
                    self.status.push_str(&notices.join("\n"));
                }
                self.error = false;
            }
            Err(error) => {
                self.status = format!(
                    "Could not write {} to the clipboard: {error}",
                    key.format.label()
                );
                self.error = true;
            }
        }
    }

    /// How one copy's pictures look: on the Copy defaults, or on `once`'s
    /// background and editable drawing choice.
    pub(super) fn copy_pictures(
        &self,
        once: Option<(reshiki::export::Background, bool)>,
    ) -> reshiki::clipboard::Pictures {
        let a = &self.appearance;
        let (background, editable) =
            once.unwrap_or_else(|| (a.copy_paper(), a.export_editable_drawing));
        reshiki::clipboard::Pictures {
            background,
            dpi: a.copy_dpi.get(),
            editable,
        }
    }

    /// Copy, or Copy image when `image_only`; `once` overrides the Copy
    /// background and editable drawing defaults for this copy only.
    pub(super) fn copy_native(
        &mut self,
        cut: bool,
        image_only: bool,
        once: Option<(reshiki::export::Background, bool)>,
    ) -> Task<Message> {
        let action = if cut {
            CopyAction::Cut
        } else if image_only {
            CopyAction::Image
        } else {
            CopyAction::Selection
        };
        self.copy_objects(action, self.copy_pictures(once))
    }

    pub(super) fn copy_scope(&self) -> &'static str {
        if self.tab.selected.is_empty() {
            "full drawing"
        } else {
            "selection"
        }
    }

    pub(super) fn copy_for_office(&mut self) -> Task<Message> {
        self.copy_objects(CopyAction::Office, self.office_copy_pictures())
    }

    pub(super) fn publication_copy(&mut self) -> Task<Message> {
        self.copy_objects(CopyAction::Publication, self.office_copy_pictures())
    }

    pub(super) fn office_copy_pictures(&self) -> reshiki::clipboard::Pictures {
        self.copy_pictures(Some((
            self.export_tab_background
                .unwrap_or(self.appearance.copy_background)
                .paper(self.appearance.custom_background),
            self.export_editable(),
        )))
    }

    pub(super) fn native_copy_snapshot(&self) -> Document {
        let snapshot = reshiki::clipboard::selection_or_drawing(&self.tab.doc, &self.tab.selected);
        self.tab.xtb.orbitals.save_snapshot(snapshot)
    }

    /// What Cut removes: the selection with its arrow labels and shape texts.
    /// A Cp line stands for its ring, substituents and metal, as in Copy.
    fn cut_ids(&self) -> Vec<u64> {
        let line = reshiki::scene::ring_line_atoms(&self.tab.doc, &self.tab.selected);
        let ids = line.as_deref().unwrap_or(&self.tab.selected);
        reshiki::shape_text::with_texts(
            &self.tab.doc,
            &reshiki::arrow_labels::with_labels(&self.tab.doc, ids),
        )
    }

    fn copy_objects(
        &mut self,
        action: CopyAction,
        pictures: reshiki::clipboard::Pictures,
    ) -> Task<Message> {
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        if self.tab.selected.is_empty() && matches!(action, CopyAction::Selection | CopyAction::Cut)
        {
            self.status = "Select objects to copy".into();
            return Task::none();
        }
        if matches!(action, CopyAction::Office | CopyAction::Publication)
            && self.tab.doc.object_ids().next().is_none()
        {
            self.status = "There is nothing to copy".into();
            return Task::none();
        }
        let snapshot = self.native_copy_snapshot();
        let cut_ids = if action == CopyAction::Cut {
            self.cut_ids()
        } else {
            vec![]
        };
        let (epoch, revision) = (self.tab.file_epoch, self.tab.revision);
        self.native_copy_busy = true;
        self.tab.clipboard_busy = true;
        self.error = false;
        let publication = action == CopyAction::Publication;
        let scope = self.copy_scope();
        let editable = if pictures.editable && !publication {
            "on"
        } else {
            "off"
        };
        self.status = format!("Preparing {scope} · Editable drawing in pictures {editable}…");
        let engine = self.engine.clone();
        Task::perform(
            async move {
                match action {
                    CopyAction::Cut => reshiki::clipboard::cut(engine, snapshot, pictures).await,
                    CopyAction::Publication => {
                        reshiki::clipboard::publication_copy(engine, snapshot, pictures).await
                    }
                    _ => {
                        reshiki::clipboard::copy(
                            engine,
                            snapshot,
                            action == CopyAction::Image,
                            pictures,
                        )
                        .await
                    }
                }
            },
            move |result| Message::ClipboardWritten {
                epoch,
                revision,
                cut_ids: cut_ids.clone(),
                result: result.map(|outcome| CopyReceipt {
                    outcome,
                    scope,
                    publication,
                }),
            },
        )
    }

    pub(super) fn paste_native(&mut self, image_only: bool) -> Task<Message> {
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        self.tab.clipboard_busy = true;
        self.error = false;
        self.status = "Reading clipboard…".into();
        let (epoch, revision) = (self.tab.file_epoch, self.tab.revision);
        let options = reshiki::chemistry::document::DrawingOptions {
            dative_arrows: self.appearance.dative_arrows,
            ..Default::default()
        };
        Task::perform(
            reshiki::clipboard::paste_with_options(self.engine.clone(), image_only, options),
            move |result| Message::ClipboardRead {
                epoch,
                revision,
                result: Box::new(result),
            },
        )
    }

    fn finish_cut(&mut self, ids: &[u64]) -> &'static str {
        let before = self.tab.doc.clone();
        let results = before.science.results.len();
        self.tab.doc.delete(ids);
        self.tab.selected.retain(|id| !ids.contains(id));
        self.changed(before);
        // Reconciliation removes results after their last linked atom is gone.
        if self.tab.doc.science.results.len() < results {
            "Selection cut · Calculation results removed from drawing · Undo to restore"
        } else {
            "Selection cut"
        }
    }

    pub(super) fn clipboard_written(
        &mut self,
        epoch: u64,
        revision: u64,
        cut_ids: Vec<u64>,
        result: Result<CopyReceipt, String>,
    ) {
        self.native_copy_busy = false;
        self.tab.clipboard_busy = false;
        let CopyReceipt {
            outcome,
            scope,
            publication,
        } = match result {
            Ok(receipt) => receipt,
            Err(error) => {
                self.error = true;
                self.status = if cut_ids.is_empty() {
                    format!("Could not copy: {error}")
                } else {
                    format!("Cut canceled · Selection kept · {error}")
                };
                return;
            }
        };
        let cut = !cut_ids.is_empty();
        let stale_cut = cut && (epoch != self.tab.file_epoch || revision != self.tab.revision);
        let action = if stale_cut {
            "Drawing changed · Cut canceled · Previous selection copied".to_owned()
        } else if cut {
            let status = self.finish_cut(&cut_ids);
            self.sync_typography();
            self.sync_graphics();
            self.sync_arrows();
            self.sync_bonds();
            status.to_owned()
        } else if publication {
            format!("Publication copy · {scope} · Pictures only")
        } else if outcome.image_only {
            format!("Copied {scope} as image")
        } else {
            format!("Copied {scope}")
        };
        let embedded = if outcome.embedded { "include" } else { "omit" };
        self.status = format!("{action} · Pictures {embedded} editable drawing");
        if !cfg!(target_arch = "wasm32") && !outcome.embedded && !outcome.image_only && !publication
        {
            self.status.push_str(" · Editable in ReShiki");
        }
        if cfg!(target_arch = "wasm32") && cut && !stale_cut && !outcome.embedded {
            self.status
                .push_str(" · Paste in this page before reloading");
        }
        if !outcome.notices.is_empty() {
            self.status.push_str(" · Review details\n");
            self.status.push_str(&outcome.notices.join("\n"));
        }
        // A successfully written clipboard may have format limitations. Keep
        // their details available without presenting a successful copy as failure.
        self.error = false;
    }

    pub(super) fn clipboard_read(
        &mut self,
        epoch: u64,
        revision: u64,
        result: Result<PasteOutcome, String>,
    ) {
        self.tab.clipboard_busy = false;
        if epoch != self.tab.file_epoch
            || revision != self.tab.revision
            || self.tab.inline_text.is_some()
            || self.tab.joining.is_some()
        {
            self.status = "Drawing changed during paste · Paste again".into();
            return;
        }
        let outcome = match result.and_then(|mut outcome| {
            outcome.document.validate()?;
            normalize_pasted_captions(&mut outcome.document);
            Ok(outcome)
        }) {
            Ok(doc) => doc,
            Err(error) => {
                self.status = format!("Could not paste: {error}");
                self.error = true;
                return;
            }
        };
        let target = self.tab.doc.canvas_theme;
        let mut part = match outcome.source {
            PasteSource::Native => {
                reshiki::canvas_theme::for_native_paste(outcome.document, target)
            }
            PasteSource::ChemDraw => reshiki::canvas_theme::for_paste(outcome.document, target),
            PasteSource::Unstyled => outcome.document,
        };
        if outcome.source != PasteSource::Native {
            part.atom_labels = self.tab.doc.atom_labels.clone();
        }
        if !self.append_pasted(&part) {
            self.status = "Could not insert the clipboard drawing".into();
            self.error = true;
            return;
        }
        self.tool = Tool::Select;
        self.sync_typography();
        self.sync_graphics();
        self.sync_arrows();
        self.sync_bonds();
        if part.atoms.is_empty()
            && part.annotations.is_empty()
            && part.arrows.is_empty()
            && part.graphics.iter().all(|g| g.picture.is_some())
        {
            self.status = "Picture pasted · Drag the corner handles to resize".into();
        } else {
            self.status = "Editable drawing pasted".into();
        }
        if !outcome.warnings.is_empty() {
            self.status.push_str(" · ");
            self.status.push_str(&outcome.warnings.join(" · "));
        }
    }

    /// Adds a pasted `part`, selects it and records the edit; false when
    /// nothing could be added. A small part lands just off the view's centre.
    /// One wider than a quarter of the view would cover what is there, so it
    /// lands one bond length right of the drawing. Pages keep the small offset:
    /// right of the drawing may be off the page. Into one selected empty panel,
    /// such as a cleared one, the part lands in the panel's middle. The view
    /// pans if the pasted items are clipped and keeps its zoom.
    pub(super) fn append_pasted(&mut self, part: &Document) -> bool {
        let before = self.tab.doc.clone();
        let center = editing::center(part, &part.all_ids());
        let view = self.guides.paper(iced::Rectangle::with_size(self.viewport));
        let edges = reshiki::scene::selection_bounds;
        let panel = match self.tab.selected.as_slice() {
            [id] => before
                .graphics
                .iter()
                .find(|g| g.id == *id && g.panel.is_some())
                .filter(|g| reshiki::graphics::panel::contents(&before, g.id).is_empty())
                .map(|g| {
                    let (lo, hi) = g.shape_bounds();
                    (g.id, Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.))
                }),
            _ => None,
        };
        let wide = panel.is_none()
            && self.tab.doc.page_layout.is_none()
            && edges(part, &part.all_ids())
                .is_some_and(|(lo, hi)| (hi.x - lo.x) * self.tab.camera.zoom > view.width / 4.);
        let mut offset = match panel {
            Some((_, middle)) => Point::new(middle.x - center.x, middle.y - center.y),
            None => Point::new(
                self.tab.camera.center.x - center.x + 24.,
                self.tab.camera.center.y - center.y + 24.,
            ),
        };
        // A wide part is measured on its own in this drawing's settings, with
        // the hydrogens it will be drawn with, so that the visible edges end
        // one bond length apart. `Document::bounds` would pad them for framing.
        if wide && let Some((_, drawing)) = edges(&before, &before.all_ids()) {
            let mut blank = before.clone();
            blank.clear_content();
            let mut alone = blank.clone();
            let ids = editing::append_preserving_layout(&mut alone, part, Point::default());
            reshiki::atom_labels::refresh::refresh_hydrogens(&blank, &mut alone);
            if let Some((lo, _)) = edges(&alone, &ids) {
                offset = Point::new(
                    drawing.x + before.drawing_style.bond_length_world - lo.x,
                    self.tab.camera.center.y - center.y,
                );
            }
        }
        let pasted = editing::append_preserving_layout(&mut self.tab.doc, part, offset);
        if pasted.is_empty() || self.tab.doc.validate().is_err() {
            self.tab.doc = before;
            return false;
        }
        // What fills a panel moves with it, as wrapped contents do.
        let mut selected = pasted.clone();
        if let Some((id, _)) = panel {
            selected.push(id);
            if let Ok(grouped) = self.tab.doc.group_selection(&selected) {
                selected = grouped;
            }
        }
        self.tab.selected = selected;
        if !self.adopt_changed_document(before) {
            return false;
        }
        if let Some((lo, hi)) = edges(&self.tab.doc, &pasted) {
            self.pan_to_show(lo, hi);
        }
        true
    }

    pub(super) fn copy_selection(&mut self, cut: bool) -> Task<Message> {
        if cut && self.refuse_model_view_geometry() {
            return Task::none();
        }
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        if reshiki::clipboard::available() {
            if !cut
                && self.inspector_open
                && self.inspector_tab == InspectorTab::Export
                && !self.settings.open
            {
                return self.copy_for_office();
            }
            return self.copy_native(cut, false, None);
        }
        self.copy_native_text(cut)
    }

    /// Copy or Cut as plain text that only ReShiki reads, where no native
    /// clipboard is available.
    fn copy_native_text(&mut self, cut: bool) -> Task<Message> {
        if self.tab.selected.is_empty() {
            self.status = "Select objects to copy".into();
            return Task::none();
        }
        let selection = self.native_copy_snapshot();
        let Ok(json) = serde_json::to_string(&selection.current()) else {
            return Task::none();
        };
        let text = format!("{}{json}", editing::CLIPBOARD_PREFIX);
        self.status = if cut {
            let ids = self.cut_ids();
            self.finish_cut(&ids)
        } else {
            "Selection copied"
        }
        .into();
        write_text(text)
    }

    pub(super) fn paste_clipboard(&mut self) -> Task<Message> {
        if reshiki::clipboard::available() {
            return self.paste_native(false);
        }
        read_text().map(Message::Pasted)
    }

    pub(super) fn copy_smiles(&mut self) -> Task<Message> {
        self.inspector_action(super::inspector::Action::CopyIdentity(
            super::inspector::IdentityField::Smiles,
        ))
    }

    pub(super) fn copy_analysis(&mut self) -> Task<Message> {
        self.inspector_action(super::inspector::Action::CopyIdentity(
            super::inspector::IdentityField::Analysis,
        ))
    }

    pub(super) fn pasted(&mut self, contents: Option<String>) -> Task<Message> {
        if let Some(contents) = contents.filter(|s| !s.trim().is_empty()) {
            if let Some(json) = editing::clipboard_json(&contents) {
                match PasteOutcome::from_native_json(json.as_bytes()) {
                    Ok(outcome) => {
                        let mut part = outcome.document;
                        normalize_pasted_captions(&mut part);
                        let part = reshiki::canvas_theme::for_native_paste(
                            part,
                            self.tab.doc.canvas_theme,
                        );
                        self.append_pasted(&part);
                        self.tool = Tool::Select;
                        self.status = "Selection pasted".into();
                    }
                    Err(e) => {
                        self.status = format!("Could not paste: {e}");
                        self.error = true;
                    }
                }
            } else {
                return self.run(input_request(&contents), Job::Insert);
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(in crate::app) use tests::energy_profile_scheme;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod latency_qa;

#[cfg(test)]
mod frame_tests;
