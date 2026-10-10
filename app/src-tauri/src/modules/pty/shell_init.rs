use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use portable_pty::CommandBuilder;

use crate::modules::agent::TERMINAL_ENV;
use crate::modules::workspace::{self, WorkspaceEnv};

#[cfg(windows)]
const BASHRC_SCRIPT: &str = include_str!("scripts/bashrc.bash");
#[cfg(windows)]
const ZSHENV_SCRIPT: &str = include_str!("scripts/zshenv.zsh");
#[cfg(windows)]
const ZPROFILE_SCRIPT: &str = include_str!("scripts/zprofile.zsh");
#[cfg(windows)]
const ZLOGIN_SCRIPT: &str = include_str!("scripts/zlogin.zsh");
#[cfg(windows)]
const ZSHRC_SCRIPT: &str = include_str!("scripts/zshrc.zsh");
#[cfg(windows)]
const FISH_INIT_SCRIPT: &str = include_str!("scripts/init.fish");
const FISH_REINSTALL_PROMPT: &str =
    "functions -q __hylla_install_prompt; and __hylla_install_prompt";

/// Read by the injected scripts; set only when command blocks are on.
const BLOCKS_ENV: &str = "HYLLA_BLOCKS";
/// The user's own ZDOTDIR, kept while ours stands in for it.
const USER_ZDOTDIR_ENV: &str = "HYLLA_USER_ZDOTDIR";
/// Inside a WSL distro, whose home this app's data root cannot reach, the
/// scripts live under `~/.cache/<this>/shell-integration`.
#[cfg(any(windows, test))]
const CACHE_DIR: &str = "hylla";
/// The first line of the injected `.zshenv`. A ZDOTDIR whose `.zshenv` opens
/// with it is some Hylla's integration dir, never the user's own.
#[cfg(unix)]
const ZSHENV_HEADER: &str = "# hylla-shell-integration (zshenv)\n";

/// This app's integration dir, beneath the data root it holds.
static INTEGRATION_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Called once at startup with `DataDirs::shell_integration`, so an app on a
/// fixture or lane root never writes, or runs, another app's init files.
pub(crate) fn install(dir: &Path) {
    if INTEGRATION_DIR.set(dir.to_path_buf()).is_err() {
        log::error!("shell integration: installed twice; the first is kept");
    }
}

/// The installed dir, created. Never a home-dir fallback: that is the
/// installed app's dir, and a test app would overwrite it.
fn integration_root() -> Result<PathBuf, String> {
    let dir = INTEGRATION_DIR
        .get()
        .ok_or("the data directory's shell-integration dir was never installed")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    Ok(dir.clone())
}

/// True when `dir` is a Hylla integration dir, this app's or any other's.
/// Recorded as the user's ZDOTDIR, its `.zshenv` would source itself until
/// the shell runs out of file descriptors.
#[cfg(unix)]
fn is_integration_dir(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(".zshenv")).is_ok_and(|s| s.starts_with(ZSHENV_HEADER))
}
/// Written into fish's conf.d, which every fish session sources.
const FISH_CONF_FILE: &str = "hylla.fish";
/// Legacy: the conf.d file an older build installed, and the first line that
/// proves it is that file and not one the user named the same way. Read only
/// by [`retire_forked_fish_init`].
const FORKED_FISH_CONF_FILE: &str = "terax.fish";
const FORKED_FISH_HEADER: &str = "# terax-shell-integration (fish)\n";

/// Removes the forked build's fish init when, and only when, it is ours. It is
/// inert without the env var it tests, but it would sit in the user's conf.d
/// forever.
fn retire_forked_fish_init(conf_d: &std::path::Path) -> Result<(), String> {
    let path = conf_d.join(FORKED_FISH_CONF_FILE);
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    if !content
        .replace("\r\n", "\n")
        .starts_with(FORKED_FISH_HEADER)
    {
        return Ok(());
    }
    std::fs::remove_file(&path).map_err(|e| format!("remove {}: {e}", path.display()))
}

#[cfg(windows)]
fn bashrc_script() -> &'static str {
    BASHRC_SCRIPT
}

#[cfg(windows)]
fn zshenv_script() -> &'static str {
    ZSHENV_SCRIPT
}

#[cfg(windows)]
fn zprofile_script() -> &'static str {
    ZPROFILE_SCRIPT
}

#[cfg(windows)]
fn zlogin_script() -> &'static str {
    ZLOGIN_SCRIPT
}

#[cfg(windows)]
fn zshrc_script() -> &'static str {
    ZSHRC_SCRIPT
}

#[cfg(windows)]
fn fish_init_script() -> &'static str {
    FISH_INIT_SCRIPT
}

pub fn build_command(
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
) -> Result<CommandBuilder, String> {
    let shell = sanitize_shell_override(shell);
    #[cfg(unix)]
    {
        let _ = workspace;
        unix::build(cwd, blocks, shell)
    }
    #[cfg(windows)]
    {
        windows::build(cwd, workspace, blocks, shell)
    }
}

// Honor the override only if it matches an enumerated shell, so a tampered
// setting can't spawn an arbitrary binary across the IPC boundary.
fn sanitize_shell_override(shell: Option<String>) -> Option<String> {
    let candidate = shell
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    let target = std::fs::canonicalize(&candidate).ok();
    let allowed = list_shells().into_iter().any(|s| {
        s.path == candidate || (target.is_some() && std::fs::canonicalize(&s.path).ok() == target)
    });
    if allowed {
        Some(candidate)
    } else {
        log::warn!("ignoring non-enumerated shell override '{candidate}'");
        None
    }
}

/// The shell a new terminal window runs: the account's login shell, as the
/// terminal emulator itself finds it.
#[cfg(unix)]
pub fn login_shell_path() -> String {
    unix::Shell::detect().1
}

pub fn detect_shell_name() -> String {
    #[cfg(unix)]
    {
        let (_, path) = unix::Shell::detect();
        path.rsplit('/').next().unwrap_or("").to_string()
    }
    #[cfg(windows)]
    {
        windows_shell_path()
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    }
}

#[derive(serde::Serialize)]
pub struct ShellInfo {
    pub name: String,
    pub path: String,
    /// True when Hylla injects OSC 7/133 integration for this shell (cwd
    /// tracking, command blocks, agent detection). Others spawn bare.
    pub integrated: bool,
}

pub fn list_shells() -> Vec<ShellInfo> {
    #[cfg(unix)]
    {
        unix::list_shells()
    }
    #[cfg(windows)]
    {
        windows::list_shells()
    }
}

fn ensure_utf8_locale(cmd: &mut CommandBuilder) {
    let is_utf8 = |v: &str| {
        let up = v.to_ascii_uppercase();
        up.contains("UTF-8") || up.contains("UTF8")
    };
    let already_utf8 = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|k| std::env::var(k).ok().as_deref().is_some_and(is_utf8));
    if already_utf8 {
        return;
    }
    #[cfg(target_os = "macos")]
    let fallback = "en_US.UTF-8";
    #[cfg(all(unix, not(target_os = "macos")))]
    let fallback = "C.UTF-8";
    #[cfg(windows)]
    let fallback = "en_US.UTF-8";
    cmd.env("LANG", fallback);
}

fn apply_common(cmd: &mut CommandBuilder, cwd: Option<String>, blocks: bool) {
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env(TERMINAL_ENV, "1");
    // A Hylla pane is never inside tmux. Inherited from a Hylla launched in
    // tmux, these would route agent alerts to the launching pane's tty and
    // make a tmux run here think it is nested. A tmux started in the pane
    // sets its own.
    cmd.env_remove("TMUX");
    cmd.env_remove("TMUX_PANE");
    // Likewise a Claude Code session that launched Hylla: its markers would
    // make every Claude Code started in a pane register as that session's
    // child, and its messaging token would sit in every shell.
    let launcher: Vec<String> = cmd
        .iter_full_env_as_str()
        .map(|(k, _)| k.to_owned())
        .filter(|k| k == "CLAUDECODE" || k.starts_with("CLAUDE_CODE_"))
        .collect();
    for key in launcher {
        cmd.env_remove(key);
    }
    // A launch with a stripped environment has no TMPDIR, and programs that
    // keep sockets or scratch there then disagree about where it is.
    #[cfg(unix)]
    if cmd.get_env("TMPDIR").is_none() {
        cmd.env("TMPDIR", std::env::temp_dir());
    }
    if blocks {
        cmd.env(BLOCKS_ENV, "1");
    }
    for (key, value) in workspace::appimage_env_overrides() {
        match value {
            Some(v) => {
                cmd.env(key, v);
            }
            None => {
                cmd.env_remove(key);
            }
        }
    }
    ensure_utf8_locale(cmd);

    let resolved_cwd = cwd
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| workspace::launch_cwd_snapshot().filter(|p| p.is_dir()))
        .or_else(|| dirs::home_dir().filter(|p| p.is_dir()));
    if let Some(cwd) = resolved_cwd {
        #[cfg(windows)]
        let cwd = PathBuf::from(cwd.to_string_lossy().replace('/', "\\"));
        log::info!("pty cwd: {}", cwd.display());
        cmd.cwd(cwd);
    } else {
        log::warn!("pty cwd: no usable directory, inheriting from process");
    }
}

#[cfg(unix)]
mod unix {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};

    use portable_pty::CommandBuilder;

    const ZSHENV: &str = include_str!("scripts/zshenv.zsh");
    const ZPROFILE: &str = include_str!("scripts/zprofile.zsh");
    const ZLOGIN: &str = include_str!("scripts/zlogin.zsh");
    const ZSHRC: &str = include_str!("scripts/zshrc.zsh");
    const BASHRC: &str = include_str!("scripts/bashrc.bash");
    const FISH_INIT: &str = include_str!("scripts/init.fish");

    pub enum Shell {
        Zsh,
        Bash,
        Fish,
        Other,
    }

    impl Shell {
        pub fn classify(path: &str) -> Shell {
            match path.rsplit('/').next().unwrap_or("") {
                "zsh" => Shell::Zsh,
                "bash" => Shell::Bash,
                "fish" => Shell::Fish,
                _ => Shell::Other,
            }
        }

        pub fn detect() -> (Shell, String) {
            let path = login_shell()
                .or_else(|| std::env::var("SHELL").ok())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/zsh".into());
            (Self::classify(&path), path)
        }

        // A configured override wins only when it points at a real file;
        // otherwise fall back to the user's login shell.
        pub fn resolve(shell_override: Option<String>) -> (Shell, String) {
            if let Some(path) = shell_override
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            {
                if Path::new(&path).is_file() {
                    return (Self::classify(&path), path);
                }
                log::warn!("configured shell '{path}' not found, using auto-detect");
            }
            Self::detect()
        }
    }

    fn login_shell() -> Option<String> {
        use std::ffi::CStr;
        unsafe {
            let uid = libc::getuid();
            let pw = libc::getpwuid(uid);
            if pw.is_null() {
                return None;
            }
            let shell_ptr = (*pw).pw_shell;
            if shell_ptr.is_null() {
                return None;
            }
            CStr::from_ptr(shell_ptr).to_str().ok().map(String::from)
        }
    }

    pub fn list_shells() -> Vec<super::ShellInfo> {
        use std::collections::HashSet;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let (_, login) = Shell::detect();
        let mut candidates = vec![login];
        if let Ok(content) = fs::read_to_string("/etc/shells") {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                candidates.push(line.to_string());
            }
        }
        for path in candidates {
            if !seen.insert(path.clone()) || !Path::new(&path).is_file() {
                continue;
            }
            let integrated = !matches!(Shell::classify(&path), Shell::Other);
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            out.push(super::ShellInfo {
                name,
                path,
                integrated,
            });
        }
        out
    }

    pub fn build(
        cwd: Option<String>,
        blocks: bool,
        shell_override: Option<String>,
    ) -> Result<CommandBuilder, String> {
        let (shell, shell_path) = Shell::resolve(shell_override);
        let mut cmd = CommandBuilder::new(&shell_path);
        super::apply_common(&mut cmd, cwd, blocks);
        let root = super::integration_root();
        apply_shell_init(
            &mut cmd,
            &shell,
            &shell_path,
            root.as_deref().map_err(String::as_str),
        );
        Ok(cmd)
    }

    fn apply_shell_init(
        cmd: &mut CommandBuilder,
        shell: &Shell,
        shell_path: &str,
        root: Result<&Path, &str>,
    ) {
        match shell {
            Shell::Zsh => {
                match root.map_err(str::to_owned).and_then(prepare_zdotdir) {
                    Ok(zdotdir) => {
                        keep_user_zdotdir(cmd, &zdotdir);
                        cmd.env("ZDOTDIR", &zdotdir);
                    }
                    Err(e) => {
                        log::warn!("zsh shell integration disabled: {e}");
                    }
                }
                // Login shell so /etc/zprofile runs path_helper on macOS — without
                // this, GUI-launched apps get a minimal PATH missing Homebrew.
                cmd.arg("-l");
            }
            Shell::Bash => {
                match root.map_err(str::to_owned).and_then(prepare_bash_rcfile) {
                    Ok(rc) => {
                        cmd.arg("--rcfile");
                        cmd.arg(rc);
                    }
                    Err(e) => {
                        log::warn!("bash shell integration disabled: {e}");
                    }
                }
                // bash ignores --rcfile under -l, so we use -i and source
                // /etc/profile from inside our rcfile to emulate login init.
                cmd.arg("-i");
            }
            Shell::Fish => {
                // The shell's own HOME: the conf.d this fish will read.
                let home = cmd.get_env("HOME").map(PathBuf::from);
                if let Err(e) = prepare_fish_conf_d(home.or_else(dirs::home_dir)) {
                    log::warn!("fish shell integration disabled: {e}");
                }
                // fish 4.0+ writes its own OSC 133 A/B; ours would double it.
                cmd.env("fish_features", "no-mark-prompt");
                cmd.arg("-i");
                // Re-assert our prompt after config.fish (-C runs last), so a
                // framework prompt (starship etc.) loaded there can't override
                // the markers and break cwd tracking.
                cmd.arg("-C");
                cmd.arg(super::FISH_REINSTALL_PROMPT);
            }
            Shell::Other => {
                log::info!(
                    "unsupported shell '{}', spawning without integration",
                    shell_path
                );
            }
        }
    }

    /// Records an inherited ZDOTDIR as the user's, for our scripts to source.
    /// A shell started inside any Hylla terminal (this app's, or the installed
    /// app's when this is a test build on its own root) inherits that Hylla's
    /// integration dir, which is never the user's: the user's own, if any, is
    /// the one that Hylla already recorded.
    fn keep_user_zdotdir(cmd: &mut CommandBuilder, ours: &Path) {
        if let Some(user_zd) = cmd.get_env("ZDOTDIR").map(PathBuf::from) {
            if user_zd != ours && !super::is_integration_dir(&user_zd) {
                cmd.env(super::USER_ZDOTDIR_ENV, user_zd);
            }
        }
        if cmd
            .get_env(super::USER_ZDOTDIR_ENV)
            .is_some_and(|d| super::is_integration_dir(Path::new(d)))
        {
            cmd.env_remove(super::USER_ZDOTDIR_ENV);
        }
    }

    fn prepare_zdotdir(root: &Path) -> Result<PathBuf, String> {
        let dir = root.join("zsh");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        write_if_changed(&dir.join(".zshenv"), ZSHENV)?;
        write_if_changed(&dir.join(".zprofile"), ZPROFILE)?;
        write_if_changed(&dir.join(".zshrc"), ZSHRC)?;
        write_if_changed(&dir.join(".zlogin"), ZLOGIN)?;
        Ok(dir)
    }

    fn prepare_bash_rcfile(root: &Path) -> Result<PathBuf, String> {
        let dir = root.join("bash");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let rc = dir.join("bashrc");
        write_if_changed(&rc, BASHRC)?;
        Ok(rc)
    }

    fn prepare_fish_conf_d(home: Option<PathBuf>) -> Result<(), String> {
        let home = home.ok_or_else(|| "could not resolve home dir".to_string())?;
        let dir = home.join(".config").join("fish").join("conf.d");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        write_if_changed(&dir.join(super::FISH_CONF_FILE), FISH_INIT)?;
        // Integration works either way; only the stale file stays behind.
        if let Err(e) = super::retire_forked_fish_init(&dir) {
            log::warn!("fish: the forked init could not be removed: {e}");
        }
        Ok(())
    }

    fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
        if let Ok(existing) = fs::read_to_string(path) {
            if existing == content {
                return Ok(());
            }
        }
        // Atomic replace: a parallel shell startup must never source a half-written file.
        let mut tmp: OsString = path.as_os_str().to_owned();
        tmp.push(".__hylla_tmp__");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, content).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("rename {} -> {}: {e}", tmp.display(), path.display())
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn classify_maps_known_shells() {
            assert!(matches!(Shell::classify("/bin/zsh"), Shell::Zsh));
            assert!(matches!(Shell::classify("/usr/bin/bash"), Shell::Bash));
            assert!(matches!(
                Shell::classify("/opt/homebrew/bin/fish"),
                Shell::Fish
            ));
            assert!(matches!(Shell::classify("/bin/sh"), Shell::Other));
            assert!(matches!(Shell::classify("/usr/bin/nu"), Shell::Other));
        }

        #[test]
        fn resolve_uses_an_existing_override() {
            let exe = std::env::current_exe().unwrap();
            let path = exe.to_string_lossy().into_owned();
            let (_, resolved) = Shell::resolve(Some(path.clone()));
            assert_eq!(resolved, path);
        }

        #[test]
        fn resolve_falls_back_when_override_missing() {
            let (_, path) = Shell::resolve(Some("/no/such/shell/xyz".into()));
            assert!(!path.is_empty());
            assert_ne!(path, "/no/such/shell/xyz");
        }

        #[test]
        fn resolve_falls_back_on_empty_override() {
            let (_, fallback) = Shell::resolve(Some("   ".into()));
            let (_, detected) = Shell::detect();
            assert_eq!(fallback, detected);
        }

        /// A fixture data root and a fixture HOME: every injected file lands
        /// under the root, and nothing names the home directory.
        #[test]
        fn integration_lives_under_the_installed_dir_never_home() {
            let root = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let real_home = dirs::home_dir();

            let mut zsh = CommandBuilder::new("/bin/zsh");
            zsh.env("HOME", home.path());
            zsh.env_remove("ZDOTDIR");
            apply_shell_init(&mut zsh, &Shell::Zsh, "/bin/zsh", Ok(root.path()));
            let zdotdir = PathBuf::from(zsh.get_env("ZDOTDIR").expect("a ZDOTDIR"));
            assert_eq!(zdotdir, root.path().join("zsh"));
            assert!(zdotdir.join(".zshenv").is_file());

            let mut bash = CommandBuilder::new("/bin/bash");
            apply_shell_init(&mut bash, &Shell::Bash, "/bin/bash", Ok(root.path()));
            let argv: Vec<PathBuf> = bash.get_argv().iter().map(PathBuf::from).collect();
            let rc = &argv[argv
                .iter()
                .position(|a| a == Path::new("--rcfile"))
                .unwrap()
                + 1];
            assert_eq!(rc, &root.path().join("bash").join("bashrc"));

            for path in [&zdotdir, rc] {
                if let Some(real) = &real_home {
                    assert!(!path.starts_with(real), "{}", path.display());
                }
            }
        }

        /// No installed dir: the shell starts bare, never on a home-dir guess.
        #[test]
        fn no_installed_dir_starts_zsh_bare() {
            let mut zsh = CommandBuilder::new("/bin/zsh");
            zsh.env("ZDOTDIR", "/the/users/own");
            apply_shell_init(&mut zsh, &Shell::Zsh, "/bin/zsh", Err("not installed"));
            assert_eq!(
                zsh.get_env("ZDOTDIR").map(PathBuf::from),
                Some(PathBuf::from("/the/users/own"))
            );
            assert_eq!(zsh.get_env(super::super::USER_ZDOTDIR_ENV), None);
        }

        /// A lane app started from a terminal of the installed app inherits
        /// that app's ZDOTDIR. It is a Hylla integration dir, not the user's.
        #[test]
        fn another_hyllas_integration_dir_is_never_the_users() {
            let ours = tempfile::tempdir().unwrap();
            let theirs = tempfile::tempdir().unwrap();
            let theirs = prepare_zdotdir(theirs.path()).unwrap();
            let user = tempfile::tempdir().unwrap();
            std::fs::write(user.path().join(".zshenv"), "export FROM_USER=1\n").unwrap();
            let user_var = super::super::USER_ZDOTDIR_ENV;
            let run = |zdotdir: &Path, user_zdotdir: Option<&Path>| {
                let mut cmd = CommandBuilder::new("/bin/zsh");
                cmd.env("ZDOTDIR", zdotdir);
                match user_zdotdir {
                    Some(dir) => cmd.env(user_var, dir),
                    None => cmd.env_remove(user_var),
                }
                apply_shell_init(&mut cmd, &Shell::Zsh, "/bin/zsh", Ok(ours.path()));
                cmd.get_env(user_var).map(PathBuf::from)
            };

            assert_eq!(run(&theirs, None), None);
            assert_eq!(run(&theirs, Some(user.path())), Some(user.path().into()));
            assert_eq!(run(&theirs, Some(&theirs)), None);
            // Control: the user's own ZDOTDIR is still kept.
            assert_eq!(run(user.path(), None), Some(user.path().into()));
        }

        /// A real login zsh, started as a lane app starts it from inside the
        /// installed app's terminal: it sources the user's `.zshenv` once and
        /// never recurses into another Hylla's init files.
        #[test]
        fn a_zsh_under_another_hyllas_terminal_sources_the_users_files_once() {
            use portable_pty::{native_pty_system, PtySize};
            use std::io::Read;
            use std::time::{Duration, Instant};

            let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"]
                .into_iter()
                .find(|p| Path::new(p).is_file())
            else {
                eprintln!(
                    "SKIP a_zsh_under_another_hyllas_terminal_sources_the_users_files_once: no zsh"
                );
                return;
            };
            let root = tempfile::tempdir().unwrap();
            let theirs = tempfile::tempdir().unwrap();
            let theirs = prepare_zdotdir(theirs.path()).unwrap();
            let home = tempfile::tempdir().unwrap();
            let log = home.path().join("sourced");
            std::fs::write(
                home.path().join(".zshenv"),
                format!("print -r -- zshenv >> '{}'\n", log.display()),
            )
            .unwrap();

            let mut cmd = CommandBuilder::new(zsh);
            cmd.env("HOME", home.path());
            cmd.env("ZDOTDIR", &theirs);
            cmd.env_remove(super::super::USER_ZDOTDIR_ENV);
            cmd.cwd(home.path());
            apply_shell_init(&mut cmd, &Shell::Zsh, zsh, Ok(root.path()));
            cmd.arg("-c");
            cmd.arg("exit 0");

            let pair = native_pty_system()
                .openpty(PtySize {
                    rows: 24,
                    cols: 200,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .unwrap();
            let mut reader = pair.master.try_clone_reader().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            // Drained while the shell runs, so a flood of errors cannot block it.
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            });
            let mut child = pair.slave.spawn_command(cmd).unwrap();
            drop(pair.slave);
            let deadline = Instant::now() + Duration::from_secs(20);
            while child.try_wait().unwrap().is_none() {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    panic!("zsh never finished");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let mut out = Vec::new();
            while let Ok(chunk) = rx.recv_timeout(Duration::from_millis(500)) {
                out.extend(chunk);
            }
            let out = String::from_utf8_lossy(&out);

            assert!(!out.contains("too many open files"), "{out}");
            assert!(!out.contains("recursion"), "{out}");
            assert_eq!(
                std::fs::read_to_string(&log).unwrap_or_default(),
                "zshenv\n",
                "{out}"
            );
        }

        /// Starts `cmd` on a PTY as a pane does, with no `-c`, types `exit`,
        /// and returns what the user's files wrote to `log`.
        fn run_on_a_pty(cmd: CommandBuilder, log: &Path) -> String {
            use portable_pty::{native_pty_system, PtySize};
            use std::io::{Read, Write};
            use std::time::{Duration, Instant};

            let pair = native_pty_system()
                .openpty(PtySize {
                    rows: 24,
                    cols: 120,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .unwrap();
            let mut reader = pair.master.try_clone_reader().unwrap();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
            });
            let mut writer = pair.master.take_writer().unwrap();
            let mut child = pair.slave.spawn_command(cmd).unwrap();
            drop(pair.slave);
            let deadline = Instant::now() + Duration::from_secs(20);
            // The last file a login shell reads is .zlogin: typed before it
            // has run, `exit` would land in a shell still starting.
            while !std::fs::read_to_string(log)
                .unwrap_or_default()
                .contains("zlogin")
            {
                assert!(Instant::now() < deadline, "zsh never finished starting");
                std::thread::sleep(Duration::from_millis(50));
            }
            writer.write_all(b"exit\r").unwrap();
            while child.try_wait().unwrap().is_none() {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    panic!("zsh never exited");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            std::fs::read_to_string(log).unwrap()
        }

        /// A pane's shell reads the user's startup files as a login terminal
        /// does: the same files, in the same order, as a login interactive
        /// shell. Terminal.app starts `zsh` as a login shell on a tty.
        #[test]
        fn a_panes_zsh_reads_the_users_files_as_a_login_terminal_does() {
            let Some(zsh) = ["/bin/zsh", "/usr/bin/zsh"]
                .into_iter()
                .find(|p| Path::new(p).is_file())
            else {
                eprintln!(
                    "SKIP a_panes_zsh_reads_the_users_files_as_a_login_terminal_does: no zsh"
                );
                return;
            };
            let start = |hylla: bool| {
                let home = tempfile::tempdir().unwrap();
                let root = tempfile::tempdir().unwrap();
                let log = home.path().join("sourced");
                for file in ["zshenv", "zprofile", "zshrc", "zlogin"] {
                    std::fs::write(
                        home.path().join(format!(".{file}")),
                        format!(
                            "print -r -- \"{file} login=${{options[login]}} interactive=${{options[interactive]}}\" >> '{}'\n",
                            log.display()
                        ),
                    )
                    .unwrap();
                }
                let mut cmd = CommandBuilder::new(zsh);
                cmd.env("HOME", home.path());
                cmd.env_remove("ZDOTDIR");
                cmd.env_remove(super::super::USER_ZDOTDIR_ENV);
                cmd.cwd(home.path());
                if hylla {
                    apply_shell_init(&mut cmd, &Shell::Zsh, zsh, Ok(root.path()));
                } else {
                    cmd.arg("-l");
                }
                run_on_a_pty(cmd, &log)
            };

            let terminal = start(false);
            let pane = start(true);
            let expected = [
                "zshenv login=on interactive=on",
                "zprofile login=on interactive=on",
                "zshrc login=on interactive=on",
                "zlogin login=on interactive=on",
            ]
            .map(|l| format!("{l}\n"))
            .concat();
            assert_eq!(terminal, expected, "control: a plain login zsh");
            assert_eq!(pane, terminal);
        }

        /// The prompt-start marker every integration script writes.
        const PROMPT_START: &[u8] = b"\x1b]133;A\x1b\\";

        /// What a full-screen program switches on as it starts, as Claude Code
        /// does, written by a program that is then killed with SIGKILL: it
        /// never gets to switch any of it off.
        const KILLED_MOUSE_PROGRAM: &str = "sh -c 'printf \"\\033[?1049h\\033[?1000h\\033[?1002h\\033[?1006h\\033[?1004h\\033[?25l\"; printf \"MOUSE-%s\" ON; kill -9 $$'\r";

        fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
            haystack
                .get(from..)?
                .windows(needle.len())
                .position(|w| w == needle)
                .map(|at| at + from)
        }

        fn modes_after(bytes: &[u8]) -> hylla_sessions::modes::Modes {
            let mut modes = hylla_sessions::modes::Modes::default();
            modes.feed(bytes);
            modes
        }

        /// Starts `cmd` on a PTY as a pane does, runs [`KILLED_MOUSE_PROGRAM`]
        /// at its first prompt, and returns the terminal's modes as a viewer
        /// replaying the output would hold them: at the prompt the program
        /// was typed at, as the program died, and at the next prompt.
        fn modes_around_a_killed_mouse_program(cmd: CommandBuilder) -> [String; 3] {
            use portable_pty::{native_pty_system, PtySize};
            use std::io::{Read, Write};
            use std::sync::{Arc, Mutex};
            use std::time::{Duration, Instant};

            let pair = native_pty_system()
                .openpty(PtySize {
                    rows: 24,
                    cols: 200,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .unwrap();
            let mut reader = pair.master.try_clone_reader().unwrap();
            let out = Arc::new(Mutex::new(Vec::new()));
            let into = out.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = reader.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    into.lock().unwrap().extend_from_slice(&buf[..n]);
                }
            });
            let mut writer = pair.master.take_writer().unwrap();
            let mut child = pair.slave.spawn_command(cmd).unwrap();
            drop(pair.slave);
            let deadline = Instant::now() + Duration::from_secs(20);
            let wait_for = |what: &str, done: &dyn Fn(&[u8]) -> bool| {
                while !done(&out.lock().unwrap()) {
                    if Instant::now() >= deadline {
                        let seen = String::from_utf8_lossy(&out.lock().unwrap()).into_owned();
                        panic!("{what} never came; the shell wrote {seen:?}");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            };
            wait_for("the first prompt", &|o| find(o, PROMPT_START, 0).is_some());
            // A prompt may be drawn after its marker; typed early, the
            // command would still reach the line editor.
            std::thread::sleep(Duration::from_millis(300));
            writer.write_all(KILLED_MOUSE_PROGRAM.as_bytes()).unwrap();
            wait_for("the prompt after the killed program", &|o| {
                find(o, b"MOUSE-ON", 0).is_some_and(|m| find(o, PROMPT_START, m).is_some())
            });
            // The next prompt's own drawing is read too, not just its marker.
            std::thread::sleep(Duration::from_millis(300));
            let _ = writer.write_all(b"exit\r");
            let _ = child.kill();
            let out = out.lock().unwrap().clone();
            let died = find(&out, b"MOUSE-ON", 0).unwrap() + b"MOUSE-ON".len();
            let typed_at = out[..died]
                .windows(PROMPT_START.len())
                .rposition(|w| w == PROMPT_START)
                .expect("a prompt before the program")
                + PROMPT_START.len();
            let next = find(&out, PROMPT_START, died).unwrap() + PROMPT_START.len();
            let header =
                |end: usize| String::from_utf8(modes_after(&out[..end]).header()).expect("ASCII");
            [header(typed_at), header(died), header(next)]
        }

        /// The modes a viewer holds after `before` and then the bytes the
        /// killed program wrote.
        fn switched_on_by_the_program(before: &str) -> String {
            let mut modes = modes_after(before.as_bytes());
            modes.feed(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?25l");
            String::from_utf8(modes.header()).expect("ASCII")
        }

        /// A clean HOME and the terminal a pane declares, so nothing from the
        /// machine running the test decides what the shell prints.
        fn bare_shell(path: &str, home: &Path) -> CommandBuilder {
            let mut cmd = CommandBuilder::new(path);
            cmd.env("HOME", home);
            cmd.env("TERM", "xterm-256color");
            cmd.env_remove("ZDOTDIR");
            cmd.env_remove(super::super::USER_ZDOTDIR_ENV);
            cmd.env_remove(super::super::BLOCKS_ENV);
            cmd.env_remove("__HYLLA_HOOKS_LOADED");
            cmd.env_remove("PROMPT_COMMAND");
            cmd.cwd(home);
            cmd
        }

        /// A program that turned mouse reporting on and was killed with
        /// SIGKILL leaves it on; the next prompt turns it off, so a scroll is
        /// never typed into the shell. Real zsh and bash, each version found.
        #[test]
        fn the_prompt_after_a_killed_mouse_program_has_the_mouse_off() {
            let shells: [(&str, Shell); 4] = [
                ("/bin/zsh", Shell::Zsh),
                ("/usr/bin/zsh", Shell::Zsh),
                ("/bin/bash", Shell::Bash),
                ("/opt/homebrew/bin/bash", Shell::Bash),
            ];
            let mut ran = 0;
            for (path, shell) in shells {
                if !Path::new(path).is_file() {
                    eprintln!("SKIP {path}: not on this machine");
                    continue;
                }
                let home = tempfile::tempdir().unwrap();
                let root = tempfile::tempdir().unwrap();
                let mut cmd = bare_shell(path, home.path());
                apply_shell_init(&mut cmd, &shell, path, Ok(root.path()));
                let [typed_at, died, next] = modes_around_a_killed_mouse_program(cmd);
                // Positive control: the program's switches reached the
                // terminal, so the check below can see them stay or go.
                assert_eq!(died, switched_on_by_the_program(&typed_at), "{path}");
                assert_eq!(next, typed_at, "{path}: the next prompt kept {next:?}");
                ran += 1;
            }
            assert!(ran > 0, "no zsh or bash on this machine");
        }

        /// fish and PowerShell are not on every machine; where one is, it is
        /// held to the same check.
        #[test]
        fn the_prompt_after_a_killed_mouse_program_has_the_mouse_off_in_fish() {
            let Some(fish) = [
                "/opt/homebrew/bin/fish",
                "/usr/local/bin/fish",
                "/usr/bin/fish",
            ]
            .into_iter()
            .find(|p| Path::new(p).is_file()) else {
                eprintln!(
                    "SKIP the_prompt_after_a_killed_mouse_program_has_the_mouse_off_in_fish: no fish"
                );
                return;
            };
            let home = tempfile::tempdir().unwrap();
            let mut cmd = bare_shell(fish, home.path());
            cmd.env(crate::modules::agent::TERMINAL_ENV, "1");
            apply_shell_init(&mut cmd, &Shell::Fish, fish, Err("unused"));
            let [typed_at, died, next] = modes_around_a_killed_mouse_program(cmd);
            assert_eq!(died, switched_on_by_the_program(&typed_at));
            assert_eq!(next, typed_at);
        }

        /// Every script writes [`hylla_sessions::modes::PROMPT_RESET`]'s
        /// bytes, spelled as its own `printf` or string reads them.
        #[test]
        fn every_script_writes_the_prompt_reset() {
            let spelled: String = hylla_sessions::modes::PROMPT_RESET
                .iter()
                .map(|&b| match b {
                    0x1b => "\\e".to_owned(),
                    b => char::from(b).to_string(),
                })
                .collect();
            for (name, script) in [
                ("zshrc", ZSHRC),
                ("bashrc", BASHRC),
                ("init.fish", FISH_INIT),
            ] {
                assert_eq!(
                    script.matches(&spelled).count(),
                    1,
                    "{name} must write {spelled} once"
                );
            }
            let powershell = include_str!("scripts/profile.ps1");
            let ps_spelled = spelled.replace("\\e", "$esc");
            assert_eq!(
                powershell.matches(&ps_spelled).count(),
                1,
                "profile.ps1 must write {ps_spelled} once"
            );
        }

        #[test]
        fn the_injected_zshenv_carries_the_header_the_check_reads() {
            assert!(ZSHENV.starts_with(super::super::ZSHENV_HEADER));
        }

        #[test]
        fn builds_unix_fish_launch_with_post_config_rewrap() {
            let home = tempfile::tempdir().unwrap();
            let mut cmd = CommandBuilder::new("/usr/bin/fish");
            cmd.env("HOME", home.path());
            apply_shell_init(&mut cmd, &Shell::Fish, "/usr/bin/fish", Err("unused"));
            assert!(home
                .path()
                .join(".config/fish/conf.d")
                .join(super::super::FISH_CONF_FILE)
                .is_file());
            let argv: Vec<_> = cmd
                .get_argv()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                argv,
                vec![
                    "/usr/bin/fish".to_string(),
                    "-i".to_string(),
                    "-C".to_string(),
                    super::super::FISH_REINSTALL_PROMPT.to_string(),
                ]
            );
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::modules::workspace::WorkspaceEnv;
    use portable_pty::CommandBuilder;

    const PROFILE_PS1: &str = include_str!("scripts/profile.ps1");

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum ShellKind {
        Zsh,
        Bash,
        Fish,
        Other,
    }

    impl ShellKind {
        fn from_path(path: &str) -> Self {
            match path.rsplit('/').next().unwrap_or("") {
                "zsh" => Self::Zsh,
                "bash" => Self::Bash,
                "fish" => Self::Fish,
                _ => Self::Other,
            }
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum WslShellIntegration {
        Zsh {
            zdotdir: String,
            user_zdotdir: Option<String>,
        },
        Bash {
            rcfile: String,
        },
        Fish,
        None,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct WslLaunchSpec {
        args: Vec<String>,
    }

    pub fn build(
        cwd: Option<String>,
        workspace: WorkspaceEnv,
        blocks: bool,
        shell: Option<String>,
    ) -> Result<CommandBuilder, String> {
        if let WorkspaceEnv::Wsl { distro } = workspace {
            let _ = (blocks, shell);
            return build_wsl(cwd, distro);
        }
        let shell_path = shell
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .unwrap_or_else(super::windows_shell_path);
        let shell_name = shell_path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let is_powershell = shell_name == "pwsh.exe" || shell_name == "powershell.exe";
        let is_bash = shell_name == "bash.exe";

        let mut cmd = CommandBuilder::new(&shell_path);
        super::apply_common(&mut cmd, cwd, blocks);

        if is_powershell {
            match prepare_ps_profile() {
                Ok(profile) => {
                    cmd.arg("-NoLogo");
                    cmd.arg("-NoExit");
                    cmd.arg("-ExecutionPolicy");
                    cmd.arg("Bypass");
                    cmd.arg("-File");
                    cmd.arg(profile);
                }
                Err(e) => {
                    log::warn!("powershell shell integration disabled: {e}");
                }
            }
        } else if is_bash {
            // git-bash's /etc/profile cd's to $HOME unless CHERE_INVOKING is
            // set; keep the cwd we configured in apply_common.
            cmd.env("CHERE_INVOKING", "1");
            // Native git-bash: same OSC 7/133 rcfile as Unix bash, in the
            // forward-slash form MSYS bash accepts.
            match prepare_bash_rcfile() {
                Ok(rc) => {
                    cmd.arg("--rcfile");
                    cmd.arg(rc.to_string_lossy().replace('\\', "/"));
                    cmd.arg("-i");
                }
                Err(e) => {
                    log::warn!("bash shell integration disabled: {e}");
                }
            }
        } else {
            log::info!("spawning {} without shell integration", shell_name);
        }

        log::info!("spawning Windows shell: {}", shell_path.display());
        Ok(cmd)
    }

    fn build_wsl(cwd: Option<String>, distro: String) -> Result<CommandBuilder, String> {
        crate::modules::workspace::validate_wsl_distro_name(&distro)?;
        let shell_path = crate::modules::workspace::wsl_login_shell(distro.clone())?;
        let shell_kind = ShellKind::from_path(&shell_path);
        let integration = match shell_kind {
            ShellKind::Zsh => match prepare_wsl_zdotdir(&distro) {
                Ok(zdotdir) => {
                    let user_zdotdir = match probe_wsl_zdotdir(&distro, &shell_path) {
                        Ok(path) if !path.is_empty() && path != zdotdir => Some(path),
                        Ok(_) => None,
                        Err(e) => {
                            log::warn!("WSL zsh ZDOTDIR probe failed for {distro}: {e}");
                            None
                        }
                    };
                    WslShellIntegration::Zsh {
                        zdotdir,
                        user_zdotdir,
                    }
                }
                Err(e) => {
                    log::warn!("WSL zsh shell integration disabled for {distro}: {e}");
                    WslShellIntegration::None
                }
            },
            ShellKind::Bash => match prepare_wsl_bash_rcfile(&distro) {
                Ok(rcfile) => WslShellIntegration::Bash { rcfile },
                Err(e) => {
                    log::warn!("WSL bash shell integration disabled for {distro}: {e}");
                    WslShellIntegration::None
                }
            },
            ShellKind::Fish => match prepare_wsl_fish_conf_d(&distro) {
                Ok(()) => WslShellIntegration::Fish,
                Err(e) => {
                    log::warn!("WSL fish shell integration disabled for {distro}: {e}");
                    WslShellIntegration::None
                }
            },
            ShellKind::Other => {
                log::info!(
                    "unsupported WSL shell '{}', spawning without integration",
                    shell_path
                );
                WslShellIntegration::None
            }
        };
        let spec = build_wsl_launch_spec(
            cwd.as_deref(),
            &distro,
            &shell_path,
            shell_kind,
            integration,
        );
        let mut cmd = CommandBuilder::new("wsl.exe");
        for arg in &spec.args {
            cmd.arg(arg);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env(super::TERMINAL_ENV, "1");
        super::ensure_utf8_locale(&mut cmd);
        log::info!("spawning WSL shell: {distro} ({shell_path})");
        Ok(cmd)
    }

    fn build_wsl_launch_spec(
        cwd: Option<&str>,
        distro: &str,
        shell_path: &str,
        shell_kind: ShellKind,
        integration: WslShellIntegration,
    ) -> WslLaunchSpec {
        let mut args = vec![
            "-d".to_string(),
            distro.to_string(),
            "--cd".to_string(),
            cwd.filter(|s| !s.is_empty()).unwrap_or("~").to_string(),
            "--exec".to_string(),
        ];
        match (shell_kind, integration) {
            (
                ShellKind::Zsh,
                WslShellIntegration::Zsh {
                    zdotdir,
                    user_zdotdir,
                },
            ) => {
                args.push("env".to_string());
                if let Some(user_zdotdir) = user_zdotdir {
                    args.push(format!("{}={user_zdotdir}", super::USER_ZDOTDIR_ENV));
                }
                args.push(format!("ZDOTDIR={zdotdir}"));
                args.push(shell_path.to_string());
                args.push("-l".to_string());
            }
            (ShellKind::Bash, WslShellIntegration::Bash { rcfile }) => {
                args.push(shell_path.to_string());
                args.push("--rcfile".to_string());
                args.push(rcfile);
                args.push("-i".to_string());
            }
            (ShellKind::Fish, WslShellIntegration::Fish) => {
                args.push("env".to_string());
                args.push("fish_features=no-mark-prompt".to_string());
                args.push(shell_path.to_string());
                args.push("-i".to_string());
                args.push("-C".to_string());
                args.push(super::FISH_REINSTALL_PROMPT.to_string());
            }
            (ShellKind::Zsh, WslShellIntegration::None) => {
                args.push(shell_path.to_string());
                args.push("-l".to_string());
            }
            (ShellKind::Bash, WslShellIntegration::None)
            | (ShellKind::Fish, WslShellIntegration::None) => {
                args.push(shell_path.to_string());
                args.push("-i".to_string());
            }
            (ShellKind::Other, _) => args.push(shell_path.to_string()),
            _ => {
                args.push(shell_path.to_string());
            }
        }
        WslLaunchSpec { args }
    }

    fn probe_wsl_zdotdir(distro: &str, shell_path: &str) -> Result<String, String> {
        let out = crate::modules::workspace::wsl_exec_capture(
            distro,
            shell_path,
            &["-c", r#"printf %s "${ZDOTDIR:-$HOME}""#],
        )?;
        Ok(crate::modules::workspace::normalize_wsl_value(out, ""))
    }

    fn prepare_wsl_integration_dir(distro: &str, shell: &str) -> Result<(String, PathBuf), String> {
        let home = crate::modules::workspace::wsl_home(distro.to_string())?;
        let linux_dir = format!(
            "{}/.cache/{}/shell-integration/{shell}",
            home.trim_end_matches('/'),
            super::CACHE_DIR
        );
        let unc_dir = crate::modules::workspace::wsl_path_to_unc(distro, &linux_dir);
        fs::create_dir_all(&unc_dir).map_err(|e| format!("create {}: {e}", unc_dir.display()))?;
        Ok((linux_dir, unc_dir))
    }

    fn normalize_script(content: &str) -> String {
        content.replace("\r\n", "\n")
    }

    fn prepare_wsl_zdotdir(distro: &str) -> Result<String, String> {
        let (linux_dir, unc_dir) = prepare_wsl_integration_dir(distro, "zsh")?;
        write_if_changed(
            &unc_dir.join(".zshenv"),
            &normalize_script(super::zshenv_script()),
        )?;
        write_if_changed(
            &unc_dir.join(".zprofile"),
            &normalize_script(super::zprofile_script()),
        )?;
        write_if_changed(
            &unc_dir.join(".zshrc"),
            &normalize_script(super::zshrc_script()),
        )?;
        write_if_changed(
            &unc_dir.join(".zlogin"),
            &normalize_script(super::zlogin_script()),
        )?;
        Ok(linux_dir)
    }

    fn prepare_wsl_bash_rcfile(distro: &str) -> Result<String, String> {
        let (linux_dir, _unc_dir) = prepare_wsl_integration_dir(distro, "bash")?;
        let linux_rc = format!("{linux_dir}/bashrc");
        let unc_file = crate::modules::workspace::wsl_path_to_unc(distro, &linux_rc);
        let content = normalize_script(super::bashrc_script());
        write_if_changed(&unc_file, &content)?;
        Ok(linux_rc)
    }

    fn prepare_wsl_fish_conf_d(distro: &str) -> Result<(), String> {
        let home = crate::modules::workspace::wsl_home(distro.to_string())?;
        let linux_dir = format!("{}/.config/fish/conf.d", home.trim_end_matches('/'));
        let unc_dir = crate::modules::workspace::wsl_path_to_unc(distro, &linux_dir);
        fs::create_dir_all(&unc_dir).map_err(|e| format!("create {}: {e}", unc_dir.display()))?;
        let unc_file = unc_dir.join(super::FISH_CONF_FILE);
        let content = normalize_script(super::fish_init_script());
        write_if_changed(&unc_file, &content)?;
        // Integration works either way; only the stale file stays behind.
        if let Err(e) = super::retire_forked_fish_init(&unc_dir) {
            log::warn!("WSL fish: the forked init could not be removed: {e}");
        }
        Ok(())
    }

    fn prepare_ps_profile() -> Result<PathBuf, String> {
        let dir = super::integration_root()?.join("powershell");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let file = dir.join("profile.ps1");
        write_if_changed(&file, PROFILE_PS1)?;
        Ok(file)
    }

    fn prepare_bash_rcfile() -> Result<PathBuf, String> {
        let dir = super::integration_root()?.join("bash");
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let rc = dir.join("bashrc");
        write_if_changed(&rc, &normalize_script(super::bashrc_script()))?;
        Ok(rc)
    }

    pub fn list_shells() -> Vec<super::ShellInfo> {
        fn add(out: &mut Vec<super::ShellInfo>, name: &str, path: PathBuf, integrated: bool) {
            if path.is_file() {
                out.push(super::ShellInfo {
                    name: name.to_string(),
                    path: path.to_string_lossy().into_owned(),
                    integrated,
                });
            }
        }

        let mut out = Vec::new();
        if let Some(p) = super::which_in_path("pwsh.exe") {
            add(&mut out, "PowerShell", p, true);
        } else if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            add(
                &mut out,
                "PowerShell",
                pf.join("PowerShell").join("7").join("pwsh.exe"),
                true,
            );
        }
        let system32 = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32");
        add(
            &mut out,
            "Windows PowerShell",
            system32
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe"),
            true,
        );
        add(&mut out, "Command Prompt", system32.join("cmd.exe"), false);
        if let Some(p) = git_bash_path() {
            add(&mut out, "Git Bash", p, true);
        }
        out
    }

    fn git_bash_path() -> Option<PathBuf> {
        // Git for Windows install locations only. A bash.exe on PATH is usually
        // the WSL launcher in System32, which is the separate WSL switcher.
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(base) = std::env::var_os(var).map(PathBuf::from) {
                for rel in [
                    r"Git\bin\bash.exe",
                    r"Git\usr\bin\bash.exe",
                    r"Programs\Git\bin\bash.exe",
                ] {
                    let candidate = base.join(rel);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    }

    fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
        if let Ok(existing) = fs::read_to_string(path) {
            if existing == content {
                return Ok(());
            }
        }
        let mut tmp: OsString = path.as_os_str().to_owned();
        tmp.push(".__hylla_tmp__");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, content).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("rename {} -> {}: {e}", tmp.display(), path.display())
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn builds_wsl_zsh_launch_spec_with_env_and_login() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/zsh",
                ShellKind::Zsh,
                WslShellIntegration::Zsh {
                    zdotdir: "/home/vinicios/.cache/hylla/shell-integration/zsh".into(),
                    user_zdotdir: None,
                },
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "env".to_string(),
                    "ZDOTDIR=/home/vinicios/.cache/hylla/shell-integration/zsh".to_string(),
                    "/usr/bin/zsh".to_string(),
                    "-l".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_zsh_launch_spec_with_user_zdotdir_probe() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/zsh",
                ShellKind::Zsh,
                WslShellIntegration::Zsh {
                    zdotdir: "/home/vinicios/.cache/hylla/shell-integration/zsh".into(),
                    user_zdotdir: Some("/home/vinicios/.config/zsh".into()),
                },
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "env".to_string(),
                    "HYLLA_USER_ZDOTDIR=/home/vinicios/.config/zsh".to_string(),
                    "ZDOTDIR=/home/vinicios/.cache/hylla/shell-integration/zsh".to_string(),
                    "/usr/bin/zsh".to_string(),
                    "-l".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_zsh_launch_spec_without_integration_still_uses_login_shell() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/zsh",
                ShellKind::Zsh,
                WslShellIntegration::None,
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "/usr/bin/zsh".to_string(),
                    "-l".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_bash_launch_spec_with_rcfile() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/bin/bash",
                ShellKind::Bash,
                WslShellIntegration::Bash {
                    rcfile: "/home/vinicios/.cache/hylla/shell-integration/bash/bashrc".into(),
                },
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "/bin/bash".to_string(),
                    "--rcfile".to_string(),
                    "/home/vinicios/.cache/hylla/shell-integration/bash/bashrc".to_string(),
                    "-i".to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_fish_launch_spec_without_init_command() {
            let spec = build_wsl_launch_spec(
                Some("/home/vinicios/repo"),
                "Ubuntu",
                "/usr/bin/fish",
                ShellKind::Fish,
                WslShellIntegration::Fish,
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "/home/vinicios/repo".to_string(),
                    "--exec".to_string(),
                    "env".to_string(),
                    "fish_features=no-mark-prompt".to_string(),
                    "/usr/bin/fish".to_string(),
                    "-i".to_string(),
                    "-C".to_string(),
                    super::super::FISH_REINSTALL_PROMPT.to_string(),
                ]
            );
        }

        #[test]
        fn builds_wsl_other_shell_without_integration() {
            let spec = build_wsl_launch_spec(
                None,
                "Ubuntu",
                "/usr/bin/nu",
                ShellKind::Other,
                WslShellIntegration::None,
            );
            assert_eq!(
                spec.args,
                vec![
                    "-d".to_string(),
                    "Ubuntu".to_string(),
                    "--cd".to_string(),
                    "~".to_string(),
                    "--exec".to_string(),
                    "/usr/bin/nu".to_string(),
                ]
            );
        }
    }
}

#[cfg(windows)]
pub fn windows_shell_path() -> PathBuf {
    if let Some(p) = which_in_path("pwsh.exe") {
        return p;
    }

    if let Some(pf) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
        let candidate = pf.join("PowerShell").join("7").join("pwsh.exe");
        if candidate.is_file() {
            return candidate;
        }
    }

    let system32 = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32");
    let ps5 = system32
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    if ps5.is_file() {
        return ps5;
    }

    system32.join("cmd.exe")
}

#[cfg(windows)]
fn which_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{
        apply_common, retire_forked_fish_init, sanitize_shell_override, BLOCKS_ENV, CACHE_DIR,
        FISH_CONF_FILE, FISH_REINSTALL_PROMPT, FORKED_FISH_CONF_FILE, FORKED_FISH_HEADER,
        TERMINAL_ENV, USER_ZDOTDIR_ENV,
    };
    use portable_pty::CommandBuilder;

    #[test]
    fn rejects_non_enumerated_override() {
        let exe = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(sanitize_shell_override(Some(exe)), None);
    }

    #[test]
    fn empty_or_missing_override_is_none() {
        assert_eq!(sanitize_shell_override(Some("   ".into())), None);
        assert_eq!(sanitize_shell_override(None), None);
    }

    #[test]
    fn pane_env_drops_a_launching_claude_code_session_and_always_has_a_tmpdir() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = CommandBuilder::new("sh");
        cmd.env_clear();
        cmd.env("CLAUDECODE", "1");
        cmd.env("CLAUDE_CODE_SESSION_ID", "launcher");
        cmd.env("CLAUDE_CODE_MESSAGING_TOKEN", "secret");
        cmd.env("CLAUDE_CONFIG_DIR", "/kept/it/is/the/user's");
        apply_common(&mut cmd, Some(dir.path().display().to_string()), false);
        let kept: Vec<String> = cmd
            .iter_full_env_as_str()
            .map(|(k, _)| k.to_owned())
            .filter(|k| k.starts_with("CLAUDE"))
            .collect();
        assert_eq!(kept, ["CLAUDE_CONFIG_DIR"]);
        let tmp = cmd.get_env("TMPDIR").expect("a TMPDIR");
        assert!(std::path::Path::new(tmp).is_dir(), "{tmp:?}");

        let mut declared = CommandBuilder::new("sh");
        declared.env("TMPDIR", dir.path());
        apply_common(&mut declared, None, false);
        assert_eq!(declared.get_env("TMPDIR"), Some(dir.path().as_os_str()));
    }

    const OUTER_TMUX: &str = "/tmp/tmux-0/launcher,1,0";

    #[test]
    fn pane_env_drops_an_inherited_tmux() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = CommandBuilder::new("sh");
        cmd.env("TMUX", OUTER_TMUX);
        cmd.env("TMUX_PANE", "%99");
        apply_common(&mut cmd, Some(dir.path().display().to_string()), false);
        assert_eq!(cmd.get_env("TMUX"), None);
        assert_eq!(cmd.get_env("TMUX_PANE"), None);
    }

    // Real shell in a real PTY, launched as if Hylla ran inside tmux: the pane
    // shell must not see the launcher's tmux, and a tmux started from it must
    // give its own panes a TMUX/TMUX_PANE naming that new server.
    #[cfg(unix)]
    #[test]
    fn pane_shell_is_outside_tmux_and_a_tmux_it_starts_is_inside() {
        use portable_pty::{native_pty_system, PtySize};
        use std::time::{Duration, Instant};

        if std::process::Command::new("tmux")
            .arg("-V")
            .output()
            .is_err()
        {
            eprintln!(
                "SKIP pane_shell_is_outside_tmux_and_a_tmux_it_starts_is_inside: tmux not on PATH"
            );
            return;
        }
        let sock = format!("hylla-test-shinit-{}", std::process::id());
        struct Server(String);
        impl Drop for Server {
            fn drop(&mut self) {
                // Only this test's socket; a failure leaves nothing to clean.
                let _ = std::process::Command::new("tmux")
                    .args(["-L", &self.0, "kill-server"])
                    .output();
            }
        }
        let _server = Server(sock.clone());
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path().join("outer");
        let inner = dir.path().join("inner");
        let inner_sh = dir.path().join("inner.sh");
        std::fs::write(
            &inner_sh,
            format!(
                "printf '%s|%s' \"$TMUX\" \"$TMUX_PANE\" > '{}'; tmux wait-for -S done\n",
                inner.display()
            ),
        )
        .unwrap();
        let outer_sh = dir.path().join("outer.sh");
        std::fs::write(
            &outer_sh,
            format!(
                "printf '%s|%s' \"${{TMUX-unset}}\" \"${{TMUX_PANE-unset}}\" > '{}'\n\
                 tmux -L {sock} -f /dev/null new-session -d \"sh '{}'; sleep 30\"\n\
                 tmux -L {sock} wait-for done\n",
                outer.display(),
                inner_sh.display()
            ),
        )
        .unwrap();

        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg(outer_sh.to_str().unwrap());
        cmd.env("TMUX", OUTER_TMUX);
        cmd.env("TMUX_PANE", "%99");
        apply_common(&mut cmd, Some(dir.path().display().to_string()), false);
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let deadline = Instant::now() + Duration::from_secs(15);
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                panic!("pane shell never finished");
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        drop(_server);
        assert!(status.success(), "{status:?}");

        assert_eq!(std::fs::read_to_string(&outer).unwrap(), "unset|unset");
        let got = std::fs::read_to_string(&inner).unwrap();
        let (tmux, pane) = got.split_once('|').unwrap();
        assert!(tmux.contains(&sock), "inner TMUX {tmux:?}");
        assert!(
            pane.starts_with('%') && pane != "%99",
            "inner TMUX_PANE {pane:?}"
        );
    }

    const SCRIPTS: [(&str, &str); 7] = [
        ("zshenv", include_str!("scripts/zshenv.zsh")),
        ("zprofile", include_str!("scripts/zprofile.zsh")),
        ("zlogin", include_str!("scripts/zlogin.zsh")),
        ("zshrc", include_str!("scripts/zshrc.zsh")),
        ("bashrc", include_str!("scripts/bashrc.bash")),
        ("init.fish", include_str!("scripts/init.fish")),
        ("profile.ps1", include_str!("scripts/profile.ps1")),
    ];

    #[test]
    fn every_spawned_shell_is_marked_under_hylla_names() {
        let mut cmd = CommandBuilder::new("/bin/sh");
        apply_common(&mut cmd, None, true);
        let set: Vec<(String, String)> = cmd
            .iter_extra_env_as_str()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        assert!(
            set.contains(&("HYLLA_TERMINAL".into(), "1".into())),
            "{set:?}"
        );
        assert!(
            set.contains(&("HYLLA_BLOCKS".into(), "1".into())),
            "{set:?}"
        );
        let fork = forked_name();
        assert!(
            set.iter().all(|(k, _)| !k.to_lowercase().contains(&fork)),
            "{set:?}"
        );
    }

    /// The older build's name, taken from the one legacy constant that holds it.
    fn forked_name() -> String {
        FORKED_FISH_CONF_FILE
            .trim_end_matches(".fish")
            .to_lowercase()
    }

    #[test]
    fn no_injected_name_or_path_carries_the_fork() {
        let fork = forked_name();
        for name in [
            TERMINAL_ENV,
            BLOCKS_ENV,
            USER_ZDOTDIR_ENV,
            CACHE_DIR,
            FISH_CONF_FILE,
            FISH_REINSTALL_PROMPT,
        ] {
            assert!(!name.to_lowercase().contains(&fork), "{name}");
        }
        for (file, body) in SCRIPTS {
            assert!(!body.to_lowercase().contains(&fork), "{file}");
        }
    }

    /// The scripts read the names Rust sets; a rename on one side only would
    /// leave every integration silently off.
    #[test]
    fn the_scripts_read_the_names_rust_sets() {
        let find = |file: &str| SCRIPTS.iter().find(|(f, _)| *f == file).unwrap().1;
        // Whole identifier only: a prefix of a longer name is a different variable.
        let names = |body: &str, name: &str| {
            body.match_indices(name).any(|(i, _)| {
                !body[i + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        };
        assert!(find("init.fish").contains(&format!("set -q {TERMINAL_ENV}\n")));
        assert!(find("init.fish").contains("function __hylla_install_prompt"));
        for file in ["zshrc", "bashrc", "init.fish"] {
            assert!(names(find(file), BLOCKS_ENV), "{file}");
        }
        assert!(find("profile.ps1").contains(&format!("$env:{BLOCKS_ENV}")));
        for file in ["zshenv", "zprofile", "zlogin", "zshrc"] {
            assert!(
                find(file).contains(&format!("${{{USER_ZDOTDIR_ENV}:-$HOME}}")),
                "{file}"
            );
        }
    }

    #[test]
    fn retires_only_the_forked_fish_init() {
        let dir = tempfile::TempDir::new().unwrap();
        let forked = dir.path().join(FORKED_FISH_CONF_FILE);

        retire_forked_fish_init(dir.path()).unwrap();

        std::fs::write(
            &forked,
            format!("# my own {FORKED_FISH_CONF_FILE}\nset -g x 1\n"),
        )
        .unwrap();
        retire_forked_fish_init(dir.path()).unwrap();
        assert!(forked.exists(), "a user's file of the same name is kept");

        std::fs::write(
            &forked,
            format!("{}set -g x 1\r\n", FORKED_FISH_HEADER.replace('\n', "\r\n")),
        )
        .unwrap();
        retire_forked_fish_init(dir.path()).unwrap();
        assert!(!forked.exists(), "the forked init is ours to remove");
    }
}
