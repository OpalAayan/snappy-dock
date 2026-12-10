//! Unix domain control IPC server and re-exported client protocol.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use snappy_core::ipc::{
    ControlClientError, ControlCommand, default_control_socket_path, resolve_control_socket_path,
    send_control_command, send_control_command_at,
};

const MAX_COMMAND_BYTES: usize = 256;
const SERVER_IO_TIMEOUT: Duration = Duration::from_millis(200);

/// Error returned when binding the Unix control socket fails.
#[derive(Debug)]
pub enum ControlBindError {
    /// Another live `snappy-dock` instance is already listening at this socket path.
    AlreadyRunning(PathBuf),
    /// Underlying filesystem or socket I/O error.
    Io(io::Error),
}

impl fmt::Display for ControlBindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning(_) => write!(
                f,
                "snappy-dock is already running (use 'snappy-dock reload' or 'snappy-dock restart')"
            ),
            Self::Io(err) => write!(f, "control socket I/O error: {err}"),
        }
    }
}

impl std::error::Error for ControlBindError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::AlreadyRunning(_) => None,
            Self::Io(err) => Some(err),
        }
    }
}

/// Non-blocking Unix domain socket server for `snappy-dock` runtime control.
#[derive(Debug)]
pub struct ControlServer {
    listener: UnixListener,
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl ControlServer {
    /// Binds the control socket at [`default_control_socket_path`].
    pub fn bind_default() -> Result<Self, ControlBindError> {
        Self::bind_at(default_control_socket_path())
    }

    /// Binds the control socket at `path`, probing and cleaning up stale sockets.
    pub fn bind_at(path: PathBuf) -> Result<Self, ControlBindError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(ControlBindError::Io)?;
        }

        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if !meta.file_type().is_socket() {
                    return Err(ControlBindError::Io(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!(
                            "control socket path {} exists and is not a Unix socket",
                            path.display()
                        ),
                    )));
                }
                if probe_live_instance(&path)? {
                    return Err(ControlBindError::AlreadyRunning(path));
                }
                if let Err(err) = fs::remove_file(&path)
                    && err.kind() != io::ErrorKind::NotFound
                {
                    return Err(ControlBindError::Io(err));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(ControlBindError::Io(err)),
        }

        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
                if probe_live_instance(&path).unwrap_or(true) {
                    return Err(ControlBindError::AlreadyRunning(path));
                }
                return Err(ControlBindError::Io(err));
            }
            Err(err) => return Err(ControlBindError::Io(err)),
        };

        listener
            .set_nonblocking(true)
            .map_err(ControlBindError::Io)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .map_err(ControlBindError::Io)?;
        let meta = fs::symlink_metadata(&path).map_err(ControlBindError::Io)?;

        Ok(Self {
            listener,
            path,
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    /// Returns the filesystem path of the bound Unix socket.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Accepts all currently queued connections and dispatches their commands.
    pub fn accept_and_handle<F>(&self, mut handler: F)
    where
        F: FnMut(ControlCommand) -> String,
    {
        loop {
            match self.listener.accept() {
                Ok((stream, _addr)) => handle_client_stream(stream, &mut handler),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) if is_transient_accept_error(&err) => {
                    tracing::debug!("Transient error accepting control connection: {err}");
                    continue;
                }
                Err(err) => {
                    tracing::warn!("Error accepting control connection: {err}");
                    break;
                }
            }
        }
    }
}

impl AsFd for ControlServer {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.dev() == self.dev
            && meta.ino() == self.ino
            && let Err(err) = fs::remove_file(&self.path)
            && err.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(
                "Failed to remove control socket {}: {err}",
                self.path.display()
            );
        }
    }
}

fn probe_live_instance(path: &Path) -> Result<bool, ControlBindError> {
    let mut stream = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            return Ok(false);
        }
        Err(err) => return Err(ControlBindError::Io(err)),
    };

    let _ = stream.set_read_timeout(Some(SERVER_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SERVER_IO_TIMEOUT));

    if stream.write_all(b"status\n").is_err() {
        return Ok(false);
    }
    let _ = stream.shutdown(Shutdown::Write);

    let mut buf = [0u8; MAX_COMMAND_BYTES];
    match stream.read(&mut buf) {
        Ok(0) => Ok(false),
        Ok(_) => Ok(true),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ) =>
        {
            // A process holds the listening socket open even if it did not reply in time.
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

fn handle_client_stream<F>(mut stream: UnixStream, handler: &mut F)
where
    F: FnMut(ControlCommand) -> String,
{
    let _ = stream.set_nonblocking(false);
    if let Err(err) = stream.set_read_timeout(Some(SERVER_IO_TIMEOUT)) {
        tracing::debug!("Failed to set control read timeout: {err}");
    }
    if let Err(err) = stream.set_write_timeout(Some(SERVER_IO_TIMEOUT)) {
        tracing::debug!("Failed to set control write timeout: {err}");
    }

    let line = match read_bounded_line(&mut stream, MAX_COMMAND_BYTES) {
        Ok(line) => line,
        Err(err) => {
            tracing::debug!("Failed reading control command: {err}");
            return;
        }
    };

    let mut response = match ControlCommand::parse_line(&line) {
        Some(cmd) => handler(cmd),
        None => "error: unknown command (expected: status, reload, toggle, kill)\n".to_string(),
    };

    if !response.ends_with('\n') {
        response.push('\n');
    }

    if let Err(err) = stream
        .write_all(response.as_bytes())
        .and_then(|()| stream.flush())
    {
        tracing::debug!("Failed writing control response: {err}");
    }
}

fn read_bounded_line(stream: &mut UnixStream, max_bytes: usize) -> io::Result<String> {
    let mut buf = Vec::with_capacity(max_bytes.min(64));
    let mut byte = [0u8; 1];

    while buf.len() < max_bytes {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                if byte[0] == b'\n' {
                    break;
                }
                buf.push(byte[0]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }

    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn is_transient_accept_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "snappy-dock-ipc-test-{}-{}-{}",
                std::process::id(),
                label,
                id
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn sock(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn resolve_socket_path_prefers_xdg_runtime_dir() {
        assert_eq!(
            resolve_control_socket_path(Some(OsStr::new("/run/user/1000")), 1000),
            PathBuf::from("/run/user/1000/snappy-dock.sock")
        );
        assert_eq!(
            resolve_control_socket_path(Some(OsStr::new("")), 1000),
            PathBuf::from("/tmp/snappy-dock-1000.sock")
        );
        assert_eq!(
            resolve_control_socket_path(None, 42),
            PathBuf::from("/tmp/snappy-dock-42.sock")
        );
    }

    #[test]
    fn command_wire_and_parse_roundtrip() {
        for cmd in [
            ControlCommand::Status,
            ControlCommand::Reload,
            ControlCommand::Kill,
            ControlCommand::Toggle,
        ] {
            assert_eq!(ControlCommand::parse_line(cmd.as_wire()), Some(cmd));
        }

        assert_eq!(
            ControlCommand::parse_line("  RELOAD \r\n"),
            Some(ControlCommand::Reload)
        );
        assert_eq!(
            ControlCommand::parse_line("ToGgLe"),
            Some(ControlCommand::Toggle)
        );
        assert_eq!(ControlCommand::parse_line(""), None);
        assert_eq!(ControlCommand::parse_line("restart"), None);
    }

    #[test]
    fn bind_cleans_up_stale_socket_and_sets_permissions() {
        let dir = TempDir::new("stale");
        let sock = dir.sock("nested/snappy-dock.sock");

        // Create a stale socket by binding a listener and dropping it without removing the file.
        fs::create_dir_all(sock.parent().expect("parent")).expect("mkdir");
        {
            let _stale = UnixListener::bind(&sock).expect("bind stale");
        }
        assert!(sock.exists());

        let server = ControlServer::bind_at(sock.clone()).expect("bind should clean stale socket");
        assert_eq!(server.path(), sock.as_path());
        assert!(sock.exists());

        let mode = fs::metadata(&sock).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn bind_returns_already_running_when_live_instance_responds() {
        let dir = TempDir::new("live");
        let sock = dir.sock("snappy-dock.sock");
        let server = ControlServer::bind_at(sock.clone()).expect("initial bind");

        let handle = thread::spawn(move || {
            for _ in 0..20 {
                let mut handled = false;
                server.accept_and_handle(|cmd| {
                    handled = true;
                    format!("ok: {}", cmd.as_wire())
                });
                if handled {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            server
        });

        let err = ControlServer::bind_at(sock.clone()).expect_err("second bind must fail");
        match err {
            ControlBindError::AlreadyRunning(p) => assert_eq!(p, sock),
            other => panic!("expected AlreadyRunning, got {other:?}"),
        }

        let server = handle.join().expect("server thread");
        drop(server);
        assert!(!sock.exists());
    }

    #[test]
    fn client_server_roundtrip_and_invalid_command() {
        let dir = TempDir::new("roundtrip");
        let sock = dir.sock("snappy-dock.sock");
        let server = ControlServer::bind_at(sock.clone()).expect("bind");

        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let handle = thread::spawn(move || {
            while stop_rx.try_recv().is_err() {
                server.accept_and_handle(|cmd| match cmd {
                    ControlCommand::Status => "running (pid 1234)".to_string(),
                    ControlCommand::Reload => "reloaded\n".to_string(),
                    ControlCommand::Toggle => "toggled".to_string(),
                    ControlCommand::Kill => "stopping".to_string(),
                });
                thread::sleep(Duration::from_millis(5));
            }
            server
        });

        assert_eq!(
            send_control_command_at(&sock, ControlCommand::Status).expect("status"),
            "running (pid 1234)"
        );
        assert_eq!(
            send_control_command_at(&sock, ControlCommand::Reload).expect("reload"),
            "reloaded"
        );
        assert_eq!(
            send_control_command_at(&sock, ControlCommand::Toggle).expect("toggle"),
            "toggled"
        );
        assert_eq!(
            send_control_command_at(&sock, ControlCommand::Kill).expect("kill"),
            "stopping"
        );

        // Send an invalid raw command directly.
        let mut raw = UnixStream::connect(&sock).expect("connect raw");
        raw.write_all(b"bogus\n").expect("write bogus");
        raw.shutdown(Shutdown::Write).expect("shutdown write");
        let mut reply = String::new();
        raw.read_to_string(&mut reply).expect("read error reply");
        assert!(reply.starts_with("error: unknown command"));
        assert!(reply.ends_with('\n'));

        stop_tx.send(()).expect("stop");
        let server = handle.join().expect("join");
        drop(server);
        assert!(!sock.exists());

        let missing_err =
            send_control_command_at(&sock, ControlCommand::Status).expect_err("must fail");
        assert!(missing_err.is_not_running());
        assert_eq!(missing_err.to_string(), "snappy-dock: not running");
        assert!(!missing_err.to_string().contains("os error"));
    }

    #[test]
    fn drop_removes_socket_file() {
        let dir = TempDir::new("drop");
        let sock = dir.sock("snappy-dock.sock");
        let server = ControlServer::bind_at(sock.clone()).expect("bind");
        assert!(sock.exists());
        drop(server);
        assert!(!sock.exists());
    }

    #[test]
    fn example_config_parses_with_zero_warnings() {
        let example_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("config/config.ini.example");
        if example_path.exists() {
            let res = snappy_core::config::DockConfig::load_from_path(&example_path);
            assert!(
                res.warnings.is_empty(),
                "unexpected warnings parsing {}: {:?}",
                example_path.display(),
                res.warnings
            );
        }
    }

    #[test]
    fn bind_refuses_to_remove_non_socket_file_and_drop_checks_inode() {
        let dir = TempDir::new("inode-guard");
        let regular_path = dir.sock("not-a-socket");
        fs::write(&regular_path, "keep me").expect("write regular file");
        let err =
            ControlServer::bind_at(regular_path.clone()).expect_err("must refuse regular file");
        assert!(matches!(
            err,
            ControlBindError::Io(ref e) if e.kind() == io::ErrorKind::AlreadyExists
        ));
        assert_eq!(
            fs::read_to_string(&regular_path).expect("still intact"),
            "keep me"
        );

        let sock = dir.sock("snappy-dock.sock");
        let server1 = ControlServer::bind_at(sock.clone()).expect("bind first");
        fs::remove_file(&sock).expect("simulate external unlink");
        let _server2 = ControlServer::bind_at(sock.clone()).expect("bind replacement");
        drop(server1);
        assert!(
            sock.exists(),
            "dropping old server must not unlink newer socket inode"
        );
    }
}
