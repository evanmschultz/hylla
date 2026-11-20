//! The production [`FactsReader`]: what the submit check and the dispatch recheck need, read with
//! plain file reads from the main checkout's git metadata and from the request's checkout. It
//! starts no process, so the service may call it under its lock just before a run takes a slot.
//!
//! Worktrees: each folder under the main checkout's `.git/worktrees` names one worktree in its
//! `gitdir` file (the path of that worktree's `.git` file, relative to the folder when not
//! absolute). A worktree counts only when its own `.git` file points back at that same folder, so
//! a stale entry, a removed worktree or a copied `.git` file names none. The main checkout counts
//! too, as `git worktree list` names it.
//!
//! Jobs and build folder: cargo run in a checkout reads its `.cargo/config.toml`, and the tracked
//! one includes `../.hylla/cargo-build.toml` (relative to `.cargo`), which the worktree hook writes
//! with `[build] target-dir` and `jobs`. Cargo ranks the including file's own keys over an
//! included file's and a later include over an earlier one, and reads `.cargo/config` instead when
//! it exists. So the cap and the folder are taken from `.hylla/cargo-build.toml` only when the
//! chain is exactly that: no `.cargo/config`, a `.cargo/config.toml` that includes that one file
//! and nothing else and sets neither `build.jobs` nor `build.target-dir` itself, and an included
//! file that holds only those two keys. The checkout's config may hold only `include`, `[build]`
//! and the one reviewed alias `xtask`: an `[env]` table could hand `CARGO_BUILD_JOBS` to every
//! cargo an `xtask` run starts, and an alias for `clippy`, `nextest` or `xtask`, which are no
//! cargo built-ins, could replace the admitted subcommand with one that sets its own jobs.
//!
//! Config files in the folders above the checkout and in cargo's home (`$HOME/.cargo`, with
//! `HOME` from the service's env, which the child keeps and `CARGO_HOME` is not passed) rank below
//! the checkout's own, so neither key can come from them; but cargo merges their aliases and
//! `[env]` too. Each such file that exists is read, and one that aliases an admitted subcommand,
//! sets `CARGO_BUILD_JOBS` in `[env]` or includes a file the reader does not follow proves no
//! cap.
//!
//! Rustup picks the cargo that runs from a toolchain file in the checkout, when the configured
//! cargo is its proxy. So the checkout's `rust-toolchain` and `rust-toolchain.toml` must match the
//! main checkout's byte for byte, either present in both or absent in both.
//!
//! Any other shape, or a file that cannot be read or parsed, proves no cap, and the reason says
//! which.
//!
//! A checkout holding `.hylla/gate-checkout` is the gate's, which takes every core and is never a
//! queue job. Anything at that path marks it, and a path that cannot be read marks it too.
//!
//! Nothing reachable from a live socket builds this reader: `heavy serve` refuses before any
//! service exists, so only tests construct it.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::config::Config;
use super::request::{Facts, JOBS_ENV, JobsCap, Request, toml_jobs};
use super::service::FactsReader;

/// The gate checkout's marker, relative to a checkout. The binary's `gate_checkout::MARKER` names
/// the same file; this library cannot reach the binary's modules.
pub const GATE_CHECKOUT: &str = ".hylla/gate-checkout";
/// The config file cargo reads in a checkout, relative to it.
const CARGO_CONFIG: &str = ".cargo/config.toml";
/// The older name cargo reads in place of [`CARGO_CONFIG`] when it exists.
const CARGO_CONFIG_LEGACY: &str = ".cargo/config";
/// The one include [`CARGO_CONFIG`] may make, as it writes it, relative to its own folder.
const BUILD_INCLUDE: &str = "../.hylla/cargo-build.toml";
/// The included file, relative to the checkout.
const CARGO_BUILD: &str = ".hylla/cargo-build.toml";
/// The top-level keys [`CARGO_CONFIG`] may hold.
const CHECKOUT_KEYS: [&str; 3] = ["include", "alias", "build"];
/// The one alias [`CARGO_CONFIG`] may define, as the repository tracks it.
const REVIEWED_ALIAS: (&str, &str) = ("xtask", "run --quiet --package xtask --");
/// The subcommands the allow-list admits that are no cargo built-ins, so an alias can replace them.
const ALIASABLE: [&str; 3] = ["clippy", "nextest", "xtask"];
/// The files rustup reads to pick a toolchain, relative to a checkout.
const TOOLCHAIN_FILES: [&str; 2] = ["rust-toolchain", "rust-toolchain.toml"];

/// Reads [`Facts`] from the main checkout at `main` and the request's checkout.
#[derive(Debug, Clone)]
pub struct GitFactsReader {
    main: PathBuf,
    env: Option<Vec<(String, String)>>,
}

impl GitFactsReader {
    /// A reader for the main checkout at `main`, taking the service's environment from this
    /// process at each read.
    pub fn new(main: impl Into<PathBuf>) -> Self {
        Self {
            main: main.into(),
            env: None,
        }
    }

    /// Takes `env` as the service's environment, so a test does not depend on its own.
    pub fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.env = Some(env);
        self
    }

    fn service_env(&self) -> Vec<(String, String)> {
        match &self.env {
            Some(env) => env.clone(),
            None => std::env::vars_os()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.to_string_lossy().into_owned(),
                    )
                })
                .collect(),
        }
    }
}

impl FactsReader for GitFactsReader {
    fn read(&self, _config: &Config, request: &Request) -> Facts {
        let service_env = self.service_env();
        let mut unreadable = Vec::new();
        let main_checkout = match self.main.canonicalize() {
            Ok(main) => main,
            Err(e) => {
                unreadable.push(format!(
                    "the main checkout {} cannot be resolved ({e})",
                    self.main.display()
                ));
                self.main.clone()
            }
        };
        let worktrees = worktrees(&main_checkout).unwrap_or_else(|why| {
            unreadable.push(why);
            Vec::new()
        });
        let checkout = request.checkout.canonicalize().ok();
        let (gate_marked, build_folder, build_folder_is_dir, config_jobs) = match &checkout {
            None => (
                false,
                None,
                false,
                Err("the checkout does not resolve".to_string()),
            ),
            Some(root) => {
                let gate_marked = gate_mark(root).unwrap_or_else(|why| {
                    unreadable.push(why);
                    true
                });
                let chain = build_table(root).and_then(|(from, build)| {
                    let folder = target_dir(root, &from, &build)?;
                    Ok((folder, from, build))
                });
                match chain {
                    // No folder is proven, so the reason goes where the check reports it.
                    Err(why) => (gate_marked, None, false, Err(why)),
                    Ok((folder, from, build)) => {
                        let (folder, is_dir) = folder_state(folder, &mut unreadable);
                        let jobs = jobs_cap(from, &build).and_then(|cap| {
                            check_outer_configs(root, &service_env)?;
                            check_toolchain(&main_checkout, root)?;
                            Ok(cap)
                        });
                        (gate_marked, Some(folder), is_dir, jobs)
                    }
                }
            }
        };
        Facts {
            main_checkout,
            checkout,
            worktrees,
            gate_marked,
            build_folder,
            build_folder_is_dir,
            config_jobs,
            unreadable,
            service_env,
        }
    }
}

/// The main checkout and every worktree its git metadata names and that names it back,
/// canonical and sorted.
fn worktrees(main: &Path) -> Result<Vec<PathBuf>, String> {
    let git = main.join(".git");
    match fs::symlink_metadata(&git) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return Err(format!(
                "{} is not a folder, so {} is no main checkout",
                git.display(),
                main.display()
            ));
        }
        Err(e) => return Err(format!("{} cannot be read ({e})", git.display())),
    }
    let mut found = vec![main.to_path_buf()];
    let admin_root = git.join("worktrees");
    let entries = match fs::read_dir(&admin_root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(format!("{} cannot be read ({e})", admin_root.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|e| format!("{} cannot be read ({e})", admin_root.display()))?;
        let admin = entry.path();
        let kind = entry
            .file_type()
            .map_err(|e| format!("{} cannot be read ({e})", admin.display()))?;
        if !kind.is_dir() {
            continue;
        }
        if let Some(tree) = worktree_of(&admin)? {
            found.push(tree);
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// The worktree the admin folder `admin` names, canonical, when that worktree's `.git` file names
/// `admin` back. A worktree that is gone, or whose `.git` file is missing or points elsewhere, is
/// none; an admin folder whose `gitdir` cannot be read is an error.
fn worktree_of(admin: &Path) -> Result<Option<PathBuf>, String> {
    let gitdir_file = admin.join("gitdir");
    let text = match fs::read_to_string(&gitdir_file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} cannot be read ({e})", gitdir_file.display())),
    };
    let dot_git = resolve(admin, text.trim_end_matches(['\n', '\r']));
    let Some(tree) = dot_git.parent() else {
        return Ok(None);
    };
    let Ok(tree) = tree.canonicalize() else {
        return Ok(None);
    };
    let Ok(back) = fs::read_to_string(tree.join(".git")) else {
        return Ok(None);
    };
    let Some(pointer) = back.trim_end_matches(['\n', '\r']).strip_prefix("gitdir: ") else {
        return Ok(None);
    };
    let same = match (resolve(&tree, pointer).canonicalize(), admin.canonicalize()) {
        (Ok(pointed), Ok(admin)) => pointed == admin,
        _ => false,
    };
    Ok(same.then_some(tree))
}

fn resolve(base: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// Whether anything stands at the checkout's gate marker path.
fn gate_mark(root: &Path) -> Result<bool, String> {
    let marker = root.join(GATE_CHECKOUT);
    match fs::symlink_metadata(&marker) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{} cannot be read ({e})", marker.display())),
    }
}

/// The `[build]` table of the checkout's `.hylla/cargo-build.toml`, with that file's path, once
/// the chain that brings it to cargo is proven.
fn build_table(root: &Path) -> Result<(PathBuf, toml::Table), String> {
    let legacy = root.join(CARGO_CONFIG_LEGACY);
    match fs::symlink_metadata(&legacy) {
        Ok(_) => {
            return Err(format!(
                "{} exists, and cargo reads it in place of {CARGO_CONFIG}",
                legacy.display()
            ));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{} cannot be read ({e})", legacy.display())),
    }
    let config_path = root.join(CARGO_CONFIG);
    let config = read_table(&config_path)?;
    check_include(&config_path, &config)?;
    check_checkout_keys(&config_path, &config)?;
    if let Some(build) = config.get("build") {
        let Some(build) = build.as_table() else {
            return Err(format!(
                "{} has a build that is not a table",
                config_path.display()
            ));
        };
        for key in ["jobs", "target-dir"] {
            if build.contains_key(key) {
                return Err(format!(
                    "{} sets build.{key} itself, which cargo ranks over {CARGO_BUILD}",
                    config_path.display()
                ));
            }
        }
    }
    let path = root.join(CARGO_BUILD);
    let included = read_table(&path)?;
    let mut build = toml::Table::new();
    for (key, value) in included {
        let Some(table) = value.as_table().filter(|_| key == "build") else {
            return Err(format!(
                "{} has `{key}`; only [build] target-dir and jobs are read there",
                path.display()
            ));
        };
        if let Some(other) = table
            .keys()
            .find(|k| !matches!(k.as_str(), "target-dir" | "jobs"))
        {
            return Err(format!(
                "{} has build.{other}; only target-dir and jobs are read there",
                path.display()
            ));
        }
        build = table.clone();
    }
    Ok((path, build))
}

/// The checkout's config includes [`BUILD_INCLUDE`] and nothing else.
fn check_include(config_path: &Path, config: &toml::Table) -> Result<(), String> {
    let shown = config_path.display();
    let Some(include) = config.get("include") else {
        return Err(format!("{shown} includes no {BUILD_INCLUDE}"));
    };
    let entries: Vec<&toml::Value> = match include {
        toml::Value::Array(entries) => entries.iter().collect(),
        one => vec![one],
    };
    let [entry] = entries.as_slice() else {
        return Err(format!(
            "{shown} includes {} files; only {BUILD_INCLUDE} alone proves the chain",
            entries.len()
        ));
    };
    let path = match entry {
        toml::Value::String(path) => Some(path.as_str()),
        toml::Value::Table(table)
            if table
                .keys()
                .all(|k| matches!(k.as_str(), "path" | "optional")) =>
        {
            table.get("path").and_then(toml::Value::as_str)
        }
        _ => None,
    };
    if path != Some(BUILD_INCLUDE) {
        return Err(format!(
            "{shown} includes {entry}, not {BUILD_INCLUDE} alone"
        ));
    }
    Ok(())
}

/// The checkout's config holds only [`CHECKOUT_KEYS`], and its aliases are exactly
/// [`REVIEWED_ALIAS`] or none.
fn check_checkout_keys(config_path: &Path, config: &toml::Table) -> Result<(), String> {
    let shown = config_path.display();
    if let Some(key) = config.keys().find(|k| !CHECKOUT_KEYS.contains(&k.as_str())) {
        return Err(format!(
            "{shown} has `{key}`; only include, [build] and the reviewed alias are read there"
        ));
    }
    let Some(alias) = config.get("alias") else {
        return Ok(());
    };
    let (name, value) = REVIEWED_ALIAS;
    let reviewed = alias.as_table().is_some_and(|table| {
        table.len() == 1 && table.get(name).and_then(toml::Value::as_str) == Some(value)
    });
    if !reviewed {
        return Err(format!(
            "{shown} has [alias] {alias}; only {name} = {value:?} is reviewed, and an alias can \
             replace an admitted subcommand with one that sets its own jobs"
        ));
    }
    Ok(())
}

/// Every cargo config file above the checkout and in cargo's home: none aliases a subcommand in
/// [`ALIASABLE`], sets [`JOBS_ENV`] in `[env]`, or includes another file.
fn check_outer_configs(root: &Path, service_env: &[(String, String)]) -> Result<(), String> {
    let home = service_env
        .iter()
        .rev()
        .find(|(key, _)| key == "HOME")
        .map(|(_, value)| PathBuf::from(value))
        .filter(|home| home.is_absolute())
        .ok_or_else(|| {
            "the service's env has no absolute HOME, so cargo's home config is unknown".to_string()
        })?;
    let mut folders: Vec<PathBuf> = root.ancestors().skip(1).map(|d| d.join(".cargo")).collect();
    folders.push(home.join(".cargo"));
    for folder in folders {
        for name in ["config", "config.toml"] {
            let path = folder.join(name);
            match fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    continue;
                }
                Err(e) => return Err(format!("{} cannot be read ({e})", path.display())),
            }
            check_outer(&path, &read_table(&path)?)?;
        }
    }
    Ok(())
}

fn check_outer(path: &Path, config: &toml::Table) -> Result<(), String> {
    let shown = path.display();
    if config.contains_key("include") {
        return Err(format!(
            "{shown} includes other files, which the reader does not follow"
        ));
    }
    if let Some(alias) = config.get("alias") {
        let Some(alias) = alias.as_table() else {
            return Err(format!("{shown} has an alias that is not a table"));
        };
        if let Some(name) = ALIASABLE.iter().find(|name| alias.contains_key(**name)) {
            return Err(format!(
                "{shown} sets alias.{name}, which would replace the admitted `cargo {name}`"
            ));
        }
    }
    if let Some(env) = config.get("env") {
        let Some(env) = env.as_table() else {
            return Err(format!("{shown} has an env that is not a table"));
        };
        if env.contains_key(JOBS_ENV) {
            return Err(format!(
                "{shown} sets env.{JOBS_ENV}, which every cargo a run starts would take"
            ));
        }
    }
    Ok(())
}

/// The checkout's toolchain files are the main checkout's, byte for byte.
fn check_toolchain(main: &Path, root: &Path) -> Result<(), String> {
    for name in TOOLCHAIN_FILES {
        let reviewed = read_optional(&main.join(name))?;
        let found = read_optional(&root.join(name))?;
        if reviewed != found {
            return Err(format!(
                "{} is not the main checkout's {name}, so rustup may pick another cargo",
                root.join(name).display()
            ));
        }
    }
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} cannot be read ({e})", path.display())),
    }
}

fn read_table(path: &Path) -> Result<toml::Table, String> {
    let text = fs::read_to_string(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("{} is missing", path.display()),
        _ => format!("{} cannot be read ({e})", path.display()),
    })?;
    text.parse::<toml::Table>().map_err(|e| {
        format!(
            "{} cannot be parsed ({})",
            path.display(),
            e.to_string().trim_end()
        )
    })
}

/// The build folder `build` names, read against the checkout as cargo reads a path in a config
/// file under `root`.
fn target_dir(root: &Path, from: &Path, build: &toml::Table) -> Result<PathBuf, String> {
    match build.get("target-dir") {
        None => Err(format!("{} has no [build] target-dir", from.display())),
        Some(toml::Value::String(dir)) if !dir.is_empty() => Ok(root.join(dir)),
        Some(other) => Err(format!(
            "{} has a build.target-dir that is no folder path: {other}",
            from.display()
        )),
    }
}

/// The folder, canonical when it exists, and whether it is a folder.
fn folder_state(folder: PathBuf, unreadable: &mut Vec<String>) -> (PathBuf, bool) {
    match fs::metadata(&folder) {
        Ok(meta) if meta.is_dir() => match folder.canonicalize() {
            Ok(canonical) => (canonical, true),
            Err(e) => {
                unreadable.push(format!("{} cannot be resolved ({e})", folder.display()));
                (folder, false)
            }
        },
        Ok(_) => (folder, false),
        Err(e) if e.kind() == ErrorKind::NotFound => (folder, false),
        Err(e) => {
            unreadable.push(format!("{} cannot be read ({e})", folder.display()));
            (folder, false)
        }
    }
}

fn jobs_cap(from: PathBuf, build: &toml::Table) -> Result<JobsCap, String> {
    let Some(jobs) = build.get("jobs") else {
        return Err(format!("{} has no [build] jobs", from.display()));
    };
    match toml_jobs(jobs) {
        Ok(jobs) => Ok(JobsCap { jobs, from }),
        Err(why) => Err(format!("{}: {why}", from.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tempfile::TempDir;

    use super::*;
    use crate::heavy_queue::config::tests::GOOD;
    use crate::heavy_queue::request::{self, Admitted, Denied, JOBS_ENV};

    /// The checkout config as the repository tracks it: the one include, and a `[build]` table
    /// that sets nothing.
    const TRACKED: &str = concat!(
        "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n\n",
        "[alias]\nxtask = \"run --quiet --package xtask --\"\n\n[build]\n",
    );

    /// An owned main checkout, its build volume and the lanes made in it.
    struct Tree {
        _tmp: TempDir,
        root: PathBuf,
        main: PathBuf,
        disk: PathBuf,
        config: Config,
        env: Vec<(String, String)>,
    }

    fn tree() -> Tree {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let main = root.join("main");
        let disk = root.join("disk");
        fs::create_dir_all(main.join(".git").join("worktrees")).unwrap();
        fs::create_dir_all(&disk).unwrap();
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let mut config = Config::parse(GOOD).unwrap();
        config.disk = disk.clone();
        config.holders.clear();
        Tree {
            _tmp: tmp,
            root,
            main,
            disk,
            config,
            env: vec![
                ("HOME".into(), home.display().to_string()),
                ("LANG".into(), "C".into()),
            ],
        }
    }

    impl Tree {
        fn admin(&self, name: &str) -> PathBuf {
            self.main
                .join(".git")
                .join("worktrees")
                .join(format!("wt-{name}"))
        }

        fn lane_path(&self, name: &str) -> PathBuf {
            self.root.join("lanes").join(format!("wt-{name}"))
        }

        /// The worktree `wt-<name>`, bound to holder `name`, as the worktree hook leaves it: the
        /// metadata both ways with absolute paths, the tracked config, a cargo-build.toml capped
        /// at 6 and its build folder on the volume.
        fn lane(&mut self, name: &str) -> PathBuf {
            let lane = self.lane_path(name);
            let admin = self.admin(name);
            fs::create_dir_all(lane.join(".cargo")).unwrap();
            fs::create_dir_all(lane.join(".hylla")).unwrap();
            fs::create_dir_all(&admin).unwrap();
            fs::write(
                admin.join("gitdir"),
                format!("{}\n", lane.join(".git").display()),
            )
            .unwrap();
            fs::write(lane.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
            fs::write(lane.join(CARGO_CONFIG), TRACKED).unwrap();
            let folder = self.folder(name);
            fs::create_dir_all(&folder).unwrap();
            self.cargo_build(
                &lane,
                &format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", folder.display()),
            );
            self.config.holders.insert(name.into(), lane.clone());
            lane
        }

        fn folder(&self, name: &str) -> PathBuf {
            self.disk.join(format!("hylla-build-wt-{name}"))
        }

        fn cargo_build(&self, lane: &Path, text: &str) {
            fs::write(lane.join(CARGO_BUILD), text).unwrap();
        }

        fn reader(&self) -> GitFactsReader {
            GitFactsReader::new(self.main.clone()).with_env(self.env.clone())
        }

        fn read(&self, holder: &str, lane: &Path) -> Facts {
            self.reader().read(&self.config, &request_for(holder, lane))
        }

        fn check(&self, holder: &str, lane: &Path) -> Result<Admitted, Denied> {
            let request = request_for(holder, lane);
            request::check(
                &self.config,
                &request,
                &self.reader().read(&self.config, &request),
            )
        }

        fn denied(&self, holder: &str, lane: &Path) -> String {
            match self.check(holder, lane) {
                Ok(admitted) => panic!("admitted {admitted:?}"),
                Err(Denied(why)) => why,
            }
        }
    }

    fn request_for(holder: &str, lane: &Path) -> Request {
        Request {
            holder: holder.into(),
            key: "k1".into(),
            checkout: lane.to_path_buf(),
            argv: ["cargo", "check", "--locked", "-p", "xtask"]
                .map(String::from)
                .to_vec(),
            env: BTreeMap::new(),
        }
    }

    /// Takes every permission from `dir` until the guard drops, so the temporary folder can go.
    struct Unreadable(PathBuf);

    impl Unreadable {
        fn new(dir: &Path) -> Self {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).unwrap();
            Self(dir.to_path_buf())
        }
    }

    impl Drop for Unreadable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    #[test]
    fn a_lane_the_hook_made_reads_every_fact_and_is_admitted_with_its_numeric_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        let facts = t.read("ada", &ada);
        assert_eq!(facts.main_checkout, t.main);
        assert_eq!(facts.checkout.as_deref(), Some(ada.as_path()));
        assert_eq!(facts.worktrees, [ada.clone(), bo, t.main.clone()]);
        assert!(!facts.gate_marked);
        assert_eq!(facts.build_folder, Some(t.folder("ada")));
        assert!(facts.build_folder_is_dir);
        let cap = JobsCap {
            jobs: 6,
            from: ada.join(CARGO_BUILD),
        };
        assert_eq!(facts.config_jobs, Ok(cap.clone()));
        assert!(facts.unreadable.is_empty(), "{:?}", facts.unreadable);
        assert_eq!(facts.service_env, t.env);
        let admitted = t.check("ada", &ada).unwrap();
        assert_eq!(admitted.jobs, cap);
        assert_eq!(admitted.cwd, ada);
    }

    #[test]
    fn a_lower_cap_is_read_as_its_number() {
        let mut t = tree();
        let ada = t.lane("ada");
        let folder = t.folder("ada");
        for jobs in [1, 3] {
            t.cargo_build(
                &ada,
                &format!(
                    "[build]\ntarget-dir = \"{}\"\njobs = {jobs}\n",
                    folder.display()
                ),
            );
            assert_eq!(t.check("ada", &ada).unwrap().jobs.jobs, jobs);
        }
    }

    #[test]
    fn relative_worktree_metadata_is_followed() {
        let mut t = tree();
        let ada = t.lane("ada");
        fs::write(
            t.admin("ada").join("gitdir"),
            "../../../../lanes/wt-ada/.git\n",
        )
        .unwrap();
        fs::write(
            ada.join(".git"),
            "gitdir: ../../main/.git/worktrees/wt-ada\n",
        )
        .unwrap();
        assert_eq!(t.read("ada", &ada).worktrees, [ada.clone(), t.main.clone()]);
        assert!(t.check("ada", &ada).is_ok());
    }

    #[test]
    fn a_removed_or_foreign_worktree_is_not_listed() {
        let mut t = tree();
        let ada = t.lane("ada");
        let bo = t.lane("bo");
        // bo's folder goes; its metadata stays, as before a prune.
        fs::remove_dir_all(&bo).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.worktrees, [ada.clone(), t.main.clone()]);
        // cy copies ada's .git file, and an admin entry names cy, so the two disagree.
        let cy = t.lane("cy");
        fs::write(
            cy.join(".git"),
            format!("gitdir: {}\n", t.admin("ada").display()),
        )
        .unwrap();
        let facts = t.read("cy", &cy);
        assert!(!facts.worktrees.contains(&cy), "{:?}", facts.worktrees);
        assert!(t.denied("cy", &cy).contains("worktree list"));
        // A folder no admin entry names is no worktree either.
        fs::remove_dir_all(t.admin("cy")).unwrap();
        fs::write(
            cy.join(".git"),
            format!("gitdir: {}\n", t.admin("cy").display()),
        )
        .unwrap();
        assert!(t.denied("cy", &cy).contains("worktree list"));
    }

    #[test]
    fn a_main_checkout_that_cannot_be_read_denies_every_request() {
        let mut t = tree();
        let ada = t.lane("ada");
        let worktrees = t.main.join(".git").join("worktrees");
        {
            let _guard = Unreadable::new(&worktrees);
            let facts = t.read("ada", &ada);
            assert!(
                facts
                    .unreadable
                    .iter()
                    .any(|u| u.contains("cannot be read")),
                "{:?}",
                facts.unreadable
            );
            assert!(t.denied("ada", &ada).contains("could not read"));
        }
        fs::rename(t.main.join(".git"), t.root.join("git")).unwrap();
        fs::write(t.main.join(".git"), "gitdir: elsewhere\n").unwrap();
        let why = t.denied("ada", &ada);
        assert!(
            why.contains("could not read") && why.contains("no main checkout"),
            "{why}"
        );
        fs::remove_dir_all(&t.main).unwrap();
        let why = t.denied("ada", &ada);
        assert!(why.contains("cannot be resolved"), "{why}");
    }

    #[test]
    fn the_gate_checkout_is_never_a_queue_job() {
        let mut t = tree();
        let ada = t.lane("ada");
        fs::write(ada.join(GATE_CHECKOUT), "").unwrap();
        assert!(t.read("ada", &ada).gate_marked);
        assert!(t.denied("ada", &ada).contains("gate's checkout"));
        fs::remove_file(ada.join(GATE_CHECKOUT)).unwrap();
        fs::create_dir(ada.join(GATE_CHECKOUT)).unwrap();
        assert!(
            t.read("ada", &ada).gate_marked,
            "a folder there marks it too"
        );
        fs::remove_dir(ada.join(GATE_CHECKOUT)).unwrap();
        let _guard = Unreadable::new(&ada.join(".hylla"));
        let facts = t.read("ada", &ada);
        assert!(facts.gate_marked, "a marker that cannot be read marks it");
        assert!(!facts.unreadable.is_empty());
    }

    #[test]
    fn a_cargo_build_toml_that_proves_no_cap_is_denied_with_why() {
        let mut t = tree();
        let ada = t.lane("ada");
        let folder = t.folder("ada");
        let target = format!("target-dir = \"{}\"\n", folder.display());
        for (text, why) in [
            ("[build\n".to_string(), "cannot be parsed"),
            (format!("[build]\n{target}"), "has no [build] jobs"),
            (format!("[build]\n{target}jobs = 0\n"), "0 is no cap"),
            (format!("[build]\n{target}jobs = 7\n"), "above the cap"),
            (format!("[build]\n{target}jobs = -1\n"), "counts back"),
            (format!("[build]\n{target}jobs = \"6\"\n"), "is a string"),
            (
                format!("[build]\n{target}jobs = \"default\"\n"),
                "is a string",
            ),
            (
                format!("[build]\n{target}jobs = 6\nrustflags = []\n"),
                "build.rustflags",
            ),
            (
                format!("include = [\"more.toml\"]\n[build]\n{target}jobs = 6\n"),
                "has `include`",
            ),
        ] {
            t.cargo_build(&ada, &text);
            let facts = t.read("ada", &ada);
            let err = facts.config_jobs.clone().unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
            let denied = t.denied("ada", &ada);
            assert!(
                denied.contains("no capped build folder"),
                "{text}: {denied}"
            );
            assert!(denied.contains(why), "{text}: {denied}");
        }
        fs::remove_file(ada.join(CARGO_BUILD)).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.build_folder, None);
        let denied = t.denied("ada", &ada);
        assert!(denied.contains("names no build folder"), "{denied}");
        assert!(denied.contains("is missing"), "{denied}");
    }

    #[test]
    fn a_checkout_config_that_breaks_the_chain_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let include = "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n";
        for (text, why) in [
            ("[build]\n".to_string(), "includes no"),
            (
                format!("{include}[build]\njobs = 12\n"),
                "sets build.jobs itself",
            ),
            (
                format!("{include}[build]\ntarget-dir = \"/tmp/t\"\n"),
                "sets build.target-dir itself",
            ),
            (
                "include = [\"../.hylla/cargo-build.toml\", \"../.hylla/more.toml\"]\n".to_string(),
                "includes 2 files",
            ),
            (
                "include = [\"../other.toml\"]\n".to_string(),
                "not ../.hylla",
            ),
            (
                "include = [{ path = \"../.hylla/cargo-build.toml\", when = 1 }]\n".to_string(),
                "not ../.hylla",
            ),
            ("include = [\n".to_string(), "cannot be parsed"),
        ] {
            fs::write(ada.join(CARGO_CONFIG), &text).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
            assert!(t.denied("ada", &ada).contains(why), "{text}");
        }
        fs::write(
            ada.join(CARGO_CONFIG),
            "include = \"../.hylla/cargo-build.toml\"\n",
        )
        .unwrap();
        assert!(
            t.check("ada", &ada).is_ok(),
            "the one include as a plain string"
        );
        fs::write(ada.join(CARGO_CONFIG), TRACKED).unwrap();
        fs::write(ada.join(CARGO_CONFIG_LEGACY), "").unwrap();
        let err = t.read("ada", &ada).config_jobs.unwrap_err();
        assert!(err.contains("in place of"), "{err}");
        fs::remove_file(ada.join(CARGO_CONFIG_LEGACY)).unwrap();
        fs::remove_file(ada.join(CARGO_CONFIG)).unwrap();
        let err = t.read("ada", &ada).config_jobs.unwrap_err();
        assert!(err.contains("is missing"), "{err}");
    }

    #[test]
    fn a_build_folder_that_is_missing_or_elsewhere_is_denied() {
        let mut t = tree();
        let ada = t.lane("ada");
        fs::remove_dir(t.folder("ada")).unwrap();
        let facts = t.read("ada", &ada);
        assert_eq!(facts.build_folder, Some(t.folder("ada")));
        assert!(!facts.build_folder_is_dir);
        assert!(t.denied("ada", &ada).contains("not an existing folder"));
        // A link at the folder's place leads to another lane's folder.
        let bo_folder = t.folder("bo");
        fs::create_dir_all(&bo_folder).unwrap();
        std::os::unix::fs::symlink(&bo_folder, t.folder("ada")).unwrap();
        assert_eq!(t.read("ada", &ada).build_folder, Some(bo_folder));
        assert!(
            t.denied("ada", &ada)
                .contains("not this worktree's own build folder")
        );
    }

    #[test]
    fn a_jobs_key_in_the_service_env_is_denied() {
        let mut t = tree();
        let ada = t.lane("ada");
        t.env.push((JOBS_ENV.into(), "4".into()));
        let why = t.denied("ada", &ada);
        assert!(why.contains("in the service's env"), "{why}");
    }

    #[test]
    fn a_checkout_config_with_env_another_key_or_an_unreviewed_alias_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let include = "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n";
        for (text, why) in [
            (
                format!("{include}[env]\nCARGO_BUILD_JOBS = \"12\"\n"),
                "has `env`",
            ),
            (
                format!("{include}[target.x]\nrunner = \"r\"\n"),
                "has `target`",
            ),
            (
                format!("{include}[alias]\nclippy = \"build -j 64\"\n"),
                "[alias]",
            ),
            (
                format!("{include}[alias]\nnextest = [\"build\", \"--jobs\", \"64\"]\n"),
                "[alias]",
            ),
            (
                format!("{include}[alias]\nxtask = \"run -j 12 --package xtask --\"\n"),
                "[alias]",
            ),
            (
                format!(
                    "{include}[alias]\nxtask = \"run --quiet --package xtask --\"\nb = \"build\"\n"
                ),
                "[alias]",
            ),
            (format!("{include}alias = 1\n"), "[alias]"),
        ] {
            fs::write(ada.join(CARGO_CONFIG), &text).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains(why), "{text}: {err}");
            assert!(t.denied("ada", &ada).contains(why), "{text}");
        }
        fs::write(ada.join(CARGO_CONFIG), format!("{include}[build]\n")).unwrap();
        assert!(t.check("ada", &ada).is_ok(), "no alias at all");
        fs::write(ada.join(CARGO_CONFIG), TRACKED).unwrap();
        assert!(t.check("ada", &ada).is_ok(), "the reviewed alias");
    }

    #[test]
    fn a_config_above_the_checkout_or_in_cargos_home_that_changes_the_run_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let home = t.root.join("home");
        let lanes = t.root.join("lanes");
        for dir in [&lanes, &t.root, &home] {
            let folder = dir.join(".cargo");
            fs::create_dir_all(&folder).unwrap();
            for name in ["config.toml", "config"] {
                let path = folder.join(name);
                for (text, why) in [
                    ("[alias]\nclippy = \"build -j 64\"\n", "sets alias.clippy"),
                    (
                        "[alias]\nnextest = [\"test\", \"-j\", \"64\"]\n",
                        "sets alias.nextest",
                    ),
                    (
                        "[alias]\nxtask = \"run -j 64 --package xtask --\"\n",
                        "sets alias.xtask",
                    ),
                    (
                        "[env]\nCARGO_BUILD_JOBS = \"12\"\n",
                        "sets env.CARGO_BUILD_JOBS",
                    ),
                    ("include = [\"more.toml\"]\n", "includes other files"),
                    ("[alias\n", "cannot be parsed"),
                ] {
                    fs::write(&path, text).unwrap();
                    let err = t.read("ada", &ada).config_jobs.unwrap_err();
                    assert!(err.contains(why), "{}: {text}: {err}", path.display());
                    assert!(err.contains(&path.display().to_string()), "{err}");
                    assert!(t.denied("ada", &ada).contains(why), "{text}");
                }
                // Keys that cannot change the run's jobs or subcommand pass.
                fs::write(
                    &path,
                    "[alias]\nb = \"build\"\n[env]\nRUST_LOG = \"x\"\n[build]\njobs = 64\n",
                )
                .unwrap();
                assert_eq!(
                    t.check("ada", &ada).unwrap().jobs.jobs,
                    6,
                    "{}",
                    path.display()
                );
                fs::remove_file(&path).unwrap();
            }
        }
        assert!(t.check("ada", &ada).is_ok());
    }

    #[test]
    fn a_service_env_with_no_absolute_home_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        for env in [
            vec![("LANG".to_string(), "C".to_string())],
            vec![("HOME".into(), "h".into())],
        ] {
            t.env = env;
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains("no absolute HOME"), "{err}");
        }
    }

    #[test]
    fn a_toolchain_file_unlike_the_main_checkouts_proves_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let pinned = "[toolchain]\nchannel = \"1.99.0\"\n";
        for name in TOOLCHAIN_FILES {
            fs::write(ada.join(name), pinned).unwrap();
            let err = t.read("ada", &ada).config_jobs.unwrap_err();
            assert!(err.contains("not the main checkout's"), "{name}: {err}");
            fs::write(t.main.join(name), pinned).unwrap();
            assert!(t.check("ada", &ada).is_ok(), "{name}: the same bytes");
            fs::write(ada.join(name), "[toolchain]\nchannel = \"custom\"\n").unwrap();
            assert!(
                t.denied("ada", &ada).contains("not the main checkout's"),
                "{name}"
            );
            fs::remove_file(ada.join(name)).unwrap();
            assert!(
                t.denied("ada", &ada).contains("not the main checkout's"),
                "{name}"
            );
            fs::remove_file(t.main.join(name)).unwrap();
            assert!(t.check("ada", &ada).is_ok(), "{name}: absent in both");
        }
    }

    #[test]
    fn an_unresolved_checkout_reads_no_cap() {
        let mut t = tree();
        let ada = t.lane("ada");
        let gone = t.lane_path("gone");
        let facts = t.read("ada", &gone);
        assert_eq!(facts.checkout, None);
        assert!(facts.config_jobs.is_err());
        assert!(t.read("ada", &ada).config_jobs.is_ok());
    }
}
