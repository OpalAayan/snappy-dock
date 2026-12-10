//! Backwards-compatible `config.ini` parser, validator, serializer, and configuration types.

mod parser;
mod serializer;
mod types;

pub use parser::{default_config_path, resolve_config_path};
pub use types::*;

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::color::Color;

    use super::*;

    #[test]
    fn defaults_match_legacy_expectations() {
        let cfg = DockConfig::default();
        assert_eq!(cfg.position, Position::Bottom);
        assert_eq!(cfg.alignment, Alignment::Center);
        assert_eq!(cfg.icon_size, 48);
        assert_eq!(cfg.icon_theme, "");
        assert_eq!(cfg.icon_fallback, "application-x-executable");
        assert_eq!(cfg.layer, Layer::Overlay);
        assert!(!cfg.full_width);
        assert_eq!(cfg.exclusive_zone, ExclusiveZone::Off);
        assert_eq!(cfg.margins.bottom, 5);
        assert_eq!(cfg.autohide_mode, AutoHideMode::Never);
        assert_eq!(cfg.wm, WmKind::Auto);
        assert_eq!(cfg.curve, MagnificationCurve::Gaussian);
        assert_eq!(cfg.launcher_cmd, "fuzzel");
        assert_eq!(cfg.launcher_pos, LauncherPos::Start);
        assert_eq!(cfg.launcher_icon, "dots");
        assert_eq!(cfg.launcher_icon_size, 0);
        assert!(cfg.launcher_hover_bg);
        assert_eq!(cfg.launcher_hover_bg_size, 0);
        assert!(cfg.icon_hover_bg);
        assert_eq!(cfg.font_family, "Sans");
        assert_eq!(cfg.font_weight, FontWeight::Bold);
        assert_eq!(cfg.workspace_count, 5);
        assert_eq!(cfg.hotspot_delay, 300);
        assert_eq!(cfg.mode, DockMode::Static);
        assert_eq!(cfg.spread, 3);
        assert_eq!(cfg.icon_spacing, 2);
        assert!((cfg.magnification - 0.78).abs() < 1e-9);
        assert!((cfg.rise_spacing - 0.5).abs() < 1e-9);
    }

    #[test]
    fn case_insensitive_sections_keys_and_enums() {
        let ini = r#"
            [dOcK]
            position = TOP
            alignment = End
            mode = SnApPy
            layer = BACKGROUND
            launcherpos = NONE
            wm = Hyprland
            curve = COSINE
            fullwidth = yes
            autohide = 1

            [iCoNs]
            iconsize = 64
            icontheme = default
            fallbackicon = default

            [fOnT]
            family = JetBrainsMono Nerd Font
            weight = SemiBold
        "#;

        let res = DockConfig::parse_ini_str(ini);
        assert!(
            res.warnings.is_empty(),
            "unexpected warnings: {:?}",
            res.warnings
        );
        let c = res.config;
        assert_eq!(c.position, Position::Top);
        assert_eq!(c.alignment, Alignment::End);
        assert_eq!(c.mode, DockMode::Snappy);
        assert_eq!(c.layer, Layer::Background);
        assert_eq!(c.launcher_pos, LauncherPos::None);
        assert_eq!(c.wm, WmKind::Hyprland);
        assert_eq!(c.curve, MagnificationCurve::Cosine);
        assert!(c.full_width);
        assert_eq!(c.autohide_mode, AutoHideMode::Always);
        assert_eq!(c.icon_size, 64);
        assert_eq!(c.icon_theme, "");
        assert_eq!(c.icon_fallback, "application-x-executable");
        assert_eq!(c.font_family, "JetBrainsMono Nerd Font");
        assert_eq!(c.font_weight, FontWeight::SemiBold);
    }

    #[test]
    fn autohide_mode_precedence() {
        let res = DockConfig::parse_ini_str("[Dock]\nAutoHide=true\nAutoHideMode=dodge\n");
        assert!(res.warnings.is_empty());
        assert_eq!(res.config.autohide_mode, AutoHideMode::Dodge);

        let res2 = DockConfig::parse_ini_str("[Dock]\nAutoHideMode=never\nAutoHide=true\n");
        assert!(res2.warnings.is_empty());
        assert_eq!(res2.config.autohide_mode, AutoHideMode::Never);

        let res3 = DockConfig::parse_ini_str("[Dock]\nAutoHide=true\nAutoHideMode=bogus\n");
        assert_eq!(res3.warnings.len(), 1);
        assert_eq!(res3.config.autohide_mode, AutoHideMode::Always);
    }

    #[test]
    fn exclusive_zone_combinations_are_order_independent() {
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=true\nExclusiveZoneValue=48\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Fixed(48)
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZoneValue=48\nExclusiveZone=true\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Fixed(48)
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=false\nExclusiveZoneValue=48\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Off
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=auto\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Auto
        );
        assert_eq!(
            DockConfig::parse_ini_str("[Dock]\nExclusiveZone=52\n")
                .config
                .exclusive_zone,
            ExclusiveZone::Fixed(52)
        );
    }

    #[test]
    fn invalid_values_warn_and_fallback() {
        let ini = r#"
            [Dock]
            Position=diagonal
            Mode=turboboost
            Layer=celestial
            WM=x11
            Curve=exponential
            IconSize=500
            WorkspaceCount=0
            HotspotDelay=9999
            Spread=12
            IconSpacing=-4
            Magnification=9.0
            RiseSpacing=-1.0
            ContractDelay=5000
            RestoreDelay=250
            [Theme]
            Background=not-a-color
        "#;
        let res = DockConfig::parse_ini_str(ini);
        assert_eq!(res.warnings.len(), 13, "warnings: {:?}", res.warnings);
        let c = res.config;
        assert_eq!(c.position, Position::Bottom);
        assert_eq!(c.mode, DockMode::Static);
        assert_eq!(c.layer, Layer::Top);
        assert_eq!(c.wm, WmKind::Auto);
        assert_eq!(c.curve, MagnificationCurve::Gaussian);
        assert_eq!(c.icon_size, 48);
        assert_eq!(c.workspace_count, 5);
        assert_eq!(c.hotspot_delay, 300);
        assert_eq!(c.spread, 6);
        assert_eq!(c.icon_spacing, 0);
        assert!((c.magnification - 2.0).abs() < 1e-9);
        assert!((c.rise_spacing - 0.0).abs() < 1e-9);
        assert_eq!(c.theme.bg, ThemeConfig::default().bg);
    }

    #[test]
    fn deprecated_contract_delay_keys_are_quietly_ignored() {
        let ini = "[Dock]\nContractDelay=500\nRestoreDelay=250\n";
        let res = DockConfig::parse_ini_str(ini);
        assert!(res.warnings.is_empty(), "warnings: {:?}", res.warnings);
    }

    #[test]
    fn theme_cascade_and_icon_overrides() {
        let ini = r#"
            [Theme]
            Background=#112233CC
            BorderColor=#FFFFFF20
            IconHoverBg=rgba(255, 255, 255, 0.2)
            TextColor=#EEEEEE
            AccentColor=#FF00AA

            [IconOverrides]
            Firefox = firefox-nightly
            Sauerbraten = /tmp/cube.png
        "#;
        let res = DockConfig::parse_ini_str(ini);
        assert!(res.warnings.is_empty());
        let c = res.config;
        assert_eq!(c.theme.menu_bg, Color::from_rgba(0x11, 0x22, 0x33, 0xcc));
        assert_eq!(
            c.theme.menu_border,
            Color::from_rgba(0xff, 0xff, 0xff, 0x20)
        );
        assert_eq!(
            c.theme.menu_separator,
            Color::from_rgba(0xff, 0xff, 0xff, 0x20)
        );
        assert_eq!(c.theme.menu_hover_bg, Color::from_rgba(255, 255, 255, 51));
        assert_eq!(c.theme.menu_text_color, Color::from_rgb(0xee, 0xee, 0xee));
        assert_eq!(c.theme.menu_accent, Color::from_rgb(0xff, 0x00, 0xaa));
        assert_eq!(c.get_icon_override("firefox"), Some("firefox-nightly"));
        assert_eq!(c.get_icon_override("SAUERBRATEN"), Some("/tmp/cube.png"));
    }

    #[test]
    fn resolve_config_path_prefers_xdg() {
        let p = resolve_config_path(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u")));
        assert_eq!(p, Some(PathBuf::from("/xdg/snappy-dock/config.ini")));
        let p2 = resolve_config_path(Some(OsStr::new("")), Some(OsStr::new("/home/u")));
        assert_eq!(
            p2,
            Some(PathBuf::from("/home/u/.config/snappy-dock/config.ini"))
        );
        assert_eq!(resolve_config_path(None, None), None);
    }

    #[test]
    fn parses_bundled_config_ini_example_cleanly() {
        let example_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/config.ini.example");
        assert!(
            example_path.exists(),
            "missing example config at {}",
            example_path.display()
        );
        let res = DockConfig::load_from_path(&example_path);
        assert!(
            res.warnings.is_empty(),
            "unexpected warnings parsing config.ini.example: {:?}",
            res.warnings
        );
        assert_eq!(res.config.mode, DockMode::Snappy);
        assert_eq!(res.config.autohide_mode, AutoHideMode::Never);
        assert_eq!(res.config.curve, MagnificationCurve::Gaussian);
        assert_eq!(res.config.icon_size, 48);
        assert_eq!(res.config.icon_theme, "");
        assert_eq!(res.config.font_family, "Sans");
        assert_eq!(res.config.font_weight, FontWeight::Bold);
        assert_eq!(res.config.hotspot_delay, 300);
        assert_eq!(res.config.spread, 3);
        assert_eq!(res.config.icon_spacing, 2);
        assert!((res.config.magnification - 0.78).abs() < 1e-9);
        assert!((res.config.rise_spacing - 0.5).abs() < 1e-9);
        assert_eq!(res.config.margins.bottom, 5);
    }

    #[test]
    fn to_ini_string_and_atomic_save_roundtrip_cleanly() {
        let def = DockConfig::default();
        let def_res = DockConfig::parse_ini_str(&def.to_ini_string());
        assert!(
            def_res.warnings.is_empty(),
            "warnings: {:?}",
            def_res.warnings
        );
        assert_eq!(def_res.config, def);

        let mut custom = DockConfig {
            wm: WmKind::Hyprland,
            position: Position::Left,
            alignment: Alignment::End,
            layer: Layer::Top,
            full_width: true,
            exclusive_zone: ExclusiveZone::Fixed(52),
            autohide_mode: AutoHideMode::Dodge,
            hotspot_delay: 450,
            launcher_cmd: "rofi -show drun".to_string(),
            launcher_pos: LauncherPos::End,
            launcher_icon: "󱄅".to_string(),
            launcher_icon_size: 24,
            launcher_hover_bg: false,
            launcher_hover_bg_size: 38,
            icon_hover_bg: false,
            workspace_count: 9,
            mode: DockMode::Snappy,
            curve: MagnificationCurve::Cubic,
            magnification: 1.25,
            spread: 4,
            icon_spacing: 6,
            rise_spacing: 0.85,
            icon_size: 56,
            icon_theme: "Tela-dracula".to_string(),
            icon_fallback: "custom-fallback".to_string(),
            margins: Margins {
                top: 4,
                bottom: 8,
                left: 10,
                right: 2,
            },
            font_family: "Inter".to_string(),
            font_weight: FontWeight::SemiBold,
            ..Default::default()
        };
        custom.theme.bg = Color::from_rgba(0x11, 0x22, 0x33, 0xdd);
        custom.theme.border_width = 2;
        custom.theme.radius = 20;
        custom.theme.menu_accent = Color::from_rgb(0x99, 0xaa, 0xbb);
        custom
            .icon_overrides
            .insert("firefox".to_string(), "firefox-nightly".to_string());

        let ini = custom.to_ini_string();
        let res = DockConfig::parse_ini_str(&ini);
        assert!(res.warnings.is_empty(), "warnings: {:?}", res.warnings);
        assert_eq!(res.config, custom);

        let dir = std::env::temp_dir().join(format!("snappy_core_save_{}", std::process::id()));
        let cfg_path = dir.join("config.ini");
        custom.save_to_path(&cfg_path).expect("save_to_path");
        let loaded = DockConfig::load_from_path(&cfg_path);
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.config, custom);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_user_config_ini_if_present() {
        let Some(path) = default_config_path() else {
            return;
        };
        if !path.exists() {
            return;
        }
        let res = DockConfig::load_from_path(&path);
        assert!(
            res.warnings.is_empty(),
            "unexpected warnings parsing {}: {:?}",
            path.display(),
            res.warnings
        );
    }
}
