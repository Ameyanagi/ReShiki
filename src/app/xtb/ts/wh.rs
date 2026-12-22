//! Woodward–Hoffmann forming-bond scans from the reaction review, shown on the Path tab.
use crate::app::xtb::palette::Shown;
use crate::app::{App, Message};
use iced::widget::{column, row, text};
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
    /// The arrow's scan: its newest current one, else its newest.
    pub(in crate::app::xtb) fn xtb_scan_for(&self, arrow: u64) -> Option<Arc<CalcResult>> {
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        self.xtb_arrow_pick(arrow, crate::app::xtb::palette::PathKind::Scan)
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
        let note = text("Rigid path from the drawn reactants to the products · GFN2-xTB")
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
            .unwrap_or_else(|| text("This path has no orbital diagram").size(12).into());
        // The selected orbital along the path, in its own 3D box as on an
        // IRC's Path tab: beside the diagram in a wide dock, else under it.
        // Beside it, the box and its hint line fit in the plot's height, which
        // leaves room under the diagram's controls.
        let body = match self.xtb_irc_viewer() {
            Some(viewer) => {
                let wide = !inspector && self.canvas_column_width() >= 780.;
                let model = super::irc::viewer::element(
                    viewer,
                    if wide {
                        Length::Fixed(240.)
                    } else {
                        Length::Fill
                    },
                    if wide { (height - 24.).min(236.) } else { 200. },
                    self.xtb_box_owner(0),
                );
                if wide {
                    row![diagram, model].spacing(8).into()
                } else {
                    column![diagram, model].spacing(8).into()
                }
            }
            None => diagram,
        };
        column![note, body].spacing(6).width(Length::Fill).into()
    }
}
