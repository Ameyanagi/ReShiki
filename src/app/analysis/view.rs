// SPDX-License-Identifier: MIT OR Apache-2.0
//! Controls shared by 3D model properties and calculation results.
use super::*;
use crate::app::workspace::{accessible_command, control, disclosure, muted_text};
use iced::{
    Alignment, Element, Length, Rectangle, mouse,
    widget::{canvas, column, pick_list, row, scrollable, text, text_input},
};
use reshiki::scene;
use topology::CriticalKind;

pub(super) struct Preview {
    pub(super) doc: Document,
    image: crate::canvas::ModelImage,
    size: iced::Size,
}

impl Preview {
    pub(super) fn new(doc: Document) -> Self {
        let artwork = scene::primitives(&doc);
        let (lo, hi) = scene::bounds(&artwork);
        let lo = lo.offset(-4., -4.);
        let hi = hi.offset(4., 4.);
        Self {
            doc,
            image: crate::canvas::ModelImage::new(artwork, lo, hi),
            size: iced::Size::new(hi.x - lo.x, hi.y - lo.y),
        }
    }
}

impl canvas::Program<Message> for Preview {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let scale = (bounds.width / self.size.width).min(bounds.height / self.size.height);
        let canvas = self.doc.canvas_theme;
        let [r, g, b] = canvas.background();
        frame.fill_rectangle(
            iced::Point::ORIGIN,
            bounds.size(),
            iced::Color::from_rgb8(r, g, b),
        );
        let origin = iced::Point::new(
            (bounds.width - scale * self.size.width) * 0.5,
            (bounds.height - scale * self.size.height) * 0.5,
        );
        self.image.draw(&mut frame, origin, scale, canvas);
        vec![frame.into_geometry()]
    }
}

impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Rdg => "Non-covalent contacts · RDG",
            Self::Igm => "Fragment contacts · IGM",
            Self::Topology => "Critical points · QTAIM",
            Self::Current => "Ring currents · ACID",
        })
    }
}

#[derive(Clone, PartialEq)]
struct Choice(Source, String);
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

fn hint(label: impl Into<String>) -> Element<'static, Message> {
    text(label.into()).size(12).style(muted_text).into()
}

impl App {
    pub(in crate::app) fn analysis_controls(
        &self,
        model: usize,
        result: Option<u64>,
        enabled: bool,
    ) -> Element<'_, Message> {
        let state = self.tab.density_analysis.as_ref().filter(|s| {
            s.model == model
                && s.row == result
                && s.epoch == self.tab.file_epoch
                && s.revision == self.tab.revision
        });
        let message = Message::Analysis;
        let heading = disclosure(
            "density-analysis",
            "Interactions & topology",
            state.is_some(),
        )
        .on_press_maybe((enabled || state.is_some()).then(|| {
            message(if state.is_some() {
                Action::Close
            } else {
                Action::Open(model, result)
            })
        }));
        let Some(s) = state else {
            return heading.into();
        };
        let active = enabled && s.running.is_none();
        let button = |id: &str, label: &'static str, action| {
            accessible_command(format!("analysis-{id}"), label, label)
                .on_press_maybe(active.then(|| message(action)))
        };
        let mut body = column![
            heading,
            pick_list(
                [Method::Rdg, Method::Igm, Method::Topology, Method::Current],
                Some(s.method),
                move |m| message(Action::Method(m))
            )
            .text_size(13)
            .width(Length::Fill)
        ]
        .spacing(6);
        let label = match s.method {
            Method::Rdg | Method::Topology => {
                let options: Vec<_> = s
                    .input
                    .sources()
                    .map(|src| {
                        Choice(
                            src,
                            match src {
                                Source::Atoms => "Promolecular estimate".into(),
                                Source::Orbitals => "Occupied orbitals".into(),
                                Source::Grid(i) => s
                                    .input
                                    .fields
                                    .get(i)
                                    .map(|f| format!("Grid · {}", f.data().label))
                                    .unwrap_or_default(),
                            },
                        )
                    })
                    .collect();
                if options.len() > 1 {
                    let selected = options.iter().find(|c| c.0 == s.source).cloned();
                    body = body.push(
                        pick_list(options, selected, move |choice| {
                            message(Action::Source(choice.0))
                        })
                        .text_size(12)
                        .width(Length::Fill),
                    );
                }
                let message = match s.source {
                    Source::Atoms => {
                        "Neutral atom estimate only. For molecular density, open a density cube or use a result with occupied orbitals."
                    }
                    Source::Orbitals => {
                        "Uses the occupied orbitals in this result. Valence-only densities give qualitative topology."
                    }
                    Source::Grid(_) => {
                        "Uses the cube density in e/bohr³. Check its grid spacing and core-electron treatment."
                    }
                };
                body = body.push(hint(message));
                if s.method == Method::Rdg {
                    "Find contacts"
                } else {
                    "Find critical points"
                }
            }
            Method::Igm => {
                body = body.push(hint(
                    "Estimates contacts between separate fragments using neutral atoms. Distances determine the fragments.",
                ));
                "Find fragment contacts"
            }
            Method::Current => {
                body = body
                    .push(
                        row![
                            text("Field +").size(12),
                            pick_list(current::Axis::ALL, Some(s.axis), move |a| message(
                                Action::Axis(a)
                            ))
                            .text_size(12),
                            text("ACID iso").size(12),
                            text_input("0.05", &s.iso)
                                .size(12)
                                .width(Length::Fill)
                                .on_input(move |v| message(Action::Iso(v)))
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    )
                    .push(
                        row![
                            pick_list(CurrentPreset::ALL, Some(s.preset), move |p| message(
                                Action::Preset(p)
                            ))
                            .text_size(12)
                            .width(Length::Fill),
                            button("input", "Save input…", Action::Save(Output::Input))
                        ]
                        .align_y(Alignment::Center)
                        .spacing(5)
                        .wrap(),
                    )
                    .push(hint(s.preset.guidance()));
                if let Some(Data::Current { data, iso, .. }) = s.data.as_deref() {
                    if data.scalar.is_some() && s.iso.trim().parse::<f32>().ok() != Some(*iso) {
                        body = body.push(
                            button("rebuild", "Update surface", Action::Rebuild)
                                .width(Length::Fill),
                        );
                    }
                    if data.axis != s.axis {
                        body = body.push(hint(format!(
                            "Showing +{}. Import new grids for +{}.",
                            data.axis, s.axis
                        )));
                    }
                } else {
                    body = body.push(hint(
                        "Import ACID.cube, Jx/Jy/Jz cubes or GIMIC jvec.txt (positions in bohr). Match the model axes and origin.",
                    ));
                }
                "Import current grids…"
            }
        };
        if s.method != Method::Current
            && (s.method == Method::Igm || !matches!(s.source, Source::Grid(_)))
        {
            body = body.push(
                row![
                    text("Grid").size(12),
                    button("normal", "0.125 Å", Action::Fine(false))
                        .style(control(!s.fine))
                        .width(Length::Fill),
                    button("fine", "0.08 Å", Action::Fine(true))
                        .style(control(s.fine))
                        .width(Length::Fill)
                ]
                .align_y(Alignment::Center)
                .spacing(4),
            )
        }
        body = if s.running.is_some() {
            body.push(
                accessible_command("analysis-stop", "Cancel analysis", "Cancel analysis")
                    .on_press(message(Action::Stop)),
            )
        } else {
            body.push(button("run", label, Action::Run).width(Length::Fill))
        };
        if let Some(error) = &s.error {
            body = body.push(text(error).size(12))
        }
        if let Some(preview) = &s.preview {
            if matches!(s.data.as_deref(), Some(Data::Contacts { .. })) {
                body = body.push(
                    row![
                        button("surface", "Surface", Action::Plot(false))
                            .width(Length::Fill)
                            .style(control(!s.plot)),
                        button("scatter", "2D plot", Action::Plot(true))
                            .width(Length::Fill)
                            .style(control(s.plot))
                    ]
                    .spacing(4),
                );
            }
            body = body.push(canvas(preview).width(Length::Fill).height(190));
            if !s.plot {
                body = body.push(
                    row![
                        button("left", "Left", Action::Turn(-30., 0.)),
                        button("right", "Right", Action::Turn(30., 0.)),
                        button("up", "Up", Action::Turn(0., -30.)),
                        button("down", "Down", Action::Turn(0., 30.))
                    ]
                    .spacing(4)
                    .wrap(),
                );
            }
            body = body.push(
                row![
                    button("place", "Place figure", Action::Place).width(Length::Fill),
                    button("svg", "Save SVG…", Action::Save(Output::Svg))
                ]
                .spacing(5)
                .wrap(),
            );
        }
        match s.data.as_deref() {
            Some(Data::Contacts { source, igm, .. }) => {
                let level = if *igm {
                    "δg inter = 0.005 a.u."
                } else {
                    "RDG = 0.5 · ρ ≤ 0.05 a.u."
                };
                body = body.push(hint(format!("{source} · {level}")));
            }
            Some(Data::Topology { source, points }) => {
                body = body.push(hint(format!(
                    "{source} · {} critical points. Density ρ and Laplacian in atomic units.",
                    points.len()
                )));
                let cells = |a: String, b: String, c: String| {
                    row![
                        text(a).size(12).width(Length::Fill),
                        text(b).size(12).width(70),
                        text(c).size(12).width(74)
                    ]
                    .spacing(3)
                };
                body = body.push(cells("Point".into(), "ρ".into(), "Laplacian".into()));
                body = body.push(
                    scrollable(column(points.iter().enumerate().map(|(i, cp)| {
                        let kind = match cp.kind {
                            CriticalKind::Bond => "Bond",
                            CriticalKind::Ring => "Ring",
                            CriticalKind::Cage => "Cage",
                        };
                        let name = format!("{} {kind}", i + 1);
                        reshiki::accessibility::button(
                            format!("analysis-cp-{i}"),
                            format!(
                                "{name}, density {:.5}, Laplacian {:.5}",
                                cp.density, cp.laplacian
                            ),
                            cells(
                                name,
                                format!("{:.5}", cp.density),
                                format!("{:.5}", cp.laplacian),
                            ),
                        )
                        .padding([4, 2])
                        .width(Length::Fill)
                        .style(control(s.selected == Some(i)))
                        .on_press(message(Action::Select(i)))
                        .into()
                    })))
                    .height(145),
                );
                if let Some(cp) = s.selected.and_then(|i| points.get(i)) {
                    if let Some(eps) = cp.ellipticity {
                        body = body.push(text(format!("Ellipticity ε   {eps:.5}")).size(12));
                    }
                    if let Some(energy) = &cp.energy {
                        body = body
                            .push(hint("Energy density · Eh/bohr³"))
                            .push(
                                row![
                                    text(format!("G  {:.5}", energy.g)).size(12),
                                    text(format!("V  {:.5}", energy.v)).size(12),
                                    text(format!("H  {:.5}", energy.h)).size(12)
                                ]
                                .spacing(10)
                                .wrap(),
                            )
                            .push(hint(
                                "Orbital G and local virial estimates V, H. Verify the all-electron basis and occupancy.",
                            ));
                    }

                    let [x, y, z] = cp.position;
                    body = body.push(hint(format!("({x:.3}, {y:.3}, {z:.3}) Å")));
                    if cp.kind == CriticalKind::Bond && cp.path.is_empty() {
                        body = body.push(hint("Path endpoints unresolved on this grid."))
                    }
                } else {
                    body = body.push(hint(
                        "Select a point for coordinates and available properties.",
                    ));
                }
                if !points.iter().any(|p| p.energy.is_some()) {
                    body = body.push(hint(
                        "G, V and H require complete occupied orbitals with no excluded core.",
                    ));
                }
                body = body.push(
                    row![
                        button("copy", "Copy table", Action::CopyTable),
                        button("tsv", "Export TSV…", Action::Save(Output::Tsv))
                    ]
                    .spacing(5)
                    .wrap(),
                );
            }
            Some(Data::Current { data, iso, .. }) => {
                let level = if data.scalar.is_some() {
                    format!(" · ACID {iso}")
                } else {
                    String::new()
                };
                body = body.push(hint(format!(
                    "Applied field +{}{level} · {} current vectors",
                    data.axis,
                    data.arrows.len()
                )));
                if !data.arrows.is_empty() {
                    body = body.push(hint(
                        "Arrows show local directions only. A dot points toward you, a cross away.",
                    ));
                }
            }
            None => {}
        }
        body.into()
    }
}
