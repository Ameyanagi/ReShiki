//! The current result's figures for Add and its shortcuts for Export,
//! through the Results' own messages.
use super::super::Action;
use crate::app::xtb::results::View;
use crate::app::xtb::{conformers, esp, orbitals, ts, uv_vis, vibrations};
use crate::app::{App, Message};

impl App {
    /// The current result's figures for Add's "From calculations", placed
    /// by the same messages as their Results tabs and ready by the same tests:
    /// one that cannot act now has no message.
    pub(in crate::app) fn xtb_calculated_figures(
        &self,
    ) -> Vec<(&'static str, &'static str, Option<Message>)> {
        let Some(shown) = self.xtb_shown() else {
            return Vec::new();
        };
        let result = &shown.stored.result;
        let views = View::available(result);
        let mut figures = Vec::new();
        let mut offer = |id, label, ready: bool, message: Message| {
            figures.push((id, label, ready.then_some(message)));
        };
        if let Some(arrow) = shown.arrow {
            offer(
                "add-calc-energy-profile",
                "Energy profile",
                !shown.stale,
                ts::Action::PlaceEnergyProfile(Some(arrow)).into(),
            );
        }
        if views.contains(&View::Orbitals) {
            let target = self.xtb_orbital_target();
            let ready = |test: fn(&Self, &orbitals::Target) -> bool| {
                target.as_ref().is_some_and(|target| test(self, target))
            };
            // A placed diagram is selected again.
            let diagram = target.as_ref().is_some_and(|t| t.diagram.is_some());
            offer(
                "add-calc-mo-diagram",
                "MO diagram",
                diagram || ready(Self::xtb_orbital_frontier_ready),
                orbitals::Action::PlaceDiagram {
                    for_selection: false,
                }
                .into(),
            );
            offer(
                "add-calc-frontier",
                "HOMO + LUMO panels",
                ready(Self::xtb_frontier_placeable),
                orbitals::Action::PlaceFrontier.into(),
            );
        }
        if views.contains(&View::Vibrations) {
            offer(
                "add-calc-ir",
                "IR spectrum",
                self.xtb_ir_figure().is_some(),
                vibrations::Action::PlaceSpectrum.into(),
            );
        }
        if views.contains(&View::UvVis) {
            offer(
                "add-calc-uv-vis",
                "UV-Vis spectrum",
                self.xtb_uv_figure().is_some(),
                uv_vis::Action::Place.into(),
            );
        }
        // Its target also says whether the result has an ESP at all.
        if self.xtb_esp_placed(&shown).is_none() && self.xtb_esp_target(&shown).is_ok() {
            offer(
                "add-calc-esp",
                "ESP surface",
                true,
                esp::Action::Toggle.into(),
            );
        }
        if ts::irc::saved(result).is_some_and(|path| path.has_frames()) {
            offer(
                "add-calc-path-animation",
                "Path animation",
                ts::irc::animatable(&shown).is_some(),
                ts::Action::Animation(ts::path_animation::Action::Place).into(),
            );
        }
        figures
    }

    /// Export's "Calculation & animation" shortcuts, through the Results'
    /// own messages: the animation that can play now, then the result's data
    /// file. The Results tab in view need not be the one that animates.
    pub(in crate::app) fn xtb_export_shortcuts(
        &self,
    ) -> (Option<Message>, Option<(String, Message)>) {
        let shown = self.xtb_shown();
        #[cfg(not(target_arch = "wasm32"))]
        let animation = {
            use crate::app::gif_export::Action as Gif;
            let mode = shown
                .as_ref()
                .is_some_and(|shown| self.xtb_vibrations_animatable(shown))
                .then_some(Gif::OpenMode);
            let irc = (shown.as_ref())
                .and_then(|shown| ts::irc::exportable(shown))
                .map(|_| Gif::OpenIrc);
            // A result with both offers the one its Results tab shows.
            let (first, second) = if self.tab.xtb.palette.view == View::Path {
                (irc, mode)
            } else {
                (mode, irc)
            };
            if let Some((graphic, _)) = self.selected_path_animation() {
                Some(Gif::OpenPath(graphic.id))
            } else if self.selected_energy_profile().is_some() {
                Some(Gif::OpenProfile)
            } else {
                first.or(second)
            }
            .map(Message::GifExport)
        };
        #[cfg(target_arch = "wasm32")]
        let animation = None;
        let data = shown.map(|shown| {
            if shown.stored.result.task == reshiki::qcdata::Task::Conformers {
                let format = self.tab.xtb.palette.ensemble.export;
                (
                    format!("Export conformers ({format})…"),
                    conformers::Action::Export(format).into(),
                )
            } else {
                ("Export calculation data…".into(), Action::Export.into())
            }
        });
        (animation, data)
    }
}
