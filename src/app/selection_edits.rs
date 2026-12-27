//! Selection, grouping, framing and arrangement commands.
use super::{App, Message};
use crate::canvas::Tool;
use reshiki::{
    document::{Document, Point},
    editing,
    graphics::{BracketSides, Graphic, GraphicStyle},
    scene,
};

/// Center a figure below its source and skip any drawings or captions in the way.
pub(super) fn figure_below(doc: &Document, ids: &[u64], size: Point) -> Option<Point> {
    let scheme = reshiki::molecule_names::include_annotations(doc, ids);
    let other: Vec<_> = doc.object_ids().filter(|id| !scheme.contains(id)).collect();
    let gap = doc.drawing_style.bond_length_world;
    let mut selections = vec![scheme];
    selections.extend(reshiki::editing::groups(doc, &other));
    let bounds = scene::selections_bounds(doc, &selections);
    let [Some((lo, hi)), rest @ ..] = bounds.as_slice() else {
        return None;
    };
    let x = lo.x + (hi.x - lo.x - size.x) * 0.5;
    let mut obstacles: Vec<_> = rest
        .iter()
        .flatten()
        .copied()
        .chain(reshiki::models3d::zero_order_obstacles(doc))
        .filter(|(lo, hi)| lo.x < x + size.x + gap && hi.x > x - gap)
        .collect();
    obstacles.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let mut y = hi.y + gap;
    for (lo, hi) in obstacles {
        if lo.y < y + size.y + gap && hi.y + gap > y {
            y = hi.y + gap;
        }
    }
    Some(Point::new(x, y))
}

impl App {
    /// Replaces the selection and refreshes its cached inspector controls.
    pub(super) fn set_selection(&mut self, ids: Vec<u64>) {
        self.tab.connect = None;
        self.tab.selected_bond = None;
        self.tab.selected_model_view = None;
        if self.inspector_tab == super::InspectorTab::IsotopeEnvelope
            && self.tab.selected != ids
            && ids.iter().any(|&id| self.tab.doc.atom(id).is_some())
        {
            self.inspect_intact_molecule();
        }
        self.tab.selected = ids;
        // A key object that left the selection is cleared silently.
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        self.sync_requested_molecular_properties();
        self.sync_typography();
        self.sync_graphics();
        self.sync_arrows();
        self.sync_bonds();
    }

    /// Reveal a newly placed figure in the paper left by the inspector; a
    /// figure placed from the inspector's results can lead back to them.
    pub(super) fn select_placed_figure(&mut self, ids: Vec<u64>) {
        let width = self.inspector_docked_width();
        let viewport = self.viewport;
        let from = self.xtb_placing_from();
        self.set_selection(ids);
        self.xtb_placed_from(from);
        self.preserve_inspector_page_position(width, viewport);
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &self.tab.selected)
        {
            self.reveal_placed_figure(lo, hi);
        }
    }

    pub(super) fn add_frame(&mut self, kind: reshiki::graphics::GraphicKind) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let ids = self.tab.doc.complete_selection(&self.tab.selected);
        self.frame(kind, ids, None);
    }

    pub(super) fn bracket_ion(&mut self) {
        if self.refuse_model_view_geometry() {
            return;
        }
        match reshiki::ionic::bracket_charge(&self.tab.doc, &self.tab.selected) {
            Ok((atoms, charge)) => self.frame(
                reshiki::graphics::GraphicKind::Brackets,
                atoms,
                Some(charge),
            ),
            Err(reason) => {
                self.status = reason;
                self.error = true;
            }
        }
    }

    /// Frames `fit` and groups the frame with its complete selection. An ion
    /// charge hides the local charge labels of the fitted atoms.
    fn frame(
        &mut self,
        kind: reshiki::graphics::GraphicKind,
        fit: Vec<u64>,
        charge: Option<String>,
    ) {
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &fit) {
            let before = self.tab.doc.clone();
            let id = self.tab.doc.next_id();
            let padding = reshiki::style::DEFAULT.world(6.0);
            let mut frame = Graphic::dragged(
                id,
                kind,
                lo.offset(-padding, -padding),
                hi.offset(padding, padding),
                GraphicStyle {
                    width_pt: self.tab.doc.drawing_style.line_width_pt,
                    ..Default::default()
                },
                BracketSides::Both,
                false,
            );
            let ion = charge.is_some();
            if ion {
                for atom in &mut self.tab.doc.atoms {
                    if fit.contains(&atom.id) {
                        atom.display.hide_charge = true;
                    }
                }
            }
            frame.superscript = charge;
            self.tab.doc.graphics.push(frame);
            let mut ids = self.tab.doc.complete_selection(&fit);
            ids.push(id);
            if let Ok(ids) = self.tab.doc.group_selection(&ids) {
                self.set_selection(ids);
            }
            self.changed(before);
            self.tool = Tool::Select;
            self.status = if ion {
                "Ion bracket added and grouped with the component"
            } else {
                "Frame added and grouped with the selection"
            }
            .into();
        }
    }

    pub(super) fn normalize_depiction(&mut self) {
        let ids = if self.tab.selected.is_empty() {
            self.tab.doc.atoms.iter().map(|atom| atom.id).collect()
        } else {
            self.tab
                .doc
                .expand_abbreviation_selection(&self.tab.selected)
        };
        self.draw_charge_separated(&ids);
    }

    pub(super) fn draw_charge_separated(&mut self, ids: &[u64]) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        match reshiki::depiction::draw_as_charge_separated(&mut self.tab.doc, ids) {
            Ok(count) if count > 0 => {
                self.changed(before);
                self.status = format!(
                    "Drew {count} nitrogen center{} as charge-separated",
                    if count == 1 { "" } else { "s" }
                );
            }
            Ok(_) => {
                self.status = "No qualifying nitrogen centers to draw as charge-separated".into();
            }
            Err(reason) => {
                self.status = reason;
                self.error = true;
            }
        }
    }
    pub(super) fn group_selected(&mut self) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        match self.tab.doc.group_selection(&self.tab.selected) {
            Ok(ids) => {
                self.tab.selected = ids;
                self.changed(before);
                self.tool = Tool::Select;
                self.status = format!(
                    "Grouped · {}-click selects a member · {} ungroups",
                    super::shortcuts::keys(iced::keyboard::Modifiers::ALT, ""),
                    super::shortcuts::label(&Message::Ungroup).unwrap_or_default()
                );
            }
            Err(e) => {
                self.status = e;
                self.error = true;
            }
        }
    }
    pub(super) fn ungroup_selected(&mut self) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        if self.tab.doc.ungroup_selection(&self.tab.selected) {
            self.changed(before);
            self.status = "Ungrouped one level".into();
        }
    }
    pub(super) fn set_integral_groups(&mut self, integral: bool) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        let ids = self.tab.doc.outer_selected_groups(&self.tab.selected);
        for g in &mut self.tab.doc.groups {
            if ids.contains(&g.id) {
                g.integral = integral;
            }
        }
        self.changed(before);
    }
    pub(super) fn invert_selection(&mut self) {
        let selected = self.tab.doc.expand_groups(&self.tab.selected);
        let ids = self
            .tab
            .doc
            .all_ids()
            .into_iter()
            .filter(|id| !selected.contains(id))
            .collect();
        self.tool = Tool::Select;
        self.set_selection(ids);
    }
    pub(super) fn duplicate_selection(&mut self) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        let ids = self.tab.selected.clone();
        self.tab.selected = editing::duplicate(&mut self.tab.doc, &ids, Point::new(28.0, 28.0));
        // Duplicate replaces the selection with copies; a key left behind is
        // cleared here so Select All cannot bring it back.
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        self.changed(before);
        self.tool = Tool::Select;
    }
    pub(super) fn transform_selection(&mut self, transform: reshiki::editing::Transform) {
        if self.transform_model_view(transform) {
            return;
        }
        // A molecule shown only in 3D keeps its hidden drawing: Rotate rolls
        // its model and tilt turns it, while a flip has no 3D equivalent (a
        // mirrored model would be the other enantiomer), so it skips them.
        let selected = &self.tab.selected;
        let tilt_line = matches!(
            transform,
            editing::Transform::TiltX(_) | editing::Transform::TiltY(_)
        )
        .then(|| reshiki::scene::ring_line_atoms(&self.tab.doc, selected))
        .flatten();
        let ids = match transform {
            editing::Transform::TiltX(_) | editing::Transform::TiltY(_) => {
                tilt_line.clone().unwrap_or_else(|| selected.clone())
            }
            editing::Transform::Rotate(_) => {
                reshiki::models3d::without_hidden(&self.tab.doc, selected)
            }
            editing::Transform::FlipHorizontal | editing::Transform::FlipVertical => {
                if let Some(reason) = reshiki::models3d::refusal(&self.tab.doc, selected, "flip") {
                    self.status = reason;
                    self.error = true;
                    return;
                }
                reshiki::models3d::without_hidden(&self.tab.doc, selected)
            }
        };
        let before = self.tab.doc.clone();
        if let editing::Transform::Rotate(degrees) = transform {
            reshiki::models3d::roll(&mut self.tab.doc, &self.tab.selected, degrees);
        }
        editing::transform(&mut self.tab.doc, &ids, transform);
        let revision = self.tab.revision;
        self.changed(before);
        if self.tab.revision != revision
            && let Some(ids) = tilt_line
            && reshiki::scene::ring_line_atoms(&self.tab.doc, &self.tab.selected).is_none()
        {
            self.set_selection(ids);
        }
        if self.tab.revision != revision
            && let editing::Transform::Rotate(degrees) = transform
        {
            self.status = format!(
                "Rotated {}° {}",
                degrees.abs(),
                if degrees > 0. {
                    "clockwise"
                } else {
                    "counterclockwise"
                }
            );
        }
    }
    pub(super) fn arrange_selection(&mut self, arrange: reshiki::editing::Arrange) {
        if self.refuse_model_view_geometry() {
            return;
        }
        let before = self.tab.doc.clone();
        match self
            .tab
            .key_object
            .active(&self.tab.doc, &self.tab.selected)
        {
            Some(key) => {
                editing::arrange_to_key(&mut self.tab.doc, &self.tab.selected, arrange, key)
            }
            None => editing::arrange(&mut self.tab.doc, &self.tab.selected, arrange),
        }
        self.changed(before);
    }
    pub(super) fn delete_selection(&mut self) {
        if self.delete_selected_model_view() {
            return;
        }
        if let Some((a, b)) = self.selected_bond() {
            self.delete_bond(a, b);
            return;
        }
        let before = self.tab.doc.clone();
        let ids = reshiki::shape_text::with_texts(
            &self.tab.doc,
            &reshiki::arrow_labels::with_labels(&self.tab.doc, &self.tab.selected),
        );
        self.tab.doc.delete(&ids);
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        self.changed(before);
    }
    /// Pointer-picked bonds still use endpoints for movement and styling.
    pub(super) fn selected_bond(&self) -> Option<(u64, u64)> {
        self.tab.picked_bond()
    }
    pub(super) fn delete_bond(&mut self, a: u64, b: u64) {
        let before = self.tab.doc.clone();
        // A Cp ring's line takes its five contacts with it.
        let removed: Vec<_> = reshiki::scene::ring_contacts(&before, a, b)
            .into_iter()
            .flatten()
            .filter_map(|index| before.bonds.get(index))
            .map(|bond| (bond.a, bond.b))
            .chain([(a, b)])
            .collect();
        self.tab.doc.delete_bonds(&removed);
        self.tab.selected.clear();
        self.tab.selected_bond = None;
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        self.changed(before);
    }
    pub(super) fn select_all_objects(&mut self) {
        let closed_inspector = (!self.inspector_open).then_some(self.inspector_tab);
        self.tool = Tool::Select;
        self.set_selection(self.tab.doc.all_ids());
        if let Some(tab) = closed_inspector {
            self.inspector_open = false;
            self.inspector_tab = tab;
        }
    }
}

#[cfg(test)]
mod tests;
