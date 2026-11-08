//! A real constitution document, real folders and real git for the launcher's tests.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use hylla_agent_launch::constitution::{
    Budget, Constitution, DOCUMENT, Document, Rule, Skill, content_digest,
};
use hylla_agent_launch::{Environment, NewAgent, Place};

pub fn rule(id: &str) -> Rule {
    Rule {
        id: id.into(),
        title: format!("Title {id}"),
        body: format!("Body {id}"),
        source: "DL-1".into(),
    }
}

fn skill(name: &str, requires: &[&str]) -> Skill {
    Skill {
        name: name.into(),
        title: format!("Skill {name}"),
        trigger: format!("Use {name}."),
        disable_model_invocation: false,
        index: format!("Index {name}"),
        requires: requires.iter().map(|r| (*r).to_owned()).collect(),
        rules: vec![rule(&format!("{name}-a"))],
    }
}

/// Two roles, a role constitution for `orch` only, and three skills where `build` requires
/// `test`, which requires `plan`; each also requires the shared constitution.
pub fn document() -> Document {
    let mut doc = Document {
        format: hylla_agent_launch::constitution::FORMAT,
        digest: String::new(),
        budget: Budget {
            max_tokens: 70_000,
            max_window_share: 0.15,
            compact_window: 200_000,
            hook_char_cap: 10_000,
            skill_description_cap: 1_536,
        },
        roles: vec!["orch".into(), "builder".into()],
        constitutions: vec![
            Constitution {
                id: "shared".into(),
                title: "Shared".into(),
                shared: true,
                roles: vec![],
                index: "Shared index.".into(),
                rules: vec![rule("shared-a")],
            },
            Constitution {
                id: "orch-rules".into(),
                title: "Orch".into(),
                shared: false,
                roles: vec!["orch".into()],
                index: "Orch index.".into(),
                rules: vec![rule("orch-a")],
            },
        ],
        skills: vec![
            skill("build", &["test", "shared"]),
            skill("test", &["plan", "shared"]),
            skill("plan", &["shared"]),
        ],
    };
    doc.digest = content_digest(&doc).unwrap();
    doc
}

pub fn write_document(checkout: &Path, doc: &Document) {
    let path = checkout.join(DOCUMENT);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(doc).unwrap()).unwrap();
}

pub fn git_init(dir: &Path, bare: bool) {
    std::fs::create_dir_all(dir).unwrap();
    let mut cmd = Command::new("git");
    cmd.arg("init").arg("-q");
    if bare {
        cmd.arg("--bare");
    }
    let status = cmd.arg(dir).status().unwrap();
    assert!(status.success(), "git init {}", dir.display());
}

pub fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x\n").unwrap();
}

/// One test's world: a source checkout, settings and MCP files, and an agents root, all in a
/// fresh temporary folder outside any repo.
pub struct World {
    pub dir: tempfile::TempDir,
    pub source: PathBuf,
    pub settings: PathBuf,
    pub mcp: PathBuf,
    pub root: PathBuf,
    pub exe: PathBuf,
}

pub const SETTINGS: &str = "{\"permissions\": {\"allow\": [\"Read\"]}}\n";
pub const MCP: &str = "{\"mcpServers\": {\"hylla_board\": {\"command\": \"/usr/bin/true\"}}}\n";

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let source = base.join("checkout");
        write_document(&source, &document());
        let settings = base.join("settings.json");
        std::fs::write(&settings, SETTINGS).unwrap();
        let mcp = base.join("mcp.json");
        std::fs::write(&mcp, MCP).unwrap();
        let root = base.join("agents");
        let exe = base.join("bin").join("hylla-agent");
        World {
            dir,
            source,
            settings,
            mcp,
            root,
            exe,
        }
    }

    pub fn base(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).unwrap()
    }

    pub fn place(&self) -> Place {
        Place {
            root: self.root.clone(),
            project: "hylla".into(),
        }
    }

    pub fn place_at(&self, root: &Path) -> Place {
        Place {
            root: root.to_owned(),
            project: "hylla".into(),
        }
    }

    pub fn home(&self, name: &str) -> PathBuf {
        self.root.join("hylla").join(name)
    }

    pub fn spec(&self, name: &str, role: &str, skills: &[&str]) -> NewAgent {
        NewAgent {
            name: name.into(),
            role: role.into(),
            source: self.source.clone(),
            settings: self.settings.clone(),
            mcp_config: self.mcp.clone(),
            skills: skills.iter().map(|s| (*s).to_owned()).collect(),
            skill_dirs: vec![],
            model: None,
            args: vec![],
            compaction_warn: hylla_agent_launch::DEFAULT_COMPACTION_WARN,
            compaction_alarm: hylla_agent_launch::DEFAULT_COMPACTION_ALARM,
            restart_prompt: None,
            board_server: hylla_agent_launch::DEFAULT_BOARD_SERVER.into(),
            board_timeout_secs: hylla_agent_launch::DEFAULT_BOARD_TIMEOUT_SECS,
        }
    }

    /// A worktree folder under the world, outside the agents root.
    pub fn worktree(&self, name: &str) -> PathBuf {
        let path = self.base().join("worktrees").join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

/// An environment that exempts nothing and loads no added-dir rules.
pub fn clean_env() -> Environment {
    Environment {
        user_home: None,
        added_dir_instructions: false,
    }
}
