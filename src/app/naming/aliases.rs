//! Source-labelled aliases share the Import dock and normal linked captions.
use super::super::workspace::{accessible_command, control, hover_hint, muted_text, section};
use super::*;
use iced::widget::{column, rich_text, span, text::Span};
use reshiki::typography::{NameRun, name_markup};

pub(super) fn chemical_name_spans(
    name: &str,
    size: f32,
    family: &'static str,
) -> Vec<Span<'static>> {
    let markup = name_markup(name).unicode();
    let mut spans = vec![];
    let mut end = 0;
    let mut push = |text: &str, kind: Option<NameRun>, suffix: &str| {
        if text.is_empty() {
            return;
        }
        let mut text = text.to_owned();
        // Keep font changes within words visible to cosmic-text.
        if !text.ends_with(char::is_whitespace) && suffix.starts_with(|c: char| !c.is_whitespace())
        {
            text.push('\u{2060}');
        }
        let font = iced::Font {
            style: if kind == Some(NameRun::Italic) {
                iced::font::Style::Italic
            } else {
                iced::font::Style::Normal
            },
            ..iced::Font::with_name(family)
        };
        spans.push(
            span(text)
                .font(font)
                .size(if kind == Some(NameRun::SmallCaps) {
                    size * 0.8
                } else {
                    size
                }),
        );
    };
    for (range, kind) in &markup.runs {
        let (prefix, suffix) = markup.text.split_at(range.start);
        push(prefix.split_at(end).1, None, suffix);
        let (text, suffix) = suffix.split_at(range.len());
        push(text, Some(*kind), suffix);
        end = range.end;
    }
    push(markup.text.split_at(end).1, None, "");
    spans
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasTarget {
    Import,
    Structure,
}
#[derive(Debug, Clone)]
pub enum AliasAction {
    Copy(AliasTarget, usize),
    UseBelow(Option<usize>),
    Caption(usize),
    CopyAlternative(usize),
    AlternativeCaption(usize),
}

pub(super) enum CaptionName {
    Alias(usize),
    Alternative(usize),
}

impl App {
    pub(super) fn alias_record(&self, target: AliasTarget) -> Option<&Record> {
        if self.tab.naming.pending.is_some() {
            return None;
        }
        match target {
            AliasTarget::Import => {
                let preview = self.tab.naming.preview.as_ref()?;
                (!preview.modified && self.tab.naming.smiles == preview.smiles)
                    .then_some(&preview.record)
            }
            AliasTarget::Structure => {
                let (ticket, record) = self.tab.naming.structure.as_ref()?;
                ticket
                    .is_current(self.tab.revision, self.tab.file_epoch)
                    .then_some(record)
            }
        }
    }

    pub(super) fn naming_alias_action(&mut self, action: AliasAction) -> Task<Message> {
        match action {
            AliasAction::Copy(target, index) => {
                if let Some(alias) = self
                    .alias_record(target)
                    .and_then(|r| r.synonyms.get(index))
                {
                    return iced::clipboard::write(alias.name.clone());
                }
            }
            AliasAction::UseBelow(index) => {
                if self
                    .alias_record(AliasTarget::Import)
                    .is_some_and(|record| index.is_none_or(|i| record.synonyms.get(i).is_some()))
                {
                    self.tab.naming.import_alias = index;
                    self.tab.naming.add_name_below = true;
                }
            }
            AliasAction::Caption(index) => {
                self.insert_name_caption(Some(CaptionName::Alias(index)))
            }
            AliasAction::CopyAlternative(index) => {
                if let Some(alternative) = self
                    .alias_record(AliasTarget::Structure)
                    .and_then(|record| record.alternatives.get(index))
                {
                    return iced::clipboard::write(alternative.name.clone());
                }
            }
            AliasAction::AlternativeCaption(index) => {
                self.insert_name_caption(Some(CaptionName::Alternative(index)));
            }
        }
        Task::none()
    }

    pub(super) fn alias_controls<'a>(
        &'a self,
        target: AliasTarget,
        record: &'a Record,
    ) -> Element<'a, Message> {
        let available = self.alias_record(target).is_some();
        let family = reshiki::style::font_name(&self.tab.doc.drawing_style.font_family);
        let prefix = match target {
            AliasTarget::Import => "import-name",
            AliasTarget::Structure => "naming",
        };
        if record.synonyms.is_empty() {
            return column![].into();
        }
        let mut content = column![section("Aliases")].spacing(6);
        for (index, alias) in record.synonyms.iter().enumerate() {
            let selected =
                target == AliasTarget::Import && self.tab.naming.import_alias == Some(index);
            let source = alias.source.label();
            content = content.push(
                column![
                    hover_hint(
                        rich_text(chemical_name_spans(&alias.name, 12., family)),
                        source.clone(),
                        iced::widget::tooltip::Position::Top,
                    ),
                    row![
                        accessible_command(
                            format!("{prefix}-alias-copy-{index}"),
                            format!("Copy alias {}", alias.name),
                            "Copy"
                        )
                        .value(source)
                        .on_press_maybe(available.then_some(Message::Naming(Action::Alias(
                            AliasAction::Copy(target, index)
                        )))),
                        accessible_command(
                            format!("{prefix}-alias-caption-{index}"),
                            format!(
                                "{} {}",
                                if target == AliasTarget::Import {
                                    "Use alias below"
                                } else {
                                    "Insert alias caption"
                                },
                                alias.name
                            ),
                            if target == AliasTarget::Import {
                                "Use below"
                            } else {
                                "Insert caption"
                            }
                        )
                        .checked(selected)
                        .style(control(selected))
                        .on_press_maybe(
                            (available && self.naming_can_edit()).then_some(Message::Naming(
                                Action::Alias(if target == AliasTarget::Import {
                                    AliasAction::UseBelow(Some(index))
                                } else {
                                    AliasAction::Caption(index)
                                })
                            ))
                        ),
                    ]
                    .spacing(4),
                ]
                .spacing(3),
            );
        }
        if target == AliasTarget::Import && self.tab.naming.import_alias.is_some() {
            content = content.push(
                accessible_command(
                    "import-name-original-caption",
                    "Use original input name below",
                    "Use original name below",
                )
                .on_press_maybe(
                    available
                        .then_some(Message::Naming(Action::Alias(AliasAction::UseBelow(None)))),
                ),
            );
        }
        content.into()
    }

    pub(super) fn generated_name_controls(&self) -> Element<'_, Message> {
        let mut content = column![].spacing(8);
        if let Some(error) = &self.tab.naming.structure_error {
            content = content.push(text(error).size(12).color(self.theme().palette().danger));
        }
        if let Some((ticket, record)) = &self.tab.naming.structure {
            let current = ticket.is_current(self.tab.revision, self.tab.file_epoch);
            let retained = record.is_retained_name();
            content = content.push(section(if retained {
                "Retained name"
            } else {
                "Generated systematic name"
            }));
            if !current {
                content = content.push(
                    text("Drawing changed · Generate the name again")
                        .size(11)
                        .style(muted_text),
                );
            }
            if let Some(name) = &record.systematic_name {
                content = content.push(self.locant_name(name, LocantTarget::Structure, 13.));
            }
            if !retained && let Some(status) = record.name_status {
                content = content.push(hover_hint(
                    container(text(status.label()).size(11).style(muted_text))
                        .id("naming.name-status")
                        .padding([3, 6])
                        .style(container::rounded_box),
                    status.detail(),
                    iced::widget::tooltip::Position::Top,
                ));
            }
            if let Some(note) = record.omitted_stereo_note() {
                content = content.push(
                    container(text(note).size(11).style(muted_text))
                        .id("naming.omitted-stereo")
                        .padding([3, 6])
                        .style(container::rounded_box),
                );
            }
            let provenance = record
                .warnings
                .iter()
                .find(|warning| warning.starts_with("Generated by openclatura "));
            let source = provenance
                .cloned()
                .unwrap_or_else(|| record.provenance.label());
            let check = if retained {
                "Exact structure match"
            } else if matches!(
                record.name_status,
                Some(naming::NameStatus::NotPreferred(
                    naming::NameReason::RadicalIon
                ))
            ) {
                "Checked on the neutral parent"
            } else {
                "Checked by parsing it back"
            };
            content = content.push(hover_hint(
                text(check).size(11).style(muted_text),
                if retained {
                    format!("{source}\n{}", naming::RETAINED_NAME_DETAIL)
                } else {
                    source.clone()
                },
                iced::widget::tooltip::Position::Top,
            ));
            for warning in record
                .warnings
                .iter()
                .filter(|warning| Some(*warning) != provenance)
            {
                content = content.push(text(warning).size(11));
            }
            content = content.push(
                row![
                    accessible_command(
                        "naming.copy-name",
                        if retained {
                            "Copy retained name"
                        } else {
                            "Copy systematic name"
                        },
                        "Copy name"
                    )
                    .value(source)
                    .on_press(Message::Naming(Action::CopyName)),
                    accessible_command(
                        "naming.copy-formatted-name",
                        if retained {
                            "Copy formatted retained name"
                        } else {
                            "Copy formatted systematic name"
                        },
                        "Copy formatted name"
                    )
                    .on_press(Message::Naming(Action::CopyFormattedName)),
                    accessible_command(
                        "naming.caption",
                        if retained {
                            "Insert retained name caption"
                        } else {
                            "Insert systematic name caption"
                        },
                        "Insert caption"
                    )
                    .on_press_maybe(
                        (current && self.naming_can_show_molecule())
                            .then_some(Message::Naming(Action::Caption))
                    ),
                ]
                .spacing(4)
                .wrap(),
            );
            if !record.alternatives.is_empty() {
                content = content.push(section("Other names"));
                let family = reshiki::style::font_name(&self.tab.doc.drawing_style.font_family);
                for (index, alternative) in record.alternatives.iter().enumerate() {
                    content = content.push(
                        column![
                            rich_text(chemical_name_spans(&alternative.name, 12., family)),
                            hover_hint(
                                container(
                                    text(alternative.status.label()).size(11).style(muted_text)
                                )
                                .padding([3, 6])
                                .style(container::rounded_box),
                                alternative.status.detail(),
                                iced::widget::tooltip::Position::Top,
                            ),
                            row![
                                accessible_command(
                                    format!("naming-alternative-copy-{index}"),
                                    format!("Copy alternative {}", alternative.name),
                                    "Copy",
                                )
                                .on_press_maybe(current.then_some(
                                    Message::Naming(Action::Alias(AliasAction::CopyAlternative(
                                        index
                                    ),))
                                )),
                                accessible_command(
                                    format!("naming-alternative-caption-{index}"),
                                    format!("Insert alternative caption {}", alternative.name),
                                    "Insert caption",
                                )
                                .on_press_maybe(
                                    (current && self.naming_can_show_molecule()).then_some(
                                        Message::Naming(Action::Alias(
                                            AliasAction::AlternativeCaption(index)
                                        )),
                                    ),
                                ),
                            ]
                            .spacing(4),
                        ]
                        .spacing(3),
                    );
                }
            }
            content = content.push(self.alias_controls(AliasTarget::Structure, record));
        }
        content.into()
    }
}

#[cfg(test)]
mod tests;
