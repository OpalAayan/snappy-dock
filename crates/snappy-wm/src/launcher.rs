//! Detached application launcher and `.desktop` command resolver.

use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::WmError;

const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";
const FLATPAK_SYSTEM_APPS: &str = "/var/lib/flatpak/exports/share/applications";

/// Builds the ordered list of `.desktop` application search directories.
pub fn desktop_search_dirs(
    xdg_data_home: Option<&OsStr>,
    xdg_data_dirs: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    if let Some(xdh) = xdg_data_home.filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(xdh).join("applications"));
    } else if let Some(h) = home.filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(h).join(".local/share/applications"));
    }

    let data_dirs = xdg_data_dirs
        .filter(|v| !v.is_empty())
        .and_then(|v| v.to_str())
        .unwrap_or(DEFAULT_XDG_DATA_DIRS);

    for entry in data_dirs.split(':').filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(entry).join("applications"));
    }

    dirs.push(PathBuf::from(FLATPAK_SYSTEM_APPS));

    if let Some(h) = home.filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(h).join(".local/share/flatpak/exports/share/applications"));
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

/// Searches `dirs` for a `.desktop` file matching `class_name` using 5 fallback strategies:
/// 1. Exact `<class>.desktop`
/// 2. Lowercase `<lower(class)>.desktop`
/// 3. Reverse-DNS tail (`org.foo.Bar` -> `bar.desktop` / `Bar.desktop`)
/// 4. Case-insensitive filename substring match
/// 5. Case-insensitive `StartupWMClass=` match inside `[Desktop Entry]`
pub fn find_desktop_file(class_name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();

    // Strategy 1: exact `<class>.desktop`
    let exact_name = format!("{trimmed}.desktop");
    for dir in dirs {
        let candidate = dir.join(&exact_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    // Strategy 2: lowercase `<lower(class)>.desktop`
    let lower_name = format!("{lower}.desktop");
    if lower_name != exact_name {
        for dir in dirs {
            let candidate = dir.join(&lower_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // Strategy 3: reverse-DNS tail (`org.foo.Bar` -> `bar.desktop`)
    if let Some((_, tail)) = trimmed.rsplit_once('.')
        && !tail.is_empty()
    {
        let tail_lower = tail.to_ascii_lowercase();
        let tail_lower_file = format!("{tail_lower}.desktop");
        let tail_exact_file = format!("{tail}.desktop");
        for dir in dirs {
            let candidate_lower = dir.join(&tail_lower_file);
            if candidate_lower.is_file() {
                return Some(candidate_lower);
            }
            if tail_exact_file != tail_lower_file {
                let candidate_exact = dir.join(&tail_exact_file);
                if candidate_exact.is_file() {
                    return Some(candidate_exact);
                }
            }
        }
    }

    // Strategy 4: case-insensitive filename substring
    for dir in dirs {
        for path in sorted_desktop_entries(dir) {
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && name.to_ascii_lowercase().contains(&lower)
            {
                return Some(path);
            }
        }
    }

    // Strategy 5: StartupWMClass= inside [Desktop Entry]
    for dir in dirs {
        for path in sorted_desktop_entries(dir) {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            if let Some(wmc) = extract_desktop_entry_value(&content, "StartupWMClass")
                && wmc.trim().eq_ignore_ascii_case(trimmed)
            {
                return Some(path);
            }
        }
    }

    None
}

fn sorted_desktop_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = read_dir
        .filter_map(|res| res.ok().map(|e| e.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.len() > 8 && n.to_ascii_lowercase().ends_with(".desktop"))
                && path.is_file()
        })
        .collect();
    entries.sort();
    entries
}

fn extract_desktop_entry_value(content: &str, key: &str) -> Option<String> {
    let mut in_section = false;
    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.to_string());
        }
    }
    None
}

/// Extracts the `Exec=` value strictly from within the `[Desktop Entry]` section.
pub fn extract_desktop_exec(content: &str) -> Option<String> {
    extract_desktop_entry_value(content, "Exec")
}

/// Strips desktop entry field codes (`%f %F %u %U %c %k %i %d %D %n %N %v %m`)
/// and an optional single following space, converts `%%` to `%`, and trims whitespace.
pub fn strip_field_codes(exec: &str) -> String {
    let mut out = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.peek().copied() {
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some(
                    'f' | 'F' | 'u' | 'U' | 'c' | 'k' | 'i' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm',
                ) => {
                    chars.next();
                    if chars.peek() == Some(&' ') {
                        chars.next();
                    }
                }
                _ => out.push('%'),
            }
        } else {
            out.push(c);
        }
    }

    out.trim().to_string()
}

fn filter_env_entries(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<CString> {
    let mut env_cstrs = Vec::new();
    for (key, val) in vars {
        let key_bytes = key.as_bytes();
        if key_bytes.is_empty()
            || key_bytes == b"HL_INITIAL_WORKSPACE_TOKEN"
            || key_bytes == b"XDG_ACTIVATION_TOKEN"
            || key_bytes.contains(&b'=')
            || key_bytes.contains(&0)
            || val.as_bytes().contains(&0)
        {
            continue;
        }
        let val_bytes = val.as_bytes();
        let mut entry = Vec::with_capacity(key_bytes.len() + 1 + val_bytes.len());
        entry.extend_from_slice(key_bytes);
        entry.push(b'=');
        entry.extend_from_slice(val_bytes);
        if let Ok(cstr) = CString::new(entry) {
            env_cstrs.push(cstr);
        }
    }
    env_cstrs
}

/// Spawns `cmd` via `/bin/sh -c` in a fully detached daemonized grandchild process.
///
/// Uses a POSIX double-fork (`setsid()` + second `fork()`) and synchronously reaps the
/// intermediate child so no zombie processes remain, while clearing Hyprland/XDG activation
/// workspace tokens in the parent-built `envp` before `fork()` and redirecting stdio to `/dev/null`.
pub fn spawn_detached(cmd: &str) -> Result<(), WmError> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return Err(WmError::LaunchFailed("empty command".to_string()));
    }

    // Prepare all CStrings, argv, and filtered envp BEFORE fork() so neither child
    // nor grandchild performs any heap allocations, locks, or non-async-signal-safe calls.
    let sh_path = CString::new("/bin/sh")
        .map_err(|e| WmError::LaunchFailed(format!("invalid shell path: {e}")))?;
    let arg0 = CString::new("sh")
        .map_err(|e| WmError::LaunchFailed(format!("invalid argv[0]: {e}")))?;
    let arg1 = CString::new("-c")
        .map_err(|e| WmError::LaunchFailed(format!("invalid argv[1]: {e}")))?;
    let arg2 = CString::new(trimmed)
        .map_err(|e| WmError::LaunchFailed(format!("command contains NUL byte: {e}")))?;
    let dev_null = CString::new("/dev/null")
        .map_err(|e| WmError::LaunchFailed(format!("invalid /dev/null path: {e}")))?;
    let home_cstr = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .and_then(|v| CString::new(v.as_os_str().as_bytes()).ok());

    let argv = [arg0.as_ptr(), arg1.as_ptr(), arg2.as_ptr(), std::ptr::null()];

    let env_cstrs = filter_env_entries(std::env::vars_os());
    let mut env_ptrs: Vec<*const libc::c_char> =
        Vec::with_capacity(env_cstrs.len() + 1);
    for entry in &env_cstrs {
        env_ptrs.push(entry.as_ptr());
    }
    env_ptrs.push(std::ptr::null());

    // SAFETY: All CStrings, argv, and env_ptrs are initialized before fork() and stay alive
    // until after waitpid(). Between fork() and execve()/_exit(), only async-signal-safe POSIX
    // primitives are invoked (never unsetenv, malloc, tracing, or std::env).
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(WmError::Io(io::Error::last_os_error()));
    }

    if pid == 0 {
        // SAFETY: Child process after fork; async-signal-safe calls only.
        unsafe {
            libc::setsid();

            let pid2 = libc::fork();
            if pid2 < 0 {
                libc::_exit(127);
            }
            if pid2 > 0 {
                // Intermediate child exits immediately so grandchild is reparented to init.
                libc::_exit(0);
            }

            if let Some(ref home) = home_cstr {
                let _ = libc::chdir(home.as_ptr());
            }

            let devnull_fd = libc::open(dev_null.as_ptr(), libc::O_RDWR);
            if devnull_fd >= 0 {
                let _ = libc::dup2(devnull_fd, libc::STDIN_FILENO);
                let _ = libc::dup2(devnull_fd, libc::STDOUT_FILENO);
                let _ = libc::dup2(devnull_fd, libc::STDERR_FILENO);
                if devnull_fd > libc::STDERR_FILENO {
                    let _ = libc::close(devnull_fd);
                }
            }

            libc::signal(libc::SIGCHLD, libc::SIG_DFL);
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            libc::signal(libc::SIGHUP, libc::SIG_DFL);

            libc::execve(sh_path.as_ptr(), argv.as_ptr(), env_ptrs.as_ptr());
            libc::_exit(127);
        }
    }

    // Parent synchronously reaps the short-lived intermediate child to avoid zombies.
    let mut status: libc::c_int = 0;
    loop {
        // SAFETY: Reaping valid child PID owned by this process.
        let ret = unsafe { libc::waitpid(pid, &mut status, 0) };
        if ret < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            tracing::warn!("waitpid({pid}) failed: {err}");
            break;
        }
        break;
    }

    drop(env_ptrs);
    drop(env_cstrs);

    if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) != 0 {
        return Err(WmError::LaunchFailed(format!(
            "intermediate launcher exited with status {}",
            libc::WEXITSTATUS(status)
        )));
    }

    tracing::info!(cmd = trimmed, intermediate_pid = pid, "Launched detached command");
    Ok(())
}

/// Resolves a `.desktop` file for `class_name` in `dirs`, extracts `Exec=`, strips field
/// codes, and spawns the resulting command detached.
pub fn launch_class_in_dirs(class_name: &str, dirs: &[PathBuf]) -> Result<(), WmError> {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return Err(WmError::LaunchFailed("empty class name".to_string()));
    }

    let desktop_path = find_desktop_file(trimmed, dirs).ok_or_else(|| {
        WmError::LaunchFailed(format!("no .desktop file found for class '{trimmed}'"))
    })?;

    let content = fs::read_to_string(&desktop_path)?;
    let exec_raw = extract_desktop_exec(&content).ok_or_else(|| {
        WmError::LaunchFailed(format!(
            "no Exec= entry in '{}'",
            desktop_path.display()
        ))
    })?;

    let cmd = strip_field_codes(&exec_raw);
    if cmd.is_empty() {
        return Err(WmError::LaunchFailed(format!(
            "empty Exec= entry in '{}'",
            desktop_path.display()
        )));
    }

    spawn_detached(&cmd)
}

/// Launches an application by window `class_name` using default XDG `.desktop` search paths.
pub fn launch_class(class_name: &str) -> Result<(), WmError> {
    let dirs = default_desktop_search_dirs();
    launch_class_in_dirs(class_name, &dirs)
}

/// Launches an arbitrary shell command detached.
pub fn launch_cmd(cmd: &str) -> Result<(), WmError> {
    spawn_detached(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "snappy_wm_launcher_{prefix}_{}_{n}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn desktop_search_dirs_respects_xdg_and_fallbacks() {
        let dirs = desktop_search_dirs(
            Some(OsStr::new("/custom/data")),
            Some(OsStr::new("/opt/share:/usr/share")),
            Some(OsStr::new("/home/tester")),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/custom/data/applications"),
                PathBuf::from("/opt/share/applications"),
                PathBuf::from("/usr/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
                PathBuf::from("/home/tester/.local/share/flatpak/exports/share/applications"),
            ]
        );

        let fallback_dirs = desktop_search_dirs(None, Some(OsStr::new("")), Some(OsStr::new("/home/u")));
        assert_eq!(
            fallback_dirs,
            vec![
                PathBuf::from("/home/u/.local/share/applications"),
                PathBuf::from("/usr/local/share/applications"),
                PathBuf::from("/usr/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
                PathBuf::from("/home/u/.local/share/flatpak/exports/share/applications"),
            ]
        );
    }

    #[test]
    fn extract_exec_strictly_inside_desktop_entry() {
        let content = "\
[Desktop Action new-window]
Exec=firefox --new-window

[Desktop Entry]
Name=Firefox
TryExec=/usr/bin/firefox
Exec=firefox %U
StartupWMClass=firefox

[Desktop Action private]
Exec=firefox --private-window
";
        assert_eq!(
            extract_desktop_exec(content).as_deref(),
            Some("firefox %U")
        );

        let only_action = "\
[Desktop Action foo]
Exec=wrong
";
        assert_eq!(extract_desktop_exec(only_action), None);
    }

    #[test]
    fn strip_field_codes_handles_all_codes_and_percent_escape() {
        assert_eq!(strip_field_codes("firefox %U"), "firefox");
        assert_eq!(
            strip_field_codes("code %F --reuse-window"),
            "code --reuse-window"
        );
        assert_eq!(
            strip_field_codes("app %f %u %c %k %i %d %D %n %N %v %m"),
            "app"
        );
        assert_eq!(
            strip_field_codes("env VAL=100%% my-app %U --flag"),
            "env VAL=100% my-app --flag"
        );
        assert_eq!(strip_field_codes("   kitty   "), "kitty");
    }

    #[test]
    fn find_desktop_file_covers_all_five_strategies() {
        let tmp = TempDirGuard::new("lookup");
        let d1 = tmp.path().join("d1");
        let d2 = tmp.path().join("d2");
        fs::create_dir_all(&d1).unwrap();
        fs::create_dir_all(&d2).unwrap();

        let exact = d1.join("MyApp.desktop");
        let lower = d1.join("kitty.desktop");
        let revdns = d2.join("zed.desktop");
        let substr = d2.join("org.gnome.Nautilus.desktop");
        let wmclass = d2.join("custom-editor.desktop");

        fs::write(&exact, "[Desktop Entry]\nExec=myapp\n").unwrap();
        fs::write(&lower, "[Desktop Entry]\nExec=kitty\n").unwrap();
        fs::write(&revdns, "[Desktop Entry]\nExec=zed %U\n").unwrap();
        fs::write(&substr, "[Desktop Entry]\nExec=nautilus %U\n").unwrap();
        fs::write(
            &wmclass,
            "[Desktop Entry]\nExec=nvim-qt\nStartupWMClass=NeovimQt\n",
        )
        .unwrap();

        let dirs = vec![d1, d2];

        // 1. Exact
        assert_eq!(find_desktop_file("MyApp", &dirs), Some(exact));
        // 2. Lowercase
        assert_eq!(find_desktop_file("KITTY", &dirs), Some(lower));
        // 3. Reverse-DNS
        assert_eq!(find_desktop_file("dev.zed.Zed", &dirs), Some(revdns));
        // 4. Case-insensitive substring
        assert_eq!(find_desktop_file("nautilus", &dirs), Some(substr));
        // 5. StartupWMClass
        assert_eq!(find_desktop_file("neovimqt", &dirs), Some(wmclass));
        // Missing
        assert_eq!(find_desktop_file("nonexistent-app", &dirs), None);
        assert_eq!(find_desktop_file("   ", &dirs), None);
    }

    #[test]
    fn spawn_detached_rejects_empty_and_runs_command() {
        assert!(matches!(
            spawn_detached(""),
            Err(WmError::LaunchFailed(_))
        ));
        assert!(matches!(
            spawn_detached("   "),
            Err(WmError::LaunchFailed(_))
        ));

        let tmp = TempDirGuard::new("spawn");
        let marker = tmp.path().join("ran.txt");
        let cmd = format!("printf ok > '{}'", marker.display());
        spawn_detached(&cmd).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if fs::read_to_string(&marker).ok().as_deref() == Some("ok") {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("detached command did not write marker file within 2s");
    }

    #[test]
    fn launch_class_in_dirs_resolves_and_spawns() {
        let tmp = TempDirGuard::new("launch_class");
        let marker = tmp.path().join("class_ran.txt");
        let desktop = tmp.path().join("marker-app.desktop");
        fs::write(
            &desktop,
            format!(
                "[Desktop Entry]\nName=Marker\nExec=sh -c \"printf launched > '{}'\" %U\n",
                marker.display()
            ),
        )
        .unwrap();

        launch_class_in_dirs("marker-app", &[tmp.path().to_path_buf()]).unwrap();

        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if fs::read_to_string(&marker).ok().as_deref() == Some("launched") {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("launch_class_in_dirs did not spawn Exec= within 2s");
    }

    #[test]
    fn filter_env_entries_strips_activation_tokens_and_invalid_entries() {
        let vars = vec![
            (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
            (
                OsString::from("HL_INITIAL_WORKSPACE_TOKEN"),
                OsString::from("secret-hl"),
            ),
            (
                OsString::from("XDG_ACTIVATION_TOKEN"),
                OsString::from("secret-xdg"),
            ),
            (OsString::from("HOME"), OsString::from("/home/tester")),
            (OsString::from("BAD\0KEY"), OsString::from("val")),
            (OsString::from("GOOD_KEY"), OsString::from("bad\0val")),
        ];
        let filtered = filter_env_entries(vars.into_iter());
        let strings: Vec<String> = filtered
            .into_iter()
            .map(|c| c.into_string().unwrap())
            .collect();
        assert_eq!(strings, vec!["PATH=/usr/bin:/bin", "HOME=/home/tester"]);
    }
}
