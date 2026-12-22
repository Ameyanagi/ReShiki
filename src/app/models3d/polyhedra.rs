//! Coordination polyhedra choices for a crystal's 3D model (#1227).
use super::*;
use models3d::Polyhedra;

/// Mode, center elements and reset. The geometry comes from the library.
pub(super) fn controls(
    prefix: &'static str,
    doc: &Document,
    model: &models3d::Model3d,
    enabled: bool,
) -> Element<'static, Message> {
    // The 2D drawing has no polyhedra to change.
    let enabled = enabled && model.display != Display::TwoD;
    let set = move |setting| enabled.then_some(Message::Models3d(Action::Set(setting)));
    let modes = [
        (Polyhedra::Off, "off", "Off", "Hide coordination polyhedra"),
        (
            Polyhedra::WithAtoms,
            "with-atoms",
            "With atoms",
            "Show coordination polyhedra with all atoms",
        ),
        (
            Polyhedra::Only,
            "only",
            "Only",
            "Show coordination polyhedra without their center and corner atoms",
        ),
    ];
    let mut body = iced::widget::column![
        text("Polyhedra").size(12),
        row(modes.map(|(mode, id, label, name)| {
            let active = model.polyhedra == mode;
            accessible_command(format!("{prefix}-polyhedra-{id}"), name, label)
                .checked(active)
                .style(control(active))
                .width(Length::Fill)
                .on_press_maybe(set(Setting::Polyhedra(mode)))
                .into()
        }))
        .spacing(4),
    ]
    .spacing(6);
    if model.display == Display::TwoD {
        return body
            .push(text("Shown in the 3D view").size(11).style(muted_text))
            .into();
    }
    if model.polyhedra == Polyhedra::Off {
        return body.into();
    }
    if model.polyhedra == Polyhedra::Only {
        body = body.push(
            text("Center and corner atoms are hidden. Other atoms stay.")
                .size(11)
                .style(muted_text),
        );
    }
    let elements = models3d::polyhedra::elements(doc, model);
    if elements.is_empty() {
        return body
            .push(
                text("No atoms to choose as centers")
                    .size(11)
                    .style(muted_text),
            )
            .into();
    }
    let chosen = |symbol: &str| match &model.polyhedra_centers {
        None => models3d::polyhedra::default_center(symbol),
        Some(list) => list.iter().any(|s| s == symbol),
    };
    // Settings carry a static symbol. The periodic table supplies it.
    let centers = elements.iter().filter_map(|symbol| {
        let symbol = *reshiki::editing::ELEMENTS
            .iter()
            .find(|e| **e == symbol.as_str())?;
        let active = chosen(symbol);
        Some(
            accessible_command(
                format!("{prefix}-polyhedra-center-{symbol}"),
                format!("{symbol} as a polyhedron center"),
                symbol,
            )
            .checked(active)
            .style(control(active))
            .on_press_maybe(set(Setting::PolyhedraCenter(symbol)))
            .into(),
        )
    });
    body.push(
        row![
            text("Centers").size(12),
            Space::new().width(Length::Fill),
            accessible_command(
                format!("{prefix}-polyhedra-centers-reset"),
                "Reset polyhedron centers to metals with four or more neighbors",
                "Default",
            )
            .on_press_maybe(
                set(Setting::PolyhedraDefaults).filter(|_| model.polyhedra_centers.is_some()),
            ),
        ]
        .align_y(Alignment::Center),
    )
    .push(row(centers).spacing(4).wrap().vertical_spacing(4))
    .into()
}
