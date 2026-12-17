use super::*;

#[tokio::test]
async fn cluster_controls_fit_a_narrow_panel_and_guard_frozen_selections() {
    let mut renderer = <iced::Renderer as Headless>::new(
        Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("software renderer");
    let mut studio = Studio::new(
        None,
        Structure::preset(Preset::Pt111Slab),
        None,
        None,
        [1; 3],
    );
    let size = Size::new(270., 390.);
    for selected in [vec![], vec![0, 12], vec![12], vec![12, 13]] {
        studio.selection = selected.clone();
        let mut ui = UserInterface::build(
            clusters::controls(&studio, Some(12)),
            size,
            Cache::new(),
            &mut renderer,
        );
        let mut labels = HudText::default();
        ui.operate(&renderer, &mut labels);
        for (label, bounds) in &labels.0 {
            assert!(
                bounds.is_within(&Rectangle::with_size(size)),
                "{label} at {bounds:?}"
            );
        }
        let find = |label: &str| {
            labels
                .0
                .iter()
                .find(|(name, _)| name == label)
                .map(|(_, r)| r.center())
        };
        assert!(
            find(if selected.is_empty() {
                "Copy whole"
            } else {
                "Copy selection"
            })
            .is_some()
        );
        assert!(find("Paste 12 atoms").is_some());
        assert_eq!(
            find("Normal").is_some(),
            selected.contains(&12) && !selected.contains(&0)
        );
        assert_eq!(find("+ Rotate").is_some(), selected == [12, 13]);
        if let Some(position) = find("− Move") {
            let mut actions = Vec::new();
            let _ = ui.update(
                &[
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                ],
                mouse::Cursor::Available(position),
                &mut renderer,
                &mut clipboard::Null,
                &mut actions,
            );
            assert!(matches!(actions.pop(), Some(Action::MoveSelection(false))));
        }
    }
}
