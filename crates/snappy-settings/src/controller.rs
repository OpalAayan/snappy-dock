//! Centralized state controller with re-entrancy guard, cancellable one-shot
//! debounce/toast timers (0% idle CPU), and scoped change notifications.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};
use snappy_core::ipc::default_control_socket_path;

use crate::icons::{AppIconLoader, IconRequest, PreviewIconItem};
use crate::model::{ExternalSyncOutcome, NumericField, Page, SettingsModel, friendly_app_label};
use crate::theme::Palette;

const LIVE_APPLY_DEBOUNCE: Duration = Duration::from_millis(150);
const EXTERNAL_SYNC_DEBOUNCE: Duration = Duration::from_millis(60);
const TOAST_DURATION: Duration = Duration::from_millis(2200);

/// Scoped invalidation flags so widgets only sync what actually changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeScope(u8);

impl ChangeScope {
    pub const CONFIG: Self = Self(1 << 0);
    pub const PINNED: Self = Self(1 << 1);
    pub const ICONS: Self = Self(1 << 2);
    pub const THEME_MODE: Self = Self(1 << 3);
    pub const STATUS: Self = Self(1 << 4);
    pub const SEARCH: Self = Self(1 << 5);
    pub const HEADER: Self = Self(1 << 6);
    pub const ALL: Self = Self(0b0111_1111);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }
}

/// Shared application controller wrapping `SettingsModel` and `AppIconLoader`.
#[derive(Clone)]
pub struct AppController {
    inner: Rc<ControllerInner>,
}

type ListenerFn = Rc<dyn Fn(&AppController, ChangeScope)>;

#[derive(Debug, Default, Clone, Copy)]
struct PendingExternal {
    config: bool,
    pinned: bool,
    status: bool,
}

impl PendingExternal {
    fn merge(&mut self, other: Self) {
        self.config |= other.config;
        self.pinned |= other.pinned;
        self.status |= other.status;
    }

    const fn is_empty(self) -> bool {
        !self.config && !self.pinned && !self.status
    }
}

struct ControllerInner {
    model: RefCell<SettingsModel>,
    icons: RefCell<AppIconLoader>,
    syncing: Cell<bool>,
    debounce_source: RefCell<Option<glib::SourceId>>,
    toast_source: RefCell<Option<glib::SourceId>>,
    external_sync_source: RefCell<Option<glib::SourceId>>,
    pending_external: Cell<PendingExternal>,
    file_monitors: RefCell<Vec<gio::FileMonitor>>,
    toast: RefCell<Option<(String, bool)>>,
    listeners: RefCell<Vec<ListenerFn>>,
}

impl Drop for ControllerInner {
    fn drop(&mut self) {
        for monitor in self.file_monitors.borrow().iter() {
            monitor.cancel();
        }
        if let Some(id) = self.debounce_source.borrow_mut().take() {
            id.remove();
        }
        if let Some(id) = self.toast_source.borrow_mut().take() {
            id.remove();
        }
        if let Some(id) = self.external_sync_source.borrow_mut().take() {
            id.remove();
        }
    }
}

impl AppController {
    /// Boots the controller from disk, attaches the non-blocking icon receiver, and preloads icons.
    pub fn new() -> Self {
        let model = SettingsModel::load_from_disk();
        let (icons, res_rx) = AppIconLoader::with_channel(&model.config);

        let controller = Self {
            inner: Rc::new(ControllerInner {
                model: RefCell::new(model),
                icons: RefCell::new(icons),
                syncing: Cell::new(false),
                debounce_source: RefCell::new(None),
                toast_source: RefCell::new(None),
                external_sync_source: RefCell::new(None),
                pending_external: Cell::new(PendingExternal::default()),
                file_monitors: RefCell::new(Vec::new()),
                toast: RefCell::new(None),
                listeners: RefCell::new(Vec::new()),
            }),
        };

        let weak = Rc::downgrade(&controller.inner);
        glib::spawn_future_local(async move {
            while let Ok(batch) = res_rx.recv().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let updated = inner.icons.borrow_mut().accept(batch);
                if updated {
                    let ctrl = AppController { inner };
                    ctrl.notify(ChangeScope::ICONS);
                }
            }
        });

        controller.install_file_watchers();
        controller.preload_visible_icons();
        controller
    }

    /// Returns `true` when callers are inside a programmatic UI sync pass.
    pub fn is_syncing(&self) -> bool {
        self.inner.syncing.get()
    }

    /// Runs `f` with the re-entrancy `syncing` flag active so GTK signals don't loop.
    pub fn with_syncing(&self, f: impl FnOnce()) {
        let prev = self.inner.syncing.replace(true);
        f();
        self.inner.syncing.set(prev);
    }

    /// Registers a scoped UI sync listener invoked outside any active `model` borrow.
    pub fn connect_changed(&self, cb: impl Fn(&AppController, ChangeScope) + 'static) {
        self.inner.listeners.borrow_mut().push(Rc::new(cb));
    }

    /// Reads `SettingsModel` immutably. Never mutate UI widgets from inside the closure.
    pub fn with_model<R>(&self, f: impl FnOnce(&SettingsModel) -> R) -> R {
        let borrow = self.inner.model.borrow();
        f(&borrow)
    }

    pub fn with_icons<R>(&self, f: impl FnOnce(&AppIconLoader) -> R) -> R {
        let borrow = self.inner.icons.borrow();
        f(&borrow)
    }

    pub fn palette(&self) -> Palette {
        let dark = self.inner.model.borrow().dark_mode;
        Palette::for_dark_mode(dark)
    }

    pub fn toast(&self) -> Option<(String, bool)> {
        self.inner.toast.borrow().clone()
    }

    /// Mutates config, schedules debounced Live Apply (if enabled), and notifies `CONFIG | HEADER`.
    pub fn mutate_config(&self, f: impl FnOnce(&mut SettingsModel)) {
        if self.is_syncing() {
            return;
        }
        {
            let mut m = self.inner.model.borrow_mut();
            f(&mut m);
        }
        self.mark_edited();
        self.notify(ChangeScope::CONFIG.union(ChangeScope::HEADER));
    }

    /// Attempts live exact update from a numeric text entry; returns `true` when valid and in range.
    pub fn try_apply_numeric(&self, field: NumericField, raw: &str) -> bool {
        if self.is_syncing() {
            return true;
        }
        let ok = {
            let mut m = self.inner.model.borrow_mut();
            field.try_apply_exact(raw, &mut m.config)
        };
        if ok {
            self.mark_edited();
            self.notify(ChangeScope::CONFIG.union(ChangeScope::HEADER));
        }
        ok
    }

    /// Commits a clamped numeric input on Enter or Focus-Out and returns formatted canonical text.
    pub fn commit_numeric(&self, field: NumericField, raw: &str) -> String {
        let formatted = {
            let mut m = self.inner.model.borrow_mut();
            if !raw.trim().is_empty() {
                field.commit_clamped(raw, &mut m.config);
            }
            field.format_input(&m.config)
        };
        if !raw.trim().is_empty() {
            self.mark_edited();
            self.notify(ChangeScope::CONFIG.union(ChangeScope::HEADER));
        }
        formatted
    }

    /// Mutates config + reloads XDG icon cache, notifying `CONFIG | ICONS | HEADER`.
    pub fn mutate_config_reload_icons(&self, f: impl FnOnce(&mut SettingsModel)) {
        if self.is_syncing() {
            return;
        }
        {
            let mut m = self.inner.model.borrow_mut();
            f(&mut m);
            self.inner.icons.borrow_mut().reload_from_config(&m.config);
        }
        self.preload_visible_icons();
        self.mark_edited();
        self.notify(
            ChangeScope::CONFIG
                .union(ChangeScope::ICONS)
                .union(ChangeScope::HEADER),
        );
    }

    /// Mutates pinned applications, ensures newly pinned icons queue, and notifies `PINNED | HEADER`.
    pub fn mutate_pinned(&self, f: impl FnOnce(&mut SettingsModel)) {
        if self.is_syncing() {
            return;
        }
        {
            let mut m = self.inner.model.borrow_mut();
            f(&mut m);
        }
        self.preload_visible_icons();
        self.mark_edited();
        self.notify(
            ChangeScope::PINNED
                .union(ChangeScope::ICONS)
                .union(ChangeScope::HEADER),
        );
    }

    pub fn set_active_page(&self, page: Page) {
        {
            let mut m = self.inner.model.borrow_mut();
            if m.active_page == page {
                return;
            }
            m.active_page = page;
        }
        if page == Page::Pinned {
            self.preload_visible_icons();
        }
        self.notify(ChangeScope::HEADER);
    }

    pub fn set_app_search(&self, query: String) {
        {
            let mut m = self.inner.model.borrow_mut();
            if m.app_search == query {
                return;
            }
            m.app_search = query;
        }
        self.preload_visible_icons();
        self.notify(ChangeScope::SEARCH);
    }

    pub fn toggle_dark_mode(&self) {
        {
            let mut m = self.inner.model.borrow_mut();
            m.dark_mode = !m.dark_mode;
        }
        self.notify(ChangeScope::THEME_MODE.union(ChangeScope::HEADER));
    }

    pub fn toggle_live_apply(&self, enabled: bool) {
        let should_schedule = {
            let mut m = self.inner.model.borrow_mut();
            m.live_apply = enabled;
            enabled && m.has_unsaved_changes()
        };
        if should_schedule {
            self.schedule_debounce();
        } else if !enabled {
            self.cancel_debounce();
        }
        self.notify(ChangeScope::HEADER);
    }

    pub fn apply_now(&self, show_toast: bool) {
        self.cancel_debounce();
        let res = {
            let mut m = self.inner.model.borrow_mut();
            m.save_and_reload()
        };
        match res {
            Ok(msg) => {
                if show_toast {
                    self.set_toast(msg, false);
                }
            }
            Err(err) => {
                tracing::warn!("{err}");
                self.set_toast(err, true);
            }
        }
        self.notify(ChangeScope::STATUS.union(ChangeScope::HEADER));
    }

    pub fn revert_session(&self) {
        {
            let mut m = self.inner.model.borrow_mut();
            m.revert_session();
            self.inner.icons.borrow_mut().reload_from_config(&m.config);
        }
        self.preload_visible_icons();
        self.mark_edited();
        self.set_toast("Reverted to session start", false);
        self.notify(ChangeScope::ALL);
    }

    pub fn reset_defaults(&self) {
        {
            let mut m = self.inner.model.borrow_mut();
            m.reset_defaults();
            self.inner.icons.borrow_mut().reload_from_config(&m.config);
        }
        self.preload_visible_icons();
        self.mark_edited();
        self.set_toast("Reset to defaults", false);
        self.notify(ChangeScope::ALL);
    }

    pub fn refresh_status(&self) {
        self.inner.model.borrow_mut().refresh_status();
        self.notify(ChangeScope::STATUS);
    }

    pub fn reload_dock(&self) {
        if let Some(id) = self.inner.external_sync_source.borrow_mut().take() {
            id.remove();
        }
        let _ = self.inner.pending_external.take();
        self.sync_external_now(PendingExternal {
            config: true,
            pinned: true,
            status: false,
        });
        let res = self.inner.model.borrow_mut().reload_dock();
        match res {
            Ok(msg) => self.set_toast(msg, false),
            Err(err) => self.set_toast(err, true),
        }
        self.notify(ChangeScope::STATUS.union(ChangeScope::HEADER));
    }

    pub fn toggle_dock_visibility(&self) {
        let res = self.inner.model.borrow_mut().toggle_dock_visibility();
        match res {
            Ok(msg) => self.set_toast(msg, false),
            Err(err) => self.set_toast(err, true),
        }
        self.notify(ChangeScope::STATUS.union(ChangeScope::HEADER));
    }

    pub fn start_dock(&self) {
        let res = self.inner.model.borrow_mut().start_dock();
        match res {
            Ok(msg) => self.set_toast(msg, false),
            Err(err) => self.set_toast(err, true),
        }
        self.notify(ChangeScope::STATUS.union(ChangeScope::HEADER));
    }

    /// Resolves up to `max_count` real GPU icons (pinned first, padded with installed apps).
    pub fn preview_icons(&self, max_count: usize) -> Vec<PreviewIconItem> {
        let m = self.inner.model.borrow();
        let icons = self.inner.icons.borrow();
        let mut items = Vec::with_capacity(max_count);

        for entry in &m.pinned {
            if items.len() >= max_count {
                break;
            }
            items.push(PreviewIconItem {
                label: friendly_app_label(&entry.class_name),
                class_name: entry.class_name.clone(),
                texture: icons.cached_for_class(&entry.class_name).cloned(),
            });
        }

        if items.len() < max_count {
            for app in &m.installed_apps {
                if items.len() >= max_count {
                    break;
                }
                if items
                    .iter()
                    .any(|it| it.class_name.eq_ignore_ascii_case(&app.class_name))
                {
                    continue;
                }
                let texture = icons
                    .cached_for_class(&app.class_name)
                    .or_else(|| {
                        app.icon
                            .as_deref()
                            .and_then(|name| icons.cached_for_icon_name(name))
                    })
                    .cloned();
                items.push(PreviewIconItem {
                    label: if app.name.trim().is_empty() {
                        friendly_app_label(&app.class_name)
                    } else {
                        app.name.clone()
                    },
                    class_name: app.class_name.clone(),
                    texture,
                });
            }
        }

        items
    }

    pub fn preload_visible_icons(&self) {
        let reqs = {
            let m = self.inner.model.borrow();
            let mut reqs: Vec<IconRequest> = m
                .pinned
                .iter()
                .map(|p| IconRequest::Class(p.class_name.clone()))
                .collect();

            for app in m.installed_apps.iter().take(10) {
                reqs.push(IconRequest::ClassOrName {
                    class: app.class_name.clone(),
                    icon: app.icon.clone(),
                });
            }
            for app in m.filtered_installed_apps() {
                reqs.push(IconRequest::ClassOrName {
                    class: app.class_name.clone(),
                    icon: app.icon.clone(),
                });
            }
            reqs
        };
        self.inner.icons.borrow_mut().request(reqs);
    }

    fn mark_edited(&self) {
        if self.inner.model.borrow().live_apply {
            self.schedule_debounce();
        }
    }

    fn schedule_debounce(&self) {
        self.cancel_debounce();
        let weak = Rc::downgrade(&self.inner);
        let source_id = glib::timeout_add_local_once(LIVE_APPLY_DEBOUNCE, move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.debounce_source.borrow_mut().take();
            let ctrl = AppController { inner };
            ctrl.apply_now(true);
        });
        *self.inner.debounce_source.borrow_mut() = Some(source_id);
    }

    fn cancel_debounce(&self) {
        if let Some(source_id) = self.inner.debounce_source.borrow_mut().take() {
            source_id.remove();
        }
    }

    fn install_file_watchers(&self) {
        let mut dir_targets: HashMap<PathBuf, Vec<(OsString, PendingExternal)>> = HashMap::new();
        {
            let m = self.inner.model.borrow();
            let mut register = |path: &PathBuf, ensure_dir: bool, flags: PendingExternal| {
                let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
                    return;
                };
                let Some(name) = path.file_name() else {
                    return;
                };
                if ensure_dir && !parent.exists() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if parent.exists() {
                    dir_targets
                        .entry(parent.to_path_buf())
                        .or_default()
                        .push((name.to_os_string(), flags));
                }
            };

            if let Some(ref p) = m.config_path {
                register(
                    p,
                    true,
                    PendingExternal {
                        config: true,
                        pinned: false,
                        status: true,
                    },
                );
            }
            if let Some(ref p) = m.pinned_path {
                register(
                    p,
                    true,
                    PendingExternal {
                        config: false,
                        pinned: true,
                        status: true,
                    },
                );
            }
            let sock_path = default_control_socket_path();
            register(
                &sock_path,
                false,
                PendingExternal {
                    config: false,
                    pinned: false,
                    status: true,
                },
            );
        }

        let mut monitors = Vec::with_capacity(dir_targets.len());
        for (dir, targets) in dir_targets {
            let gdir = gio::File::for_path(&dir);
            match gdir.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                Ok(mon) => {
                    let weak = Rc::downgrade(&self.inner);
                    mon.connect_changed(move |_, file, other_file, ev| {
                        let is_file_write = matches!(
                            ev,
                            gio::FileMonitorEvent::Changed | gio::FileMonitorEvent::ChangesDoneHint
                        );
                        let is_dir_mutation = matches!(
                            ev,
                            gio::FileMonitorEvent::Created
                                | gio::FileMonitorEvent::Deleted
                                | gio::FileMonitorEvent::MovedIn
                                | gio::FileMonitorEvent::MovedOut
                                | gio::FileMonitorEvent::Renamed
                        );
                        if !is_file_write && !is_dir_mutation {
                            return;
                        }

                        let name_a = file.basename();
                        let name_b = other_file.and_then(|f| f.basename());
                        let mut match_flags = PendingExternal::default();
                        for (target_name, flags) in &targets {
                            // Only poll socket status on socket lifecycle events, never on writes.
                            if !(flags.config || flags.pinned) && !is_dir_mutation {
                                continue;
                            }
                            let target = Path::new(target_name);
                            let matched = name_a.as_deref() == Some(target)
                                || name_b.as_deref() == Some(target);
                            if matched {
                                match_flags.merge(*flags);
                            }
                        }
                        if match_flags.is_empty() {
                            return;
                        }

                        let Some(inner) = weak.upgrade() else {
                            return;
                        };
                        let mut p = inner.pending_external.get();
                        p.merge(match_flags);
                        inner.pending_external.set(p);
                        let ctrl = AppController { inner };
                        ctrl.schedule_external_sync();
                    });
                    monitors.push(mon);
                }
                Err(err) => {
                    tracing::warn!(
                        "Failed to watch config directory {} with gio::FileMonitor: {err}",
                        dir.display()
                    );
                }
            }
        }
        *self.inner.file_monitors.borrow_mut() = monitors;
    }

    fn schedule_external_sync(&self) {
        if let Some(prev) = self.inner.external_sync_source.borrow_mut().take() {
            prev.remove();
        }
        let weak = Rc::downgrade(&self.inner);
        let source_id = glib::timeout_add_local_once(EXTERNAL_SYNC_DEBOUNCE, move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.external_sync_source.borrow_mut().take();
            let ctrl = AppController { inner };
            let pending = ctrl.inner.pending_external.take();
            ctrl.sync_external_now(pending);
        });
        *self.inner.external_sync_source.borrow_mut() = Some(source_id);
    }

    fn sync_external_now(&self, pending: PendingExternal) {
        if pending.is_empty() {
            return;
        }
        let (outcome, status_changed, need_preload) = {
            let mut m = self.inner.model.borrow_mut();
            let outcome = if pending.config || pending.pinned {
                m.reconcile_external_disk(pending.config, pending.pinned)
            } else {
                ExternalSyncOutcome::default()
            };
            if outcome.icons_invalidated {
                self.inner.icons.borrow_mut().reload_from_config(&m.config);
            }
            let status_changed = if pending.status {
                let prev = m.dock_status.clone();
                m.refresh_status();
                m.dock_status != prev
            } else {
                false
            };
            let need_preload = outcome.pinned_updated || outcome.icons_invalidated;
            (outcome, status_changed, need_preload)
        };

        if need_preload {
            self.preload_visible_icons();
        }

        let mut scope: Option<ChangeScope> = None;
        let mut add_scope = |s: ChangeScope| {
            scope = Some(match scope {
                Some(cur) => cur.union(s),
                None => s,
            });
        };
        if outcome.config_updated {
            add_scope(ChangeScope::CONFIG.union(ChangeScope::HEADER));
        }
        if outcome.pinned_updated {
            add_scope(ChangeScope::PINNED.union(ChangeScope::HEADER));
        }
        if outcome.icons_invalidated {
            add_scope(ChangeScope::ICONS.union(ChangeScope::PINNED));
        }
        if status_changed {
            add_scope(ChangeScope::STATUS);
        }

        if outcome.config_conflict_kept_local || outcome.pinned_conflict_kept_local {
            self.set_toast("External change detected (local edits kept)", false);
            add_scope(ChangeScope::HEADER);
        }

        if let Some(s) = scope {
            self.notify(s);
        }
    }

    fn set_toast(&self, msg: impl Into<String>, is_error: bool) {
        if let Some(prev) = self.inner.toast_source.borrow_mut().take() {
            prev.remove();
        }
        *self.inner.toast.borrow_mut() = Some((msg.into(), is_error));

        let weak = Rc::downgrade(&self.inner);
        let source_id = glib::timeout_add_local_once(TOAST_DURATION, move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.toast_source.borrow_mut().take();
            *inner.toast.borrow_mut() = None;
            let ctrl = AppController { inner };
            ctrl.notify(ChangeScope::HEADER);
        });
        *self.inner.toast_source.borrow_mut() = Some(source_id);
    }

    fn notify(&self, scope: ChangeScope) {
        let listeners: Vec<ListenerFn> = self.inner.listeners.borrow().clone();
        self.with_syncing(|| {
            for cb in &listeners {
                cb(self, scope);
            }
        });
    }

    /// Flushes any pending debounced Live Apply edits, cancels monitors/timers,
    /// and clears UI listeners to break `Rc` ↔ widget reference cycles on close.
    pub fn shutdown(&self) {
        if self.inner.debounce_source.borrow().is_some() {
            self.apply_now(false);
        }
        for monitor in self.inner.file_monitors.borrow_mut().drain(..) {
            monitor.cancel();
        }
        self.cancel_debounce();
        if let Some(id) = self.inner.toast_source.borrow_mut().take() {
            id.remove();
        }
        if let Some(id) = self.inner.external_sync_source.borrow_mut().take() {
            id.remove();
        }
        self.inner.listeners.borrow_mut().clear();
    }
}
