//! A placed molecular orbital diagram and its vector layout.
use std::ops::{Range, RangeInclusive};

use reshiki_qcdata::Spin;
use serde::{Deserialize, Serialize};

use super::{BracketSides, Graphic, GraphicKind, GraphicStyle, LinePattern, PathCommand};
use crate::{
    document::{
        Annotation, Document, MO_AXIS_BREAKS, MO_ENERGY_AXES, MO_FRONTIER_LABELS,
        MO_GROUPED_LAYOUT, MO_LAYOUT_STYLES, Point, text_angle,
    },
    models3d::{self, Model3d, surface::Figure},
    orbital_levels::{Column, DEGENERATE_EV},
    scene::Primitive,
    scientific::Part,
    style::{self, DrawingStyle},
    typography::{TextFormat, TextStyle},
};

mod axis;
use axis::BrokenAxis;

/// Saved appearance of a placed MO diagram.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoLayout {
    /// Appearance of diagrams saved before layout styles were added.
    #[default]
    Legacy,
    Aligned,
    Grouped,
    Frontier,
}

impl MoLayout {
    fn is_legacy(&self) -> bool {
        *self == Self::Legacy
    }
}

impl std::fmt::Display for MoLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Legacy => "Original",
            Self::Aligned => "Aligned",
            Self::Grouped => "Grouped",
            Self::Frontier => "Frontier labels",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoDiagram {
    /// An atom of the molecule whose model draws the pictures.
    pub molecule: Option<u64>,
    /// The result key for the energy levels.
    pub result: String,
    /// Whether the diagram follows reruns.
    pub linked: bool,
    pub columns: Vec<Column>,
    /// Levels included below the HOMO and above the LUMO, respectively.
    pub below: u8,
    pub above: u8,
    pub pictures: Vec<MoPicture>,
    /// The gap is the α frontier's, as g-xTB's xtb68 conventions report it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alpha_gap: bool,
    #[serde(default, skip_serializing_if = "MoLayout::is_legacy")]
    pub layout: MoLayout,
    /// Shared view rotation `[w, x, y, z]` for the diagram's orbital pictures;
    /// `None` follows the linked molecule's 3D rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 4]>,
    /// Optional text color for orbital labels, energy values, and axis labels.
    /// `None` follows the graphic's stroke color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_color: Option<crate::palette::Color>,
    /// Set on the canvas's preview copy while an orbital picture is turned; never saved.
    #[serde(skip)]
    pub turning: bool,
}

/// One level of a drawn diagram, as vector export marks it: `index` is the
/// orbital's zero-based index in its spin column, as the headless scene API
/// takes it, `label` the desktop's name for it ("HOMO−1", "α LUMO").
#[derive(Debug, Clone, PartialEq)]
pub struct MoLevel {
    pub column: u8,
    pub index: usize,
    /// The spin of an open shell's column.
    pub spin: Option<Spin>,
    pub label: String,
    pub energy_ev: f64,
    /// Electrons in the level, as its arrows show them.
    pub occupation: f64,
    /// The indices of the degenerate set the level belongs to, itself
    /// included; empty for a single level. The set's one label sits in one
    /// member's group.
    pub degenerate: Vec<usize>,
    /// Corners of the box around the bar the canvas hits it in.
    pub hit: [Point; 4],
}

/// A picture belongs to a displayed column, even when both columns share rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoPicture {
    pub column: u8,
    pub figure: Figure,
}

impl MoDiagram {
    pub fn new(molecule: u64, result: String, columns: Vec<Column>) -> Self {
        Self {
            molecule: Some(molecule),
            result,
            linked: true,
            columns: complete_spin_columns(columns),
            below: 2,
            above: 2,
            pictures: vec![],
            alpha_gap: false,
            layout: MoLayout::Aligned,
            rotation: None,
            label_color: None,
            turning: false,
        }
    }

    pub(super) fn validate(&self, g: &Graphic) -> Result<(), String> {
        let valid_labels = match self.columns.as_slice() {
            [closed] => closed.label.is_empty(),
            [alpha, beta] => alpha.label == "α" && beta.label == "β",
            _ => false,
        };
        if !valid_labels
            || self.columns.iter().any(|c| {
                c.energies_ev.len() > 4096
                    || c.energies_ev.iter().any(|e| !e.is_finite())
                    || !c.energies_ev.is_sorted()
                    || (!c.occupations.is_empty() && c.occupations.len() != c.energies_ev.len())
                    || c.occupations.iter().any(|n| !n.is_finite())
                    || c.occupied.is_some_and(|n| n > c.energies_ev.len())
            })
        {
            return Err("Invalid MO diagram columns".into());
        }
        if self.below > 8 || self.above > 8 || self.result.chars().count() > 64 {
            return Err("Invalid MO diagram range or result key".into());
        }
        if let Some(q) = self.rotation {
            let norm = q.iter().map(|v| v * v).sum::<f32>();
            if !norm.is_finite() || (norm - 1.).abs() > 1e-3 {
                return Err("Invalid MO diagram orbital rotation".into());
            }
        }
        if self.pictures.len() > 16
            || self.pictures.iter().any(|p| {
                let orbital = &p.figure.orbital;
                orbital.result.chars().count() > 64
                    || !self.columns.get(usize::from(p.column)).is_some_and(|c| {
                        c.spin == orbital.spin
                            && c.energies_ev.get(orbital.index as usize).is_some()
                    })
            })
        {
            return Err("Invalid MO diagram pictures".into());
        }
        let x = g.axis_x.x.hypot(g.axis_x.y);
        let y = g.axis_y.x.hypot(g.axis_y.y);
        let det = g.frame_determinant();
        if !x.is_finite()
            || !y.is_finite()
            || x <= 1e-3
            || y <= 1e-3
            || !det.is_finite()
            || f64::from(det.abs()) <= f64::from(x) * f64::from(y) * 1e-6
            || !g.frame_corners().into_iter().all(Point::is_finite)
        {
            return Err("An MO diagram needs a finite frame with two independent axes".into());
        }
        Ok(())
    }

    /// Retain the chosen frontier levels and their appearance on a new result.
    pub fn relink(&mut self, result: String, columns: Vec<Column>) {
        let columns = complete_spin_columns(columns);
        self.pictures.retain_mut(|picture| {
            let figure = &mut picture.figure;
            let index = figure.orbital.index as usize;
            let Some(old) = self.columns.get(usize::from(picture.column)) else {
                return false;
            };
            let Some((column, new)) = columns
                .iter()
                .enumerate()
                .find(|(_, c)| c.label == old.label)
            else {
                return false;
            };
            let index = match (old.occupied, new.occupied) {
                (Some(a), Some(b)) if index >= a => b.checked_add(index - a),
                (Some(a), Some(b)) => b.checked_sub(a - index),
                (None, None) => Some(index),
                _ => None,
            };
            let Some(index) = index.filter(|&i| i < new.energies_ev.len()) else {
                return false;
            };
            picture.column = column as u8;
            figure.orbital.result.clone_from(&result);
            figure.orbital.index = index as u32;
            figure.orbital.spin = new.spin;
            figure.snapshot = None;
            true
        });
        self.result = result;
        self.columns = columns;
    }

    pub fn natural_size(&self, doc_style: &DrawingStyle) -> (f32, f32) {
        let layout = Layout::new(self, doc_style);
        (layout.width, layout.height)
    }

    pub(crate) fn file_version(&self) -> u32 {
        match self.layout {
            MoLayout::Frontier => MO_FRONTIER_LABELS,
            MoLayout::Grouped => MO_GROUPED_LAYOUT,
            MoLayout::Aligned => MO_LAYOUT_STYLES,
            MoLayout::Legacy if BrokenAxis::new(self).is_some() => MO_AXIS_BREAKS,
            MoLayout::Legacy => MO_ENERGY_AXES,
        }
    }

    /// Refit saved frames while preserving both scales and the affine basis.
    pub(crate) fn refit_legacy_frames(doc: &mut Document) {
        let pre_linear = doc.version < MO_ENERGY_AXES;
        let mut floor = doc.version;
        for graphic in &mut doc.graphics {
            let Some(mo) = graphic.mo.as_deref() else {
                continue;
            };
            if !mo.layout.is_legacy() {
                continue;
            }
            let broken = BrokenAxis::new(mo);
            if !pre_linear && broken.is_none() {
                continue;
            }
            let mut old_width = 0.;
            let linear = Layout::build(
                mo,
                &doc.drawing_style,
                pre_linear.then_some(&mut old_width),
                None,
            );
            let old_width = if pre_linear { old_width } else { linear.width };
            let (width, height) = if let Some(broken) = &broken {
                floor = MO_AXIS_BREAKS;
                let layout = Layout::build(mo, &doc.drawing_style, None, Some(broken));
                (layout.width, layout.height)
            } else {
                floor = floor.max(MO_ENERGY_AXES);
                (linear.width, linear.height)
            };
            let x = width / old_width;
            let y = height / linear.height;
            graphic.axis_x = Point::new(graphic.axis_x.x * x, graphic.axis_x.y * x);
            graphic.axis_y = Point::new(graphic.axis_y.x * y, graphic.axis_y.y * y);
        }
        doc.require_version(floor);
    }

    /// The smallest range that also shows this level, within the stepper limits.
    pub fn range_for_picture(&self, column: u8, index: usize) -> Option<(u8, u8)> {
        let c = self.columns.get(usize::from(column))?;
        if shown_levels(c, self.below, self.above).contains(&index) {
            return Some((self.below, self.above));
        }
        if !shown_levels(c, 8, 8).contains(&index) {
            return None;
        }
        let occupied = c.occupied?;
        let group = c.group(index);
        let below = occupied.saturating_sub(1).saturating_sub(*group.end());
        let above = group.start().saturating_sub(occupied);
        Some((self.below.max(below as u8), self.above.max(above as u8)))
    }

    /// Visible orbital identities in top-to-bottom order within each column.
    pub fn visible_levels(&self) -> impl Iterator<Item = (u8, usize)> + '_ {
        self.columns.iter().enumerate().flat_map(|(column, c)| {
            shown_levels(c, self.below, self.above)
                .rev()
                .map(move |index| (column as u8, index))
        })
    }

    /// Full name and energy for a displayed level, even when its label is hidden.
    pub fn level_description(&self, column: u8, index: usize) -> Option<String> {
        let c = self.columns.get(usize::from(column))?;
        if !shown_levels(c, self.below, self.above).contains(&index) {
            return None;
        }
        let energy = *c.energies_ev.get(index)?;
        Some(format!("{}, {} eV", c.name(index), signed(energy)))
    }

    /// Hit a level bar or label using the default drawing style.
    pub fn level_at(&self, g: &Graphic, p: Point) -> Option<(u8, usize)> {
        self.level_at_with_style(g, p, &style::DEFAULT)
    }

    /// Hit a level in a diagram laid out with the supplied drawing style.
    pub fn level_at_with_style(
        &self,
        g: &Graphic,
        p: Point,
        doc_style: &DrawingStyle,
    ) -> Option<(u8, usize)> {
        let det = g.frame_determinant();
        if !det.is_finite() || det == 0. {
            return None;
        }
        let layout = Layout::new(self, doc_style);
        let q = g.world_to_local(p, det);
        if !(0. ..=1.).contains(&q.x) || !(0. ..=1.).contains(&q.y) {
            return None;
        }
        let q = Point::new(q.x * layout.width, q.y * layout.height);
        for c in &layout.columns {
            for group in &c.groups {
                for index in group.levels.clone() {
                    let (left, right, top, bottom) = layout.level_box(c, group, index);
                    if (left..=right).contains(&q.x) && (top..=bottom).contains(&q.y) {
                        return Some((c.index, index));
                    }
                }
            }
        }
        layout.labels.iter().find_map(|label| {
            let orbital = label.orbital?;
            layout.annotation(g, label).contains(p).then_some(orbital)
        })
    }

    pub(crate) fn model<'a>(&self, doc: &'a Document) -> Option<&'a Model3d> {
        models3d::model_of(doc, self.molecule?)
    }

    pub(crate) fn picture_model(&self, doc: &Document, index: usize) -> Option<Model3d> {
        self.orbital_model(doc, &self.pictures.get(index)?.figure)
    }

    /// The model that draws a picture of this orbital in the diagram.
    pub fn orbital_model(&self, doc: &Document, figure: &Figure) -> Option<Model3d> {
        let mut small = Self::orbital_view(self.model(doc)?, figure);
        if let Some(rotation) = self.rotation {
            small.rotation = rotation;
        }
        small.turning = self.turning;
        Some(small)
    }

    /// The view rotation currently applied to the diagram's orbital pictures.
    pub fn effective_rotation(&self, doc: &Document) -> Option<[f32; 4]> {
        self.rotation
            .or_else(|| self.model(doc).map(|m| m.rotation))
    }

    /// Picture index under world point `p`, if `p` hits one of the diagram's
    /// orbital pictures.
    pub fn picture_hit(&self, g: &Graphic, style: &DrawingStyle, p: Point) -> Option<usize> {
        if self.pictures.is_empty() {
            return None;
        }
        let layout = Layout::new(self, style);
        let side = layout.picture_world_side(g);
        if !side.is_finite() || side <= 0. {
            return None;
        }
        let half = side / 2.;
        layout.pictures.iter().find_map(|slot| {
            let centre = layout.world(g, slot.centre);
            ((p.x - centre.x).abs() <= half && (p.y - centre.y).abs() <= half).then_some(slot.index)
        })
    }

    pub(crate) fn orbital_view(model: &Model3d, figure: &Figure) -> Model3d {
        let mut small = models3d::panel_model(model, figure);
        small.display = models3d::Display::ThreeD;
        small.morph = None;
        if !models3d::surface::draw::supports_style(small.style) {
            small.style = models3d::Style::BallStick;
        }
        small
    }

    pub(crate) fn refresh_snapshots(&mut self, doc: &Document) {
        for index in 0..self.pictures.len() {
            if let Some(mut small) = self.picture_model(doc, index)
                && models3d::surface::draw::figure_ready(doc, &small)
            {
                models3d::refresh_surface_snapshot(doc, &mut small);
                if let Some((saved, picture)) = small.surface.zip(self.pictures.get_mut(index)) {
                    picture.figure.snapshot = saved.snapshot;
                }
            }
        }
    }

    pub(crate) fn draw(
        &self,
        g: &Graphic,
        style: &DrawingStyle,
        source: &Document,
    ) -> (Vec<Part>, Vec<Annotation>, Vec<Primitive>) {
        let layout = Layout::new(self, style);
        self.draw_layout(g, source, &layout)
    }

    fn draw_layout(
        &self,
        g: &Graphic,
        source: &Document,
        layout: &Layout,
    ) -> (Vec<Part>, Vec<Annotation>, Vec<Primitive>) {
        let (ink, labels) = layout.ink(g, self);
        let (label_levels, labels): (Vec<_>, Vec<_>) = labels.into_iter().unzip();
        let mut parts = vec![];
        let mut pictures = vec![];
        let side = layout.picture_world_side(g);
        if side.is_finite() && side > 0. && self.model(source).is_some() {
            for slot in &layout.pictures {
                let Some(model) = self.picture_model(source, slot.index) else {
                    continue;
                };
                let centre = layout.world(g, slot.centre);
                if models3d::push_orbital_picture(source, &model, centre, side, &mut pictures)
                    .is_none()
                {
                    continue;
                }
                if let Some(commands) = layout.picture_connector(g, slot, &labels, side) {
                    parts.push(line_part(g, commands, LinePattern::Dashed, 0.65));
                }
            }
        }
        // Each level's ink goes in its own group, in bar order, so an SVG
        // reader can pick a level by its orbital.
        let mut levels = vec![];
        for (c, column) in layout.columns.iter().zip(&self.columns) {
            for group in &c.groups {
                let degenerate: Vec<_> = if level_count(&group.levels) > 1 {
                    group.levels.clone().collect()
                } else {
                    vec![]
                };
                for index in group.levels.clone() {
                    let (left, right, top, bottom) = layout.level_box(c, group, index);
                    let hit = [(left, top), (right, top), (right, bottom), (left, bottom)]
                        .map(|(x, y)| layout.world(g, Point::new(x, y)));
                    let level = MoLevel {
                        column: c.index,
                        index,
                        spin: match column.label.as_str() {
                            "α" => Some(Spin::Alpha),
                            "β" => Some(Spin::Beta),
                            _ => None,
                        },
                        label: column.name(index),
                        energy_ev: column.energies_ev.get(index).copied().unwrap_or_default(),
                        occupation: column.occupation(index),
                        degenerate: degenerate.clone(),
                        hit,
                    };
                    levels.push((level, vec![]));
                }
            }
        }
        let at = |levels: &[(MoLevel, Vec<Primitive>)], level: Option<(u8, usize)>| {
            let (column, index) = level?;
            (levels.iter()).position(|(l, _)| l.column == column && l.index == index)
        };
        for (level, part) in ink {
            match at(&levels, level).and_then(|k| levels.get_mut(k)) {
                Some((_, ink)) => ink.push(Primitive::Path {
                    commands: part.commands,
                    style: part.style,
                    filled: part.filled,
                }),
                None => parts.push(part),
            }
        }
        let mut shared = vec![];
        for (level, label) in label_levels.into_iter().zip(labels) {
            match at(&levels, level).and_then(|k| levels.get_mut(k)) {
                Some((_, ink)) => crate::scene::push_annotation(ink, &label, false),
                None => shared.push(label),
            }
        }
        let levels = levels
            .into_iter()
            .map(|(level, primitives)| Primitive::MoLevel {
                level: Box::new(level),
                primitives,
            });
        (parts, shared, levels.chain(pictures).collect())
    }
}

/// Plot-local geometry is independent of the diagram's position and axes.
pub(crate) struct CachedLayout {
    columns: Vec<Column>,
    mode: MoLayout,
    window: (u8, u8),
    alpha_gap: bool,
    slots: Vec<(u8, u32)>,
    style: DrawingStyle,
    fonts: usize,
    layout: Layout,
}

impl CachedLayout {
    pub(crate) fn draw(
        entries: &mut std::collections::HashMap<u64, Self>,
        mo: &MoDiagram,
        g: &Graphic,
        style: &DrawingStyle,
        source: &Document,
    ) -> (Vec<Part>, Vec<Annotation>, Vec<Primitive>) {
        let fonts = style::font_generation();
        // A picture's result and surface snapshot affect the ink placed in
        // its slot. Only its column and orbital index affect the plot layout.
        let slots = || {
            mo.pictures
                .iter()
                .map(|p| (p.column, p.figure.orbital.index))
        };
        let window = (mo.below, mo.above);
        let build = || Self {
            columns: mo.columns.clone(),
            mode: mo.layout,
            window,
            alpha_gap: mo.alpha_gap,
            slots: slots().collect(),
            style: style.clone(),
            fonts,
            layout: Layout::new(mo, style),
        };
        let cached = entries.entry(g.id).or_insert_with(build);
        if cached.columns != mo.columns
            || cached.mode != mo.layout
            || cached.window != window
            || cached.alpha_gap != mo.alpha_gap
            || cached.slots.iter().copied().ne(slots())
            || cached.style != *style
            || cached.fonts != fonts
        {
            *cached = build();
        }
        mo.draw_layout(g, source, &cached.layout)
    }
}

/// A partial open-shell result can supply levels for just one spin.
fn complete_spin_columns(mut columns: Vec<Column>) -> Vec<Column> {
    if let [column] = columns.as_slice() {
        let (index, label, spin) = match column.label.as_str() {
            "α" => (1, "β", Spin::Beta),
            "β" => (0, "α", Spin::Alpha),
            _ => return columns,
        };
        columns.insert(
            index,
            Column {
                spin,
                label: label.into(),
                energies_ev: vec![],
                occupations: vec![],
                occupied: None,
            },
        );
    }
    columns
}

impl Graphic {
    pub fn mo_diagram(
        id: u64,
        origin: Point,
        size: Point,
        mo: MoDiagram,
        style: GraphicStyle,
    ) -> Self {
        let mut g = Self::dragged(
            id,
            GraphicKind::MoDiagram,
            origin,
            origin.offset(size.x, size.y),
            style,
            BracketSides::Both,
            false,
        );
        g.origin = origin;
        g.axis_x = Point::new(size.x, 0.);
        g.axis_y = Point::new(0., size.y);
        g.mo = Some(Box::new(mo));
        g
    }

    /// The diagram's vector strokes and labels, without embedded 3D pictures.
    pub fn mo_parts(&self, style: &DrawingStyle) -> (Vec<Part>, Vec<Annotation>) {
        self.mo.as_deref().map_or_else(Default::default, |mo| {
            let (parts, labels) = Layout::new(mo, style).ink(self, mo);
            (
                parts.into_iter().map(|(_, part)| part).collect(),
                labels.into_iter().map(|(_, label)| label).collect(),
            )
        })
    }

    /// The same small orbital models that the diagram uses to draw its pictures.
    pub fn mo_picture_models<'a>(
        &'a self,
        doc: &'a Document,
    ) -> impl Iterator<Item = Model3d> + 'a {
        self.mo.as_deref().into_iter().flat_map(move |mo| {
            (0..mo.pictures.len()).filter_map(move |index| mo.picture_model(doc, index))
        })
    }
}

struct Group {
    levels: RangeInclusive<usize>,
    energy: f64,
    row: usize,
    label_y: f32,
    first_slot: usize,
    /// Horizontal position of overlayed electron arrows per bar in this group
    /// as a fraction of the bar width (0.5 = centred; only bars whose own
    /// horizontal slot is vertically crowded are offset).
    arrow_x_fracs: Vec<f32>,
    /// Whether each bar's electron arrows sit in a vertically crowded stack
    /// (uses compact harpoon height so adjacent levels stay legible).
    arrow_crowded: Vec<bool>,
    bar_ys: Vec<f32>,
    above: f32,
    below: f32,
    cluster_label_y: Option<f32>,
    labels: Vec<(usize, String)>,
}

impl Group {
    // Column::group supplies an in-bounds range in this column.
    #[allow(clippy::indexing_slicing)]
    fn energies<'a>(&self, column: &'a Column) -> &'a [f64] {
        &column.energies_ev[self.levels.clone()]
    }

    // Callers take indices from this group's levels, in the order of bar_ys.
    #[allow(clippy::indexing_slicing)]
    fn bar_y(&self, index: usize) -> f32 {
        self.bar_ys[index - self.levels.start()]
    }

    fn arrow_x_frac(&self, index: usize) -> f32 {
        self.arrow_x_fracs
            .get(index.saturating_sub(*self.levels.start()))
            .copied()
            .unwrap_or(0.5)
    }

    fn arrow_is_crowded(&self, index: usize) -> bool {
        self.arrow_crowded
            .get(index.saturating_sub(*self.levels.start()))
            .copied()
            .unwrap_or(false)
    }

    /// Half-height of an electron harpoon overlayed across a bar in this group.
    fn arrow_half(&self, em: f32) -> f32 {
        if self.arrow_crowded.iter().any(|&c| c) {
            em * 0.27
        } else {
            em * 0.33
        }
    }

    fn arrow_half_for(&self, index: usize, em: f32) -> f32 {
        if self.arrow_is_crowded(index) {
            em * 0.27
        } else {
            em * 0.33
        }
    }

    fn hit_padding(&self, em: f32) -> (f32, f32) {
        let pad = em * 0.55;
        let (above, below) = (pad.min(self.above / 2.), pad.min(self.below / 2.));
        let Some(label_y) = self.cluster_label_y else {
            return (above, below);
        };
        // A clustered label is two lines. End the bar hit box at its text edge.
        let dy = label_y - self.bar_y(*self.levels.start());
        let half_label = CLUSTER_LABEL_SIZE_EM * em * TextFormat::default().line_spacing;
        if dy < 0. {
            (above.min(-dy - half_label), below)
        } else {
            (above, below.min(dy - half_label))
        }
    }
}

const LEGACY_SLOT_CLEARANCE_EM: f32 = 0.85;
/// Vertical clearance below which adjacent occupied bars offset their electron
/// harpoons horizontally along the bar and use compact height so pairs never
/// overlap each other.
const ARROW_OVERLAP_CLEARANCE_EM: f32 = 0.78;

struct PlacedColumn {
    index: u8,
    groups: Vec<Group>,
    left: f32,
    bar_space: f32,
    /// Width of the widest degenerate group in this column, used to centre
    /// non-degenerate bars beneath 2-fold / 3-fold degenerate sets in aligned
    /// layouts without shifting bars when `Grouped` widens `bar_space`.
    degenerate_space: f32,
    bar_width: f32,
    bar_gap: f32,
    label_space: f32,
    beta: bool,
    picture_x: f32,
}

const CLUSTER_SPAN_EV: f64 = 0.55;
const CLUSTER_SLOT_EM: f32 = 4.7;
const CLUSTER_BAR_EM: f32 = 2.85;
const CLUSTER_LABEL_SIZE_EM: f32 = 0.88;

/// Cluster nearby single levels visually. The calculations and exact
/// degeneracy groups retain their own orbital indices and energies.
fn cluster_levels(
    column: &mut PlacedColumn,
    source: &Column,
    pictures: &[MoPicture],
    em: f32,
    height: f32,
) -> f32 {
    let eligible = |group: &Group| {
        let i = *group.levels.start();
        group.levels.start() == group.levels.end()
            && source.homo() != Some(i)
            && source.lumo() != Some(i)
            && !pictures.iter().any(|picture| {
                picture.column == column.index && picture.figure.orbital.index as usize == i
            })
    };
    let mut widest = 0.;
    let mut cursor = 0;
    while let Some(first) = column.groups.get(cursor) {
        let is_occupied = source.drawn_occupation(*first.levels.start()).is_some();
        let count = column
            .groups
            .iter()
            .skip(cursor)
            .take(3)
            .take_while(|group| {
                eligible(group)
                    && source.drawn_occupation(*group.levels.start()).is_some() == is_occupied
                    && first.energy - group.energy <= CLUSTER_SPAN_EV
            })
            .count();
        if count < 2 {
            cursor += 1;
            continue;
        }
        let end = cursor + count;
        let Some(cluster) = column.groups.get_mut(cursor..end) else {
            break;
        };
        let [first, .., last] = cluster else { break };
        let top = first.bar_y(*first.levels.end());
        let bottom = last.bar_y(*last.levels.start());
        let room_below = last.below.min(height - bottom);
        let room_above = first.above.min(top - em * 0.6);
        // Allow the two-line label and the neighboring side label to clear one another.
        let label_y = if room_below >= em * 3. {
            bottom + em * 1.25
        } else if room_above >= em * 3. {
            top - em * 1.25
        } else {
            cursor += 1;
            continue;
        };
        let above = first.above;
        let below = last.below;
        for (slot, group) in cluster.iter_mut().enumerate() {
            let y = group.bar_y(*group.levels.start());
            group.first_slot = slot;
            group.cluster_label_y = Some(label_y);
            // Give each slot the distance to the rows outside the cluster.
            // Those rows can still share its horizontal span.
            group.above = above + (y - top);
            group.below = below + (bottom - y);
        }
        widest = f32::max(
            widest,
            em * ((count - 1) as f32 * CLUSTER_SLOT_EM + CLUSTER_BAR_EM),
        );
        cursor = end;
    }
    widest
}

impl PlacedColumn {
    fn bars(&self, group: &Group, font_size: f32) -> impl Iterator<Item = (usize, f32, f32)> {
        group.levels.clone().enumerate().map(move |(i, index)| {
            let (left, right) = self.bar_span(group, i, font_size);
            (index, left, right)
        })
    }

    fn bar_span(&self, group: &Group, offset: usize, em: f32) -> (f32, f32) {
        if group.cluster_label_y.is_some() {
            let left = self.left + group.first_slot as f32 * em * CLUSTER_SLOT_EM;
            return (left, left + em * CLUSTER_BAR_EM);
        }
        let gap = self.bar_gap;
        let step = self.bar_width + gap;
        let count = level_count(&group.levels);
        let group_w = count as f32 * self.bar_width + count.saturating_sub(1) as f32 * gap;
        let base = if group.first_slot == 0 && self.degenerate_space > group_w + 1e-3 {
            self.left + (self.degenerate_space - group_w) / 2.
        } else {
            self.left + group.first_slot as f32 * step
        };
        let left = base + offset as f32 * step;
        (left, left + self.bar_width)
    }
}

/// Offset electron harpoons horizontally along crowded occupied bars whose
/// centred positions would collide in x and y, and flag bars in crowded
/// vertical bands so they render with compact harpoon height.
fn spread_crowded_arrows(column: &mut PlacedColumn, source: &Column, em: f32) {
    let clearance = em * ARROW_OVERLAP_CLEARANCE_EM;
    for group in &mut column.groups {
        let count = level_count(&group.levels);
        group.arrow_x_fracs = vec![0.5; count];
        group.arrow_crowded = vec![false; count];
    }
    struct BarInfo {
        gi: usize,
        offset: usize,
        left: f32,
        right: f32,
        y: f32,
        occ: bool,
    }
    let mut bars = Vec::<BarInfo>::new();
    for (gi, group) in column.groups.iter().enumerate() {
        if group.cluster_label_y.is_some() {
            continue;
        }
        for (offset, level) in group.levels.clone().enumerate() {
            let (left, right) = column.bar_span(group, offset, em);
            let y = group.bar_y(level);
            let occ = source.drawn_occupation(level).is_some();
            bars.push(BarInfo {
                gi,
                offset,
                left,
                right,
                y,
                occ,
            });
        }
    }
    // Group occupied bars by their default centred x coordinate (rounded to
    // 0.75 em buckets): bars centred at distinct x (e.g. a 1-fold bar centred
    // beneath a 2-fold pair with a 1.0 em gap) never collide and stay at 50%.
    let mut by_center = std::collections::BTreeMap::<i32, Vec<usize>>::new();
    for (bi, bar) in bars.iter().enumerate() {
        if !bar.occ {
            continue;
        }
        let cx = (bar.left + bar.right) / 2.;
        let bucket = (cx / (em * 0.75).max(1e-3)).round() as i32;
        by_center.entry(bucket).or_default().push(bi);
    }
    for group_bars in by_center.values_mut() {
        group_bars.sort_by(|&a, &b| {
            let ya = bars.get(a).map_or(0., |bar| bar.y);
            let yb = bars.get(b).map_or(0., |bar| bar.y);
            ya.total_cmp(&yb)
        });
        let mut start = 0;
        while start < group_bars.len() {
            let mut end = start + 1;
            while let (Some(&pi), Some(&ci)) = (group_bars.get(end - 1), group_bars.get(end)) {
                let (Some(prev), Some(curr)) = (bars.get(pi), bars.get(ci)) else {
                    break;
                };
                if (curr.y - prev.y).max(0.) < clearance {
                    end += 1;
                } else {
                    break;
                }
            }
            if let Some(band) = group_bars.get(start..end)
                && band.len() > 1
            {
                let mut lane_bottoms = Vec::<f32>::new();
                let mut lanes = Vec::with_capacity(band.len());
                for &bi in band {
                    let Some(bar) = bars.get(bi) else {
                        continue;
                    };
                    if let Some(group) = column.groups.get_mut(bar.gi)
                        && let Some(crowded) = group.arrow_crowded.get_mut(bar.offset)
                    {
                        *crowded = true;
                    }
                    let lane = if let Some(lane) = lane_bottoms
                        .iter()
                        .position(|&prev_y| bar.y - prev_y >= clearance)
                    {
                        if let Some(slot) = lane_bottoms.get_mut(lane) {
                            *slot = bar.y;
                        }
                        lane
                    } else {
                        lane_bottoms.push(bar.y);
                        lane_bottoms.len() - 1
                    };
                    lanes.push((bar.gi, bar.offset, lane));
                }
                let total = lane_bottoms.len();
                if total > 1 {
                    for (gi, offset, lane) in lanes {
                        let frac = match (total, lane) {
                            (2, 0) => 0.27,
                            (2, _) => 0.73,
                            (3, 0) => 0.20,
                            (3, 1) => 0.50,
                            (3, _) => 0.80,
                            _ => {
                                let t = lane as f32 / (total - 1) as f32;
                                0.16 + t * 0.68
                            }
                        };
                        if let Some(group) = column.groups.get_mut(gi)
                            && let Some(x_frac) = group.arrow_x_fracs.get_mut(offset)
                        {
                            *x_frac = frac;
                        }
                    }
                }
            }
            start = end;
        }
    }
    // Also mark a bar crowded if any other bar (occupied or empty) sits within
    // 0.55 em vertically across its arrow's horizontal footprint.
    let arrow_half_w = em * 0.26;
    for (bi, bar) in bars.iter().enumerate() {
        if !bar.occ {
            continue;
        }
        let frac = column
            .groups
            .get(bar.gi)
            .and_then(|g| g.arrow_x_fracs.get(bar.offset))
            .copied()
            .unwrap_or(0.5);
        let ax = bar.left + (bar.right - bar.left) * frac;
        let (ax0, ax1) = (ax - arrow_half_w, ax + arrow_half_w);
        let close_neighbor = bars.iter().enumerate().any(|(oi, other)| {
            oi != bi && other.right > ax0 && ax1 > other.left && (other.y - bar.y).abs() < em * 0.55
        });
        if close_neighbor
            && let Some(group) = column.groups.get_mut(bar.gi)
            && let Some(crowded) = group.arrow_crowded.get_mut(bar.offset)
        {
            *crowded = true;
        }
    }
}

struct Label {
    text: String,
    left: Point,
    size: f32,
    width: f32,
    orbital: Option<(u8, usize)>,
    upright_axis: bool,
}

struct PictureSlot {
    index: usize,
    orbital: (u8, usize),
    centre: Point,
    connector: Point,
    label_width: f32,
    row_labels: Range<usize>,
}

struct Layout {
    width: f32,
    height: f32,
    font: TextStyle,
    columns: Vec<PlacedColumn>,
    labels: Vec<Label>,
    lines: Vec<Vec<Point>>,
    label_leaders: Vec<Vec<Point>>,
    /// Parallel to `label_leaders`: true for same-y horizontal dotted bridge
    /// hairlines from centred/indented bars (so they are never misread as
    /// additional degenerate orbital bars).
    leader_dotted: Vec<bool>,
    /// The level each leader leads from, as `(column, index)`.
    leader_levels: Vec<(u8, usize)>,
    pictures: Vec<PictureSlot>,
    picture_side: f32,
    closed: bool,
    aligned: bool,
    gap_line: Option<usize>,
}

#[cfg(feature = "canvas-metrics")]
thread_local! {
    pub static LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Layout {
    fn new(mo: &MoDiagram, style: &DrawingStyle) -> Self {
        Self::build(mo, style, None, BrokenAxis::new(mo).as_ref())
    }

    fn build(
        mo: &MoDiagram,
        style: &DrawingStyle,
        legacy_width: Option<&mut f32>,
        broken: Option<&BrokenAxis>,
    ) -> Self {
        #[cfg(feature = "canvas-metrics")]
        LAYOUTS.update(|n| n + 1);
        let font = style.text_style();
        let em = font.size();
        let aligned = !mo.layout.is_legacy();
        let grouped = matches!(mo.layout, MoLayout::Grouped);
        let tick_size = em * 0.82;
        let closed =
            mo.columns.len() == 1 && mo.columns.first().is_some_and(|c| c.label.is_empty());
        let width_of = |text: &str, size| style::styled_text_width(text, size, &font);
        // The gap as the Summary reports it: a closed shell's own; the α
        // frontier for shared α/β orbitals (xTB open shells) and for xtb68
        // conventions; otherwise the extremes of both spins, when both have
        // occupations and one has a whole frontier.
        let whole = |c: &Column| c.homo().is_some() && c.lumo().is_some();
        let gap_columns: &[Column] = match &mo.columns[..] {
            [a, b] if a.spin == b.spin || mo.alpha_gap => std::slice::from_ref(a),
            [a, b] if a.occupied.is_none() || b.occupied.is_none() || !(whole(a) || whole(b)) => {
                &[]
            }
            columns => columns,
        };
        let homo = frontier(gap_columns, Column::homo, f64::total_cmp);
        let lumo = frontier(gap_columns, Column::lumo, |a, b| b.total_cmp(a));
        let (column_groups, energies) =
            shared_rows(mo, closed, [homo.map(|(at, _)| at), lumo.map(|(at, _)| at)]);
        let continuous;
        let (ticks, unit) = if let Some(broken) = broken {
            (broken.ticks.as_slice(), broken.unit)
        } else {
            continuous = axis_ticks(
                mo.columns
                    .iter()
                    .zip(&column_groups)
                    .flat_map(|(column, groups)| {
                        groups
                            .iter()
                            .flat_map(move |g| g.energies(column).iter().copied())
                    }),
                aligned,
            );
            (continuous.0.as_slice(), continuous.1)
        };

        let mut columns: Vec<_> = mo
            .columns
            .iter()
            .zip(column_groups)
            .enumerate()
            .map(|(i, (column, groups))| {
                let label_space = groups
                    .iter()
                    .map(|g| {
                        g.labels
                            .iter()
                            .map(|(_, text)| width_of(text, em) + em * 0.35)
                            .sum()
                    })
                    .fold(em, f32::max);
                PlacedColumn {
                    index: i as u8,
                    groups,
                    left: 0.,
                    bar_space: 0.,
                    degenerate_space: 0.,
                    bar_width: em * if aligned { 4.25 } else { 2.5 },
                    bar_gap: em * 0.22,
                    label_space,
                    beta: column.label == "β" || (column.label.is_empty() && i == 1),
                    picture_x: 0.,
                }
            })
            .collect();

        let tick_labels: Vec<_> = ticks
            .iter()
            .map(|&tick| tick_text((tick * unit).clamp(-f64::MAX, f64::MAX)))
            .collect();
        let axis_width = |labels: &[String]| {
            em * 1.25
                + labels
                    .iter()
                    .map(|label| width_of(label, tick_size))
                    .fold(em, f32::max)
        };
        let axis = axis_width(&tick_labels) + if aligned { em * 0.8 } else { 0. };
        let gap = homo.zip(lumo).map(|((hi, he), (li, le))| {
            let prefix = if aligned { "ΔE = " } else { "gap " };
            (hi, li, format!("{prefix}{} eV", signed(le - he)))
        });
        let gap_size = if aligned { em * 0.88 } else { em };
        let gap_width = gap
            .as_ref()
            .map_or(0., |(_, _, text)| width_of(text, gap_size));
        let picture_side = style.bond_length_world * 2.2;
        let picture_counts: Vec<_> = columns
            .iter()
            .map(|c| {
                mo.pictures
                    .iter()
                    .filter(|p| {
                        p.column == c.index
                            && c.groups
                                .iter()
                                .any(|g| g.levels.contains(&(p.figure.orbital.index as usize)))
                    })
                    .count()
            })
            .collect();
        let picture_count = picture_counts.iter().copied().max().unwrap_or_default();
        if let Some(legacy_width) = legacy_width {
            let (legacy_ticks, legacy_unit) = axis_ticks(energies.iter().copied(), false);
            let legacy_labels: Vec<_> = legacy_ticks
                .into_iter()
                .map(|tick| tick_text((tick * legacy_unit).clamp(-f64::MAX, f64::MAX)))
                .collect();
            let bracket = axis + em + gap_width;
            *legacy_width = bracket + em + axis_width(&legacy_labels) - axis;
            for (column, &count) in columns.iter().zip(&picture_counts) {
                let slots = column
                    .groups
                    .iter()
                    .map(|group| level_count(&group.levels))
                    .max()
                    .unwrap_or(1) as f32;
                *legacy_width +=
                    em * (2.5 * slots + 0.22 * (slots - 1.) + 1.6) + column.label_space;
                if count > 0 {
                    *legacy_width += picture_side + em;
                }
            }
        }

        let spacing = em * if aligned { 1.28 } else { 1.45 };
        let top = em * 2.5;
        let gaps = energies.len().saturating_sub(1);
        let display = |energy| broken.map_or(energy, |axis| axis.display(energy));
        let low = display(ticks.first().copied().unwrap_or(-1.));
        let high = display(ticks.last().copied().unwrap_or(1.));
        let axis_height = broken.map_or(0., |axis| axis.minimum_height(em, high - low));
        let min_plot = em * if aligned { 13. } else { 6. };
        let plot_height = (gaps as f32 * spacing).max(min_plot).max(axis_height);
        let pictures_height = picture_count as f32 * (picture_side + em * 0.25);
        let footer = em * if aligned { 2.4 } else { 1.4 };
        let height = (top + plot_height + footer).max(pictures_height + em * 2.);
        let bottom = height - footer;
        let y = |energy| top + (bottom - top) * ((high - display(energy)) / (high - low)) as f32;
        let label_bottom = if aligned { height - em * 0.65 } else { bottom };
        let ideal_labels: Vec<_> = energies
            .into_iter()
            .map(|energy| y(energy / unit))
            .collect();
        let label_positions = position_labels(&ideal_labels, top, label_bottom, spacing, aligned);
        let gap_in_column = aligned
            && homo.zip(lumo).is_some_and(|((_, he), (_, le))| {
                let (h, l) = (y(he / unit), y(le / unit));
                if h - l < em * 2. {
                    return false;
                }
                let middle = (h + l) / 2.;
                // Leave room for the leaders of nearby orbital labels.
                let clearance = (gap_size + em) / 2. + em * 0.1;
                columns.first().is_none_or(|column| {
                    column
                        .groups
                        .iter()
                        .filter(|g| !g.labels.is_empty())
                        .all(|group| {
                            label_positions
                                .get(group.row)
                                .is_some_and(|row| (row - middle).abs() >= clearance)
                        })
                })
            });
        let bracket = if gap_in_column {
            axis + em * 0.95
        } else {
            axis + em + gap_width
        };
        let mut width = bracket + if aligned { em * 0.55 } else { em };
        for ((c, source), picture_count) in columns.iter_mut().zip(&mo.columns).zip(picture_counts)
        {
            let mut slot_bottoms = Vec::<f32>::new();
            for group in &mut c.groups {
                // shared_rows assigns each group's index into label_positions.
                #[allow(clippy::indexing_slicing)]
                let label_y = label_positions[group.row];
                group.label_y = label_y;
                group.bar_ys = group
                    .energies(source)
                    .iter()
                    .map(|energy| y(energy / unit))
                    .collect();
                if aligned {
                    continue;
                }
                // Nearby bars and their electron arrows share the y scale.
                // Stagger them horizontally wherever their ink would overlap.
                let top_bar = group.bar_y(*group.levels.end());
                let bottom_bar = group.bar_y(*group.levels.start());
                let count = level_count(&group.levels);
                let first = (0..slot_bottoms.len())
                    .find(|&start| {
                        slot_bottoms
                            .iter()
                            .skip(start)
                            .take(count)
                            .all(|bottom| top_bar - bottom >= em * LEGACY_SLOT_CLEARANCE_EM)
                    })
                    .unwrap_or(slot_bottoms.len());
                slot_bottoms.resize(slot_bottoms.len().max(first + count), bottom_bar);
                for bottom in slot_bottoms.iter_mut().skip(first).take(count) {
                    *bottom = bottom_bar;
                }
                group.first_slot = first;
            }
            let slots = if aligned {
                let mut previous: Option<f32> = None;
                for group in &mut c.groups {
                    let top = group.bar_y(*group.levels.end());
                    let bottom = group.bar_y(*group.levels.start());
                    group.above = previous.map_or(f32::INFINITY, |last| (top - last).max(0.));
                    previous = Some(bottom);
                }
                previous = None;
                for group in c.groups.iter_mut().rev() {
                    let top = group.bar_y(*group.levels.end());
                    let bottom = group.bar_y(*group.levels.start());
                    group.below = previous.map_or(f32::INFINITY, |next| (next - bottom).max(0.));
                    previous = Some(top);
                }
                let max_fold = c
                    .groups
                    .iter()
                    .map(|group| level_count(&group.levels))
                    .max()
                    .unwrap_or(1);
                match max_fold {
                    0 | 1 => {
                        c.bar_width = em * 4.25;
                        c.bar_gap = em * 0.22;
                    }
                    2 => {
                        c.bar_width = em * 2.30;
                        c.bar_gap = em * 1.00;
                    }
                    _ => {
                        c.bar_width = em * 2.00;
                        c.bar_gap = em * 0.95;
                    }
                }
                max_fold as f32
            } else {
                slot_bottoms.len().max(1) as f32
            };
            c.bar_space = c.bar_width * slots + c.bar_gap * (slots - 1.);
            c.degenerate_space = if aligned { c.bar_space } else { 0. };
            if grouped {
                let clustered = cluster_levels(c, source, &mo.pictures, em, height);
                c.bar_space = c.bar_space.max(clustered);
                let mut side_labels: Vec<_> = c
                    .groups
                    .iter_mut()
                    .filter_map(|group| {
                        if group.cluster_label_y.is_some() {
                            return None;
                        }
                        let index = group.labels.first()?.0;
                        Some((group.bar_y(index), &mut group.label_y))
                    })
                    .collect();
                let ideal: Vec<_> = side_labels.iter().map(|(y, _)| *y).collect();
                let positions = position_labels(&ideal, top, label_bottom, spacing, true);
                for ((_, row), y) in side_labels.iter_mut().zip(positions) {
                    **row = y;
                }
            }
            if aligned {
                spread_crowded_arrows(c, source, em);
            }
            c.left = width;
            width += c.bar_space + c.label_space + em * if aligned { 2.4 } else { 1.9 };
            if picture_count > 0 {
                // Each spin's pictures occupy the lane after its labels.
                c.picture_x = width + picture_side / 2.;
                width += picture_side + em;
            }
        }

        let mut labels = vec![];
        let mut label = |text: String, x, y, size, orbital, upright_axis| {
            let index = labels.len();
            labels.push(Label {
                width: text
                    .lines()
                    .map(|line| width_of(line, size))
                    .fold(0., f32::max),
                text,
                left: Point::new(x, y),
                size,
                orbital,
                upright_axis,
            });
            index
        };
        if aligned {
            label(
                "Energy (eV)".into(),
                em * 0.75,
                (top + bottom) / 2.,
                tick_size,
                None,
                true,
            );
        } else {
            label(
                "eV".into(),
                axis - width_of("eV", tick_size) / 2.,
                em,
                tick_size,
                None,
                false,
            );
        }
        let mut lines = vec![];
        let mut start = top - em * 0.5;
        if let Some(broken) = broken {
            for gap in broken.breaks.iter().rev() {
                let centre = (y(gap.lo) + y(gap.hi)) / 2.;
                lines.push(vec![
                    Point::new(axis, start),
                    Point::new(axis, centre - em * 0.55),
                ]);
                for slash in [centre - em * 0.18, centre + em * 0.18] {
                    lines.push(vec![
                        Point::new(axis - em * 0.32, slash + em * 0.18),
                        Point::new(axis + em * 0.32, slash - em * 0.18),
                    ]);
                }
                start = centre + em * 0.55;
            }
        }
        lines.push(vec![
            Point::new(axis, start),
            Point::new(axis, bottom + em * 0.5),
        ]);
        for (&tick, text) in ticks.iter().zip(tick_labels) {
            let y = y(tick);
            lines.push(vec![Point::new(axis - em * 0.25, y), Point::new(axis, y)]);
            let x = axis - em * 0.45 - width_of(&text, tick_size);
            label(text, x, y, tick_size, None, false);
        }
        if aligned && broken.is_none() {
            for pair in ticks.windows(2) {
                let [a, b] = pair else { continue };
                let mid_y = y((a + b) / 2.);
                lines.push(vec![
                    Point::new(axis - em * 0.13, mid_y),
                    Point::new(axis, mid_y),
                ]);
            }
        }
        let mut gap_line = None;
        if let Some((h, l, text)) = gap
            && let Some((h, l)) = group_y(&columns, h).zip(group_y(&columns, l))
        {
            gap_line = Some(lines.len());
            lines.push(vec![
                Point::new(bracket + em * 0.3, h),
                Point::new(bracket, h),
                Point::new(bracket, l),
                Point::new(bracket + em * 0.3, l),
            ]);
            let x = if gap_in_column {
                bracket + em * 0.28
            } else {
                axis + em * 0.55
            };
            label(text, x, (h + l) / 2., gap_size, None, false);
        }

        let mut pictures = vec![];
        let mut label_leaders = vec![];
        let mut leader_dotted = vec![];
        let mut leader_levels = vec![];
        let step = picture_side + em * 0.25;
        for (c, source) in columns.iter().zip(&mo.columns) {
            let first = pictures.len();
            if !closed {
                let header = if c.beta { "β" } else { "α" };
                label(header.into(), c.left, em, em, None, false);
            }
            for g in &c.groups {
                let right = c.bars(g, em).last().map_or(c.left, |(_, _, right)| right);
                if let Some(y) = g.cluster_label_y
                    && let Some((index, left, right)) = c.bars(g, em).next()
                    && let Some(&energy) = source.energies_ev.get(index)
                {
                    // Keep each clustered bar's own name and energy.
                    let text = format!("{}\n{}", source.level(index), signed(energy));
                    let size = em * CLUSTER_LABEL_SIZE_EM;
                    let width = text
                        .lines()
                        .map(|line| width_of(line, size))
                        .fold(0., f32::max);
                    let x = (left + right - width) / 2.;
                    label(text, x, y, size, Some((c.index, index)), false);
                    continue;
                }
                let label_x = if g.labels.is_empty() {
                    right + em * 0.35
                } else if grouped {
                    let half_label = em * 0.6;
                    // Move the label past any bar whose ink or hit box reaches this row.
                    let clear_right = c
                        .groups
                        .iter()
                        .filter_map(|other| {
                            let (index, _, right) = c.bars(other, em).last()?;
                            let y = other.bar_y(index);
                            let (above, below) = other.hit_padding(em);
                            let arrow = other.arrow_half(em);
                            (y - above.max(arrow) < g.label_y + half_label
                                && g.label_y - half_label < y + below.max(arrow))
                            .then_some(right)
                        })
                        .fold(right, f32::max);
                    clear_right + em * 0.8
                } else {
                    c.left + c.bar_space + em * if aligned { 0.8 } else { 0.65 }
                };
                let mut label_end = label_x;
                let mut first_label = None;
                for (index, text) in &g.labels {
                    first_label.get_or_insert(label(
                        text.clone(),
                        label_end,
                        g.label_y,
                        em,
                        Some((c.index, *index)),
                        false,
                    ));
                    label_end += width_of(text, em) + em * if aligned { 0.99 } else { 0.35 };
                }
                if let Some(index) = g.labels.first().map(|&(index, _)| index) {
                    let bar_y = g.bar_y(index);
                    let same_y = (bar_y - g.label_y).abs() <= 0.5;
                    let nearby = aligned && label_x - right <= em * 0.85;
                    if !same_y || (!nearby && label_x - right > em * 0.7) {
                        let to = Point::new(label_x - em * 0.22, g.label_y);
                        let dotted = aligned && same_y && !nearby;
                        let gap = if dotted {
                            0.38
                        } else if aligned {
                            0.14
                        } else {
                            0.12 // Preserve the leader origin in saved legacy diagrams.
                        };
                        let from = Point::new(right + em * gap, bar_y);
                        let leader = if nearby {
                            vec![from, to]
                        } else {
                            route_label_leader(c, em, aligned, from, to, &label_leaders)
                        };
                        label_leaders.push(leader);
                        leader_dotted.push(dotted);
                        leader_levels.push((c.index, index));
                    }
                }
                let row_labels = first_label
                    .map(|first| first..first + g.labels.len())
                    .unwrap_or_default();
                for (index, p) in mo.pictures.iter().enumerate() {
                    let orbital = p.figure.orbital.index as usize;
                    if p.column == c.index && g.levels.contains(&orbital) {
                        pictures.push(PictureSlot {
                            index,
                            orbital: (c.index, orbital),
                            centre: Point::new(c.picture_x, g.bar_y(orbital)),
                            connector: Point::new(
                                label_end + em * 0.28,
                                if first_label.is_some() {
                                    g.label_y
                                } else {
                                    g.bar_y(orbital)
                                },
                            ),
                            label_width: label_end - label_x,
                            row_labels: row_labels.clone(),
                        });
                    }
                }
            }
            let count = pictures.len() - first;
            let mut previous = em * 0.5 + picture_side / 2. - step;
            for (i, picture) in pictures.iter_mut().skip(first).enumerate() {
                picture.centre.y = spaced(
                    picture.centre.y,
                    previous,
                    step,
                    height - em * 0.5 - picture_side / 2.,
                    count - 1 - i,
                );
                previous = picture.centre.y;
            }
        }

        Self {
            width,
            height,
            font,
            columns,
            labels,
            lines,
            label_leaders,
            leader_dotted,
            leader_levels,
            pictures,
            picture_side,
            closed,
            aligned,
            gap_line,
        }
    }

    fn x_scale(&self, g: &Graphic) -> f32 {
        g.axis_x.x.hypot(g.axis_x.y) / self.width
    }

    fn text_scale(&self, g: &Graphic) -> f32 {
        self.x_scale(g)
            .min(g.axis_y.x.hypot(g.axis_y.y) / self.height)
    }

    /// Local bar hit bounds for an index from `group.levels`.
    fn level_box(
        &self,
        column: &PlacedColumn,
        group: &Group,
        index: usize,
    ) -> (f32, f32, f32, f32) {
        let em = self.font.size();
        let (left, right) = column.bar_span(group, index - group.levels.start(), em);
        let y = group.bar_y(index);
        let (above, below) = if self.aligned {
            group.hit_padding(em)
        } else {
            // Two legacy bars can share a horizontal slot at this spacing.
            let pad = em * LEGACY_SLOT_CLEARANCE_EM / 2.;
            (pad, pad)
        };
        (left, right, y - above, y + below)
    }

    /// Fit an upright square in its local slot, including after an affine turn.
    fn picture_world_side(&self, g: &Graphic) -> f32 {
        let span = |axis: Point| f64::from(axis.x.abs()) + f64::from(axis.y.abs());
        let x = f64::from(self.width) * span(g.axis_y);
        let y = f64::from(self.height) * span(g.axis_x);
        (f64::from(self.picture_side) * f64::from(g.frame_determinant().abs()) / x.max(y)) as f32
    }

    fn world(&self, g: &Graphic, p: Point) -> Point {
        let (x, y) = (p.x / self.width, p.y / self.height);
        g.origin.offset(
            x * g.axis_x.x + y * g.axis_y.x,
            x * g.axis_x.y + y * g.axis_y.y,
        )
    }

    fn annotation(&self, g: &Graphic, label: &Label) -> Annotation {
        let angle = text_angle(g.axis_x, g.axis_y);
        let color =
            g.mo.as_deref()
                .and_then(|mo| mo.label_color)
                .unwrap_or(g.style.stroke);
        let mut a = Annotation {
            background: None,
            id: g.id,
            position: Point::default(),
            text: label.text.clone(),
            format: TextFormat {
                style: TextStyle {
                    size_pt: label.size * style::DEFAULT.points_per_world() * self.text_scale(g),
                    color,
                    ..self.font.clone()
                },
                ..TextFormat::default()
            },
            angle: if label.upright_axis {
                angle - 90.
            } else {
                angle
            },
        };
        let (w, h) = a.size();
        let left = self.world(g, label.left);
        if label.upright_axis {
            a.position = left.offset(-w / 2., -h / 2.);
            return a;
        }
        let centre = left.offset(w / 2., 0.).turned(left, angle);
        a.position = centre.offset(-w / 2., -h / 2.);
        if !self.closed && (label.orbital.is_some() || matches!(label.text.as_str(), "α" | "β")) {
            let width = label.width;
            let (lo, hi) = self.annotation_x_bounds(g, &a);
            let tolerance = self.font.size() * 1e-4;
            if lo < label.left.x - tolerance || hi > label.left.x + width + tolerance {
                // Readable text can follow axis_y after a reflection. Fit
                // the rendered box within this column's label slot.
                let fit = (width / (hi - lo)).min(1.);
                a.format.style.size_pt *= fit;
                let (w, h) = a.size();
                let centre = self.world(g, label.left.offset(width / 2., 0.));
                a.position = centre.offset(-w / 2., -h / 2.);
            }
        }
        a
    }

    fn annotation_x_bounds(&self, g: &Graphic, a: &Annotation) -> (f32, f32) {
        let det = g.frame_determinant();
        a.corners()
            .into_iter()
            .map(|p| g.world_to_local(p, det).x * self.width)
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            })
    }

    fn picture_connector(
        &self,
        g: &Graphic,
        slot: &PictureSlot,
        labels: &[Annotation],
        side: f32,
    ) -> Option<Vec<PathCommand>> {
        let mut detour = None;
        let start = if self.closed {
            let angle = text_angle(g.axis_x, g.axis_y).to_radians();
            let (sin, cos) = angle.sin_cos();
            let extension = slot.label_width * (self.text_scale(g) - self.x_scale(g));
            self.world(g, slot.connector)
                .offset(cos * extension, sin * extension)
        } else {
            let mut start = slot.connector;
            let row = self.labels.get(slot.row_labels.clone())?;
            let annotations = labels.get(slot.row_labels.clone())?;
            let label = row
                .iter()
                .position(|label| label.orbital == Some(slot.orbital))
                .or_else(|| row.len().checked_sub(1));
            if let Some(i) = label {
                let em = self.font.size();
                let (_, right) = self.annotation_x_bounds(g, annotations.get(i)?);
                start.x = right + em * 0.63;
                if let Some(next) = annotations.get(i + 1) {
                    // Step into the gap between the two labels, then go around
                    // the following label in diagram coordinates.
                    let (left, _) = self.annotation_x_bounds(g, next);
                    start.x = (right + left) / 2.;
                    let det = g.frame_determinant();
                    let (top, bottom) = next
                        .corners()
                        .into_iter()
                        .map(|p| g.world_to_local(p, det).y * self.height)
                        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), y| {
                            (lo.min(y), hi.max(y))
                        });
                    let above = top - em * 0.2;
                    let below = bottom + em * 0.2;
                    let y = if above >= 0.
                        && (below > self.height
                            || (above - slot.centre.y).abs() < (below - slot.centre.y).abs())
                    {
                        above
                    } else {
                        below
                    };
                    detour = Some([Point::new(start.x, y), Point::new(slot.connector.x, y)]);
                }
            }
            self.world(g, start)
        };
        let centre = self.world(g, slot.centre);
        let half = side / 2.;
        let span = g.axis_x.x.abs().max(g.axis_x.y.abs());
        let left = centre.offset(-g.axis_x.x / span * half, -g.axis_x.y / span * half);
        let forward = if self.closed {
            (left.x - start.x) * g.axis_x.x + (left.y - start.y) * g.axis_x.y > 0.
        } else {
            // The clear lane belongs to the local column, including when a
            // shear makes the picture's vertical displacement project onto x.
            let det = g.frame_determinant();
            g.world_to_local(left, det).x > g.world_to_local(start, det).x
        };
        forward.then(|| {
            let mut commands = vec![PathCommand::Move(start)];
            if let Some(bends) = detour {
                commands.extend(bends.map(|p| PathCommand::Line(self.world(g, p))));
            }
            commands.push(PathCommand::Line(left));
            commands
        })
    }

    /// The diagram's strokes and labels, each with the level it belongs to
    /// as `(column, index)`: a bar, its electrons, its labels and its leader.
    fn ink(&self, g: &Graphic, mo: &MoDiagram) -> Ink {
        let path = |points: &[Point]| {
            points
                .iter()
                .enumerate()
                .map(|(i, &p)| {
                    let p = self.world(g, p);
                    if i == 0 {
                        PathCommand::Move(p)
                    } else {
                        PathCommand::Line(p)
                    }
                })
                .collect::<Vec<_>>()
        };
        let em = self.font.size();
        let mut parts: Vec<_> = self
            .lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let weight = if self.aligned && self.gap_line == Some(index) {
                    0.65
                } else {
                    1.
                };
                (None, line_part(g, path(line), LinePattern::Solid, weight))
            })
            .chain(
                self.label_leaders
                    .iter()
                    .zip(&self.leader_dotted)
                    .zip(&self.leader_levels)
                    .map(|((leader, &dotted), &level)| {
                        let pattern = if dotted {
                            LinePattern::Dotted
                        } else {
                            LinePattern::Solid
                        };
                        (Some(level), line_part(g, path(leader), pattern, 0.55))
                    }),
            )
            .collect();
        for (c, column) in self.columns.iter().zip(&mo.columns) {
            for group in &c.groups {
                for (i, left, right) in c.bars(group, em) {
                    let y = group.bar_y(i);
                    let frontier = column.homo() == Some(i) || column.lumo() == Some(i);
                    let mut bar = line_part(
                        g,
                        path(&[Point::new(left, y), Point::new(right, y)]),
                        LinePattern::Solid,
                        if self.aligned {
                            if frontier { 1.30 } else { 0.95 }
                        } else {
                            1.
                        },
                    );
                    bar.style.flat_caps = true;
                    let level = Some((c.index, i));
                    parts.push((level, bar));
                    if let Some(n) = column.drawn_occupation(i) {
                        // Electrons overlay their energy bar, centred on it:
                        // a pair as ↿ on the left and ⇂ on the right (IUPAC
                        // single-barbed harpoons in aligned layouts; classic
                        // double-barbed ↑/↓ in legacy diagrams), or one
                        // electron at the centre with its column's spin.
                        let pair = self.closed && n >= 1.5;
                        let width = right - left;
                        let centre = left + width * group.arrow_x_frac(i);
                        let crowded = group.arrow_is_crowded(i);
                        let half = if self.aligned {
                            group.arrow_half_for(i, em)
                        } else {
                            em * 0.38
                        };
                        let apart = if self.aligned {
                            (em * if crowded { 0.135 } else { 0.145 }).min(width * 0.2)
                        } else {
                            width * 0.2
                        };
                        let arrows = if pair {
                            vec![(centre - apart, false), (centre + apart, true)]
                        } else {
                            vec![(centre, c.beta)]
                        };
                        for (x, down) in arrows {
                            let (tail, tip) = if down {
                                (y - half, y + half)
                            } else {
                                (y + half, y - half)
                            };
                            if self.aligned {
                                // Single-barbed harpoon: up-spin barb points left,
                                // down-spin barb points right, drawn as two clean
                                // segments to avoid acute miter spikes in export.
                                let head_len =
                                    (em * if crowded { 0.145 } else { 0.165 }).min(half * 0.55);
                                let head_w =
                                    (em * if crowded { 0.115 } else { 0.125 }).min(apart * 0.92);
                                let back = tip + head_len * if down { -1. } else { 1. };
                                let barb_x = x + head_w * if down { 1. } else { -1. };
                                for points in [
                                    vec![Point::new(x, tail), Point::new(x, tip)],
                                    vec![Point::new(barb_x, back), Point::new(x, tip)],
                                ] {
                                    parts.push((
                                        level,
                                        line_part(g, path(&points), LinePattern::Solid, 0.78),
                                    ));
                                }
                            } else {
                                let head = (width * 0.09).min(em * 0.2);
                                let back = tip + head * 1.4 * if down { -1. } else { 1. };
                                for points in [
                                    vec![Point::new(x, tail), Point::new(x, tip)],
                                    vec![
                                        Point::new(x - head, back),
                                        Point::new(x, tip),
                                        Point::new(x + head, back),
                                    ],
                                ] {
                                    parts.push((
                                        level,
                                        line_part(g, path(&points), LinePattern::Solid, 1.),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        (
            parts,
            self.labels
                .iter()
                .map(|label| (label.orbital, self.annotation(g, label)))
                .collect(),
        )
    }
}

/// A diagram level as `(column, index)`, or none for the axis, the gap and
/// the headers.
type Level = Option<(u8, usize)>;
type Ink = (Vec<(Level, Part)>, Vec<(Level, Annotation)>);

/// Keep each lead out of the orbital ink and the leads already drawn.
fn route_label_leader(
    column: &PlacedColumn,
    em: f32,
    aligned: bool,
    from: Point,
    to: Point,
    prior: &[Vec<Point>],
) -> Vec<Point> {
    use crate::atom_labels::segment_hits_rect;

    let clearance = em * 0.055;
    let mut first_turn_limit = to.x + clearance * 1.5;
    let mut blocked_rows = vec![];
    let mut bar_rects = vec![];
    for group in &column.groups {
        for (index, left, right) in column.bars(group, em) {
            let y = group.bar_y(index);
            if left > from.x {
                first_turn_limit = first_turn_limit.min(left - clearance);
                blocked_rows.push((y - em * 0.5, y + em * 0.5));
            } else if right > from.x && (y - from.y).abs() > 1e-3 {
                blocked_rows.push((y - em * 0.5, y + em * 0.5));
            }
            if right > from.x && (y - from.y).abs() > 1e-3 {
                bar_rects.push((
                    Point::new(left - clearance, y - em * 0.45),
                    Point::new(right + clearance, y + em * 0.45),
                ));
            }
        }
    }
    let mut rows: Vec<_> = [to.y, from.y]
        .into_iter()
        .chain(blocked_rows.iter().flat_map(|&(top, bottom)| [top, bottom]))
        .chain(
            prior
                .iter()
                .flatten()
                .flat_map(|p| [p.y - clearance * 2., p.y + clearance * 2.]),
        )
        .filter(|y| {
            !blocked_rows
                .iter()
                .any(|(top, bottom)| top < y && y < bottom)
        })
        .collect();
    rows.sort_by(|a, b| (a - to.y).abs().total_cmp(&(b - to.y).abs()));
    let avoids_leaders = |path: &[Point]| {
        path.windows(2).all(|pair| {
            let [a, b] = pair else { return true };
            prior.iter().all(|leader| {
                leader.windows(2).all(|pair| {
                    let [c, d] = pair else { return true };
                    let lo = Point::new(c.x.min(d.x), c.y.min(d.y)).offset(-clearance, -clearance);
                    let hi = Point::new(c.x.max(d.x), c.y.max(d.y)).offset(clearance, clearance);
                    !segment_hits_rect(*a, *b, lo, hi)
                })
            })
        })
    };
    let avoids_bars = |path: &[Point]| {
        path.windows(2).all(|pair| {
            let [a, b] = pair else { return true };
            bar_rects
                .iter()
                .all(|&(lo, hi)| !segment_hits_rect(*a, *b, lo, hi))
        })
    };
    if (to.y - from.y).abs() < 0.01 && blocked_rows.is_empty() && avoids_leaders(&[from, to]) {
        return vec![from, to];
    }
    // For aligned centred/indented bars with a vertical offset, prefer a crisp
    // steep chamfer + horizontal shelf (`\___`) that clears neighboring bars
    // and prior leaders instead of dropping a 90° line beside an arrow shaft.
    if aligned && (to.y - from.y).abs() > 0.5 && to.x - from.x > em * 0.45 {
        for &row in &rows {
            let chamfer_dx = (em * 0.28)
                .min((row - from.y).abs() * 0.55)
                .min((to.x - from.x) * 0.45);
            if chamfer_dx < em * 0.05 {
                continue;
            }
            let path = if (row - to.y).abs() < 1e-3 {
                vec![from, Point::new(from.x + chamfer_dx, row), to]
            } else {
                vec![
                    from,
                    Point::new(from.x + chamfer_dx, row),
                    Point::new(to.x - em * 0.15, row),
                    to,
                ]
            };
            if avoids_bars(&path) && avoids_leaders(&path) {
                return path;
            }
        }
    }
    let first_turns = [from.x, (from.x + first_turn_limit) / 2., first_turn_limit];
    let last_turns = [to.x - em * 0.2, to.x - em * 0.1, to.x + clearance * 1.5];
    for &row in &rows {
        for first in first_turns {
            for last in last_turns {
                let path = [
                    from,
                    Point::new(first, from.y),
                    Point::new(first, row),
                    Point::new(last, row),
                    Point::new(last, to.y),
                    to,
                ];
                if avoids_leaders(&path) {
                    let mut path = path.to_vec();
                    path.dedup();
                    return path;
                }
            }
        }
    }
    let clear = rows.first().copied().unwrap_or(to.y);
    vec![from, Point::new(from.x, clear), Point::new(to.x, clear), to]
}

fn line_part(g: &Graphic, commands: Vec<PathCommand>, pattern: LinePattern, weight: f32) -> Part {
    Part {
        commands,
        style: GraphicStyle {
            stroke: g.style.stroke,
            width_pt: g.style.width_pt * weight,
            pattern,
            flat_caps: g.style.flat_caps,
            ..GraphicStyle::default()
        },
        filled: false,
    }
}

fn shown_levels(c: &Column, below: u8, above: u8) -> Range<usize> {
    let Some(last) = c.energies_ev.len().checked_sub(1) else {
        return 0..0;
    };
    let (first, end) = c.occupied.map_or((0, 4.min(last)), |n| {
        (
            n.saturating_sub(1 + usize::from(below)).min(last),
            n.saturating_add(usize::from(above)).min(last),
        )
    });
    *c.group(first).start()..c.group(end).end() + 1
}

/// Find degeneracy within each column before aligning groups across columns.
fn shared_rows(
    mo: &MoDiagram,
    closed: bool,
    frontiers: [Option<Location>; 2],
) -> (Vec<Vec<Group>>, Vec<f64>) {
    let label_neighbors = match mo.layout {
        MoLayout::Legacy => closed,
        MoLayout::Aligned | MoLayout::Grouped => true,
        MoLayout::Frontier => false,
    };
    let mut groups = vec![];
    for (column, c) in mo.columns.iter().enumerate() {
        let shown = shown_levels(c, mo.below, mo.above);
        let mut end = shown.end;
        while end > shown.start {
            let levels = c.group(end - 1);
            end = *levels.start();
            let frontier = frontiers
                .into_iter()
                .flatten()
                .find_map(|(i, index)| (i == column && levels.contains(&index)).then_some(index));
            if let Some(group) = group(c, levels, frontier, label_neighbors, mo.layout.is_legacy())
            {
                groups.push((column, group, frontier.is_some()));
            }
        }
    }
    groups.sort_by(|a, b| b.1.energy.total_cmp(&a.1.energy));
    let mut groups = groups.into_iter().peekable();
    let mut columns: Vec<Vec<Group>> = mo.columns.iter().map(|_| vec![]).collect();
    let mut energies = vec![];
    while let Some((column, mut group, frontier)) = groups.next() {
        let Some(column_groups) = columns.get_mut(column) else {
            continue;
        };
        let row = energies.len();
        let mut energy = group.energy;
        group.row = row;
        column_groups.push(group);
        // A nonzero gap needs separate rows even if its endpoints are close.
        if let Some((other, mut next, _)) = groups.next_if(|(other, next, next_frontier)| {
            *other != column
                && energy - next.energy < DEGENERATE_EV
                && (!frontier || !*next_frontier || energy == next.energy)
        }) && let Some(column_groups) = columns.get_mut(other)
        {
            next.row = row;
            energy = next.energy;
            column_groups.push(next);
        }
        energies.push(energy);
    }
    (columns, energies)
}

fn group(
    c: &Column,
    levels: RangeInclusive<usize>,
    frontier: Option<usize>,
    label_neighbors: bool,
    legacy: bool,
) -> Option<Group> {
    let mut labelled: Vec<_> = [c.homo(), c.lumo()]
        .into_iter()
        .flatten()
        .filter(|i| levels.contains(i))
        .collect();
    // A group is named after its level nearest the gap.
    let nearest_gap = match c.homo() {
        Some(homo) if *levels.end() <= homo => *levels.end(),
        _ => *levels.start(),
    };
    let label_index = labelled.first().copied().unwrap_or(nearest_gap);
    let energy = *c.energies_ev.get(frontier.unwrap_or(label_index))?;
    if label_neighbors && labelled.is_empty() {
        labelled.push(label_index);
    }
    let count = level_count(&levels);
    let labels = labelled
        .into_iter()
        .enumerate()
        .filter_map(|(i, index)| {
            let unit = if legacy { " eV" } else { "" };
            let mut text = format!(
                "{}  {}{unit}",
                c.name(index),
                signed(*c.energies_ev.get(index)?)
            );
            if i == 0 && count > 1 {
                text.push_str(&format!(" · {count}-fold"));
            }
            Some((index, text))
        })
        .collect();
    Some(Group {
        levels,
        energy,
        row: 0,
        label_y: 0.,
        first_slot: 0,
        arrow_x_fracs: Vec::new(),
        arrow_crowded: Vec::new(),
        bar_ys: Vec::new(),
        above: f32::INFINITY,
        below: f32::INFINITY,
        cluster_label_y: None,
        labels,
    })
}

fn level_count(levels: &RangeInclusive<usize>) -> usize {
    levels.end() - levels.start() + 1
}

type Location = (usize, usize);

fn frontier(
    columns: &[Column],
    index: impl Fn(&Column) -> Option<usize>,
    order: impl Fn(&f64, &f64) -> std::cmp::Ordering,
) -> Option<(Location, f64)> {
    columns
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let level = index(c)?;
            Some(((i, level), *c.energies_ev.get(level)?))
        })
        .max_by(|a, b| order(&a.1, &b.1))
}

fn group_y(columns: &[PlacedColumn], (column, index): Location) -> Option<f32> {
    columns
        .get(column)?
        .groups
        .iter()
        .find(|g| g.levels.contains(&index))
        .map(|g| g.bar_y(index))
}

fn spaced(ideal: f32, previous: f32, spacing: f32, bottom: f32, remaining: usize) -> f32 {
    ideal
        .min(bottom - remaining as f32 * spacing)
        .max(previous + spacing)
}

fn position_labels(ideal: &[f32], top: f32, bottom: f32, spacing: f32, balance: bool) -> Vec<f32> {
    let gaps = ideal.len().saturating_sub(1);
    let mut placed: Vec<_> = ideal
        .iter()
        .enumerate()
        .scan(top - spacing, |previous, (row, &y)| {
            *previous = spaced(y, *previous, spacing, bottom, gaps - row);
            Some(*previous)
        })
        .collect();
    if balance {
        // Fan crowded labels around their bars using both directions.
        let mut next = bottom + spacing;
        for (row, (&ideal, y)) in ideal.iter().zip(&mut placed).enumerate().rev() {
            next = ideal.max(top + row as f32 * spacing).min(next - spacing);
            *y = (*y + next) / 2.;
        }
    }
    placed
}

fn axis_ticks(energies: impl Iterator<Item = f64>, aligned: bool) -> (Vec<f64>, f64) {
    let (lo, hi) = energies.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), e| {
        (lo.min(e), hi.max(e))
    });
    if lo > hi {
        return (vec![-2., -1., 0.], 1.);
    }
    let largest = lo.abs().max(hi.abs());
    let unit = if largest > 1e100 { largest } else { 1. };
    let (lo, hi) = (lo / unit, hi / unit);
    let target = ((hi - lo) / if aligned { 5. } else { 3. })
        .max(0.2)
        .max(lo.abs().max(hi.abs()) * f64::EPSILON * 4.);
    let (step, grid) = axis_step(target);
    let grid = if aligned { step } else { grid };
    let first = (lo / grid).floor() * grid;
    let count = (((hi - first) / step).ceil() as usize + 1).clamp(3, if aligned { 7 } else { 5 });
    ((0..count).map(|i| first + i as f64 * step).collect(), unit)
}

fn axis_step(target: f64) -> (f64, f64) {
    let magnitude = 10f64.powf(target.log10().floor());
    let step = [1., 2., 2.5, 4., 5., 10.]
        .into_iter()
        .map(|n| n * magnitude)
        .find(|&n| n >= target)
        .unwrap_or(10. * magnitude);
    let grid = if step == 4. * magnitude {
        step / 2.
    } else {
        step
    };
    (step, grid)
}

fn signed(value: f64) -> String {
    // No "−0.00" for a value that rounds to zero.
    let value = if value.abs() < 0.005 { 0. } else { value };
    if value.abs() >= 1e8 {
        format!("{value:.2e}")
    } else {
        format!("{value:.2}")
    }
    .replace('-', "−")
}

fn tick_text(value: f64) -> String {
    let text = signed(value);
    if text.contains('e') {
        text
    } else {
        text.trim_end_matches('0').trim_end_matches('.').into()
    }
}

#[cfg(test)]
mod tests;
