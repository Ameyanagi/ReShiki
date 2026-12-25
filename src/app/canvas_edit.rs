//! Canvas edits: gesture dispatch, direct manipulation, placement and clicks.
use crate::app::{App, context_menu};
use crate::canvas::{Edit, Tool};
use reshiki::document::{Arrow, Point};
use reshiki::{editing, graphics::GraphicKind};
pub(super) mod click;
#[cfg(test)]
mod cycle_drop_preview_tests;
mod placement;

const BOND_TEXT_HINT: &str = "Drag to bond; this text becomes an atom label";

impl App {
    /// Move the view for legacy camera edits or batched wheel packets.
    fn move_camera(&mut self, edit: &Edit) -> bool {
        let pointer = match *edit {
            Edit::Pan(dx, dy) => {
                self.tab.fit_to_view = false;
                self.tab.camera.center = self.tab.camera.center.offset(-dx, -dy);
                None
            }
            Edit::Zoom(f, at) => {
                self.tab.fit_to_view = false;
                let old = self.tab.camera.zoom;
                self.tab.camera.zoom = (old * f).clamp(0.005, 5.0);
                let ratio = old / self.tab.camera.zoom;
                self.tab.camera.center = Point::new(
                    at.x + (self.tab.camera.center.x - at.x) * ratio,
                    at.y + (self.tab.camera.center.y - at.y) * ratio,
                );
                None
            }
            Edit::Navigate(navigation, offset) => {
                self.tab.fit_to_view = false;
                Some(self.tab.camera.navigate(navigation, offset, 0.005))
            }
            _ => return false,
        };
        self.keyboard_pointer_camera(pointer);
        true
    }

    pub(super) fn edit(&mut self, edit: Edit) {
        if let Edit::PathAnimation(path) = edit {
            self.path_animation_canvas(path);
            return;
        }
        let edit = match edit {
            Edit::PauseProfileAnimation => {
                self.pause_profile_animation();
                Edit::Hover(None)
            }
            Edit::PointerHover(offset) => Edit::Hover(offset.map(|p| self.tab.camera.pointer(p))),
            edit => edit,
        };
        if !matches!(
            edit,
            Edit::PathNodeClick(..) | Edit::ArrowNodeClick(..) | Edit::Hover(_)
        ) {
            self.path_click = None;
        }
        match edit {
            Edit::MsFragments(pieces) => return self.record_ms_fragments(pieces),
            // The armed eyedropper owns these edits: sample or cancel, then
            // nothing else about the click reaches the tools.
            Edit::SampleColor(at, radius) => return self.sample_color_pick(at, radius),
            Edit::StopColorPick => return self.cancel_color_pick(),
            Edit::SelectModelView(atom) => {
                self.select_model_view(atom);
                return;
            }
            Edit::TubeBendDrag { token, at } => {
                let _ = self.tube_bend_action(super::equipment::bend::Action::Drag(token, at));
                return;
            }
            Edit::TubeBendFinish { token, at } => {
                let _ = self.tube_bend_action(super::equipment::bend::Action::Finish(token, at));
                return;
            }
            Edit::TubeBendAbort { token } => {
                let _ = self.tube_bend_action(super::equipment::bend::Action::Abort(token));
                return;
            }
            Edit::EquipmentAuthoringPoint(point) => {
                let _ = self
                    .equipment_authoring_action(super::equipment_authoring::Action::Point(point));
                return;
            }
            Edit::EquipmentAuthoringShape { at, reach } => {
                let _ =
                    self.equipment_authoring_action(super::equipment_authoring::Action::ShapeAt {
                        at,
                        reach,
                    });
                return;
            }
            Edit::EquipmentAuthoringTestStart(epoch) => {
                let _ = self.equipment_authoring_action(
                    super::equipment_authoring::Action::TestStart(epoch),
                );
                return;
            }
            Edit::EquipmentAuthoringTestCancel(epoch) => {
                let _ = self.equipment_authoring_action(
                    super::equipment_authoring::Action::TestCancel(epoch),
                );
                return;
            }
            Edit::EquipmentAuthoringTest {
                at,
                epoch,
                reach,
                finish,
            } => {
                let _ =
                    self.equipment_authoring_action(super::equipment_authoring::Action::TestAt {
                        at,
                        epoch,
                        reach,
                        finish,
                    });
                return;
            }
            Edit::ArrowTarget(p, bypass) => {
                self.arrow_target_click(p, bypass);
                return;
            }
            Edit::CancelArrowSource => {
                self.error = false;
                self.tab.arrows.cancel_source();
                self.status = "Arrow source canceled".into();
                return;
            }
            Edit::MoLevelClick(id, column, index) => {
                self.xtb_mo_level_click(id, column, index);
                return;
            }
            Edit::MoDiagramView(id, rotation) => {
                self.xtb_mo_edit(
                    id,
                    match rotation {
                        Some(q) => crate::app::xtb::orbitals::DiagramEdit::View(q),
                        None => crate::app::xtb::orbitals::DiagramEdit::ResetView,
                    },
                );
                return;
            }
            Edit::ContextMenu {
                position,
                at,
                selected,
                hit,
            } => {
                self.tab.arrows.cancel_source();
                let kept_selection = selected == self.tab.selected;
                let closed_inspector = (!self.inspector_open).then_some(self.inspector_tab);
                self.tool = Tool::Select;
                let model_hit =
                    crate::canvas::selected_model_at(&self.tab.doc, at, 10. / self.tab.camera.zoom)
                        .or_else(|| {
                            (hit.is_empty() && kept_selection)
                                .then(|| self.selected_model_view())
                                .flatten()
                        });
                let model_view = model_hit
                    .and_then(|atom| self.model_view_atoms(atom).map(|atoms| (atom, atoms)));
                let bond = match selected.as_slice() {
                    [a, b] => crate::canvas::selected_bond_at(
                        &self.tab.doc,
                        at,
                        10. / self.tab.camera.zoom,
                    )
                    .filter(|(x, y)| (*x == *a && *y == *b) || (*x == *b && *y == *a))
                    .or_else(|| {
                        (hit.is_empty() && kept_selection)
                            .then(|| self.selected_bond())
                            .flatten()
                    }),
                    _ => None,
                };
                // Every Properties field follows the new selection, so Enter
                // never applies a value typed for the previous one.
                if let Some((atom, atoms)) = model_view {
                    self.set_selection(atoms);
                    self.tab.selected_model_view = Some((atom, self.tab.file_epoch));
                    self.sync_color_input();
                    self.tab.keyboard_drawing.suspend();
                    self.tab.hover = None;
                } else {
                    self.set_selection(selected);
                    self.tab.selected_bond = bond.map(|bond| (bond, self.tab.file_epoch));
                }
                // A cycle's step commands act on the step right-clicked.
                self.choose_step_at(at, &hit);
                if let Some(tab) = closed_inspector {
                    self.inspector_open = false;
                    self.inspector_tab = tab;
                }
                let mut menu = context_menu::State::new(position, Default::default());
                menu.picked_fragment = !kept_selection
                    && self.tab.selected_model_view.is_none()
                    && self.tab.doc.bonds.iter().any(|bond| {
                        self.tab.selected.contains(&bond.a) != self.tab.selected.contains(&bond.b)
                    });
                menu.model_hit = model_hit;
                menu.hit = Some(hit);
                menu.at = Some(at);
                // A phone acts on the selection from its options row instead.
                self.context_menu = (!self.phone_layout()).then_some(menu);
                return;
            }
            _ => {}
        }
        match edit {
            Edit::EraseStart(p) => {
                self.tab.erase_stroke = self.tool == Tool::Erase;
                self.tab.erase_committed = false;
                if self.tab.erase_stroke {
                    self.erase_segment(p, p);
                }
                return;
            }
            Edit::EraseTo(from, to) => {
                if self.tab.erase_stroke && self.tool == Tool::Erase {
                    self.erase_segment(from, to);
                }
                return;
            }
            Edit::EraseEnd => {
                self.tab.erase_stroke = false;
                self.tab.hover = None;
                return;
            }
            Edit::Hover(_) | Edit::ContextMenu { .. } => {}
            _ => self.tab.erase_stroke = false,
        }
        if edit.is_camera() {
            self.tab.pages.fit = None;
        }
        if let Edit::Hover(point) = edit {
            self.tab.hover = point.map(|p| (p, self.tab.file_epoch));
            self.keyboard_pointer_target(point, false);
            self.hover_bond_text(point);
            return;
        }
        if edit.is_camera() {
            self.tab.hover = None;
            self.hover_bond_text(None);
        }
        // Camera-only edits never touch the document, history or revision, so
        // they skip the document snapshot and edit pipeline on every wheel tick.
        if self.move_camera(&edit) {
            return;
        }
        // These gestures explicitly target the visible source drawing. Model
        // gestures have their own edits and retain separate frame selection.
        if matches!(
            edit,
            Edit::Move(..)
                | Edit::Transform { .. }
                | Edit::Tilt { .. }
                | Edit::ScaleAxes { .. }
                | Edit::Duplicate(..)
                | Edit::Click(_)
                | Edit::RepeatLabel(_)
                | Edit::Bond(..)
                | Edit::TextBond { .. }
                | Edit::Chain { .. }
                | Edit::PlaneBond(..)
        ) {
            self.tab.selected_model_view = None;
        }
        let before = self.tab.doc.clone();
        let mut operation = None;
        // A role a drop gave a part, said after the edit's own status.
        let mut joined = None;
        let mut snapped = None;
        let mut prepared_cycle = false;
        if matches!(edit, Edit::Bond(..) | Edit::TextBond { .. }) {
            self.tab.arrows.cancel_source();
        }
        match edit {
            // These edits are handled by the leading match, before preview gates.
            Edit::ContextMenu { .. }
            | Edit::MsFragments(_)
            | Edit::SampleColor(..)
            | Edit::StopColorPick
            | Edit::ArrowTarget(..)
            | Edit::CancelArrowSource
            | Edit::MoLevelClick(..)
            | Edit::MoDiagramView(..) => return,
            Edit::Touch(_)
            | Edit::Release(..)
            | Edit::Hover(_)
            | Edit::PointerHover(_)
            | Edit::RelaxDragStart { .. }
            | Edit::RelaxDragTarget { .. }
            | Edit::RelaxDragEnd { .. }
            | Edit::RelaxDragCancel { .. }
            | Edit::RelaxRotate { .. }
            | Edit::BeginText(_)
            | Edit::BeginTransform(_)
            | Edit::EraseStart(_)
            | Edit::EraseTo(..)
            | Edit::EraseEnd
            | Edit::Pan(..)
            | Edit::Navigate(..)
            | Edit::Zoom(..)
            | Edit::Fit => return,
            Edit::ArrowClick(id) => self.apply_arrow_tool(id),
            Edit::Chain {
                points,
                source,
                source_text,
                target,
            } => return self.place_chain_from_text(&points, source, source_text, target, before),
            edit @ Edit::TextBond { .. } => return self.place_text_bond(edit, before),
            Edit::TextBondRefused(error) => {
                self.status = error;
                self.error = true;
                return;
            }
            Edit::Graphic(start, end, constrain) => {
                return self.place_graphic(start, end, constrain, self.tab.snap_orbitals, before);
            }
            Edit::Orbital(start, end, constrain, snap) => {
                return self.place_graphic(start, end, constrain, snap, before);
            }
            Edit::PenSegment(stroke) => {
                return self.place_pen_segment(stroke, before);
            }
            Edit::AtomIndicator(owner, p) => {
                if let Some(anchor) = owner.anchor(&self.tab.doc) {
                    owner.set_offset(
                        &mut self.tab.doc,
                        Some(Point::new(p.x - anchor.x, p.y - anchor.y)),
                    );
                }
            }
            Edit::RepeatLabelMove(bracket, delta) => {
                reshiki::generic::move_repeat_label(&mut self.tab.doc, bracket, delta);
                self.show_repeat_label_offset();
            }
            Edit::AtomMark(id, index, p, free) => {
                if let Some(a) = self.tab.doc.atom(id)
                    && let Some(mark) = a.marks.get(index)
                {
                    let placed = reshiki::scientific::orbit_mark(&self.tab.doc, a, mark, p, free);
                    if let Some(mark) = self
                        .tab
                        .doc
                        .atom_mut(id)
                        .and_then(|a| a.marks.get_mut(index))
                    {
                        *mark = placed;
                    }
                }
            }
            Edit::ArrowHandle(id, index, p) => {
                if reshiki::arrows::node_handle(index).is_some() {
                    self.tab.path_point = Some((id, index));
                }
                reshiki::arrow_anchors::edit_handle(&mut self.tab.doc, id, index, p);
                // The diamond changes an arc's sweep; keep its field in step.
                if let Some(sweep) = self
                    .tab
                    .doc
                    .arrows
                    .iter()
                    .find(|a| a.id == id)
                    .and_then(|a| a.arc)
                {
                    self.tab.arrows.sweep = format!("{sweep:.0}");
                }
            }
            Edit::ArrowControlFree(id, index, p) => {
                self.tab.path_point = Some((id, index));
                if let Some(a) = self.tab.doc.arrows.iter_mut().find(|a| a.id == id) {
                    a.edit_handle_free(index, p);
                }
            }
            Edit::ArrowNodeInsert(id, p) => {
                let Some(a) = self.tab.doc.arrows.iter_mut().find(|a| a.id == id) else {
                    return;
                };
                match a.insert_node(p) {
                    Ok(index) => {
                        self.tab.path_point = Some((id, index));
                        self.error = false;
                        self.status =
                            "Node added · Drag it, or double-click to change its type".into();
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                        return;
                    }
                }
            }
            Edit::ArrowNodeClick(id, index) => {
                self.arrow_node_click(id, index, iced::time::Instant::now());
                return;
            }
            Edit::GraphicPoint(id, index, p) => {
                self.tab.path_point = Some((id, index));
                if let Some(g) = self.tab.doc.graphics.iter_mut().find(|g| g.id == id)
                    && let Err(error) = g.edit_point(index, p)
                {
                    self.status = error;
                    self.error = true;
                    return;
                }
                self.sync_arc();
            }
            Edit::PathNodeClick(id, index) => {
                self.path_node_click(id, index, iced::time::Instant::now());
                return;
            }
            Edit::PathPoint {
                id,
                index,
                point,
                free,
            } => {
                self.tab.path_point = Some((id, index));
                if let Some(graphic) = self.tab.doc.graphics.iter_mut().find(|g| g.id == id) {
                    let result = if free {
                        graphic.move_path_point_free(index, point)
                    } else {
                        graphic.move_path_point(index, point)
                    };
                    if let Err(error) = result {
                        self.status = error;
                        self.error = true;
                        return;
                    }
                }
            }
            Edit::Template(anchor, direction) => {
                return self.place_template(anchor, direction, before);
            }
            Edit::Piece(at) => return self.place_piece(at, before),
            Edit::Icon(at) => return self.place_icon(at, before),
            Edit::Hose(from, to) => return self.place_hose(from, to, before),
            Edit::HoseGrip { id, grip, to } => return self.drag_hose(id, grip, to, before),
            Edit::Transform {
                ids,
                pivot,
                scale,
                rotation,
            } => {
                // A molecule shown only in 3D rolls its model instead.
                crate::canvas::rotate(&mut self.tab.doc, &ids, pivot, scale, rotation);
                self.tab.selected = ids;
            }
            Edit::Tilt { ids, x, y } => {
                crate::canvas::tilt::apply(&mut self.tab.doc, &ids, x, y);
                self.tab.selected = ids;
            }
            Edit::ScaleAxes { ids, pivot, x, y } => {
                let drawn = reshiki::models3d::without_hidden(&self.tab.doc, &ids);
                editing::scale_axes_about(&mut self.tab.doc, &drawn, pivot, x, y);
                self.tab.selected = ids;
            }
            edit @ (Edit::ModelView { .. }
            | Edit::ResizeModels { .. }
            | Edit::MoveModelView(..)) => {
                return self.model_edit(edit);
            }
            Edit::RingPreset(preset, anchor, direction, connect, alternate) => {
                return self
                    .place_ring_preset(preset, anchor, direction, connect, alternate, before);
            }
            Edit::Ring(anchor, direction) => {
                return self.place_ring(
                    anchor,
                    direction,
                    self.ring_size,
                    self.aromatic_ring,
                    before,
                );
            }
            Edit::DelocalizedRing(anchor, direction, size) => {
                return self.place_ring(anchor, direction, size, true, before);
            }
            Edit::Select(ids) => {
                self.select_from_canvas(ids, None);
                return;
            }
            Edit::DesignateKeyObject(ids) => {
                self.designate_key_object(ids);
                return;
            }
            Edit::SelectAt(ids, point) => {
                self.select_from_canvas(ids, Some(point));
                return;
            }
            Edit::SelectBond(a, b, point) => {
                self.select_from_canvas(vec![a, b], Some(point));
                self.tab.selected_bond = Some(((a, b), self.tab.file_epoch));
                return;
            }
            Edit::SelectBeforeInspector { ids, bond, .. } => {
                let inspector = (self.inspector_open, self.inspector_tab);
                self.set_selection(ids);
                (self.inspector_open, self.inspector_tab) = inspector;
                self.tab.selected_bond = bond.map(|pair| (pair, self.tab.file_epoch));
                return;
            }
            Edit::RevealSelection(point) => {
                if self.compact_inspector() && !self.inspector_open {
                    self.reveal_canvas_selection(Some(point));
                }
                return;
            }
            Edit::Move(mut ids, dx, dy) => {
                if let [id] = ids.as_slice()
                    && before
                        .graphics
                        .iter()
                        .any(|graphic| graphic.id == *id && graphic.kind == GraphicKind::Picture)
                {
                    operation = Some("Move picture");
                }
                if let Some(snapped) = editing::snap_ring(
                    &mut self.tab.doc,
                    &ids,
                    Point::new(dx, dy),
                    14.0 / self.tab.camera.zoom,
                ) {
                    self.tab.selected = snapped;
                } else {
                    self.tab.doc.translate(&ids, dx, dy);
                    let moved = ids.clone();
                    let seats = self.tab.doc.seats.len();
                    let reach = reshiki::equipment::solve::REACH_PX / self.tab.camera.zoom;
                    if let Some(snap) =
                        reshiki::equipment::solve::snap(&mut self.tab.doc, &ids, reach, false)
                    {
                        ids = reshiki::equipment::solve::closure(&self.tab.doc, &ids);
                        snapped = Some(snap);
                    } else if self.tab.doc.seats.len() < seats {
                        joined = Some("Pulled out of its assembly".into());
                    }
                    reshiki::cycles::fit_moved(&before, &mut self.tab.doc, &moved);
                    // A piece dragged out of its cycle, panel or group leaves it.
                    let left = self.tab.doc.take_out(&moved, Point::new(dx, dy));
                    if let Some(names) = reshiki::grouping::Container::names(&left) {
                        joined = Some(format!("Took it out of {names}"));
                    }
                    // Commit the same candidate geometry the drag showed.
                    if let Some(proposal) =
                        reshiki::cycles::propose_drop_from(&before, &self.tab.doc, &ids)
                    {
                        self.tab.doc = proposal.doc;
                        prepared_cycle = true;
                        joined = Some(if proposal.left_reaction {
                            format!("Now {} · it left its reaction", proposal.target.role)
                        } else {
                            format!("Added to the cycle as {}", proposal.target.role)
                        });
                    }
                    self.tab.selected = ids;
                }
            }
            Edit::StretchBond {
                fixed,
                moving,
                length,
            } => {
                if !self.reference_stretch_active(fixed, moving) {
                    self.status = "Choose a bond in this drawing before stretching".into();
                    self.error = true;
                    return;
                }
                match editing::reference::Stretch::commit(&self.tab.doc, fixed, moving, length) {
                    Ok(candidate) => self.tab.doc = candidate,
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                        return;
                    }
                }
            }
            Edit::Duplicate(ids, dx, dy) => {
                let copy = editing::duplicate(&mut self.tab.doc, &ids, Point::new(dx, dy));
                if !copy.is_empty() {
                    self.tab.selected = copy;
                }
            }
            Edit::PlaneBond(start, end) => return self.place_plane_bond(start, end, before),
            Edit::Bond(start, end, a, b) => return self.place_bond(start, end, a, b, before),
            Edit::EquipmentAuthoringPoint(_)
            | Edit::SelectModelView(_)
            | Edit::PauseProfileAnimation
            | Edit::PathAnimation(_)
            | Edit::TubeBendDrag { .. }
            | Edit::TubeBendFinish { .. }
            | Edit::TubeBendAbort { .. }
            | Edit::EquipmentAuthoringShape { .. }
            | Edit::EquipmentAuthoringTestStart(_)
            | Edit::EquipmentAuthoringTestCancel(_)
            | Edit::EquipmentAuthoringTest { .. } => return,
            Edit::Click(p) | Edit::RepeatLabel(p) => return self.canvas_click(p, before),
            Edit::PieceParam { id, param, value } => {
                return self.set_piece_param(id, &param, value, before);
            }
            Edit::TubeEnd {
                id,
                param,
                end,
                value,
            } => {
                return self.set_tube_end(id, &param, &end, value, before);
            }
        }
        // Canvas edits assign the selection directly; a key they left is
        // cleared here so Select All cannot bring it back.
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        if prepared_cycle {
            let candidate = std::mem::replace(&mut self.tab.doc, before);
            self.commit_prepared_cycle(candidate);
        } else {
            let revision = self.tab.revision;
            self.changed(before);
            if self.tab.revision != revision
                && let Some(operation) = operation
            {
                self.tab.history.set_last_operation(operation);
            }
        }
        if let Some(joined) = joined.filter(|_| !self.error) {
            self.status = joined;
        }
        if let Some(snap) = snapped.filter(|_| !self.error) {
            self.snapped(&snap);
        }
    }
    pub(super) fn place_arrow(&mut self, start: Point, end: Point) {
        let id = self.tab.doc.next_id();
        let mut arrow = Arrow::new(
            id,
            start,
            end,
            self.tab.arrow_style,
            self.tab.arrows.style.clone(),
        );
        if let Some(sweep) = self.tab.arrows.arc {
            arrow.set_arc(sweep);
        }
        self.tab.doc.arrows.push(arrow);
        self.tab.selected = vec![id];
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
    }
    pub(super) fn select_from_canvas(&mut self, ids: Vec<u64>, point: Option<Point>) {
        let reveal = self.compact_inspector() && !self.inspector_open;
        let inspector_width = self.inspector_docked_width();
        self.set_selection(ids);
        if reveal {
            self.reveal_canvas_selection(point);
        }
        // A docked Properties panel keeps the drawing anchored to the window.
        let width_change = inspector_width - self.inspector_docked_width();
        self.tab.camera.center.x += width_change / (2. * self.tab.camera.zoom);
        self.viewport.width += width_change;
    }

    fn reveal_canvas_selection(&mut self, point: Option<Point>) {
        if self.tab.selected.is_empty() || self.phone_layout() {
            return;
        }
        if !self.inspector_open {
            let _ = self.show_inspector_tab(crate::app::InspectorTab::Properties);
        }
        let anchor = point.or_else(|| {
            reshiki::scene::selection_bounds(&self.tab.doc, &self.tab.selected)
                .map(|(lo, hi)| Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.))
        });
        if let Some(anchor) = anchor {
            self.pan_inspector_covered_anchor(anchor);
        }
    }
    fn erase_segment(&mut self, from: Point, to: Point) {
        let before = self.tab.doc.clone();
        reshiki::erasing::stroke(&mut self.tab.doc, from, to, 7. / self.tab.camera.zoom);
        if self.tab.doc != before {
            self.tab.selected.clear();
            self.tab
                .key_object
                .refresh(&self.tab.doc, &self.tab.selected);
            let revision = self.tab.revision;
            self.changed_continuing(before, self.tab.erase_committed);
            self.tab.erase_committed |= self.tab.revision != revision;
        }
    }
}

impl App {
    /// The caption hint belongs to the pointer over this tab with this tool:
    /// put the status it replaced back before either changes.
    pub(super) fn clear_bond_text_hint(&mut self) {
        self.hover_bond_text(None);
    }

    fn hover_bond_text(&mut self, point: Option<Point>) {
        let hint = point
            .filter(|_| self.tool.bonds_from_text())
            .and_then(|p| {
                crate::canvas::bond_text_at(
                    &self.tab.doc,
                    p,
                    self.tab
                        .camera
                        .world_len(crate::canvas::pick::PICK_RADIUS_PX),
                )
            })
            .map(|id| {
                reshiki::atom_text::text_atom_refusal(&self.tab.doc, id)
                    .unwrap_or_else(|| BOND_TEXT_HINT.into())
            });
        let previous = self
            .bond_text_hint
            .take()
            .and_then(|(status, error, shown)| {
                (self.status == shown && !self.error).then_some((status, error))
            });
        if let Some(hint) = hint {
            let (status, error) = previous.unwrap_or_else(|| (self.status.clone(), self.error));
            self.status = hint.clone();
            self.error = false;
            self.bond_text_hint = Some((status, error, hint));
        } else if let Some((status, error)) = previous {
            self.status = status;
            self.error = error;
        }
    }

    #[cfg(test)]
    pub(crate) fn bond_text_evidence_after(
        doc: reshiki::document::Document,
        edit: Edit,
    ) -> reshiki::document::Document {
        let (mut app, _) = Self::new();
        app.tab.busy = false;
        app.tab.doc = doc;
        app.tool = Tool::Bond(1);
        let _ = app.update(crate::app::Message::Canvas(edit));
        app.tab.doc
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod table_tests;
