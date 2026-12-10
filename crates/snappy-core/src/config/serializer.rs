//! Canonical INI serialization and atomic file persistence for `DockConfig`.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::types::{
    Alignment, AutoHideMode, DockConfig, DockMode, ExclusiveZone, FontWeight, LauncherPos, Layer,
    MagnificationCurve, Position, WmKind,
};

impl DockConfig {
    /// Serializes this configuration into a clean, canonical INI string compatible with
    /// [`Self::parse_ini_str`].
    pub fn to_ini_string(&self) -> String {
        let mut out = String::with_capacity(2048);
        let _ = writeln!(out, "# Snappy Dock configuration");
        let _ = writeln!(out, "# Managed by snappy-settings (or edit manually)");
        let _ = writeln!(out);
        let _ = writeln!(out, "[Dock]");
        let _ = writeln!(
            out,
            "WM={}",
            match self.wm {
                WmKind::Auto => "auto",
                WmKind::Hyprland => "hyprland",
                WmKind::Sway => "sway",
                WmKind::Niri => "niri",
                WmKind::Mango => "mango",
            }
        );
        let _ = writeln!(
            out,
            "Position={}",
            match self.position {
                Position::Bottom => "bottom",
                Position::Top => "top",
                Position::Left => "left",
                Position::Right => "right",
            }
        );
        let _ = writeln!(
            out,
            "Alignment={}",
            match self.alignment {
                Alignment::Center => "center",
                Alignment::Start => "start",
                Alignment::End => "end",
            }
        );
        let _ = writeln!(
            out,
            "Layer={}",
            match self.layer {
                Layer::Background => "background",
                Layer::Bottom => "bottom",
                Layer::Top => "top",
                Layer::Overlay => "overlay",
            }
        );
        let _ = writeln!(out, "FullWidth={}", self.full_width);
        match self.exclusive_zone {
            ExclusiveZone::Off => {
                let _ = writeln!(out, "ExclusiveZone=false");
                let _ = writeln!(out, "ExclusiveZoneValue=0");
            }
            ExclusiveZone::Auto => {
                let _ = writeln!(out, "ExclusiveZone=auto");
                let _ = writeln!(out, "ExclusiveZoneValue=0");
            }
            ExclusiveZone::Fixed(px) => {
                let _ = writeln!(out, "ExclusiveZone=true");
                let _ = writeln!(out, "ExclusiveZoneValue={px}");
            }
        }
        let _ = writeln!(
            out,
            "AutoHideMode={}",
            match self.autohide_mode {
                AutoHideMode::Never => "never",
                AutoHideMode::Always => "always",
                AutoHideMode::Dodge => "dodge",
            }
        );
        let _ = writeln!(out, "HotspotDelay={}", self.hotspot_delay);
        let _ = writeln!(out, "LauncherCmd={}", self.launcher_cmd.trim());
        let _ = writeln!(
            out,
            "LauncherPos={}",
            match self.launcher_pos {
                LauncherPos::Start => "start",
                LauncherPos::End => "end",
                LauncherPos::None => "none",
            }
        );
        let _ = writeln!(out, "LauncherIcon={}", self.launcher_icon);
        let _ = writeln!(out, "LauncherIconSize={}", self.launcher_icon_size);
        let _ = writeln!(out, "LauncherHoverBg={}", self.launcher_hover_bg);
        let _ = writeln!(out, "LauncherHoverBgSize={}", self.launcher_hover_bg_size);
        let _ = writeln!(out, "IconHoverBg={}", self.icon_hover_bg);
        let _ = writeln!(out, "WorkspaceCount={}", self.workspace_count);
        let _ = writeln!(
            out,
            "Mode={}",
            match self.mode {
                DockMode::Static => "static",
                DockMode::Snappy => "snappy",
            }
        );
        let _ = writeln!(
            out,
            "Curve={}",
            match self.curve {
                MagnificationCurve::Gaussian => "gaussian",
                MagnificationCurve::Cosine => "cosine",
                MagnificationCurve::Cubic => "cubic",
                MagnificationCurve::Linear => "linear",
            }
        );
        let mag = if self.magnification.is_finite() {
            self.magnification.clamp(0.0, 2.0)
        } else {
            0.78
        };
        let rs = if self.rise_spacing.is_finite() {
            self.rise_spacing.clamp(0.0, 2.0)
        } else {
            0.5
        };
        let _ = writeln!(out, "Magnification={mag:.2}");
        let _ = writeln!(out, "Spread={}", self.spread.clamp(1, 6));
        let _ = writeln!(out, "IconSpacing={}", self.icon_spacing);
        let _ = writeln!(out, "RiseSpacing={rs:.2}");

        let _ = writeln!(out);
        let _ = writeln!(out, "[Icons]");
        let _ = writeln!(out, "IconSize={}", self.icon_size.clamp(8, 256));
        let theme_val = self.icon_theme.trim();
        let _ = writeln!(
            out,
            "Theme={}",
            if theme_val.is_empty() {
                "default"
            } else {
                theme_val
            }
        );
        let fallback_val = self.icon_fallback.trim();
        let _ = writeln!(
            out,
            "Fallback={}",
            if fallback_val.is_empty() {
                "application-x-executable"
            } else {
                fallback_val
            }
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "[Margins]");
        let _ = writeln!(out, "Top={}", self.margins.top);
        let _ = writeln!(out, "Bottom={}", self.margins.bottom);
        let _ = writeln!(out, "Left={}", self.margins.left);
        let _ = writeln!(out, "Right={}", self.margins.right);

        let _ = writeln!(out);
        let _ = writeln!(out, "[Font]");
        let _ = writeln!(out, "Family={}", self.font_family.trim());
        let _ = writeln!(
            out,
            "Weight={}",
            match self.font_weight {
                FontWeight::Light => "Light",
                FontWeight::Normal => "Normal",
                FontWeight::Medium => "Medium",
                FontWeight::SemiBold => "SemiBold",
                FontWeight::Bold => "Bold",
            }
        );

        let _ = writeln!(out);
        let _ = writeln!(out, "[Theme]");
        let _ = writeln!(out, "Background={}", self.theme.bg.to_hex_string());
        let _ = writeln!(
            out,
            "BorderColor={}",
            self.theme.border_color.to_hex_string()
        );
        let _ = writeln!(out, "BorderWidth={}", self.theme.border_width);
        let _ = writeln!(out, "Radius={}", self.theme.radius);
        let _ = writeln!(out, "DotRunning={}", self.theme.dot_running.to_hex_string());
        let _ = writeln!(out, "DotActive={}", self.theme.dot_active.to_hex_string());
        let _ = writeln!(out, "AccentColor={}", self.theme.accent.to_hex_string());
        let _ = writeln!(out, "TextColor={}", self.theme.text_color.to_hex_string());
        let _ = writeln!(
            out,
            "IconHoverBg={}",
            self.theme.icon_hover_bg.to_hex_string()
        );
        let _ = writeln!(
            out,
            "LauncherHoverBg={}",
            self.theme.launcher_hover_bg.to_hex_string()
        );
        let _ = writeln!(out, "MenuBg={}", self.theme.menu_bg.to_hex_string());
        let _ = writeln!(out, "MenuBorder={}", self.theme.menu_border.to_hex_string());
        let _ = writeln!(
            out,
            "MenuHoverBg={}",
            self.theme.menu_hover_bg.to_hex_string()
        );
        let _ = writeln!(
            out,
            "MenuTextColor={}",
            self.theme.menu_text_color.to_hex_string()
        );
        let _ = writeln!(out, "MenuAccent={}", self.theme.menu_accent.to_hex_string());
        let _ = writeln!(
            out,
            "MenuSeparator={}",
            self.theme.menu_separator.to_hex_string()
        );

        if !self.icon_overrides.is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "[IconOverrides]");
            for (class_name, override_val) in &self.icon_overrides {
                let _ = writeln!(out, "{class_name}={override_val}");
            }
        }

        out
    }

    /// Atomically writes this configuration as `config.ini` (temp file + rename).
    pub fn save_to_path(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.ini");
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

        let content = self.to_ini_string();
        if let Err(err) = (|| -> io::Result<()> {
            let mut file = fs::File::create(&tmp_path)?;
            io::Write::write_all(&mut file, content.as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp_path, path)?;
            Ok(())
        })() {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        Ok(())
    }
}
