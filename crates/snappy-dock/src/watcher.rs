//! Non-blocking inotify watcher for `config.ini` and `pinned` files.
//!
//! Watches the parent configuration directory rather than individual file inodes
//! so atomic editor saves (write temp file -> rename over target) are detected
//! reliably for both `config.ini` and `pinned`.

use std::ffi::{CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use snappy_core::config::default_config_path;
use snappy_core::state::default_pinned_path;

/// Coalesced file-change flags returned by [`ConfigWatcher::drain_events`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WatchEvents {
    pub config_changed: bool,
    pub pinned_changed: bool,
}

/// Non-blocking `inotify` watcher monitoring a directory for config and pinned updates.
pub struct ConfigWatcher {
    fd: OwnedFd,
    _wd: libc::c_int,
    config_name: OsString,
    pinned_name: OsString,
}

impl ConfigWatcher {
    /// Creates an inotify watcher on `watch_dir` matching `config_filename` and `pinned_filename`.
    pub fn new(
        watch_dir: &Path,
        config_filename: &OsStr,
        pinned_filename: &OsStr,
    ) -> io::Result<Self> {
        // SAFETY: `inotify_init1` takes flags only and returns a new fd or -1 on error.
        let raw_fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if raw_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw_fd` is a valid, newly opened file descriptor owned exclusively here.
        let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

        let c_path = CString::new(watch_dir.as_os_str().as_bytes()).map_err(|err| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("watch path contains interior NUL byte: {err}"),
            )
        })?;

        let mask = libc::IN_CLOSE_WRITE
            | libc::IN_MOVED_TO
            | libc::IN_MOVED_FROM
            | libc::IN_CREATE
            | libc::IN_DELETE;
        // SAFETY: `fd` is a valid inotify fd and `c_path` is a valid NUL-terminated string.
        let wd = unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c_path.as_ptr(), mask) };
        if wd < 0 {
            return Err(io::Error::last_os_error());
        }

        tracing::info!(
            "Watching config directory {} for {:?} and {:?}",
            watch_dir.display(),
            config_filename,
            pinned_filename
        );

        Ok(Self {
            fd,
            _wd: wd,
            config_name: config_filename.to_os_string(),
            pinned_name: pinned_filename.to_os_string(),
        })
    }

    /// Creates a watcher using [`default_config_path`] and [`default_pinned_path`].
    ///
    /// Creates the configuration directory if it does not already exist.
    pub fn from_default_paths() -> io::Result<Self> {
        let config_path = default_config_path().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "could not resolve default config.ini path",
            )
        })?;
        let pinned_path = default_pinned_path();

        let watch_dir = config_path.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "config.ini path has no parent directory",
            )
        })?;

        if !watch_dir.exists()
            && let Err(err) = std::fs::create_dir_all(watch_dir)
            && !watch_dir.exists()
        {
            return Err(err);
        }

        let config_name = config_path
            .file_name()
            .unwrap_or_else(|| OsStr::new("config.ini"));
        let pinned_name = pinned_path
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_else(|| OsStr::new("pinned"));

        Self::new(watch_dir, config_name, pinned_name)
    }

    /// Drains all pending inotify events without blocking and returns coalesced change flags.
    pub fn drain_events(&self) -> WatchEvents {
        let mut events = WatchEvents::default();
        // 8-byte aligned 4096-byte buffer for `struct inotify_event` reads.
        let mut buf = [0u64; 512];
        let header_size = std::mem::size_of::<libc::inotify_event>();

        loop {
            // SAFETY: `self.fd` is a valid open fd and `buf` provides 4096 writable bytes.
            let n = unsafe {
                libc::read(
                    self.fd.as_raw_fd(),
                    buf.as_mut_ptr().cast::<libc::c_void>(),
                    std::mem::size_of_val(&buf),
                )
            };

            if n < 0 {
                let err = io::Error::last_os_error();
                match err.raw_os_error() {
                    Some(code) if code == libc::EINTR => continue,
                    Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => break,
                    _ => {
                        tracing::warn!("inotify read error: {err}");
                        break;
                    }
                }
            }

            if n == 0 {
                break;
            }

            let byte_len = n as usize;
            // SAFETY: `buf` is initialized and `n <= size_of_val(&buf)` bytes were written by `read`.
            let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), byte_len) };

            let mut offset = 0usize;
            while offset + header_size <= bytes.len() {
                // SAFETY: `offset + header_size <= bytes.len()`, and `read_unaligned` handles any alignment.
                let ev = unsafe {
                    std::ptr::read_unaligned(bytes[offset..].as_ptr().cast::<libc::inotify_event>())
                };

                if (ev.mask & libc::IN_Q_OVERFLOW) != 0 {
                    tracing::warn!(
                        "inotify event queue overflowed; marking config and pinned dirty"
                    );
                    events.config_changed = true;
                    events.pinned_changed = true;
                }
                if (ev.mask & libc::IN_IGNORED) != 0 {
                    tracing::warn!(
                        "inotify watch was removed by kernel (IN_IGNORED); live reload inactive"
                    );
                }

                let name_len = ev.len as usize;
                let Some(next_offset) = offset
                    .checked_add(header_size)
                    .and_then(|v| v.checked_add(name_len))
                else {
                    tracing::warn!("inotify event length overflow");
                    break;
                };

                if next_offset > bytes.len() {
                    tracing::warn!(
                        "Truncated inotify event (offset={offset}, name_len={name_len}, read={})",
                        bytes.len()
                    );
                    break;
                }

                if name_len > 0 {
                    let name_field = &bytes[offset + header_size..next_offset];
                    let trimmed = match name_field.iter().position(|&b| b == 0) {
                        Some(nul) => &name_field[..nul],
                        None => name_field,
                    };
                    let name = OsStr::from_bytes(trimmed);
                    if name == self.config_name.as_os_str() {
                        events.config_changed = true;
                    } else if name == self.pinned_name.as_os_str() {
                        events.pinned_changed = true;
                    }
                }

                offset = next_offset;
            }
        }

        events
    }
}

impl AsFd for ConfigWatcher {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("snappy-dock-{prefix}-{}-{id}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn direct_config_write_sets_config_changed_only() {
        let dir = TempDir::new("watcher-config");
        let watcher = ConfigWatcher::new(&dir.path, OsStr::new("config.ini"), OsStr::new("pinned"))
            .expect("create watcher");

        // Initially empty.
        assert_eq!(watcher.drain_events(), WatchEvents::default());

        let config_path = dir.path.join("config.ini");
        fs::write(&config_path, "[General]\nIconSize=48\n").expect("write config.ini");

        let events = watcher.drain_events();
        assert_eq!(
            events,
            WatchEvents {
                config_changed: true,
                pinned_changed: false,
            }
        );

        // Drained again -> empty.
        assert_eq!(watcher.drain_events(), WatchEvents::default());
    }

    #[test]
    fn atomic_rename_over_pinned_sets_pinned_changed() {
        let dir = TempDir::new("watcher-pinned");
        let pinned_path = dir.path.join("pinned");
        fs::write(&pinned_path, "firefox\n").expect("seed pinned");

        let watcher = ConfigWatcher::new(&dir.path, OsStr::new("config.ini"), OsStr::new("pinned"))
            .expect("create watcher");

        // Drain any initial state before performing atomic rename.
        let _ = watcher.drain_events();

        let tmp_path = dir.path.join(".pinned.tmp");
        fs::write(&tmp_path, "firefox\nkitty\n").expect("write temp pinned");
        fs::rename(&tmp_path, &pinned_path).expect("atomic rename over pinned");

        let events = watcher.drain_events();
        assert_eq!(
            events,
            WatchEvents {
                config_changed: false,
                pinned_changed: true,
            }
        );
    }

    #[test]
    fn unrelated_file_write_sets_neither() {
        let dir = TempDir::new("watcher-unrelated");
        let watcher = ConfigWatcher::new(&dir.path, OsStr::new("config.ini"), OsStr::new("pinned"))
            .expect("create watcher");

        fs::write(dir.path.join("notes.txt"), "hello").expect("write unrelated file");

        assert_eq!(watcher.drain_events(), WatchEvents::default());
    }
}
