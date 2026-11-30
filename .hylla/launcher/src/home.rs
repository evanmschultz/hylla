//! An agent's home: where it lives, how it is made, and how its generated files are kept current
//! without ever overwriting a hand edit.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};

use crate::board;
use crate::constitution::{self, Document, is_slug, sha256};
use crate::defaults::{self, OWN_PROFILE};
use crate::error::{LaunchError, io};
use crate::gate::{self, MintRequest};
use crate::isolation::{
    Environment, check_ancestors, check_environment, check_outside_repo, check_worktree,
};
use crate::launch::{CONFIG_DIR_VAR, Launch, Mode, argv, check_args};
use crate::record::{
    AGENTS_FILE, AgentRecord, CONFIG_DIR, DECLARED_SETTINGS_FILE, DEFAULT_PERMISSION_MODE,
    HOME_SETTINGS_FILES, Level, MCP_FILE, NOTICE_FILE, Notice, OLD_LAUNCHER_DIR, PLUGIN_STAMP_FILE,
    PLUGINS_DIR, Post, RECORD_FILE, RECORDS_DIR, RECORDS_DIR_MODE, SETTINGS_FILE, STAMP_FILE,
    STATE_FILE, Stamp, State, default_restart_prompt, read_json, utf8, write_file, write_json,
    write_private,
};
use crate::render::{agents_md, skill_md_light, worktrees_md};
use crate::settings::{self, Layer, Scope};

/// Where a home keeps its skills, relative to the home.
const SKILLS_DIR: &str = ".claude/skills";
/// The file every skill folder must hold.
const SKILL_FILE: &str = "SKILL.md";

/// How long a start's mint may take, its probe of the board's tools included.
const START_MINT_TIMEOUT: Duration = Duration::from_secs(60);

/// Where a project's agents live: each home at `<root>/<project>/<name>`, and the launcher's
/// files for it at `<root>/<project>/.records/<name>`, outside every home. The root is declared
/// by the caller and must be outside every repo, so no repo's rules reach the agent.
#[derive(Debug, Clone)]
pub struct Place {
    pub root: PathBuf,
    pub project: String,
}

impl Place {
    /// The home's absolute path, every existing part resolved, whether or not it exists yet.
    pub fn home_path(&self, name: &str) -> Result<Utf8PathBuf, LaunchError> {
        if !is_slug(name) {
            return Err(LaunchError::BadName { name: name.into() });
        }
        self.resolve(Some(name))
    }

    /// The project folder, `<root>/<project>`, every existing part resolved.
    pub fn project_dir(&self) -> Result<Utf8PathBuf, LaunchError> {
        self.resolve(None)
    }

    /// The folder holding every agent's records: the project folder resolved, then `.records`,
    /// which is never resolved, so a link there is seen and refused.
    pub fn records_root(&self) -> Result<Utf8PathBuf, LaunchError> {
        Ok(self.resolve(None)?.join(RECORDS_DIR))
    }

    /// The agent's own Claude Code config folder: `<root>/<project>/.claude-config/<name>`,
    /// beside the homes and outside every one.
    pub fn config_path(&self, name: &str) -> Result<Utf8PathBuf, LaunchError> {
        if !is_slug(name) {
            return Err(LaunchError::BadName { name: name.into() });
        }
        Ok(self.resolve(None)?.join(CONFIG_DIR).join(name))
    }

    /// The folder holding one agent's records.
    pub fn records_path(&self, name: &str) -> Result<Utf8PathBuf, LaunchError> {
        if !is_slug(name) {
            return Err(LaunchError::BadName { name: name.into() });
        }
        Ok(self.records_root()?.join(name))
    }

    /// An agent that exists: its home, and its records, proven to be the owner's alone. A home
    /// in the old layout, holding the launcher's files itself, is refused by name.
    pub fn agent(&self, name: &str) -> Result<(Utf8PathBuf, Utf8PathBuf), LaunchError> {
        let home = self.existing_home(name)?;
        check_not_old_layout(&home)?;
        let root = self.records_root()?;
        let records = root.join(name);
        check_apart(&home, &root)?;
        if !check_private_dir(&root)? || !check_private_dir(&records)? {
            return Err(LaunchError::NoRecords {
                path: records.into(),
            });
        }
        Ok((home, records))
    }

    /// `<root>/<project>`, then `name` when given, every existing part resolved.
    fn resolve(&self, name: Option<&str>) -> Result<Utf8PathBuf, LaunchError> {
        if !is_slug(&self.project) {
            return Err(LaunchError::BadProject {
                project: self.project.clone(),
            });
        }
        let bad_root = || LaunchError::BadRoot {
            root: self.root.clone(),
        };
        let mut path = std::path::absolute(&self.root)
            .map_err(|_| bad_root())?
            .join(&self.project);
        if let Some(name) = name {
            path.push(name);
        }
        let (found, canonical) = existing_prefix(&path)?.ok_or_else(bad_root)?;
        let rest = path.strip_prefix(found).map_err(|_| bad_root())?;
        // A part that does not exist yet cannot be resolved, so it must be a plain name.
        if !rest.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(bad_root());
        }
        // Joining an empty rest adds a trailing separator, and a non-folder named with one fails
        // to read as "not a directory" instead of as no agent.
        if rest.as_os_str().is_empty() {
            return utf8(canonical);
        }
        utf8(canonical.join(rest))
    }

    /// The home of an agent that exists.
    pub fn existing_home(&self, name: &str) -> Result<Utf8PathBuf, LaunchError> {
        let home = self.home_path(name)?;
        match std::fs::metadata(&home) {
            Ok(meta) if meta.is_dir() => Ok(home),
            Ok(_) => Err(LaunchError::NoSuchAgent { home: home.into() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(LaunchError::NoSuchAgent { home: home.into() })
            }
            Err(e) => Err(io(home)(e)),
        }
    }
}

/// The longest part of `path` that exists, and its canonical form.
pub(crate) fn existing_prefix(path: &Path) -> Result<Option<(&Path, PathBuf)>, LaunchError> {
    for dir in path.ancestors() {
        match std::fs::canonicalize(dir) {
            Ok(canonical) => return Ok(Some((dir, canonical))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(dir)(e)),
        }
    }
    Ok(None)
}

/// Refuses a home holding the launcher's files, as the old layout kept them: the agent could
/// have edited them, so they are never read or carried over.
fn check_not_old_layout(home: &Utf8Path) -> Result<(), LaunchError> {
    let old = home.join(OLD_LAUNCHER_DIR);
    match std::fs::symlink_metadata(&old) {
        Ok(_) => Err(LaunchError::OldLayout { path: old.into() }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io(old)(e)),
    }
}

/// Refuses a home holding project or local settings, which Claude Code would load from it. The
/// agent can make either between starts, so every start checks.
fn check_home_settings(home: &Utf8Path) -> Result<(), LaunchError> {
    for rel in HOME_SETTINGS_FILES {
        let path = home.join(rel);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => return Err(LaunchError::HomeHoldsSettings { path: path.into() }),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(io(path)(e)),
        }
    }
    Ok(())
}

/// Where in the home Claude Code loads skills, subagents and commands, each of which can carry
/// hooks that run outside the sandbox.
const HOME_CONFIG_DIRS: [&str; 3] = [SKILLS_DIR, ".claude/agents", ".claude/commands"];

/// Refuses a file or link under [`HOME_CONFIG_DIRS`] that the launcher neither writes now nor
/// stamped before: the agent made it, and its next session would load it. Empty folders load
/// nothing and pass.
fn check_home_config(
    home: &Utf8Path,
    records: &Utf8Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), LaunchError> {
    let stamp_path = records.as_std_path().join(STAMP_FILE);
    let stamp: Stamp = if stamp_path.exists() {
        read_json(&stamp_path)?
    } else {
        Stamp::default()
    };
    // A path the launcher writes, or a folder on the way to one, is judged when it is written,
    // where a link or a file in a folder's place is refused by name.
    let known = |rel: &str| {
        files.keys().chain(stamp.files.keys()).any(|k| {
            k == rel
                || k.strip_prefix(rel)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
    };
    fn walk(home: &Utf8Path, rel: &str, known: &dyn Fn(&str) -> bool) -> Result<(), LaunchError> {
        let path = home.join(rel);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(());
            }
            Err(e) => return Err(io(path)(e)),
        };
        let on_the_way = known(rel);
        if meta.is_dir() {
            for entry in std::fs::read_dir(&path).map_err(io(&path))? {
                let entry = entry.map_err(io(&path))?;
                let name = utf8(entry.path())?;
                let name = name.file_name().unwrap_or_default();
                walk(home, &format!("{rel}/{name}"), known)?;
            }
            return Ok(());
        }
        if on_the_way {
            return Ok(());
        }
        Err(LaunchError::HomeHoldsConfig { path: path.into() })
    }
    for dir in HOME_CONFIG_DIRS {
        walk(home, dir, &known)?;
    }
    Ok(())
}

/// The agent's settings for this start: `declared` merged with the launcher's layer, after the
/// sandbox and write-scope checks. `records` is the agent's folder inside every agent's records.
fn agent_settings(
    declared: (&Path, &serde_json::Value),
    records: &Utf8Path,
    home: &Utf8Path,
    record: &AgentRecord,
    config: &Utf8Path,
    env: &Environment,
    exe: &Path,
) -> Result<serde_json::Value, LaunchError> {
    let records_root = records.parent().unwrap_or(records);
    let (hook_command, hook_timeout) = hook(records, record, exe)?;
    // The agent runs with its own config folder, never the caller's, so that folder is the user
    // config every check judges.
    let user_config = Some(config.as_std_path().to_owned());
    let merged = settings::merge(
        declared.1,
        declared.0,
        &Layer {
            hook_command,
            hook_timeout,
            records_root,
            home,
            user_config: user_config.as_deref(),
        },
    )?;
    let user = settings::read_user(user_config.as_deref())?;
    let user = user.as_ref().map(|(p, v)| (p.as_path(), v));
    let loaded = (declared.0, &merged);
    settings::check_sandbox(loaded, user)?;
    settings::check_hooks_on(loaded, user)?;
    settings::check_settings_env(loaded, user)?;
    settings::check_write_scope(
        loaded,
        user,
        &Scope {
            home,
            user_home: env.user_home.as_deref(),
            user_config: user_config.as_deref(),
            settings_dir: records.as_std_path(),
            tmp_root: env.claude_tmp_root.as_deref(),
            uid: current_uid()?,
        },
        records_root,
    )?;
    Ok(merged)
}

/// Refuses a home inside the records, or records inside the home: either way the agent could
/// edit what the launcher runs.
fn check_apart(home: &Utf8Path, records_root: &Utf8Path) -> Result<(), LaunchError> {
    if home.starts_with(records_root) || records_root.starts_with(home) {
        return Err(LaunchError::HomeOverlapsRecords {
            home: home.into(),
            records: records_root.into(),
        });
    }
    Ok(())
}

/// Refuses a worktree that is, holds or sits inside the records: the agent may write in every
/// worktree, and the launcher runs what the records say outside the sandbox. `worktree` is
/// canonical, and `records_root` is canonical once `agent` has refused a link there.
fn check_worktree_apart(worktree: &Utf8Path, records_root: &Utf8Path) -> Result<(), LaunchError> {
    if worktree.starts_with(records_root) || records_root.starts_with(worktree) {
        return Err(LaunchError::WorktreeOverlapsRecords {
            worktree: worktree.into(),
            records: records_root.into(),
        });
    }
    Ok(())
}

/// Whether the records folder `path` exists, after refusing one that is a link, not a folder,
/// not the current user's, or open to its group or others. A path through a file holds nothing.
fn check_private_dir(path: &Utf8Path) -> Result<bool, LaunchError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(false);
        }
        Err(e) => return Err(io(path)(e)),
    };
    let refuse = |why: &'static str| {
        Err(LaunchError::RecordsUnsafe {
            path: path.into(),
            why,
        })
    };
    if meta.file_type().is_symlink() {
        return refuse("is a link");
    }
    if !meta.is_dir() {
        return refuse("is not a folder");
    }
    if meta.uid() != current_uid()? {
        return refuse("is not owned by the current user");
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return refuse("is open to its group or others");
    }
    Ok(true)
}

/// Makes the records folder `path`, owner-only whatever the umask, then checks it as any other.
/// `AlreadyExists` is returned as it came, for the caller to judge.
fn make_private_dir(path: &Utf8Path) -> Result<(), std::io::Error> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    std::fs::DirBuilder::new()
        .mode(RECORDS_DIR_MODE)
        .create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(RECORDS_DIR_MODE))
}

/// The effective user id, from `/usr/bin/id`: std offers none, and the launcher takes no new
/// dependency for one number. Asked once per process.
fn current_uid() -> Result<u32, LaunchError> {
    static UID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    if let Some(uid) = UID.get() {
        return Ok(*uid);
    }
    let out = std::process::Command::new("/usr/bin/id")
        .arg("-u")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| LaunchError::UserId { why: e.to_string() })?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(LaunchError::UserId {
            why: format!(
                "exit {:?}: {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        });
    }
    let uid = stdout.trim().parse().map_err(|_| LaunchError::UserId {
        why: format!("it printed {stdout:?}"),
    })?;
    Ok(*UID.get_or_init(|| uid))
}

/// Everything `new` is told about an agent.
#[derive(Debug, Clone)]
pub struct NewAgent {
    pub name: String,
    pub role: String,
    /// The checkout holding `.hylla/constitutions.json`.
    pub source: PathBuf,
    /// Copied once to the records' `declared-settings.json`, which the owner edits from then on;
    /// every start merges it with the launcher's layer into the file passed with `--settings`.
    pub settings: PathBuf,
    /// Passed as `--permission-mode`. None takes [`DEFAULT_PERMISSION_MODE`].
    pub permission_mode: Option<String>,
    /// Declares the board server alone, by `board_server`. Its command and args are replaced by
    /// the mint's; its env may name only the data root. The agent's `mcp.json` is minted from it
    /// on every start.
    pub mcp_config: PathBuf,
    /// The `hylla` binary that mints and serves the gated board.
    pub hylla_program: PathBuf,
    pub skills: Vec<String>,
    /// Folders each holding a SKILL.md, copied whole into the home's skills on every start.
    pub skill_dirs: Vec<PathBuf>,
    /// Folders each holding a `.claude-plugin/plugin.json`, copied whole into the agent's config
    /// folder on every start and loaded with `--plugin-dir`.
    pub plugin_dirs: Vec<PathBuf>,
    /// A profile named in the source's `profiles.json`; None or `own` is the agent's own config
    /// folder.
    pub profile: Option<String>,
    pub model: Option<String>,
    pub args: Vec<String>,
    pub compaction_warn: u32,
    pub compaction_alarm: u32,
    /// None takes [`default_restart_prompt`].
    pub restart_prompt: Option<String>,
    /// The mcp.json server the compaction hook posts through.
    pub board_server: String,
    pub board_timeout_secs: u64,
}

/// Makes a new agent home and its records, and writes every file in them. Every check runs
/// before the home is made, so a refusal leaves nothing behind.
pub fn new_agent(
    place: &Place,
    env: &Environment,
    spec: NewAgent,
    exe: &Path,
) -> Result<Utf8PathBuf, LaunchError> {
    let home = place.home_path(&spec.name)?;
    let records_root = place.records_root()?;
    let records = records_root.join(&spec.name);
    check_compaction_counts(spec.compaction_warn, spec.compaction_alarm)?;
    if spec.board_server.is_empty() {
        return Err(LaunchError::BadBoardServer);
    }
    if spec.board_timeout_secs == 0 {
        return Err(LaunchError::BadBoardTimeout);
    }
    let restart_prompt = spec
        .restart_prompt
        .unwrap_or_else(|| default_restart_prompt(&spec.name));
    if restart_prompt.trim().is_empty() || restart_prompt.starts_with('-') {
        return Err(LaunchError::BadRestartPrompt);
    }
    let source = utf8(std::fs::canonicalize(&spec.source).map_err(io(&spec.source))?)?;
    let doc = constitution::load_valid(source.as_std_path())?;
    let mut skills: Vec<String> = Vec::new();
    for s in spec.skills {
        if !skills.contains(&s) {
            skills.push(s);
        }
    }
    check_selection(&doc, &spec.role, &skills)?;
    if gate::ceiling_for_role(&spec.role).is_none() {
        return Err(LaunchError::NoCeiling { role: spec.role });
    }
    let hylla_program = gate::check_program(&spec.hylla_program)?;
    check_args(&spec.args)?;
    let mut skill_dirs: Vec<Utf8PathBuf> = Vec::new();
    for path in &spec.skill_dirs {
        let dir = canonical_skill_dir(path)?;
        if !skill_dirs.contains(&dir) {
            skill_dirs.push(dir);
        }
    }
    check_skill_dirs(&skills, &skill_dirs, &home)?;
    let config = place.config_path(&spec.name)?;
    let mut plugin_dirs: Vec<Utf8PathBuf> = Vec::new();
    for path in &spec.plugin_dirs {
        let dir = canonical_plugin_dir(path)?;
        if !plugin_dirs.contains(&dir) {
            plugin_dirs.push(dir);
        }
    }
    check_plugin_dirs(&plugin_dirs, &home, &config)?;
    let (settings_bytes, settings_value) = settings::read(&spec.settings)?;
    let permission_mode = spec
        .permission_mode
        .unwrap_or_else(|| DEFAULT_PERMISSION_MODE.to_owned());
    settings::check_permission_mode(&permission_mode)?;
    let hylla_data_dir = read_mcp_config(&spec.mcp_config, &spec.board_server)?;
    let record = AgentRecord {
        name: spec.name,
        role: spec.role,
        project: place.project.clone(),
        source,
        skills,
        skill_dirs,
        plugin_dirs,
        profile: spec.profile.filter(|p| p != OWN_PROFILE),
        model: spec.model,
        args: spec.args,
        worktrees: Vec::new(),
        compaction_warn: spec.compaction_warn,
        compaction_alarm: spec.compaction_alarm,
        restart_prompt,
        board_server: spec.board_server,
        board_timeout_secs: spec.board_timeout_secs,
        hylla_program,
        hylla_data_dir,
        permission_mode,
    };
    let files = generated(&doc, &record)?;
    let plugins = plugin_files(&record)?;
    let user_config = profile_config(&record, env)?.unwrap_or_else(|| config.clone());
    let merged = agent_settings(
        (&spec.settings, &settings_value),
        &records,
        &home,
        &record,
        &user_config,
        env,
        exe,
    )?;

    if std::fs::symlink_metadata(&home).is_ok() {
        check_not_old_layout(&home)?;
        return Err(LaunchError::HomeExists { home: home.into() });
    }
    check_apart(&home, &records_root)?;
    if check_private_dir(&records_root)? && std::fs::symlink_metadata(&records).is_ok() {
        return Err(LaunchError::RecordsExist {
            path: records.into(),
        });
    }
    check_ancestors(home.as_std_path(), env)?;
    // The home does not exist yet, so the folder nearest it that does decides which repo, if
    // any, it would sit in.
    let (_, nearest) =
        existing_prefix(home.as_std_path())?.ok_or_else(|| LaunchError::BadRoot {
            root: place.root.clone(),
        })?;
    check_outside_repo(&nearest)?;

    let parent = home.parent().unwrap_or(Utf8Path::new("/"));
    std::fs::create_dir_all(parent).map_err(io(parent))?;
    std::fs::create_dir(&home).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => LaunchError::HomeExists {
            home: home.clone().into(),
        },
        _ => io(&home)(e),
    })?;
    match make_private_dir(&records_root) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(io(&records_root)(e)),
    }
    check_private_dir(&records_root)?;
    make_private_dir(&records).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => LaunchError::RecordsExist {
            path: records.clone().into(),
        },
        _ => io(&records)(e),
    })?;
    check_private_dir(&records)?;
    write_private(
        &records.as_std_path().join(DECLARED_SETTINGS_FILE),
        &settings_bytes,
    )?;
    write_json(&records.as_std_path().join(RECORD_FILE), &record)?;
    write_json(&records.as_std_path().join(STATE_FILE), &State::default())?;
    regenerate(&home, &records, &files)?;
    make_config_dir(&config)?;
    regenerate_at(
        &config,
        &records.as_std_path().join(PLUGIN_STAMP_FILE),
        &plugins,
    )?;
    write_json(&records.as_std_path().join(SETTINGS_FILE), &merged)?;
    Ok(home)
}

/// Refuses a zero count, and an alarm that would not come after the warn.
fn check_compaction_counts(warn: u32, alarm: u32) -> Result<(), LaunchError> {
    if warn == 0 {
        return Err(LaunchError::BadCompactionWarn);
    }
    if alarm == 0 {
        return Err(LaunchError::BadCompactionAlarm);
    }
    if alarm <= warn {
        return Err(LaunchError::CompactionAlarmNotAboveWarn { warn, alarm });
    }
    Ok(())
}

/// A skill folder's canonical path, or the typed refusal for one that is gone or not a folder.
fn canonical_skill_dir(path: &Path) -> Result<Utf8PathBuf, LaunchError> {
    let dir = match std::fs::canonicalize(path) {
        Ok(canonical) => utf8(canonical)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(LaunchError::SkillDirMissing {
                path: path.to_owned(),
            });
        }
        Err(e) => return Err(io(path)(e)),
    };
    if !std::fs::metadata(&dir).map_err(io(&dir))?.is_dir() {
        return Err(LaunchError::SkillDirNotDir { path: dir.into() });
    }
    Ok(dir)
}

/// The skill's name a folder declares: its own name, which must be a slug.
fn skill_dir_name(dir: &Utf8Path) -> Result<&str, LaunchError> {
    dir.file_name()
        .filter(|name| is_slug(name))
        .ok_or_else(|| LaunchError::BadSkillDirName {
            path: dir.as_std_path().to_owned(),
        })
}

/// Refuses a skill folder that is gone, now resolves elsewhere than recorded, overlaps the home,
/// has no plain name, shares its name with a chosen skill or another folder, or holds no
/// SKILL.md. Two skills under one name would write one folder. A folder holding the home would
/// copy the home into itself on every start, and other agents' homes with it.
fn check_skill_dirs(
    skills: &[String],
    dirs: &[Utf8PathBuf],
    home: &Utf8Path,
) -> Result<(), LaunchError> {
    let mut names: Vec<&str> = skills.iter().map(String::as_str).collect();
    for dir in dirs {
        let now = canonical_skill_dir(dir.as_std_path())?;
        if now != *dir {
            return Err(LaunchError::SkillDirMoved {
                path: dir.into(),
                now: now.into(),
            });
        }
        if home.starts_with(dir) || dir.starts_with(home) {
            return Err(LaunchError::SkillDirOverlapsHome {
                path: dir.into(),
                home: home.into(),
            });
        }
        let name = skill_dir_name(dir)?;
        if names.contains(&name) {
            return Err(LaunchError::SkillNameTaken { name: name.into() });
        }
        names.push(name);
        let skill_file = dir.join(SKILL_FILE);
        match std::fs::symlink_metadata(&skill_file) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => {
                return Err(LaunchError::SkillDirEntryNotRegular {
                    path: skill_file.into(),
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(LaunchError::SkillDirNoSkillMd {
                    path: dir.as_std_path().to_owned(),
                });
            }
            Err(e) => return Err(io(skill_file)(e)),
        }
    }
    Ok(())
}

/// A plugin folder's canonical path, or the typed refusal for one that is gone or not a folder.
fn canonical_plugin_dir(path: &Path) -> Result<Utf8PathBuf, LaunchError> {
    let dir = match std::fs::canonicalize(path) {
        Ok(canonical) => utf8(canonical)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(LaunchError::PluginDirMissing {
                path: path.to_owned(),
            });
        }
        Err(e) => return Err(io(path)(e)),
    };
    if !std::fs::metadata(&dir).map_err(io(&dir))?.is_dir() {
        return Err(LaunchError::PluginDirMissing { path: dir.into() });
    }
    Ok(dir)
}

/// The plugin manifest every plugin folder holds, relative to it.
const PLUGIN_MANIFEST: &str = ".claude-plugin/plugin.json";

/// Refuses a plugin folder that now resolves elsewhere than recorded, overlaps the home or the
/// config folder, has no plain name, shares its name with another, or holds no manifest. A
/// folder holding the config folder would copy it into itself on every start.
fn check_plugin_dirs(
    dirs: &[Utf8PathBuf],
    home: &Utf8Path,
    config: &Utf8Path,
) -> Result<(), LaunchError> {
    let mut names: Vec<&str> = Vec::new();
    for dir in dirs {
        let now = canonical_plugin_dir(dir.as_std_path())?;
        if now != *dir {
            return Err(LaunchError::PluginDirMoved {
                path: dir.into(),
                now: now.into(),
            });
        }
        for other in [home, config] {
            if other.starts_with(dir) || dir.starts_with(other) {
                return Err(LaunchError::PluginDirOverlaps {
                    path: dir.into(),
                    other: other.into(),
                });
            }
        }
        let name = dir
            .file_name()
            .filter(|name| is_slug(name))
            .ok_or_else(|| LaunchError::BadPluginDirName {
                path: dir.as_std_path().to_owned(),
            })?;
        if names.contains(&name) {
            return Err(LaunchError::PluginNameTaken { name: name.into() });
        }
        names.push(name);
        match std::fs::symlink_metadata(dir.join(PLUGIN_MANIFEST)) {
            Ok(meta) if meta.is_file() => {}
            _ => {
                return Err(LaunchError::PluginDirNoManifest {
                    path: dir.as_std_path().to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// Every file of each recorded plugin, keyed by its path in the config folder:
/// `plugins/<name>/…`. Read again each time, so an edit at the source reaches the agent on its
/// next start.
fn plugin_files(record: &AgentRecord) -> Result<BTreeMap<String, Vec<u8>>, LaunchError> {
    let mut files = BTreeMap::new();
    for dir in &record.plugin_dirs {
        let name = dir
            .file_name()
            .ok_or_else(|| LaunchError::BadPluginDirName {
                path: dir.as_std_path().to_owned(),
            })?;
        copy_tree(dir, &format!("{PLUGINS_DIR}/{name}"), &mut files)?;
    }
    Ok(files)
}

/// The config folder the record's profile names, resolved from the source's `profiles.json` and
/// checked to be a folder; None for the agent's own folder.
fn profile_config(
    record: &AgentRecord,
    env: &Environment,
) -> Result<Option<Utf8PathBuf>, LaunchError> {
    let Some(profile) = record.profile.as_deref() else {
        return Ok(None);
    };
    let profiles = defaults::profiles(record.source.as_std_path(), env.user_home.as_deref())?;
    let path = profiles
        .get(profile)
        .ok_or_else(|| LaunchError::UnknownProfile {
            profile: profile.to_owned(),
            path: record
                .source
                .as_std_path()
                .join(defaults::LAUNCHER_DIR)
                .join(defaults::PROFILES_DEFAULT),
            known: profiles.keys().cloned().collect(),
        })?;
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(Some(utf8(path.clone())?)),
        _ => Err(LaunchError::ProfileFolderMissing {
            profile: profile.to_owned(),
            path: path.clone(),
        }),
    }
}

/// Records the profile `name` runs with from now on: None or `own` for its own config folder.
/// A profile the source does not declare, or whose folder is gone, is refused and nothing is
/// written.
pub fn set_profile(
    place: &Place,
    env: &Environment,
    name: &str,
    profile: Option<&str>,
) -> Result<(), LaunchError> {
    let (_, records) = place.agent(name)?;
    let record_path = records.as_std_path().join(RECORD_FILE);
    let mut record: AgentRecord = read_json(&record_path)?;
    record.profile = profile.filter(|p| *p != OWN_PROFILE).map(str::to_owned);
    profile_config(&record, env)?;
    write_json(&record_path, &record)
}

/// Makes the agent's config folder, and the folder of every agent's, owner-only; an existing one
/// is kept, with whatever login Claude Code saved in it.
fn make_config_dir(config: &Utf8Path) -> Result<(), LaunchError> {
    let all = config.parent().unwrap_or(config);
    for dir in [all, config] {
        match make_private_dir(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(dir)(e)),
        }
        check_private_dir(dir)?;
    }
    Ok(())
}

/// Every regular file under `dir`, read, keyed by `prefix` and its path below `dir`. A link or
/// any other entry is refused: following one could copy files from outside the folder.
fn copy_tree(
    dir: &Utf8Path,
    prefix: &str,
    files: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), LaunchError> {
    for entry in std::fs::read_dir(dir).map_err(io(dir))? {
        let entry = entry.map_err(io(dir))?;
        let path = utf8(entry.path())?;
        let name = path
            .file_name()
            .ok_or_else(|| LaunchError::SkillDirEntryNotRegular {
                path: path.clone().into(),
            })?;
        let rel = format!("{prefix}/{name}");
        let kind = entry.file_type().map_err(io(&path))?;
        if kind.is_dir() {
            copy_tree(&path, &rel, files)?;
        } else if kind.is_file() {
            let bytes = std::fs::read(&path).map_err(io(&path))?;
            files.insert(rel, bytes);
        } else {
            return Err(LaunchError::SkillDirEntryNotRegular { path: path.into() });
        }
    }
    Ok(())
}

/// Refuses a role or skill the document does not declare, and a chosen skill whose required
/// skill is not chosen. A requirement naming a constitution is met by the role's rules.
pub fn check_selection(doc: &Document, role: &str, skills: &[String]) -> Result<(), LaunchError> {
    if !doc.roles.iter().any(|r| r == role) {
        return Err(LaunchError::UnknownRole {
            role: role.into(),
            known: doc.roles.clone(),
        });
    }
    let mut missing = Vec::new();
    for name in skills {
        let skill = doc.skills.iter().find(|s| &s.name == name).ok_or_else(|| {
            LaunchError::UnknownSkill {
                skill: name.clone(),
            }
        })?;
        for want in &skill.requires {
            if doc.skills.iter().any(|s| &s.name == want) && !skills.contains(want) {
                missing.push((name.clone(), want.clone()));
            }
        }
    }
    if !missing.is_empty() {
        return Err(LaunchError::MissingRequiredSkills { missing });
    }
    Ok(())
}

/// The data root the declared MCP config names for the board, if any. Refuses any server but
/// the board: only the board is minted through the gate, and an ungated server would reach the
/// agent unnarrowed. Refuses any env on it but the data root, which the mint would drop.
pub fn read_mcp_config(path: &Path, board: &str) -> Result<Option<Utf8PathBuf>, LaunchError> {
    let bytes = std::fs::read(path).map_err(io(path))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|source| LaunchError::McpConfigNotJson {
            path: path.to_owned(),
            source,
        })?;
    let Some(servers) = value.get("mcpServers").and_then(|v| v.as_object()) else {
        return Err(LaunchError::McpConfigShape {
            path: path.to_owned(),
        });
    };
    if let Some(other) = servers.keys().find(|name| *name != board) {
        return Err(LaunchError::McpServerNotGated {
            path: path.to_owned(),
            server: other.clone(),
            board: board.to_owned(),
        });
    }
    let Some(env) = servers.get(board).and_then(|s| s.get("env")) else {
        return Ok(None);
    };
    let bad_env = |name: &str| LaunchError::McpServerEnv {
        path: path.to_owned(),
        server: board.to_owned(),
        name: name.to_owned(),
        var: gate::DATA_DIR_VAR,
    };
    let Some(vars) = env.as_object() else {
        return Err(bad_env("<not an object>"));
    };
    let mut data_dir = None;
    for (name, value) in vars {
        let dir = value
            .as_str()
            .filter(|_| name == gate::DATA_DIR_VAR)
            .map(Utf8PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .ok_or_else(|| bad_env(name))?;
        data_dir = Some(dir);
    }
    Ok(data_dir)
}

/// Every file the launcher writes into the home, by its path there: AGENTS.md (the shared
/// constitution, then the role's when it has one), one SKILL.md per chosen skill, and every file
/// of each skill folder. Skill folders are read again each time, so an edit at the source reaches
/// the home on the next start.
pub fn generated(
    doc: &Document,
    record: &AgentRecord,
) -> Result<BTreeMap<String, Vec<u8>>, LaunchError> {
    let agents = agents_md(doc, &record.role) + &worktrees_md(&record.worktrees);
    let mut files = BTreeMap::from([(AGENTS_FILE.to_owned(), agents.into_bytes())]);
    for s in doc
        .skills
        .iter()
        .filter(|s| record.skills.contains(&s.name))
    {
        files.insert(
            format!("{SKILLS_DIR}/{}/{SKILL_FILE}", s.name),
            skill_md_light(s).into_bytes(),
        );
    }
    for dir in &record.skill_dirs {
        let name = skill_dir_name(dir)?;
        copy_tree(dir, &format!("{SKILLS_DIR}/{name}"), &mut files)?;
    }
    Ok(files)
}

/// Refuses a path in the home that is a link or runs through one, and one that is not plain
/// names below the home. The launcher runs as the owner, outside the agent's sandbox, so a link
/// the agent planted, or a stamp entry naming a path above the home, would carry a write or a
/// delete out of the home.
fn check_in_home(home: &Utf8Path, rel: &str) -> Result<(), LaunchError> {
    let mut path = home.as_std_path().to_owned();
    for part in Path::new(rel).components() {
        if !matches!(part, Component::Normal(_)) {
            return Err(LaunchError::HomePathNotPlain { rel: rel.into() });
        }
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(LaunchError::HomeEntryIsLink { path });
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io(&path)(e)),
        }
    }
    Ok(())
}

/// Writes `files` into the home and stamps them. Refuses, before writing anything, a file on
/// disk the launcher cannot prove it wrote: one whose bytes differ from its stamp, or one the
/// stamp does not name. A missing file is written again, since nothing is lost by it. A file the
/// launcher wrote before and no longer generates, such as one deleted from a skill folder, is
/// removed while its bytes still match the stamp; a hand-edited one is left as it is.
fn regenerate(
    home: &Utf8Path,
    records: &Utf8Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), LaunchError> {
    regenerate_at(home, &records.as_std_path().join(STAMP_FILE), files)
}

/// [`regenerate`] for any folder the launcher writes, against the stamp at `stamp_path`.
fn regenerate_at(
    home: &Utf8Path,
    stamp_path: &Path,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), LaunchError> {
    let old: Stamp = if stamp_path.exists() {
        read_json(stamp_path)?
    } else {
        Stamp::default()
    };
    let mut stale = Vec::new();
    for (rel, digest) in &old.files {
        if files.contains_key(rel) {
            continue;
        }
        check_in_home(home, rel)?;
        let path = home.as_std_path().join(rel);
        match std::fs::read(&path) {
            Ok(bytes) if sha256(&bytes) == *digest => stale.push(path),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(&path)(e)),
        }
    }
    for rel in files.keys() {
        check_in_home(home, rel)?;
        let path = home.as_std_path().join(rel);
        let on_disk = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io(&path)(e)),
        };
        if old.files.get(rel) != Some(&sha256(&on_disk)) {
            return Err(LaunchError::GeneratedFileChanged { path });
        }
    }
    for path in &stale {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(path)(e)),
        }
    }
    let mut stamp = Stamp::default();
    for (rel, bytes) in files {
        write_file(&home.as_std_path().join(rel), bytes)?;
        stamp.files.insert(rel.clone(), sha256(bytes));
    }
    write_json(stamp_path, &stamp)
}

/// The launcher's PostCompact hook, for manual and automatic compactions alike, that counts the
/// compaction: its command and its timeout. The timeout sits above the board post's own bound,
/// so the post always ends, and the hook records how it went, before Claude Code would stop the
/// hook. The command names the root and project the records sit under, so it finds them as
/// `start` did.
fn hook(
    records: &Utf8Path,
    record: &AgentRecord,
    exe: &Path,
) -> Result<(String, u64), LaunchError> {
    let name = record.name.as_str();
    let timeout = record.board_timeout_secs.saturating_add(HOOK_MARGIN_SECS);
    let exe = utf8(exe.to_owned())?;
    let all_records = records.parent().unwrap_or(records);
    let project_dir = all_records.parent().unwrap_or(all_records);
    let root = project_dir.parent().unwrap_or(project_dir);
    let project = project_dir.file_name().unwrap_or_default();
    let command = format!(
        "{} compacted --root {} --project {} {}",
        sh_quote(exe.as_str()),
        sh_quote(root.as_str()),
        sh_quote(project),
        sh_quote(name)
    );
    Ok((command, timeout))
}

/// The hook's time beyond the board post: reading the record and state and writing the notice.
const HOOK_MARGIN_SECS: u64 = 10;

/// One shell word holding `s` exactly; the hook command runs through a shell.
pub(crate) fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Gets an agent ready to run: records any new worktrees, runs every isolation check, mints the
/// role's ceiling as the home's only MCP server, brings the generated files up to the current
/// document, and builds the claude argv. Every check and the mint run before anything in the
/// home is written; a failure after the mint removes the run dir it made. Once the new start is
/// recorded, the run dir the last start recorded is removed.
pub fn prepare(
    place: &Place,
    env: &Environment,
    name: &str,
    mode: Mode,
    add_worktrees: &[PathBuf],
    program: &str,
    exe: &Path,
) -> Result<Launch, LaunchError> {
    check_environment(env)?;
    let (home, records) = place.agent(name)?;
    check_home_settings(&home)?;
    let record_path = records.as_std_path().join(RECORD_FILE);
    let mut record: AgentRecord = read_json(&record_path)?;
    // The record's name is the board name the mint binds and the one that proves which run dir
    // is this agent's, so a record copied or edited by hand must still name its own agent.
    if record.name != name {
        return Err(LaunchError::RecordNameChanged {
            home: home.into(),
            name: name.to_owned(),
            recorded: record.name,
        });
    }
    // Checked again here, since the owner can edit the record between starts.
    check_args(&record.args)?;
    settings::check_permission_mode(&record.permission_mode)?;
    let recorded = record.worktrees.len();
    for path in add_worktrees {
        let wt = canonical_worktree(path)?;
        if !record.worktrees.contains(&wt) {
            record.worktrees.push(wt);
        }
    }
    let doc = constitution::load_valid(record.source.as_std_path())?;
    check_selection(&doc, &record.role, &record.skills)?;
    check_outside_repo(home.as_std_path())?;
    check_ancestors(home.as_std_path(), env)?;
    let records_root = place.records_root()?;
    for wt in &record.worktrees {
        check_worktree(wt.as_std_path(), home.as_std_path())?;
        check_worktree_apart(wt, &records_root)?;
    }
    check_skill_dirs(&record.skills, &record.skill_dirs, &home)?;
    let config = place.config_path(name)?;
    check_plugin_dirs(&record.plugin_dirs, &home, &config)?;
    let plugins = plugin_files(&record)?;
    let user_config = profile_config(&record, env)?.unwrap_or_else(|| config.clone());
    let declared_path = records.as_std_path().join(DECLARED_SETTINGS_FILE);
    let (_, declared) = settings::read(&declared_path)?;
    let merged = agent_settings(
        (&declared_path, &declared),
        &records,
        &home,
        &record,
        &user_config,
        env,
        exe,
    )?;
    let ceiling = gate::ceiling_for_role(&record.role).ok_or_else(|| LaunchError::NoCeiling {
        role: record.role.clone(),
    })?;
    let hylla = gate::check_program(record.hylla_program.as_std_path())?;
    let state_path = records.as_std_path().join(STATE_FILE);
    let state: State = read_json(&state_path)?;
    let files = generated(&doc, &record)?;
    check_home_config(&home, &records, &files)?;
    let minted = gate::mint(
        MintRequest {
            program: &hylla,
            data_dir: record.hylla_data_dir.as_deref(),
            cwd: home.as_std_path(),
            ceiling,
            channel: &record.name,
            server_name: &record.board_server,
        },
        Instant::now() + START_MINT_TIMEOUT,
    )?;

    let previous = state.run_dir.clone().filter(|p| *p != minted.run_dir);
    let written = (|| {
        // Checked before the new run is recorded, so a refusal leaves the old path recorded
        // and the start can be tried again once it is resolved.
        if let Some(previous) = &previous {
            gate::check_removable(previous, &minted.data_root, &record.name)?;
        }
        regenerate(&home, &records, &files)?;
        make_config_dir(&config)?;
        regenerate_at(
            &config,
            &records.as_std_path().join(PLUGIN_STAMP_FILE),
            &plugins,
        )?;
        write_json(&records.as_std_path().join(SETTINGS_FILE), &merged)?;
        write_json(&records.as_std_path().join(MCP_FILE), &minted.config)?;
        if record.worktrees.len() != recorded {
            write_json(&record_path, &record)?;
        }
        let mut next = state.clone();
        if mode == Mode::Restart {
            next = State::default();
            let notice = records.as_std_path().join(NOTICE_FILE);
            match std::fs::remove_file(&notice) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(io(&notice)(e)),
            }
        }
        next.run_dir = Some(minted.run_dir.clone());
        write_json(&state_path, &next)
    })();
    if let Err(e) = written {
        // The start already failed; the run dir is only tidied, and a failure here would hide
        // the error that matters.
        let _ = gate::remove_run_dir(&minted.run_dir, &minted.data_root, &record.name);
        return Err(e);
    }
    if let Some(previous) = &previous {
        gate::remove_run_dir(previous, &minted.data_root, &record.name)?;
    }
    Ok(Launch {
        argv: argv(&record, &records, &config, mode, program),
        worktrees: record.worktrees.clone(),
        env: vec![(CONFIG_DIR_VAR.to_owned(), user_config.to_string())],
        home,
    })
}

/// The record and the argv `prepare` would build, with nothing written and only the records
/// checked.
pub fn show(
    place: &Place,
    name: &str,
    mode: Mode,
    program: &str,
) -> Result<(AgentRecord, Vec<String>), LaunchError> {
    let (_, records) = place.agent(name)?;
    let record: AgentRecord = read_json(&records.as_std_path().join(RECORD_FILE))?;
    let argv = argv(&record, &records, &place.config_path(name)?, mode, program);
    Ok((record, argv))
}

fn canonical_worktree(path: &Path) -> Result<Utf8PathBuf, LaunchError> {
    match std::fs::canonicalize(path) {
        Ok(canonical) => utf8(canonical),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(LaunchError::WorktreeMissing {
            path: path.to_owned(),
        }),
        Err(e) => Err(io(path)(e)),
    }
}

/// The worktrees a start of `name` would run with: the recorded ones, then each of `add` not yet
/// recorded, in order. Refuses an empty list, and any worktree that is not one worktrunk lists
/// for the agent's source repo: an agent starts only in a worktree that already exists.
pub fn start_worktrees(
    place: &Place,
    name: &str,
    add: &[PathBuf],
    wt_program: &str,
) -> Result<Vec<Utf8PathBuf>, LaunchError> {
    let (_, records) = place.agent(name)?;
    let record: AgentRecord = read_json(&records.as_std_path().join(RECORD_FILE))?;
    let mut worktrees = record.worktrees.clone();
    for path in add {
        let wt = canonical_worktree(path)?;
        if !worktrees.contains(&wt) {
            worktrees.push(wt);
        }
    }
    if worktrees.is_empty() {
        return Err(LaunchError::NoWorktree {
            name: name.to_owned(),
        });
    }
    let listed = crate::worktrunk::list(wt_program, record.source.as_std_path())?;
    for wt in &worktrees {
        if !listed.iter().any(|l| l.path == *wt) {
            return Err(LaunchError::WorktreeNotListed {
                path: wt.clone().into(),
                source_repo: record.source.clone().into(),
            });
        }
    }
    Ok(worktrees)
}

/// Records a worktree after the same checks `start` runs on it.
pub fn worktree_add(place: &Place, name: &str, path: &Path) -> Result<(), LaunchError> {
    let (home, records) = place.agent(name)?;
    let record_path = records.as_std_path().join(RECORD_FILE);
    let mut record: AgentRecord = read_json(&record_path)?;
    let wt = canonical_worktree(path)?;
    if record.worktrees.contains(&wt) {
        return Err(LaunchError::WorktreeAlreadyRecorded { path: wt.into() });
    }
    check_worktree(wt.as_std_path(), home.as_std_path())?;
    check_worktree_apart(&wt, &place.records_root()?)?;
    record.worktrees.push(wt);
    write_json(&record_path, &record)
}

/// Drops a recorded worktree. A worktree whose folder is gone is dropped by the path it was
/// recorded under.
pub fn worktree_drop(place: &Place, name: &str, path: &Path) -> Result<(), LaunchError> {
    let (_, records) = place.agent(name)?;
    let record_path = records.as_std_path().join(RECORD_FILE);
    let mut record: AgentRecord = read_json(&record_path)?;
    let wt = match canonical_worktree(path) {
        Ok(wt) => wt,
        Err(LaunchError::WorktreeMissing { .. }) => utf8(std::path::absolute(path).map_err(
            |_| LaunchError::WorktreeNotRecorded {
                path: path.to_owned(),
            },
        )?)?,
        Err(e) => return Err(e),
    };
    let at = record
        .worktrees
        .iter()
        .position(|w| w == &wt)
        .ok_or_else(|| LaunchError::WorktreeNotRecorded { path: wt.into() })?;
    record.worktrees.remove(at);
    write_json(&record_path, &record)
}

/// What one compaction left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compacted {
    pub compactions: u32,
    pub warn: u32,
    pub alarm: u32,
    /// Warn on the compaction that reaches `warn`, Alarm on the one that reaches `alarm`, None on
    /// every other.
    pub level: Level,
    /// The board post, made at a warn or an alarm only.
    pub post: Option<Post>,
}

/// The PostCompact hook: counts one compaction, and on the compaction that reaches the record's
/// warn or alarm count writes the notice and posts it to the board for the developer. It never
/// stops or blocks the agent; the owner decides when to drain. The input is read whole so the
/// hook never blocks its writer; only its `session_id` is used, to key the card.
///
/// The count is saved before the post, so a post that hangs or fails never counts a compaction
/// twice. The card's key is saved only once the board has taken the card, so an alarm after a
/// failed warn creates the card rather than commenting on one that does not exist.
pub fn compacted(
    place: &Place,
    name: &str,
    mut input: impl Read,
) -> Result<Compacted, LaunchError> {
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes).map_err(io("<stdin>"))?;
    let (home, records) = place.agent(name)?;
    let record: AgentRecord = read_json(&records.as_std_path().join(RECORD_FILE))?;
    let state_path = records.as_std_path().join(STATE_FILE);
    let mut state: State = read_json(&state_path)?;
    state.compactions = state.compactions.saturating_add(1);
    let level = if state.compactions == record.compaction_alarm {
        Level::Alarm
    } else if state.compactions == record.compaction_warn {
        Level::Warn
    } else {
        Level::None
    };
    write_json(&state_path, &state)?;
    let card_posted = state.card_key.is_some();
    let key = match (&state.card_key, level) {
        (_, Level::None) => None,
        (Some(key), _) => Some(key.clone()),
        (None, _) => Some(match session_id(&bytes) {
            Some(id) => board::card_key(&record.name, &id),
            None => board::card_key_without_session(&record.name),
        }),
    };
    let post = key.as_deref().and_then(|key| {
        board::post(
            home.as_std_path(),
            &record,
            level,
            state.compactions,
            key,
            card_posted,
        )
    });
    if let Some(post) = &post {
        if post.posted && !card_posted {
            // A hook killed before this write leaves the card made but its key unsaved, so the
            // alarm asks to make it again and the board refuses that loudly: a rare edge, card
            // compactwarn-rare-edges-2026-11-08.
            state.card_key = Some(post.card_key.clone());
            write_json(&state_path, &state)?;
        }
        write_json(
            &records.as_std_path().join(NOTICE_FILE),
            &Notice {
                name: record.name.clone(),
                compactions: state.compactions,
                level,
                post: post.clone(),
            },
        )?;
    }
    Ok(Compacted {
        compactions: state.compactions,
        warn: record.compaction_warn,
        alarm: record.compaction_alarm,
        level,
        post,
    })
}

/// The hook input's `session_id`, when it is JSON carrying a non-empty one.
fn session_id(input: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(input).ok()?;
    let id = value.get("session_id")?.as_str()?;
    (!id.is_empty()).then(|| id.to_owned())
}
