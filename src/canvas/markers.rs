//! Selection decorations in world coordinates, retained with the current scene.
use super::{Camera, Document, Point, Rectangle, World, layered};
use crate::canvas::overlay::{ACCENT, KEY};
use iced::widget::canvas::{Path, Stroke};
use iced::{Color, Size};
use std::collections::{HashMap, HashSet};

const OUTLINE: Color = Color::from_rgb8(20, 130, 112);

fn outlined_groups<'a>(doc: &'a Document, ids: &[u64]) -> Vec<&'a reshiki::grouping::Group> {
    let outer = doc.outer_selected_groups(ids);
    doc.groups
        .iter()
        .filter(|group| outer.contains(&group.id))
        .collect()
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Markers {
    multiple: bool,
    bonds: Vec<(World, World)>,
    /// Bonds wholly inside the designated key object, stroked in [`KEY`].
    key_bonds: Vec<(World, World)>,
    atoms: Vec<(u64, World)>,
    /// The designated key object's selected ids: their atom markers are
    /// stroked and tinted in [`KEY`] instead of the teal [`ACCENT`].
    key: HashSet<u64>,
    /// The extents of the key object's non-chemical pieces — standalone
    /// arrows and graphics — outlined and tinted in [`KEY`], the graphic
    /// counterpart of the key atom markers and [`Markers::key_bonds`].
    key_artwork: Vec<(World, World)>,
    /// Each selected caption's turned box, clipped when owned by a table cell.
    captions: Vec<CaptionOutline>,
    artwork: Vec<(World, World)>,
}

/// A selected caption's turned box, clipped when owned by a table cell.
/// The annotation id rides along so the draw loop can stroke a keyed text
/// object in [`KEY`] instead of [`OUTLINE`], and the badge anchor can fold
/// a standalone text key's extents in.
#[derive(Debug, PartialEq)]
enum CaptionOutline {
    Box(u64, [World; 4]),
    Cell(u64, Vec<World>),
}

impl CaptionOutline {
    fn id(&self) -> u64 {
        match self {
            Self::Box(id, _) | Self::Cell(id, _) => *id,
        }
    }

    fn points(&self) -> &[World] {
        match self {
            Self::Box(_, points) => points,
            Self::Cell(_, points) => points,
        }
    }
}

impl Markers {
    pub fn has_atom_markers(&self) -> bool {
        !self.atoms.is_empty()
    }

    /// In a multi-selection, outline each selected group and standalone arrow or graphic.
    /// The extents stay in drawing coordinates so the layer can pan or drag as a unit.
    /// The designated key object's own standalone artwork is skipped: its
    /// [`Markers::key_artwork`] carries the key color instead of the teal
    /// outline.
    pub fn object_outlines_with_key(doc: &Document, ids: &[u64], key: &[u64]) -> Self {
        if ids.len() < 2 {
            return Self::default();
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        let key: HashSet<_> = key
            .iter()
            .copied()
            .filter(|id| selected.contains(id))
            .collect();
        let groups = outlined_groups(doc, ids);
        let grouped: HashSet<_> = groups
            .iter()
            .flat_map(|group| group.members.iter().copied())
            .collect();
        // A selected group counts once, even though its members all have selected IDs.
        if groups.len() + selected.difference(&grouped).take(2).count() < 2 {
            return Self::default();
        }
        let group_bounds = if groups.is_empty() {
            Vec::new()
        } else {
            let members: Vec<_> = groups
                .into_iter()
                .map(|group| group.members.clone())
                .collect();
            reshiki::scene::drawing_selections_bounds(doc, &members, None)
        };
        let outlined = |id| selected.contains(&id) && !grouped.contains(&id) && !key.contains(&id);
        let text = doc.drawing_style.text_style();
        let artwork = doc
            .arrows
            .iter()
            .filter(|a| outlined(a.id))
            .map(|a| a.bounds())
            .chain(
                doc.graphics
                    .iter()
                    .filter(|g| outlined(g.id))
                    .map(|g| g.bounds_with_text_style(&text)),
            )
            .chain(group_bounds.into_iter().flatten())
            .collect();
        Self {
            artwork,
            ..Default::default()
        }
    }

    pub fn has_object_outlines(&self) -> bool {
        !self.artwork.is_empty()
    }

    /// [`Markers::object_outlines_with_key`] with no designated key.
    #[cfg(test)]
    pub fn object_outlines(doc: &Document, ids: &[u64]) -> Self {
        Self::object_outlines_with_key(doc, ids, &[])
    }

    pub fn text_hover(
        doc: &Document,
        id: u64,
        frame: &mut layered::Frame<'_>,
        camera: Camera,
        bounds: Rectangle,
    ) {
        let Some((lo, hi)) = doc
            .annotations
            .iter()
            .find(|a| a.id == id)
            .and_then(reshiki::atom_text::text_ink_bounds)
        else {
            return;
        };
        let scale = camera.zoom.clamp(0.15, 1.);
        let lo = camera.screen(lo, bounds) - iced::Vector::new(3. * scale, 3. * scale);
        let hi = camera.screen(hi, bounds) + iced::Vector::new(3. * scale, 3. * scale);
        let path = Path::rectangle(lo, Size::new(hi.x - lo.x, hi.y - lo.y));
        // Match the ordinary atom-hover outline, including its zoom behavior.
        frame.stroke(
            &path,
            Stroke::default()
                .with_width(1.4 * scale.sqrt())
                .with_color(ACCENT),
        );
    }

    pub fn new(doc: &Document, ids: &[u64]) -> Self {
        Self::build(doc, ids, true, &[])
    }

    /// [`Markers::new`], with the designated key object's ids drawn in [`KEY`]
    /// rather than the teal selection color.
    pub fn with_key(doc: &Document, ids: &[u64], key: &[u64]) -> Self {
        Self::build(doc, ids, true, key)
    }

    pub fn hover(doc: &Document, ids: &[u64]) -> Self {
        // A single hover paints only an atom. It needs neither the drawing's
        // bond list nor an index of all the other atoms.
        if let [id] = ids {
            let mut markers = Self::default();
            if let Some(atom) = doc.atom(*id)
                && doc.atom_drawn(*id)
            {
                markers.atoms.push((*id, atom.position));
            }
            return markers;
        }
        Self::build(doc, ids, false, &[])
    }

    fn build(doc: &Document, ids: &[u64], captions: bool, key: &[u64]) -> Self {
        if ids.is_empty() {
            return Self::default();
        }
        let selected: HashSet<_> = ids.iter().copied().collect();
        let key: HashSet<_> = key
            .iter()
            .copied()
            .filter(|id| selected.contains(id))
            .collect();
        let grouped: HashSet<_> = if captions && !doc.annotations.is_empty() {
            outlined_groups(doc, ids)
                .into_iter()
                .flat_map(|group| group.members.iter().copied())
                .collect()
        } else {
            HashSet::new()
        };
        let included = |id| selected.contains(&id) && !grouped.contains(&id);
        let cells = captions
            .then(|| reshiki::scene::table::Layout::selected_annotations(doc, included))
            .flatten();
        let atoms: HashMap<_, _> = doc.atoms.iter().map(|atom| (atom.id, atom)).collect();
        let hidden: HashSet<_> = doc
            .abbreviations
            .iter()
            .flat_map(|group| group.members.iter().filter(|id| **id != group.anchor))
            .copied()
            .collect();
        let hidden_models = (ids.len() > 1).then(|| reshiki::models3d::hidden_atom_ids(doc));
        let in_model = |id: u64| {
            hidden_models.as_ref().map_or_else(
                || reshiki::models3d::hides(doc, id),
                |hidden| hidden.contains(&id),
            )
        };
        let mut bonds = Vec::new();
        let mut key_bonds = Vec::new();
        let grouped = reshiki::scene::contact_starts(doc);
        for (index, bond) in doc.bonds.iter().enumerate().filter(|(_, bond)| {
            selected.contains(&bond.a)
                && selected.contains(&bond.b)
                && doc.bond_visible(bond.a, bond.b)
                && !in_model(bond.a)
                && !in_model(bond.b)
        }) {
            let Some((from, to)) = atoms
                .get(&doc.abbreviation_endpoint(bond.a, bond.b))
                .zip(atoms.get(&doc.abbreviation_endpoint(bond.b, bond.a)))
            else {
                continue;
            };
            let start = grouped.get(&index);
            let ends = (start.copied().unwrap_or(from.position), to.position);
            let bands = if key.contains(&bond.a) && key.contains(&bond.b) {
                &mut key_bonds
            } else {
                &mut bonds
            };
            // The five contacts of a grouped ring share one painted line.
            if start.is_none() || !bands.contains(&ends) {
                bands.push(ends);
            }
        }
        // A key that is a standalone arrow or graphic has no atom markers: its
        // extents carry the key treatment instead.
        let text = doc.drawing_style.text_style();
        let key_artwork: Vec<_> = doc
            .arrows
            .iter()
            .filter(|a| key.contains(&a.id))
            .map(|a| a.bounds())
            .chain(
                doc.graphics
                    .iter()
                    .filter(|g| key.contains(&g.id))
                    .map(|g| g.bounds_with_text_style(&text)),
            )
            .collect();
        Self {
            multiple: ids.len() > 1,
            bonds,
            key_bonds,
            key_artwork,
            key,
            // Preserve selection order, including its behavior for repeated IDs.
            atoms: ids
                .iter()
                .filter(|id| !hidden.contains(id) && !in_model(**id))
                .filter_map(|id| atoms.get(id).map(|atom| (*id, atom.position)))
                .collect(),
            captions: doc
                .annotations
                .iter()
                .filter(|caption| captions && included(caption.id))
                .map(|caption| {
                    cells
                        .as_ref()
                        .and_then(|cells| cells.annotation_polygon(caption))
                        .map(|polygon| CaptionOutline::Cell(caption.id, polygon))
                        .unwrap_or_else(|| CaptionOutline::Box(caption.id, caption.corners()))
                })
                .filter(|caption| !caption.points().is_empty())
                .collect(),
            artwork: Vec::new(),
        }
    }

    pub fn draw(
        &self,
        frame: &mut layered::Frame<'_>,
        camera: Camera,
        bounds: Rectangle,
        selected: bool,
    ) {
        self.draw_with_nmr(frame, camera, bounds, selected, &[]);
    }

    /// Resolve selection coverage before painting document ink. Retained and
    /// freshly tessellated selections must blend identically where bonds overlap.
    pub fn draw_selection(
        &self,
        frame: &mut layered::Frame<'_>,
        camera: Camera,
        bounds: Rectangle,
        nmr_ids: &[u64],
    ) {
        if self.has_selection_ink() {
            self.draw_with_nmr(frame, camera, bounds, true, nmr_ids);
            frame.split();
        }
    }

    /// Whether this markers set paints selection ink at all. Key artwork
    /// alone counts: a graphics-only selection has no atom markers, bonds or
    /// captions, and its key graphic would otherwise render as if de-selected
    /// instead of carrying the [`KEY`] treatment and badge.
    pub(super) fn has_selection_ink(&self) -> bool {
        !self.bonds.is_empty()
            || !self.atoms.is_empty()
            || !self.captions.is_empty()
            || !self.artwork.is_empty()
            || !self.key_artwork.is_empty()
    }

    /// Only selected, supported NMR owners use the filled assignment halo.
    /// Ordinary selection and hover retain their existing outlined markers.
    /// `nmr_ids` is the sorted supported-owner slice from the NMR context.
    pub fn draw_with_nmr(
        &self,
        frame: &mut layered::Frame<'_>,
        camera: Camera,
        bounds: Rectangle,
        selected: bool,
        nmr_ids: &[u64],
    ) {
        let visible = |a: Point, b: Point, margin: f32| {
            Rectangle {
                x: a.x.min(b.x) - margin,
                y: a.y.min(b.y) - margin,
                width: (a.x - b.x).abs() + margin * 2.,
                height: (a.y - b.y).abs() + margin * 2.,
            }
            .intersects(&Rectangle::with_size(bounds.size()))
        };
        // Keep the existing page-fit policy: the selection box remains visible.
        if !(selected && self.multiple && camera.zoom < 0.12) {
            let scale = camera.zoom.clamp(0.15, 1.);
            for &(a, b) in &self.bonds {
                let a = camera.screen(a, bounds);
                let b = camera.screen(b, bounds);
                if visible(a, b, 3.5 * scale + 2.) {
                    frame.stroke(
                        &Path::line(a, b),
                        Stroke::default()
                            .with_width(7. * scale)
                            .with_color(Color { a: 0.16, ..ACCENT }),
                    );
                }
            }
            for &(a, b) in &self.key_bonds {
                let a = camera.screen(a, bounds);
                let b = camera.screen(b, bounds);
                if visible(a, b, 3.5 * scale + 2.) {
                    frame.stroke(
                        &Path::line(a, b),
                        Stroke::default()
                            .with_width(7. * scale)
                            .with_color(Color { a: 0.16, ..KEY }),
                    );
                }
            }
            for &(id, atom) in &self.atoms {
                let center = camera.screen(atom, bounds);
                if !visible(center, center, 8. * scale + 3.) {
                    continue;
                }
                let circle = Path::circle(center, 8. * scale);
                let nmr_owner = nmr_ids.binary_search(&id).is_ok();
                let key_atom = self.key.contains(&id);
                if selected {
                    let fill = if nmr_owner {
                        // A display tint keeps this soft halo visibly teal;
                        // low-alpha ink becomes nearly gray under linear-light
                        // compositing. The frame adapts it to the page once.
                        Color::from_rgb8(208, 241, 235)
                    } else if key_atom {
                        Color { a: 0.12, ..KEY }
                    } else {
                        Color { a: 0.12, ..ACCENT }
                    };
                    frame.fill(&circle, fill);
                }
                if !selected || !nmr_owner {
                    frame.stroke(
                        &circle,
                        Stroke::default()
                            .with_width((if selected { 1.8 } else { 1.4 }) * scale.sqrt())
                            .with_color(if key_atom { KEY } else { ACCENT }),
                    );
                }
            }
        }
        if selected {
            if !self.key.is_empty() {
                self.draw_key_badge(frame, camera, bounds);
            }
            const PAD: f32 = 3.;
            for &(lo, hi) in &self.artwork {
                let lo = camera.screen(lo, bounds);
                let hi = camera.screen(hi, bounds);
                if visible(lo, hi, PAD + 1.) {
                    let path = Path::rectangle(
                        Point::new(lo.x - PAD, lo.y - PAD),
                        Size::new(hi.x - lo.x + 2. * PAD, hi.y - lo.y + 2. * PAD),
                    );
                    frame.stroke(&path, Stroke::default().with_width(1.).with_color(OUTLINE));
                }
            }
            // The key graphic's soft fill sits below the drawing ink, like an
            // atom halo; its stroke matches the key atom markers' prominence.
            if !self.key_artwork.is_empty() {
                let scale = camera.zoom.clamp(0.15, 1.);
                for &(lo, hi) in &self.key_artwork {
                    let lo = camera.screen(lo, bounds);
                    let hi = camera.screen(hi, bounds);
                    if visible(lo, hi, PAD + 1.) {
                        let path = Path::rectangle(
                            Point::new(lo.x - PAD, lo.y - PAD),
                            Size::new(hi.x - lo.x + 2. * PAD, hi.y - lo.y + 2. * PAD),
                        );
                        frame.fill(&path, Color { a: 0.12, ..KEY });
                        frame.stroke(
                            &path,
                            Stroke::default()
                                .with_width(1.8 * scale.sqrt())
                                .with_color(KEY),
                        );
                    }
                }
            }
            for caption in &self.captions {
                let mut points = caption.points().iter().map(|p| camera.screen(*p, bounds));
                let Some(first) = points.next() else {
                    continue;
                };
                let (lo, hi) = points.clone().fold((first, first), |(lo, hi), p| {
                    (
                        Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                        Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                    )
                });
                if visible(lo, hi, 2.) {
                    let outline = Path::new(|path| {
                        path.move_to(first);
                        for p in points {
                            path.line_to(p);
                        }
                        path.close();
                    });
                    // A keyed text object carries the key color so users can
                    // see which text controls the alignment.
                    let color = if self.key.contains(&caption.id()) {
                        KEY
                    } else {
                        OUTLINE
                    };
                    frame.stroke(&outline, Stroke::default().with_color(color));
                }
            }
        }
    }

    /// The union of the key object's screen-space extents: its keyed atom
    /// markers, its [`Markers::key_artwork`] and its keyed caption outlines.
    /// A standalone text key has no atoms or artwork, so its caption extents
    /// anchor the badge instead.
    fn key_bounds(&self, camera: Camera, bounds: Rectangle) -> Option<(Point, Point)> {
        let merge = |box_: Option<(Point, Point)>, lo: Point, hi: Point| {
            Some(match box_ {
                Some((outer_lo, outer_hi)) => (
                    Point::new(outer_lo.x.min(lo.x), outer_lo.y.min(lo.y)),
                    Point::new(outer_hi.x.max(hi.x), outer_hi.y.max(hi.y)),
                ),
                None => (lo, hi),
            })
        };
        let mut box_: Option<(Point, Point)> = None;
        for &(id, atom) in &self.atoms {
            if self.key.contains(&id) {
                let point = camera.screen(atom, bounds);
                box_ = merge(box_, point, point);
            }
        }
        // A graphic or arrow key has no atoms: its outlined extents anchor
        // the badge instead.
        for &(lo, hi) in &self.key_artwork {
            let lo = camera.screen(lo, bounds);
            let hi = camera.screen(hi, bounds);
            box_ = merge(box_, lo, hi);
        }
        // A standalone text key has neither: its caption outline anchors the
        // badge instead.
        for caption in &self.captions {
            if !self.key.contains(&caption.id()) {
                continue;
            }
            let mut points = caption.points().iter().map(|p| camera.screen(*p, bounds));
            let Some(first) = points.next() else {
                continue;
            };
            let (lo, hi) = points.fold((first, first), |(lo, hi), p| {
                (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            });
            box_ = merge(box_, lo, hi);
        }
        box_
    }

    /// A small key glyph just outside the key object's upper-left corner, so
    /// the designated object stays identifiable without obscuring the drawing.
    fn draw_key_badge(&self, frame: &mut layered::Frame<'_>, camera: Camera, bounds: Rectangle) {
        let Some((lo, _)) = self.key_bounds(camera, bounds) else {
            return;
        };
        let scale = camera.zoom.clamp(0.15, 1.);
        let radius = 3. * scale.sqrt();
        let center = Point::new(lo.x - radius - 4., lo.y - radius - 4.);
        let stroke = Stroke::default()
            .with_width(1.4 * scale.sqrt())
            .with_color(KEY);
        // The bow, the shaft and one tooth: a key silhouette in about 10 px.
        frame.stroke(&Path::circle(center, radius), stroke);
        let shaft = Path::line(
            Point::new(center.x + radius, center.y),
            Point::new(center.x + radius + 5. * scale, center.y),
        );
        frame.stroke(&shaft, stroke);
        let tooth_x = center.x + radius + 3. * scale;
        let tooth = Path::line(
            Point::new(tooth_x, center.y),
            Point::new(tooth_x, center.y + 2.5 * scale),
        );
        frame.stroke(&tooth, stroke);
    }
}

#[cfg(test)]
mod tests;
