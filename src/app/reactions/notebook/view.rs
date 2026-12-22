//! Compact accessible rows for a read reaction notebook (#1325).

use crate::app::{
    Message,
    inspector::card,
    workspace::{control, error_text, muted_text},
};
use iced::widget::{column, row, text};
use iced::{Alignment, Element, Length, Theme};
use reshiki::{
    arrow_labels::Side,
    notebook::{
        Coefficient, Condition, Diagnostic, Link, Notebook, Participant, Resolution, Source,
        Status, Step,
    },
};
use std::collections::HashMap;

/// Preformatted notebook summary and step rows, built once per read snapshot so
/// rendering borrows slices instead of rebuilding strings and maps each frame.
pub(super) struct Preview {
    summary: String,
    unassigned: Option<String>,
    empty_notice: Option<&'static str>,
    steps: Vec<StepRow>,
}

struct StepRow {
    id: String,
    title: String,
    status: Status,
    equation: String,
    reagents: Option<String>,
    conditions: Vec<String>,
    evidence: Option<String>,
    diagnostics: Vec<String>,
    accessible_name: String,
}

impl Preview {
    pub(super) fn from_notebook(book: &Notebook) -> Self {
        let summary = summary_line(book);
        let unassigned = unassigned_line(&book.summary.unassigned_arrows);
        if book.steps.is_empty() {
            let empty_notice = if book.summary.unassigned_arrows.is_empty() {
                "No recorded steps."
            } else {
                "No recorded steps; assign roles to a reaction arrow."
            };
            return Self {
                summary,
                unassigned,
                empty_notice: Some(empty_notice),
                steps: Vec::new(),
            };
        }

        let step_numbers: HashMap<u64, usize> = book
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| (step.id, index + 1))
            .collect();

        let steps = book
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| StepRow::from_step(book, index, step, &step_numbers))
            .collect();

        Self {
            summary,
            unassigned,
            empty_notice: None,
            steps,
        }
    }
}

impl StepRow {
    fn from_step(
        book: &Notebook,
        index: usize,
        step: &Step,
        step_numbers: &HashMap<u64, usize>,
    ) -> Self {
        let equation = equation_line(step);
        let reagents = (!step.agents.is_empty())
            .then(|| format!("Reagents: {}", join_participants(&step.agents)));
        let conditions = condition_lines(&step.conditions);
        let evidence = evidence_line(book, step, step_numbers);
        let accessible_name =
            accessible_name(index, step, &equation, reagents.as_deref(), &conditions);
        let diagnostics = step.diagnostics.iter().map(diagnostic_line).collect();

        Self {
            id: format!("notebook.step.{index}"),
            title: format!("Step {}", index + 1),
            status: step.status,
            equation,
            reagents,
            conditions,
            evidence,
            diagnostics,
            accessible_name,
        }
    }
}

pub(super) fn rows(preview: &Preview, owner: u64) -> Element<'_, Message> {
    let mut body = column![wrapped(preview.summary.as_str(), 12)]
        .spacing(6)
        .width(Length::Fill);

    if let Some(unassigned) = preview.unassigned.as_deref() {
        body = body.push(wrapped(unassigned, 11).style(error_text));
    }

    if let Some(empty) = preview.empty_notice {
        return body.push(wrapped(empty, 11).style(muted_text)).into();
    }

    for (index, step) in preview.steps.iter().enumerate() {
        body = body.push(step_row(index, step, owner));
    }

    body.into()
}

fn step_row<'a>(index: usize, step: &'a StepRow, owner: u64) -> Element<'a, Message> {
    let mut content = column![
        row![
            wrapped(step.title.as_str(), 12),
            text(status_label(step.status))
                .size(11)
                .wrapping(text::Wrapping::None)
                .style(status_style(step.status)),
        ]
        .spacing(6)
        .width(Length::Fill)
        .align_y(Alignment::Center),
        wrapped(step.equation.as_str(), 12),
    ]
    .spacing(3)
    .width(Length::Fill);

    if let Some(line) = step.reagents.as_deref() {
        content = content.push(wrapped(line, 11).style(muted_text));
    }
    for line in &step.conditions {
        content = content.push(wrapped(line.as_str(), 11).style(muted_text));
    }
    if let Some(line) = step.evidence.as_deref() {
        content = content.push(wrapped(line, 11).style(muted_text));
    }
    for diagnostic in &step.diagnostics {
        content = content.push(wrapped(diagnostic.as_str(), 11).style(error_text));
    }

    card(
        reshiki::accessibility::button(step.id.as_str(), step.accessible_name.as_str(), content)
            .owner(owner)
            .width(Length::Fill)
            .padding([7, 9])
            .style(control(false))
            .on_press(Message::Reaction(super::super::Action::SelectStep(index))),
    )
}

fn wrapped<'a>(content: impl text::IntoFragment<'a>, size: u32) -> text::Text<'a> {
    text(content)
        .size(size)
        .width(Length::Fill)
        .wrapping(text::Wrapping::WordOrGlyph)
}

fn ready_text(theme: &Theme) -> text::Style {
    let colors = crate::appearance::panel_colors(theme);
    text::Style {
        color: Some(crate::appearance::readable(
            theme.palette().success,
            &[colors.card, colors.hover],
            reshiki::color_contrast::TEXT_TARGET,
        )),
    }
}

fn status_style(status: Status) -> fn(&Theme) -> text::Style {
    match status {
        Status::Ready => ready_text,
        Status::Partial => error_text,
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Ready => "Ready",
        Status::Partial => "Partial",
    }
}

fn summary_line(book: &Notebook) -> String {
    let steps = book.steps.len();
    let mut parts = vec![
        format!("{steps} step{}", if steps == 1 { "" } else { "s" }),
        format!("{} ready", book.summary.ready),
        format!("{} partial", book.summary.partial),
    ];
    if !book.links.is_empty() {
        let count = book.links.len();
        parts.push(format!("{count} link{}", if count == 1 { "" } else { "s" }));
    }
    parts.join(" · ")
}

fn unassigned_line(arrows: &[Source]) -> Option<String> {
    if arrows.is_empty() {
        return None;
    }
    let count = arrows.len();
    let noun = if count == 1 { "arrow" } else { "arrows" };
    let ids: Vec<u64> = arrows
        .iter()
        .filter_map(|source| source.object_id)
        .collect();
    if ids.is_empty() {
        return Some(format!("{count} unassigned {noun}"));
    }
    const LIMIT: usize = 4;
    let mut listed: Vec<String> = ids.iter().take(LIMIT).map(|id| format!("#{id}")).collect();
    if let Some(extra) = ids.len().checked_sub(LIMIT).filter(|&n| n > 0) {
        listed.push(format!("+{extra} more"));
    }
    Some(format!("{count} unassigned {noun} ({})", listed.join(", ")))
}

fn normalize_inline(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn source_placeholder(source: &Source, resolved_noun: &str) -> String {
    let kind = match source.resolution {
        Resolution::Resolved => resolved_noun,
        Resolution::Missing => "missing",
        Resolution::Ambiguous => "ambiguous",
        Resolution::CrossPage => "cross-page",
        Resolution::Unsupported => "unsupported",
    };
    match source.object_id {
        Some(id) => format!("[{kind} #{id}]"),
        None => format!("[{kind}]"),
    }
}

fn participant_label(participant: &Participant) -> String {
    let base = participant
        .smiles
        .as_deref()
        .map(normalize_inline)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            participant
                .text
                .as_deref()
                .map(normalize_inline)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| source_placeholder(&participant.source, "structure"));
    match participant.coefficient {
        Coefficient::Recorded(n) | Coefficient::Defaulted(n) if n != 1 => format!("{n} × {base}"),
        Coefficient::Recorded(_) | Coefficient::Defaulted(_) | Coefficient::Unknown => base,
    }
}

fn join_participants(participants: &[Participant]) -> String {
    if participants.is_empty() {
        return "—".into();
    }
    participants
        .iter()
        .map(participant_label)
        .collect::<Vec<_>>()
        .join(" + ")
}

fn equation_line(step: &Step) -> String {
    format!(
        "{} → {}",
        join_participants(&step.reactants),
        join_participants(&step.products)
    )
}

fn condition_item(condition: &Condition) -> String {
    let label = condition
        .text
        .as_deref()
        .map(normalize_inline)
        .filter(|s| !s.is_empty());
    let smiles = condition
        .smiles
        .as_deref()
        .map(normalize_inline)
        .filter(|s| !s.is_empty());
    match (label, smiles) {
        (Some(label), Some(smiles)) => format!("{label} ({smiles})"),
        (Some(label), None) => label,
        (None, Some(smiles)) => smiles,
        (None, None)
            if condition.text.is_some() && condition.source.resolution == Resolution::Resolved =>
        {
            "[blank]".into()
        }
        (None, None) => source_placeholder(&condition.source, "condition"),
    }
}

fn condition_lines(conditions: &[Condition]) -> Vec<String> {
    let mut lines = Vec::new();
    for (side, prefix) in [(Side::Above, "Above"), (Side::Below, "Below")] {
        let items: Vec<String> = conditions
            .iter()
            .filter(|condition| condition.side == side)
            .map(condition_item)
            .collect();
        if !items.is_empty() {
            lines.push(format!("{prefix}: {}", items.join(" · ")));
        }
    }
    lines
}

fn linked_steps(
    links: &[Link],
    step_id: u64,
    step_numbers: &HashMap<u64, usize>,
) -> (Vec<usize>, Vec<usize>) {
    let mut incoming = Vec::new();
    let mut outgoing = Vec::new();
    for link in links {
        if link.to_step == step_id
            && let Some(&number) = step_numbers.get(&link.from_step)
        {
            incoming.push(number);
        }
        if link.from_step == step_id
            && let Some(&number) = step_numbers.get(&link.to_step)
        {
            outgoing.push(number);
        }
    }
    incoming.sort_unstable();
    incoming.dedup();
    outgoing.sort_unstable();
    outgoing.dedup();
    (incoming, outgoing)
}

fn format_step_list(direction: &str, steps: &[usize]) -> Option<String> {
    if steps.is_empty() {
        return None;
    }
    let noun = if steps.len() == 1 { "Step" } else { "Steps" };
    let numbers = steps
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("{direction} {noun} {numbers}"))
}

fn atom_map_label(refs: usize) -> Option<String> {
    if refs == 0 {
        return None;
    }
    let pairs = refs / 2;
    let unpaired = refs % 2;
    Some(match (pairs, unpaired) {
        (0, _) => "1 atom-map ref".into(),
        (1, 0) => "1 atom-map pair".into(),
        (n, 0) => format!("{n} atom-map pairs"),
        (1, _) => "1 atom-map pair + 1 unpaired".into(),
        (n, _) => format!("{n} atom-map pairs + 1 unpaired"),
    })
}

fn has_drawing_ids(step: &Step) -> bool {
    step.arrows
        .iter()
        .chain(&step.plusses)
        .chain(&step.atom_map)
        .chain(
            step.reactants
                .iter()
                .chain(&step.products)
                .chain(&step.agents)
                .map(|participant| &participant.source),
        )
        .chain(step.conditions.iter().map(|condition| &condition.source))
        .any(|source| !source.drawing_ids.is_empty())
}

fn evidence_line(
    book: &Notebook,
    step: &Step,
    step_numbers: &HashMap<u64, usize>,
) -> Option<String> {
    let mut items = Vec::new();
    let (incoming, outgoing) = linked_steps(&book.links, step.id, step_numbers);
    if let Some(from) = format_step_list("From", &incoming) {
        items.push(from);
    }
    if let Some(to) = format_step_list("To", &outgoing) {
        items.push(to);
    }
    if let Some(maps) = atom_map_label(step.atom_map.len()) {
        items.push(maps);
    }
    if step.arrows.len() > 1 {
        items.push(format!("{} arrows", step.arrows.len()));
    }
    if !has_drawing_ids(step) {
        items.push("No canvas objects".into());
    }
    (!items.is_empty()).then(|| items.join(" · "))
}

fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    let field = diagnostic.field.trim();
    let message = diagnostic.message.trim();
    match (field.is_empty(), message.is_empty()) {
        (true, _) => message.to_owned(),
        (_, true) => field.to_owned(),
        (false, false) => format!("{field}: {message}"),
    }
}

fn accessible_name(
    index: usize,
    step: &Step,
    equation: &str,
    reagents: Option<&str>,
    conditions: &[String],
) -> String {
    let mut parts = vec![
        format!("Step {}", index + 1),
        status_label(step.status).to_owned(),
        equation.to_owned(),
    ];
    if let Some(reagents) = reagents {
        parts.push(reagents.to_owned());
    }
    parts.extend(conditions.iter().cloned());
    if let Some(first) = step.diagnostics.first() {
        let count = step.diagnostics.len();
        if count == 1 {
            parts.push(format!("1 issue: {}", diagnostic_line(first)));
        } else {
            parts.push(format!("{count} issues"));
        }
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::notebook::{Format, Summary};

    fn source(object_id: Option<u64>, drawing_ids: Vec<u64>, resolution: Resolution) -> Source {
        Source {
            page_id: None,
            object_id,
            drawing_ids,
            resolution,
        }
    }

    fn sample_notebook() -> Notebook {
        let ready = Step {
            id: 7,
            page_id: None,
            scheme_id: None,
            arrows: vec![source(Some(7), vec![7], Resolution::Resolved)],
            reactants: vec![
                Participant {
                    source: source(None, vec![1, 2, 3], Resolution::Resolved),
                    smiles: Some("C[C@H](NC(=O)OC(C)(C)C)C(=O)[O-].[Na+]".into()),
                    text: None,
                    coefficient: Coefficient::Recorded(1),
                },
                Participant {
                    source: source(None, vec![4, 5, 6], Resolution::Resolved),
                    smiles: Some("CCO".into()),
                    text: None,
                    coefficient: Coefficient::Recorded(2),
                },
            ],
            products: vec![Participant {
                source: source(None, vec![8, 9, 10], Resolution::Resolved),
                smiles: Some("CC(=O)OCC".into()),
                text: None,
                coefficient: Coefficient::Defaulted(1),
            }],
            agents: vec![Participant {
                source: source(None, vec![12], Resolution::Resolved),
                smiles: Some("O".into()),
                text: None,
                coefficient: Coefficient::Recorded(1),
            }],
            conditions: vec![
                Condition {
                    source: source(Some(18), vec![18], Resolution::Resolved),
                    member_id: None,
                    side: Side::Above,
                    text: Some("H₂SO₄, heat".into()),
                    smiles: None,
                },
                Condition {
                    source: source(Some(19), vec![19], Resolution::Resolved),
                    member_id: None,
                    side: Side::Below,
                    text: Some("  under N₂\n overnight  ".into()),
                    smiles: None,
                },
                Condition {
                    source: source(Some(20), vec![20], Resolution::Resolved),
                    member_id: None,
                    side: Side::Below,
                    text: None,
                    smiles: Some("[Pd]".into()),
                },
            ],
            plusses: vec![],
            atom_map: vec![
                source(Some(1), vec![1], Resolution::Resolved),
                source(Some(8), vec![8], Resolution::Resolved),
                source(Some(2), vec![2], Resolution::Resolved),
                source(Some(9), vec![9], Resolution::Resolved),
            ],
            status: Status::Ready,
            diagnostics: vec![],
        };
        let partial = Step {
            id: 11,
            page_id: None,
            scheme_id: None,
            arrows: vec![source(Some(11), vec![], Resolution::Missing)],
            reactants: vec![
                Participant {
                    source: source(None, vec![], Resolution::Resolved),
                    smiles: None,
                    text: None,
                    coefficient: Coefficient::Unknown,
                },
                Participant {
                    source: source(Some(21), vec![], Resolution::Resolved),
                    smiles: None,
                    text: Some("ArBr".into()),
                    coefficient: Coefficient::Unknown,
                },
            ],
            products: vec![],
            agents: vec![],
            conditions: vec![Condition {
                source: source(Some(22), vec![], Resolution::Missing),
                member_id: None,
                side: Side::Above,
                text: None,
                smiles: None,
            }],
            plusses: vec![],
            atom_map: vec![],
            status: Status::Partial,
            diagnostics: vec![
                Diagnostic {
                    field: "reactants[0].smiles".into(),
                    message:
                        "Reaction SMILES cannot preserve hydrogen, quadruple or partial bonds."
                            .into(),
                },
                Diagnostic {
                    field: "products".into(),
                    message: "No product was recorded.".into(),
                },
            ],
        };
        Notebook {
            version: 1,
            format: Format::Rsk,
            steps: vec![ready, partial],
            links: vec![Link {
                from_step: 7,
                product_index: 0,
                to_step: 11,
                reactant_index: 0,
            }],
            summary: Summary {
                ready: 1,
                partial: 1,
                unassigned_arrows: vec![source(Some(99), vec![99], Resolution::Resolved)],
                incomplete: true,
            },
        }
    }

    #[test]
    fn summary_and_unassigned_arrows_cover_empty_partial_and_overflow() {
        let empty = Notebook {
            version: 1,
            format: Format::Rsk,
            steps: vec![],
            links: vec![],
            summary: Summary {
                ready: 0,
                partial: 0,
                unassigned_arrows: vec![],
                incomplete: true,
            },
        };
        assert_eq!(summary_line(&empty), "0 steps · 0 ready · 0 partial");
        assert_eq!(unassigned_line(&empty.summary.unassigned_arrows), None);
        let empty_preview = Preview::from_notebook(&empty);
        let _ = iced::advanced::widget::Tree::new(rows(&empty_preview, 0).as_widget());

        let book = sample_notebook();
        assert_eq!(
            summary_line(&book),
            "2 steps · 1 ready · 1 partial · 1 link"
        );
        assert_eq!(
            unassigned_line(&book.summary.unassigned_arrows).as_deref(),
            Some("1 unassigned arrow (#99)")
        );

        let anonymous = vec![source(None, vec![], Resolution::Resolved)];
        assert_eq!(
            unassigned_line(&anonymous).as_deref(),
            Some("1 unassigned arrow")
        );

        let many: Vec<_> = (1..=6)
            .map(|id| source(Some(id), vec![id], Resolution::Resolved))
            .collect();
        assert_eq!(
            unassigned_line(&many).as_deref(),
            Some("6 unassigned arrows (#1, #2, #3, #4, +2 more)")
        );
    }

    #[test]
    fn step_formatting_preserves_evidence_conditions_links_and_diagnostics() {
        let book = sample_notebook();
        let numbers: HashMap<u64, usize> = [(7, 1), (11, 2)].into_iter().collect();

        let first = &book.steps[0];
        let eq0 = equation_line(first);
        assert_eq!(
            eq0,
            "C[C@H](NC(=O)OC(C)(C)C)C(=O)[O-].[Na+] + 2 × CCO → CC(=O)OCC"
        );
        let cond0 = condition_lines(&first.conditions);
        assert_eq!(
            cond0,
            vec![
                "Above: H₂SO₄, heat".to_owned(),
                "Below: under N₂ overnight · [Pd]".to_owned(),
            ]
        );
        assert_eq!(
            evidence_line(&book, first, &numbers).as_deref(),
            Some("To Step 2 · 2 atom-map pairs")
        );
        let name0 = accessible_name(0, first, &eq0, Some("Reagents: O"), &cond0);
        assert!(name0.starts_with("Step 1 · Ready · "));
        assert!(name0.contains("Reagents: O"));
        assert!(name0.contains("Above: H₂SO₄, heat"));

        let second = &book.steps[1];
        let eq1 = equation_line(second);
        assert_eq!(eq1, "[structure] + ArBr → —");
        assert_eq!(
            condition_lines(&second.conditions),
            vec!["Above: [missing #22]".to_owned()]
        );
        assert_eq!(
            evidence_line(&book, second, &numbers).as_deref(),
            Some("From Step 1 · No canvas objects")
        );
        assert_eq!(
            diagnostic_line(&second.diagnostics[1]),
            "products: No product was recorded."
        );
        assert_eq!(
            diagnostic_line(&Diagnostic {
                field: " ".into(),
                message: "Malformed step.".into(),
            }),
            "Malformed step."
        );
        let name1 = accessible_name(1, second, &eq1, None, &condition_lines(&second.conditions));
        assert!(name1.contains("Partial"));
        assert!(name1.contains("2 issues"));

        // Verify the full widget tree builds cleanly without a renderer and styles resolve on both themes.
        let preview = Preview::from_notebook(&book);
        let _ = iced::advanced::widget::Tree::new(rows(&preview, 0).as_widget());
        for dark in [false, true] {
            let theme = crate::appearance::theme(dark);
            assert!(status_style(Status::Ready)(&theme).color.is_some());
            assert!(status_style(Status::Partial)(&theme).color.is_some());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    #[ignore = "Opt-in headless renderer narrow-inspector and accessibility check"]
    async fn narrow_inspector_rows_activate_steps_without_clipping() -> Result<(), String> {
        use iced::advanced::{
            renderer::Headless,
            widget::{Id, Operation, operation},
        };
        use iced_runtime::{UserInterface, user_interface::Cache};

        #[derive(Default)]
        struct Texts(Vec<(iced::Rectangle, String)>);
        impl Operation for Texts {
            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
            fn text(&mut self, _: Option<&Id>, bounds: iced::Rectangle, value: &str) {
                self.0.push((bounds, value.into()));
            }
        }

        let mut renderer = <iced::Renderer as Headless>::new(
            iced::Font::with_name(reshiki::style::ui_font_family()),
            iced::Pixels(16.),
            None,
        )
        .await
        .ok_or("No renderer")?;
        let book = sample_notebook();
        let preview = Preview::from_notebook(&book);

        // Compact inspector (260 - 32 = 228) and default inspector (320 - 32 = 288).
        for width in [228., 288.] {
            let size = iced::Size::new(width, 2400.);
            let mut ui = UserInterface::build(rows(&preview, 0), size, Cache::new(), &mut renderer);

            let mut collect =
                reshiki::accessibility::Collect::new(iced::Rectangle::with_size(size));
            ui.operate(&renderer, &mut operation::black_box(&mut collect));
            let snapshot = collect.snapshot();
            assert!(
                snapshot.duplicate_ids.is_empty(),
                "{:?}",
                snapshot.duplicate_ids
            );

            for expected_index in 0..book.steps.len() {
                let id = format!("notebook.step.{expected_index}");
                let node = snapshot
                    .nodes
                    .iter()
                    .find(|node| node.id == id)
                    .ok_or_else(|| format!("Missing {id}"))?;
                assert!(node.enabled, "Disabled {id}");
                assert!(!node.name.is_empty(), "Unnamed {id}");
                let visible = node
                    .visible_bounds
                    .ok_or_else(|| format!("Invisible {id}"))?;
                assert!(
                    node.bounds.x >= 0.
                        && node.bounds.x + node.bounds.width <= width + 0.01
                        && visible.width + 0.01 >= node.bounds.width,
                    "Clipped {id} at {width}: {visible:?} of {:?}",
                    node.bounds
                );

                let mut activate = reshiki::accessibility::Activate::<Message>::new(id.clone());
                ui.operate(&renderer, &mut operation::black_box(&mut activate));
                assert!(
                    matches!(
                        activate.message(),
                        Some(Message::Reaction(
                            crate::app::reactions::Action::SelectStep(index)
                        )) if *index == expected_index
                    ),
                    "Unexpected activation for {id}: {:?}",
                    activate.message()
                );
            }

            let mut texts = Texts::default();
            ui.operate(&renderer, &mut operation::black_box(&mut texts));
            for (bounds, content) in &texts.0 {
                assert!(
                    bounds.x >= 0. && bounds.x + bounds.width <= width + 0.01,
                    "Clipped text at {width}: {content:?} ({bounds:?})"
                );
            }
            let joined = texts
                .0
                .iter()
                .map(|(_, content)| content.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            for expected in [
                "2 steps · 1 ready · 1 partial · 1 link",
                "1 unassigned arrow (#99)",
                "C[C@H](NC(=O)OC(C)(C)C)C(=O)[O-].[Na+] + 2 × CCO → CC(=O)OCC",
                "Reagents: O",
                "Above: H₂SO₄, heat",
                "Below: under N₂ overnight · [Pd]",
                "To Step 2 · 2 atom-map pairs",
                "From Step 1 · No canvas objects",
                "reactants[0].smiles: Reaction SMILES cannot preserve hydrogen, quadruple or partial bonds.",
                "products: No product was recorded.",
            ] {
                assert!(
                    joined.contains(expected),
                    "Missing {expected:?} in:\n{joined}"
                );
            }
            // The diagnostic also mentions partial bonds. Count the summary
            // and each status badge independently of diagnostic prose.
            for label in ["1 ready", "1 partial", "Ready", "Partial"] {
                assert_eq!(
                    joined.matches(label).count(),
                    1,
                    "Expected one {label}:\n{joined}"
                );
            }
            assert_eq!(
                joined.matches("unassigned arrow").count(),
                1,
                "Duplicate unassigned arrow:\n{joined}"
            );
        }
        Ok(())
    }
}
