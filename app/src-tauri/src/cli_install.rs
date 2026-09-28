//! "Install hylla command": the desktop app carries the CLI (DL-403 item 3), and this links the
//! app's own binary onto PATH as `hylla`. Under that name `main` runs the CLI, so a terminal user
//! needs no second install and an app-only user needs nothing at all.
//!
//! A symlink, never a copy, so the command is always the app the user has, with nothing to keep in
//! step. It goes in `~/.local/bin`, which needs no admin rights. Whether a terminal finds it there
//! is read from a shell started the way a terminal starts one, because a GUI app's PATH is not the
//! terminal's.
//!
//! Only a link this function can prove harmless to replace is ever replaced: a missing one, one
//! whose target is gone, or one into another Hylla app, such as Hylla Dev beside Hylla (DL-409
//! item 4). Anything else at that path is someone's and is refused, named.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use hylla_cli::host::COMMAND_NAME;

/// The link's directory under the home dir.
const LINK_DIR: &str = ".local/bin";

/// Every desktop Hylla build's bundle identifier is this or sits under it: the release app, Hylla
/// Dev and each lane's test app. A link into any of them is Hylla's own to replace.
const HYLLA_BUNDLE_ID: &str = "app.hylla";

/// What sits at the link path today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// A link to this app.
    Installed,
    /// Nothing there.
    Missing,
    /// A link whose target no longer exists; install replaces it.
    Stale,
    /// A link into another Hylla app; install points it at this one.
    OtherHylla,
    /// Something that is not ours; install refuses it.
    Foreign,
}

/// What the About page shows. Paths are `~`-shortened for reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    pub state: LinkState,
    pub link: String,
    pub link_dir: String,
    /// Where a stale, foreign or other Hylla link points.
    pub points_at: Option<String>,
    /// Whether a terminal's PATH could be read at all.
    pub path_checked: bool,
    /// A terminal's PATH holds `link_dir`.
    pub on_path: bool,
    /// The `hylla` a terminal runs first, when that is not this link.
    pub shadowed_by: Option<String>,
    /// The file to add `path_line` to, for the user's shell.
    pub profile: String,
    pub path_line: String,
}

#[derive(Debug)]
pub enum InstallError {
    /// No home directory to install under.
    NoHome,
    /// macOS runs a quarantined app from a random read-only copy; a link to it breaks at once.
    Translocated,
    /// Something that is not ours already sits at the link path.
    Foreign {
        link: String,
        points_at: Option<String>,
    },
    Io {
        link: String,
        source: io::Error,
    },
    /// The write reported success but the link does not resolve to this app.
    NotVerified {
        link: String,
    },
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHome => write!(f, "Could not find your home folder."),
            Self::Translocated => write!(
                f,
                "Move Hylla to your Applications folder, open it from there, then try again."
            ),
            Self::Foreign {
                link,
                points_at: Some(target),
            } => write!(
                f,
                "{link} already points to {target}. Remove it, then try again."
            ),
            Self::Foreign {
                link,
                points_at: None,
            } => write!(
                f,
                "{link} already exists and is not from Hylla. Remove it, then try again."
            ),
            Self::Io { link, source } => write!(f, "Could not create {link}: {source}"),
            Self::NotVerified { link } => write!(
                f,
                "Made {link}, but it does not open this app. Remove it, then try again."
            ),
        }
    }
}

/// `path` with the home dir written as `~`.
fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn is_hylla_bundle_id(id: &str) -> bool {
    id.strip_prefix(HYLLA_BUNDLE_ID)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// The bundle identifier of the app at `bundle`, as the OS reads it from the app's Info.plist.
#[cfg(target_os = "macos")]
fn bundle_id(bundle: &Path) -> Option<String> {
    use objc2_foundation::{NSBundle, NSString};
    let path = NSString::from_str(bundle.to_str()?);
    objc2::rc::autoreleasepool(|_| {
        let id = NSBundle::bundleWithPath(&path)?.bundleIdentifier()?;
        Some(id.to_string())
    })
}

/// Only macOS installs the command, so only a macOS app bundle can be another Hylla.
#[cfg(not(target_os = "macos"))]
fn bundle_id(_bundle: &Path) -> Option<String> {
    None
}

/// Whether the file a link resolves to lives inside a Hylla app.
fn inside_hylla_app(link: &Path) -> bool {
    let Ok(target) = link.canonicalize() else {
        return false;
    };
    target
        .ancestors()
        .filter(|a| a.extension().is_some_and(|e| e == "app"))
        .filter_map(bundle_id)
        .any(|id| is_hylla_bundle_id(&id))
}

/// What is at `link` now, and where it points when that matters.
pub fn inspect(link: &Path, exe: &Path) -> io::Result<(LinkState, Option<PathBuf>)> {
    let meta = match std::fs::symlink_metadata(link) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((LinkState::Missing, None)),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_symlink() {
        return Ok((LinkState::Foreign, None));
    }
    let target = std::fs::read_link(link)?;
    if same_file(link, exe) {
        return Ok((LinkState::Installed, None));
    }
    // `exists` follows the link, so false here means its target is gone.
    if !link.exists() {
        return Ok((LinkState::Stale, Some(target)));
    }
    if inside_hylla_app(link) {
        return Ok((LinkState::OtherHylla, Some(target)));
    }
    Ok((LinkState::Foreign, Some(target)))
}

/// Links `exe` at `link`. Idempotent: an existing link to `exe` is left as it is. A link into
/// another Hylla app is swapped for this one; anything else is refused.
pub fn install_at(link: &Path, exe: &Path, home: &Path) -> Result<(), InstallError> {
    if exe
        .components()
        .any(|c| c.as_os_str() == "AppTranslocation")
    {
        return Err(InstallError::Translocated);
    }
    let shown = tilde(link, home);
    let io_err = |source| InstallError::Io {
        link: shown.clone(),
        source,
    };
    let (state, points_at) = inspect(link, exe).map_err(io_err)?;
    match state {
        LinkState::Installed => return Ok(()),
        LinkState::Foreign => {
            return Err(InstallError::Foreign {
                link: shown,
                points_at: points_at.map(|p| tilde(&p, home)),
            })
        }
        LinkState::Missing | LinkState::Stale | LinkState::OtherHylla => {}
    }
    let dir = link.parent().ok_or_else(|| InstallError::NotVerified {
        link: shown.clone(),
    })?;
    std::fs::create_dir_all(dir).map_err(io_err)?;
    // Made beside the link and renamed over it, so a stale link is swapped in one step and a
    // failure leaves the old state rather than no link at all.
    let staged = dir.join(format!(".{COMMAND_NAME}.install-{}", std::process::id()));
    let _ = std::fs::remove_file(&staged); // WHY: a crashed earlier attempt may have left it.
    symlink(exe, &staged).map_err(io_err)?;
    if let Err(e) = std::fs::rename(&staged, link) {
        let _ = std::fs::remove_file(&staged); // WHY: the rename error is the one to report.
        return Err(io_err(e));
    }
    match inspect(link, exe).map_err(io_err)? {
        (LinkState::Installed, _) => Ok(()),
        _ => Err(InstallError::NotVerified { link: shown }),
    }
}

#[cfg(unix)]
fn symlink(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(not(unix))]
fn symlink(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the hylla command is macOS-only for now",
    ))
}

/// Whether `dir` is on `path`, and which `hylla` a shell with that PATH runs first when it is not
/// `link`.
pub fn path_report(path: &str, dir: &Path, link: &Path) -> (bool, Option<PathBuf>) {
    let on_path = std::env::split_paths(path).any(|p| p == dir || same_file(&p, dir));
    let first = which::which_in(COMMAND_NAME, Some(path), "/").ok();
    let shadowed = first.filter(|f| f != link && !same_file(f, link));
    (on_path, shadowed)
}

/// The startup file to name for this kind of shell, and the line that puts `~/.local/bin` on its
/// PATH. The check finds the line in either zsh file; the login file is named because a terminal
/// reads it once, before the rc file, and every shell started from that terminal inherits its PATH.
pub fn profile_for(shell: Option<&str>) -> (&'static str, &'static str) {
    let name = shell
        .and_then(|s| Path::new(s).file_name())
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    match name {
        "fish" => ("~/.config/fish/config.fish", "fish_add_path ~/.local/bin"),
        "bash" => ("~/.bash_profile", r#"export PATH="$HOME/.local/bin:$PATH""#),
        _ => ("~/.zprofile", r#"export PATH="$HOME/.local/bin:$PATH""#),
    }
}

/// Printed around the environment, each between NULs. Neither can be a variable, which holds an
/// `=`, so what the user's startup files print before or after is never read as one.
#[cfg(unix)]
const ENV_BEGIN: &[u8] = b"\0HYLLA-ENV-BEGIN\0";
#[cfg(unix)]
const ENV_END: &[u8] = b"\0HYLLA-ENV-END\0";

/// `shell`, started the way a macOS terminal starts it and told to print its environment.
#[cfg(unix)]
fn terminal_shell(shell: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(shell);
    // Interactive AND login, as Terminal, iTerm2 and Ghostty start it: zsh then reads
    // `~/.zprofile` and `~/.zshrc`, bash `~/.bash_profile`. A login shell that is not interactive
    // skips `~/.zshrc`, where most zsh users set PATH, and reports a PATH no terminal has.
    cmd.args([
        "-i",
        "-l",
        "-c",
        "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; /usr/bin/env -0; \
         /usr/bin/printf '\\000%s\\000' HYLLA-ENV-END",
    ]);
    cmd
}

/// The environment `cmd` prints between the markers.
#[cfg(unix)]
fn read_terminal_env(cmd: &mut std::process::Command) -> Option<HashMap<String, String>> {
    use crate::modules::lsp::env::{capture_stdout, parse_env0};
    let out = capture_stdout(cmd, Some(ENV_END))?;
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let start = find(&out, ENV_BEGIN)? + ENV_BEGIN.len();
    let len = find(&out[start..], ENV_END)?;
    parse_env0(&out[start..start + len])
}

/// The environment a new terminal window has: its PATH, and the shell it runs.
#[cfg(unix)]
fn terminal_env() -> Option<HashMap<String, String>> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    read_terminal_env(&mut terminal_shell(&shell))
}

/// The page's view of `link`, given a terminal's environment when it could be read.
pub fn status_at(
    link: &Path,
    exe: &Path,
    home: &Path,
    shell_env: Option<&HashMap<String, String>>,
) -> Result<CliStatus, InstallError> {
    let shown = tilde(link, home);
    let (state, points_at) = inspect(link, exe).map_err(|source| InstallError::Io {
        link: shown.clone(),
        source,
    })?;
    let dir = link.parent().unwrap_or(home);
    let path = shell_env.and_then(|env| env.get("PATH"));
    let (on_path, shadowed_by) = match path {
        Some(p) => path_report(p, dir, link),
        None => (false, None),
    };
    let (profile, path_line) =
        profile_for(shell_env.and_then(|e| e.get("SHELL")).map(String::as_str));
    Ok(CliStatus {
        state,
        link: shown,
        link_dir: tilde(dir, home),
        points_at: points_at.map(|p| tilde(&p, home)),
        path_checked: path.is_some(),
        on_path,
        shadowed_by: shadowed_by.map(|p| tilde(&p, home)),
        profile: profile.to_owned(),
        path_line: path_line.to_owned(),
    })
}

struct Host {
    home: PathBuf,
    exe: PathBuf,
}

impl Host {
    fn current() -> Result<Self, String> {
        let home = dirs::home_dir().ok_or_else(|| InstallError::NoHome.to_string())?;
        let exe = std::env::current_exe()
            .and_then(|p| p.canonicalize())
            .map_err(|e| format!("Could not find this app's own program: {e}"))?;
        Ok(Self { home, exe })
    }

    fn link(&self) -> PathBuf {
        self.home.join(LINK_DIR).join(COMMAND_NAME)
    }

    fn status(&self) -> Result<CliStatus, String> {
        #[cfg(unix)]
        let env = terminal_env();
        #[cfg(not(unix))]
        let env: Option<HashMap<String, String>> = None;
        status_at(&self.link(), &self.exe, &self.home, env.as_ref()).map_err(|e| e.to_string())
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("The check stopped unexpectedly: {e}"))?
}

/// Where the `hylla` command stands. Reads a terminal's PATH afresh on every call.
#[tauri::command]
pub async fn hylla_cli_status() -> Result<CliStatus, String> {
    blocking(|| Host::current()?.status()).await
}

/// Installs the `hylla` command, then reports where it stands.
#[tauri::command]
pub async fn hylla_cli_install() -> Result<CliStatus, String> {
    blocking(|| {
        let host = Host::current()?;
        install_at(&host.link(), &host.exe, &host.home).map_err(|e| e.to_string())?;
        host.status()
    })
    .await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct Sandbox {
        _dir: tempfile::TempDir,
        home: PathBuf,
        exe: PathBuf,
        link: PathBuf,
    }

    /// A home dir and an executable standing in for the app binary.
    fn sandbox() -> Sandbox {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        let app = root.join("Hylla.app/Contents/MacOS");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        let exe = app.join("Hylla");
        std::fs::write(&exe, b"app").unwrap();
        let link = home.join(LINK_DIR).join(COMMAND_NAME);
        Sandbox {
            _dir: dir,
            home,
            exe,
            link,
        }
    }

    #[test]
    fn install_links_the_app_and_a_second_install_changes_nothing() {
        let b = sandbox();
        assert_eq!(inspect(&b.link, &b.exe).unwrap().0, LinkState::Missing);
        install_at(&b.link, &b.exe, &b.home).unwrap();
        assert_eq!(std::fs::read_link(&b.link).unwrap(), b.exe);
        assert_eq!(inspect(&b.link, &b.exe).unwrap().0, LinkState::Installed);

        let before = std::fs::symlink_metadata(&b.link)
            .unwrap()
            .modified()
            .unwrap();
        install_at(&b.link, &b.exe, &b.home).unwrap();
        let after = std::fs::symlink_metadata(&b.link)
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(before, after, "an installed link was rewritten");
        assert_eq!(std::fs::read_link(&b.link).unwrap(), b.exe);
    }

    #[test]
    fn a_link_whose_target_is_gone_is_replaced() {
        let b = sandbox();
        std::fs::create_dir_all(b.link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(b.home.join("Old.app/Contents/MacOS/Hylla"), &b.link).unwrap();
        assert_eq!(inspect(&b.link, &b.exe).unwrap().0, LinkState::Stale);
        install_at(&b.link, &b.exe, &b.home).unwrap();
        assert_eq!(std::fs::read_link(&b.link).unwrap(), b.exe);
        let leftovers: Vec<_> = std::fs::read_dir(b.link.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers, [COMMAND_NAME], "a staged link was left behind");
    }

    #[test]
    fn a_file_that_is_not_ours_is_refused_and_left_untouched() {
        let b = sandbox();
        std::fs::create_dir_all(b.link.parent().unwrap()).unwrap();
        std::fs::write(&b.link, b"someone else's hylla").unwrap();
        let err = install_at(&b.link, &b.exe, &b.home).unwrap_err();
        assert!(
            matches!(
                &err,
                InstallError::Foreign {
                    points_at: None,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("~/.local/bin/hylla"), "{err}");
        assert_eq!(std::fs::read(&b.link).unwrap(), b"someone else's hylla");
    }

    #[test]
    fn a_link_to_another_live_program_is_refused_naming_it() {
        let b = sandbox();
        let other = b.home.join(".cargo/bin/hylla");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, b"cargo hylla").unwrap();
        std::fs::create_dir_all(b.link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, &b.link).unwrap();
        let err = install_at(&b.link, &b.exe, &b.home).unwrap_err();
        assert!(err.to_string().contains("~/.cargo/bin/hylla"), "{err}");
        assert_eq!(std::fs::read_link(&b.link).unwrap(), other);
    }

    /// An app bundle at `dir/<name>.app` whose Info.plist names `id`, and the binary inside it.
    #[cfg(target_os = "macos")]
    fn app_bundle(dir: &Path, name: &str, id: &str) -> PathBuf {
        let contents = dir.join(format!("{name}.app/Contents"));
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::write(
            contents.join("Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                 <plist version=\"1.0\"><dict>\
                 <key>CFBundleIdentifier</key><string>{id}</string>\
                 <key>CFBundleExecutable</key><string>{name}</string>\
                 </dict></plist>\n"
            ),
        )
        .unwrap();
        let exe = contents.join("MacOS").join(name);
        std::fs::write(&exe, b"another app").unwrap();
        exe
    }

    #[cfg(target_os = "macos")]
    fn link_to(b: &Sandbox, target: &Path) {
        std::fs::create_dir_all(b.link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, &b.link).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_link_into_another_hylla_app_is_pointed_at_this_one() {
        let b = sandbox();
        let dev = app_bundle(&b.home.join("Applications"), "Hylla Dev", "app.hylla.dev");
        link_to(&b, &dev);
        let (state, points_at) = inspect(&b.link, &b.exe).unwrap();
        assert_eq!(state, LinkState::OtherHylla);
        assert_eq!(points_at.as_deref(), Some(dev.as_path()));
        install_at(&b.link, &b.exe, &b.home).unwrap();
        assert_eq!(std::fs::read_link(&b.link).unwrap(), b.exe);
        assert_eq!(std::fs::read(&dev).unwrap(), b"another app");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_link_into_an_app_that_is_not_hylla_is_refused() {
        for id in [
            "com.example.tool",
            "app.hyllax",
            "app.hylla-fork",
            "io.hylla.mobile",
        ] {
            let b = sandbox();
            let other = app_bundle(&b.home.join("Applications"), "Tool", id);
            link_to(&b, &other);
            assert_eq!(
                inspect(&b.link, &b.exe).unwrap().0,
                LinkState::Foreign,
                "{id}"
            );
            let err = install_at(&b.link, &b.exe, &b.home).unwrap_err();
            assert!(matches!(err, InstallError::Foreign { .. }), "{id}: {err:?}");
            assert_eq!(std::fs::read_link(&b.link).unwrap(), other, "{id}");
        }
    }

    /// The release, dev and lane test builds all carry an identifier under `HYLLA_BUNDLE_ID`, so a
    /// link from one of them is recognised by any other.
    #[test]
    fn every_desktop_build_identifier_is_a_hylla_one() {
        for conf in ["tauri.conf.json", "tauri.dev.conf.json"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(conf);
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let id = v["identifier"].as_str().unwrap();
            assert!(is_hylla_bundle_id(id), "{conf}: {id}");
        }
        // `lanes.py app <job>` builds `app.hylla.test.<job>`.
        assert!(is_hylla_bundle_id("app.hylla.test.aboutcli"));
        for other in ["app.hyllax", "app.hylla-fork", "io.hylla.mobile", "app"] {
            assert!(!is_hylla_bundle_id(other), "{other}");
        }
    }

    #[test]
    fn a_translocated_app_is_refused_before_anything_is_written() {
        let b = sandbox();
        let exe = PathBuf::from(
            "/private/var/folders/x/AppTranslocation/ABC/d/Hylla.app/Contents/MacOS/Hylla",
        );
        let err = install_at(&b.link, &exe, &b.home).unwrap_err();
        assert!(matches!(err, InstallError::Translocated), "{err:?}");
        assert!(!b.link.parent().unwrap().exists());
    }

    #[test]
    fn the_path_report_sees_the_dir_and_a_hylla_that_runs_first() {
        let b = sandbox();
        install_at(&b.link, &b.exe, &b.home).unwrap();
        let dir = b.link.parent().unwrap();
        let other = b.home.join("cargo-bin");
        std::fs::create_dir_all(&other).unwrap();
        let theirs = other.join(COMMAND_NAME);
        std::fs::write(&theirs, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&theirs, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        std::fs::set_permissions(&b.exe, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();

        let ours_first = format!("{}:{}:/usr/bin", dir.display(), other.display());
        assert_eq!(path_report(&ours_first, dir, &b.link), (true, None));

        let theirs_first = format!("{}:{}:/usr/bin", other.display(), dir.display());
        assert_eq!(
            path_report(&theirs_first, dir, &b.link),
            (true, Some(theirs.clone()))
        );

        assert_eq!(path_report("/usr/bin:/bin", dir, &b.link), (false, None));
    }

    /// PATH may name the link's dir another way: through a symlinked alias or with `..`. The
    /// `hylla` found there is this link, not another program running first.
    #[test]
    fn the_link_reached_through_another_spelling_of_its_dir_is_not_a_shadow() {
        let b = sandbox();
        install_at(&b.link, &b.exe, &b.home).unwrap();
        std::fs::set_permissions(&b.exe, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let dir = b.link.parent().unwrap();
        let alias = b.home.join("bin-alias");
        std::os::unix::fs::symlink(dir, &alias).unwrap();
        let dotted = b.home.join(".local/../.local/bin");
        for spelling in [alias, dotted] {
            let path = format!("{}:/usr/bin", spelling.display());
            assert_eq!(
                path_report(&path, dir, &b.link),
                (true, None),
                "{}",
                spelling.display()
            );
        }
    }

    #[test]
    fn the_status_says_what_to_add_when_the_dir_is_not_on_path() {
        let b = sandbox();
        let env = HashMap::from([
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            ("SHELL".to_owned(), "/bin/zsh".to_owned()),
        ]);
        let s = status_at(&b.link, &b.exe, &b.home, Some(&env)).unwrap();
        assert_eq!(s.state, LinkState::Missing);
        assert_eq!(s.link, "~/.local/bin/hylla");
        assert_eq!(s.link_dir, "~/.local/bin");
        assert!(s.path_checked && !s.on_path);
        assert_eq!(s.profile, "~/.zprofile");
        assert!(s.path_line.contains(".local/bin"), "{}", s.path_line);

        let unread = status_at(&b.link, &b.exe, &b.home, None).unwrap();
        assert!(!unread.path_checked && !unread.on_path);
    }

    /// A new terminal's environment, for a sandbox whose home is `home`, with nothing else from
    /// this process's environment, so the developer's own startup files never take part.
    #[cfg(target_os = "macos")]
    fn sandboxed_terminal_env(home: &Path) -> Option<HashMap<String, String>> {
        let mut cmd = terminal_shell("/bin/zsh");
        cmd.env_clear()
            .env("HOME", home)
            .env("PATH", "/usr/bin:/bin")
            .env("SHELL", "/bin/zsh");
        read_terminal_env(&mut cmd)
    }

    #[cfg(target_os = "macos")]
    const PATH_LINE: &str = "export PATH=\"$HOME/.local/bin:$PATH\"\n";

    /// Most zsh users set PATH in `~/.zshrc`, which only an interactive shell reads; a macOS
    /// terminal opens an interactive login shell, so a line in either file is on its PATH.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_path_line_in_zshrc_or_zprofile_alone_is_found() {
        for file in [".zshrc", ".zprofile"] {
            let b = sandbox();
            install_at(&b.link, &b.exe, &b.home).unwrap();
            std::fs::write(b.home.join(file), PATH_LINE).unwrap();
            let env = sandboxed_terminal_env(&b.home).expect(file);
            let s = status_at(&b.link, &b.exe, &b.home, Some(&env)).unwrap();
            assert!(s.path_checked, "{file}");
            assert!(s.on_path, "{file}: PATH = {:?}", env.get("PATH"));
        }

        let b = sandbox();
        install_at(&b.link, &b.exe, &b.home).unwrap();
        let env = sandboxed_terminal_env(&b.home).unwrap();
        let s = status_at(&b.link, &b.exe, &b.home, Some(&env)).unwrap();
        assert!(s.path_checked && !s.on_path, "PATH = {:?}", env.get("PATH"));
    }

    /// Startup files print greetings and banners, and start jobs that outlive the shell holding
    /// its output open. Neither is the environment, and neither may stall the check.
    #[cfg(target_os = "macos")]
    #[test]
    fn startup_file_output_and_background_jobs_do_not_reach_the_result() {
        let b = sandbox();
        install_at(&b.link, &b.exe, &b.home).unwrap();
        std::fs::write(
            b.home.join(".zshrc"),
            format!("echo hello\nprintf 'FAKE=1\\0'\n{PATH_LINE}sleep 30 &!\n"),
        )
        .unwrap();
        std::fs::write(b.home.join(".zlogout"), "printf 'LATE=1\\0'\n").unwrap();
        // The job outlives the capture timeout, so waiting for the pipe to close yields nothing.
        let env = sandboxed_terminal_env(&b.home).expect("the check waited on a background job");
        assert!(!env.contains_key("FAKE") && !env.contains_key("LATE"));
        assert!(env.keys().all(|k| !k.contains("hello")), "{env:?}");
        let s = status_at(&b.link, &b.exe, &b.home, Some(&env)).unwrap();
        assert!(s.on_path, "PATH = {:?}", env.get("PATH"));
    }

    #[cfg(unix)]
    #[test]
    fn output_without_both_markers_is_not_an_environment() {
        let mut no_end = std::process::Command::new("/bin/sh");
        no_end.args([
            "-c",
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; /usr/bin/env -0",
        ]);
        assert_eq!(read_terminal_env(&mut no_end), None);
        let mut bare = std::process::Command::new("/bin/sh");
        bare.args(["-c", "/usr/bin/env -0"]);
        assert_eq!(read_terminal_env(&mut bare), None);
    }

    #[test]
    fn each_shell_gets_the_startup_file_to_name() {
        assert_eq!(profile_for(Some("/bin/zsh")).0, "~/.zprofile");
        assert_eq!(
            profile_for(Some("/opt/homebrew/bin/bash")).0,
            "~/.bash_profile"
        );
        assert_eq!(
            profile_for(Some("/opt/homebrew/bin/fish")),
            ("~/.config/fish/config.fish", "fish_add_path ~/.local/bin")
        );
        assert_eq!(profile_for(None).0, "~/.zprofile");
    }
}
