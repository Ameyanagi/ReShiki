//! Explicit, atomic numeric edits using the same geometry as selection handles.
use super::icons::{Glyph, Icon};
use super::workspace::{accessible_unit_field, control, hover_hint, text_width};
use super::{App, Message};
use iced::widget::{canvas, column, container, row, text, tooltip};
use iced::{Alignment, Element, Length, Task};
use reshiki::{
    document::{Document, Point},
    editing::{self, Transform},
};

mod focus;
mod hint;
mod reference;

#[cfg(test)]
mod memory_tests;

/// Size of the proportional lock beside H.
const LOCK: f32 = 20.;
/// Width of the context row's Rotate field.
pub(super) const ROTATION_FIELD: f32 = 58.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Rotation,
    TiltX,
    TiltY,
    Width,
    Height,
    Scale,
}

impl Field {
    fn id(self) -> &'static str {
        match self {
            Self::Rotation => "transform-rotation",
            Self::TiltX => "transform-tilt-x",
            Self::TiltY => "transform-tilt-y",
            Self::Width => "transform-width",
            Self::Height => "transform-height",
            Self::Scale => "transform-scale",
        }
    }

    /// Apply applies edited fields in this order, so sizes are final.
    const ALL: [Self; 6] = [
        Self::Rotation,
        Self::TiltX,
        Self::TiltY,
        Self::Scale,
        Self::Width,
        Self::Height,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Rotation => "Rotate",
            Self::TiltX => "Tilt X",
            Self::TiltY => "Tilt Y",
            Self::Width => "W",
            Self::Height => "H",
            Self::Scale => "Scale",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Rotation => "Rotation",
            Self::Width => "Width",
            Self::Height => "Height",
            other => other.label(),
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::Rotation | Self::TiltX | Self::TiltY => "°",
            Self::Width | Self::Height => "pt",
            Self::Scale => "%",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Rotation => "Relative · positive is clockwise",
            Self::TiltX | Self::TiltY => "Relative · tilts atoms and shapes in 3D",
            Self::Width | Self::Height => "Includes labels; fonts and line widths stay fixed",
            Self::Scale => "Relative · scales coordinates uniformly",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Reference(reference::Action),
    Input(Field, String),
    /// Enter in one field applies only that field.
    Apply(Field),
    /// The Apply button applies every edited field as one Undo step.
    ApplyAll,
    Proportional(bool),
    More(bool),
}

#[derive(Default, PartialEq)]
struct Key {
    revision: u64,
    epoch: u64,
    ids: Vec<u64>,
}

pub(super) struct State {
    reference: reference::State,
    key: Option<Key>,
    rotation: String,
    tilt_x: String,
    tilt_y: String,
    width: String,
    height: String,
    dimensions: (String, String),
    scale: String,
    proportional: bool,
    /// W or H, whichever was typed last; it wins when both are locked.
    last_size: Field,
    more: bool,
    error: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            reference: Default::default(),
            key: None,
            rotation: "0".into(),
            tilt_x: "0".into(),
            tilt_y: "0".into(),
            width: String::new(),
            height: String::new(),
            dimensions: Default::default(),
            scale: "100".into(),
            proportional: true,
            last_size: Field::Width,
            more: false,
            error: None,
        }
    }
}

impl State {
    fn value(&self, field: Field) -> &str {
        match field {
            Field::Rotation => &self.rotation,
            Field::TiltX => &self.tilt_x,
            Field::TiltY => &self.tilt_y,
            Field::Width => &self.width,
            Field::Height => &self.height,
            Field::Scale => &self.scale,
        }
    }

    fn value_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Rotation => &mut self.rotation,
            Field::TiltX => &mut self.tilt_x,
            Field::TiltY => &mut self.tilt_y,
            Field::Width => &mut self.width,
            Field::Height => &mut self.height,
            Field::Scale => &mut self.scale,
        }
    }

    /// Fields that differ from their reset value or readout, including tilt
    /// hidden under a closed More.
    fn edited(&self) -> Vec<Field> {
        Field::ALL
            .into_iter()
            .filter(|&field| {
                let value = self.value(field).trim();
                match field {
                    Field::Rotation | Field::TiltX | Field::TiltY => value != "0",
                    Field::Scale => value != "100",
                    Field::Width => value != self.dimensions.0,
                    Field::Height => value != self.dimensions.1,
                }
            })
            .collect()
    }

    /// What Apply applies: every edited field, except that locked proportions
    /// keep only the size typed last, since W and H cannot both be met.
    fn to_apply(&self, document: &Document, selected: &[u64]) -> Vec<Field> {
        let mut fields = self.edited();
        let both = [Field::Width, Field::Height]
            .iter()
            .all(|field| fields.contains(field));
        if proportions_locked(document, selected, self.proportional) && both {
            let other = if self.last_size == Field::Width {
                Field::Height
            } else {
                Field::Width
            };
            fields.retain(|&field| field != other);
        }
        fields
    }
}

fn proportions_locked(document: &Document, selected: &[u64], requested: bool) -> bool {
    requested
        || document
            .graphics
            .iter()
            .any(|graphic| graphic.is_icon() && selected.contains(&graphic.id))
}

fn extent(doc: &Document, ids: &[u64], field: Field) -> Option<f32> {
    let (lo, hi) = reshiki::scene::selection_bounds(doc, ids)?;
    let world = if field == Field::Width {
        hi.x - lo.x
    } else {
        hi.y - lo.y
    };
    Some(world * doc.drawing_style.points_per_world())
}

fn scale(doc: &mut Document, ids: &[u64], pivot: Point, field: Field, factor: f32, lock: bool) {
    // An icon keeps its shape, as on the canvas.
    if field == Field::Scale || proportions_locked(doc, ids, lock) {
        // Equipment stops at its scale limits as one, so seats hold.
        let factor = reshiki::equipment::placed::scale_limit(doc, ids, factor);
        editing::transform_about(doc, ids, pivot, factor, 0.);
    } else {
        let (x, y) = if field == Field::Width {
            (factor, 1.)
        } else {
            (1., factor)
        };
        editing::scale_axes_about(doc, ids, pivot, x, y);
    }
}

/// Why a size cannot follow the coordinates: the fixed-size part that sets it.
fn fixed_part(doc: &Document, ids: &[u64]) -> &'static str {
    let has = |id: &u64| ids.contains(id);
    if doc.annotations.iter().any(|a| has(&a.id))
        || doc
            .atoms
            .iter()
            .any(|a| has(&a.id) && reshiki::atom_labels::visible(a, doc))
    {
        "Text keeps its size"
    } else if doc.arrows.iter().any(|a| has(&a.id)) {
        "Arrowheads and line widths keep their size"
    } else {
        "Line widths keep their size"
    }
}

/// Fonts and strokes do not scale, so target/current is not generally the
/// required coordinate scale. Solve against the same bounds as the canvas box.
/// A note explains when fixed parts keep the size from reaching the target.
fn size_factor(
    doc: &Document,
    ids: &[u64],
    pivot: Point,
    field: Field,
    target: f32,
    lock: bool,
) -> Result<(f32, Option<String>), String> {
    let measure = |factor| {
        let mut trial = doc.clone();
        scale(&mut trial, ids, pivot, field, factor, lock);
        extent(&trial, ids, field).unwrap_or(0.)
    };
    let current = extent(doc, ids, field).ok_or("Select objects to resize")?;
    // Applying an unchanged displayed value must not round the drawing or
    // create a history entry. The fields display two decimal places in pt.
    if (target - current).abs() <= 0.0051 {
        return Ok((1., None));
    }
    // Search only the factors equipment in the selection can take.
    let limit = |k| {
        if lock || field == Field::Scale {
            reshiki::equipment::placed::scale_limit(doc, ids, k)
        } else {
            k
        }
    };
    let (mut low, mut high) = if target < current {
        (limit(0.0001), 1.)
    } else {
        (1., limit(10_000.))
    };
    let mut lo_size = measure(low);
    let mut hi_size = measure(high);
    // Inward-facing fixed labels can cross as their anchors move: the width
    // first shrinks and then grows. Search that minimum only when the usual
    // scale bracket cannot reach a smaller requested extent.
    if target < current && lo_size > target && (hi_size - lo_size).abs() > 0.0001 {
        let (mut left, mut right) = (0.0001, 10_000.);
        for _ in 0..44 {
            let a = left + (right - left) / 3.;
            let b = right - (right - left) / 3.;
            if measure(a) <= measure(b) {
                right = b;
            } else {
                left = a;
            }
        }
        low = (left + right) / 2.;
        high = if low < 1. { 1. } else { 10_000. };
        lo_size = measure(low);
        hi_size = measure(high);
    }
    let name = field.name().to_lowercase();
    if !lo_size.is_finite() || !hi_size.is_finite() {
        return Err("This size cannot be reached; choose another value".into());
    }
    // Below the fields' 0.01 pt resolution, fixed parts set the size.
    if hi_size - lo_size < 0.005 {
        return Ok((
            1.,
            Some(format!(
                "{}, so the {name} stays {current:.2} pt",
                fixed_part(doc, ids)
            )),
        ));
    }
    // Below the smallest size the fixed parts allow, apply that size and say so.
    if target < lo_size {
        return Ok((
            low,
            Some(format!(
                "{}, so the closest {name} is {lo_size:.2} pt",
                fixed_part(doc, ids)
            )),
        ));
    }
    if target > hi_size {
        return Err(format!("The {name} cannot go above {hi_size:.2} pt"));
    }
    for iteration in 0..40 {
        // Extents are usually affine in coordinate scale. Interpolation gets
        // ordinary selections to the target in one or two measurements; a
        // periodic bisection also makes progress when the outer label changes.
        let fraction = (target - lo_size) / (hi_size - lo_size);
        let middle = if iteration % 4 == 3 || !(0.0..1.0).contains(&fraction) {
            (low + high) / 2.
        } else {
            low + (high - low) * fraction
        };
        let measured = measure(middle);
        if (measured - target).abs() < 0.0001 {
            return Ok((middle, None));
        }
        if measured < target {
            low = middle;
            lo_size = measured;
        } else {
            high = middle;
            hi_size = measured;
        }
    }
    let factor = (low + high) / 2.;
    if (measure(factor) - target).abs() > 0.005 {
        return Err("This size cannot be reached accurately; choose another value".into());
    }
    Ok((factor, None))
}

/// Why sizes refuse a selection holding a molecule shown only as a 3D model.
pub(crate) const RESIZE_SHOWN_IN_3D: &str = "Switch to 2D to resize the drawing";

/// Applies one field. Returns a note when fixed parts limit the size.
fn transform_candidate(
    document: &mut Document,
    selected: &[u64],
    field: Field,
    input: &str,
    lock: bool,
) -> Result<Option<String>, String> {
    let line = reshiki::scene::ring_line_atoms(document, selected);
    let ids = document.expand_abbreviation_selection(line.as_deref().unwrap_or(selected));
    let lock = proportions_locked(document, &ids, lock);
    if reshiki::scene::selection_bounds(document, &ids).is_none() {
        return Err("Select objects to transform".into());
    }
    let value = input
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or("Enter a finite number")?;
    match field {
        Field::Rotation => {
            if value.abs() > 36_000. {
                return Err("Enter a rotation between −36000° and 36000°".into());
            }
            let degrees = value % 360.;
            if degrees != 0. {
                // A molecule shown only in 3D rolls its model, keeping its
                // hidden drawing.
                reshiki::models3d::roll(document, &ids, degrees);
                let ids = reshiki::models3d::without_hidden(document, &ids);
                editing::transform(document, &ids, Transform::Rotate(degrees));
            }
        }
        Field::TiltX | Field::TiltY => {
            if value.abs() > 36_000. {
                return Err("Enter a tilt between −36000° and 36000°".into());
            }
            if !crate::canvas::tilt::available(document, &ids) {
                return Err("Select at least two atoms or a shape to tilt".into());
            }
            let degrees = value % 360.;
            if degrees != 0. {
                editing::transform(
                    document,
                    &ids,
                    if field == Field::TiltX {
                        Transform::TiltX(degrees)
                    } else {
                        Transform::TiltY(degrees)
                    },
                );
            }
        }
        Field::Width | Field::Height | Field::Scale => {
            if value <= 0. {
                return Err("Enter a size or percentage greater than zero".into());
            }
            // As on the canvas, where such a selection has no resize handles:
            // the hidden drawing of a molecule shown only in 3D keeps its size.
            if ids.iter().any(|id| reshiki::models3d::hides(document, *id)) {
                return Err(RESIZE_SHOWN_IN_3D.into());
            }
            let (lo, hi) = reshiki::scene::selection_bounds(document, &ids)
                .ok_or("Select objects to resize")?;
            let pivot = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
            let (factor, note) = if field == Field::Scale {
                (value / 100., None)
            } else {
                size_factor(document, &ids, pivot, field, value, lock)?
            };
            if !(0.0001..=10_000.).contains(&factor) {
                return Err("Use a scale from 0.01% to 1000000% per change".into());
            }
            if factor != 1. {
                scale(document, &ids, pivot, field, factor, lock);
            }
            document.validate()?;
            return Ok(note);
        }
    }
    document.validate().map(|()| None)
}

/// A field's input, shared by the inspector and the context row so both edit
/// the same draft and Enter applies only that field.
fn field_input<'a>(
    state: &State,
    id: &'static str,
    field: Field,
    enabled: bool,
) -> reshiki::accessibility::TextInput<'a, Message> {
    reshiki::accessibility::text_input(
        id,
        format!("{} ({})", field.name(), field.unit()),
        "",
        state.value(field),
    )
    .style(crate::appearance::input_style)
    .on_input_maybe(
        enabled.then_some(move |value| Message::NumericTransform(Action::Input(field, value))),
    )
    .on_submit_maybe(enabled.then_some(Message::NumericTransform(Action::Apply(field))))
}

impl App {
    pub(super) fn begin_numeric_transform(
        &mut self,
        target: crate::canvas::TransformField,
    ) -> Task<Message> {
        if self.refuse_model_view_geometry() {
            return Task::none();
        }
        if self.tab.selected.is_empty() {
            return Task::none();
        }
        let field = match target {
            crate::canvas::TransformField::Rotation => Field::Rotation,
            crate::canvas::TransformField::Scale => Field::Scale,
            crate::canvas::TransformField::Width => Field::Width,
            crate::canvas::TransformField::Height => Field::Height,
        };
        let old_width = self.inspector_docked_width();
        self.inspector_open = true;
        self.inspector_tab = super::InspectorTab::Properties;
        self.tab
            .inspector_ui
            .update(super::inspector::Action::Section(
                super::inspector::Section::Transform,
                true,
            ));
        // Revealing the panel must not move the handle the user just clicked.
        let width_change = old_width - self.inspector_docked_width();
        self.tab.camera.center.x += width_change / (2. * self.tab.camera.zoom);
        self.viewport.width += width_change;
        self.sync_numeric_transforms();
        iced::advanced::widget::operate(focus::FieldOperation::new(field))
    }

    pub(super) fn sync_numeric_transforms(&mut self) {
        if self
            .tab
            .numeric_transforms
            .reference
            .stale_stretch(self.tab.file_epoch)
        {
            self.cancel_reference_stretch();
        }
        let key = Key {
            revision: self.tab.revision,
            epoch: self.tab.file_epoch,
            ids: self.tab.selected.clone(),
        };
        if self.tab.numeric_transforms.key.as_ref() == Some(&key) {
            return;
        }
        let State {
            proportional,
            last_size,
            more,
            ref mut reference,
            ..
        } = self.tab.numeric_transforms;
        // A pinned point is tab-local and survives selection changes and edits.
        // Opening another file must not inherit an unrelated construction center.
        let reference = reference.take_for_epoch(self.tab.file_epoch);
        self.tab.numeric_transforms = State {
            key: Some(key),
            proportional,
            last_size,
            more,
            reference,
            ..State::default()
        };
        self.refresh_numeric_dimensions();
    }

    // Chemistry checks can refresh hydrogen/CIP labels without a revision or
    // Undo entry. Refresh untouched readouts without discarding typed values.
    pub(super) fn refresh_numeric_dimensions(&mut self) {
        let line = reshiki::scene::ring_line_atoms(&self.tab.doc, &self.tab.selected);
        let ids = line.as_deref().unwrap_or(&self.tab.selected);
        let (width, height) = reshiki::scene::selection_bounds(&self.tab.doc, ids)
            .map(|(lo, hi)| {
                let scale = self.tab.doc.drawing_style.points_per_world();
                (
                    format!("{:.2}", (hi.x - lo.x) * scale),
                    format!("{:.2}", (hi.y - lo.y) * scale),
                )
            })
            .unwrap_or_default();
        if self.tab.numeric_transforms.width == self.tab.numeric_transforms.dimensions.0 {
            self.tab.numeric_transforms.width = width.clone();
        }
        if self.tab.numeric_transforms.height == self.tab.numeric_transforms.dimensions.1 {
            self.tab.numeric_transforms.height = height.clone();
        }
        self.tab.numeric_transforms.dimensions = (width, height);
    }

    // Validate against the caption that would be committed, without ending its
    // draft or consuming history for invalid and unchanged transforms.
    /// The transformed drawing, if it changed, and notes on sizes fixed parts set.
    fn numeric_transform_candidate(
        &self,
        fields: &[Field],
    ) -> Result<(Option<Document>, Vec<String>), String> {
        let source = self.inline_candidate()?;
        let selected = if self.tab.inline_text.is_some() {
            let id = self
                .inline_label_id()
                .unwrap_or_else(|| self.tab.doc.next_id());
            source
                .annotations
                .iter()
                .filter(|a| a.id == id)
                .map(|a| a.id)
                .collect()
        } else {
            self.tab.selected.clone()
        };
        let selected = reshiki::scene::ring_line_atoms(&source, &selected).unwrap_or(selected);
        let mut document = source.clone();
        let mut notes = vec![];
        for &field in fields {
            let note = transform_candidate(
                &mut document,
                &selected,
                field,
                self.tab.numeric_transforms.value(field),
                self.tab.numeric_transforms.proportional,
            )
            .map_err(|error| {
                if fields.len() > 1 {
                    format!("{}: {error}", field.name())
                } else {
                    error
                }
            })?;
            notes.extend(note);
        }
        Ok(((document != source).then_some(document), notes))
    }

    pub(super) fn numeric_transform_action(&mut self, action: Action) -> Task<Message> {
        if matches!(
            action,
            Action::Apply(_) | Action::ApplyAll | Action::Reference(_)
        ) && self.refuse_model_view_geometry()
        {
            return Task::none();
        }
        match action {
            Action::Reference(action) => self.reference_transform_action(action),
            Action::Input(field, input) => {
                *self.tab.numeric_transforms.value_mut(field) = input;
                self.tab.numeric_transforms.error = None;
                if matches!(field, Field::Width | Field::Height) {
                    self.tab.numeric_transforms.last_size = field;
                }
            }
            Action::Proportional(lock) => self.tab.numeric_transforms.proportional = lock,
            Action::More(open) => self.tab.numeric_transforms.more = open,
            Action::Apply(field) => self.apply_numeric_transforms(&[field], true),
            Action::ApplyAll => {
                let fields = self
                    .tab
                    .numeric_transforms
                    .to_apply(&self.tab.doc, &self.tab.selected);
                self.apply_numeric_transforms(&fields, false)
            }
        }
        Task::none()
    }

    /// Applies `fields`; with `keep`, values typed in other fields stay for
    /// their own Enter or Apply.
    fn apply_numeric_transforms(&mut self, fields: &[Field], keep: bool) {
        let tilt_line = fields
            .iter()
            .any(|field| matches!(field, Field::TiltX | Field::TiltY))
            .then(|| reshiki::scene::ring_line_atoms(&self.tab.doc, &self.tab.selected))
            .flatten();
        match self.numeric_transform_candidate(fields) {
            Ok((document, notes)) => {
                if document.is_some() && !self.finish_inline(true) {
                    return;
                }
                let state = &self.tab.numeric_transforms;
                let pending: Vec<_> = state
                    .edited()
                    .into_iter()
                    .filter(|field| keep && !fields.contains(field))
                    .map(|field| (field, state.value(field).to_owned()))
                    .collect();
                self.tab.numeric_transforms.error = None;
                self.tab.numeric_transforms.key = None;
                self.error = false;
                self.status = if document.is_none() {
                    "No transform needed".into()
                } else {
                    "Drawing updated".into()
                };
                if let Some(document) = document {
                    let before = std::mem::replace(&mut self.tab.doc, document);
                    let revision = self.tab.revision;
                    self.changed(before);
                    if self.tab.revision != revision
                        && let Some(ids) = tilt_line
                        && reshiki::scene::ring_line_atoms(&self.tab.doc, &self.tab.selected)
                            .is_none()
                    {
                        self.set_selection(ids);
                    }
                }
                // Show size notes after the commit sets its status.
                if !notes.is_empty() && !self.error {
                    self.status = notes.join(" · ");
                }
                self.sync_numeric_transforms();
                for (field, value) in pending {
                    *self.tab.numeric_transforms.value_mut(field) = value;
                }
            }
            Err(error) => {
                self.status = error.clone();
                self.error = true;
                self.tab.numeric_transforms.error = Some(error);
            }
        }
    }

    /// The Rotate field again, beside the context row's Rotate 180° button.
    /// It shares the inspector field's draft, and Enter applies only it.
    pub(super) fn rotation_field(&self, enabled: bool) -> Element<'_, Message> {
        let field = Field::Rotation;
        let input = field_input(
            &self.tab.numeric_transforms,
            "arrange-rotation",
            field,
            enabled,
        );
        hint::idle(hover_hint(
            container(accessible_unit_field(input, field.unit())).width(ROTATION_FIELD),
            if enabled {
                format!(
                    "Rotate by an exact angle · Enter applies\n{} · {}",
                    field.hint(),
                    super::shortcuts::rotation_keys()
                )
            } else {
                "Rotate by angle · Select objects first".to_owned()
            },
            tooltip::Position::Bottom,
        ))
    }

    /// Rotate | Scale and W 🔒 H, with tilt under More and one Apply.
    pub(super) fn numeric_transform_panel(&self) -> Element<'_, Message> {
        let state = &self.tab.numeric_transforms;
        let selected = !self.tab.selected.is_empty();
        let fixed = proportions_locked(&self.tab.doc, &self.tab.selected, false);
        let locked = state.proportional || fixed;
        let tilt = selected && crate::canvas::tilt::available(&self.tab.doc, &self.tab.selected);
        let cell = |label: Element<'static, Message>, field: Field, label_width: f32| {
            let enabled = if matches!(field, Field::TiltX | Field::TiltY) {
                tilt
            } else {
                selected
            };
            let input = field_input(state, field.id(), field, enabled);
            row![
                container(label).width(label_width),
                hint::when_idle(
                    field == Field::Rotation,
                    hover_hint(
                        accessible_unit_field(input, field.unit()),
                        match field {
                            _ if enabled => field.hint(),
                            Field::TiltX | Field::TiltY =>
                                "Select at least two atoms or a shape to tilt",
                            _ => "Select objects to transform",
                        },
                        tooltip::Position::Top
                    )
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill)
        };
        let label = |field: Field| text(field.label()).size(12);
        let lock = hover_hint(
            reshiki::accessibility::button(
                "transform-proportions",
                "Lock width and height proportions",
                canvas(Glyph(Icon::Lock(locked), true))
                    .width(LOCK)
                    .height(LOCK),
            )
            .padding(0)
            .checked(locked)
            .style(control(locked))
            .on_press_maybe(
                (!fixed).then_some(Message::NumericTransform(Action::Proportional(
                    !state.proportional,
                ))),
            ),
            if fixed {
                "Icons keep their proportions · W and H scale together\nIf both are edited, Apply uses the one edited last"
            } else if locked {
                "Proportions locked · W and H scale together\nIf both are edited, Apply uses the one edited last"
            } else {
                "Proportions unlocked · W and H change one axis"
            },
            tooltip::Position::Top,
        );
        // Label columns take the widest label; the lock sits in the second
        // column beside H, between the W and H fields.
        let widest = |labels: &[f32]| labels.iter().copied().fold(0., f32::max) + 2.;
        let width = |field: Field| text_width(field.label(), 12.);
        let left = widest(&[Field::Rotation, Field::Width, Field::TiltX].map(width));
        let right = widest(&[
            width(Field::Scale),
            width(Field::TiltY),
            LOCK + 3. + width(Field::Height),
        ]);
        let pair = |a: Field, b_label: Element<'static, Message>, b: Field| {
            row![cell(label(a).into(), a, left), cell(b_label, b, right)]
                .spacing(8)
                .align_y(Alignment::Center)
        };
        let mut body = column![
            pair(Field::Rotation, label(Field::Scale).into(), Field::Scale),
            pair(
                Field::Width,
                row![lock, label(Field::Height)]
                    .spacing(3)
                    .align_y(Alignment::Center)
                    .into(),
                Field::Height
            ),
        ]
        .spacing(8);
        let pending = state.to_apply(&self.tab.doc, &self.tab.selected);
        let edited = selected && !pending.is_empty();
        let tilt_edited = pending
            .iter()
            .any(|f| matches!(f, Field::TiltX | Field::TiltY));
        let more = crate::app::workspace::disclosure(
            "transform-more",
            if !state.more && tilt_edited {
                "More · edited"
            } else {
                "More"
            },
            state.more,
        )
        .on_press(Message::NumericTransform(Action::More(!state.more)));
        let apply = hover_hint(
            reshiki::accessibility::button(
                "transform-apply",
                "Apply numeric transforms",
                text("Apply").size(12),
            )
            .padding([6, 14])
            .style(crate::appearance::primary)
            .on_press_maybe(edited.then_some(Message::NumericTransform(Action::ApplyAll))),
            if edited {
                let names: Vec<_> = pending.iter().map(|f| f.name()).collect();
                format!(
                    "Apply {} as one Undo step · Enter applies only its field",
                    names.join(", ")
                )
            } else {
                "Edit a value first · Enter applies only its field".to_owned()
            },
            tooltip::Position::Top,
        );
        // A tilt typed before the mode changed is still part of Apply.
        // Leave its fields reachable until that draft is resolved.
        body = if !self.show_tilt() && !tilt_edited {
            body.push(container(apply).align_right(Length::Fill))
        } else if state.more {
            body.push(more)
                .push(pair(Field::TiltX, label(Field::TiltY).into(), Field::TiltY))
                .push(container(apply).align_right(Length::Fill))
        } else {
            body.push(row![more, apply].align_y(Alignment::Center))
        };
        if let Some(error) = &state.error {
            body = body.push(text(error).size(12).style(text::danger));
        }
        body = body.push(self.reference_transform_panel());
        body.into()
    }
}

#[cfg(test)]
mod tests;
