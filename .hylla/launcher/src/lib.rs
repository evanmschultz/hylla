//! Starts each contributor agent in its own home folder, outside every repo. The home holds the
//! agent's AGENTS.md (built from the constitution document), its settings and its skills; a
//! checkout is added with `--add-dir` for files only, never for rules. The launcher's own files,
//! the record and the MCP config among them, live in owner-only records outside the home, since
//! the agent can edit its home. The MCP config holds one server, the board, minted through
//! Hylla's lagom gate on every start.

pub mod board;
pub mod constitution;
pub mod error;
pub mod gate;
pub mod home;
pub mod isolation;
pub mod launch;
pub mod record;
pub mod render;

pub use error::{BoardError, LaunchError, MintError};
pub use gate::ceiling_for_role;
pub use home::{
    Compacted, NewAgent, Place, check_selection, compacted, generated, new_agent, prepare, show,
    worktree_add, worktree_drop,
};
pub use isolation::Environment;
pub use launch::{
    DEFAULT_BUILD_CLAIM, DEFAULT_PROGRAM, Launch, Mode, TARGET_DIR_VAR, argv, claim_build_dir,
    parse_claim,
};
pub use record::{
    AgentRecord, DEFAULT_BOARD_SERVER, DEFAULT_BOARD_TIMEOUT_SECS, DEFAULT_COMPACTION_ALARM,
    DEFAULT_COMPACTION_WARN, Level, Notice, Post, Stamp, State,
};
pub use render::{agents_md, skill_md_light};
