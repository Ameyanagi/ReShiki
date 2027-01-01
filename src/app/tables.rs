//! Native table creation and explicit cell editing. Cell ownership changes
//! never infer identity from coordinates or move molecular geometry.
use super::{App, Message, document_tab::TabId};
use crate::canvas::Tool;
use iced::widget::{column, row, text};
use iced::{Element, Length};
use reshiki::{
    graphics::{
        GraphicKind,
        table::{self, Border, CellRef, Membership, Side},
    },
    palette::Color,
};

#[derive(Debug, Clone)]
pub enum Action {
    Rows(String),
    Columns(String),
    ApplyGrid,
    Edit(Target, CellAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    epoch: u64,
    revision: u64,
    context: u64,
    cell: CellRef,
}
impl Target {
    pub(super) fn accessibility_identity(self) -> (CellRef, u64) {
        (self.cell, self.context)
    }
}

#[derive(Debug, Clone)]
pub enum CellAction {
    Cell(u32),
    SelectTable,
    SelectContents,
    Done,
    Text(String),
    AddText,
    Width(String),
    ApplyWidth,
    AssignSelection,
    ReleaseSelection,
}

#[derive(Debug, Clone)]
pub(super) struct Inputs {
    pub grid: [usize; 2],
    rows: String,
    columns: String,
    active: Option<CellRef>,
    text: String,
    width: String,
    width_source: Option<(CellRef, f32)>,
    selection: Vec<u64>,
    context: u64,
}
impl Default for Inputs {
    fn default() -> Self {
        Self {
            grid: table::editor::DEFAULT_GRID,
            rows: "2".into(),
            columns: "3".into(),
            active: None,
            text: String::new(),
            width: "0.6".into(),
            width_source: None,
            selection: Vec::new(),
            context: 0,
        }
    }
}

impl App {
    pub(super) fn table_target(&self) -> Option<Target> {
        Some(Target {
            tab: self.tab.id,
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            context: self.tab.table_inputs.context,
            cell: self.active_table_cell()?,
        })
    }
    pub(super) fn active_table_cell(&self) -> Option<CellRef> {
        let target = self.tab.table_inputs.active?;
        (self.tool != Tool::Graphic(GraphicKind::Table)).then_some(target)
    }

    /// Validate the captured control before committing its inline caption.
    /// Only this synchronous finish may advance the action to a new revision;
    /// queued actions from another cell, selection or document stay stale.
    pub(super) fn finish_table_inline(&mut self, key: Target) -> Option<Target> {
        self.sync_tables();
        if self.table_target() != Some(key) {
            return None;
        }
        let had_inline = self.tab.inline_text.is_some();
        if !self.finish_inline(true) {
            return None;
        }
        self.sync_tables();
        let current = self.table_target()?;
        (current.tab == key.tab
            && current.epoch == key.epoch
            && current.cell == key.cell
            && (current.revision == key.revision
                || had_inline && current.revision == key.revision.wrapping_add(1)))
        .then_some(current)
    }

    pub(super) fn sync_tables(&mut self) {
        if !self.tab.doc.graphics.iter().any(|g| g.table.is_some()) {
            if self.tab.table_inputs.active.is_some() {
                self.tab.table_inputs.context = self.tab.table_inputs.context.wrapping_add(1);
            }
            self.tab.table_inputs.active = None;
            self.tab.table_inputs.width_source = None;
            return;
        }
        let selected = &self.tab.selected;
        let selection_changed = *selected != self.tab.table_inputs.selection;
        if selection_changed {
            self.tab.table_inputs.context = self.tab.table_inputs.context.wrapping_add(1);
        }
        self.tab.table_inputs.selection = selected.clone();
        let direct = self
            .tab
            .doc
            .graphics
            .iter()
            .find(|g| g.table.is_some() && selected.contains(&g.id));
        let owner = Membership::new(&self.tab.doc).ok().and_then(|m| {
            let mut owners = selected.iter().filter_map(|id| m.cell_of(*id));
            let first = owners.next()?;
            owners.all(|owner| owner == first).then_some(first)
        });
        let from_selection = direct
            .and_then(|g| {
                let cells = &g.table.as_ref()?.cells;
                self.tab
                    .table_inputs
                    .active
                    .filter(|a| a.table == g.id && cells.iter().any(|c| c.id == a.cell))
                    .or_else(|| {
                        cells.first().map(|c| CellRef {
                            table: g.id,
                            cell: c.id,
                        })
                    })
            })
            .or(owner);
        // Selecting a complete figure is a move/resize operation. A table
        // inside it should not put the first cell into edit mode.
        let grouped = direct.is_some_and(|table| {
            self.tab.doc.groups.iter().any(|group| {
                group.members.contains(&table.id)
                    && group.members.iter().all(|id| selected.contains(id))
            })
        });
        let target = if grouped {
            None
        } else if selection_changed {
            from_selection.or(self.tab.table_inputs.active)
        } else {
            self.tab.table_inputs.active.or(from_selection)
        };
        let target = target.filter(|target| {
            self.tab.doc.graphics.iter().any(|g| {
                g.id == target.table
                    && g.table
                        .as_ref()
                        .is_some_and(|t| t.cell(target.cell).is_some())
            })
        });
        if target != self.tab.table_inputs.active {
            self.tab.table_inputs.active = target;
            self.tab.table_inputs.context = self.tab.table_inputs.context.wrapping_add(1);
        }
        self.sync_table_width();
    }

    fn sync_table_width(&mut self) {
        if let Some(target) = self.tab.table_inputs.active
            && let Some(border) = self
                .tab
                .doc
                .graphics
                .iter()
                .find(|g| g.id == target.table)
                .and_then(|g| g.table.as_ref())
                .and_then(|t| t.cell(target.cell))
                .and_then(|cell| cell.borders.first())
        {
            let source = Some((target, border.width_pt));
            if source != self.tab.table_inputs.width_source {
                self.tab.table_inputs.width = border.width_pt.to_string();
                self.tab.table_inputs.width_source = source;
            }
        }
    }

    pub(super) fn table_action(&mut self, action: Action) {
        match action {
            Action::Rows(value) => self.tab.table_inputs.rows = value,
            Action::Columns(value) => self.tab.table_inputs.columns = value,
            Action::ApplyGrid => {
                let counts = self
                    .tab
                    .table_inputs
                    .rows
                    .parse::<usize>()
                    .ok()
                    .zip(self.tab.table_inputs.columns.parse::<usize>().ok())
                    .map(|(r, c)| [r, c])
                    .filter(|grid| table::editor::valid_grid(*grid));
                if let Some(grid) = counts {
                    self.tab.table_inputs.grid = grid;
                    self.status = format!("New tables: {} rows × {} columns", grid[0], grid[1]);
                    self.error = false;
                } else {
                    self.status =
                        "Use positive row and column counts with at most 4096 cells.".into();
                    self.error = true;
                }
            }
            Action::Edit(target, action) => self.edit_table_action(target, action),
        }
    }

    fn edit_table_action(&mut self, key: Target, action: CellAction) {
        self.sync_tables();
        if self.table_target() != Some(key) {
            return;
        }
        let mut target = key.cell;
        match action {
            CellAction::Text(value) => {
                self.tab.table_inputs.text = value;
                return;
            }
            CellAction::Width(value) => {
                self.tab.table_inputs.width = value;
                return;
            }
            CellAction::Done => {
                self.tab.table_inputs.active = None;
                self.tab.table_inputs.context = self.tab.table_inputs.context.wrapping_add(1);
                self.set_selection(vec![]);
                return;
            }
            _ => {}
        }
        if let CellAction::Cell(cell) = action {
            target.cell = cell;
            if self
                .tab
                .doc
                .graphics
                .iter()
                .find(|g| g.id == target.table)
                .and_then(|g| g.table.as_ref())
                .and_then(|t| t.cell(cell))
                .is_some()
            {
                if self.tab.table_inputs.active != Some(target) {
                    self.tab.table_inputs.active = Some(target);
                    self.tab.table_inputs.context = self.tab.table_inputs.context.wrapping_add(1);
                }
                self.sync_table_width();
            }
            return;
        }
        if matches!(action, CellAction::SelectTable) {
            self.set_selection(vec![target.table]);
            return;
        }
        if matches!(action, CellAction::SelectContents) {
            let ids = self
                .tab
                .doc
                .graphics
                .iter()
                .find(|g| g.id == target.table)
                .and_then(|g| g.table.as_ref())
                .and_then(|t| t.cell(target.cell))
                .map(|c| c.members.clone())
                .unwrap_or_default();
            self.set_selection(ids);
            return;
        }
        let before = self.tab.doc.clone();
        let result: Result<Option<u64>, String> = (|| {
            match action {
                CellAction::AssignSelection | CellAction::ReleaseSelection => {
                    let ids: Vec<_> = self
                        .tab
                        .selected
                        .iter()
                        .copied()
                        .filter(|id| *id != target.table)
                        .collect();
                    if ids.is_empty() {
                        return Err("Select the content to assign or release.".into());
                    }
                    table::relink(
                        &mut self.tab.doc,
                        matches!(action, CellAction::AssignSelection).then_some(target),
                        &ids,
                    )?;
                }
                CellAction::AddText => {
                    let value = self.tab.table_inputs.text.clone();
                    if value.trim().is_empty() {
                        return Err("Enter text for this cell.".into());
                    }
                    let graphic = self
                        .tab
                        .doc
                        .graphics
                        .iter()
                        .find(|g| g.id == target.table)
                        .ok_or("Table was removed")?;
                    let cell = graphic
                        .table
                        .as_ref()
                        .and_then(|t| t.cell(target.cell))
                        .ok_or("Cell was removed")?;
                    let frame = cell.frame(graphic).ok_or("Invalid cell frame")?;
                    let id = self.tab.doc.next_id();
                    let format = reshiki::typography::TextFormat {
                        style: self.tab.doc.drawing_style.text_style(),
                        ..Default::default()
                    };
                    let annotation = table::editor::new_text(id, frame, value, format)?;
                    self.tab.doc.annotations.push(annotation);
                    table::relink(&mut self.tab.doc, Some(target), &[id])?;
                    return Ok(Some(id));
                }
                CellAction::ApplyWidth => {
                    let width = self
                        .tab
                        .table_inputs
                        .width
                        .parse::<f32>()
                        .ok()
                        .filter(|v| v.is_finite() && (0.0..=12.0).contains(v))
                        .ok_or("Use a border width from 0 to 12 pt.")?;
                    let cell = self
                        .tab
                        .doc
                        .graphics
                        .iter_mut()
                        .find(|g| g.id == target.table)
                        .and_then(|g| g.table.as_mut())
                        .and_then(|t| t.cell_mut(target.cell))
                        .ok_or("Cell was removed")?;
                    for side in [Side::Left, Side::Top, Side::Bottom, Side::Right] {
                        if let Some(border) = cell.borders.iter_mut().find(|b| b.side == side) {
                            border.width_pt = width;
                        } else {
                            cell.borders.push(Border {
                                side,
                                width_pt: width,
                                color: Color::Ink,
                                pattern: Default::default(),
                            });
                        }
                    }
                }
                _ => return Ok(None),
            }
            Ok(None)
        })();
        match result {
            Ok(selected) => {
                self.error = false;
                self.changed(before);
                if self.error {
                    self.sync_tables();
                    return;
                }
                if let Some(id) = selected {
                    self.set_selection(vec![id]);
                    self.tab.table_inputs.text.clear();
                }
                self.sync_tables();
            }
            Err(error) => {
                self.tab.doc = before;
                self.error = true;
                self.status = error;
            }
        }
    }

    pub(super) fn table_card(&self) -> Option<Element<'_, Message>> {
        use super::workspace::{accessible_command, muted_text, section};
        let send = Message::Table;
        let input = |id, label, value: &str| {
            reshiki::accessibility::text_input(id, label, "", value)
                .style(crate::appearance::input_style)
                .size(12)
                .padding(5)
        };
        if self.tool == Tool::Graphic(GraphicKind::Table) {
            let inputs = &self.tab.table_inputs;
            return Some(
                column![
                    section("Table"),
                    text("Drag on the canvas to draw the grid.")
                        .size(12)
                        .style(muted_text),
                    row![
                        text("Rows").size(12),
                        input("table-rows", "New table rows", &inputs.rows)
                            .on_input(move |v| send(Action::Rows(v)))
                            .on_submit(send(Action::ApplyGrid))
                            .width(60),
                        text("Columns").size(12),
                        input("table-columns", "New table columns", &inputs.columns)
                            .on_input(move |v| send(Action::Columns(v)))
                            .on_submit(send(Action::ApplyGrid))
                            .width(60)
                    ]
                    .spacing(6),
                    accessible_command(
                        "table-grid-apply",
                        "Use these dimensions for new tables",
                        "Apply grid"
                    )
                    .on_press(send(Action::ApplyGrid)),
                ]
                .spacing(8)
                .into(),
            );
        }
        let key = self.table_target()?;
        let target = key.cell;
        let send = move |action| Message::Table(Action::Edit(key, action));
        let graphic = self
            .tab
            .doc
            .graphics
            .iter()
            .find(|g| g.id == target.table)?;
        let table = graphic.table.as_ref()?;
        let cell = table.cell(target.cell)?;
        let inputs = &self.tab.table_inputs;
        let choices = table.cells.iter().map(|c| c.id).collect::<Vec<_>>();
        let chooser = reshiki::accessibility::select(
            "table-active-cell",
            "Active table cell",
            choices.clone(),
            cell.id.to_string(),
            move |id| send(CellAction::Cell(id)),
            iced::widget::pick_list(choices, Some(cell.id), move |id| send(CellAction::Cell(id)))
                .text_size(12),
        );
        Some(
            column![
                section("Table cell"),
                row![
                    text("Cell").size(12),
                    chooser,
                    text(format!("{} objects", cell.members.len())).size(12)
                ]
                .spacing(6),
                row![
                    accessible_command("table-select", "Select the table", "Select table")
                        .on_press(send(CellAction::SelectTable)),
                    accessible_command(
                        "table-cell-select",
                        "Select this cell's contents",
                        "Select contents"
                    )
                    .on_press(send(CellAction::SelectContents))
                ]
                .spacing(6),
                input("table-cell-text", "New cell text", &inputs.text)
                    .on_input(move |v| send(CellAction::Text(v)))
                    .on_submit(send(CellAction::AddText))
                    .width(Length::Fill),
                accessible_command(
                    "table-cell-add-text",
                    "Add editable text to this cell",
                    "Add text"
                )
                .on_press(send(CellAction::AddText)),
                row![
                    text("Border (pt)").size(12),
                    input(
                        "table-cell-width",
                        "Cell border width in points",
                        &inputs.width
                    )
                    .on_input(move |v| send(CellAction::Width(v)))
                    .on_submit(send(CellAction::ApplyWidth))
                    .width(65),
                    accessible_command(
                        "table-cell-width-apply",
                        "Set all four cell border widths",
                        "Apply"
                    )
                    .on_press(send(CellAction::ApplyWidth))
                ]
                .spacing(6),
                text("Assigning content keeps its position and clips it to this cell.")
                    .size(12)
                    .style(muted_text),
                row![
                    accessible_command(
                        "table-cell-assign",
                        "Assign selected content to this cell",
                        "Assign selection"
                    )
                    .on_press(send(CellAction::AssignSelection)),
                    accessible_command(
                        "table-cell-release",
                        "Release selected content from its cell",
                        "Release selection"
                    )
                    .on_press(send(CellAction::ReleaseSelection))
                ]
                .spacing(6),
                accessible_command("table-cell-done", "Finish editing this table cell", "Done")
                    .on_press(send(CellAction::Done)),
            ]
            .spacing(8)
            .into(),
        )
    }
}

#[cfg(test)]
mod tests;
