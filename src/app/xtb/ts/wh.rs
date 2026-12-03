//! Woodward–Hoffmann forming-bond scans from the reaction review, shown on the Path tab.
use crate::app::xtb::palette::Shown;
use crate::app::{App, Message};
use iced::widget::{column, text};
use iced::{Element, Length};
use reshiki::qcdata::{CalcResult, Task as CalcTask};
use std::sync::Arc;

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod job;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(crate) use job::Action;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app::xtb) use job::Active;
// Replays the bundled fixtures through the app; needs the xTB test fixtures.
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app) mod tests;

pub(in crate::app) fn is_scan(result: &CalcResult) -> bool {
    result.task == CalcTask::FormingBondScan
}

impl App {
    /// The newest scan of this reaction arrow that still belongs to it.
    pub(in crate::app::xtb) fn xtb_scan_for(&self, arrow: u64) -> Option<Arc<CalcResult>> {
        let doc = &self.tab.doc;
        doc.science
            .results
            .iter()
            .rev()
            .find(|stored| {
                is_scan(&stored.result)
                    && super::saved_search(&stored.result).and_then(|s| s.arrow) == Some(arrow)
                    && doc
                        .science
                        .attachment(stored.attachment)
                        .is_some_and(|link| super::bound_arrow(doc, arrow, &link.atoms).is_some())
            })
            .map(|stored| stored.result.clone())
    }

    /// The Path tab of a scan: the colored diagram, its light switch and verdict.
    pub(in crate::app::xtb) fn xtb_scan_path<'a>(
        &'a self,
        shown: &Shown<'a>,
        inspector: bool,
    ) -> Element<'a, Message> {
        let result = &shown.stored.result;
        let height = if inspector {
            220.
        } else {
            (crate::app::xtb::palette::path_dock_height(self.window_size.height) - 190.)
                .clamp(180., 300.)
        };
        let note = text("Rigid scan from the drawn reactants to the product · GFN2-xTB")
            .size(11)
            .style(crate::app::workspace::muted_text);
        let diagram = self
            .xtb_orbital_diagram(
                result,
                self.xtb_irc_frame(),
                height,
                !self.xtb_running() && !shown.stale,
                shown.stale,
            )
            .unwrap_or_else(|| text("This scan has no orbital diagram").size(12).into());
        column![note, diagram].spacing(6).width(Length::Fill).into()
    }
}
