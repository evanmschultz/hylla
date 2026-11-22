//! Starts each contributor agent in its own home folder, outside every repo. The home holds the
//! agent's AGENTS.md (built from the constitution document) and its skills; a checkout is added
//! with `--add-dir` for files only, never for rules. The launcher's own files, the record, the
//! agent's settings and the MCP config among them, live in owner-only records outside the home,
//! since the agent can edit its home. The agent runs only inside Claude Code's sandbox, with no
//! write path reaching its records. The MCP config holds one server, the board, minted through
//! Hylla's lagom gate on every start.

pub mod board;
pub mod constitution;
pub mod defaults;
pub mod dispatch;
pub mod error;
pub mod gate;
pub mod home;
pub mod isolation;
pub mod launch;
pub mod record;
pub mod render;
pub mod session;
pub mod settings;
pub mod worktrunk;

pub use error::{BoardError, LaunchError, MintError};
pub use gate::ceiling_for_role;
pub use home::{
    Compacted, NewAgent, Place, check_selection, compacted, generated, new_agent, prepare,
    set_profile, show, start_worktrees, worktree_add, worktree_drop,
};
pub use isolation::Environment;
pub use launch::{
    DEFAULT_BUILD_CLAIM, DEFAULT_PROGRAM, Launch, Mode, TARGET_DIR_VAR, argv, card_prompt,
    claim_build_dir, override_start, parse_claim, with_card,
};
pub use record::{
    AgentRecord, DEFAULT_BOARD_SERVER, DEFAULT_BOARD_TIMEOUT_SECS, DEFAULT_COMPACTION_ALARM,
    DEFAULT_COMPACTION_WARN, DEFAULT_PERMISSION_MODE, Level, Notice, PERMISSION_MODES, Post, Stamp,
    State,
};
pub use render::{agents_md, shared_md_light, skill_md_light};
