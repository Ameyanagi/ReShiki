//! Desktop batch numbering. A preview is bound to its exact source, inputs
//! and scope. Only an explicit Save copies action can start publication.
use super::{dialog::Source, files};
use crate::app::{
    App, Message,
    help::{Placement, modal, no_modal},
    widgets::{dialog_actions, padded_scrollable, standard_modal_key},
    workspace::{accessible_checkbox, accessible_command, error_text, horizontal_line, muted_text},
};
use iced::{
    Alignment, Element, Length, Task,
    keyboard::{Key, Modifiers},
    widget::{column, container, row, space, text},
};
use reshiki::{compound_numbers::SeriesScope, typography::TextFormat};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const PAGE: usize = 20;
type Ticket = Arc<AtomicBool>;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Picker {
    Files,
    Office,
    Folders,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Open(Source, String),
    Source(Source),
    Start(String),
    Close,
    Drop(PathBuf),
    Add(Picker),
    Picked(Ticket, Vec<PathBuf>),
    Remove(PathBuf),
    Clear,
    IncludeUnlabeled(bool),
    Page(usize),
    Preview,
    Previewed(Ticket, Result<files::Plan, String>),
    Back,
    ChooseParent,
    Parent(Ticket, Option<PathBuf>),
    Save,
    Saved(Ticket, Result<PathBuf, String>),
    OpenFolder,
}

#[derive(Default)]
pub(in crate::app) struct State(Option<Dialog>);

impl State {
    pub(in crate::app) fn open(&self) -> bool {
        self.0.is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Picking,
    Preview,
    Destination,
    Save,
}

struct Dialog {
    source: Source,
    start: String,
    format: TextFormat,
    inputs: BTreeSet<PathBuf>,
    all: bool,
    page: usize,
    work: Option<(Work, Ticket)>,
    plan: Option<files::Plan>,
    parent: Option<PathBuf>,
    saved: Option<PathBuf>,
    error: Option<String>,
}

impl Dialog {
    fn editable(&self) -> bool {
        self.work.is_none() && self.saved.is_none()
    }

    fn can_save(&self) -> bool {
        self.editable() && self.plan.as_ref().is_some_and(files::Plan::can_write)
    }

    fn invalidate(&mut self) {
        self.page = 0;
        self.plan = None;
        self.parent = None;
        self.error = None;
    }

    fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let count = self.inputs.len();
        self.inputs.extend(paths);
        if self.inputs.len() != count {
            self.invalidate();
        }
    }

    fn begin(&mut self, work: Work) -> Ticket {
        let ticket = Arc::new(AtomicBool::new(false));
        self.work = Some((work, ticket.clone()));
        self.error = None;
        ticket
    }

    // Native pickers and workers can finish after a cancel and reopen.
    fn finish(&mut self, work: Work, ticket: &Ticket) -> bool {
        self.work
            .take_if(|(kind, active)| *kind == work && Arc::ptr_eq(active, ticket))
            .is_some()
    }

    fn pages(&self) -> usize {
        self.plan
            .as_ref()
            .map_or(self.inputs.len(), |plan| plan.details.len())
            .div_ceil(PAGE)
            .max(1)
    }
}

pub(in crate::app) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    standard_modal_key(
        key,
        modifiers,
        Message::CompoundBatch(Action::Close),
        Some(Message::CompoundBatch(Action::Preview)),
    )
}

async fn pick(picker: Picker) -> Vec<PathBuf> {
    const OFFICE: [&str; 3] = ["docx", "pptx", "xlsx"];
    let dialog = rfd::AsyncFileDialog::new();
    let picked = match picker {
        Picker::Folders => {
            dialog
                .set_title("Add folders of drawings")
                .pick_folders()
                .await
        }
        Picker::Office => {
            dialog
                .set_title("Add Word, PowerPoint or Excel files")
                .add_filter("Office documents", &OFFICE)
                .pick_files()
                .await
        }
        Picker::Files => {
            let mut extensions = reshiki::compatibility::NATIVE_EXTENSIONS.to_vec();
            extensions.extend(OFFICE);
            dialog
                .set_title("Add files to number")
                .add_filter("Files with ReShiki drawings", &extensions)
                .pick_files()
                .await
        }
    };
    picked
        .unwrap_or_default()
        .into_iter()
        .map(|file| file.path().to_owned())
        .collect()
}

impl App {
    pub(in crate::app) fn compound_batch_action(&mut self, action: Action) -> Task<Message> {
        let send = Message::CompoundBatch;
        if let Action::Open(source, start) = action {
            if !self.compound_batch.open() {
                self.compound_batch.0 = Some(Dialog {
                    source,
                    start,
                    format: self.tab.caption_format.clone(),
                    inputs: BTreeSet::new(),
                    all: false,
                    page: 0,
                    work: None,
                    plan: None,
                    parent: None,
                    saved: None,
                    error: None,
                });
            }
            return Task::none();
        }
        // Snapshot the chosen source once per preview, never on a redraw.
        let series = self
            .compound_batch
            .0
            .as_ref()
            .filter(|d| {
                matches!(action, Action::Preview)
                    && d.editable()
                    && !d.inputs.is_empty()
                    && d.plan.is_none()
            })
            .map(|d| d.source.series(self, &d.start));
        let Some(dialog) = &mut self.compound_batch.0 else {
            return Task::none();
        };
        match action {
            Action::Close => {
                if let Some((kind, ticket)) = &dialog.work {
                    ticket.store(true, Ordering::Relaxed);
                    // Wait for the save receipt. Publication may have finished
                    // just before we requested cancellation.
                    if *kind != Work::Save {
                        dialog.work = None;
                    }
                } else {
                    self.compound_batch.0 = None;
                }
            }
            Action::Drop(path) if dialog.saved.is_none() => {
                if let Some((Work::Preview, ticket)) = &dialog.work {
                    ticket.store(true, Ordering::Relaxed);
                    dialog.work = None;
                }
                if dialog.editable() {
                    dialog.add([path]);
                }
            }
            Action::Picked(ticket, paths) => {
                if dialog.finish(Work::Picking, &ticket) {
                    dialog.add(paths);
                }
            }
            Action::Previewed(ticket, result) => {
                if dialog.finish(Work::Preview, &ticket) {
                    dialog.page = 0;
                    match result {
                        Ok(plan) => dialog.plan = Some(plan),
                        Err(error) => dialog.error = Some(error),
                    }
                }
            }
            Action::Parent(ticket, parent) => {
                if dialog.finish(Work::Destination, &ticket) && parent.is_some() {
                    dialog.parent = parent;
                }
            }
            Action::Saved(ticket, result) => {
                if dialog.finish(Work::Save, &ticket) {
                    match result {
                        Ok(folder) => {
                            self.status = format!("Numbered copies saved in {}", folder.display());
                            self.error = false;
                            if let Some(plan) = dialog.plan.take() {
                                self.compound_labels.last = Some(Arc::unwrap_or_clone(plan.series));
                            }
                            dialog.saved = Some(folder);
                        }
                        Err(error) => dialog.error = Some(error),
                    }
                }
            }
            Action::OpenFolder => {
                if let Some(folder) = &dialog.saved
                    && let Err(error) = open::that(folder)
                {
                    dialog.error = Some(format!("Could not open the numbered folder: {error}"));
                }
            }
            _ if !dialog.editable() => (),
            Action::Add(picker) => {
                let ticket = dialog.begin(Work::Picking);
                return Task::perform(pick(picker), move |paths| {
                    send(Action::Picked(ticket.clone(), paths))
                });
            }
            Action::Remove(path) => {
                if dialog.inputs.remove(&path) {
                    let page = dialog.page;
                    dialog.invalidate();
                    dialog.page = page.min(dialog.pages() - 1);
                }
            }
            Action::Clear => {
                dialog.inputs.clear();
                dialog.invalidate();
            }
            Action::Source(source) if source != dialog.source => {
                dialog.source = source;
                dialog.invalidate();
            }
            Action::Start(value) if value != dialog.start => {
                dialog.start = value;
                dialog.invalidate();
            }
            Action::IncludeUnlabeled(all) if all != dialog.all => {
                dialog.all = all;
                dialog.invalidate();
            }
            Action::Back => dialog.invalidate(),
            Action::Page(page) => {
                dialog.page = page.min(dialog.pages() - 1);
                return iced::widget::operation::snap_to(
                    "compound-batch-list",
                    iced::widget::operation::RelativeOffset::START,
                );
            }
            Action::Preview => {
                let series = match series {
                    Some(Ok(series)) => series,
                    Some(Err(error)) => {
                        dialog.error = Some(error);
                        return Task::none();
                    }
                    None => return Task::none(),
                };
                let ticket = dialog.begin(Work::Preview);
                let scope = if dialog.all {
                    SeriesScope::All
                } else {
                    SeriesScope::Existing
                };
                return Task::perform(
                    files::preview(
                        dialog.inputs.iter().cloned().collect(),
                        series,
                        scope,
                        dialog.format.clone(),
                        ticket.clone(),
                    ),
                    move |result| send(Action::Previewed(ticket.clone(), result)),
                );
            }
            Action::ChooseParent if dialog.can_save() => {
                let ticket = dialog.begin(Work::Destination);
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Create a new folder for numbered copies in…")
                            .pick_folder()
                            .await
                            .map(|file| file.path().to_owned())
                    },
                    move |parent| send(Action::Parent(ticket.clone(), parent)),
                );
            }
            Action::Save if dialog.can_save() => {
                if let (Some(plan), Some(parent)) = (dialog.plan.clone(), dialog.parent.clone()) {
                    let ticket = dialog.begin(Work::Save);
                    return Task::perform(
                        files::write(plan, parent, ticket.clone()),
                        move |result| send(Action::Saved(ticket.clone(), result)),
                    );
                }
            }
            _ => (),
        }
        Task::none()
    }

    pub(in crate::app) fn with_compound_batch<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(dialog) = &self.compound_batch.0 else {
            return no_modal(base);
        };
        let send = Message::CompoundBatch;
        let close = send(Action::Close);
        if let Some(folder) = &dialog.saved {
            let done = column![
                text("Numbered copies saved").size(17),
                text("The originals are unchanged. Find the new copies here.")
                    .size(12)
                    .style(muted_text),
                padded_scrollable(text(folder.display().to_string()).size(13)).height(Length::Fill),
                dialog
                    .error
                    .as_deref()
                    .map(|e| text(e).size(12).style(error_text)),
                row![
                    accessible_command("compound-batch-open-folder", "Open folder", "Open folder")
                        .value(folder.display().to_string())
                        .on_press(send(Action::OpenFolder))
                        .style(crate::appearance::outline),
                    space::horizontal(),
                    accessible_command("compound-batch-done", "Done", "Done")
                        .on_press(close.clone())
                        .style(crate::appearance::primary)
                ]
            ]
            .spacing(12);
            return modal(base, done.into(), 560., 245., Placement::Center, close);
        }
        let idle = dialog.editable();
        let count = dialog.inputs.len();
        let scope = accessible_checkbox(
            "compound-batch-all",
            "Also label molecules without a number",
            dialog.all,
            idle.then(|| send(Action::IncludeUnlabeled(!dialog.all))),
        );
        let count_label =
            |n: usize, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
        let mut header = column![
            text("Number compounds in files").size(17),
            text("Manual labels stay fixed. Only changed files are copied.")
                .size(12)
                .style(muted_text),
        ]
        .spacing(5);
        if idle && dialog.plan.is_none() {
            header = header.push(self.compound_series_picker(
                &dialog.source,
                Source::current_drawing(self),
                &dialog.start,
                |s| Message::CompoundBatch(Action::Source(s)),
                |v| Message::CompoundBatch(Action::Start(v)),
            ));
        } else {
            let summary = if matches!(dialog.source, Source::Last(_)) {
                dialog.source.to_string()
            } else {
                format!("{} · Start at {}", dialog.source, dialog.start)
            };
            header = header.push(text(summary).size(12));
        }
        let mut entries = column![].spacing(7).width(Length::Fill);
        let offset = dialog.page * PAGE;
        let mut destination = None;
        let mut secondary: Vec<Element<'_, Message>> = Vec::new();
        let confirm = if let Some(plan) = &dialog.plan {
            let summary = plan.summary;
            header = header
                .push(
                    text(format!(
                        "{} · {} · {} changed",
                        count_label(summary.inputs, "file"),
                        count_label(summary.drawings, "drawing"),
                        count_label(summary.changed_files, "file")
                    ))
                    .size(14),
                )
                .push(
                    text(format!(
                        "{} added · {} updated · {} skipped · {}",
                        count_label(summary.added, "label"),
                        summary.updated,
                        count_label(summary.skipped, "file"),
                        count_label(summary.conflicts, "conflict")
                    ))
                    .size(12)
                    .style(muted_text),
                );
            if let Some(background) = summary.office_background {
                header = header.push(
                    text(format!(
                        "Object previews use {background}. Older objects may use white instead."
                    ))
                    .size(12)
                    .style(muted_text),
                );
            }
            if summary.conflicts > 0 {
                header = header.push(
                    text("Resolve the conflicts and preview again before saving.")
                        .size(12)
                        .style(error_text),
                );
            } else if summary.changed_files == 0 {
                header = header.push(
                    text("No copies to save. Check the file list and numbering options.")
                        .size(12)
                        .style(muted_text),
                );
            } else {
                let path = dialog.parent.as_ref().map_or_else(
                    || {
                        "Choose where to create the new folder. Originals stay unchanged."
                            .to_owned()
                    },
                    |dir| format!("New folder inside {}", dir.display()),
                );
                let choose = if dialog.parent.is_some() {
                    "Change folder…"
                } else {
                    "Choose folder…"
                };
                destination = Some(
                    row![
                        accessible_command(
                            "compound-batch-destination",
                            "Choose where to save numbered copies",
                            choose
                        )
                        .on_press_maybe(idle.then(|| send(Action::ChooseParent))),
                        text(path).size(12).style(muted_text).width(Length::Fill)
                    ]
                    .align_y(Alignment::Center)
                    .spacing(10),
                );
            }
            let page = plan
                .details
                .chunks(PAGE)
                .nth(dialog.page)
                .unwrap_or_default();
            for line in page {
                entries = entries.push(text(line.as_str()).size(13));
            }
            secondary.push(
                accessible_command(
                    "compound-batch-back",
                    "Back to input files",
                    "Back to files",
                )
                // The visible rows are plain text, outside the platform control tree.
                .value(page.join("\n"))
                .on_press_maybe(idle.then(|| send(Action::Back)))
                .into(),
            );
            accessible_command(
                "compound-batch-save",
                "Save numbered copies in a new folder",
                "Save copies",
            )
            .on_press_maybe(
                (dialog.can_save() && dialog.parent.is_some()).then(|| send(Action::Save)),
            )
        } else {
            let actions = row![
                accessible_command(
                    "compound-batch-files",
                    "Choose files to number",
                    "Add files…"
                )
                .on_press_maybe(idle.then(|| send(Action::Add(Picker::Files)))),
                accessible_command(
                    "compound-batch-office",
                    "Choose Word, PowerPoint or Excel files with ReShiki objects or editable pictures",
                    "Add Office files…"
                )
                .on_press_maybe(idle.then(|| send(Action::Add(Picker::Office)))),
                accessible_command(
                    "compound-batch-folders",
                    "Choose folders of drawings",
                    "Add folders…"
                )
                .on_press_maybe(idle.then(|| send(Action::Add(Picker::Folders)))),
                space::horizontal(),
                text(format!("{count} selected")).size(12).style(muted_text),
                accessible_command(
                    "compound-batch-clear",
                    "Remove all selected files and folders",
                    "Clear"
                )
                .on_press_maybe((idle && count > 0).then(|| send(Action::Clear)))
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            header = header.push(actions).push(scope);
            if count == 0 {
                let formats = "ReShiki files, objects and editable pictures in DOCX, PPTX and XLSX";
                entries = entries.push(
                    container(
                        column![
                            text("Drop files or folders here").size(15),
                            text(formats).size(12).style(muted_text),
                        ]
                        .spacing(6)
                        .align_x(Alignment::Center),
                    )
                    .center_x(Length::Fill)
                    .padding([52, 12])
                    .style(|theme| {
                        let colors = crate::appearance::panel_colors(theme);
                        container::Style {
                            background: Some(colors.raised.into()),
                            border: iced::Border {
                                color: colors.border,
                                width: 1.,
                                radius: 8.into(),
                            },
                            ..Default::default()
                        }
                    }),
                );
            }
            for (i, path) in dialog.inputs.iter().enumerate().skip(offset).take(PAGE) {
                entries = entries.push(
                    row![
                        text(path.display().to_string())
                            .size(12)
                            .width(Length::Fill),
                        accessible_command(
                            format!("compound-batch-remove-{i}"),
                            format!("Remove {}", path.display()),
                            "Remove"
                        )
                        .on_press_maybe(idle.then(|| send(Action::Remove(path.clone()))))
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
            secondary.push(
                text("Folders include subfolders. Files are read in path order.")
                    .size(11)
                    .style(muted_text)
                    .width(Length::Fill)
                    .into(),
            );
            accessible_command(
                "compound-batch-preview",
                "Preview label changes",
                "Preview changes",
            )
            .on_press_maybe((idle && count > 0).then(|| send(Action::Preview)))
        };
        let pages = dialog.pages();
        let pager = (pages > 1).then(|| {
            row![
                accessible_command("compound-batch-prev", "Previous page", "Previous")
                    .on_press_maybe(
                        (idle && dialog.page > 0)
                            .then(|| send(Action::Page(dialog.page.saturating_sub(1))))
                    ),
                text(format!("Page {} of {pages}", dialog.page + 1))
                    .size(12)
                    .style(muted_text),
                accessible_command("compound-batch-next", "Next page", "Next").on_press_maybe(
                    (idle && dialog.page + 1 < pages).then(|| send(Action::Page(dialog.page + 1)))
                ),
            ]
            .align_y(Alignment::Center)
            .spacing(10)
        });
        let waiting = dialog.work.as_ref().map(|(work, ticket)| {
            let message = if ticket.load(Ordering::Relaxed) {
                "Canceling…"
            } else {
                match work {
                    Work::Picking | Work::Destination => "Waiting for file selection…",
                    Work::Preview => "Checking labels and preparing a preview…",
                    Work::Save => "Saving numbered copies…",
                }
            };
            text(message).size(12).style(muted_text)
        });
        let error = dialog
            .error
            .as_deref()
            .map(|e| text(format!("{e:.320}")).size(12).style(error_text));
        let cancel = accessible_command("compound-batch-cancel", "Cancel", "Cancel")
            .on_press_maybe(
                dialog
                    .work
                    .as_ref()
                    .is_none_or(|(_, ticket)| !ticket.load(Ordering::Relaxed))
                    .then(|| close.clone()),
            );
        let content = column![
            header,
            horizontal_line(),
            padded_scrollable(entries)
                .id("compound-batch-list")
                .height(Length::Fill),
            pager,
            destination,
            error,
            waiting,
            dialog_actions(secondary, cancel, confirm.style(crate::appearance::primary)),
        ]
        .spacing(12)
        .height(Length::Fill);
        modal(base, content.into(), 680., 535., Placement::Center, close)
    }
}

#[cfg(test)]
mod tests;
