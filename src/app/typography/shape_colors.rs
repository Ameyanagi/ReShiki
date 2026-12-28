//! Shape-only operations for the shared color menu. Each operation covers the
//! entire selection in one undo step, without changing labels or bond colors.
use super::{App, ColorScope, GraphicChange, Paint};
use crate::app::color_popover::fillable;
use std::collections::HashSet;

#[derive(Clone, Copy)]
enum Change {
    Stroke(Paint),
    Fill(Option<Paint>),
    Swap,
}

impl App {
    pub(super) fn selected_shape_color(&self) -> Option<Paint> {
        let shapes = self.selected_styled_graphics();
        if self.tab.color_scope == ColorScope::Fill {
            let mut fills = shapes.filter(|g| fillable(g)).map(|g| g.style.fill);
            let first = fills.next()??;
            return fills.all(|fill| fill == Some(first)).then_some(first);
        }
        let mut strokes = shapes
            .filter(|g| !g.is_fill_only_path())
            .map(|g| g.style.stroke)
            .chain(
                self.tab
                    .doc
                    .arrows
                    .iter()
                    .filter(|a| self.tab.selected.contains(&a.id))
                    .map(|a| a.appearance().color),
            );
        let first = strokes.next()?;
        strokes.all(|color| color == first).then_some(first)
    }

    pub(super) fn apply_shape_color(&mut self, paint: Paint) {
        self.change_shape_colors(if self.tab.color_scope == ColorScope::Stroke {
            Change::Stroke(paint)
        } else {
            Change::Fill(Some(paint))
        });
    }

    pub(in crate::app) fn clear_shape_fill(&mut self) {
        self.change_shape_colors(Change::Fill(None));
    }

    pub(in crate::app) fn swap_shape_colors(&mut self) {
        self.change_shape_colors(Change::Swap);
    }

    fn change_shape_colors(&mut self, change: Change) {
        let ids: HashSet<_> = self.selected_styled_graphics().map(|g| g.id).collect();
        let before = self.tab.doc.clone();
        for g in &mut self.tab.doc.graphics {
            if !ids.contains(&g.id) {
                continue;
            }
            match change {
                Change::Stroke(paint) if !g.is_fill_only_path() => g.style.stroke = paint,
                Change::Fill(fill) if fillable(g) => {
                    GraphicChange::Fill(fill).apply(&mut g.style);
                }
                Change::Swap if fillable(g) && !g.is_fill_only_path() => {
                    if let Some(fill) = &mut g.style.fill {
                        std::mem::swap(&mut g.style.stroke, fill);
                    }
                }
                _ => {}
            }
        }
        if let Change::Stroke(paint) = change {
            for arrow in &mut self.tab.doc.arrows {
                if self.tab.selected.contains(&arrow.id) {
                    let mut style = arrow.appearance();
                    if style.color != paint {
                        style.color = paint;
                        arrow.style = Some(style);
                    }
                }
            }
        }
        if self.tab.doc == before {
            self.status = match change {
                Change::Stroke(_) => "No change · Select a shape or arrow with a stroke",
                Change::Fill(_) => "No change · Select a closed shape",
                Change::Swap => "No change · Select a shape with both a stroke and a fill",
            }
            .into();
            return;
        }
        if let Change::Stroke(paint) | Change::Fill(Some(paint)) = change {
            self.remember_custom(Some(paint), &before);
        }
        self.changed(before);
        self.sync_graphics();
        self.sync_arrows();
        self.sync_color_input();
    }
}
