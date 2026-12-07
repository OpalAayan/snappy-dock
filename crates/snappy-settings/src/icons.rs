//! GPU icon pipeline: SVG UI glyph cache + non-blocking worker thread uploading
//! `tiny_skia::Pixmap` straight into GTK `gdk::MemoryTexture` (`R8g8b8a8Premultiplied`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk};

mod fixed_icon_imp {
    use super::*;

    #[derive(Default)]
    pub struct FixedIconWidget {
        pub state: RefCell<(i32, Option<gdk::Texture>)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FixedIconWidget {
        const NAME: &'static str = "SnappyFixedIconWidget";
        type Type = super::FixedIconWidget;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for FixedIconWidget {}

    impl WidgetImpl for FixedIconWidget {
        fn measure(
            &self,
            _orientation: gtk4::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let size = self.state.borrow().0.max(1);
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            let w = widget.width() as f32;
            let h = widget.height() as f32;
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            if let Some(ref tex) = self.state.borrow().1 {
                let side = w.min(h);
                let x = (w - side) * 0.5;
                let y = (h - side) * 0.5;
                let rect = graphene::Rect::new(x, y, side, side);
                snapshot.append_scaled_texture(tex, gsk::ScalingFilter::Trilinear, &rect);
            }
        }
    }
}

glib::wrapper! {
    /// Fixed-size GPU-composited icon widget that ignores intrinsic texture dimensions.
    pub struct FixedIconWidget(ObjectSubclass<fixed_icon_imp::FixedIconWidget>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl FixedIconWidget {
    /// Creates a fixed `size × size` icon widget displaying an optional `gdk::Texture`.
    pub fn new(size: i32, tex: Option<gdk::Texture>) -> Self {
        let obj: Self = glib::Object::new();
        *obj.imp().state.borrow_mut() = (size.max(1), tex);
        obj.set_valign(gtk4::Align::Center);
        obj.set_halign(gtk4::Align::Center);
        obj.set_hexpand(false);
        obj.set_vexpand(false);
        obj
    }

    /// Replaces the displayed texture in place and schedules a redraw.
    pub fn set_texture(&self, tex: Option<gdk::Texture>) {
        self.imp().state.borrow_mut().1 = tex;
        self.queue_draw();
    }
}
use snappy_core::config::DockConfig;
use snappy_icons::IconCache;
use snappy_icons::cache::rasterize_svg;

const UI_RASTER_PX: u32 = 32;
const APP_LOGO_SVG: &[u8] = include_bytes!("../../../assets/logo.svg");
const APP_LOGO_RASTER_PX: u32 = 128;

/// Built-in crisp symbolic vector icons used across navigation, cards, and toolbar actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiIcon {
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
    ArrowUp,
    ArrowDown,
    ChevronDown,
    ChevronUp,
    Grip,
    PaletteEdit,
    Warning,
    Info,
    Play,
    Refresh,
}

impl UiIcon {
    /// Returns raw white `#ffffff` SVG bytes on a `24×24` viewBox.
    pub const fn bytes(self) -> &'static [u8] {
        match self {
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
            Self::ArrowUp => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>"##,
            Self::ArrowDown => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"##,
            Self::ChevronDown => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>"##,
            Self::ChevronUp => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>"##,
            Self::Grip => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff"><circle cx="9" cy="6" r="1.7"/><circle cx="15" cy="6" r="1.7"/><circle cx="9" cy="12" r="1.7"/><circle cx="15" cy="12" r="1.7"/><circle cx="9" cy="18" r="1.7"/><circle cx="15" cy="18" r="1.7"/></svg>"##,
            Self::PaletteEdit => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8.5" cy="8.5" r="1.5" fill="#ffffff"/><path d="m21 15-5-5L5 21"/></svg>"##,
            Self::Warning => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0z"/><path d="M12 9v4M12 17h.01"/></svg>"##,
            Self::Info => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 16v-4M12 8h.01"/></svg>"##,
            Self::Play => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="#ffffff"><polygon points="6 4 20 12 6 20 6 4"/></svg>"##,
            Self::Refresh => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>"##,
        }
    }

    /// Returns a cached GPU `gdk::Texture` tinted to `color` (premultiplied RGBA8).
    pub fn texture(self, color: gdk::RGBA) -> Option<gdk::Texture> {
        let r = (color.red().clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (color.green().clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (color.blue().clamp(0.0, 1.0) * 255.0).round() as u32;
        let a = (color.alpha().clamp(0.0, 1.0) * 255.0).round() as u32;
        let key = (r << 24) | (g << 16) | (b << 8) | a;

        UI_ICON_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if let Some(tex) = cache.tinted.get(&(self, key)) {
                return Some(tex.clone());
            }

            let mask = if let Some(m) = cache.masks.get(&self) {
                Rc::clone(m)
            } else {
                let pix = rasterize_svg(self.bytes(), UI_RASTER_PX)?;
                let alpha_mask: Vec<u8> = pix.data().iter().skip(3).step_by(4).copied().collect();
                let rc = Rc::new(alpha_mask);
                cache.masks.insert(self, Rc::clone(&rc));
                rc
            };

            let mut out = Vec::with_capacity(mask.len() * 4);
            for &cov in mask.iter() {
                if cov == 0 || a == 0 {
                    out.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    let eff_a = (u32::from(cov) * a + 127) / 255;
                    let pr = (r * eff_a + 127) / 255;
                    let pg = (g * eff_a + 127) / 255;
                    let pb = (b * eff_a + 127) / 255;
                    out.extend_from_slice(&[pr as u8, pg as u8, pb as u8, eff_a as u8]);
                }
            }

            let bytes = glib::Bytes::from_owned(out);
            let tex = gdk::MemoryTexture::new(
                UI_RASTER_PX as i32,
                UI_RASTER_PX as i32,
                gdk::MemoryFormat::R8g8b8a8Premultiplied,
                &bytes,
                (UI_RASTER_PX * 4) as usize,
            )
            .upcast::<gdk::Texture>();

            cache.tinted.insert((self, key), tex.clone());
            Some(tex)
        })
    }

    /// Creates a crisp fixed-size GPU icon widget displaying this icon at `size` logical pixels.
    pub fn image(self, size: i32, color: gdk::RGBA) -> FixedIconWidget {
        FixedIconWidget::new(size, self.texture(color))
    }

    /// Updates an existing `FixedIconWidget` in place to match a new palette/tint.
    pub fn apply_to(self, widget: &FixedIconWidget, color: gdk::RGBA) {
        if let Some(tex) = self.texture(color) {
            widget.set_texture(Some(tex));
        }
    }
}

#[derive(Default)]
struct UiIconCache {
    masks: HashMap<UiIcon, Rc<Vec<u8>>>,
    tinted: HashMap<(UiIcon, u32), gdk::Texture>,
    logo: Option<Option<gdk::Texture>>,
}

thread_local! {
    static UI_ICON_CACHE: RefCell<UiIconCache> = RefCell::new(UiIconCache::default());
}

/// Rasterizes the embedded `assets/logo.svg` once at HiDPI resolution and returns a `FixedIconWidget`.
pub fn app_logo_widget(size: i32) -> FixedIconWidget {
    let tex = UI_ICON_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(ref cached) = cache.logo {
            return cached.clone();
        }
        let built = rasterize_svg(APP_LOGO_SVG, APP_LOGO_RASTER_PX).map(|pix| {
            let bytes = glib::Bytes::from_owned(pix.data().to_vec());
            gdk::MemoryTexture::new(
                pix.width() as i32,
                pix.height() as i32,
                gdk::MemoryFormat::R8g8b8a8Premultiplied,
                &bytes,
                (pix.width() * 4) as usize,
            )
            .upcast::<gdk::Texture>()
        });
        cache.logo = Some(built.clone());
        built
    });
    FixedIconWidget::new(size, tex)
}

/// Application icon metadata rendered inside GPU canvas previews and the pinned shelf.
#[derive(Debug, Clone)]
pub struct PreviewIconItem {
    pub class_name: String,
    pub label: String,
    pub texture: Option<gdk::Texture>,
}

/// Request queued for off-thread icon rasterization.
#[derive(Debug, Clone)]
pub enum IconRequest {
    Class(String),
    Name(String),
    ClassOrName { class: String, icon: Option<String> },
}

/// Premultiplied RGBA8 bitmap streamed back from the persistent background worker.
#[derive(Debug, Clone)]
pub struct RasterizedIcon {
    pub width: u32,
    pub height: u32,
    pub premul_rgba: Vec<u8>,
}

/// Batch of resolved icons streamed from the worker thread to the GTK main thread.
#[derive(Debug, Clone)]
pub struct IconBatchResult {
    pub generation: u64,
    pub items: Vec<(String, Option<RasterizedIcon>)>,
}

struct WorkerJob {
    generation: u64,
    cfg: DockConfig,
    icon_px: u32,
    reqs: Vec<IconRequest>,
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
        premul_rgba: cached.pixmap.data().to_vec(),
    }
}

/// Resolves and caches GPU `gdk::Texture`s for app classes off the main thread.
///
/// Uses a single persistent worker thread to avoid thread/cache thrashing while typing.
pub struct AppIconLoader {
    cfg: DockConfig,
    textures: HashMap<String, Option<gdk::Texture>>,
    pending: HashSet<String>,
    generation: u64,
    icon_px: u32,
    job_tx: async_channel::Sender<WorkerJob>,
}

impl AppIconLoader {
    /// Creates a loader paired with its batch receiver channel for `glib::spawn_future_local`.
    pub fn with_channel(cfg: &DockConfig) -> (Self, async_channel::Receiver<IconBatchResult>) {
        let (job_tx, job_rx) = async_channel::unbounded::<WorkerJob>();
        let (res_tx, res_rx) = async_channel::unbounded::<IconBatchResult>();

        let spawn_res = std::thread::Builder::new()
            .name("snappy-icon-worker".into())
            .spawn(move || {
                let mut current_gen = u64::MAX;
                let mut cache: Option<IconCache> = None;

                while let Ok(job) = job_rx.recv_blocking() {
                    if job.generation != current_gen || cache.is_none() {
                        current_gen = job.generation;
                        cache = Some(IconCache::from_config(&job.cfg));
                    }
                    let Some(ref mut active_cache) = cache else {
                        continue;
                    };

                    for chunk in job.reqs.chunks(16) {
                        let mut items = Vec::with_capacity(chunk.len());
                        for req in chunk {
                            match req {
                                IconRequest::Class(cls) => {
                                    let ck = class_key(cls);
                                    let res = active_cache
                                        .get_for_class(cls, job.icon_px)
                                        .map(to_rasterized);
                                    items.push((ck, res));
                                }
                                IconRequest::Name(name) => {
                                    let nk = icon_name_key(name);
                                    let res = active_cache
                                        .get_by_name(name, job.icon_px)
                                        .map(to_rasterized);
                                    items.push((nk, res));
                                }
                                IconRequest::ClassOrName { class, icon } => {
                                    let ck = class_key(class);
                                    if let Some(cached) =
                                        active_cache.get_for_class(class, job.icon_px)
                                    {
                                        items.push((ck, Some(to_rasterized(cached))));
                                    } else {
                                        items.push((ck, None));
                                        if let Some(icon_name) = icon {
                                            let nk = icon_name_key(icon_name);
                                            let res = active_cache
                                                .get_by_name(icon_name, job.icon_px)
                                                .map(to_rasterized);
                                            items.push((nk, res));
                                        }
                                    }
                                }
                            }
                        }

                        if res_tx
                            .send_blocking(IconBatchResult {
                                generation: job.generation,
                                items,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            });

        if let Err(err) = spawn_res {
            tracing::warn!("Failed to spawn background icon worker: {err}");
        }

        let loader = Self {
            cfg: cfg.clone(),
            textures: HashMap::new(),
            pending: HashSet::new(),
            generation: 0,
            icon_px: 64,
            job_tx,
        };
        (loader, res_rx)
    }

    /// Reloads icon theme, fallback, and `[IconOverrides]` when `cfg` changes.
    pub fn reload_from_config(&mut self, cfg: &DockConfig) {
        self.cfg = cfg.clone();
        self.textures.clear();
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    /// Queues missing icons onto the persistent worker thread.
    pub fn request(&mut self, reqs: Vec<IconRequest>) {
        let mut filtered = Vec::new();
        let mut claimed_keys = Vec::new();

        for req in reqs {
            match req {
                IconRequest::Class(cls) => {
                    let ck = class_key(&cls);
                    if !ck.is_empty()
                        && !self.textures.contains_key(&ck)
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
                    if !self.textures.contains_key(&nk) && !self.pending.contains(&nk) {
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
                            if !self.textures.contains_key(&nk) && !self.pending.contains(&nk) {
                                self.pending.insert(nk.clone());
                                claimed_keys.push(nk);
                                filtered.push(IconRequest::Name(icon_name));
                            }
                        }
                        continue;
                    }

                    match self.textures.get(&ck) {
                        Some(Some(_)) => {}
                        Some(None) => {
                            if let Some(icon_name) = trimmed_icon {
                                let nk = icon_name_key(&icon_name);
                                if !self.textures.contains_key(&nk) && !self.pending.contains(&nk)
                                {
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
            return;
        }

        let job = WorkerJob {
            generation: self.generation,
            cfg: self.cfg.clone(),
            icon_px: self.icon_px,
            reqs: filtered,
        };
        if self.job_tx.try_send(job).is_err() {
            for key in claimed_keys {
                self.pending.remove(&key);
            }
        }
    }

    /// Uploads a completed batch straight to GPU `gdk::MemoryTexture` on the main thread.
    pub fn accept(&mut self, batch: IconBatchResult) -> bool {
        if batch.generation != self.generation {
            return false;
        }
        let mut updated = false;
        for (key, maybe_raster) in batch.items {
            self.pending.remove(&key);
            let tex = maybe_raster.and_then(|img| {
                if img.width == 0 || img.height == 0 {
                    return None;
                }
                let stride = (img.width as usize).saturating_mul(4);
                let bytes = glib::Bytes::from_owned(img.premul_rgba);
                Some(
                    gdk::MemoryTexture::new(
                        img.width as i32,
                        img.height as i32,
                        gdk::MemoryFormat::R8g8b8a8Premultiplied,
                        &bytes,
                        stride,
                    )
                    .upcast::<gdk::Texture>(),
                )
            });
            self.textures.insert(key, tex);
            updated = true;
        }
        updated
    }

    pub fn cached_for_class(&self, class_name: &str) -> Option<&gdk::Texture> {
        let key = class_key(class_name);
        self.textures.get(&key).and_then(|opt| opt.as_ref())
    }

    pub fn cached_for_icon_name(&self, icon_name: &str) -> Option<&gdk::Texture> {
        let key = icon_name_key(icon_name);
        self.textures.get(&key).and_then(|opt| opt.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_logo_svg_rasterizes_cleanly() {
        let pix = rasterize_svg(APP_LOGO_SVG, APP_LOGO_RASTER_PX)
            .expect("assets/logo.svg should rasterize cleanly");
        assert_eq!(pix.width(), APP_LOGO_RASTER_PX);
        assert_eq!(pix.height(), APP_LOGO_RASTER_PX);
        let has_opaque = pix.data().iter().skip(3).step_by(4).any(|&a| a > 0);
        assert!(has_opaque, "assets/logo.svg must render non-empty pixels");
    }
}
