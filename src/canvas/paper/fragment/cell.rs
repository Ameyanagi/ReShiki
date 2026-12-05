//! Repaint one cell at its original position between two retained paint bands.
use super::*;
use reshiki::scene::table::CellPaint;

pub(in crate::canvas) struct CellPlan {
    paint: CellPaint,
    cell: Document,
    before: Rc<ScenePart>,
    after: Rc<ScenePart>,
}

impl CellPlan {
    pub(in crate::canvas) fn new(
        base: &Document,
        id: u64,
        camera: Camera,
        source: &[Primitive],
        ranges: &scene::table::PaintRanges,
    ) -> Option<Self> {
        if !can_split_artwork(base) {
            return None;
        }
        reshiki::graphics::table::validate(base).ok()?;
        let (paint, cell) = CellPaint::new(base, id)?;
        let members: HashSet<_> = cell.object_ids().collect();
        if base.graphics.iter().any(|g| {
            !members.contains(&g.id) && plot_source_moves(base, g, |id| members.contains(&id))
        }) {
            return None;
        }

        // At the outer paint site a table and its contents are one object.
        // The cell's clipped ink can reach any of its four corners during the drag.
        let owner = base.graphics.iter().find(|g| g.id == paint.owner.table)?;
        let all: HashSet<_> = owner
            .table
            .as_ref()?
            .cells
            .iter()
            .flat_map(|c| c.members.iter().copied())
            .chain([owner.id])
            .collect();
        let kept: Vec<_> = base.object_ids().filter(|id| !all.contains(id)).collect();
        let rest = reshiki::editing::drag_selection(base, &kept)?;
        let table = ranges.get(&owner.id)?.clone();
        let outside = source
            .get(..table.start)?
            .iter()
            .chain(source.get(table.end..)?);
        let corners = paint.frame.corners();
        let (lo, hi) = enclosing(&corners.map(|p| (p, p)))?;
        let margin = 3. / camera.zoom + edit::label_margin(base);
        let bounds = (lo.offset(-margin, -margin), hi.offset(margin, margin));
        if edit::edit_bounds(&rest, outside)
            .iter()
            .any(|b| overlap(b, &bounds))
        {
            return None;
        }

        // Keep the exact full-scene order, including every border and other
        // cell. An ambiguous clip or a cut through one raster run stays live.
        let mut clips =
            source.get(table.clone())?.iter().enumerate().filter(
                |(_, p)| matches!(p,Primitive::Clip{corners: other,..} if *other == corners),
            );
        let (slot, _) = clips.next()?;
        if clips.next().is_some() {
            return None;
        }
        let (before, tail) = source.split_at(table.start + slot);
        let (_, after) = tail.split_first()?;
        if before.last().is_some_and(crate::canvas::models3d::is_model)
            || after.first().is_some_and(crate::canvas::models3d::is_model)
        {
            return None;
        }
        Some(Self {
            paint,
            cell,
            before: ScenePart::band(before),
            after: ScenePart::band(after),
        })
    }

    pub(in crate::canvas::paper) fn at(
        &self,
        base: &Document,
        draft: &Document,
    ) -> Option<Fragment> {
        if !same_context(base, draft)
            || base.science != draft.science
            || base.bonds != draft.bonds
            || base.groups != draft.groups
            || base.abbreviations != draft.abbreviations
            || base.arrow_labels != draft.arrow_labels
            || base.on_other_canvas != draft.on_other_canvas
        {
            return None;
        }
        let mut cell = self.cell.clone();
        edit::copy_edits(&mut cell.atoms, &base.atoms, &draft.atoms, |a| a.id)?;
        edit::copy_edits(&mut cell.arrows, &base.arrows, &draft.arrows, |a| a.id)?;
        edit::copy_edits(
            &mut cell.annotations,
            &base.annotations,
            &draft.annotations,
            |a| a.id,
        )?;
        edit::copy_edits(&mut cell.graphics, &base.graphics, &draft.graphics, |g| {
            g.id
        })?;
        let clip = self.paint.clip(draft, &mut cell);
        Some(Fragment {
            remainder: self.before.clone(),
            after: Some(self.after.clone()),
            peers: None,
            scene: vec![clip].into(),
            shift: None,
            figure: None,
        })
    }
}
