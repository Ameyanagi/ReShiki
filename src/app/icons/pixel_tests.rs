//! Capture every icon glyph once, then compare candidate pixels against that
//! baseline on the same machine, backend and fonts.
use super::*;
use iced::advanced::Renderer as _;
use iced::advanced::graphics::geometry::Renderer as _;
use iced::advanced::renderer::Headless;
use iced::widget::canvas::Program;
use iced::{Size, Vector};
use std::collections::{BTreeMap, BTreeSet};

/// Family of every icon. Adding a variant breaks this match; extend
/// all_icons() and expected_counts() too.
fn family(icon: Icon) -> &'static str {
    match icon {
        Icon::Sun => "sun",
        Icon::Moon => "moon",
        Icon::ColorTiles(_) => "color-tiles",
        Icon::TextAlign(_) => "text-align",
        Icon::LabelAlign(_) => "label-align",
        Icon::Tool(tool) => tool_family(tool),
        Icon::Ring(..) => "ring",
        Icon::Arrow(_) => "arrow",
        Icon::New => "new",
        Icon::NewFolder => "new-folder",
        Icon::Open => "open",
        Icon::Save => "save",
        Icon::SaveAs => "save-as",
        Icon::Assistant(_) => "assistant",
        Icon::Check => "check",
        Icon::Cleanup => "cleanup",
        Icon::Trash => "trash",
        Icon::Copy => "copy",
        Icon::Eyedropper => "eyedropper",
        Icon::Undo => "undo",
        Icon::Redo => "redo",
        Icon::Import => "import",
        Icon::Export => "export",
        Icon::Inspector => "inspector",
        Icon::DockBottom => "dock-bottom",
        Icon::DockRight => "dock-right",
        Icon::Play => "play",
        Icon::Pause => "pause",
        Icon::ChevronUp => "chevron-up",
        Icon::ChevronDown => "chevron-down",
        Icon::Close => "close",
        Icon::Keyboard => "keyboard",
        Icon::Settings => "settings",
        Icon::More => "more",
        Icon::Lock(_) => "lock",
        Icon::Cloud => "cloud",
        Icon::History => "history",
        Icon::Eye => "eye",
        Icon::Search => "search",
        Icon::Tiles => "tiles",
        Icon::Tree => "tree",
        Icon::File => "file",
        Icon::Folder => "folder",
        Icon::Pin => "pin",
        Icon::ModelStyle(_) => "model-style",
    }
}

/// Family of every tool. Adding a variant breaks this match; extend
/// all_icons() and expected_counts() too.
fn tool_family(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "tool-select",
        Tool::Lasso => "tool-lasso",
        Tool::Tilt => "tool-tilt",
        Tool::MsScissors => "tool-ms-scissors",
        Tool::StretchBond { .. } => "tool-stretch",
        Tool::Chain(_) => "tool-chain",
        Tool::Bond(_) => "tool-bond",
        Tool::StyledBond(_) => "tool-styled-bond",
        Tool::Wedge => "tool-wedge",
        Tool::Hash => "tool-hash",
        Tool::Wavy => "tool-wavy",
        Tool::Atom => "tool-atom",
        Tool::Ring => "tool-ring",
        Tool::RingPreset(_) => "tool-ring-preset",
        Tool::Template => "tool-template",
        Tool::Arrow => "tool-arrow",
        Tool::Text => "tool-text",
        Tool::Erase => "tool-erase",
        Tool::Graphic(_) => "tool-graphic",
        Tool::EditPoints => "tool-edit-points",
        Tool::Equipment => "tool-equipment",
        Tool::Icons => "tool-icons",
    }
}

fn all_icons() -> Vec<(String, Icon)> {
    let mut icons: Vec<(String, Icon)> = [
        Icon::Sun,
        Icon::Moon,
        Icon::New,
        Icon::NewFolder,
        Icon::Open,
        Icon::Save,
        Icon::SaveAs,
        Icon::Check,
        Icon::Cleanup,
        Icon::Trash,
        Icon::Copy,
        Icon::Eyedropper,
        Icon::Undo,
        Icon::Redo,
        Icon::Import,
        Icon::Export,
        Icon::Inspector,
        Icon::DockBottom,
        Icon::DockRight,
        Icon::Play,
        Icon::Pause,
        Icon::ChevronUp,
        Icon::ChevronDown,
        Icon::Close,
        Icon::Keyboard,
        Icon::Settings,
        Icon::More,
        Icon::Cloud,
        Icon::History,
        Icon::Eye,
        Icon::Search,
        Icon::Tiles,
        Icon::Tree,
        Icon::File,
        Icon::Folder,
        Icon::Pin,
    ]
    .into_iter()
    .map(|icon| (family(icon).to_string(), icon))
    .collect();
    icons.extend([false, true].map(|soft| (format!("color-tiles-{soft}"), Icon::ColorTiles(soft))));
    icons.extend(
        [
            reshiki::typography::TextAlign::Left,
            reshiki::typography::TextAlign::Center,
            reshiki::typography::TextAlign::Right,
            reshiki::typography::TextAlign::Justified,
        ]
        .map(|align| (format!("text-align-{align:?}"), Icon::TextAlign(align))),
    );
    icons.extend(
        reshiki::abbreviations::LabelAlignment::ALL
            .map(|align| (format!("label-align-{align:?}"), Icon::LabelAlign(align))),
    );
    icons.extend(
        [false, true].map(|working| (format!("assistant-{working}"), Icon::Assistant(working))),
    );
    icons.extend([false, true].map(|locked| (format!("lock-{locked}"), Icon::Lock(locked))));
    icons.extend(
        reshiki::models3d::Style::ALL
            .map(|style| (format!("model-style-{style:?}"), Icon::ModelStyle(style))),
    );
    for size in 3..=8 {
        for aromatic in [false, true] {
            icons.push((
                format!("ring-{size}-{aromatic}"),
                Icon::Ring(size, aromatic),
            ));
        }
    }
    icons.extend(
        reshiki::arrows::Preset::ALL
            .iter()
            .map(|&preset| (format!("arrow-{preset:?}"), Icon::Arrow(preset))),
    );
    let mut tools = vec![
        Tool::Select,
        Tool::Lasso,
        Tool::Tilt,
        Tool::MsScissors,
        Tool::StretchBond {
            fixed: 1,
            moving: 2,
        },
        Tool::Wedge,
        Tool::Hash,
        Tool::Wavy,
        Tool::Atom,
        Tool::Ring,
        Tool::Template,
        Tool::Arrow,
        Tool::Text,
        Tool::Erase,
        Tool::EditPoints,
        Tool::Equipment,
        Tool::Icons,
    ];
    tools.extend(
        [
            reshiki::chains::ChainMode::Straight,
            reshiki::chains::ChainMode::Snaking,
        ]
        .map(Tool::Chain),
    );
    tools.extend([1, 2, 3].map(Tool::Bond));
    tools.extend(reshiki::bonds::BondPreset::ALL.map(Tool::StyledBond));
    tools.extend(
        reshiki::rings::Preset::ALL
            .iter()
            .map(|&preset| Tool::RingPreset(preset)),
    );
    tools.extend(reshiki::graphics::GraphicKind::DRAWABLE.map(Tool::Graphic));
    tools.extend(
        reshiki::scientific::SymbolKind::ALL
            .iter()
            .map(|&symbol| Tool::Graphic(reshiki::graphics::GraphicKind::Symbol(symbol))),
    );
    tools.extend(
        reshiki::scientific::OrbitalKind::ALL
            .iter()
            .map(|&orbital| Tool::Graphic(reshiki::graphics::GraphicKind::Orbital(orbital))),
    );
    tools.push(Tool::Graphic(reshiki::graphics::GraphicKind::Picture));
    icons.extend(tools.into_iter().map(|tool| {
        let debug = format!("{tool:?}");
        let parts: Vec<&str> = debug
            .split(|c: char| !c.is_alphanumeric())
            .filter(|part| !part.is_empty())
            .collect();
        (format!("tool-{}", parts.join("_")), Icon::Tool(tool))
    }));
    icons
}

fn expected_counts() -> BTreeMap<&'static str, usize> {
    let mut counts: BTreeMap<&'static str, usize> = [
        "sun",
        "moon",
        "new",
        "new-folder",
        "open",
        "save",
        "save-as",
        "check",
        "cleanup",
        "trash",
        "copy",
        "eyedropper",
        "undo",
        "redo",
        "import",
        "export",
        "inspector",
        "dock-bottom",
        "dock-right",
        "play",
        "pause",
        "chevron-up",
        "chevron-down",
        "close",
        "keyboard",
        "more",
        "cloud",
        "history",
        "eye",
        "search",
        "tiles",
        "tree",
        "file",
        "folder",
        "pin",
        "tool-select",
        "tool-lasso",
        "tool-tilt",
        "tool-ms-scissors",
        "tool-wedge",
        "tool-hash",
        "tool-wavy",
        "tool-atom",
        "tool-ring",
        "tool-template",
        "tool-arrow",
        "tool-text",
        "tool-erase",
        "tool-edit-points",
        "tool-equipment",
        "tool-icons",
        "tool-stretch",
    ]
    .into_iter()
    .map(|family| (family, 1))
    .collect();
    counts.extend([
        ("color-tiles", 2),
        ("text-align", 4),
        ("label-align", 5),
        ("assistant", 2),
        ("lock", 2),
        ("settings", 1),
        ("model-style", 5),
        ("ring", 12),
        ("arrow", reshiki::arrows::Preset::ALL.len()),
        ("tool-chain", 2),
        ("tool-bond", 3),
        ("tool-styled-bond", reshiki::bonds::BondPreset::ALL.len()),
        ("tool-ring-preset", reshiki::rings::Preset::ALL.len()),
        (
            "tool-graphic",
            reshiki::graphics::GraphicKind::DRAWABLE.len()
                + reshiki::scientific::SymbolKind::ALL.len()
                + reshiki::scientific::OrbitalKind::ALL.len()
                + 1,
        ),
    ]);
    counts
}

#[test]
fn icon_fixtures_cover_every_variant() {
    let icons = all_icons();
    let labels: BTreeSet<&str> = icons.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels.len(), icons.len(), "icon labels must be unique");
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, icon) in &icons {
        *counts.entry(family(*icon)).or_insert(0) += 1;
    }
    assert_eq!(counts, expected_counts());
    assert_eq!(icons.len(), 169);
}

fn render(
    renderer: &mut Renderer,
    logical: f32,
    physical: u32,
    scale: f32,
    theme: &Theme,
    draw: impl Fn(&Renderer) -> Vec<Geometry>,
) -> Vec<u8> {
    renderer.reset(Rectangle::with_size(Size::new(logical, logical)));
    let geometries = draw(&*renderer);
    for geometry in geometries {
        renderer.draw_geometry(geometry);
    }
    Headless::screenshot(
        renderer,
        Size::new(physical, physical),
        scale,
        theme.palette().background,
    )
}

fn check_icon_pixels(
    dir: &std::path::Path,
    name: &str,
    width: usize,
    pixels: &[u8],
    capture: bool,
) -> Option<String> {
    let path = dir.join(format!("{name}.rgba"));
    let mismatch = if capture {
        std::fs::write(&path, pixels)
            .unwrap_or_else(|error| panic!("Write baseline {}: {error}", path.display()));
        None
    } else {
        let expected = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("Read baseline {}: {error}", path.display()));
        if pixels.len() == expected.len() {
            let different = pixels.iter().zip(&expected).filter(|(a, b)| a != b).count();
            pixels
                .iter()
                .zip(&expected)
                .position(|(a, b)| a != b)
                .map(|i| {
                    let pixel = i / 4;
                    let at = pixel * 4..pixel * 4 + 4;
                    format!(
                        "{name}: {different} different channels; first pixel ({}, {}), actual {:?}, expected {:?}",
                        pixel % width,
                        pixel / width,
                        &pixels[at.clone()],
                        &expected[at]
                    )
                })
        } else {
            Some(format!(
                "{name}: {} bytes, expected {}",
                pixels.len(),
                expected.len()
            ))
        }
    };
    println!(
        "PIXEL,{name},{} bytes,{}",
        pixels.len(),
        if capture {
            "captured"
        } else if mismatch.is_some() {
            "MISMATCH"
        } else {
            "matched"
        }
    );
    mismatch
}

#[tokio::test]
#[ignore = "Icon baseline/candidate pixels; requires a headless renderer and artifact directory"]
async fn manual_icon_glyphs_match_captured_baseline() {
    let dir = std::path::PathBuf::from(
        std::env::var("RESHIKI_CANVAS_PIXELS")
            .expect("Set RESHIKI_CANVAS_PIXELS to the baseline artifact directory"),
    )
    .join("icons");
    let capture = std::env::var("RESHIKI_CANVAS_CAPTURE_BASELINE").as_deref() == Ok("1");
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let icons = all_icons();
    let labels: Vec<&str> = icons.iter().map(|(label, _)| label.as_str()).collect();
    let metadata = serde_json::json!({
        "renderer": renderer.name(),
        "backend": backend,
        "font": reshiki::style::ui_font_family(),
        "labels": labels,
        "themes": ["light", "dark"],
        "blank": [],
        "configs": [
            {"name": "glyph", "logical": 24, "physical": 24, "scale": 1, "inks": ["enabled", "disabled"]},
            {"name": "button", "logical": 36, "physical": 72, "scale": 2, "offset": 6, "inks": ["enabled"]},
            {"name": "lock20", "logical": 20, "physical": 20, "scale": 1, "inks": ["enabled"], "labels": ["lock-false", "lock-true"]},
        ],
    });
    if capture {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("metadata.json"),
            serde_json::to_vec_pretty(&metadata).unwrap(),
        )
        .unwrap();
    } else {
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(
            metadata, expected,
            "Use the same renderer, fonts and fixtures as the baseline"
        );
    }
    let configs = [
        ("glyph", 24., 24, 1., vec![true, false]),
        ("button", 36., 72, 2., vec![true]),
        ("lock20", 20., 20, 1., vec![true]),
    ];
    let mut images = 0;
    let mut mismatches = Vec::new();
    for (config, logical, physical, scale, inks) in configs {
        for (theme_name, theme) in [("light", Theme::Light), ("dark", Theme::Dark)] {
            for (label, icon) in &icons {
                if config == "lock20" && !matches!(icon, Icon::Lock(_)) {
                    continue;
                }
                for &enabled in &inks {
                    let ink = if enabled { "enabled" } else { "disabled" };
                    let glyph = Glyph(*icon, enabled);
                    let draw = |r: &Renderer| {
                        if config == "button" {
                            let mut frame =
                                crate::canvas::layered::Frame::new(r, Size::new(36., 36.))
                                    .with_theme(&theme);
                            frame.translate(Vector::new(6., 6.));
                            glyph.paint(&mut frame, &theme);
                            frame.finish()
                        } else {
                            <Glyph as Program<()>>::draw(
                                &glyph,
                                &(),
                                r,
                                &theme,
                                Rectangle::with_size(Size::new(logical, logical)),
                                mouse::Cursor::Unavailable,
                            )
                        }
                    };
                    let name = format!("{config}-{theme_name}-{ink}-{label}");
                    let pixels = render(&mut renderer, logical, physical, scale, &theme, draw);
                    let warm = render(&mut renderer, logical, physical, scale, &theme, draw);
                    assert!(pixels == warm, "{name}: cold/warm rendering differs");
                    let (rgba, _) = pixels.as_chunks::<4>();
                    let blank = rgba.iter().all(|p| p[..] == pixels[..4]);
                    assert!(!blank, "{name}: blank output");
                    mismatches.extend(check_icon_pixels(
                        &dir,
                        &name,
                        physical as usize,
                        &pixels,
                        capture,
                    ));
                    images += 1;
                }
            }
        }
    }
    assert_eq!(images, icons.len() * 6 + 4);
    assert!(
        mismatches.is_empty(),
        "{} icon images differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[tokio::test]
#[ignore = "Batched clipped-mesh MSAA resolve regression (#1120); requires a headless wgpu backend"]
async fn batched_wgpu_glyphs_keep_earlier_clipped_icons() {
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("wgpu"))
            .await
            .expect("wgpu headless renderer");
    let (width, height, cell) = (128_u32, 48_u32, 24_u32);
    // Single nonzero-origin layer (no with_layer) so every translated glyph
    // shares one MSAA triangle batch and tests resolve scissor widening.
    renderer.reset(Rectangle::new(Point::new(12., 8.), Size::new(104., 32.)));
    let items = [
        ("new", Icon::New, 16_u32, 12_u32),
        ("save", Icon::Save, 52_u32, 12_u32),
        ("copy", Icon::Copy, 88_u32, 12_u32),
    ];
    for (_, icon, x, y) in items {
        let geometries = <Glyph as Program<()>>::draw(
            &Glyph(icon, true),
            &(),
            &renderer,
            &Theme::Light,
            Rectangle::with_size(Size::new(cell as f32, cell as f32)),
            mouse::Cursor::Unavailable,
        );
        renderer.with_translation(Vector::new(x as f32, y as f32), |renderer| {
            for geometry in geometries {
                renderer.draw_geometry(geometry);
            }
        });
    }
    let pixels = Headless::screenshot(&mut renderer, Size::new(width, height), 1., Color::WHITE);
    let (rgba, _) = pixels.as_chunks::<4>();
    for (name, _, x0, y0) in items {
        let mut ink = 0_usize;
        for y in y0..y0 + cell {
            for x in x0..x0 + cell {
                let idx = (y * width + x) as usize;
                if let Some(&[r, g, b, _]) = rgba.get(idx)
                    && (r < 220 || g < 220 || b < 220)
                {
                    ink += 1;
                }
            }
        }
        assert!(
            ink >= 20,
            "{name} cell at ({x0}, {y0}) lost ink in batched wgpu frame: only {ink} non-white pixels"
        );
    }
}
