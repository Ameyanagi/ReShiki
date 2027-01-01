//! Keep the stationary drawing while a handle, member or attachment changes shape.
use super::*;

/// Paint the complete attachment at the pointer position. Reconcile its links
/// against the full draft first, including both ends of pair anchors and leaders.
pub(in crate::canvas) struct EditPlan {
    part: Document,
    plots: Option<plots::SourcePlots>,
    remainder: Rc<ScenePart>,
    /// Within a nearby figure the edited member can often move clear of its peers.
    member_plan: Option<Box<EditPlan>>,
    peers_clear: std::cell::Cell<Option<(f32, bool)>>,
    margin: f32,
    /// Single group members can leave their group without changing their ink.
    member: Option<Footprint>,
    /// Tests check that the stationary paint came from the resting scene.
    #[cfg(test)]
    pub(super) retained: bool,
}

/// The drawing's cached resting scene, read only when a plan needs its
/// stationary paint.
type Resting<'a> = Option<&'a mut dyn FnMut() -> Rc<[Primitive]>>;

impl EditPlan {
    #[cfg(test)]
    pub(in crate::canvas) fn new(base: &Document, id: u64) -> Option<Self> {
        Self::single(base, base, id, None)
    }

    /// Plan an edit taking the stationary paint from `resting`, the
    /// complete scene of `base`, instead of painting the remainder again.
    pub(in crate::canvas) fn with_resting(
        base: &Document,
        id: u64,
        mut resting: impl FnMut() -> Rc<[Primitive]>,
    ) -> Option<Self> {
        Self::single(base, base, id, Some(&mut resting))
    }

    fn single(drawing: &Document, base: &Document, id: u64, resting: Resting) -> Option<Self> {
        if !can_split_artwork(base) || base.object_ids().nth(1).is_none() {
            return None;
        }
        let ids = attached_ink(base, [id]);
        let plots = base
            .atom(id)
            .and_then(|_| plots::SourcePlots::new(drawing, &ids));
        // A simple atom move already has a molecular component cache.
        if plots.is_none()
            && base.atom(id).is_some()
            && !base.groups.iter().any(|g| g.members.contains(&id))
            && base.atoms.iter().filter(|a| ids.contains(&a.id)).count() == ids.len()
        {
            return None;
        }
        Self::from_ids(drawing, base, id, ids, plots, resting)
    }

    fn for_groups(base: &Document, id: u64, groups: &[usize]) -> Option<Self> {
        if groups.is_empty() {
            return None;
        }
        let mut seeds = vec![id];
        for &i in groups {
            seeds.extend(&base.groups.get(i)?.members);
        }
        let mut plan = Self::from_ids(base, base, id, attached_ink(base, seeds), None, None)?;
        if base.atom(id).is_none() {
            plan.member_plan = Self::single(base, &plan.part, id, None).map(Box::new);
        }
        Some(plan)
    }

    fn from_ids(
        drawing: &Document,
        base: &Document,
        id: u64,
        ids: HashSet<u64>,
        plots: Option<plots::SourcePlots>,
        resting: Resting,
    ) -> Option<Self> {
        let selected = |id: u64| ids.contains(&id);
        let kept: Vec<_> = base.object_ids().filter(|&id| !selected(id)).collect();
        if kept.is_empty() {
            return None;
        }
        // A logical group has no paint. A group owning a panel, cycle or
        // table can determine the frame or clip of its contents.
        let mut source = Cow::Borrowed(base);
        let cuts_group = |g: &reshiki::grouping::Group| {
            g.members.iter().any(|&id| selected(id)) && g.members.iter().any(|&id| !selected(id))
        };
        if base.groups.iter().any(cuts_group) {
            if base.groups.iter().filter(|g| cuts_group(g)).any(|group| {
                base.graphics.iter().any(|g| {
                    (g.table.is_some() || g.panel.is_some() || g.cycle.is_some())
                        && group.members.contains(&g.id)
                })
            }) {
                return None;
            }
            source.to_mut().groups.retain(|g| !cuts_group(g));
        }
        let ids: Vec<_> = ids.into_iter().collect();
        // The rigid plan already checks model links, plot sources, table
        // membership, cycles and leaders at the boundary of a selected band.
        let usage = if plots.is_some() {
            PartUse::PlotSource
        } else {
            PartUse::Edit
        };
        let part = independent_part(&source, &ids, usage)?;
        if part.graphics.iter().any(|g| {
            g.table.is_some()
                || g.panel.is_some()
                || g.piece.is_some()
                || g.mo.is_some()
                || g.energy_profile.is_some()
        }) {
            return None;
        }
        let rest = reshiki::editing::drag_selection(&source, &kept)?;
        let margin = label_margin(drawing);
        let retained =
            resting.and_then(|scene| resting_remainder(drawing, &part, &rest, &scene(), margin));
        #[cfg(test)]
        let from_resting = retained.is_some();
        let remainder = match retained {
            Some(remainder) => remainder,
            None => {
                let ink = scene::drag_component(drawing, &rest)?;
                let layout = edit_bounds(&rest, &ink);
                ScenePart {
                    scene: ink.into(),
                    geometry: Default::default(),
                    markers: Rc::default(),
                    layout,
                    index: None,
                }
                .indexed()
            }
        };
        let member = if ids.len() == 1
            && base.groups.iter().any(|group| group.members.contains(&id))
            && (!part.graphics.is_empty() || !part.annotations.is_empty())
        {
            Footprint::new(edit_bounds(&part, &scene::drag_component(drawing, &part)?))
        } else {
            None
        };
        Some(Self {
            part,
            plots,
            remainder: Rc::new(remainder),
            member,
            member_plan: None,
            peers_clear: Default::default(),
            margin,
            #[cfg(test)]
            retained: from_resting,
        })
    }

    pub(in crate::canvas::paper) fn at(
        &self,
        base: &Document,
        draft: &Document,
        camera: Camera,
    ) -> Option<Fragment> {
        let margin = 3. / camera.zoom + self.margin;
        let member = self.member_plan.as_deref();
        // The group can absorb contact with its own peers. Contact with the
        // outer stationary drawing rules out both paint bands.
        let candidates = member
            .map(|inner| (inner, Some(&inner.remainder)))
            .into_iter()
            .chain([(self, None)]);
        for (plan, peers) in candidates {
            let Some(mut part) = plan.edited_part(base, draft) else {
                continue;
            };
            let mut ink = None;
            let painted_bounds;
            let (footprint, delta) = if let Some((bounds, delta)) = plan
                .member
                .as_ref()
                .and_then(|bounds| Some((bounds, member_delta(&plan.part, &mut part)?)))
            {
                (Some(bounds), delta)
            } else {
                let scene = scene::drag_component(draft, &part)?;
                painted_bounds = Footprint::new(edit_bounds(&part, &scene));
                ink = Some(scene);
                (painted_bounds.as_ref(), World::default())
            };
            if let Some(bounds) = footprint {
                if !bounds.clear_of(&self.remainder, delta, margin) {
                    return None;
                }
                if peers.is_some_and(|rest| !bounds.clear_of(rest, delta, margin)) {
                    continue;
                }
            }
            return Some(Fragment {
                remainder: self.remainder.clone(),
                peers: peers.cloned(),
                after: None,
                scene: ink.or_else(|| scene::drag_component(draft, &part))?.into(),
                shift: None,
                figure: None,
            });
        }
        None
    }

    fn edited_part(&self, base: &Document, draft: &Document) -> Option<Document> {
        // A snap, copy or relayout can widen the edit after the plan was made.
        // Copy the reconciled positions into the local scene only if every
        // object outside it still matches. Logical group and arrow-label links
        // have already been resolved into these positions by the draft.
        if self
            .plots
            .as_ref()
            .is_some_and(|plots| !plots.reusable(base, draft))
            || !same_context(base, draft)
            || base.bonds != draft.bonds
            || base.abbreviations != draft.abbreviations
            || base.on_other_canvas != draft.on_other_canvas
            || (base.arrow_labels != draft.arrow_labels
                && differing(&base.arrow_labels, &draft.arrow_labels, |l| l.annotation).any(|l| {
                    !self.part.arrows.iter().any(|a| a.id == l.arrow)
                        || !self.part.annotations.iter().any(|a| a.id == l.annotation)
                }))
        {
            return None;
        }
        #[cfg(test)]
        EDIT_COPIES.update(|n| n + self.part.object_ids().count());
        let mut part = self.part.clone();
        copy_edits(&mut part.atoms, &base.atoms, &draft.atoms, |a| a.id)?;
        copy_edits(&mut part.arrows, &base.arrows, &draft.arrows, |a| a.id)?;
        copy_edits(
            &mut part.annotations,
            &base.annotations,
            &draft.annotations,
            |a| a.id,
        )?;
        copy_edits(&mut part.graphics, &base.graphics, &draft.graphics, |g| {
            g.id
        })?;
        Some(part)
    }

    fn peers_are_clear(&self, inner: &Self, camera: Camera) -> bool {
        if let Some((zoom, clear)) = self.peers_clear.get()
            && camera.zoom == zoom
        {
            return clear;
        }
        let margin = 3. / camera.zoom + self.margin;
        let clear = inner.remainder.layout.iter().all(|&(lo, hi)| {
            self.remainder
                .apart(&[(lo.offset(-margin, -margin), hi.offset(margin, margin))])
        });
        self.peers_clear.set(Some((camera.zoom, clear)));
        clear
    }
}

#[derive(Default)]
struct GroupPaint {
    groups: Vec<usize>,
    plan: Option<EditPlan>,
}

/// Group membership and source geometry are fixed for a gesture. An atom
/// may enter or leave a different figure on every subsequent pointer move.
#[derive(Default)]
pub(in crate::canvas) struct ContactPlan {
    moving_atoms: Vec<usize>,
    bounds: Vec<Option<Bounds>>,
    current: GroupPaint,
    // A pointer crossing a figure edge can alternate between two sets of
    // groups. Keep both stationary scenes and their tessellated geometry.
    previous: GroupPaint,
}

impl ContactPlan {
    pub(in crate::canvas) fn new(base: &Document, id: u64) -> Option<Self> {
        if base.groups.is_empty() || !can_split_artwork(base) {
            return None;
        }
        if base.atom(id).is_some() {
            let atoms = reshiki::molecule_names::component(base, id)
                .into_iter()
                .collect::<HashSet<_>>();
            let moving_atoms = base
                .atoms
                .iter()
                .enumerate()
                .filter_map(|(i, a)| atoms.contains(&a.id).then_some(i))
                .collect();
            let members = base
                .groups
                .iter()
                .map(|g| g.members.clone())
                .collect::<Vec<_>>();
            return Some(Self {
                moving_atoms,
                bounds: scene::selections_bounds(base, &members),
                ..Self::default()
            });
        }
        let groups: Vec<_> = base
            .groups
            .iter()
            .enumerate()
            .filter_map(|(i, g)| g.members.contains(&id).then_some(i))
            .collect();
        let plan = EditPlan::for_groups(base, id, &groups)?;
        Some(Self {
            current: GroupPaint {
                groups,
                plan: Some(plan),
            },
            ..Self::default()
        })
    }

    pub(in crate::canvas) fn plan(
        &mut self,
        base: &Document,
        draft: &Document,
        id: u64,
        camera: Camera,
    ) -> Option<&EditPlan> {
        if !self.moving_atoms.is_empty() {
            let mut lo = World::new(f32::INFINITY, f32::INFINITY);
            let mut hi = World::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
            for &i in &self.moving_atoms {
                let atom = draft.atoms.get(i)?;
                if atom.id != base.atoms.get(i)?.id {
                    return None;
                }
                let p = atom.position;
                lo = World::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = World::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            let margin = label_font(base);
            let area = (lo.offset(-margin, -margin), hi.offset(margin, margin));
            let groups = self
                .bounds
                .iter()
                .enumerate()
                .filter_map(|(i, b)| b.is_some_and(|b| overlap(&area, &b)).then_some(i));
            if !groups.clone().eq(self.current.groups.iter().copied()) {
                if !groups.clone().eq(self.previous.groups.iter().copied()) {
                    self.previous.plan = None;
                    self.previous.groups.clear();
                    self.previous.groups.extend(groups);
                    self.previous.plan = EditPlan::for_groups(base, id, &self.previous.groups);
                }
                std::mem::swap(&mut self.current, &mut self.previous);
            }
        }
        // Keep overlapping stationary peers in the ordinary edit plan's
        // single stationary layer. Otherwise this plan can check the member
        // against its peers and the rest of the drawing separately.
        self.current.plan.as_ref().filter(|plan| {
            plan.member_plan
                .as_deref()
                .is_none_or(|inner| plan.peers_are_clear(inner, camera))
        })
    }
}

impl Fragment {
    pub(in crate::canvas::paper) fn edit(
        cache: &mut SceneCache,
        base: &Document,
        draft: &Document,
        camera: Camera,
        id: u64,
        delta: Option<World>,
    ) -> Option<Self> {
        if let Some(plan) = cache.cell_plan(base, id, camera) {
            return plan.at(base, draft);
        }
        let member = base.groups.iter().any(|g| g.members.contains(&id)) && base.atom(id).is_none();
        if member && let Some(plan) = cache.contact_plan(base, draft, id, camera) {
            // This plan tries the member alone first. If it reaches unrelated
            // ink, trying the same narrow scene again cannot separate it.
            return plan.at(base, draft, camera);
        }
        // A molecule leaving a figure can immediately return to painting just
        // its own ink. A numbered molecule uses its attachment-aware plan.
        let narrow = match cache.edit_plan(base, id) {
            Some(plan) => plan.at(base, draft, camera),
            None => Self::new(cache, base, draft, camera, delta),
        };
        if narrow.is_some() || member {
            return narrow;
        }
        cache
            .contact_plan(base, draft, id, camera)?
            .at(base, draft, camera)
    }
}

/// The resting scene without the part's own paint where it stands: the
/// remainder's paint in its original order, provided the part was clear of
/// it there too. Then no crossing gap, halo or label placement joins them.
fn resting_remainder(
    drawing: &Document,
    part: &Document,
    rest: &Document,
    resting: &[Primitive],
    margin: f32,
) -> Option<ScenePart> {
    // Automatic hydrogens avoid nearby labels and, on a replacement side,
    // unrelated bonds. A resting label the part had pushed aside would return
    // once the rest is drawn alone; charges follow their own hydrogens.
    let reach = 5. * label_font(drawing);
    let pushed = rest.atoms.iter().any(|a| {
        a.display.hydrogen_position == reshiki::atom_labels::HydrogenPosition::Auto
            && a.label_h.max(a.explicit_h) > 0
            && (!part.bonds.is_empty()
                || part
                    .atoms
                    .iter()
                    .any(|p| p.position.distance(a.position) < reach))
            && drawing.atom(a.id).is_none_or(|resting| {
                scene::atom_label_ink_boxes(resting, drawing)
                    != scene::atom_label_ink_boxes(a, rest)
            })
    });
    if pushed {
        return None;
    }
    let moving = scene::drag_component(drawing, part)?;
    let ink = without_part(resting, &moving)?;
    let layout = edit_bounds(rest, &ink);
    let remainder = ScenePart {
        scene: ink.into(),
        geometry: Default::default(),
        markers: Rc::default(),
        layout,
        index: None,
    }
    .indexed();
    // Scene interactions reach a fixed world distance; use `at`'s zoom-1 margin.
    Footprint::new(edit_bounds(part, &moving))
        .is_none_or(|part| part.clear_of(&remainder, World::default(), 3. + margin))
        .then_some(remainder)
}

/// Remove `moving` from `resting` as an ordered subsequence. Bonds of one
/// color share a path across molecules, so a part's path can instead be an
/// ordered subsequence of one resting path's subpaths. Anything unmatched
/// declines, and the caller paints the remainder itself.
fn without_part(resting: &[Primitive], moving: &[Primitive]) -> Option<Vec<Primitive>> {
    let mut pending = moving.iter().peekable();
    let mut rest = Vec::with_capacity(resting.len());
    for p in resting {
        if pending.next_if(|m| *m == p).is_some() {
            continue;
        }
        if let (
            Some(Primitive::Path {
                commands: part,
                style,
                filled,
            }),
            Primitive::Path {
                commands,
                style: shared,
                filled: shared_fill,
            },
        ) = (pending.peek().copied(), p)
            && style == shared
            && filled == shared_fill
            && let Some(kept) = without_subpaths(commands, part)
        {
            pending.next();
            if !kept.is_empty() {
                rest.push(Primitive::Path {
                    commands: kept,
                    style: style.clone(),
                    filled: *filled,
                });
            }
            continue;
        }
        rest.push(p.clone());
    }
    pending.peek().is_none().then_some(rest)
}

fn without_subpaths(all: &[PathCommand], part: &[PathCommand]) -> Option<Vec<PathCommand>> {
    fn subpaths(c: &[PathCommand]) -> impl Iterator<Item = &[PathCommand]> {
        c.chunk_by(|_, c| !matches!(c, PathCommand::Move(_)))
    }
    let mut pending = subpaths(part).peekable();
    let mut kept = Vec::with_capacity(all.len());
    for subpath in subpaths(all) {
        if pending.next_if(|p| *p == subpath).is_none() {
            kept.extend_from_slice(subpath);
        }
    }
    pending.peek().is_none().then_some(kept)
}

pub(super) fn label_margin(drawing: &Document) -> f32 {
    let mut margin = 0.12 * label_font(drawing);
    if drawing
        .graphics
        .iter()
        .any(|g| matches!(g.kind, reshiki::graphics::GraphicKind::Orbital(_)))
    {
        // The orbital stroke is in its ink bounds. Its label knockout can
        // reach another full halo radius beyond that stroke, at any zoom.
        margin = margin.max(reshiki::scientific::label_halo_radius());
    }
    margin
}

/// Verify a member's actual geometry before using its translated clearance.
fn member_delta(base: &Document, draft: &mut Document) -> Option<World> {
    fn delta<T: PartialEq>(
        before: &T,
        after: &mut T,
        position: impl Fn(&mut T) -> &mut World,
        origin: World,
    ) -> Option<World> {
        let moved = std::mem::replace(position(after), origin);
        let same = before == after;
        *position(after) = moved;
        same.then(|| World::new(moved.x - origin.x, moved.y - origin.y))
    }
    if let ([a], [b]) = (base.graphics.as_slice(), draft.graphics.as_mut_slice()) {
        delta(a, b, |g| &mut g.origin, a.origin)
    } else if let ([a], [b]) = (
        base.annotations.as_slice(),
        draft.annotations.as_mut_slice(),
    ) {
        delta(a, b, |t| &mut t.position, a.position)
    } else {
        None
    }
}

pub(super) fn edit_bounds<'a>(
    doc: &Document,
    ink: impl IntoIterator<Item = &'a Primitive>,
) -> Vec<Bounds> {
    let mut boxes = layout_with(doc, ink, canvas_ink);
    // Automatic indicators avoid the full caption box, including gaps
    // between text runs. Individual glyphs alone cannot prove clearance.
    boxes.extend(
        doc.annotations
            .iter()
            .filter_map(reshiki::atom_text::text_ink_bounds),
    );
    boxes
}

/// Export adds a page margin to scene bounds. The drag needs painted extents:
/// glyph ink (including underlines), and the control hull of each stroked
/// segment expanded for the canvas's round joins and caps.
fn canvas_ink(p: &Primitive, boxes: &mut Vec<Bounds>) {
    match p {
        Primitive::Text { .. } | Primitive::Rotated { .. } => {
            boxes.extend(scene::label_ink_boxes(std::slice::from_ref(p)));
        }
        Primitive::Opacity { primitive, .. } => canvas_ink(primitive, boxes),
        Primitive::MoLevel { primitives, .. } => {
            for p in primitives {
                canvas_ink(p, boxes);
            }
        }
        Primitive::Path {
            commands,
            style,
            filled,
        } if !filled || style.fill.is_none() => {
            let mut first = World::default();
            let mut from = first;
            let radius = style.width() * 0.5;
            for command in commands {
                let mut lo = from;
                let mut hi = from;
                let mut include = |point: World| {
                    lo = World::new(lo.x.min(point.x), lo.y.min(point.y));
                    hi = World::new(hi.x.max(point.x), hi.y.max(point.y));
                    from = point;
                };
                match *command {
                    PathCommand::Move(p) => {
                        first = p;
                        from = p;
                        continue;
                    }
                    PathCommand::Line(p) => include(p),
                    PathCommand::Cubic(a, b, p) => {
                        include(a);
                        include(b);
                        include(p);
                    }
                    PathCommand::Close => include(first),
                }
                boxes.push((lo.offset(-radius, -radius), hi.offset(radius, radius)));
            }
        }
        _ => push_ink(p, boxes),
    }
}

/// Extraction preserves source order. Walk the three slices together so
/// an edit to an unexpected object refuses the split without another extraction.
pub(super) fn copy_edits<T: Clone + PartialEq>(
    part: &mut [T],
    base: &[T],
    draft: &[T],
    id: impl Fn(&T) -> u64,
) -> Option<()> {
    if base.len() != draft.len() {
        return None;
    }
    let mut local = part.iter_mut().peekable();
    for (before, after) in base.iter().zip(draft) {
        let slot = local.next_if(|item| id(item) == id(before));
        if before != after {
            if id(before) != id(after) {
                return None;
            }
            slot?.clone_from(after);
        }
    }
    local.next().is_none().then_some(())
}

/// Keep each painted attachment with its targets. Walking through both ends
/// includes other arrows, leaders and captions that share a molecule. The
/// closure can span a whole scheme; the caller declines an empty remainder.
fn attached_ink(doc: &Document, seeds: impl IntoIterator<Item = u64>) -> HashSet<u64> {
    // Extraction requires intact bonds, centroid links and explicit reaction
    // records. A reaction includes its arrow, participants and annotations.
    let mut neighbors = HashMap::<u64, Vec<u64>>::new();
    let mut join = |a, b| {
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
    };
    for (a, b) in reshiki::attachments::edges(doc) {
        join(a, b);
    }
    for reaction in &doc.reactions {
        for member in reaction.ids() {
            if member != reaction.arrow {
                join(reaction.arrow, member);
            }
        }
    }
    for arrow in &doc.arrows {
        for anchor in arrow.start_anchor.iter().chain(&arrow.end_anchor) {
            for atom in anchor.target.atoms() {
                join(atom, arrow.id);
            }
        }
    }
    for g in &doc.graphics {
        if let Some(text) = g.text {
            join(g.id, text);
        }
        if let Some(leader) = &g.leader {
            for target in leader.start.iter().chain(&leader.end) {
                for target_id in target.ids() {
                    join(target_id, g.id);
                }
            }
        }
    }
    for label in &doc.arrow_labels {
        join(label.arrow, label.annotation);
    }
    for (text, atoms) in doc
        .molecule_names
        .iter()
        .map(|n| (n.annotation, &n.atoms))
        .chain(
            doc.compound_numbers
                .iter()
                .map(|n| (n.annotation, &n.atoms)),
        )
        .chain(
            doc.property_captions
                .iter()
                .filter_map(|c| Some((c.annotation?, &c.atoms))),
        )
    {
        for &atom in atoms {
            // Moving the name can also move the number anchored below it.
            join(atom, text);
        }
    }
    let mut ids: HashSet<_> = seeds.into_iter().collect();
    let mut pending: Vec<_> = ids.iter().copied().collect();
    while let Some(current) = pending.pop() {
        for &next in neighbors.get(&current).into_iter().flatten() {
            if ids.insert(next) {
                pending.push(next);
            }
        }
    }
    ids
}
