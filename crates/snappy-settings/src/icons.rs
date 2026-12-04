//! Embedded monochrome UI SVG icons and unpremultiplied `snappy-icons` bridge.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use iced::futures::channel::mpsc;
use iced::widget::image;
use iced::widget::svg;
use iced::{Color, Length, Task};
use snappy_core::config::DockConfig;
use snappy_icons::{IconCache, tiny_skia};

/// Embedded symbolic SVG icons rendered crisply at any HiDPI scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiIcon {
    Bolt,
    Layout,
    Motion,
    Palette,
    Launcher,
    Pin,
    Sun,
    Moon,
    Check,
    Revert,
    Reset,
    Close,
    Search,
    Plus,
    Trash,
    ArrowLeft,
    ArrowRight,
    Warning,
    Info,
    Play,
    Refresh,
}

impl UiIcon {
    /// Returns raw SVG bytes for this UI icon (designed on a `24x24` viewBox).
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Bolt => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2 4 14 11 14 10 22 20 10 13 10 13 2"/></svg>"##,
            Self::Layout => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="3"/><path d="M3 15h18"/><path d="M9 15v6"/></svg>"##,
            Self::Motion => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 18c4 0 5-12 8-12s4 12 8 12"/><circle cx="12" cy="6" r="1.5" fill="#ffffff"/></svg>"##,
            Self::Palette => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22a10 10 0 1 1 10-10c0 2.2-1.8 3.5-3.5 3.5H16a2 2 0 0 0-2 2c0 1.4.8 2.5 0 3.5-.6.7-1.2 1-2 1z"/><circle cx="7.5" cy="11.5" r="1" fill="#ffffff"/><circle cx="10.5" cy="7.5" r="1" fill="#ffffff"/><circle cx="15.5" cy="7.5" r="1" fill="#ffffff"/></svg>"##,
            Self::Launcher => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff"><circle cx="6" cy="6" r="2"/><circle cx="12" cy="6" r="2"/><circle cx="18" cy="6" r="2"/><circle cx="6" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="18" cy="12" r="2"/><circle cx="6" cy="18" r="2"/><circle cx="12" cy="18" r="2"/><circle cx="18" cy="18" r="2"/></svg>"##,
            Self::Pin => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 4.5l4.5 4.5-3 3-.5 4-4-4-5 5-2-2 5-5-4-4 4-.5 3-3z"/><path d="M9 15l-5 5"/></svg>"##,
            Self::Sun => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"/></svg>"##,
            Self::Moon => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/></svg>"##,
            Self::Check => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>"##,
            Self::Revert => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5v0a5.5 5.5 0 0 1-5.5 5.5H11"/></svg>"##,
            Self::Reset => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/></svg>"##,
            Self::Close => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18M6 6l12 12"/></svg>"##,
            Self::Search => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/></svg>"##,
            Self::Plus => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 5v14M5 12h14"/></svg>"##,
            Self::Trash => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M10 11v6M14 11v6"/></svg>"##,
            Self::ArrowLeft => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m15 18-6-6 6-6"/></svg>"##,
            Self::ArrowRight => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>"##,
            Self::Warning => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><path d="M12 9v4M12 17h.01"/></svg>"##,
            Self::Info => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 16v-4M12 8h.01"/></svg>"##,
            Self::Play => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff"><polygon points="6 4 20 12 6 20 6 4"/></svg>"##,
            Self::Refresh => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>"##,
        }
    }

    /// Renders this UI icon as a tinted `iced::widget::Svg` at `size` logical pixels.
    pub fn view(self, size: f32, color: Color) -> svg::Svg<'static> {
        svg(svg::Handle::from_memory(self.bytes()))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .style(move |_theme, _status| svg::Style { color: Some(color) })
    }
}

/// Converts a premultiplied RGBA `tiny_skia::Pixmap` to straight RGBA8 bytes suitable for
/// `iced::widget::image::Handle::from_rgba` (avoiding dark fringes on Light-theme cards).
pub fn pixmap_to_straight_rgba(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
    let src = pixmap.data();
    let mut out = Vec::with_capacity(src.len());

    for px in src.as_chunks::<4>().0 {
        let a = px[3];
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            out.extend_from_slice(px);
        } else {
            let a16 = u16::from(a);
            let half = a16 / 2;
            let unpremul = |c: u8| -> u8 {
                let raw = (u16::from(c) * 255 + half) / a16;
                raw.min(255) as u8
            };
            out.extend_from_slice(&[unpremul(px[0]), unpremul(px[1]), unpremul(px[2]), a]);
        }
    }

    out
}

/// Request queued for off-thread icon rasterization.
#[derive(Debug, Clone)]
pub enum IconRequest {
    Class(String),
    Name(String),
    ClassOrName { class: String, icon: Option<String> },
}

/// Straight-RGBA rasterized icon bitmap produced by the background icon loader.
#[derive(Debug, Clone)]
pub struct RasterizedIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Batch of resolved icons streamed back from the background icon loader.
#[derive(Debug, Clone)]
pub struct IconBatchResult {
    pub generation: u64,
    pub items: Arc<Vec<(String, Option<RasterizedIcon>)>>,
}

fn class_key(class_name: &str) -> String {
    class_name.trim().to_ascii_lowercase()
}

fn icon_name_key(icon_name: &str) -> String {
    format!("name:{}", icon_name.trim().to_ascii_lowercase())
}

fn to_rasterized(cached: snappy_icons::CachedIcon) -> RasterizedIcon {
    RasterizedIcon {
        width: cached.pixmap.width(),
        height: cached.pixmap.height(),
        rgba: pixmap_to_straight_rgba(&cached.pixmap),
    }
}

/// Resolves and caches straight-RGBA Iced image handles for application classes off the UI thread.
#[derive(Debug)]
pub struct AppIconLoader {
    cfg: DockConfig,
    handles: HashMap<String, Option<image::Handle>>,
    pending: HashSet<String>,
    generation: u64,
    icon_px: u32,
}

impl AppIconLoader {
    /// Creates an icon loader configured from `DockConfig`, rasterizing at `64 px` for crisp HiDPI thumbnails.
    pub fn from_config(cfg: &DockConfig) -> Self {
        Self {
            cfg: cfg.clone(),
            handles: HashMap::new(),
            pending: HashSet::new(),
            generation: 0,
            icon_px: 64,
        }
    }

    /// Reloads icon theme, fallback, and `[IconOverrides]` when `cfg` changes.
    pub fn reload_from_config(&mut self, cfg: &DockConfig) {
        self.cfg = cfg.clone();
        self.handles.clear();
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    /// Queues missing icons for asynchronous background rasterization and streams batches back.
    pub fn request(&mut self, reqs: Vec<IconRequest>) -> Task<IconBatchResult> {
        let mut filtered = Vec::new();
        let mut claimed_keys = Vec::new();

        for req in reqs {
            match req {
                IconRequest::Class(cls) => {
                    let ck = class_key(&cls);
                    if !ck.is_empty()
                        && !self.handles.contains_key(&ck)
                        && !self.pending.contains(&ck)
                    {
                        self.pending.insert(ck.clone());
                        claimed_keys.push(ck);
                        filtered.push(IconRequest::Class(cls));
                    }
                }
                IconRequest::Name(name) => {
                    let trimmed = name.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let nk = icon_name_key(trimmed);
                    if !self.handles.contains_key(&nk) && !self.pending.contains(&nk) {
                        self.pending.insert(nk.clone());
                        claimed_keys.push(nk);
                        filtered.push(IconRequest::Name(trimmed.to_string()));
                    }
                }
                IconRequest::ClassOrName { class, icon } => {
                    let ck = class_key(&class);
                    let trimmed_icon = icon
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);

                    if ck.is_empty() {
                        if let Some(icon_name) = trimmed_icon {
                            let nk = icon_name_key(&icon_name);
                            if !self.handles.contains_key(&nk) && !self.pending.contains(&nk) {
                                self.pending.insert(nk.clone());
                                claimed_keys.push(nk);
                                filtered.push(IconRequest::Name(icon_name));
                            }
                        }
                        continue;
                    }

                    match self.handles.get(&ck) {
                        Some(Some(_)) => {}
                        Some(None) => {
                            if let Some(icon_name) = trimmed_icon {
                                let nk = icon_name_key(&icon_name);
                                if !self.handles.contains_key(&nk) && !self.pending.contains(&nk) {
                                    self.pending.insert(nk.clone());
                                    claimed_keys.push(nk);
                                    filtered.push(IconRequest::Name(icon_name));
                                }
                            }
                        }
                        None => {
                            if !self.pending.contains(&ck) {
                                self.pending.insert(ck.clone());
                                claimed_keys.push(ck);
                                filtered.push(IconRequest::ClassOrName {
                                    class,
                                    icon: trimmed_icon,
                                });
                            }
                        }
                    }
                }
            }
        }

        if filtered.is_empty() {
            return Task::none();
        }

        let cfg = self.cfg.clone();
        let generation = self.generation;
        let icon_px = self.icon_px;
        let (tx, rx) = mpsc::unbounded();

        let spawn_res = std::thread::Builder::new()
            .name("snappy-icon-loader".into())
            .spawn(move || {
                let mut cache = IconCache::from_config(&cfg);
                for chunk in filtered.chunks(12) {
                    let mut items = Vec::with_capacity(chunk.len());
                    for req in chunk {
                        match req {
                            IconRequest::Class(cls) => {
                                let ck = class_key(cls);
                                let res = cache
                                    .get_for_class(cls, icon_px)
                                    .map(to_rasterized);
                                items.push((ck, res));
                            }
                            IconRequest::Name(name) => {
                                let nk = icon_name_key(name);
                                let res = cache.get_by_name(name, icon_px).map(to_rasterized);
                                items.push((nk, res));
                            }
                            IconRequest::ClassOrName { class, icon } => {
                                let ck = class_key(class);
                                if let Some(cached) = cache.get_for_class(class, icon_px) {
                                    items.push((ck, Some(to_rasterized(cached))));
                                } else {
                                    items.push((ck, None));
                                    if let Some(icon_name) = icon {
                                        let nk = icon_name_key(icon_name);
                                        let res = cache
                                            .get_by_name(icon_name, icon_px)
                                            .map(to_rasterized);
                                        items.push((nk, res));
                                    }
                                }
                            }
                        }
                    }
                    if tx
                        .unbounded_send(IconBatchResult {
                            generation,
                            items: Arc::new(items),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });

        if let Err(err) = spawn_res {
            tracing::warn!("Failed to spawn background icon loader thread: {err}");
            for key in claimed_keys {
                self.pending.remove(&key);
            }
            return Task::none();
        }

        Task::run(rx, |batch| batch)
    }

    /// Applies a completed rasterization batch if it matches the current reload generation.
    pub fn accept(&mut self, batch: IconBatchResult) {
        if batch.generation != self.generation {
            return;
        }
        for (key, maybe_rgba) in batch.items.iter() {
            self.pending.remove(key);
            let handle = maybe_rgba
                .as_ref()
                .map(|img| image::Handle::from_rgba(img.width, img.height, img.rgba.clone()));
            self.handles.insert(key.clone(), handle);
        }
    }

    /// Reads an already-cached Iced image handle for `class_name` without mutation.
    pub fn cached_for_class(&self, class_name: &str) -> Option<&image::Handle> {
        let key = class_key(class_name);
        self.handles.get(&key).and_then(|opt| opt.as_ref())
    }

    /// Reads an already-cached Iced image handle by explicit icon name without mutation.
    pub fn cached_for_icon_name(&self, icon_name: &str) -> Option<&image::Handle> {
        let key = icon_name_key(icon_name);
        self.handles.get(&key).and_then(|opt| opt.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpremultiply_handles_transparent_opaque_and_semi_transparent_edges() {
        let mut pixmap = tiny_skia::Pixmap::new(3, 1).expect("pixmap");
        let pixels = pixmap.data_mut();
        // Pixel 0: transparent
        pixels[0..4].copy_from_slice(&[0, 0, 0, 0]);
        // Pixel 1: opaque purple
        pixels[4..8].copy_from_slice(&[203, 166, 247, 255]);
        // Pixel 2: premultiplied 50% white -> straight (255, 255, 255, 128)
        // 128 in premul RGBA corresponds to (255 * 128 + 127) / 255 = 128
        pixels[8..12].copy_from_slice(&[128, 64, 0, 128]);

        let straight = pixmap_to_straight_rgba(&pixmap);
        assert_eq!(&straight[0..4], &[0, 0, 0, 0]);
        assert_eq!(&straight[4..8], &[203, 166, 247, 255]);
        assert_eq!(&straight[8..12], &[255, 128, 0, 128]);
    }

    #[test]
    fn loader_accept_and_reload_respects_generations_and_pending() {
        let cfg = DockConfig::default();
        let mut loader = AppIconLoader::from_config(&cfg);
        loader.pending.insert("firefox".to_string());
        loader.pending.insert("missing-app".to_string());

        let sample_icon = RasterizedIcon {
            width: 1,
            height: 1,
            rgba: vec![10, 20, 30, 255],
        };

        // Stale generation batch must be ignored.
        loader.accept(IconBatchResult {
            generation: 99,
            items: Arc::new(vec![("firefox".to_string(), Some(sample_icon.clone()))]),
        });
        assert!(loader.cached_for_class("firefox").is_none());
        assert!(loader.pending.contains("firefox"));

        // Matching generation populates cache and clears pending.
        loader.accept(IconBatchResult {
            generation: 0,
            items: Arc::new(vec![
                ("firefox".to_string(), Some(sample_icon)),
                ("missing-app".to_string(), None),
            ]),
        });
        assert!(loader.cached_for_class("Firefox").is_some());
        assert!(loader.cached_for_class("missing-app").is_none());
        assert!(loader.pending.is_empty());

        // Reload increments generation and clears stale handles.
        loader.reload_from_config(&cfg);
        assert_eq!(loader.generation, 1);
        assert!(loader.cached_for_class("firefox").is_none());
    }
}
