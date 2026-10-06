//! What a new terminal window's environment holds. An app opened from Finder, the Dock or
//! Spotlight inherits launchd's environment, never the one a person's shell startup files build,
//! so anything that must match their terminal is read from a shell started the way a terminal
//! starts one.

use std::collections::HashMap;
use std::process::Command;

use crate::modules::lsp::env::{capture_stdout, env0_pairs, parse_env0};

/// Printed around what the shell is asked for, each between NULs. Neither can be a variable,
/// which holds an `=`, so what the user's startup files print before or after is never read as
/// one.
const ENV_BEGIN: &[u8] = b"\0HYLLA-ENV-BEGIN\0";
const ENV_END: &[u8] = b"\0HYLLA-ENV-END\0";

/// Prints the whole environment.
pub(crate) const PRINT_ENV: &str = "/usr/bin/env -0";

/// `shell`, started the way a macOS terminal starts it and told to run `body` between the
/// markers.
pub(crate) fn terminal_shell(shell: &str, body: &str) -> Command {
    let mut cmd = Command::new(shell);
    // Interactive AND login, as Terminal, iTerm2 and Ghostty start it: zsh then reads
    // `~/.zprofile` and `~/.zshrc`, bash `~/.bash_profile`. A login shell that is not interactive
    // skips `~/.zshrc`, where most zsh users set PATH, and reports a PATH no terminal has.
    cmd.args([
        "-i",
        "-l",
        "-c",
        &format!(
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; {body}; \
             /usr/bin/printf '\\000%s\\000' HYLLA-ENV-END"
        ),
    ]);
    cmd
}

/// What `cmd` printed between the markers, or `None` without both.
fn between_markers(cmd: &mut Command) -> Option<Vec<u8>> {
    let out = capture_stdout(cmd, Some(ENV_END))?;
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let start = find(&out, ENV_BEGIN)? + ENV_BEGIN.len();
    let len = find(&out[start..], ENV_END)?;
    Some(out[start..start + len].to_vec())
}

/// The environment `cmd` prints between the markers.
pub(crate) fn read_terminal_env(cmd: &mut Command) -> Option<HashMap<String, String>> {
    parse_env0(&between_markers(cmd)?)
}

/// The environment a new terminal window has: its PATH, and the shell it runs.
pub(crate) fn terminal_env() -> Option<HashMap<String, String>> {
    let shell = crate::modules::pty::shell_init::login_shell_path();
    read_terminal_env(&mut terminal_shell(&shell, PRINT_ENV))
}

/// A command printing the environment's entries for `names`, so the rest of what a person's shell
/// holds mostly stays in it. Not all of it: `grep` matches `^` after any newline, so a variable
/// whose value holds a newline then `NAME=` is printed whole, and only [`terminal_vars`]'s name
/// check keeps it out. `None` when a name is not a plain variable name: the shell would read it as
/// code.
fn print_only(names: &[&str]) -> Option<String> {
    let plain = |name: &&str| {
        let mut bytes = name.bytes();
        bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    if names.is_empty() || !names.iter().all(plain) {
        return None;
    }
    Some(format!(
        "/usr/bin/env -0 | /usr/bin/grep -z -E '^({})='",
        names.join("|")
    ))
}

/// The values `names` have in `shell` started as a terminal starts it, and nothing else from its
/// environment. A name it does not set is absent from the map. `None` when the shell printed
/// nothing readable, or a name is not a plain variable name.
pub(crate) fn terminal_vars(shell: &str, names: &[&str]) -> Option<HashMap<String, String>> {
    let body = print_only(names)?;
    let printed = env0_pairs(&between_markers(&mut terminal_shell(shell, &body))?);
    Some(
        printed
            .into_iter()
            .filter(|(name, _)| names.contains(&name.as_str()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_without_both_markers_is_not_an_environment() {
        let mut no_end = Command::new("/bin/sh");
        no_end.args([
            "-c",
            "/usr/bin/printf '\\000%s\\000' HYLLA-ENV-BEGIN; /usr/bin/env -0",
        ]);
        assert_eq!(read_terminal_env(&mut no_end), None);
        let mut bare = Command::new("/bin/sh");
        bare.args(["-c", "/usr/bin/env -0"]);
        assert_eq!(read_terminal_env(&mut bare), None);
    }

    /// A name is pasted into the shell's command line, so anything but a plain name is refused
    /// before a shell starts.
    #[test]
    fn only_plain_variable_names_reach_the_shell() {
        assert!(print_only(&["APNS_KEY_ID", "_X1", "lower_ok"]).is_some());
        for bad in [
            "",
            "1ABC",
            "A-B",
            "A B",
            "A;touch x",
            "A$(x)",
            "A|B",
            "A'B",
            "A=B",
        ] {
            assert_eq!(print_only(&["OK", bad]), None, "{bad:?}");
        }
        assert_eq!(print_only(&[]), None);
        assert_eq!(terminal_vars("/bin/sh", &["A;B"]), None);
    }

    /// The shell is asked for the named variables only; every other one it holds stays in it.
    #[test]
    fn only_the_named_variables_come_back_from_the_shell() {
        let mut cmd = terminal_shell(
            "/bin/sh",
            &print_only(&["HYLLA_TV_A", "HYLLA_TV_C"]).unwrap(),
        );
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HYLLA_TV_A", "a value\nwith a newline and = sign")
            .env("HYLLA_TV_AB", "a longer name sharing the prefix")
            .env("HYLLA_TV_B", "not asked for")
            .env("HYLLA_TV_C", "");
        let printed = env0_pairs(&between_markers(&mut cmd).expect("both markers"));
        assert_eq!(
            printed,
            HashMap::from([
                (
                    "HYLLA_TV_A".to_owned(),
                    "a value\nwith a newline and = sign".to_owned()
                ),
                ("HYLLA_TV_C".to_owned(), String::new()),
            ])
        );
    }

    /// A stand-in for a login shell whose environment is exactly `env`, so nothing the test
    /// process inherited reaches it. It skips the terminal flags and runs the command it is given.
    #[cfg(unix)]
    fn fake_shell(dir: &std::path::Path, env: &[&str]) -> String {
        use std::os::unix::fs::PermissionsExt as _;
        let quoted: Vec<String> = env.iter().map(|pair| format!("'{pair}'")).collect();
        let script = format!(
            "#!/bin/sh\nwhile [ \"$#\" -gt 0 ] && [ \"$1\" != -c ]; do shift; done\n\
             exec /usr/bin/env -i PATH=/usr/bin:/bin {} /bin/sh \"$@\"\n",
            quoted.join(" ")
        );
        let path = dir.join("fake-shell");
        std::fs::write(&path, script).expect("write the shell");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path.to_str().expect("utf-8").to_owned()
    }

    /// Another variable whose value holds a newline then an asked name and `=` never comes back as
    /// that name, nor as itself: `grep` lets its whole entry through, and the name check drops it.
    #[cfg(unix)]
    #[test]
    fn a_value_holding_an_asked_name_after_a_newline_never_comes_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let decoy = "HYLLA_TV_OTHER=x\nAPNS_KEY_ID=from-another-value";
        for (set, want) in [
            (
                vec![decoy, "APNS_KEY_ID=from-the-shell"],
                HashMap::from([("APNS_KEY_ID".to_owned(), "from-the-shell".to_owned())]),
            ),
            (vec![decoy], HashMap::new()),
        ] {
            let shell = fake_shell(dir.path(), &set);

            // Where grep lets the decoy through, the name check is what drops it.
            #[cfg(target_os = "macos")]
            {
                let raw = env0_pairs(
                    &between_markers(&mut terminal_shell(
                        &shell,
                        &print_only(&["APNS_KEY_ID"]).expect("plain"),
                    ))
                    .expect("both markers"),
                );
                assert!(
                    raw.contains_key("HYLLA_TV_OTHER"),
                    "grep printed the decoy, so this test reaches the name check"
                );
            }

            assert_eq!(terminal_vars(&shell, &["APNS_KEY_ID"]), Some(want));
        }
    }
}
