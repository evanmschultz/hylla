//! The one integration test program of hylla-fe-api; each file here is a module of it.

mod content_runtime_reexport;
#[cfg(feature = "devserver")]
mod devserver_card_answer;
#[cfg(feature = "devserver")]
mod devserver_concept_seed;
#[cfg(feature = "devserver")]
mod devserver_gate;
#[cfg(feature = "devserver")]
mod devserver_refuses_serve;
#[cfg(feature = "devserver")]
mod devserver_routes_wired;
#[cfg(feature = "devserver")]
mod devserver_seed_fixture_dir;
#[cfg(feature = "devserver")]
mod devserver_shipped_workflows;
#[cfg(feature = "devserver")]
mod granularity_http;
#[cfg(feature = "work-board")]
mod lsp_handshake_declaration;
#[cfg(feature = "devserver")]
mod prompt_group_http;
#[cfg(feature = "devserver")]
mod search_wire_refusal;

#[cfg(feature = "devserver")]
fn devserver_command() -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_devserver"));
    // Fixtures must never read embedding keys from the developer's login shell.
    command.env_remove("SHELL");
    command
}

#[cfg(all(test, feature = "devserver"))]
mod tests {
    use super::devserver_command;
    use std::ffi::OsStr;

    #[test]
    fn devserver_command_excludes_the_login_shell_unless_supplied() {
        let shell = OsStr::new("SHELL");
        let mut command = devserver_command();
        assert_eq!(
            command.get_envs().find(|(key, _)| *key == shell),
            Some((shell, None))
        );
        command.env(shell, "fixture-shell");
        assert_eq!(
            command.get_envs().find(|(key, _)| *key == shell),
            Some((shell, Some(OsStr::new("fixture-shell"))))
        );
    }
}
