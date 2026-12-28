use super::*;
use reshiki::style::units::Unit;

#[test]
fn animation_playback_defaults_and_survives_reload() {
    use crate::app::animation::{PlaybackMode, PlaybackSpeed};
    use crate::app::profile_animation::Motion;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"energy_unit":"kj_per_mol"}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert_eq!(settings.playback_mode, PlaybackMode::Loop);
    assert_eq!(settings.playback_speed, PlaybackSpeed::Normal);
    assert_eq!(settings.profile_motion, Motion::Steps);
    settings.playback_mode = PlaybackMode::BackAndForth;
    settings.playback_speed = PlaybackSpeed::Half;
    for motion in [Motion::Smooth, Motion::Steps] {
        settings.profile_motion = motion;
        settings.save_to(&path).unwrap();
        let saved = Settings::load_from(&path);
        assert_eq!(saved.playback_mode, PlaybackMode::BackAndForth);
        assert_eq!(saved.playback_speed, PlaybackSpeed::Half);
        assert_eq!(saved.profile_motion, motion);
        assert_eq!(saved.energy_unit, EnergyUnit::KjPerMol);
    }
}

#[test]
fn drawing_units_preserve_legacy_and_unrelated_preferences() {
    for json in [
        r#"{"mode":"dark","arrange_controls":false}"#,
        r#"{"mode":"dark","arrange_controls":false,"drawing_style_unit":"future-unit"}"#,
    ] {
        let settings: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(settings.drawing_style_unit, Unit::Points);
        assert_eq!(settings.mode, Mode::Dark);
        assert!(!settings.arrange_controls);
    }
    for unit in Unit::ALL {
        let settings = Settings {
            drawing_style_unit: unit,
            ..Default::default()
        };
        let saved = serde_json::to_vec(&settings).unwrap();
        let loaded: Settings = serde_json::from_slice(&saved).unwrap();
        assert_eq!(loaded.drawing_style_unit, unit);
    }
}

#[test]
fn appearance_preferences_survive_file_reload_independently() {
    use reshiki::canvas_theme::CanvasTheme;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings/appearance.json");
    for mode in Mode::ALL {
        for canvas_theme in CanvasTheme::ALL {
            let settings = Settings {
                mode,
                canvas_theme,
                arrange_controls: false,
                smart_guides: false,
                iupac_style_notes: true,
                two_decimal_weight: true,
                name_typography: false,
                write_unknown_stereo: true,
                export_editable_drawing: true,
                export_svg_live_text: true,
                drawing_style_unit: Unit::Millimetres,
                ..Default::default()
            };
            settings.save_to(&path).unwrap();
            let loaded = Settings::load_from(&path);
            assert_eq!(loaded.mode, mode);
            assert_eq!(loaded.canvas_theme, canvas_theme);
            assert!(!loaded.arrange_controls && !loaded.smart_guides);
            assert!(loaded.iupac_style_notes);
            assert!(loaded.two_decimal_weight);
            assert!(!loaded.name_typography);
            assert!(loaded.write_unknown_stereo);
            assert!(loaded.export_editable_drawing);
            assert!(loaded.export_svg_live_text);
            assert_eq!(loaded.drawing_style_unit, Unit::Millimetres);
        }
    }
}

#[test]
fn remembered_and_fixed_drawing_preferences_survive_file_reload_independently() {
    use reshiki::{canvas_theme::ColorTheme, document_styles::Preset};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"mode":"dark"}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(settings.default_journal_preset.is_none());
    assert!(settings.default_color_theme.is_none());
    let mut imported = Preset::Nature.style();
    imported.name = "Lab".into();
    settings.default_journal_preset = Some(JournalPresetDefault::Custom(imported.name.clone()));
    settings.custom_journal_styles.push(imported);
    settings.default_style_file = Some("style-lab.reshiki-style".into());
    settings.last_drawing_style = Some(Preset::Rsc.style());
    settings.default_color_theme = Some(ColorThemeDefault::Builtin(ColorTheme::Jmol));
    settings.last_color_theme = Some(ColorThemeDefault::Library {
        id: "soft-jmol".into(),
        name: "Soft Jmol".into(),
    });
    settings.save_to(&path).unwrap();
    assert!(Settings::load_from(&path) == settings);

    settings.custom_journal_styles[0].bond_length_pt = -1.;
    settings.save_to(&path).unwrap();
    let loaded = Settings::load_from(&path);
    // The style library skips it, without losing what the file holds.
    assert_eq!(loaded.custom_journal_styles, settings.custom_journal_styles);
    assert_eq!(
        loaded.default_journal_preset,
        settings.default_journal_preset
    );
    assert_eq!(loaded.last_drawing_style, settings.last_drawing_style);
    assert_eq!(loaded.mode, Mode::Dark);
}

#[test]
fn keyboard_drawing_starts_on_and_its_preference_survives_reload() {
    assert!(Settings::default().keyboard_drawing);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"mode":"dark"}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(settings.keyboard_drawing);
    settings.keyboard_drawing = false;
    settings.save_to(&path).unwrap();
    assert!(!Settings::load_from(&path).keyboard_drawing);
}

#[test]
fn molecular_weight_precision_defaults_to_three_decimals_and_survives_reload() {
    assert!(!Settings::default().two_decimal_weight);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"mode":"dark","smart_guides":false}"#).unwrap();
    let legacy = Settings::load_from(&path);
    assert!(!legacy.two_decimal_weight);
    assert!(!legacy.smart_guides);
    assert_eq!(legacy.mode, Mode::Dark);

    let mut settings = legacy;
    for two_decimal_weight in [true, false] {
        settings.two_decimal_weight = two_decimal_weight;
        settings.save_to(&path).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.two_decimal_weight, two_decimal_weight);
        assert!(!loaded.smart_guides);
        assert_eq!(loaded.mode, Mode::Dark);
    }
}

#[test]
fn editable_png_export_defaults_on_and_survives_reload() {
    assert!(Settings::default().export_editable_drawing);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"mode":"dark","smart_guides":false}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(settings.export_editable_drawing);
    for editable in [false, true] {
        settings.export_editable_drawing = editable;
        settings.save_to(&path).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.export_editable_drawing, editable);
        assert_eq!(loaded.mode, Mode::Dark);
        assert!(!loaded.smart_guides);
    }
}

#[test]
fn svg_live_text_defaults_off_and_survives_reload() {
    assert!(!Settings::default().export_svg_live_text);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"mode":"dark","smart_guides":false}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(!settings.export_svg_live_text);
    for live_text in [true, false] {
        settings.export_svg_live_text = live_text;
        settings.save_to(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["export_svg_live_text"], live_text);
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.export_svg_live_text, live_text);
        assert_eq!(loaded.mode, Mode::Dark);
        assert!(!loaded.smart_guides);
        assert!(loaded.export_editable_drawing);
    }
}

#[test]
fn older_preferences_keep_interface_choice_and_default_to_light_canvas() {
    use reshiki::canvas_theme::CanvasTheme;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    for (json, expected) in [
        (r#"{"dark":true}"#, Mode::Dark),
        (r#"{"dark":false}"#, Mode::Light),
        (r#"{"mode":"match_canvas"}"#, Mode::MatchCanvas),
        (r#"{"mode":"light","dark":true}"#, Mode::Light),
        (r#"{"mode":"dark","smart_guides":false}"#, Mode::Dark),
    ] {
        std::fs::write(&path, json).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.mode, expected, "{json}");
        assert_eq!(loaded.canvas_theme, CanvasTheme::Light);
        assert!(!loaded.iupac_style_notes);
        assert!(loaded.name_typography);
        assert!(!loaded.write_unknown_stereo);
    }
    for invalid in ["", "not JSON", r#"{"canvas_theme":"future-mode"}"#] {
        std::fs::write(&path, invalid).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.mode, Mode::MatchCanvas);
        assert_eq!(loaded.canvas_theme, CanvasTheme::Light);
    }
    std::fs::remove_file(&path).unwrap();
    assert_eq!(Settings::load_from(&path).canvas_theme, CanvasTheme::Light);
}

#[test]
fn an_unwritable_preference_destination_reports_failure() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("file-not-directory");
    std::fs::write(&parent, "keep this file").unwrap();
    let settings = Settings {
        canvas_theme: reshiki::canvas_theme::CanvasTheme::Dark,
        ..Default::default()
    };
    let path = parent.join("appearance.json");
    assert!(settings.save_to(&path).is_err());
    assert_eq!(std::fs::read_to_string(&parent).unwrap(), "keep this file");
    std::fs::remove_file(&parent).unwrap();
    settings.save_to(&path).unwrap();
    assert_eq!(
        Settings::load_from(&path).canvas_theme,
        settings.canvas_theme
    );
}

#[test]
fn unreadable_preferences_are_set_aside_before_a_save_replaces_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    let newer = br#"{"mode":"a-mode-from-a-newer-build","smart_guides":false}"#;
    std::fs::write(&path, newer).unwrap();
    let loaded = Settings::load_from(&path);
    assert_eq!(loaded.mode, Mode::default());
    // Loading alone leaves the newer build's file in place.
    assert_eq!(std::fs::read(&path).unwrap(), newer);
    loaded.save_to(&path).unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("appearance.json.bad")).unwrap(),
        newer
    );

    // Saving over a readable file or a missing one keeps no copy.
    std::fs::remove_file(dir.path().join("appearance.json.bad")).unwrap();
    loaded.save_to(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    loaded.save_to(&path).unwrap();
    assert!(!dir.path().join("appearance.json.bad").exists());
}

#[test]
fn picture_backgrounds_default_to_todays_behaviour_and_survive_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    // A file from before the background preferences.
    std::fs::write(&path, r#"{"mode":"dark","export_editable_drawing":false}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert_eq!(settings.copy_background, Background::Transparent);
    assert_eq!(settings.export_background, Background::Canvas);
    assert!(settings.background_colors.is_empty());
    assert!(!settings.export_editable_drawing);
    settings.copy_background = Background::Custom;
    settings.export_background = Background::Black;
    settings.custom_background = [30, 42, 68];
    settings.background_colors = vec![[30, 42, 68], [244, 239, 230]];
    settings.save_to(&path).unwrap();
    let loaded = Settings::load_from(&path);
    assert_eq!(loaded.copy_background, Background::Custom);
    assert_eq!(loaded.export_background, Background::Black);
    assert_eq!(loaded.custom_background, [30, 42, 68]);
    assert_eq!(loaded.background_colors, [[30, 42, 68], [244, 239, 230]]);
    assert_eq!(loaded.mode, Mode::Dark);

    // A background from a newer build sets the whole file aside first.
    let newer = br#"{"copy_background":"gradient","smart_guides":false}"#;
    std::fs::write(&path, newer).unwrap();
    assert!(Settings::parse(newer).is_none());
    Settings::load_from(&path).save_to(&path).unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("appearance.json.bad")).unwrap(),
        newer
    );
}

#[test]
fn png_resolutions_default_to_300_for_copies_and_1200_for_files_and_survive_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    // A file from before the resolution preferences.
    std::fs::write(&path, r#"{"mode":"dark","copy_background":"white"}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert_eq!(settings.copy_dpi.get(), 300);
    assert_eq!(settings.export_dpi.get(), 1200);
    assert_eq!(settings.copy_background, Background::White);
    for (copy, export) in [(150, 600), (1200, 300)] {
        settings.copy_dpi = Dpi::try_from(copy).unwrap();
        settings.export_dpi = Dpi::try_from(export).unwrap();
        settings.save_to(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            (saved["copy_dpi"].as_u64(), saved["export_dpi"].as_u64()),
            (Some(copy.into()), Some(export.into()))
        );
        let loaded = Settings::load_from(&path);
        assert_eq!(
            (loaded.copy_dpi.get(), loaded.export_dpi.get()),
            (copy, export)
        );
        assert_eq!(loaded.mode, Mode::Dark);
    }
    assert_eq!(Dpi::ALL.map(Dpi::get), [150, 300, 600, 1200]);

    // A resolution that is not a preset sets the whole file aside first.
    let newer = br#"{"export_dpi":2400,"smart_guides":false}"#;
    assert!(Dpi::try_from(2400).is_err());
    assert!(Settings::parse(newer).is_none());
    std::fs::write(&path, newer).unwrap();
    let loaded = Settings::load_from(&path);
    assert_eq!(loaded.export_dpi.get(), 1200);
    loaded.save_to(&path).unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("appearance.json.bad")).unwrap(),
        newer
    );
}

#[test]
fn backgrounds_map_to_the_exporters_paper() {
    use reshiki::export::Background as Paper;
    let custom = [30, 42, 68];
    assert_eq!(Background::Transparent.paper(custom), Paper::Transparent);
    assert_eq!(Background::Canvas.paper(custom), Paper::Canvas);
    assert_eq!(Background::White.paper(custom), Paper::Color([255; 3]));
    assert_eq!(Background::Black.paper(custom), Paper::Color([0; 3]));
    assert_eq!(Background::Custom.paper(custom), Paper::Color(custom));
}

#[test]
fn a_save_keeps_an_unreadable_file_when_its_copy_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    let newer = br#"{"mode":"a-mode-from-a-newer-build","smart_guides":false}"#;
    std::fs::write(&path, newer).unwrap();
    // A directory of the copy's name blocks writing it.
    std::fs::create_dir(dir.path().join("appearance.json.bad")).unwrap();
    let loaded = Settings::load_from(&path);
    assert!(loaded.save_to(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), newer);
}

#[test]
fn recent_symbols_default_empty_and_survive_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, r#"{"mode":"dark"}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(settings.recent_symbols.is_empty());
    settings.recent_symbols = vec!["⇌".into(), "hν".into()];
    settings.save_to(&path).unwrap();
    let loaded = Settings::load_from(&path);
    assert_eq!(loaded.recent_symbols, ["⇌", "hν"]);
    assert_eq!(loaded.mode, Mode::Dark);
}

#[test]
fn chemdraw_format_defaults_to_cdxml_and_survives_reload() {
    assert_eq!(Settings::default().chemdraw_format, ChemDrawFormat::Cdxml);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    // Settings from before the choice existed keep CDXML.
    std::fs::write(&path, r#"{"mode":"dark"}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert_eq!(settings.chemdraw_format, ChemDrawFormat::Cdxml);
    settings.chemdraw_format = ChemDrawFormat::Cdx;
    settings.save_to(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["chemdraw_format"], "cdx");
    assert_eq!(
        Settings::load_from(&path).chemdraw_format,
        ChemDrawFormat::Cdx
    );
}

#[test]
fn dative_arrows_defaults_to_solid_line_and_survives_reload() {
    assert!(!Settings::default().dative_arrows);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    // Settings from before the preference existed default to solid lines.
    std::fs::write(&path, r#"{"mode":"dark","smart_guides":false}"#).unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(!settings.dative_arrows);
    assert_eq!(settings.mode, Mode::Dark);
    assert!(!settings.smart_guides);
    for arrows in [true, false] {
        settings.dative_arrows = arrows;
        settings.save_to(&path).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["dative_arrows"], arrows);
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.dative_arrows, arrows);
        assert_eq!(loaded.mode, Mode::Dark);
        assert!(!loaded.smart_guides);
    }
}

#[test]
fn named_colors_survive_restart_and_an_older_settings_file_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("appearance.json");
    std::fs::write(&path, "{}").unwrap();
    let mut settings = Settings::load_from(&path);
    assert!(settings.saved_colors.is_empty());
    settings.saved_colors = vec![
        SavedColor {
            name: "配位子".into(),
            rgb: [18, 95, 139],
        },
        SavedColor {
            name: "Metal".into(),
            rgb: [0, 0, 0],
        },
    ];
    settings.save_to(&path).unwrap();
    assert_eq!(
        Settings::load_from(&path).saved_colors,
        settings.saved_colors
    );
}
