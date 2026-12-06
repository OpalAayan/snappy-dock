//! Minimal zero-dependency systemd `sd_notify` readiness & lifecycle client.
//!
//! Sends `READY=1`, `RELOADING=1`, and `STOPPING=1` datagrams to `$NOTIFY_SOCKET`
//! (supporting both filesystem paths and Linux abstract sockets prefixed with `@`),
//! and degrades to a silent no-op when `$NOTIFY_SOCKET` is unset or empty.

use std::ffi::OsStr;
use std::io;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::PathBuf;

const PAYLOAD_READY: &[u8] = b"READY=1";
const PAYLOAD_RELOADING: &[u8] = b"RELOADING=1";
const PAYLOAD_STOPPING: &[u8] = b"STOPPING=1";

/// Parsed `$NOTIFY_SOCKET` target address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotifySocketTarget {
    Path(PathBuf),
    Abstract(Vec<u8>),
}

/// Parses a raw `$NOTIFY_SOCKET` value into a [`NotifySocketTarget`].
///
/// Returns `None` if unset, empty, or an empty `@` abstract socket prefix.
pub(crate) fn notify_socket_path(raw: Option<&OsStr>) -> Option<NotifySocketTarget> {
    let raw = raw?;
    let bytes = raw.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if let Some(abstract_name) = bytes.strip_prefix(b"@") {
        if abstract_name.is_empty() {
            return None;
        }
        Some(NotifySocketTarget::Abstract(abstract_name.to_vec()))
    } else {
        Some(NotifySocketTarget::Path(PathBuf::from(raw)))
    }
}

fn send_notify_to(raw_socket: Option<&OsStr>, payload: &[u8]) -> io::Result<bool> {
    let Some(target) = notify_socket_path(raw_socket) else {
        return Ok(false);
    };

    let addr = match target {
        NotifySocketTarget::Path(path) => SocketAddr::from_pathname(path)?,
        NotifySocketTarget::Abstract(name) => SocketAddr::from_abstract_name(name)?,
    };
    let sock = UnixDatagram::unbound()?;
    sock.send_to_addr(payload, &addr)?;
    Ok(true)
}

fn notify_env(payload: &[u8]) {
    let raw = std::env::var_os("NOTIFY_SOCKET");
    if let Err(err) = send_notify_to(raw.as_deref(), payload) {
        tracing::debug!("Failed to send systemd notification: {err}");
    }
}

/// Notifies systemd (`READY=1`) that the dock has finished startup or live reload.
pub fn notify_ready() {
    notify_env(PAYLOAD_READY);
}

/// Notifies systemd (`RELOADING=1`) that the dock is beginning a live reload.
pub fn notify_reloading() {
    notify_env(PAYLOAD_RELOADING);
}

/// Notifies systemd (`STOPPING=1`) that the dock is shutting down cleanly.
pub fn notify_stopping() {
    notify_env(PAYLOAD_STOPPING);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "snappy-dock-systemd-{label}-{}-{id}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn notify_socket_path_parses_filesystem_abstract_and_empty() {
        assert_eq!(notify_socket_path(None), None);
        assert_eq!(notify_socket_path(Some(OsStr::new(""))), None);
        assert_eq!(notify_socket_path(Some(OsStr::new("@"))), None);
        assert_eq!(
            notify_socket_path(Some(OsStr::new("/run/systemd/notify"))),
            Some(NotifySocketTarget::Path(PathBuf::from(
                "/run/systemd/notify"
            )))
        );
        assert_eq!(
            notify_socket_path(Some(OsStr::new("@/org/freedesktop/systemd1/notify"))),
            Some(NotifySocketTarget::Abstract(
                b"/org/freedesktop/systemd1/notify".to_vec()
            ))
        );
    }

    #[test]
    fn sends_ready_reloading_stopping_payloads_and_noops_when_unset() {
        assert!(!send_notify_to(None, PAYLOAD_READY).expect("noop none"));
        assert!(!send_notify_to(Some(OsStr::new("")), PAYLOAD_STOPPING).expect("noop empty"));
        // Public helpers must be harmless no-ops when NOTIFY_SOCKET is unset in test env.
        if std::env::var_os("NOTIFY_SOCKET").is_none() {
            notify_ready();
            notify_reloading();
            notify_stopping();
        }

        let dir = TempDir::new("notify");
        let sock_path = dir.path.join("notify.sock");
        let receiver = UnixDatagram::bind(&sock_path).expect("bind receiver datagram");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set timeout");

        let raw = sock_path.as_os_str();
        for expected in [PAYLOAD_READY, PAYLOAD_RELOADING, PAYLOAD_STOPPING] {
            assert!(send_notify_to(Some(raw), expected).expect("send notify"));
            let mut buf = [0u8; 64];
            let n = receiver.recv(&mut buf).expect("recv notify");
            assert_eq!(&buf[..n], expected);
        }
    }

    #[test]
    fn sends_to_linux_abstract_socket() {
        let name = format!(
            "snappy-dock-systemd-abstract-{}-{}",
            std::process::id(),
            TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let addr = SocketAddr::from_abstract_name(name.as_bytes()).expect("abstract addr");
        let receiver = UnixDatagram::bind_addr(&addr).expect("bind abstract socket");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set timeout");

        let raw = format!("@{name}");
        assert!(send_notify_to(Some(OsStr::new(&raw)), PAYLOAD_READY).expect("send abstract"));
        let mut buf = [0u8; 64];
        let n = receiver.recv(&mut buf).expect("recv abstract");
        assert_eq!(&buf[..n], PAYLOAD_READY);
    }
}
