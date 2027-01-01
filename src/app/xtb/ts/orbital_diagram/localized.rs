//! Localized (IBO-style) xTB orbitals in the Path tab and candidate curly arrows.
//! Each changing track has a sparkline on the shared path axis; the selected
//! one is shown in 3D.
use super::{Action, Axes, Chart, Plot, View, surfaces};
use crate::app::shortcuts::undo_key;
use crate::app::workspace::{accessible_command, control, muted_text};
use crate::app::xtb::tone::{Tone, line};
use crate::app::{App, Message};
use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::{column, text};
use iced::{Element, Length, Point, Rectangle, Renderer, Theme, mouse};
use reshiki::path_orbitals::arrows::{self, Placement};
pub(super) use reshiki::path_orbitals::localized::*;
use reshiki::qcdata::CalcResult;
use reshiki::qcdata::walsh::{IboStatus, IboTrack, WalshDiagram};
use std::sync::Arc;

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests;

pub(super) const NOTE: &str = "IBO-style localized xTB orbitals (Pipek–Mezey on Löwdin populations of the xTB valence basis). Values are xTB-specific.";
const CAPTION: &str = "Ranked by the largest change in this orbital’s atomic population.";
const SPARK_HEIGHT: f32 = 16.;

/// One track's population change along the path, drawn on the diagram's x axis.
pub(super) struct Spark {
    pub diagram: Arc<WalshDiagram>,
    pub rank: usize,
    pub span: (f64, f64),
    /// The change, in e, at full height; shared by the whole list.
    pub scale: f32,
    /// Coordinate of the frame shown by the path scrubber.
    pub cursor: Option<f64>,
    pub selected: bool,
}

#[derive(Default)]
pub(super) struct SparkState {
    cache: canvas::Cache,
    key: std::cell::Cell<Option<SparkKey>>,
}

#[derive(Clone, Copy, PartialEq)]
struct SparkKey {
    diagram: usize,
    rank: usize,
    size: [u32; 2],
    scale: u32,
    selected: bool,
    palette: u64,
}

impl Spark {
    /// Each sample's coordinate and its change from the first sample's populations, in e.
    pub(super) fn values(&self) -> Vec<(f64, f32)> {
        population_change(&self.diagram, self.rank)
    }
}

impl canvas::Program<Message> for Spark {
    type State = SparkState;

    fn draw(
        &self,
        state: &SparkState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let size = bounds.size();
        let axes = Axes::new(size, self.span, (0., 1.));
        let key = SparkKey {
            diagram: Arc::as_ptr(&self.diagram) as usize,
            rank: self.rank,
            size: [size.width.to_bits(), size.height.to_bits()],
            scale: self.scale.to_bits(),
            selected: self.selected,
            palette: super::palette_key(theme),
        };
        if state.key.get() != Some(key) {
            state.cache.clear();
            state.key.set(Some(key));
        }
        let muted = crate::appearance::muted(theme);
        let fixed = state.cache.draw(renderer, size, |frame| {
            let bottom = size.height - 2.;
            let height = (size.height - 4.).max(1.);
            frame.stroke(
                &Path::line(
                    Point::new(axes.x(self.span.0), bottom),
                    Point::new(axes.x(self.span.1), bottom),
                ),
                Stroke::default()
                    .with_width(1.)
                    .with_color(muted.scale_alpha(0.5)),
            );
            let values = self.values();
            if values.len() < 2 {
                return;
            }
            let line = Path::new(|p| {
                for (i, &(coordinate, change)) in values.iter().enumerate() {
                    let at = Point::new(
                        axes.x(coordinate),
                        bottom - (change / self.scale).clamp(0., 1.) * height,
                    );
                    if i == 0 {
                        p.move_to(at);
                    } else {
                        p.line_to(at);
                    }
                }
            });
            let color = if self.selected {
                theme.palette().primary
            } else {
                theme.palette().text.scale_alpha(0.7)
            };
            frame.stroke(
                &line,
                Stroke::default()
                    .with_width(if self.selected { 2. } else { 1.4 })
                    .with_color(color),
            );
        });
        let Some(cursor) = self.cursor else {
            return vec![fixed];
        };
        let mut overlay = canvas::Frame::new(renderer, size);
        let x = axes.x(cursor);
        overlay.stroke(
            &Path::line(Point::new(x, 0.), Point::new(x, size.height)),
            Stroke::default().with_width(1.).with_color(muted),
        );
        vec![fixed, overlay.into_geometry()]
    }
}

/// "Becomes σ C1–C6 at frame 65." with one-based frames, as on the scrubber.
fn changes_text(track: &IboTrack, names: &[Name]) -> Option<String> {
    let later: Vec<_> = track
        .changes
        .iter()
        .skip(1)
        .map(|c| format!("{} at frame {}", named(&c.character, names), c.frame + 1))
        .collect();
    (!later.is_empty()).then(|| format!("Becomes {}.", later.join(", then ")))
}

impl App {
    /// Each path atom as the review and canvas number it: through the drawn
    /// reactant, as Place curly arrows resolves it, to that atom's map number.
    /// Atoms without one, such as implicit hydrogens, carry their calculation
    /// index marked "#", which cannot be mistaken for a map number elsewhere in
    /// the drawing. A repeated map number marks every atom. Cached per result
    /// and drawing revision.
    pub(in crate::app::xtb::ts) fn xtb_ibo_names(&self, result: &Arc<CalcResult>) -> Names {
        let revision = (self.tab.file_epoch, self.tab.revision);
        let cache = &self.tab.xtb.orbital_diagram.names;
        if let Some((shown, at, names)) = &*cache.borrow()
            && std::ptr::eq(shown.as_ptr(), Arc::as_ptr(result))
            && *at == revision
        {
            return names.clone();
        }
        let attachment = self
            .tab
            .doc
            .science
            .results
            .iter()
            .find(|s| Arc::ptr_eq(&s.result, result))
            .map(|s| s.attachment);
        let names = arrows::names(&self.tab.doc, result, attachment);
        *cache.borrow_mut() = Some((Arc::downgrade(result), revision, names.clone()));
        names
    }

    /// The Localized view of the Path tab's orbital section.
    pub(super) fn xtb_localized_orbitals(
        &self,
        chart: &Chart,
        view: &View,
        result: &Arc<CalcResult>,
        interactive: bool,
        export_ready: bool,
    ) -> Element<'static, Message> {
        #[cfg(target_arch = "wasm32")]
        let _ = export_ready;
        let d = &chart.plot.diagram;
        let small = |s: String| text(s).size(11).style(muted_text);
        let mut section = column![small(NOTE.into())].spacing(4);
        #[cfg(not(target_arch = "wasm32"))]
        {
            section = section.push(super::export_heading(export_ready));
        }
        match d.ibo_status() {
            IboStatus::NotRun => {
                section = section.push(text("Not computed for this path yet.").size(12));
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                if let Some(path) = super::irc::saved(result)
                    && !self.tab.xtb.walsh.busy(&path.orbitals)
                {
                    // A failed upgrade keeps the older diagram: say why before offering it again.
                    if let Some(error) = self.tab.xtb.walsh.error(&path.orbitals) {
                        section = section.push(line(error.to_owned(), Tone::Error));
                    }
                    section = section.push(
                        accessible_command(
                            "xtb-ibo-compute",
                            "Compute localized path orbitals",
                            "Compute",
                        )
                        .padding([2, 6])
                        .on_press_maybe(interactive.then(|| {
                            Message::Xtb(crate::app::xtb::Action::Ts(super::super::Action::Walsh(
                                super::super::walsh::Action::Compute(result.clone()),
                            )))
                        })),
                    );
                }
                #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
                let _ = result;
                return section.into();
            }
            IboStatus::Unavailable => {
                if let Some(warning) = &d.ibo_warning {
                    section = section.push(line(plain(warning), Tone::Warning));
                }
                return section.into();
            }
            IboStatus::Complete => {}
        }
        if let Some(warning) = &d.ibo_warning {
            section = section.push(line(plain(warning), Tone::Warning));
        }
        if d.ibos.is_empty() {
            return section
                .push(text("No occupied orbitals to localize.").size(12))
                .into();
        }
        let arrows = self.tab.xtb.orbital_diagram.arrow_count(d);
        section = section.push(
            crate::app::widgets::place_button(
                "xtb-ibo-arrows",
                "Draw candidate curly arrows from the orbital tracks on the reactant",
                "Place curly arrows",
            )
            .on_press_maybe(
                (interactive && arrows > 0)
                    .then(|| Action::PlaceArrows(super::Shown(Arc::downgrade(result))).into()),
            ),
        );
        section = section.push(small(CAPTION.into()));
        let listed = listed(d);
        let names = self.xtb_ibo_names(result);
        let shown = if view.more { d.ibos.len() } else { listed };
        if shown == 0 {
            section = section.push(text("No orbital changes by 0.1 e or more.").size(12));
        }
        // Rows share one scale so their heights compare.
        let scale = d
            .ibos
            .first()
            .map_or(LISTED_CHANGE, |t| t.transferred_charge.max(LISTED_CHANGE));
        // Whether any shown name is a marked calculation index.
        let mut marked = false;
        let undrawn = |c: &reshiki::qcdata::walsh::IboChange| {
            c.character
                .atoms
                .iter()
                .any(|&i| names.get(i).is_some_and(|n| !n.drawn))
        };
        for (rank, track) in d.ibos.iter().enumerate().take(shown) {
            let selected = view.ibo == Some(rank);
            marked |= if selected {
                track.changes.iter().any(undrawn)
            } else {
                track.changes.first().is_some_and(undrawn)
                    || track.changes.last().is_some_and(undrawn)
            };
            let spark = iced::widget::Canvas::new(Spark {
                diagram: d.clone(),
                rank,
                span: chart.plot.span,
                scale,
                cursor: chart.cursor,
                selected,
            })
            .width(Length::Fill)
            .height(SPARK_HEIGHT);
            // The label already names its spin.
            let name = label(track, &names);
            let preview = reshiki::accessibility::button(
                format!("xtb-ibo-{rank}"),
                name.clone(),
                // The checkbox occupies the title's left inset; the
                // sparkline retains the shared profile axis below it.
                column![
                    iced::widget::container(text(name.clone()).size(12)).padding(iced::Padding {
                        left: if cfg!(target_arch = "wasm32") {
                            4.
                        } else {
                            24.
                        },
                        right: 4.,
                        ..iced::Padding::ZERO
                    }),
                    spark
                ]
                .spacing(1),
            )
            .padding([3, 0])
            .width(Length::Fill)
            .checked(selected)
            .style(control(selected))
            .on_press_maybe(
                interactive.then(|| Action::SelectLocalized((!selected).then_some(rank)).into()),
            );
            #[cfg(not(target_arch = "wasm32"))]
            let preview = {
                let orbital = surfaces::Orbital::Localized(rank);
                iced::widget::stack![
                    preview,
                    super::export_checkbox(
                        orbital,
                        &name,
                        view.exports.contains(&orbital),
                        export_ready
                    )
                ]
            };
            section = section.push(preview);
            if !selected {
                continue;
            }
            if let Some(changes) = changes_text(track, &names) {
                section = section.push(small(changes));
            }
            if !d.has_coefficients() {
                section = section.push(small(
                    "No 3D data in this light save. Compute path orbitals again to see it.".into(),
                ));
            } else if let Some(thumbnails) = self.tab.xtb.path_surfaces.thumbnails(
                d,
                surfaces::Orbital::Localized(rank),
                self.tab.xtb.orbitals.appearance().0,
            ) {
                let ends = chart.plot.ends;
                section = section.push(reshiki::accessibility::image(
                    "xtb-ibo-thumbnails",
                    "The selected localized orbital at the start, reference geometry and end",
                    iced::widget::Canvas::new(surfaces::Strip {
                        thumbnails,
                        labels: [ends[0], chart.plot.reference_label(), ends[1]],
                    })
                    .width(Length::Fill)
                    .height(78),
                ));
            }
        }
        if marked {
            section = section.push(small(
                "#n = atom n of the calculation (no unique map number)".into(),
            ));
        }
        if d.ibos.len() > listed {
            let (label, name) = if view.more {
                ("Show fewer".to_owned(), "Hide the small changes".to_owned())
            } else {
                (
                    format!("Show {} more", d.ibos.len() - listed),
                    "List the orbitals that change less".to_owned(),
                )
            };
            section = section.push(
                accessible_command("xtb-ibo-more", name, label)
                    .padding([2, 6])
                    .on_press(Action::MoreLocalized(!view.more).into()),
            );
        }
        if view.ibo.is_none() {
            section = section.push(small("Click an orbital to see it on the 3D path.".into()));
        }
        section.into()
    }

    /// Draws every candidate arrow that maps to drawn atoms of the reactant as
    /// editable curly arrows, in one undo step.
    pub(super) fn xtb_place_curly_arrows(
        &mut self,
        result: &Arc<CalcResult>,
        attachment: u64,
        plot: &Plot,
    ) {
        let names = self.xtb_ibo_names(result);
        let mut doc = self.tab.doc.clone();
        let Placement { placed, skipped } =
            match arrows::place(&mut doc, result, attachment, &plot.diagram, &names) {
                Ok(placement) => placement,
                Err(why) => {
                    self.xtb_set_palette_status(
                        crate::app::xtb::palette::StatusKind::Palette,
                        why,
                        true,
                    );
                    return;
                }
            };
        let details = skipped.join("\n");
        if placed.is_empty() {
            self.xtb_set_palette_status(
                crate::app::xtb::palette::StatusKind::Palette,
                format!("No candidate arrows could be placed\n{details}"),
                true,
            );
            return;
        }
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.changed(before);
        if self.error {
            return;
        }
        let n = placed.len();
        self.set_selection(placed);
        self.tool = crate::canvas::Tool::Select;
        let mut status = format!(
            "Placed {n} candidate arrow{} from the orbital tracks",
            if n == 1 { "" } else { "s" }
        );
        if !skipped.is_empty() {
            status.push_str(&format!(" · {} skipped", skipped.len()));
        }
        status.push_str(&format!(" · {} undoes", undo_key()));
        if !skipped.is_empty() {
            status.push('\n');
            status.push_str(&details);
        }
        self.xtb_set_palette_status(crate::app::xtb::palette::StatusKind::Palette, status, false);
    }
}
