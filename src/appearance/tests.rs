use super::*;

/// Exercise the real widget event handlers without creating a GPU renderer or
/// waiting for the caret timeout in wall-clock time.
///
/// iced implements the `()` renderer only in debug builds, so the caret tests
/// are left out of a release test build.
#[cfg(debug_assertions)]
fn assert_idle_caret_stops_requesting_redraws(
    widget: &mut dyn widget::Widget<(), Theme, ()>,
    id: widget::Id,
) {
    use iced::advanced::widget::operation::focusable;
    use iced::time::{Duration, Instant};
    use iced::window::RedrawRequest;
    use iced::{Event, Rectangle, Size, mouse, window};

    let renderer = ();
    let viewport = Rectangle::with_size(Size::new(320., 120.));
    let mut tree = widget::Tree::new(&*widget);
    let node = widget.layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, viewport.size()),
    );
    widget.operate(
        &mut tree,
        Layout::new(&node),
        &renderer,
        &mut focusable::focus(id),
    );
    let base = Instant::now();
    let mut redraw = |now| {
        let mut messages = Vec::new();
        // Each runtime event has a fresh Shell: a previous blink request must
        // not leak into the idle frame and conceal that it stopped scheduling.
        let mut shell = Shell::new(&mut messages);
        widget.update(
            &mut tree,
            &Event::Window(window::Event::RedrawRequested(now)),
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut shell,
            &viewport,
        );
        shell.redraw_request()
    };

    let active_at = base + Duration::from_millis(1_200);
    let active_request = redraw(active_at);
    assert!(
        matches!(active_request, RedrawRequest::At(next) if next > active_at),
        "a focused caret must schedule its next blink while active: {active_request:?}",
    );
    assert_eq!(
        redraw(base + Duration::from_secs(11)),
        RedrawRequest::Wait,
        "an idle focused caret must stop requesting frames after ten seconds",
    );
}

#[cfg(debug_assertions)]
#[test]
fn text_input_caret_stops_requesting_redraws_after_idle() {
    let id = widget::Id::new("idle-caret-text-input");
    let mut input: iced::Element<'_, (), Theme, ()> = iced::widget::text_input("", "idle caret")
        .id(id.clone())
        .on_input(|_| ())
        .into();

    assert_idle_caret_stops_requesting_redraws(input.as_widget_mut(), id);
}

#[cfg(debug_assertions)]
#[test]
fn text_editor_caret_stops_requesting_redraws_after_idle() {
    let id = widget::Id::new("idle-caret-text-editor");
    let content = iced::widget::text_editor::Content::<()>::new();
    let mut editor: iced::Element<'_, (), Theme, ()> = iced::widget::text_editor(&content)
        .id(id.clone())
        .height(80.)
        .on_action(|_| ())
        .into();

    assert_idle_caret_stops_requesting_redraws(editor.as_widget_mut(), id);
}

#[cfg(windows)]
#[test]
fn dropdown_partial_redraws_preserve_unchanged_pixels() {
    use iced::advanced::{Layout, graphics::Viewport, mouse};
    use iced::overlay::menu;
    use resvg::tiny_skia::{Mask, Pixmap};

    let size = iced::Size::new(640., 480.);
    let bounds = iced::Rectangle::with_size(size);
    for theme in [Theme::Light, Theme::Dark] {
        for options in [
            vec![
                "JACS / ACS",
                "ACS Document 1996",
                "Nature",
                "RSC",
                "Angewandte",
                "SYNLETT / SYNTHESIS",
                "Manage styles…",
            ],
            vec![
                "Publication",
                "Presentation",
                "Pastel",
                "Jmol",
                "VESTA",
                "Manage themes…",
            ],
        ] {
            let mut renderer = iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(
                iced::Font::default(),
                iced::Pixels(16.),
            ));
            let mut state = menu::State::new();
            let mut hovered = Some(3);
            let class: menu::StyleFn<'_, Theme> = Box::new(dropdown_menu);
            let mut overlay =
                menu::Menu::new(&mut state, &options, &mut hovered, |_| (), None, &class)
                    .width(240.)
                    .padding([5, 8])
                    .overlay(
                        iced::Point::new(320., 80.),
                        bounds,
                        30.,
                        iced::Length::Shrink,
                    );
            let node = overlay.as_overlay_mut().layout(&renderer, size);
            overlay.as_overlay().draw(
                &mut renderer,
                &theme,
                &iced::advanced::renderer::Style::default(),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
            );
            // Like a hover redraw inside the menu: pixels outside the
            // damage must retain exactly their original color, including
            // the first row and the area around the menu border.
            let damage = iced::Rectangle {
                x: 330.,
                y: 180.,
                width: 220.,
                height: 30.,
            };
            let iced::Renderer::Secondary(mut renderer) = renderer else {
                panic!("partial-redraw regression requires the software renderer");
            };
            for scale in [1., 1.25, 2.] {
                let width = (size.width * scale) as u32;
                let height = (size.height * scale) as u32;
                let viewport = Viewport::with_physical_size(iced::Size::new(width, height), scale);
                let mut pixels = Pixmap::new(width, height).unwrap();
                let mut mask = Mask::new(width, height).unwrap();
                renderer.draw(
                    &mut pixels.as_mut(),
                    &mut mask,
                    &viewport,
                    &[bounds],
                    theme.palette().background,
                );
                let original = pixels.clone();
                for _ in 0..16 {
                    renderer.draw(
                        &mut pixels.as_mut(),
                        &mut mask,
                        &viewport,
                        &[damage],
                        theme.palette().background,
                    );
                }
                let physical_damage = damage * scale;
                let changed = pixels
                    .pixels()
                    .iter()
                    .zip(original.pixels())
                    .enumerate()
                    .filter(|(index, (actual, expected))| {
                        let point = iced::Point::new(
                            (*index % width as usize) as f32,
                            (*index / width as usize) as f32,
                        );
                        !physical_damage.contains(point) && actual != expected
                    })
                    .count();
                assert_eq!(
                    changed, 0,
                    "{} menu, {theme:?}, scale {scale}: pixels changed outside damage",
                    options[0]
                );
            }
        }
    }
}

#[test]
fn field_and_menu_roles_pass_on_both_interface_surfaces() {
    use iced::widget::pick_list;
    use reshiki::color_contrast::{OUTLINE_TARGET, TEXT_TARGET, contrast};
    let (mut app, _) = crate::app::App::new();
    for mode in Mode::ALL {
        for canvas in reshiki::canvas_theme::CanvasTheme::ALL {
            let _ = app.update(crate::app::Message::CanvasTheme(canvas));
            let _ = app.update(crate::app::Message::Appearance(mode));
            let theme = app.theme();
            for background in [theme.palette().background, surface(&theme, Color::WHITE)] {
                assert!(contrast(rgb(muted(&theme)), rgb(background)) >= TEXT_TARGET);
            }
            for status in [pick_list::Status::Active, pick_list::Status::Hovered] {
                let style = dropdown(&theme, status);
                let iced::Background::Color(bg) = style.background else {
                    panic!("solid field");
                };
                for ink in [style.text_color, style.placeholder_color] {
                    assert!(contrast(rgb(ink), rgb(bg)) >= TEXT_TARGET);
                }
                assert!(contrast(rgb(style.handle_color), rgb(bg)) >= 3.);
                let panel = panel_colors(&theme).panel;
                for background in [bg, theme.palette().background, panel] {
                    assert!(
                        contrast(rgb(style.border.color), rgb(background)) >= OUTLINE_TARGET,
                        "{mode} {status:?}: control border on {background:?}",
                    );
                }
            }
            let menu = dropdown_menu(&theme);
            let iced::Background::Color(bg) = menu.background else {
                panic!("solid menu");
            };
            let iced::Background::Color(selected) = menu.selected_background else {
                panic!("solid selection");
            };
            assert!(contrast(rgb(menu.text_color), rgb(bg)) >= TEXT_TARGET);
            assert!(contrast(rgb(menu.selected_text_color), rgb(selected)) >= TEXT_TARGET);
        }
    }
}

#[test]
fn display_colors_preserve_hue_and_alpha() {
    assert_eq!(color(true, Color::BLACK), Color::WHITE);
    assert_eq!(color(true, Color::WHITE), Color::BLACK);
    let red = Color::from_rgba8(180, 50, 55, 0.5);
    let shown = color(true, red);
    assert!(shown.r > shown.b && shown.b > shown.g);
    assert_eq!(shown.a, red.a);
    assert_eq!(color(false, red), red);
}

/// Escape closes an open pick list, as it does the app's own popovers, and is
/// left alone while the list is closed (#336).
#[tokio::test]
#[ignore = "Opt-in renderer input check"]
async fn escape_closes_an_open_pick_list() {
    use iced::advanced::renderer::Headless;
    use iced::keyboard::{self, Key, Modifiers, key};
    use iced::{Event, Size, mouse};
    use iced_runtime::{UserInterface, user_interface::Cache};

    #[derive(Debug, Clone, PartialEq)]
    enum Msg {
        Pick(&'static str),
        Open,
        Close,
    }
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("headless renderer");
    let size = Size::new(400., 300.);
    let mut cache = Cache::new();
    let mut send = |events: &[Event], cursor: mouse::Cursor| {
        // The status bar shows a hover hint with each list.
        let view = iced::widget::tooltip(
            close_on_escape(
                pick_list(["Publication", "Pastel"], Some("Publication"), Msg::Pick)
                    .on_open(Msg::Open)
                    .on_close(Msg::Close),
            ),
            "Color theme",
            iced::widget::tooltip::Position::Bottom,
        );
        let mut ui = UserInterface::build(view, size, std::mem::take(&mut cache), &mut renderer);
        let mut messages = Vec::new();
        let (_, statuses) = ui.update(
            events,
            cursor,
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
        // Remaining overlays are laid out again once the menu has gone.
        ui.draw(&mut renderer, &Theme::Light, &Default::default(), cursor);
        cache = ui.into_cache();
        (statuses[0], messages)
    };
    let escape = || {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(key::Named::Escape),
            modified_key: Key::Named(key::Named::Escape),
            physical_key: key::Physical::Code(key::Code::Escape),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        })
    };
    // Hovered throughout, so the hint shows beside the open menu.
    let at = iced::Point::new(10., 10.);
    let pointer = mouse::Cursor::Available(at);
    let moved = |position| Event::Mouse(mouse::Event::CursorMoved { position });
    let press = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let _ = send(&[moved(at)], pointer);
    let (_, opened) = send(&[press()], pointer);
    assert_eq!(opened, [Msg::Open]);
    // The open menu takes Escape, so nothing behind it acts on the key, and
    // the list closes on the redraw that follows.
    let (status, messages) = send(&[escape()], pointer);
    assert!(messages.is_empty());
    assert_eq!(status, iced::event::Status::Captured);
    let redraw = || {
        Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ))
    };
    let (_, closed) = send(&[redraw()], pointer);
    assert_eq!(closed, [Msg::Close]);
    // Closed: Escape reaches the app's own shortcut.
    let (status, ignored) = send(&[escape()], pointer);
    assert!(ignored.is_empty());
    assert_eq!(status, iced::event::Status::Ignored);

    // A click on the second item picks it, as a control for the batch below.
    let pastel = iced::Point::new(10., 77.);
    let on_pastel = mouse::Cursor::Available(pastel);
    let (_, opened) = send(&[press()], pointer);
    assert_eq!(opened, [Msg::Open]);
    let (_, picked) = send(&[moved(pastel), press()], on_pastel);
    assert!(picked.contains(&Msg::Pick("Pastel")), "{picked:?}");
    // A click queued after Escape in the same batch picks nothing: the list
    // closes once, and the current choice stays.
    let _ = send(&[moved(at)], pointer);
    let (_, opened) = send(&[press()], pointer);
    assert_eq!(opened, [Msg::Open]);
    let (_, batch) = send(&[escape(), moved(pastel), press()], on_pastel);
    let (_, closed) = send(&[redraw()], pointer);
    assert_eq!([batch, closed].concat(), [Msg::Close]);
}

/// Han forms follow the first preferred language that names a CJK language,
/// script or region; macOS lists an English interface in Japan as "en-JP".
#[test]
fn han_locale_follows_the_first_cjk_preferred_language_or_region() {
    for (preferred, locale) in [
        (&["en-JP", "ja-JP"][..], Some("ja")),
        (&["ja-JP"], Some("ja")),
        (&["en-US", "ja-JP"], Some("ja")),
        (&["en-US"], None),
        (&["zh-Hans-CN", "ja-JP"], Some("zh-CN")),
        (&["zh-Hant-TW"], Some("zh-TW")),
        (&["zh-Hant-HK"], Some("zh-HK")),
        (&["ko-KR"], Some("ko")),
        (&["ko-JP"], Some("ko")),
        (&["zh-Hans-HK"], Some("zh-CN")),
        (&["en-CN", "ja-JP"], Some("zh-CN")),
        (&["yue-Hant"], Some("zh-TW")),
        (&["zh-JP"], Some("zh-CN")),
    ] {
        assert_eq!(han_locale(preferred), locale, "{preferred:?}");
    }
}

/// Han-only interface text, such as a file name, falls back from the Latin
/// interface font by locale; only the exact locale "ja" gets Japanese forms.
#[cfg(target_os = "macos")]
#[test]
fn japanese_han_locale_sets_han_only_interface_text_in_japanese_forms() {
    use iced::advanced::graphics::text::{
        cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping},
        font_system,
    };
    let db = (font_system().write().unwrap().raw().db()).clone();
    let family = reshiki::style::ui_font_family();
    let face = |locale: &str| {
        let mut fonts = FontSystem::new_with_locale_and_db(locale.into(), db.clone());
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(14., 18.));
        let attrs = Attrs::new().family(Family::Name(family));
        buffer.set_text(&mut fonts, "化学", &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let id = buffer.layout_runs().next().unwrap().glyphs[0].font_id;
        (fonts.db().face(id).unwrap().families.iter())
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    let japanese = "Hiragino Sans".to_owned();
    assert_eq!(family, "Helvetica Neue");
    // Without the locale fix: cosmic-text 0.15 matches only "ja".
    for system in ["en-JP", "ja-JP"] {
        assert!(!face(system).contains(&japanese), "{system}");
    }
    let locale = han_locale(["en-JP", "ja-JP"]).unwrap();
    assert!(face(locale).contains(&japanese), "{:?}", face(locale));
}

#[test]
fn primary_buttons_keep_aa_text_contrast_in_both_themes() {
    use iced::widget::button::Status;
    use reshiki::color_contrast::{TEXT_MIN, contrast};
    for dark in [false, true] {
        let theme = theme(dark);
        assert_eq!(is_dark(&theme), dark);
        for status in [Status::Active, Status::Hovered, Status::Pressed] {
            let style = primary(&theme, status);
            let Some(iced::Background::Color(fill)) = style.background else {
                panic!("solid fill")
            };
            let ratio = contrast(rgb(style.text_color), rgb(fill));
            assert!(ratio >= TEXT_MIN, "dark={dark} {status:?}: {ratio:.2}");
        }
    }
}
