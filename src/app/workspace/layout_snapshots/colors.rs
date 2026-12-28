//! Reproduce the Color Studio review images with the application renderer.
//! Set RESHIKI_UI_QA_DIR and point RESHIKI_INCHI_HELPER at a built ReShiki
//! binary, then run the ignored color_studio_snapshots test.
use super::*;
use crate::app::{
    color_editor::{Action as EditColor, ColorModel},
    color_popover::{
        Action as Menu, Entry, Library, Part, StudioAction as Studio, Target as ColorTarget,
    },
    context_menu::{Action as Context, Page},
    graphics::{Action as Graphics, GradientChoice},
    settings_page::{Action as Settings, Section},
    theme_generator::{Action as ThemeAction, Target},
    typography::ColorScope,
};
use reshiki::{
    canvas_theme::{CanvasTheme, ColorTheme},
    engine::{ChemistryEngine, Request},
    graphics::{BracketSides, GraphicStyle},
    palette::{Color as Paint, Hue, Row as PaintRow},
};

#[tokio::test]
#[ignore = "Opt-in snapshots of the actual color picker, menus and theme editor"]
async fn color_studio_snapshots() {
    let directory = std::env::var_os("RESHIKI_UI_QA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("reshiki-color-studio"));
    std::fs::create_dir_all(&directory).unwrap();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .unwrap();
    let mut doc = App::new()
        .0
        .engine
        .execute(Request::import_smiles("Nc1ccc(C(=O)O)cc1"))
        .await
        .unwrap()
        .document
        .unwrap();
    doc.color_theme = ColorTheme::Presentation;
    let nitrogen = doc
        .atoms
        .iter()
        .find(|atom| atom.element == "N")
        .unwrap()
        .id;
    let bond = doc
        .bonds
        .iter()
        .find(|b| b.a == nitrogen || b.b == nitrogen)
        .unwrap();
    let selected = vec![bond.a, bond.b];
    // Right-click the outside edge of the OH label so the actual popup
    // leaves the molecule visible. Check the click hits the intended label.
    let oh = doc
        .atoms
        .iter()
        .max_by(|a, b| a.position.x.total_cmp(&b.position.x))
        .unwrap();
    let (start, end) = reshiki::scene::atom_label_ink_bounds(oh, &doc).unwrap();
    let at = World::new(end.x - 0.5, (start.y + end.y) / 2.);
    assert_eq!(reshiki::scene::atom_label_hit(&doc, at, 0.), Some(oh.id));
    let (lo, hi) = doc.bounds();
    let center = World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
    std::fs::write(
        directory.join("aminobenzoic-acid.rsk"),
        doc.file_json().unwrap(),
    )
    .unwrap();

    for (width, height) in [(1280, 820), crate::MIN_DESKTOP_PIXELS] {
        let size = Size::new(width as f32, height as f32);
        let mut scene = |name: &str, dark: bool, setup: &dyn Fn(&mut App)| {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.window_size = size;
            app.inspector_open = false;
            open(&mut app, doc.clone());
            app.tab.doc.canvas_theme = if dark {
                CanvasTheme::Dark
            } else {
                CanvasTheme::Light
            };
            app.tab.saved = app.tab.doc.clone();
            app.tab.camera.zoom = 2.;
            app.tab.camera.center = center;
            if width == crate::MIN_DESKTOP_PIXELS.0 {
                // Leave space to see the whole molecule beside the open picker.
                app.tab.camera.zoom = 1.75;
                app.tab.camera.center = center.offset(62., 0.);
            }
            app.appearance.mode = crate::appearance::Mode::MatchCanvas;
            let mut tree = Tree::empty();
            for msg in pass(&app, &mut renderer, &mut tree, size, None) {
                let _ = app.update(msg);
            }
            setup(&mut app);
            let output = directory.join(format!("{name}-{width}.png"));
            snapshot(&mut app, &mut renderer, size, &output);
        };
        for (name, dark, target) in [
            ("element", false, Target::Element("N".into())),
            ("platinum", false, Target::Element("Pt".into())),
            ("dark", true, Target::Element("N".into())),
            ("swatch", false, Target::Swatch(Hue::Blue, PaintRow::Strong)),
            ("tint", false, Target::Swatch(Hue::Teal, PaintRow::Tint)),
            (
                "tint-warning",
                false,
                Target::Swatch(Hue::Teal, PaintRow::Tint),
            ),
            ("orbital", true, Target::Phase(1)),
        ] {
            scene(name, dark, &|app| {
                if name == "platinum" {
                    app.save_color("Ocean".into(), [22, 107, 155]);
                    app.save_color("Copper".into(), [176, 78, 42]);
                    app.tab.doc.remember_color([21, 114, 97]);
                    app.tab.doc.bonds[0].color = Paint::Palette(Hue::Teal, PaintRow::Strong);
                    app.tab.doc.bonds[1].color = Paint::Custom([132, 64, 126]);
                }
                for action in [
                    ThemeAction::EditColor(target.clone()),
                    ThemeAction::Name("Marine".into()),
                    ThemeAction::Color(EditColor::SetHue(191_f64.to_radians())),
                    ThemeAction::Color(EditColor::SetChroma(0.084)),
                ] {
                    let _ = app.update(Message::ThemeGenerator(action));
                }
                if name == "tint-warning" {
                    for action in [EditColor::HexInput("#303030".into()), EditColor::HexSubmit] {
                        let _ = app.update(Message::ThemeGenerator(ThemeAction::Color(action)));
                    }
                }
                assert!(app.theme_library.editor.is_some());
            });
        }
        for name in ["right-click", "color-options"] {
            scene(name, false, &|app| {
                if name == "color-options" {
                    app.set_selection(vec![oh.id]);
                    app.apply_selection_color(Paint::Custom([12, 116, 105]));
                }
                app.edit(Edit::ContextMenu {
                    position: app
                        .tab
                        .camera
                        .screen(at, Rectangle::with_size(app.viewport)),
                    at,
                    selected: vec![oh.id],
                    hit: vec![oh.id],
                });
                if name == "color-options" {
                    let _ = app.update(Message::ContextMenu(Context::Page(Page::Color)));
                }
            });
        }
        for (name, mode) in [
            ("ink", ColorModel::Oklch),
            ("bond", ColorModel::Oklch),
            ("unlocked", ColorModel::Oklch),
            ("picker-saved", ColorModel::Oklch),
            ("applied", ColorModel::Oklch),
            ("naming", ColorModel::Oklch),
            ("rgb", ColorModel::Rgb),
        ] {
            scene(name, false, &|app| {
                let _ = app.update(Message::ColorStudio(Studio::Edit {
                    scope: ColorScope::Bonds,
                    only: Some(selected.clone()),
                }));
                if name == "ink" {
                    return;
                }
                let color = if matches!(name, "bond" | "applied") {
                    [
                        EditColor::SetHue(256_f64.to_radians()),
                        EditColor::SetChroma(0.145),
                    ]
                } else {
                    [EditColor::HexInput("#195CAD".into()), EditColor::HexSubmit]
                };
                for action in color.into_iter().chain([EditColor::SetModel(mode)]) {
                    let _ = app.update(Message::ColorStudio(Studio::Editor(action)));
                }
                if name == "applied" {
                    let _ = app.update(Message::ColorStudio(Studio::Apply));
                    app.set_selection(vec![]);
                    let updated = app
                        .tab
                        .doc
                        .bond_between(selected[0], selected[1])
                        .unwrap()
                        .1;
                    let Paint::Custom(rgb) = updated.color else {
                        panic!("the selected bond should have a custom color")
                    };
                    assert!((reshiki::color_contrast::Oklch::from_rgb(rgb).l - 0.5).abs() < 0.005);
                    return;
                } else if name == "unlocked" {
                    let _ = app.update(Message::ColorStudio(Studio::Editor(EditColor::ToggleLock)));
                } else if name == "picker-saved" {
                    app.save_color("Ocean".into(), [22, 107, 155]);
                    let _ = app.update(Message::ColorStudio(Studio::Library(Library::Saved)));
                } else if name == "naming" {
                    for action in [
                        Studio::BeginSave([25, 92, 173]),
                        Studio::Name("Ocean".into()),
                    ] {
                        let _ = app.update(Message::ColorStudio(action));
                    }
                }
                assert!(app.style_menu.is_some());
            });
        }
        scene("bond-well", false, &|app| {
            app.inspector_open = true;
            app.tool = Tool::Select;
            app.set_selection(selected.clone());
            app.save_color("Ocean".into(), [22, 107, 155]);
            let _ = app.update(Message::ColorStudio(Studio::Pick(ColorTarget::Entry(
                Entry::Bond,
            ))));
            let _ = app.update(Message::ColorStudio(Studio::Library(Library::Saved)));
        });
        for name in ["shape", "gradient-well"] {
            scene(name, false, &|app| {
                app.tool = Tool::Select;
                app.tab.doc.graphics.push(Graphic::dragged(
                    101,
                    GraphicKind::Rectangle,
                    World::new(-145., -86.),
                    World::new(-56., -40.),
                    GraphicStyle {
                        stroke: Paint::Palette(Hue::Blue, PaintRow::Strong),
                        fill: Some(Paint::Palette(Hue::Teal, PaintRow::Tint)),
                        ..Default::default()
                    },
                    BracketSides::Both,
                    false,
                ));
                app.set_selection(vec![101]);
                let action = if name == "gradient-well" {
                    app.inspector_open = true;
                    let _ = app.update(Message::Graphics(Graphics::Gradient(
                        GradientChoice::Linear,
                    )));
                    Studio::Pick(ColorTarget::Entry(Entry::Shape(Part::Gradient)))
                } else {
                    Studio::Edit {
                        scope: ColorScope::Fill,
                        only: Some(vec![101]),
                    }
                };
                let _ = app.update(Message::ColorStudio(action));
            });
        }
        scene("compact", false, &|app| {
            app.inspector_open = true;
            app.tool = Tool::Select;
            app.set_selection(app.tab.doc.all_ids());
            let _ = app.update(Message::StyleMenu(Menu::Color));
        });
        scene("saved", false, &|app| {
            app.set_selection(selected.clone());
            for (name, rgb) in [
                ("Ocean", [22, 107, 155]),
                ("Copper", [176, 78, 42]),
                ("Pine", [21, 114, 97]),
                ("Plum", [132, 64, 126]),
            ] {
                app.save_color(name.into(), rgb);
            }
            let _ = app.update(Message::StyleMenu(Menu::Color));
            let _ = app.update(Message::ColorStudio(Studio::Library(Library::Saved)));
        });
        scene("document", true, &|app| {
            let blue = Paint::Palette(Hue::Blue, PaintRow::Strong);
            app.tab.doc.bonds[0].color = blue;
            app.tab.doc.bonds[1].color = Paint::Custom([138, 215, 204]);
            app.tab.doc.bonds[2].color = blue;
            let ids = app.tab.doc.all_ids();
            reshiki::ring_fills::apply(
                &mut app.tab.doc,
                &ids,
                Some(Paint::Palette(Hue::Teal, PaintRow::Tint)),
            );
            app.set_selection(selected.clone());
            let _ = app.update(Message::StyleMenu(Menu::Color));
            let _ = app.update(Message::ColorStudio(Studio::Library(Library::Document)));
        });
        scene("replace", false, &|app| {
            let blue = Paint::Palette(Hue::Blue, PaintRow::Strong);
            for bond in app.tab.doc.bonds.iter_mut().take(4) {
                bond.color = blue;
            }
            app.set_selection(selected.clone());
            let _ = app.update(Message::ColorStudio(Studio::Pick(ColorTarget::Uses(blue))));
            let _ = app.update(Message::ColorStudio(Studio::Editor(EditColor::HexInput(
                "#00766C".into(),
            ))));
        });
        scene("background", false, &|app| {
            let _ = app.update(Message::Settings(Settings::Open(Some(Section::CopyExport))));
            let _ = app.update(Message::Settings(Settings::AddColor));
            let _ = app.update(Message::ColorStudio(Studio::Background));
        });
    }
}
