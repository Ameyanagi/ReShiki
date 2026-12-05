//! Chemical names share the ordinary Import dock. Insertion resolves and
//! verifies locally in one action; opening the editable preview is optional.
use super::super::workspace::{accessible_checkbox, accessible_command, hover_hint, muted_text};
use super::*;
use crate::app::engine_jobs::InsertPlacement;
use iced::widget::{Space, column, stack, tooltip};

const DETAILS: &str = "Names are parsed locally by default. Online lookup sends a name to PubChem only after you confirm. Ambiguous results and unsupported chemistry are rejected.";

impl App {
    pub(in crate::app) fn wants_name_caption(&self) -> bool {
        self.tab.naming.add_name_below
    }

    pub(in crate::app) fn imported_name_notice(&self, query: &str) -> Option<&str> {
        let state = &self.tab.naming;
        state
            .notice
            .as_ref()
            .filter(|_| state.name.trim() == query)
            .map(Notice::summary)
    }

    pub(in crate::app) fn cancel_add_name(&mut self) -> bool {
        let cancelled = matches!(
            self.tab.naming.pending,
            Some(Pending::Import {
                placement: InsertPlacement::ViewCenter,
                ..
            })
        );
        if cancelled {
            let _ = self.naming_action(Action::Cancel);
        }
        cancelled
    }

    pub(in crate::app) fn cancel_name_import(&mut self) {
        self.tab.naming.online_confirmation = None;
        if matches!(
            self.tab.naming.pending,
            Some(
                Pending::Import { .. }
                    | Pending::Request(_)
                    | Pending::Preview(_)
                    | Pending::Online(_)
            )
        ) {
            let _ = self.naming_action(Action::Cancel);
        }
    }

    pub(in crate::app) fn insert_name_import(
        &mut self,
        placement: InsertPlacement,
    ) -> Task<Message> {
        if !self.naming_can_edit()
            || self.tab.naming.pending.is_some()
            || self.tab.naming.name.trim().is_empty()
        {
            return Task::none();
        }
        let caption = self.tab.naming.add_name_below;
        if self.tab.naming.preview.is_some() {
            return self.insert_import_preview(caption, placement);
        }
        let name = match self.tab.naming.name_to_resolve() {
            Ok(name) => name,
            Err(error) => {
                // A sequence-mode error names the bad symbol, so show it.
                self.tab.naming.notice = Some(Notice::new(NoticeKind::Retry, error.to_string()));
                return Task::none();
            }
        };
        let (ticket, cancel) = self.begin_naming(|ticket| Pending::Import {
            ticket,
            add_caption: caption,
            placement,
        });
        let engine = self.engine.clone();
        let options = (&self.tab.doc.drawing_style).into();
        Task::perform(
            resolve_preview(engine, name, cancel, options),
            move |result| Message::Naming(Action::Finished(ticket, Box::new(result))),
        )
    }

    pub(super) fn insert_import_preview(
        &mut self,
        caption: bool,
        placement: InsertPlacement,
    ) -> Task<Message> {
        if !self.naming_can_edit() || self.tab.naming.pending.is_some() {
            self.tab.naming.notice = Some(Notice::new(
                NoticeKind::Retry,
                "Finish the current edit, then try again.",
            ));
            return Task::none();
        }
        let Some(preview) = self.tab.naming.preview.clone() else {
            return Task::none();
        };
        if self.tab.naming.smiles != preview.smiles {
            self.tab.naming.notice = Some(Notice::new(
                NoticeKind::Retry,
                "Apply the edited SMILES before inserting.",
            ));
            return Task::none();
        }
        // The caption keeps the drawn identity: layout may add an explicit
        // stereo hydrogen (e.g. proline in a macrocycle) that the parser's
        // SMILES leaves implicit.
        let identity = match naming::structure_smiles(&preview.document)
            .and_then(|actual| naming::verify_identity(&preview.identity, &actual).map(|()| actual))
        {
            Ok(identity) => identity,
            Err(error) => {
                self.tab.naming.notice = Some(Notice::new(NoticeKind::Unsupported, error));
                return Task::none();
            }
        };
        let multicomponent = preview.is_multicomponent();
        let mut document = locants::insertion_document(&preview, self.tab.naming.number_by_locants);
        let omit_caption = caption && preview.identity != preview.record.canonical_smiles;
        let caption_text = if let Some(index) = self.tab.naming.import_alias {
            let Some(alias) = preview.record.synonyms.get(index) else {
                self.tab.naming.notice = Some(Notice::new(
                    NoticeKind::Retry,
                    "The alias choice changed. Choose its name again.",
                ));
                return Task::none();
            };
            alias.name.clone()
        } else {
            preview.record.title.clone()
        };
        if caption && !omit_caption && !multicomponent {
            let atoms = document
                .atoms
                .iter()
                .map(|atom| atom.id)
                .collect::<Vec<_>>();
            if let Err(error) = reshiki::molecule_names::show(
                &mut document,
                &atoms,
                caption_text,
                identity,
                self.tab.caption_format.clone(),
                self.appearance.name_typography,
            ) {
                self.tab.naming.notice = Some(Notice::new(NoticeKind::Failed, error));
                return Task::none();
            }
        }
        let before = self.tab.doc.clone();
        let Some(selected) = self.insert_structure(&document, placement) else {
            self.tab.doc = before;
            self.error = true;
            let title = &preview.record.title;
            self.status = format!("Could not insert {title}");
            return Task::none();
        };
        self.commit_structure_insert(before, selected, placement);
        if self.error {
            return Task::none();
        }
        self.tool = Tool::Select;
        // One-step insertion still states what was assumed or ignored.
        let lead = if multicomponent {
            Some(MULTICOMPONENT_HINT)
        } else {
            omit_caption.then_some("Edited structure inserted; original name omitted.")
        };
        let notes: Vec<_> = lead
            .into_iter()
            .chain(preview.record.warnings.iter().map(String::as_str))
            .collect();
        self.tab.naming.notice =
            (!notes.is_empty()).then(|| Notice::new(NoticeKind::Info, notes.join(" · ")));
        self.status = if multicomponent {
            format!("Inserted {} as separate components", preview.record.title)
        } else if omit_caption {
            "Inserted edited structure · Original name omitted".into()
        } else {
            format!("Inserted {}", preview.record.title)
        };
        if placement == InsertPlacement::ViewCenter
            && self.tabs.temporary_depth == 0
            && self.inspector_open
            && self.inspector_tab == InspectorTab::Templates
        {
            super::super::add_panel::focus_drawing_after_insert()
        } else {
            Task::none()
        }
    }

    pub(in crate::app) fn name_import_panel(&self) -> Element<'_, Message> {
        let state = &self.tab.naming;
        let idle = state.pending.is_none();
        let has_name = !state.name.trim().is_empty();
        let ready = idle
            && has_name
            && self.naming_can_edit()
            && state
                .preview
                .as_ref()
                .is_none_or(|preview| state.smiles == preview.smiles);
        let changed = state
            .preview
            .as_ref()
            .is_some_and(|preview| preview.modified);
        let multicomponent = state
            .preview
            .as_ref()
            .is_some_and(Preview::is_multicomponent);
        let caption = state.add_name_below && !changed && !multicomponent;
        let input = text_input(
            "import-name",
            "Chemical name",
            "Chemical name, e.g. ethanol",
            &state.name,
        )
        .size(13)
        .padding(iced::Padding {
            right: 32.,
            ..iced::Padding::new(8.)
        })
        .on_input(|value| Message::Naming(Action::Name(value)))
        .on_submit_maybe(ready.then_some(Message::Naming(Action::InsertName)));
        let clear = accessible_command("import-clear", "Clear chemical name input", "×")
            .padding(0)
            .width(24)
            .height(24)
            .on_press_maybe((!state.name.is_empty()).then_some(Message::Naming(Action::ClearName)));
        let input = stack![
            input,
            container(hover_hint(
                clear,
                "Clear chemical name input",
                tooltip::Position::Left,
            ))
            .padding(4)
            .width(Length::Fill)
            .align_right(Length::Fill),
        ];
        let mut content = column![
            input,
            accessible_checkbox(
                "import-name-peptide-sequence",
                "Peptide sequence",
                state.peptide_sequence,
                Some(Message::Naming(Action::PeptideSequence(
                    !state.peptide_sequence
                ))),
            ),
            accessible_checkbox(
                "import-name-caption",
                "Add name below",
                caption,
                (idle && !changed && !multicomponent)
                    .then_some(Message::Naming(Action::AddNameBelow(!state.add_name_below))),
            ),
            self.name_locant_checkbox("import-name-number-by-locants", idle),
            row![
                button(
                    "import-name-preview",
                    "Optional editable preview",
                    text(if state.preview_open {
                        "Hide preview"
                    } else {
                        "Preview"
                    })
                    .size(12)
                )
                .expanded(state.preview_open)
                .padding([6, 10])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    (idle && has_name)
                        .then_some(Message::Naming(Action::PreviewOpen(!state.preview_open)))
                ),
                Space::new().width(Length::Fill),
                // Right-aligned, as Insert is in Structure mode.
                button(
                    "import-name-insert",
                    "Insert chemical name as structure",
                    text("Insert").size(12)
                )
                .value(
                    state
                        .preview
                        .as_ref()
                        .map_or_else(String::new, |preview| preview.record.provenance.label())
                )
                .padding([6, 12])
                .style(crate::appearance::primary)
                .on_press_maybe(ready.then_some(Message::InsertInput)),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        ]
        .spacing(10);
        if let Some(index) = state.import_alias
            && let Some(alias) = state
                .preview
                .as_ref()
                .and_then(|p| p.record.synonyms.get(index))
        {
            content = content.push(
                text(format!("Name below: {}", alias.name))
                    .size(11)
                    .style(muted_text),
            );
        }
        if let Some(notice) = &state.notice {
            let summary = text(notice.summary()).size(12);
            content = content.push(if notice.kind == NoticeKind::Info {
                summary.style(muted_text)
            } else {
                summary.color(self.theme().palette().danger)
            });
        }
        content = content.push(self.online_name_controls());
        if !idle {
            content = content.push(
                row![
                    text(self.naming_working_label()).size(12),
                    accessible_command("import-name-cancel", "Cancel name import", "Cancel")
                        .on_press(Message::Naming(Action::Cancel)),
                ]
                .spacing(10)
                .align_y(iced::Alignment::Center),
            );
        }
        if state.preview_open
            && let Some(preview) = &state.preview
        {
            content = content.push(self.compact_name_preview(preview));
        }
        content = content.push(
            accessible_command(
                "import-name-details",
                "Name import details",
                if state.details_open {
                    "▾ Details"
                } else {
                    "▸ Details"
                },
            )
            .expanded(state.details_open)
            .on_press(Message::Naming(Action::DetailsOpen(!state.details_open))),
        );
        if state.details_open {
            content = content.push(self.name_import_details(idle && has_name));
        }
        content.into()
    }

    /// Details: what the parser does, its provenance, aliases and the
    /// generated name of the selection.
    fn name_import_details(&self, can_resolve: bool) -> Element<'_, Message> {
        let state = &self.tab.naming;
        let idle = state.pending.is_none();
        let mut content = column![text(DETAILS).size(11).style(muted_text)].spacing(10);
        if state.preview.is_none() {
            content = content.push(
                accessible_command(
                    "import-name-resolve",
                    "Resolve chemical name without inserting",
                    "Resolve name",
                )
                .on_press_maybe(can_resolve.then_some(Message::Naming(Action::Resolve))),
            );
        }
        // The summary above already shows a notice that is its own detail.
        if let Some(notice) = &state.notice
            && notice.summary() != notice.detail
        {
            content = content.push(text(&notice.detail).size(11));
        }
        if let Some(preview) = &state.preview {
            if let Some(name) = preview.record.interpreted_name() {
                content = content.push(text(format!("Read as {name}")).size(11).style(muted_text));
            }
            content = content.push(hover_hint(
                text(
                    if matches!(
                        preview.record.provenance,
                        naming::Provenance::PubChem { .. }
                    ) {
                        "Name found on PubChem"
                    } else {
                        "Name parsed"
                    },
                )
                .size(11)
                .style(muted_text),
                preview.record.provenance.label(),
                iced::widget::tooltip::Position::Top,
            ));
            for warning in preview.record.warnings.iter().chain(&preview.warnings) {
                content = content.push(text(warning).size(11));
            }
            if preview.modified {
                content = content.push(
                    text("Edited preview · Aliases need the original name")
                        .size(11)
                        .style(muted_text),
                );
            } else if !preview.is_multicomponent() {
                content = content.push(self.alias_controls(AliasTarget::Import, &preview.record));
            }
        }
        content = content.push(
            accessible_command(
                "import-name-generate",
                "Generate selected structure name locally",
                "Generate selected name",
            )
            .on_press_maybe(
                (idle && !self.tab.selected.is_empty())
                    .then_some(Message::Naming(Action::Generate)),
            ),
        );
        content.push(self.generated_name_controls()).into()
    }

    fn compact_name_preview<'a>(&'a self, preview: &'a Preview) -> Element<'a, Message> {
        let state = &self.tab.naming;
        let idle = state.pending.is_none();
        let mut content = column![
            self.locant_name(&preview.record.title, LocantTarget::Preview, 13.),
            self.name_preview_canvas(preview, 160.),
            text(crate::app::workspace::atom_bond_counts(
                preview.document.atoms.len(),
                preview.document.bonds.len(),
            ))
            .size(11)
            .style(muted_text),
            text_input(
                "import-name-smiles",
                "Preview SMILES",
                "SMILES",
                &state.smiles
            )
            .size(12)
            .padding(7)
            .on_input(|value| Message::Naming(Action::Smiles(value))),
            row![
                accessible_command("import-name-apply", "Apply preview SMILES", "Apply")
                    .on_press_maybe(idle.then_some(Message::Naming(Action::UpdatePreview))),
                accessible_command("import-name-reset", "Reset parsed structure", "Reset")
                    .on_press_maybe(idle.then_some(Message::Naming(Action::RestorePreview))),
            ]
            .spacing(4),
        ]
        .spacing(8);
        if preview.modified {
            content = content.push(
                text("Edited structure: name below is omitted.")
                    .size(11)
                    .style(muted_text),
            );
        }
        content.into()
    }
}

#[cfg(test)]
mod tests;
