//! SVG/PNG icon rasterizer and in-memory `tiny_skia::Pixmap` cache.

use std::collections::HashMap;
use std::fs;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::imageops::FilterType;
use snappy_core::color::Color;
use snappy_core::config::DockConfig;

use crate::desktop::DesktopResolver;
use crate::theme::IconThemeResolver;

/// Maximum number of rasterized `(path, target_px)` entries kept in [`IconCache`].
pub const MAX_PATH_CACHE: usize = 256;
/// Maximum number of resolved `(class_name, target_px)` entries kept in [`IconCache`].
pub const MAX_CLASS_CACHE: usize = 512;
/// Maximum number of resolved `(icon_name_or_path, target_px)` entries kept in [`IconCache`].
pub const MAX_NAME_CACHE: usize = 512;

#[derive(Debug, Clone)]
struct BoundedLru<K, V> {
    entries: HashMap<K, (V, u64)>,
    max_cap: usize,
    clock: u64,
}

impl<K: Eq + Hash + Clone, V> BoundedLru<K, V> {
    fn new(max_cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_cap,
            clock: 0,
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.clock = 0;
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.saturating_add(1);
        entry.1 = self.clock;
        Some(&entry.0)
    }

    fn insert(&mut self, key: K, value: V) {
        if self.max_cap == 0 {
            return;
        }
        self.clock = self.clock.saturating_add(1);
        if let Some(slot) = self.entries.get_mut(&key) {
            *slot = (value, self.clock);
            return;
        }
        while self.entries.len() >= self.max_cap {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, tick))| *tick)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(key, (value, self.clock));
    }
}

/// Supported on-disk icon file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconFormat {
    Svg,
    Png,
}

/// A rasterized icon cached at a target physical pixel dimension.
#[derive(Debug, Clone)]
pub struct CachedIcon {
    pub icon_name: String,
    pub path: PathBuf,
    pub format: IconFormat,
    pub pixmap: Arc<tiny_skia::Pixmap>,
}

/// Resolves and rasterizes icons once per `(path, target_px)` and caches them in
/// bounded LRU maps in memory.
#[derive(Debug)]
pub struct IconCache {
    desktop: DesktopResolver,
    theme: IconThemeResolver,
    path_cache: BoundedLru<(PathBuf, u32), CachedIcon>,
    class_cache: BoundedLru<(String, u32), Option<CachedIcon>>,
    name_cache: BoundedLru<(String, u32), Option<CachedIcon>>,
    rasterize_count: usize,
}

impl IconCache {
    /// Builds an `IconCache` configured from `DockConfig`.
    pub fn from_config(cfg: &DockConfig) -> Self {
        Self::new(
            DesktopResolver::from_config(cfg),
            IconThemeResolver::from_config(cfg),
        )
    }

    /// Creates an `IconCache` from explicit desktop and theme resolvers with default bounds.
    pub fn new(desktop: DesktopResolver, theme: IconThemeResolver) -> Self {
        Self::with_capacities(
            desktop,
            theme,
            MAX_PATH_CACHE,
            MAX_CLASS_CACHE,
            MAX_NAME_CACHE,
        )
    }

    /// Creates an `IconCache` with explicit maximum capacities for each internal cache.
    pub fn with_capacities(
        desktop: DesktopResolver,
        theme: IconThemeResolver,
        path_cap: usize,
        class_cap: usize,
        name_cap: usize,
    ) -> Self {
        Self {
            desktop,
            theme,
            path_cache: BoundedLru::new(path_cap),
            class_cache: BoundedLru::new(class_cap),
            name_cache: BoundedLru::new(name_cap),
            rasterize_count: 0,
        }
    }

    /// Returns the number of cached `(path, target_px)` pixmap entries.
    pub fn path_cache_len(&self) -> usize {
        self.path_cache.len()
    }

    /// Returns the number of cached `(class_name, target_px)` entries.
    pub fn class_cache_len(&self) -> usize {
        self.class_cache.len()
    }

    /// Returns the number of cached `(icon_name, target_px)` entries.
    pub fn name_cache_len(&self) -> usize {
        self.name_cache.len()
    }

    /// Computes the physical pixel size to rasterize icons at for maximum crispness.
    pub fn target_pixel_size(icon_size: u32, max_scale: f64, output_scale: f64) -> u32 {
        let safe_max_scale = if max_scale.is_finite() {
            max_scale.max(1.0)
        } else {
            1.0
        };
        let safe_output_scale = if output_scale.is_finite() {
            output_scale.max(0.5)
        } else {
            1.0
        };
        (icon_size as f64 * safe_max_scale * safe_output_scale)
            .ceil()
            .max(1.0) as u32
    }

    /// Reloads overrides, theme, and fallback settings from `DockConfig` and clears pixmaps.
    pub fn reload_from_config(&mut self, cfg: &DockConfig) {
        self.desktop.reload_from_config(cfg);
        self.theme.reload_from_config(cfg);
        self.clear_pixmaps();
    }

    /// Clears all cached pixmaps and resolved lookup caches (e.g. on config or scale change).
    pub fn clear_pixmaps(&mut self) {
        self.path_cache.clear();
        self.class_cache.clear();
        self.name_cache.clear();
    }

    /// Returns the total number of times an SVG or PNG was decoded/rasterized from disk.
    pub fn rasterize_count(&self) -> usize {
        self.rasterize_count
    }

    /// Resolves, rasterizes (on miss), and caches the icon for a compositor window class.
    pub fn get_for_class(&mut self, class_name: &str, target_px: u32) -> Option<CachedIcon> {
        if target_px == 0 {
            return None;
        }
        let trimmed = class_name.trim();
        let lower_class = trimmed.to_ascii_lowercase();
        let cache_key = (lower_class.clone(), target_px);

        if let Some(cached) = self.class_cache.get(&cache_key) {
            return cached.clone();
        }

        let resolved = self.resolve_class_uncached(trimmed, &lower_class, target_px);
        self.class_cache.insert(cache_key, resolved.clone());
        resolved
    }

    /// Resolves, rasterizes (on miss), and caches an icon by explicit name or path.
    pub fn get_by_name(&mut self, icon_name_or_path: &str, target_px: u32) -> Option<CachedIcon> {
        if target_px == 0 {
            return None;
        }
        let trimmed = icon_name_or_path.trim();
        if trimmed.is_empty() {
            return None;
        }
        let cache_key = (trimmed.to_string(), target_px);
        if let Some(cached) = self.name_cache.get(&cache_key) {
            return cached.clone();
        }

        let resolved = if let Some(path) = self.theme.resolve_icon_path(trimmed, target_px) {
            self.load_or_cache_path(trimmed, path, target_px)
        } else {
            let fallback = self.theme.fallback_icon().to_string();
            if !fallback.is_empty() && fallback != trimmed {
                self.theme
                    .resolve_icon_path(&fallback, target_px)
                    .and_then(|path| self.load_or_cache_path(&fallback, path, target_px))
            } else {
                None
            }
        };

        self.name_cache.insert(cache_key, resolved.clone());
        resolved
    }

    fn resolve_class_uncached(
        &mut self,
        trimmed_class: &str,
        lower_class: &str,
        target_px: u32,
    ) -> Option<CachedIcon> {
        if !trimmed_class.is_empty() {
            if let Some(desktop_icon) = self.desktop.resolve_desktop_icon(trimmed_class)
                && let Some(path) = self.theme.resolve_icon_path(&desktop_icon, target_px)
                && let Some(cached) = self.load_or_cache_path(&desktop_icon, path, target_px)
            {
                return Some(cached);
            }

            if let Some(path) = self.theme.resolve_icon_path(trimmed_class, target_px)
                && let Some(cached) = self.load_or_cache_path(trimmed_class, path, target_px)
            {
                return Some(cached);
            }

            if lower_class != trimmed_class
                && let Some(path) = self.theme.resolve_icon_path(lower_class, target_px)
                && let Some(cached) = self.load_or_cache_path(lower_class, path, target_px)
            {
                return Some(cached);
            }
        }

        let fallback = self.desktop.fallback_icon().to_string();
        if !fallback.is_empty()
            && let Some(path) = self.theme.resolve_icon_path(&fallback, target_px)
        {
            return self.load_or_cache_path(&fallback, path, target_px);
        }

        None
    }

    fn load_or_cache_path(
        &mut self,
        icon_name: &str,
        path: PathBuf,
        target_px: u32,
    ) -> Option<CachedIcon> {
        let key = (path.clone(), target_px);
        if let Some(existing) = self.path_cache.get(&key) {
            return Some(CachedIcon {
                icon_name: icon_name.to_string(),
                path: existing.path.clone(),
                format: existing.format,
                pixmap: Arc::clone(&existing.pixmap),
            });
        }

        let bytes = match fs::read(&path) {
            Ok(data) => data,
            Err(err) => {
                tracing::warn!("Failed to read icon {}: {err}", path.display());
                return None;
            }
        };

        let format = detect_icon_format(&path, &bytes)?;
        let pixmap = match format {
            IconFormat::Svg => rasterize_svg(&bytes, target_px),
            IconFormat::Png => rasterize_png(&bytes, target_px),
        }?;

        self.rasterize_count += 1;
        let entry = CachedIcon {
            icon_name: icon_name.to_string(),
            path,
            format,
            pixmap: Arc::new(pixmap),
        };
        self.path_cache.insert(key, entry.clone());
        Some(entry)
    }
}

fn detect_icon_format(path: &Path, bytes: &[u8]) -> Option<IconFormat> {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("svg") {
            return Some(IconFormat::Svg);
        }
        if ext.eq_ignore_ascii_case("png") {
            return Some(IconFormat::Png);
        }
    }

    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(IconFormat::Png);
    }

    let prefix = std::str::from_utf8(&bytes[..bytes.len().min(256)]).ok()?;
    let trimmed = prefix.trim_start();
    if trimmed.starts_with("<svg") || trimmed.starts_with("<?xml") {
        return Some(IconFormat::Svg);
    }

    None
}

/// Rasterizes SVG bytes centered and aspect-fit into a `target_px x target_px` premultiplied `Pixmap`.
pub fn rasterize_svg(bytes: &[u8], target_px: u32) -> Option<tiny_skia::Pixmap> {
    if target_px == 0 {
        return None;
    }

    let options = resvg::usvg::Options::default();
    let tree = match resvg::usvg::Tree::from_data(bytes, &options) {
        Ok(t) => t,
        Err(err) => {
            tracing::warn!("Failed to parse SVG icon: {err}");
            return None;
        }
    };

    let size = tree.size();
    let tree_w = size.width();
    let tree_h = size.height();
    if !tree_w.is_finite() || !tree_h.is_finite() || tree_w <= 0.0 || tree_h <= 0.0 {
        return None;
    }

    let target_f = target_px as f32;
    let scale = (target_f / tree_w).min(target_f / tree_h);
    let dx = (target_f - tree_w * scale) * 0.5;
    let dy = (target_f - tree_h * scale) * 0.5;

    let mut pixmap = tiny_skia::Pixmap::new(target_px, target_px)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(pixmap)
}

/// Decodes PNG bytes, scales aspect-preserving into `target_px x target_px`, and premultiplies RGBA.
pub fn rasterize_png(bytes: &[u8], target_px: u32) -> Option<tiny_skia::Pixmap> {
    if target_px == 0 {
        return None;
    }

    let img = match image::load_from_memory_with_format(bytes, image::ImageFormat::Png) {
        Ok(i) => i,
        Err(err) => {
            tracing::warn!("Failed to decode PNG icon: {err}");
            return None;
        }
    };

    let rgba = img.to_rgba8();
    let (src_w, src_h) = rgba.dimensions();
    if src_w == 0 || src_h == 0 {
        return None;
    }

    let mut pixmap = tiny_skia::Pixmap::new(target_px, target_px)?;
    if src_w == target_px && src_h == target_px {
        blit_premultiplied(&rgba, 0, 0, target_px, &mut pixmap);
        return Some(pixmap);
    }

    let scale = (target_px as f64 / src_w as f64).min(target_px as f64 / src_h as f64);
    let dst_w = ((src_w as f64 * scale).round() as u32).clamp(1, target_px);
    let dst_h = ((src_h as f64 * scale).round() as u32).clamp(1, target_px);

    let off_x = (target_px - dst_w) / 2;
    let off_y = (target_px - dst_h) / 2;

    if dst_w == src_w && dst_h == src_h {
        blit_premultiplied(&rgba, off_x, off_y, target_px, &mut pixmap);
    } else {
        let resized = image::imageops::resize(&rgba, dst_w, dst_h, FilterType::Lanczos3);
        blit_premultiplied(&resized, off_x, off_y, target_px, &mut pixmap);
    }

    Some(pixmap)
}

fn blit_premultiplied(
    src: &image::RgbaImage,
    off_x: u32,
    off_y: u32,
    target_px: u32,
    pixmap: &mut tiny_skia::Pixmap,
) {
    let dst = pixmap.data_mut();
    for (y, row) in src.rows().enumerate() {
        let dst_y = off_y + y as u32;
        for (x, px) in row.enumerate() {
            let dst_x = off_x + x as u32;
            let idx = ((dst_y * target_px + dst_x) * 4) as usize;
            let [r, g, b, a] = px.0;
            let pm = Color::from_rgba(r, g, b, a).to_premultiplied_rgba();
            dst[idx..idx + 4].copy_from_slice(&pm);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, codecs::png::PngEncoder};
    use std::collections::BTreeMap;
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
                "snappy_icons_cache_{label}_{}_{}",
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

    fn make_png_bytes(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut buf = Vec::new();
        let raw: Vec<u8> = rgba
            .iter()
            .copied()
            .cycle()
            .take((width * height * 4) as usize)
            .collect();
        let encoder = PngEncoder::new(&mut buf);
        encoder
            .write_image(&raw, width, height, image::ExtendedColorType::Rgba8)
            .unwrap();
        buf
    }

    #[test]
    fn target_pixel_size_calculation() {
        assert_eq!(IconCache::target_pixel_size(48, 1.78, 1.0), 86);
        assert_eq!(IconCache::target_pixel_size(48, 1.0, 2.0), 96);
        assert_eq!(IconCache::target_pixel_size(48, 0.5, 0.1), 24);
        assert_eq!(IconCache::target_pixel_size(48, 1.0, 0.75), 36);
        assert_eq!(IconCache::target_pixel_size(0, 1.0, 1.0), 1);
    }

    #[test]
    fn rasterize_svg_produces_non_empty_premultiplied_pixmap() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="2" width="20" height="20" fill="#ff0000"/></svg>"##;
        let pixmap = rasterize_svg(svg, 64).unwrap();
        assert_eq!(pixmap.width(), 64);
        assert_eq!(pixmap.height(), 64);

        let non_zero = pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0 && px[0] > 0);
        assert!(non_zero, "expected red pixels in rasterized SVG");
    }

    #[test]
    fn rasterize_png_scales_centers_and_premultiplies() {
        // 16x8 semi-transparent pure red: premultiplied at center should be [128, 0, 0, 128]
        let png = make_png_bytes(16, 8, [255, 0, 0, 128]);
        let pixmap = rasterize_png(&png, 32).unwrap();
        assert_eq!(pixmap.width(), 32);
        assert_eq!(pixmap.height(), 32);

        // Top row (y=0) is letterbox transparent padding because 16x8 -> 32x16 centered at y=8..24
        let top_px = &pixmap.data()[0..4];
        assert_eq!(top_px, &[0, 0, 0, 0]);

        // Center pixel (x=16, y=16) should be premultiplied [128, 0, 0, 128]
        let center_idx = ((16 * 32 + 16) * 4) as usize;
        let center_px = &pixmap.data()[center_idx..center_idx + 4];
        assert_eq!(center_px, &[128, 0, 0, 128]);
    }

    #[test]
    fn cache_hits_do_not_re_rasterize_and_supports_class_and_name_fallback() {
        let tmp = TempDir::new("cache_hits");
        let apps_dir = tmp.path.join("applications");
        let icons_dir = tmp.path.join("icons");
        let hicolor_svg_dir = icons_dir.join("hicolor/scalable/apps");
        let hicolor_png_dir = icons_dir.join("hicolor/48x48/apps");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::create_dir_all(&hicolor_svg_dir).unwrap();
        fs::create_dir_all(&hicolor_png_dir).unwrap();

        fs::write(
            icons_dir.join("hicolor/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps,48x48/apps\n\n[scalable/apps]\nSize=128\nMinSize=1\nMaxSize=512\nType=Scalable\nContext=Applications\n\n[48x48/apps]\nSize=48\nType=Fixed\nContext=Applications\n",
        )
        .unwrap();

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><circle cx="16" cy="16" r="14" fill="#00ff00"/></svg>"##;
        fs::write(hicolor_svg_dir.join("my-browser.svg"), svg).unwrap();
        fs::write(
            hicolor_png_dir.join("raw-class.png"),
            make_png_bytes(48, 48, [0, 128, 255, 255]),
        )
        .unwrap();
        fs::write(
            hicolor_svg_dir.join("application-x-executable.svg"),
            svg,
        )
        .unwrap();

        fs::write(
            apps_dir.join("MyBrowser.desktop"),
            "[Desktop Entry]\nIcon=my-browser\n",
        )
        .unwrap();

        let desktop = DesktopResolver::with_dirs(
            vec![apps_dir],
            BTreeMap::new(),
            "application-x-executable".to_string(),
        );
        let theme = IconThemeResolver::with_dirs(
            vec![icons_dir],
            Vec::new(),
            String::new(),
            "application-x-executable".to_string(),
        );
        let mut cache = IconCache::new(desktop, theme);

        let first = cache.get_for_class("MyBrowser", 64).unwrap();
        assert_eq!(first.format, IconFormat::Svg);
        assert_eq!(first.icon_name, "my-browser");
        assert_eq!(cache.rasterize_count(), 1);

        // Repeated class hit and by-name hit on same underlying path must NOT re-rasterize
        let second = cache.get_for_class("mybrowser", 64).unwrap();
        let by_name = cache.get_by_name("my-browser", 64).unwrap();
        assert_eq!(cache.rasterize_count(), 1);
        assert!(Arc::ptr_eq(&first.pixmap, &second.pixmap));
        assert!(Arc::ptr_eq(&first.pixmap, &by_name.pixmap));

        // Class without .desktop falls back to direct icon lookup by class name
        let raw_class = cache.get_for_class("Raw-Class", 48).unwrap();
        assert_eq!(raw_class.format, IconFormat::Png);
        assert_eq!(cache.rasterize_count(), 2);

        // Unknown class falls back to fallback_icon
        let fallback = cache.get_for_class("totally-unknown", 64).unwrap();
        assert_eq!(fallback.icon_name, "application-x-executable");
        assert_eq!(cache.rasterize_count(), 3);

        // Clearing pixmaps forces fresh rasterization on next request
        cache.clear_pixmaps();
        let after_clear = cache.get_for_class("MyBrowser", 64).unwrap();
        assert_eq!(after_clear.format, IconFormat::Svg);
        assert_eq!(cache.rasterize_count(), 4);
    }

    #[test]
    fn lru_eviction_enforces_cache_bounds_and_keeps_hot_entries() {
        let tmp = TempDir::new("bounded_lru");
        let apps_dir = tmp.path.join("applications");
        let icons_dir = tmp.path.join("icons");
        let hicolor_svg_dir = icons_dir.join("hicolor/scalable/apps");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::create_dir_all(&hicolor_svg_dir).unwrap();

        fs::write(
            icons_dir.join("hicolor/index.theme"),
            "[Icon Theme]\nDirectories=scalable/apps\n\n[scalable/apps]\nSize=128\nMinSize=1\nMaxSize=512\nType=Scalable\nContext=Applications\n",
        )
        .unwrap();

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#3366ff"/></svg>"##;
        for name in ["app-a", "app-b", "app-c", "app-d"] {
            fs::write(hicolor_svg_dir.join(format!("{name}.svg")), svg).unwrap();
        }

        let desktop = DesktopResolver::with_dirs(vec![apps_dir], BTreeMap::new(), String::new());
        let theme = IconThemeResolver::with_dirs(
            vec![icons_dir],
            Vec::new(),
            String::new(),
            String::new(),
        );
        let mut cache = IconCache::with_capacities(desktop, theme, 2, 3, 2);

        // Insert app-a, then app-b; touch app-a so app-b becomes LRU.
        let a1 = cache.get_for_class("app-a", 32).unwrap();
        let _b1 = cache.get_for_class("app-b", 32).unwrap();
        assert_eq!(cache.path_cache_len(), 2);
        assert_eq!(cache.class_cache_len(), 2);
        let _a_hit = cache.get_for_class("app-a", 32).unwrap();
        assert_eq!(cache.rasterize_count(), 2);

        // Inserting app-c evicts app-b (LRU) from path_cache (cap=2), keeping app-a hot.
        let _c1 = cache.get_for_class("app-c", 32).unwrap();
        assert_eq!(cache.path_cache_len(), 2);
        assert_eq!(cache.class_cache_len(), 3);
        assert_eq!(cache.rasterize_count(), 3);

        // Touching app-a must still be a zero-rasterize hit in both class_cache and path_cache.
        let a2 = cache.get_for_class("app-a", 32).unwrap();
        assert!(Arc::ptr_eq(&a1.pixmap, &a2.pixmap));
        assert_eq!(cache.rasterize_count(), 3);

        // Adding a 4th class enforces class_cache cap=3 and path_cache cap=2.
        let _d1 = cache.get_for_class("app-d", 32).unwrap();
        assert_eq!(cache.path_cache_len(), 2);
        assert_eq!(cache.class_cache_len(), 3);

        // Name cache also stays bounded at cap=2 across many queries.
        for name in ["app-a", "app-b", "app-c", "app-d"] {
            let _ = cache.get_by_name(name, 32);
        }
        assert_eq!(cache.name_cache_len(), 2);
    }
}
