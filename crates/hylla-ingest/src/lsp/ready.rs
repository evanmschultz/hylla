//! The refusal for a language server that never loaded the project.
//!
//! No edge is read from a server before it has loaded, so a server that says
//! it failed, or never says it is ready, ends the ingest. The refusal is the
//! user's to act on: it carries the server's own words, where readiness was
//! asked about, and everything this ingest knows about the server, so nothing
//! has to be reproduced to find the cause.

use std::fmt;
use std::time::Duration;

use bage::lsp::LspError;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::ArtifactRef;
use thiserror::Error;

/// A language server did not load the project, so nothing was read from it.
///
/// Rendered as a headline and then one fact per line, list items led by
/// `- `: every host shows a refusal that way, and a wall of text hides the
/// one line the reader needs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "`{language}` language server `{}` did not load `{artifact_id}@{branch}`: {} No edge was \
     read from it and nothing was published.\n{cause}\nThe server ran at:\n- {root}, a copy of \
     the declared branch{stderr}",
    Argv(command, args),
    Brief(cause)
)]
pub struct ServerNotLoaded {
    /// The artifact being ingested.
    pub artifact_id: String,
    /// The declared branch being ingested.
    pub branch: String,
    /// Parser language name.
    pub language: String,
    /// Executable as declared.
    pub command: String,
    /// Launch arguments as declared.
    pub args: Vec<String>,
    /// The workspace copy the server was rooted at.
    pub root: Utf8PathBuf,
    /// Why the server counts as not loaded.
    pub cause: NotLoaded,
    /// The server's recent stderr as bage reports it; empty when it wrote
    /// none. A server that fails often names the file and position only here.
    pub stderr: String,
}

/// Why a server counts as not loaded.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NotLoaded {
    /// The server's own status matched a declared failure rule.
    #[error("The server reported a failed load through `{method}`:\n- {message}")]
    Reported {
        /// The status notification that matched.
        method: String,
        /// The server's message, verbatim.
        message: String,
    },
    /// The server never became ready within the declared deadline.
    #[error(
        "The server last said:\n- {last_said}\nIt never became ready as declared:\n\
         - Ready signal: {awaited}\n- Asked at: {path}:{}:{}\n\
         - Deadline: ready_deadline_ms = {} ms",
        line + 1,
        character + 1,
        after.as_millis()
    )]
    NeverReady {
        /// The declared way this server's readiness is known.
        awaited: String,
        /// Root-relative file the readiness probe was about.
        path: Utf8PathBuf,
        /// Zero-based probe line.
        line: u32,
        /// Zero-based probe character, in UTF-16 code units.
        character: u32,
        /// What the server last said, verbatim: its latest status when a
        /// declared signal was unmet, otherwise its last answer or refusal.
        last_said: String,
        /// The declared ready deadline that expired.
        after: Duration,
    },
}

/// The cause as one sentence for the headline: a host shows the first line
/// before anything else, so the server's own short message belongs on it.
struct Brief<'a>(&'a NotLoaded);

impl fmt::Display for Brief<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            NotLoaded::NeverReady { .. } => f.write_str("it never became ready."),
            NotLoaded::Reported { message, .. } => {
                let said = message.split_whitespace().collect::<Vec<_>>().join(" ");
                let stop = if said.ends_with(['.', '!', '?']) {
                    ""
                } else {
                    "."
                };
                write!(f, "{said}{stop}")
            }
        }
    }
}

struct Argv<'a>(&'a str, &'a [String]);

impl fmt::Display for Argv<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)?;
        self.1.iter().try_for_each(|arg| write!(f, " {arg}"))
    }
}

/// The server one failure belongs to, as its session declared it.
pub(crate) struct Asked<'a> {
    /// Parser language name.
    pub(crate) language: &'a str,
    /// Executable as declared.
    pub(crate) command: &'a str,
    /// Launch arguments as declared.
    pub(crate) args: &'a [String],
    /// The declared way the server's readiness is known.
    pub(crate) readiness: &'a str,
}

/// The typed refusal when `failed` says the server never loaded; `None` for
/// every other failure, which stays the asking pass's own to report.
pub(crate) fn not_loaded(
    artifact: &ArtifactRef,
    root: &Utf8Path,
    asked: &Asked<'_>,
    failed: &LspError,
) -> Option<Box<ServerNotLoaded>> {
    let (cause, stderr) = match failed {
        LspError::ServerReported {
            method,
            message,
            stderr,
        } => (
            NotLoaded::Reported {
                method: method.clone(),
                message: message.clone(),
            },
            stderr,
        ),
        LspError::ReadyDeadline {
            path,
            line,
            character,
            after,
            last,
            stderr,
        } => (
            NotLoaded::NeverReady {
                awaited: asked.readiness.to_owned(),
                path: Utf8Path::new(path)
                    .strip_prefix(root)
                    .map_or_else(|_| Utf8PathBuf::from(path), Utf8Path::to_path_buf),
                line: *line,
                character: *character,
                last_said: last.clone(),
                after: *after,
            },
            stderr,
        ),
        _ => return None,
    };
    Some(Box::new(ServerNotLoaded {
        artifact_id: artifact.artifact_id.to_string(),
        branch: artifact.branch.to_string(),
        language: asked.language.to_owned(),
        command: asked.command.to_owned(),
        args: asked.args.to_vec(),
        root: root.to_owned(),
        cause,
        stderr: stderr.to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use bage::lsp::StderrTail;

    use super::*;

    fn asked<'a>(args: &'a [String], readiness: &'a str) -> Asked<'a> {
        Asked {
            language: "go",
            command: "gopls",
            args,
            readiness,
        }
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/app", "main").expect("artifact")
    }

    /// A deadline refusal names the declared signal, the artifact-relative
    /// probe position one-based, and the server's last words — and never
    /// blames the machine's load, which is not what a missing signal means.
    #[test]
    fn a_signal_that_never_arrived_names_the_signal_and_the_servers_last_words() {
        let args = ["-remote=auto".to_owned()];
        let failed = LspError::ReadyDeadline {
            path: "/ws/copy/cmd/main.go".into(),
            line: 4,
            character: 1,
            after: Duration::from_millis(1500),
            last: "window/showMessage has not reported {\"message\":\"Finished loading \
                   packages.\"}; latest: {\"message\":\"go.mod:6: syntax error\",\"type\":4}"
                .into(),
            stderr: StderrTail::default(),
        };
        let refusal = not_loaded(
            &artifact(),
            Utf8Path::new("/ws/copy"),
            &asked(
                &args,
                "`window/showMessage` reporting {\"message\":\"Finished\"}",
            ),
            &failed,
        )
        .expect("a ready deadline is a not-loaded refusal");
        assert_eq!(
            refusal.cause,
            NotLoaded::NeverReady {
                awaited: "`window/showMessage` reporting {\"message\":\"Finished\"}".into(),
                path: "cmd/main.go".into(),
                line: 4,
                character: 1,
                last_said: "window/showMessage has not reported {\"message\":\"Finished \
                            loading packages.\"}; latest: {\"message\":\"go.mod:6: syntax \
                            error\",\"type\":4}"
                    .into(),
                after: Duration::from_millis(1500),
            }
        );
        let text = refusal.to_string();
        for needle in [
            "`go` language server `gopls -remote=auto`",
            "did not load `github.com/me/app@main`: it never became ready. No edge",
            "- Ready signal: `window/showMessage` reporting",
            "- Asked at: cmd/main.go:5:2",
            "go.mod:6: syntax error",
            "ready_deadline_ms = 1500 ms",
            "/ws/copy",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
        assert!(!text.contains("less loaded"), "{text}");
    }

    /// A reported failure carries the server's message and its stderr, where
    /// the file and position of the cause are.
    #[test]
    fn a_reported_failure_carries_the_servers_message_and_stderr() {
        let failed = LspError::ServerReported {
            method: "experimental/serverStatus".into(),
            message: "Failed to load workspaces.".into(),
            stderr: StderrTail {
                text: "error: unclosed table\n --> Cargo.toml:1:9\n".into(),
                dropped_bytes: 0,
                captured: true,
            },
        };
        let refusal = not_loaded(
            &artifact(),
            Utf8Path::new("/ws/copy"),
            &asked(&[], "x"),
            &failed,
        )
        .expect("a reported failure is a not-loaded refusal");
        let text = refusal.to_string();
        assert_eq!(
            text.lines().next(),
            Some(
                "`go` language server `gopls` did not load `github.com/me/app@main`: Failed to \
                 load workspaces. No edge was read from it and nothing was published."
            ),
            "the server's message is on the first line a host shows"
        );
        for needle in [
            "through `experimental/serverStatus`:\n- Failed to load workspaces.",
            "Cargo.toml:1:9",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
    }

    /// Any other failure is the asking pass's own to report.
    #[test]
    fn a_failure_that_is_not_about_loading_is_left_to_the_pass() {
        let failed = LspError::Closed {
            method: "textDocument/definition".into(),
        };
        assert_eq!(
            not_loaded(&artifact(), Utf8Path::new("/ws"), &asked(&[], "x"), &failed),
            None
        );
    }
}
