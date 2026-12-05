//! Localized (IBO-style) xTB orbitals in the Path tab and candidate curly arrows.
//! Each changing track has a sparkline on the shared path axis; the selected
//! one is shown in 3D.
use super::{Action, Axes, Chart, Plot, View, send, surfaces};
use crate::app::shortcuts::undo_key;
use crate::app::workspace::{accessible_command, control, muted_text};
use crate::app::xtb::tone::{Tone, line};
use crate::app::{App, Message};
use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::{column, text};
use iced::{Element, Length, Point, Rectangle, Renderer, Theme, mouse};
use reshiki::arrow_anchors::{self, Pick};
use reshiki::arrows::{ArrowStyle, Preset};
use reshiki::document::Document;
use reshiki::qcdata::walsh::{IboCharacter, IboKind, IboStatus, IboTrack, WalshDiagram};
use reshiki::qcdata::{CalcResult, Spin};
use std::sync::Arc;

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests;

pub(super) const NOTE: &str = "IBO-style localized xTB orbitals (Pipek–Mezey on Löwdin populations of the xTB valence basis). Values are xTB-specific.";
const CAPTION: &str = "Ranked by the largest change in this orbital’s atomic population.";
/// Rows listed before "Show more".
const TOP: usize = 5;
/// Smaller changes, in e, stay collapsed.
const LISTED_CHANGE: f32 = 0.1;
const SPARK_HEIGHT: f32 = 16.;

/// One path atom's name: its drawn map number, or, marked with "#", its
/// calculation index when no drawn map number identifies it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Name {
    pub symbol: &'static str,
    pub number: u32,
    pub drawn: bool,
}

impl std::fmt::Display for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mark = if self.drawn { "" } else { "#" };
        write!(f, "{}{mark}{}", self.symbol, self.number)
    }
}

/// Each path atom's name, in path order.
pub(super) type Names = Arc<[Name]>;

/// A character named with the drawing's atom numbers, in the calculation's format:
/// "n O3", "σ O3–C4", "π C1=C2", "delocalized π C4–C5–C6".
fn named(c: &IboCharacter, names: &[Name]) -> String {
    let Some(mut atoms) = c
        .atoms
        .iter()
        .map(|&i| names.get(i).copied())
        .collect::<Option<Vec<_>>>()
    else {
        return c.name.clone();
    };
    atoms.sort_by_key(|n| (!n.drawn, n.number));
    let atoms: Vec<_> = atoms.iter().map(Name::to_string).collect();
    match c.kind {
        IboKind::LonePair => format!("n {}", atoms.join("")),
        IboKind::Sigma => format!("σ {}", atoms.join("–")),
        IboKind::Pi => format!("π {}", atoms.join("=")),
        IboKind::Delocalized => format!("delocalized {}", atoms.join("–")),
        IboKind::DelocalizedPi => format!("delocalized π {}", atoms.join("–")),
    }
}

/// "π C1=C2 → σ C1–C6 · 0.95 e".
pub(super) fn label(track: &IboTrack, names: &[Name]) -> String {
    let name = |c: &reshiki::qcdata::walsh::IboChange| named(&c.character, names);
    // The calculation's characters decide whether there is a change, not the names.
    let mut label = match (track.changes.first(), track.changes.last()) {
        (Some(first), Some(last)) if first.character != last.character => {
            format!("{} → {}", name(first), name(last))
        }
        (Some(first), _) => name(first),
        _ => String::new(),
    };
    match track.spin {
        Some(Spin::Alpha) => label.push_str(" (α)"),
        Some(Spin::Beta) => label.push_str(" (β)"),
        None => {}
    }
    format!("{label} · {:.2} e", track.transferred_charge)
}

/// Tracks listed before "Show more": the top few that change by at least 0.1 e.
pub(super) fn listed(diagram: &WalshDiagram) -> usize {
    diagram
        .ibos
        .iter()
        .take(TOP)
        .take_while(|t| t.transferred_charge >= LISTED_CHANGE)
        .count()
}

/// The calculation's zero-based IRC frames, numbered as the scrubber shows them.
pub(super) fn plain(warning: &str) -> String {
    let warning = warning
        .replace("IBOs unavailable", "Localized orbitals unavailable")
        .replace("IBO-style localization", "Localization");
    let mut out = String::with_capacity(warning.len());
    let mut rest = warning.as_str();
    while let Some(at) = rest.find("frame ") {
        let (head, tail) = rest.split_at(at + "frame ".len());
        out.push_str(head);
        let digits = tail.len() - tail.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (number, after) = tail.split_at(digits);
        match number.parse::<usize>() {
            Ok(n) => out.push_str(&(n + 1).to_string()),
            Err(_) => out.push_str(number),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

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
        let d = &self.diagram;
        let Some(track) = d.ibos.get(self.rank) else {
            return vec![];
        };
        let atoms = track.charges.len().checked_div(d.frames.len()).unwrap_or(0);
        let Some(first) = track.charges.get(..atoms).filter(|_| atoms > 0) else {
            return vec![];
        };
        d.frames
            .iter()
            .zip(track.charges.chunks_exact(atoms))
            .map(|(frame, charges)| {
                let change = first.iter().zip(charges).map(|(a, b)| (a - b).abs());
                (frame.coordinate, 0.5 * change.sum::<f32>())
            })
            .collect()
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
    pub(super) fn xtb_ibo_names(&self, result: &Arc<CalcResult>) -> Names {
        let revision = (self.tab.file_epoch, self.tab.revision);
        let cache = &self.tab.xtb.orbital_diagram.names;
        if let Some((shown, at, names)) = &*cache.borrow()
            && std::ptr::eq(shown.as_ptr(), Arc::as_ptr(result))
            && *at == revision
        {
            return names.clone();
        }
        let numbers = super::irc::saved(result).map_or(&[][..], |p| &p.trajectory.numbers[..]);
        let drawn = self
            .tab
            .doc
            .science
            .results
            .iter()
            .find(|s| Arc::ptr_eq(&s.result, result))
            .and_then(|s| {
                self.xtb_reactant_atoms(result, s.attachment, numbers.len())
                    .ok()
            });
        let mapped: Vec<Option<u32>> = (0..numbers.len())
            .map(|i| {
                drawn
                    .as_ref()
                    .and_then(|drawn| drawn.get(i).copied().flatten())
                    .and_then(|id| self.tab.doc.atom(id))
                    .map(|atom| atom.map_num)
                    .filter(|&number| number != 0)
            })
            .collect();
        let distinct = {
            let mut seen = std::collections::HashSet::new();
            mapped.iter().flatten().all(|&number| seen.insert(number))
        };
        let names: Names = numbers
            .iter()
            .zip(&mapped)
            .enumerate()
            .map(|(i, (&z, &number))| {
                let symbol = reshiki::editing::ELEMENTS
                    .get(usize::from(z).wrapping_sub(1))
                    .copied()
                    .unwrap_or("?");
                let (number, drawn) = match number {
                    Some(number) if distinct => (number, true),
                    _ => (i as u32 + 1, false),
                };
                Name {
                    symbol,
                    number,
                    drawn,
                }
            })
            .collect();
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
            accessible_command(
                "xtb-ibo-arrows",
                "Draw candidate curly arrows from the orbital tracks on the reactant",
                "Place curly arrows",
            )
            .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
            .style(crate::appearance::outline)
            .on_press_maybe(
                (interactive && arrows > 0)
                    .then(|| send(Action::PlaceArrows(super::Shown(Arc::downgrade(result))))),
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
            let name = chart.plot.spin_label(label(track, &names));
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
                interactive.then(|| send(Action::SelectLocalized((!selected).then_some(rank)))),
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
                    .on_press(send(Action::MoreLocalized(!view.more))),
            );
        }
        if view.ibo.is_none() {
            section = section.push(small("Click an orbital to see it on the 3D path.".into()));
        }
        section.into()
    }
}

/// The drawn source and destination of one candidate arrow. A bond that does not
/// exist yet is met at the midpoint of the two atoms it will join.
fn picks(
    doc: &Document,
    drawn: &[Option<u64>],
    names: &[Name],
    from: &IboCharacter,
    to: &IboCharacter,
) -> Result<(Pick, Pick), String> {
    let (from_name, to_name) = (named(from, names), named(to, names));
    let atoms = |c: &IboCharacter| -> Result<Vec<u64>, String> {
        c.atoms
            .iter()
            .map(|&i| {
                drawn
                    .get(i)
                    .copied()
                    .flatten()
                    .filter(|&id| doc.atom(id).is_some())
                    .ok_or_else(|| match names.get(i) {
                        Some(name) => format!("{name} is not drawn"),
                        None => format!("atom {} is not drawn", i + 1),
                    })
            })
            .collect()
    };
    let bond = |a: u64, b: u64| {
        doc.bond_between(a, b).map(|_| Pick::Bond {
            a: a.min(b),
            b: a.max(b),
            fraction: 0.5,
        })
    };
    let start = atoms(from)?;
    let source = match (from.kind, start.as_slice()) {
        (IboKind::LonePair, &[a]) => Pick::Atom(a),
        (IboKind::Sigma | IboKind::Pi, &[a, b]) => {
            bond(a, b).ok_or_else(|| format!("{from_name} is not a drawn bond"))?
        }
        _ => return Err(format!("{from_name} is spread over several atoms")),
    };
    let target = match (to.kind, atoms(to)?.as_slice()) {
        (IboKind::LonePair, &[a]) => Pick::Atom(a),
        // A bond that forms is met between its two atoms.
        (IboKind::Sigma | IboKind::Pi, &[a, b]) => bond(a, b).unwrap_or(Pick::Pair { a, b }),
        _ => return Err(format!("{to_name} is spread over several atoms")),
    };
    Ok((source, target))
}

/// Path atoms as drawn atoms of the reactant of the result's own reaction. The
/// IRC starts at that reactant, while the attachment links the drawing the
/// search started from: a product start reaches the reactant through the drawn
/// atom map, or not at all.
fn reactant_atoms(
    doc: &Document,
    reaction: &reshiki::reactions::Reaction,
    linked: &[Option<u64>],
) -> Option<Vec<Option<u64>>> {
    let ids: Vec<u64> = linked.iter().flatten().copied().collect();
    let holds = |side: &[reshiki::reactions::Participant]| {
        ids.iter()
            .all(|id| side.iter().any(|p| p.atoms.contains(id)))
    };
    if holds(&reaction.reactants) {
        return Some(linked.to_vec());
    }
    if !holds(&reaction.products) {
        return None;
    }
    // A map number used twice on the reactant side names no single atom.
    let mut numbered = std::collections::HashMap::new();
    for (number, id) in reaction
        .reactants
        .iter()
        .flat_map(|p| &p.atoms)
        .filter_map(|&id| Some((doc.atom(id)?.map_num, id)))
        .filter(|&(number, _)| number != 0)
    {
        if numbered.insert(number, id).is_some() {
            return None;
        }
    }
    let mapped: Vec<_> = linked
        .iter()
        .map(|id| numbered.get(&doc.atom((*id)?)?.map_num).copied())
        .collect();
    mapped.iter().any(Option::is_some).then_some(mapped)
}

impl App {
    /// The drawn reactant atom of each of the path's `atoms`, or why there is none.
    fn xtb_reactant_atoms(
        &self,
        result: &CalcResult,
        attachment: u64,
        atoms: usize,
    ) -> Result<Vec<Option<u64>>, &'static str> {
        let doc = &self.tab.doc;
        let linked = doc
            .science
            .attachment(attachment)
            .map(|link| &link.atoms)
            .filter(|linked| linked.len() == atoms)
            .ok_or("No arrows placed: the path atoms no longer match the drawing")?;
        super::super::saved_search(result)
            .and_then(|search| search.arrow)
            .and_then(|arrow| reshiki::reaction_mapping::reaction(doc, arrow).ok())
            .and_then(|reaction| reactant_atoms(doc, reaction, linked))
            .ok_or("Arrows go on the reactant · draw it or map the reaction")
    }

    /// Draws every candidate arrow that maps to drawn atoms of the reactant as
    /// editable curly arrows, in one undo step.
    pub(super) fn xtb_place_curly_arrows(
        &mut self,
        result: &Arc<CalcResult>,
        attachment: u64,
        plot: &Plot,
    ) {
        let d = &plot.diagram;
        if super::irc::saved(result)
            .is_none_or(|path| path.reached[0] != reshiki::qcdata::IrcEndpoint::Reactant)
        {
            self.xtb_set_palette_status(
                crate::app::xtb::palette::StatusKind::Palette,
                "Arrows need a path that starts at the reactant",
                true,
            );
            return;
        }
        let atoms = d
            .ibos
            .first()
            .and_then(|t| t.charges.len().checked_div(d.frames.len()))
            .unwrap_or(0);
        let drawn = match self.xtb_reactant_atoms(result, attachment, atoms) {
            Ok(drawn) => drawn,
            Err(why) => {
                self.xtb_set_palette_status(
                    crate::app::xtb::palette::StatusKind::Palette,
                    why,
                    true,
                );
                return;
            }
        };
        let names = self.xtb_ibo_names(result);
        let mut doc = self.tab.doc.clone();
        let (mut placed, mut skipped) = (vec![], vec![]);
        for (rank, track) in d.ibos.iter().enumerate() {
            let Some((from, to)) = d.curly_arrow(rank) else {
                continue;
            };
            // One α or β electron moves along a fishhook; a closed-shell pair along a curved arrow.
            let preset = if track.spin.is_some() {
                Preset::Fishhook
            } else {
                Preset::Curved
            };
            match picks(&doc, &drawn, &names, from, to).and_then(|(source, target)| {
                arrow_anchors::create(
                    &mut doc,
                    &source,
                    &target,
                    preset,
                    ArrowStyle::preset(preset),
                )
            }) {
                Ok(id) => placed.push(id),
                Err(why) => skipped.push(format!(
                    "{} → {}: {why}",
                    named(from, &names),
                    named(to, &names)
                )),
            }
        }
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
