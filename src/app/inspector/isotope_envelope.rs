//! Inspect an intact molecule or the last MS Scissors result for this drawing.
mod figure;
mod insert;

use super::*;
use crate::{
    app::workspace::{hairline, tool_choice},
    canvas::{
        isotope_envelope::{Plot, Signal},
        ms_scissors::FragmentReadout as Spectrum,
    },
};
use iced::widget::column;
use reshiki::chemistry::{self, isotopes::Ion};
use std::fmt::{self, Write};

const PEAK_REFERENCE: &str = "M = base peak (100%)";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum InsertKind {
    #[default]
    Table,
    Spectrum,
    Both,
}

impl fmt::Display for InsertKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Table => "Table",
            Self::Spectrum => "Spectrum",
            Self::Both => "Both",
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    #[default]
    Intact,
    Fragment(usize),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Intact => f.write_str("Intact molecule"),
            Self::Fragment(index) => write!(f, "Fragment {}", index + 1),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum IsotopeAction {
    Inspect(Source),
    Ion(Ion),
    Format(InsertKind),
    Insert,
    InsertAll,
    ForgetCut,
}

impl IsotopeAction {
    fn message(self) -> Message {
        Message::InspectorAction(Action::Isotope(self))
    }
}

pub(super) struct Measurement {
    pub(super) epoch: u64,
    pub(super) revision: u64,
    pieces: Vec<Spectrum>,
    shown: Source,
}

pub(super) struct Cache {
    key: PropertyKey,
    ion: Ion,
    result: Result<Spectrum, String>,
}

impl App {
    pub(in crate::app) fn record_ms_fragments(&mut self, pieces: Vec<Spectrum>) {
        self.tab.inspector_ui.ms_measurement = (!pieces.is_empty()).then_some(Measurement {
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            pieces,
            shown: Source::Intact,
        });
    }

    fn measurement(&self) -> Option<&Measurement> {
        self.tab
            .inspector_ui
            .ms_measurement
            .as_ref()
            .filter(|m| m.epoch == self.tab.file_epoch && m.revision == self.tab.revision)
    }

    pub(in crate::app) fn inspect_intact_molecule(&mut self) {
        if let Some(cut) = &mut self.tab.inspector_ui.ms_measurement {
            cut.shown = Source::Intact;
        }
    }

    fn shown_spectrum(&self) -> Result<Spectrum, String> {
        if let Some(m) = self.measurement()
            && let Source::Fragment(index) = m.shown
        {
            return m
                .pieces
                .get(index)
                .cloned()
                .ok_or_else(|| "Select a fragment from the last cut.".into());
        }
        self.intact_spectrum()
    }

    fn intact_spectrum(&self) -> Result<Spectrum, String> {
        let mut key = self.property_request_key();
        if key.atoms.is_empty() {
            // A selected figure has no atoms. A lone molecule is still unambiguous.
            key = self.whole_property_key();
        }
        let ion = self.tab.inspector_ui.isotope_ion;
        let mut entry = self.tab.inspector_ui.isotope_envelope.borrow_mut();
        if let Some(saved) = entry
            .as_ref()
            .filter(|saved| saved.key == key && saved.ion == ion)
        {
            return saved.result.clone();
        }
        let result = self.calculate_intact_spectrum(&key.atoms);
        *entry = Some(Cache {
            key,
            ion,
            result: result.clone(),
        });
        result
    }

    fn calculate_intact_spectrum(&self, atoms: &[u64]) -> Result<Spectrum, String> {
        let doc = &self.tab.doc;
        let components = reshiki::reactions::molecules(doc, atoms);
        // A single click identifies a molecule, even when just one atom is
        // selected. Expanding first avoids adding hydrogens at selection edges.
        let ids = match components.as_slice() {
            [] if doc.atoms.is_empty() => {
                return Err("Draw or open a molecule to see its isotope envelope.".into());
            }
            [ids] => ids,
            _ => return Err("Use Select to click an atom or bond in one molecule.".into()),
        };
        if reshiki::generic::intersects(doc, ids) {
            return Err(reshiki::generic::NOTICE.into());
        }
        if reshiki::models3d::crystal::touches(doc, ids) {
            return Err(
                "Choose a molecule with explicit bonds to see its isotope envelope.".into(),
            );
        }
        reshiki_model::ms_scissors::validate_mass_contacts(doc, &ids.iter().copied().collect())?;
        let parent = self.property_fragment(ids).document;
        reshiki_model::ms_scissors::validate_mass_atoms(&parent)?;
        let prepared = chemistry::document::prepare(&parent).map_err(|error| error.to_string())?;
        let facts = prepared.state.graph.atom_facts()?;
        let values = chemistry::properties(&facts)?;
        let signal = Signal::measure(self.tab.inspector_ui.isotope_ion, &facts, values.exact_mass);
        Ok(Spectrum {
            ids: ids.clone(),
            kind: "Intact molecule".into(),
            formula: values.display_formula,
            exact_mass: values.exact_mass,
            signal,
            atoms: facts.into(),
        })
    }

    pub(super) fn isotope_peak_list(&self) -> Option<String> {
        let spectrum = self.shown_spectrum().ok()?;
        let signal = spectrum.signal.ok()?;
        let mut list = if signal.ion == Ion::AsDrawn {
            String::from("Mass (Da)\tRelative intensity (%)\n")
        } else {
            format!("m/z ({})\tRelative intensity (%)\n", signal.ion)
        };
        for peak in &*signal.peaks {
            let _ = writeln!(list, "{:.6}\t{:.3}", peak.mass, peak.relative);
        }
        Some(list)
    }

    pub(in crate::app) fn isotope_ion_choice(&self, scope: &'static str) -> Element<'_, Message> {
        tool_choice(
            scope,
            "ion",
            "Ion or adduct for the intact molecule and fragment previews",
            Ion::ALL.to_vec(),
            Some(self.tab.inspector_ui.isotope_ion),
            |ion| IsotopeAction::Ion(ion).message(),
        )
    }

    pub(in crate::app) fn isotope_envelope_panel(&self) -> Element<'_, Message> {
        let title = row![
            text("Isotope envelope").size(16),
            Space::new().width(Length::Fill),
            accessible_command("isotope-envelope-done", "Close isotope envelope", "Done")
                .on_press(Message::Inspector(InspectorTab::Properties)),
        ]
        .align_y(Alignment::Center)
        .spacing(5);
        let mut body = column![title].spacing(7);
        let mut source = Source::Intact;
        if let Some(cut) = self.measurement() {
            source = cut.shown;
            let choices = std::iter::once(Source::Intact)
                .chain((0..cut.pieces.len()).map(Source::Fragment))
                .collect();
            body = body.push(
                row![
                    text("Source").size(12).style(muted_text),
                    tool_choice(
                        "isotope-envelope",
                        "source",
                        "Intact molecule or last cut fragment",
                        choices,
                        Some(source),
                        |s| IsotopeAction::Inspect(s).message()
                    ),
                ]
                .align_y(Alignment::Center)
                .spacing(8),
            );
        } else {
            body = body.push(section("Intact molecule"));
        }
        body = body.push(
            row![
                text("Ion / adduct").size(12).style(muted_text),
                self.isotope_ion_choice("isotope-envelope")
            ]
            .align_y(Alignment::Center)
            .spacing(8),
        );
        let spectrum = match self.shown_spectrum() {
            Ok(spectrum) => spectrum,
            Err(problem) => {
                return body
                    .push(text(problem).size(13).style(muted_text))
                    .extend(self.measurement().map(|_| self.insert_controls(true)))
                    .into();
            }
        };
        let formula = self.shown_formula(&spectrum.formula);
        let mut heading = row![text(formula.clone()).size(20)]
            .align_y(Alignment::Center)
            .spacing(8);
        if source != Source::Intact {
            heading = heading.push(text(spectrum.kind).size(12).style(muted_text));
        }
        let mass = row![
            text("Exact mass").size(12).style(muted_text),
            Space::new().width(Length::Fill),
            text(format!("{:.6} Da", spectrum.exact_mass))
                .size(13)
                .font(iced::Font::MONOSPACE),
        ]
        .align_y(Alignment::Center);
        body = body.push(heading).push(mass);
        let signal = match spectrum.signal {
            Ok(signal) => signal,
            Err(problem) => {
                return body
                    .push(text(problem).size(13).style(muted_text))
                    .extend(self.insert_all_button())
                    .into();
            }
        };
        let mut description = format!(
            "{source} {formula}. Exact mass {:.6} Da. Isotope envelope.",
            spectrum.exact_mass
        );
        if signal.ion != Ion::AsDrawn {
            let _ = write!(description, " {} m/z {:.6}.", signal.ion, signal.mass);
        }
        let _ = write!(description, " {PEAK_REFERENCE}.");
        let mut rows = column![].spacing(4);
        for (peak, label) in signal.labelled_peaks() {
            let _ = write!(
                description,
                " {label}, {} at {:.3}%.",
                signal.value(peak.mass),
                peak.relative
            );
            rows = rows.push(row![
                text(label)
                    .width(44)
                    .font(iced::Font::MONOSPACE)
                    .size(12)
                    .style(muted_text),
                text(format!("{:.6}", peak.mass))
                    .font(iced::Font::MONOSPACE)
                    .size(12),
                Space::new().width(Length::Fill),
                text(format!("{:.3}%", peak.relative))
                    .font(iced::Font::MONOSPACE)
                    .size(12),
            ]);
        }
        let plot = iced::widget::canvas(Plot {
            signal: signal.clone(),
            threshold: self.toolbar.ms_label_threshold,
        })
        .width(Length::Fill)
        .height(176);
        let copy =
            accessible_command(
                "identity-copy-isotope-peaks",
                "Copy isotope peak positions and relative intensities as tab-separated text",
                "Copy peaks",
            )
            .on_press_maybe((!self.clipboard_working()).then_some(
                Message::InspectorAction(Action::CopyIdentity(IdentityField::IsotopePeaks)),
            ));
        let controls = row![
            text(if self.inspector_width() < 290. {
                "Label ≥"
            } else {
                "Label peaks ≥"
            })
            .size(12),
            self.isotope_label_cutoff("isotope-envelope"),
            Space::new().width(Length::Fill),
            copy,
        ]
        .align_y(Alignment::Center)
        .spacing(5);
        let mut reference =
            row![text(PEAK_REFERENCE).size(11).style(muted_text)].align_y(Alignment::Center);
        if signal.ion != Ion::AsDrawn {
            reference = reference.push(Space::new().width(Length::Fill)).push(
                text(signal.ion.to_string()).size(14).font(iced::Font {
                    weight: iced::font::Weight::Bold,
                    ..iced::Font::DEFAULT
                }),
            );
        }
        let columns = row![
            section("Peak").width(44),
            if signal.ion == Ion::AsDrawn {
                section(signal.column())
            } else {
                text("m/z").size(11).style(muted_text)
            },
            Space::new().width(Length::Fill),
            section("Rel. intensity"),
        ];
        if signal.ion != Ion::AsDrawn {
            body = body.push(
                row![
                    text(format!("{}  m/z", signal.ion)).size(12),
                    Space::new().width(Length::Fill),
                    text(format!("{:.6}", signal.mass))
                        .size(14)
                        .font(iced::Font::MONOSPACE)
                ]
                .align_y(Alignment::Center),
            );
        }
        body.push(self.insert_controls(false))
            .extend(self.insert_all_button())
            .push(hairline())
            .push(controls)
            .push(reshiki::accessibility::image("isotope-envelope-plot", description, plot))
            .push(reference)
            .push(columns)
            .push(hairline())
            .push(rows)
            .push(text("Up to 12 peaks grouped by nominal mass. Natural abundances apply to unlabelled atoms.").size(11).style(muted_text))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki::document::Point;
    use std::sync::Arc;

    #[test]
    fn choosing_one_atom_shows_its_intact_molecule_and_switches_without_an_edit()
    -> Result<(), String> {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let c = app.tab.doc.add_atom("C", Point::default());
        let cl = app.tab.doc.add_atom("Cl", Point::new(42., 0.));
        app.tab.doc.add_bond(c, cl, 1, "plain");
        let br = app.tab.doc.add_atom("Br", Point::new(120., 0.));
        app.tab.doc.atoms[2].charge = -1;
        let original = app.tab.doc.clone();
        assert!(app.intact_spectrum().is_err());
        app.set_selection(vec![cl]);
        let first = app.intact_spectrum()?;
        assert_eq!(first.formula, "CH₃Cl");
        assert!((first.exact_mass - 49.992327776).abs() < 1e-8);
        assert!(Arc::ptr_eq(
            &first.signal?.peaks,
            &app.intact_spectrum()?.signal?.peaks
        ));
        app.set_selection(vec![br]);
        let ion = app.intact_spectrum()?;
        assert_eq!(ion.signal.as_ref().unwrap().peaks.len(), 2);
        assert!((ion.exact_mass - (78.9183371 + 0.00054857991)).abs() < 1e-9);
        assert_eq!(ion.exact_mass, ion.signal?.peaks[0].mass);
        let _ = app.update(IsotopeAction::Ion(Ion::Protonated).message());
        let charged = app.intact_spectrum()?;
        assert_eq!(charged.exact_mass, ion.exact_mass);
        assert!(charged.signal.unwrap_err().contains("already charged"));
        assert!(app.isotope_peak_list().is_none());
        let _ = app.update(IsotopeAction::Ion(Ion::AsDrawn).message());
        app.set_selection(vec![c, br]);
        assert!(app.isotope_peak_list().is_none());
        assert_eq!(app.tab.doc, original);
        assert!(!app.tab.history.can_undo());
        Ok(())
    }

    #[test]
    fn bonded_ring_centre_blocks_intact_peaks_from_either_side_only() -> Result<(), String> {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let doc = &mut app.tab.doc;
        let ring = reshiki::editing::ring(doc, Point::default(), 6, true, 42.);
        let centre = reshiki::projection::add_centroid(doc, &ring)?;
        let metal = doc.add_atom("Fe", Point::new(0., 60.));
        doc.add_bond(metal, centre, reshiki::bonds::DATIVE, "plain");
        let other = doc.add_atom("C", Point::new(300., 0.));
        let original = doc.clone();

        for id in [ring[0], metal] {
            app.set_selection(vec![id]);
            let problem = app.shown_spectrum().unwrap_err();
            assert!(problem.contains("ring-centre"));
            assert!(app.isotope_peak_list().is_none());
            let _ = app.update(IsotopeAction::Insert.message());
            assert_eq!(app.status, problem);
            assert_eq!(app.tab.doc, original);
            assert!(!app.tab.history.can_undo());
        }
        app.set_selection(vec![other]);
        assert_eq!(app.shown_spectrum()?.formula, "CH₄");
        assert!(app.isotope_peak_list().is_some());
        Ok(())
    }

    #[test]
    fn isotope_labels_edits_and_file_changes_refresh_the_standalone_plot() -> Result<(), String> {
        let (mut app, _) = App::new();
        assert!(app.intact_spectrum().is_err());
        let id = app.tab.doc.add_atom("Cl", Point::default());
        app.tab.doc.atoms[0].charge = -1;
        let natural = app.intact_spectrum()?;
        assert_eq!(natural.signal.as_ref().unwrap().peaks.len(), 2);
        app.tab.doc.atoms[0].isotope = 37;
        app.tab.revision += 1;
        let labelled = app.intact_spectrum()?;
        assert_eq!(labelled.signal.as_ref().unwrap().peaks.len(), 1);
        assert!((labelled.exact_mass - 36.96645116991).abs() < 1e-9);
        app.tab.doc.atoms[0].isotope = 300;
        app.tab.file_epoch += 1;
        assert!(app.intact_spectrum().is_err());
        assert!(app.isotope_peak_list().is_none());
        app.tab.doc.atoms[0].purpose = reshiki::purpose::Purpose::Illustration;
        app.tab.doc.atoms[0].isotope = 0;
        app.tab.revision += 1;
        app.set_selection(vec![id]);
        assert!(app.intact_spectrum().is_err());
        Ok(())
    }

    #[tokio::test]
    async fn copying_all_peaks_ignores_the_label_cutoff_and_preserves_the_selection()
    -> Result<(), String> {
        use iced::futures::StreamExt;
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let id = app.tab.doc.add_atom("Cl", Point::default());
        app.tab.doc.atoms[0].charge = -1;
        app.set_selection(vec![id]);
        let drawing = app.tab.doc.clone();
        let _ = app.update(Message::Inspector(InspectorTab::IsotopeEnvelope));
        let _ = app.update(Message::MsLabelThreshold(100));
        let task = app.copy_identity_with(IdentityField::IsotopePeaks, |text| async move {
            let rows: Vec<_> = text.lines().collect();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0], "Mass (Da)\tRelative intensity (%)");
            assert_eq!(rows[1], "34.969401\t100.000");
            assert_eq!(rows[2], "36.966451\t31.961");
            Ok(())
        });
        let mut effects = iced_runtime::task::into_stream(task).unwrap();
        let Some(iced_runtime::Action::Output(message)) = effects.next().await else {
            panic!("Missing isotope copy acknowledgement");
        };
        let _ = app.update(message);
        assert_eq!(app.status, "Isotope peak list copied");
        assert_eq!(app.tab.selected, vec![id]);
        assert_eq!(app.tab.doc, drawing);
        assert!(!app.tab.history.can_undo());
        Ok(())
    }
}
