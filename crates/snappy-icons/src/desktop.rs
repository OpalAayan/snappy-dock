//! XDG `.desktop` file discovery and window-class to icon-name resolution.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use snappy_core::config::DockConfig;

const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";
const FLATPAK_SYSTEM_APPS: &str = "/var/lib/flatpak/exports/share/applications";

/// Maximum number of cached window-class to icon-name resolutions kept in [`DesktopResolver`].
pub const MAX_DESKTOP_CACHE: usize = 512;

/// Builds the ordered, deduplicated list of XDG `.desktop` application directories.
pub fn desktop_search_dirs(
    xdg_data_home: Option<&OsStr>,
    xdg_data_dirs: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();

    let non_empty_home = home.filter(|v| !v.is_empty());
    let non_empty_xdg_home = xdg_data_home.filter(|v| !v.is_empty());

    if let Some(data_home) = non_empty_xdg_home {
        push_unique(
            &mut dirs,
            &mut seen,
            PathBuf::from(data_home).join("applications"),
        );
    } else if let Some(home_dir) = non_empty_home {
        push_unique(
            &mut dirs,
            &mut seen,
            PathBuf::from(home_dir)
                .join(".local")
                .join("share")
                .join("applications"),
        );
    }

    let data_dirs = xdg_data_dirs
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_XDG_DATA_DIRS);

    for entry in data_dirs.split(':').filter(|s| !s.is_empty()) {
        push_unique(
            &mut dirs,
            &mut seen,
            PathBuf::from(entry).join("applications"),
        );
    }

    push_unique(&mut dirs, &mut seen, PathBuf::from(FLATPAK_SYSTEM_APPS));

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
                .join("applications"),
        );
    }

    dirs
}

/// Returns the default `.desktop` search directories from process environment variables.
pub fn default_desktop_search_dirs() -> Vec<PathBuf> {
    desktop_search_dirs(
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("XDG_DATA_DIRS").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

fn push_unique(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if seen.insert(path.clone()) {
        out.push(path);
    }
}

/// Extracts `Icon=` strictly from the `[Desktop Entry]` section of a `.desktop` file.
pub fn extract_desktop_icon(content: &str) -> Option<String> {
    extract_desktop_entry_key(content, "Icon")
}

/// Extracts `StartupWMClass=` strictly from the `[Desktop Entry]` section of a `.desktop` file.
pub fn extract_desktop_startup_wm_class(content: &str) -> Option<String> {
    extract_desktop_entry_key(content, "StartupWMClass")
}

fn extract_desktop_entry_key(content: &str, target_key: &str) -> Option<String> {
    let mut in_desktop_entry = false;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        if let Some((key, val)) = line.split_once('=')
            && key.trim() == target_key
        {
            let trimmed_val = val.trim();
            if !trimmed_val.is_empty() {
                return Some(trimmed_val.to_string());
            }
            return None;
        }
    }

    None
}

fn try_desktop_icon_file(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    extract_desktop_icon(&content)
}

fn sorted_desktop_filenames(dir: &Path) -> Vec<String> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut names = Vec::new();
    for entry in read_dir.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if let Some(idx) = name.len().checked_sub(8)
            && idx > 0
            && name.is_char_boundary(idx)
            && name[idx..].eq_ignore_ascii_case(".desktop")
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    names
}

fn contains_ascii_case_insensitive(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Resolves compositor window class names to XDG icon names using `.desktop` files
/// and `[IconOverrides]`.
#[derive(Debug, Clone)]
pub struct DesktopResolver {
    dirs: Vec<PathBuf>,
    overrides: BTreeMap<String, String>,
    fallback_icon: String,
    cache: HashMap<String, (Option<String>, u64)>,
    cache_clock: u64,
    max_cache_entries: usize,
}

impl DesktopResolver {
    /// Constructs a resolver from `DockConfig` using standard XDG application directories.
    pub fn from_config(cfg: &DockConfig) -> Self {
        Self::with_dirs(
            default_desktop_search_dirs(),
            cfg.icon_overrides.clone(),
            cfg.icon_fallback.clone(),
        )
    }

    /// Constructs a resolver with explicit `.desktop` directories, overrides, and fallback icon.
    pub fn with_dirs(
        dirs: Vec<PathBuf>,
        overrides: BTreeMap<String, String>,
        fallback_icon: String,
    ) -> Self {
        let normalized_overrides = normalize_overrides(overrides);
        Self {
            dirs,
            overrides: normalized_overrides,
            fallback_icon,
            cache: HashMap::new(),
            cache_clock: 0,
            max_cache_entries: MAX_DESKTOP_CACHE,
        }
    }

    /// Clears the `.desktop` lookup cache and reloads `[IconOverrides]` and fallback icon.
    pub fn reload_from_config(&mut self, cfg: &DockConfig) {
        self.cache.clear();
        self.cache_clock = 0;
        self.overrides = normalize_overrides(cfg.icon_overrides.clone());
        self.fallback_icon = cfg.icon_fallback.clone();
    }

    /// Returns the number of cached class-resolution entries.
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// Returns the configured fallback icon name.
    pub fn fallback_icon(&self) -> &str {
        &self.fallback_icon
    }

    /// Resolves `class_name` via `[IconOverrides]` and the 5-strategy `.desktop` lookup.
    pub fn resolve_desktop_icon(&mut self, class_name: &str) -> Option<String> {
        let trimmed = class_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();

        // Strategy 0: [IconOverrides] (case-insensitive)
        if let Some(override_icon) = self.overrides.get(&lower)
            && !override_icon.is_empty()
        {
            return Some(override_icon.clone());
        }

        if let Some(entry) = self.cache.get_mut(&lower) {
            self.cache_clock = self.cache_clock.saturating_add(1);
            entry.1 = self.cache_clock;
            return entry.0.clone();
        }

        let resolved = self
            .search_exact(trimmed)
            .or_else(|| self.search_lower(&lower))
            .or_else(|| self.search_reverse_dns(trimmed, &lower))
            .or_else(|| self.search_substring(&lower))
            .or_else(|| self.search_startup_wm_class(trimmed));

        if resolved.is_none() {
            tracing::debug!("No .desktop icon match for class '{trimmed}'");
        }
        self.insert_cache(lower, resolved.clone());
        resolved
    }

    fn insert_cache(&mut self, key: String, value: Option<String>) {
        if self.max_cache_entries == 0 {
            return;
        }
        self.cache_clock = self.cache_clock.saturating_add(1);
        if let Some(slot) = self.cache.get_mut(&key) {
            *slot = (value, self.cache_clock);
            return;
        }
        while self.cache.len() >= self.max_cache_entries {
            let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|(_, (_, tick))| *tick)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.cache.remove(&oldest);
        }
        self.cache.insert(key, (value, self.cache_clock));
    }

    /// Resolves `class_name` to an icon name, falling back to `fallback_icon` if unmatched.
    pub fn resolve_icon_name(&mut self, class_name: &str) -> String {
        self.resolve_desktop_icon(class_name)
            .unwrap_or_else(|| self.fallback_icon.clone())
    }

    fn search_exact(&self, class_name: &str) -> Option<String> {
        let filename = format!("{class_name}.desktop");
        for dir in &self.dirs {
            if let Some(icon) = try_desktop_icon_file(&dir.join(&filename)) {
                return Some(icon);
            }
        }
        None
    }

    fn search_lower(&self, lower_class: &str) -> Option<String> {
        let filename = format!("{lower_class}.desktop");
        for dir in &self.dirs {
            if let Some(icon) = try_desktop_icon_file(&dir.join(&filename)) {
                return Some(icon);
            }
        }
        None
    }

    fn search_reverse_dns(&self, class_name: &str, lower_class: &str) -> Option<String> {
        let (_, tail) = class_name.rsplit_once('.')?;
        if tail.is_empty() {
            return None;
        }

        let tail_lower_file = format!("{}.desktop", tail.to_ascii_lowercase());
        let tail_exact_file = format!("{tail}.desktop");
        let full_lower_file = format!("{lower_class}.desktop");

        for dir in &self.dirs {
            if let Some(icon) = try_desktop_icon_file(&dir.join(&tail_lower_file)) {
                return Some(icon);
            }
            if tail_exact_file != tail_lower_file
                && let Some(icon) = try_desktop_icon_file(&dir.join(&tail_exact_file))
            {
                return Some(icon);
            }
            if let Some(icon) = try_desktop_icon_file(&dir.join(&full_lower_file)) {
                return Some(icon);
            }
        }
        None
    }

    fn search_substring(&self, lower_class: &str) -> Option<String> {
        for dir in &self.dirs {
            for filename in sorted_desktop_filenames(dir) {
                if contains_ascii_case_insensitive(&filename, lower_class)
                    && let Some(icon) = try_desktop_icon_file(&dir.join(&filename))
                {
                    return Some(icon);
                }
            }
        }
        None
    }

    fn search_startup_wm_class(&self, class_name: &str) -> Option<String> {
        for dir in &self.dirs {
            for filename in sorted_desktop_filenames(dir) {
                let path = dir.join(&filename);
                let Ok(content) = fs::read_to_string(&path) else {
                    continue;
                };
                if let Some(wmc) = extract_desktop_startup_wm_class(&content)
                    && wmc.eq_ignore_ascii_case(class_name)
                    && let Some(icon) = extract_desktop_icon(&content)
                {
                    return Some(icon);
                }
            }
        }
        None
    }
}

/// Summary of an installed desktop application discovered from `.desktop` entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopAppInfo {
    pub name: String,
    pub class_name: String,
    pub icon: Option<String>,
    pub desktop_id: String,
}

/// Scans `dirs` for visible `[Desktop Entry]` applications (`Type=Application`, not `NoDisplay`/`Hidden`).
pub fn list_installed_apps_in_dirs(dirs: &[PathBuf]) -> Vec<DesktopAppInfo> {
    let mut seen_classes = HashSet::new();
    let mut apps = Vec::new();

    for dir in dirs {
        for filename in sorted_desktop_filenames(dir) {
            let path = dir.join(&filename);
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(app_type) = extract_desktop_entry_key(&content, "Type") else {
                continue;
            };
            if !app_type.eq_ignore_ascii_case("Application") {
                continue;
            }
            if extract_desktop_entry_key(&content, "NoDisplay")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                || extract_desktop_entry_key(&content, "Hidden")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            {
                continue;
            }
            let Some(desktop_id) = filename
                .strip_suffix(".desktop")
                .or_else(|| path.file_stem().and_then(|s| s.to_str()))
                .map(str::to_string)
            else {
                continue;
            };
            let class_name = extract_desktop_startup_wm_class(&content)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| desktop_id.clone());
            if !seen_classes.insert(class_name.to_ascii_lowercase()) {
                continue;
            }
            let name = extract_desktop_entry_key(&content, "Name")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| class_name.clone());
            let icon = extract_desktop_icon(&content);
            apps.push(DesktopAppInfo {
                name,
                class_name,
                icon,
                desktop_id,
            });
        }
    }

    apps.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.class_name.cmp(&b.class_name))
    });
    apps
}

/// Scans standard XDG application directories for installed desktop applications.
pub fn list_installed_apps() -> Vec<DesktopAppInfo> {
    list_installed_apps_in_dirs(&default_desktop_search_dirs())
}

fn normalize_overrides(overrides: BTreeMap<String, String>) -> BTreeMap<String, String> {
    overrides
        .into_iter()
        .filter_map(|(k, v)| {
            let key = k.trim().to_ascii_lowercase();
            if key.is_empty() || v.trim().is_empty() {
                None
            } else {
                Some((key, v))
            }
        })
        .collect()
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
                "snappy_icons_desktop_{label}_{}_{}",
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

    fn write_desktop(dir: &Path, filename: &str, body: &str) {
        fs::write(dir.join(filename), body).unwrap();
    }

    #[test]
    fn desktop_search_dirs_dedups_and_orders() {
        let dirs = desktop_search_dirs(
            Some(OsStr::new("/custom/data")),
            Some(OsStr::new("/usr/local/share:/usr/share:/custom/data")),
            Some(OsStr::new("/home/tester")),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/custom/data/applications"),
                PathBuf::from("/usr/local/share/applications"),
                PathBuf::from("/usr/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
                PathBuf::from("/home/tester/.local/share/flatpak/exports/share/applications"),
            ]
        );

        let fallback_dirs = desktop_search_dirs(None, None, Some(OsStr::new("/home/tester")));
        assert_eq!(
            fallback_dirs,
            vec![
                PathBuf::from("/home/tester/.local/share/applications"),
                PathBuf::from("/usr/local/share/applications"),
                PathBuf::from("/usr/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
                PathBuf::from("/home/tester/.local/share/flatpak/exports/share/applications"),
            ]
        );
    }

    #[test]
    fn extract_reads_only_desktop_entry_section() {
        let content = "\
[Desktop Action NewWindow]
Icon=wrong-action-icon
StartupWMClass=WrongClass

[Desktop Entry]
Name=Demo
Icon=demo-icon
StartupWMClass=DemoClass

[Desktop Action Other]
Icon=another-wrong-icon
";
        assert_eq!(extract_desktop_icon(content).as_deref(), Some("demo-icon"));
        assert_eq!(
            extract_desktop_startup_wm_class(content).as_deref(),
            Some("DemoClass")
        );

        let missing_entry = "[Desktop Action Only]\nIcon=ignored\n";
        assert_eq!(extract_desktop_icon(missing_entry), None);
    }

    #[test]
    fn five_strategies_and_overrides_and_cache() {
        let tmp = TempDir::new("strategies");

        // 1. Exact
        write_desktop(
            &tmp.path,
            "ExactApp.desktop",
            "[Desktop Entry]\nIcon=exact-icon\n",
        );
        // 2. Lowercase
        write_desktop(
            &tmp.path,
            "lowerapp.desktop",
            "[Desktop Entry]\nIcon=lower-icon\n",
        );
        // 3a. Reverse-DNS tail lowercase (org.foo.Bar -> bar.desktop)
        write_desktop(
            &tmp.path,
            "bar.desktop",
            "[Desktop Entry]\nIcon=bar-tail-icon\n",
        );
        // 3b. Reverse-DNS tail exact case (org.foo.Baz -> Baz.desktop)
        write_desktop(
            &tmp.path,
            "Baz.desktop",
            "[Desktop Entry]\nIcon=baz-exact-tail\n",
        );
        // 3c. Reverse-DNS full lowercase (com.example.Qux -> com.example.qux.desktop)
        write_desktop(
            &tmp.path,
            "com.example.qux.desktop",
            "[Desktop Entry]\nIcon=qux-full-icon\n",
        );
        // 4. Substring (deterministic lexicographical order: alpha-sub beats zeta-sub)
        write_desktop(
            &tmp.path,
            "alpha-submatch.desktop",
            "[Desktop Entry]\nIcon=alpha-sub-icon\n",
        );
        write_desktop(
            &tmp.path,
            "zeta-submatch.desktop",
            "[Desktop Entry]\nIcon=zeta-sub-icon\n",
        );
        // 5. StartupWMClass
        write_desktop(
            &tmp.path,
            "unrelated-name.desktop",
            "[Desktop Entry]\nStartupWMClass=WeirdWMClass\nIcon=wmclass-icon\n",
        );

        let mut overrides = BTreeMap::new();
        overrides.insert("ExactApp".to_string(), "override-exact".to_string());

        let mut resolver = DesktopResolver::with_dirs(
            vec![tmp.path.clone()],
            overrides,
            "application-x-executable".to_string(),
        );

        // Strategy 0: case-insensitive override beats exact .desktop
        assert_eq!(
            resolver.resolve_desktop_icon("exactapp").as_deref(),
            Some("override-exact")
        );

        // Remove override via reload_from_config and test Strategy 1..5
        let cfg = DockConfig {
            icon_fallback: "fallback-icon".to_string(),
            ..Default::default()
        };
        resolver.reload_from_config(&cfg);

        assert_eq!(
            resolver.resolve_desktop_icon("ExactApp").as_deref(),
            Some("exact-icon")
        );
        assert_eq!(
            resolver.resolve_desktop_icon("LowerApp").as_deref(),
            Some("lower-icon")
        );
        assert_eq!(
            resolver.resolve_desktop_icon("org.foo.Bar").as_deref(),
            Some("bar-tail-icon")
        );
        assert_eq!(
            resolver.resolve_desktop_icon("org.foo.Baz").as_deref(),
            Some("baz-exact-tail")
        );
        assert_eq!(
            resolver.resolve_desktop_icon("com.example.Qux").as_deref(),
            Some("qux-full-icon")
        );
        assert_eq!(
            resolver.resolve_desktop_icon("submatch").as_deref(),
            Some("alpha-sub-icon")
        );
        assert_eq!(
            resolver.resolve_desktop_icon("weirdwmclass").as_deref(),
            Some("wmclass-icon")
        );
        assert_eq!(
            resolver.resolve_icon_name("nonexistent-app"),
            "fallback-icon"
        );

        // Verify cache persists after deleting file on disk
        fs::remove_file(tmp.path.join("ExactApp.desktop")).unwrap();
        assert_eq!(
            resolver.resolve_desktop_icon("ExactApp").as_deref(),
            Some("exact-icon")
        );
    }

    #[test]
    fn list_installed_apps_filters_hidden_and_deduplicates() {
        let tmp = TempDir::new("list_apps");
        let d1 = tmp.path.join("d1");
        let d2 = tmp.path.join("d2");
        fs::create_dir_all(&d1).unwrap();
        fs::create_dir_all(&d2).unwrap();

        write_desktop(
            &d1,
            "firefox.desktop",
            "[Desktop Entry]\nType=Application\nName=Firefox\nIcon=firefox\n",
        );
        write_desktop(
            &d1,
            "hidden.desktop",
            "[Desktop Entry]\nType=Application\nName=Hidden\nNoDisplay=true\n",
        );
        write_desktop(
            &d2,
            "code.desktop",
            "[Desktop Entry]\nType=Application\nName=Visual Studio Code\nStartupWMClass=Code\nIcon=vscode\n",
        );
        write_desktop(
            &d2,
            "firefox-dup.desktop",
            "[Desktop Entry]\nType=Application\nName=Firefox Lower Priority\nStartupWMClass=firefox\n",
        );

        let apps = list_installed_apps_in_dirs(&[d1, d2]);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "Firefox");
        assert_eq!(apps[0].class_name, "firefox");
        assert_eq!(apps[1].name, "Visual Studio Code");
        assert_eq!(apps[1].class_name, "Code");
    }

    #[test]
    fn desktop_cache_is_bounded() {
        let tmp = TempDir::new("bounded_desktop");
        let mut resolver =
            DesktopResolver::with_dirs(vec![tmp.path.clone()], BTreeMap::new(), String::new());
        for i in 0..(MAX_DESKTOP_CACHE + 25) {
            let _ = resolver.resolve_desktop_icon(&format!("ephemeral-app-{i}"));
        }
        assert_eq!(resolver.cache_len(), MAX_DESKTOP_CACHE);
    }
}
