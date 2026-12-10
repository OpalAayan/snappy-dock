//! XDG icon theme (`index.theme`) parser, directory ranker, and icon path resolver.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use snappy_core::config::DockConfig;

const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";
const FLATPAK_SYSTEM_ICONS: &str = "/var/lib/flatpak/exports/share/icons";
const USR_SHARE_PIXMAPS: &str = "/usr/share/pixmaps";

const FALLBACK_SUBDIRS: &[(&str, u32, DirectoryType, &str)] = &[
    (
        "scalable/apps",
        128,
        DirectoryType::Scalable,
        "Applications",
    ),
    ("256x256/apps", 256, DirectoryType::Fixed, "Applications"),
    ("128x128/apps", 128, DirectoryType::Fixed, "Applications"),
    ("64x64/apps", 64, DirectoryType::Fixed, "Applications"),
    ("48x48/apps", 48, DirectoryType::Fixed, "Applications"),
    ("32x32/apps", 32, DirectoryType::Fixed, "Applications"),
    (
        "scalable/mimetypes",
        128,
        DirectoryType::Scalable,
        "MimeTypes",
    ),
    ("scalable/places", 128, DirectoryType::Scalable, "Places"),
    ("256x256/mimetypes", 256, DirectoryType::Fixed, "MimeTypes"),
    ("128x128/mimetypes", 128, DirectoryType::Fixed, "MimeTypes"),
    ("64x64/mimetypes", 64, DirectoryType::Fixed, "MimeTypes"),
    ("48x48/mimetypes", 48, DirectoryType::Fixed, "MimeTypes"),
];

/// Builds the ordered, deduplicated list of XDG icon theme base directories.
pub fn icon_search_dirs(
    xdg_data_home: Option<&OsStr>,
    xdg_data_dirs: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    let non_empty_home = home.filter(|v| !v.is_empty());
    let non_empty_xdg_home = xdg_data_home.filter(|v| !v.is_empty());

    if let Some(data_home) = non_empty_xdg_home {
        push_unique(&mut dirs, &mut seen, PathBuf::from(data_home).join("icons"));
    } else if let Some(home_dir) = non_empty_home {
        push_unique(
            &mut dirs,
            &mut seen,
            PathBuf::from(home_dir)
                .join(".local")
                .join("share")
                .join("icons"),
        );
    }

    if let Some(home_dir) = non_empty_home {
        push_unique(
            &mut dirs,
            &mut seen,
            PathBuf::from(home_dir)
                .join(".local")
                .join("share")
                .join("flatpak")
                .join("exports")
                .join("share")
                .join("icons"),
        );
    }

    push_unique(&mut dirs, &mut seen, PathBuf::from(FLATPAK_SYSTEM_ICONS));

    let data_dirs = xdg_data_dirs
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_XDG_DATA_DIRS);

    for entry in data_dirs.split(':').filter(|s| !s.is_empty()) {
        push_unique(&mut dirs, &mut seen, PathBuf::from(entry).join("icons"));
    }

    dirs
}

/// Builds the ordered, deduplicated list of XDG pixmap directories.
pub fn pixmap_search_dirs(xdg_data_dirs: Option<&OsStr>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    push_unique(&mut dirs, &mut seen, PathBuf::from(USR_SHARE_PIXMAPS));

    let data_dirs = xdg_data_dirs
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_XDG_DATA_DIRS);

    for entry in data_dirs.split(':').filter(|s| !s.is_empty()) {
        push_unique(&mut dirs, &mut seen, PathBuf::from(entry).join("pixmaps"));
    }

    dirs
}

/// Returns the default icon base directories from process environment variables.
pub fn default_icon_search_dirs() -> Vec<PathBuf> {
    icon_search_dirs(
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("XDG_DATA_DIRS").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Returns the default pixmap directories from process environment variables.
pub fn default_pixmap_search_dirs() -> Vec<PathBuf> {
    pixmap_search_dirs(std::env::var_os("XDG_DATA_DIRS").as_deref())
}

fn push_unique(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if seen.insert(path.clone()) {
        out.push(path);
    }
}

/// Scaling behavior of an icon theme directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryType {
    Fixed,
    Scalable,
    Threshold,
}

/// Metadata for a single subdirectory inside an icon theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconDirEntry {
    pub path: String,
    pub size: u32,
    pub min_size: u32,
    pub max_size: u32,
    pub scale: u32,
    pub dir_type: DirectoryType,
    pub context: Option<String>,
}

impl IconDirEntry {
    fn is_symbolic(&self) -> bool {
        self.context
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("Symbolic"))
            || self.path.starts_with("symbolic/")
            || self.path == "symbolic"
            || self.path.ends_with("/symbolic")
            || self.path.contains("/symbolic/")
    }

    fn context_tier(&self) -> u8 {
        if self
            .context
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("Applications"))
            || self.path.ends_with("/apps")
            || self.path == "apps"
        {
            return 0;
        }
        if self.context.as_deref().is_some_and(|c| {
            c.eq_ignore_ascii_case("MimeTypes")
                || c.eq_ignore_ascii_case("Places")
                || c.eq_ignore_ascii_case("Devices")
                || c.eq_ignore_ascii_case("Categories")
        }) || self.path.ends_with("/mimetypes")
            || self.path.ends_with("/places")
            || self.path.ends_with("/devices")
            || self.path.ends_with("/categories")
        {
            return 1;
        }
        2
    }

    fn rank_key(&self, target_px: u32, index: usize) -> (u8, u8, u8, u32, u32, usize) {
        let symbolic_tier = u8::from(self.is_symbolic());
        let eff_size = self.size.saturating_mul(self.scale);
        let min_px = self.min_size.saturating_mul(self.scale);
        let max_px = self.max_size.saturating_mul(self.scale);

        let (match_tier, size_distance) = if (self.dir_type == DirectoryType::Scalable
            && target_px >= min_px
            && target_px <= max_px)
            || eff_size == target_px
        {
            (0, 0)
        } else if self.dir_type == DirectoryType::Scalable {
            if target_px < min_px {
                (1, min_px - target_px)
            } else {
                (2, target_px - max_px)
            }
        } else if eff_size > target_px {
            (1, eff_size - target_px)
        } else {
            (2, target_px - eff_size)
        };

        let context_tier = self.context_tier();
        let scale_tiebreak = u32::from(self.scale != 1);
        (
            symbolic_tier,
            match_tier,
            context_tier,
            size_distance,
            scale_tiebreak,
            index,
        )
    }
}

/// Parsed representation of an XDG `index.theme` file.
#[derive(Debug, Clone, Default)]
pub struct IndexTheme {
    pub inherits: Vec<String>,
    pub directories: Vec<IconDirEntry>,
}

#[derive(Default)]
struct RawSection {
    size: Option<u32>,
    min_size: Option<u32>,
    max_size: Option<u32>,
    scale: Option<u32>,
    dir_type: Option<DirectoryType>,
    context: Option<String>,
}

impl IndexTheme {
    /// Parses an `index.theme` INI document.
    pub fn parse(content: &str) -> Self {
        let mut inherits = Vec::new();
        let mut dir_names = Vec::new();
        let mut sections: HashMap<String, RawSection> = HashMap::new();
        let mut current_section = String::new();

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('[')
                && let Some(end) = rest.find(']')
            {
                current_section = rest[..end].trim().to_string();
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim();
            let val = raw_val.trim();

            if current_section.eq_ignore_ascii_case("Icon Theme") {
                if key.eq_ignore_ascii_case("Inherits") {
                    for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        inherits.push(item.to_string());
                    }
                } else if key.eq_ignore_ascii_case("Directories")
                    || key.eq_ignore_ascii_case("ScaledDirectories")
                {
                    for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        dir_names.push(item.to_string());
                    }
                }
            } else if !current_section.is_empty() {
                let sec = sections.entry(current_section.clone()).or_default();
                if key.eq_ignore_ascii_case("Size") {
                    sec.size = val.parse::<u32>().ok();
                } else if key.eq_ignore_ascii_case("MinSize") {
                    sec.min_size = val.parse::<u32>().ok();
                } else if key.eq_ignore_ascii_case("MaxSize") {
                    sec.max_size = val.parse::<u32>().ok();
                } else if key.eq_ignore_ascii_case("Scale") {
                    sec.scale = val.parse::<u32>().ok().filter(|&s| s > 0);
                } else if key.eq_ignore_ascii_case("Type") {
                    sec.dir_type = parse_directory_type(val);
                } else if key.eq_ignore_ascii_case("Context") && !val.is_empty() {
                    sec.context = Some(val.to_string());
                }
            }
        }

        let mut seen_dirs = HashSet::new();
        let mut directories = Vec::new();
        for dir_path in dir_names {
            if !seen_dirs.insert(dir_path.clone()) {
                continue;
            }
            let sec = sections.remove(&dir_path).unwrap_or_default();
            let inferred_scalable = dir_path.starts_with("scalable/") || dir_path == "scalable";
            let dir_type = sec.dir_type.unwrap_or(if inferred_scalable {
                DirectoryType::Scalable
            } else {
                DirectoryType::Threshold
            });
            let size = sec
                .size
                .or_else(|| infer_size_from_dir_path(&dir_path))
                .unwrap_or(48);
            let min_size = sec
                .min_size
                .unwrap_or(if dir_type == DirectoryType::Scalable {
                    1
                } else {
                    size
                });
            let max_size = sec
                .max_size
                .unwrap_or(if dir_type == DirectoryType::Scalable {
                    512.max(size)
                } else {
                    size
                });

            directories.push(IconDirEntry {
                path: dir_path,
                size,
                min_size,
                max_size,
                scale: sec.scale.unwrap_or(1),
                dir_type,
                context: sec.context,
            });
        }

        Self {
            inherits,
            directories,
        }
    }

    /// Reads and parses an `index.theme` file from disk.
    pub fn from_file(path: &Path) -> Option<Self> {
        let content = fs::read_to_string(path).ok()?;
        Some(Self::parse(&content))
    }

    /// Creates a fallback theme directory listing for theme folders lacking `index.theme`.
    pub fn fallback_standard() -> Self {
        let directories = FALLBACK_SUBDIRS
            .iter()
            .map(|&(path, size, dir_type, context)| IconDirEntry {
                path: path.to_string(),
                size,
                min_size: if dir_type == DirectoryType::Scalable {
                    1
                } else {
                    size
                },
                max_size: if dir_type == DirectoryType::Scalable {
                    512
                } else {
                    size
                },
                scale: 1,
                dir_type,
                context: Some(context.to_string()),
            })
            .collect();

        Self {
            inherits: Vec::new(),
            directories,
        }
    }

    /// Returns theme directories ranked from best to worst match for `target_px`.
    pub fn ranked_dirs(&self, target_px: u32) -> Vec<&IconDirEntry> {
        let mut indexed: Vec<(usize, &IconDirEntry)> =
            self.directories.iter().enumerate().collect();
        indexed.sort_by_key(|&(idx, entry)| entry.rank_key(target_px, idx));
        indexed.into_iter().map(|(_, entry)| entry).collect()
    }
}

fn parse_directory_type(val: &str) -> Option<DirectoryType> {
    if val.eq_ignore_ascii_case("Fixed") {
        Some(DirectoryType::Fixed)
    } else if val.eq_ignore_ascii_case("Scalable") {
        Some(DirectoryType::Scalable)
    } else if val.eq_ignore_ascii_case("Threshold") {
        Some(DirectoryType::Threshold)
    } else {
        None
    }
}

fn infer_size_from_dir_path(path: &str) -> Option<u32> {
    let first = path.split('/').next()?;
    let base = first.split('@').next().unwrap_or(first);
    if let Some((w, _)) = base.split_once('x') {
        w.parse::<u32>().ok()
    } else {
        base.parse::<u32>().ok()
    }
}

#[derive(Debug, Clone)]
struct CachedThemeDir {
    theme_dir: PathBuf,
    index: IndexTheme,
}

/// Resolves icon names and absolute paths across XDG icon themes and pixmap directories.
#[derive(Debug, Clone)]
pub struct IconThemeResolver {
    icon_dirs: Vec<PathBuf>,
    pixmap_dirs: Vec<PathBuf>,
    theme: String,
    fallback_icon: String,
    resolved_themes: OnceLock<Vec<CachedThemeDir>>,
}

impl IconThemeResolver {
    /// Constructs a theme resolver from `DockConfig` using standard XDG directories.
    pub fn from_config(cfg: &DockConfig) -> Self {
        Self::with_dirs(
            default_icon_search_dirs(),
            default_pixmap_search_dirs(),
            cfg.icon_theme.clone(),
            cfg.icon_fallback.clone(),
        )
    }

    /// Constructs a theme resolver with explicit search directories, theme, and fallback icon.
    pub fn with_dirs(
        icon_dirs: Vec<PathBuf>,
        pixmap_dirs: Vec<PathBuf>,
        theme: String,
        fallback: String,
    ) -> Self {
        Self {
            icon_dirs,
            pixmap_dirs,
            theme: theme.trim().to_string(),
            fallback_icon: fallback.trim().to_string(),
            resolved_themes: OnceLock::new(),
        }
    }

    /// Updates the configured theme and fallback icon from `DockConfig`.
    pub fn reload_from_config(&mut self, cfg: &DockConfig) {
        self.theme = cfg.icon_theme.trim().to_string();
        self.fallback_icon = cfg.icon_fallback.trim().to_string();
        self.resolved_themes = OnceLock::new();
    }

    /// Returns the configured fallback icon name.
    pub fn fallback_icon(&self) -> &str {
        &self.fallback_icon
    }

    /// Resolves an icon name or absolute path to a file on disk for `target_px`.
    pub fn resolve_icon_path(&self, icon_name_or_path: &str, target_px: u32) -> Option<PathBuf> {
        let trimmed = icon_name_or_path.trim();
        if trimmed.is_empty() {
            return None;
        }

        if trimmed.starts_with('/') {
            return resolve_absolute_path(trimmed);
        }

        let (stem, has_known_ext) = strip_icon_extension(trimmed);
        if stem.is_empty() {
            return None;
        }

        let svg_file = format!("{stem}.svg");
        let png_file = format!("{stem}.png");
        for entry in self.cached_themes() {
            for dir_entry in entry.index.ranked_dirs(target_px) {
                let subdir = entry.theme_dir.join(&dir_entry.path);
                let svg_path = subdir.join(&svg_file);
                if svg_path.is_file() {
                    return Some(svg_path);
                }
                let png_path = subdir.join(&png_file);
                if png_path.is_file() {
                    return Some(png_path);
                }
            }
        }

        self.search_in_pixmaps(trimmed, stem, has_known_ext)
    }

    /// Resolves `icon_name_or_path`, falling back to `fallback_icon` if not found.
    pub fn resolve_with_fallback(
        &self,
        icon_name_or_path: &str,
        target_px: u32,
    ) -> Option<PathBuf> {
        if let Some(path) = self.resolve_icon_path(icon_name_or_path, target_px) {
            return Some(path);
        }
        if !self.fallback_icon.is_empty() && self.fallback_icon != icon_name_or_path.trim() {
            return self.resolve_icon_path(&self.fallback_icon, target_px);
        }
        None
    }

    fn cached_themes(&self) -> &[CachedThemeDir] {
        self.resolved_themes
            .get_or_init(|| self.build_cached_themes())
    }

    fn build_cached_themes(&self) -> Vec<CachedThemeDir> {
        const MAX_THEME_CHAIN: usize = 64;
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        let mut parsed_indexes: HashMap<PathBuf, Option<IndexTheme>> = HashMap::new();

        if !self.theme.is_empty() {
            queue.push_back(self.theme.clone());
        } else {
            queue.push_back("hicolor".to_string());
        }

        while let Some(theme_name) = queue.pop_front() {
            if chain.len() >= MAX_THEME_CHAIN {
                break;
            }
            if !visited.insert(theme_name.clone()) {
                continue;
            }
            chain.push(theme_name.clone());

            for base_dir in &self.icon_dirs {
                let theme_dir = base_dir.join(&theme_name);
                if !theme_dir.is_dir() {
                    continue;
                }
                let index = parsed_indexes
                    .entry(theme_dir.clone())
                    .or_insert_with(|| IndexTheme::from_file(&theme_dir.join("index.theme")));
                if let Some(index) = index {
                    for parent in &index.inherits {
                        if !visited.contains(parent)
                            && visited.len() + queue.len() < MAX_THEME_CHAIN
                        {
                            queue.push_back(parent.clone());
                        }
                    }
                }
            }
        }

        if visited.insert("hicolor".to_string()) {
            chain.push("hicolor".to_string());
        }

        let mut cached = Vec::new();
        let mut fallback_index: Option<IndexTheme> = None;

        for theme_name in &chain {
            for base_dir in &self.icon_dirs {
                let theme_dir = base_dir.join(theme_name);
                if !theme_dir.is_dir() {
                    continue;
                }
                let parsed = match parsed_indexes.remove(&theme_dir) {
                    Some(existing) => existing,
                    None => IndexTheme::from_file(&theme_dir.join("index.theme")),
                };
                let mut index = match parsed {
                    Some(idx) => idx,
                    None => fallback_index
                        .get_or_insert_with(IndexTheme::fallback_standard)
                        .clone(),
                };
                // Prune nonexistent directories once so icon lookups avoid redundant stat() calls.
                index
                    .directories
                    .retain(|d| theme_dir.join(&d.path).is_dir());
                if !index.directories.is_empty() {
                    cached.push(CachedThemeDir { theme_dir, index });
                }
            }
        }

        cached
    }

    fn search_in_pixmaps(
        &self,
        raw_name: &str,
        stem: &str,
        has_known_ext: bool,
    ) -> Option<PathBuf> {
        let svg_file = format!("{stem}.svg");
        let png_file = format!("{stem}.png");

        for dir in &self.pixmap_dirs {
            if !dir.is_dir() {
                continue;
            }
            let svg_path = dir.join(&svg_file);
            if svg_path.is_file() {
                return Some(svg_path);
            }
            let png_path = dir.join(&png_file);
            if png_path.is_file() {
                return Some(png_path);
            }
            if has_known_ext {
                let exact_path = dir.join(raw_name);
                if exact_path.is_file() {
                    return Some(exact_path);
                }
            }
        }

        None
    }
}

/// Discovers installed XDG icon theme directory names across `dirs` (excluding `default`, `hicolor`, `locolor`).
pub fn list_icon_themes_in_dirs(dirs: &[PathBuf]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut themes = Vec::new();

    for base_dir in dirs {
        let Ok(entries) = fs::read_dir(base_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || !path.join("index.theme").is_file() {
                continue;
            }
            let Some(name) = entry
                .file_name()
                .to_str()
                .map(str::trim)
                .map(str::to_string)
            else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if matches!(lower.as_str(), "" | "default" | "hicolor" | "locolor") {
                continue;
            }
            if seen.insert(lower) {
                themes.push(name);
            }
        }
    }

    themes.sort_by_key(|a| a.to_ascii_lowercase());
    themes
}

/// Discovers installed XDG icon themes from standard environment icon directories.
pub fn list_installed_icon_themes() -> Vec<String> {
    list_icon_themes_in_dirs(&default_icon_search_dirs())
}

fn resolve_absolute_path(raw: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(raw);
    if direct.is_file() {
        return Some(direct);
    }
    for ext in [".svg", ".png"] {
        let candidate = PathBuf::from(format!("{raw}{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn strip_icon_extension(name: &str) -> (&str, bool) {
    for ext in [".svg", ".png", ".xpm"] {
        if let Some(idx) = name.len().checked_sub(ext.len())
            && name.is_char_boundary(idx)
            && name[idx..].eq_ignore_ascii_case(ext)
        {
            return (&name[..idx], true);
        }
    }
    (name, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "snappy_icons_theme_{label}_{}_{}",
                std::process::id(),
                nanos
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"dummy").unwrap();
    }

    #[test]
    fn icon_and_pixmap_search_dirs_dedup() {
        let icons = icon_search_dirs(
            Some(OsStr::new("/custom/data")),
            Some(OsStr::new("/usr/local/share:/usr/share:/custom/data")),
            Some(OsStr::new("/home/u")),
        );
        assert_eq!(
            icons,
            vec![
                PathBuf::from("/custom/data/icons"),
                PathBuf::from("/home/u/.local/share/flatpak/exports/share/icons"),
                PathBuf::from("/var/lib/flatpak/exports/share/icons"),
                PathBuf::from("/usr/local/share/icons"),
                PathBuf::from("/usr/share/icons"),
            ]
        );

        let pixmaps = pixmap_search_dirs(Some(OsStr::new("/opt/share:/usr/share")));
        assert_eq!(
            pixmaps,
            vec![
                PathBuf::from("/usr/share/pixmaps"),
                PathBuf::from("/opt/share/pixmaps"),
            ]
        );
    }

    #[test]
    fn index_theme_ranking_prefers_non_symbolic_and_scalable_or_closest_larger() {
        let ini = "\
[Icon Theme]
Name=Tela-dracula
Inherits=hicolor,Adwaita
Directories=16/apps,scalable/apps,symbolic/apps,128x128/apps
ScaledDirectories=48x48@2/apps

[16/apps]
Size=16
Context=Applications
Type=Fixed

[scalable/apps]
Size=64
MinSize=16
MaxSize=512
Context=Applications
Type=Scalable

[symbolic/apps]
Size=16
MinSize=8
MaxSize=512
Context=Applications
Type=Scalable

[128x128/apps]
Size=128
Context=Applications
Type=Fixed

[48x48@2/apps]
Size=48
Scale=2
Context=Applications
Type=Fixed
";
        let index = IndexTheme::parse(ini);
        assert_eq!(index.inherits, vec!["hicolor", "Adwaita"]);

        let ranked_96: Vec<&str> = index
            .ranked_dirs(96)
            .into_iter()
            .map(|d| d.path.as_str())
            .collect();
        // Both scalable/apps (in [16, 512]) and 48x48@2/apps (eff_size 96) are tier 0,
        // followed by 128x128/apps (closest >= 96), then 16/apps (< 96), and symbolic/apps LAST!
        assert_eq!(ranked_96.last().copied(), Some("symbolic/apps"));
        assert!(ranked_96[0] == "scalable/apps" || ranked_96[0] == "48x48@2/apps");
        assert_eq!(ranked_96[2], "128x128/apps");
        assert_eq!(ranked_96[3], "16/apps");
    }

    #[test]
    fn inherits_chain_cycle_prevention_hicolor_pixmaps_and_fallback() {
        let tmp = TempDir::new("resolve");
        let icons_dir = tmp.path.join("icons");
        let flatpak_icons_dir = tmp.path.join("flatpak-icons");
        let pixmaps_dir = tmp.path.join("pixmaps");
        fs::create_dir_all(&icons_dir).unwrap();
        fs::create_dir_all(&flatpak_icons_dir).unwrap();
        fs::create_dir_all(&pixmaps_dir).unwrap();

        // Cycle: themeA -> themeB -> themeA
        touch(&icons_dir.join("themeA/index.theme"));
        fs::write(
            icons_dir.join("themeA/index.theme"),
            "[Icon Theme]\nInherits=themeB\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=64\nMinSize=16\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        )
        .unwrap();

        touch(&icons_dir.join("themeB/index.theme"));
        fs::write(
            icons_dir.join("themeB/index.theme"),
            "[Icon Theme]\nInherits=themeA\nDirectories=48x48/apps\n\n[48x48/apps]\nSize=48\nType=Fixed\nContext=Applications\n",
        )
        .unwrap();

        // Icon in themeA
        let app_a = icons_dir.join("themeA/scalable/apps/app-a.svg");
        touch(&app_a);
        // Icon inherited from themeB
        let app_b = icons_dir.join("themeB/48x48/apps/app-b.png");
        touch(&app_b);
        // Icon in hicolor WITHOUT index.theme (Flatpak style)
        let app_flatpak = flatpak_icons_dir.join("hicolor/128x128/apps/org.flatpak.Demo.png");
        touch(&app_flatpak);
        // Fallback icon in hicolor
        let fallback_svg = icons_dir.join("hicolor/scalable/apps/application-x-executable.svg");
        touch(&fallback_svg);
        fs::write(
            icons_dir.join("hicolor/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=128\nMinSize=1\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        )
        .unwrap();
        // Pixmap icon
        let pixmap_png = pixmaps_dir.join("legacy-app.png");
        touch(&pixmap_png);
        // Absolute icon without extension
        let abs_svg = tmp.path.join("custom-abs.svg");
        touch(&abs_svg);

        let resolver = IconThemeResolver::with_dirs(
            vec![icons_dir.clone(), flatpak_icons_dir],
            vec![pixmaps_dir],
            "themeA".to_string(),
            "application-x-executable".to_string(),
        );

        assert_eq!(resolver.resolve_icon_path("app-a", 96), Some(app_a));
        assert_eq!(resolver.resolve_icon_path("app-b.png", 96), Some(app_b));
        assert_eq!(
            resolver.resolve_icon_path("org.flatpak.Demo", 96),
            Some(app_flatpak)
        );
        assert_eq!(
            resolver.resolve_icon_path("legacy-app", 96),
            Some(pixmap_png)
        );
        // Absolute path without extension
        let abs_no_ext = tmp.path.join("custom-abs");
        assert_eq!(
            resolver.resolve_icon_path(abs_no_ext.to_str().unwrap(), 96),
            Some(abs_svg)
        );
        // Cycle-safe miss falls back cleanly
        assert_eq!(
            resolver.resolve_with_fallback("totally-missing-icon", 96),
            Some(fallback_svg)
        );
    }

    #[test]
    fn lists_installed_icon_themes_deduped_and_filtered() {
        let tmp = TempDir::new("list_themes");
        let dir1 = tmp.path.join("icons1");
        let dir2 = tmp.path.join("icons2");

        touch(&dir1.join("Tela-dracula/index.theme"));
        touch(&dir1.join("hicolor/index.theme"));
        touch(&dir1.join("default/index.theme"));
        fs::create_dir_all(dir1.join("not-a-theme")).unwrap();
        touch(&dir2.join("tela-dracula/index.theme"));
        touch(&dir2.join("Adwaita/index.theme"));

        let listed = list_icon_themes_in_dirs(&[dir1, dir2]);
        assert_eq!(
            listed,
            vec!["Adwaita".to_string(), "Tela-dracula".to_string()]
        );
    }

    #[test]
    fn theme_cache_reuses_index_and_invalidates_on_reload() {
        let tmp = TempDir::new("cache_reload");
        let icons_dir = tmp.path.join("icons");

        let theme1_icon = icons_dir.join("ThemeOne/scalable/apps/demo-app.svg");
        touch(&theme1_icon);
        fs::write(
            icons_dir.join("ThemeOne/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps,missing/apps\n\n[scalable/apps]\nSize=64\nMinSize=16\nMaxSize=512\nType=Scalable\nContext=Applications\n\n[missing/apps]\nSize=48\nType=Fixed\n",
        )
        .unwrap();

        let theme2_icon = icons_dir.join("ThemeTwo/scalable/apps/demo-app.svg");
        touch(&theme2_icon);
        fs::write(
            icons_dir.join("ThemeTwo/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=64\nMinSize=16\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        )
        .unwrap();

        let mut resolver = IconThemeResolver::with_dirs(
            vec![icons_dir],
            Vec::new(),
            "ThemeOne".to_string(),
            "application-x-executable".to_string(),
        );

        assert_eq!(
            resolver.resolve_icon_path("demo-app", 64),
            Some(theme1_icon.clone())
        );
        assert_eq!(resolver.cached_themes().len(), 1);
        assert_eq!(resolver.cached_themes()[0].index.directories.len(), 1);
        assert_eq!(
            resolver.resolve_icon_path("demo-app", 64),
            Some(theme1_icon)
        );

        let cfg = DockConfig {
            icon_theme: "ThemeTwo".to_string(),
            ..DockConfig::default()
        };
        resolver.reload_from_config(&cfg);
        assert_eq!(
            resolver.resolve_icon_path("demo-app", 64),
            Some(theme2_icon)
        );
    }
}
