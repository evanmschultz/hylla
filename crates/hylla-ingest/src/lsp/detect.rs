//! Refuses a code ingest whose declared language server cannot run, before any
//! store write.
//!
//! Which languages need a server, and which servers, is the caller's
//! declaration ([`LanguageServers`]), read from settings by the host: this
//! crate reads neither settings nor the environment. A language with a
//! declaration must have one runnable candidate; a language with none is
//! handled by its own declared rules and needs no server.
//!
//! Runnable is proven by spawning, never by the declaration existing or by
//! parsing `PATH`: only the OS knows whether a bare name resolves and executes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::process::{Command, Stdio};

use thiserror::Error;

/// One declared way to launch a language server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerCandidate {
    /// Executable, bare name or path, exactly as declared.
    pub command: String,
    /// Launch arguments, in order.
    pub args: Vec<String>,
    /// What the user runs to install `command`; `None` when none was declared.
    pub install_hint: Option<String>,
}

/// Every declared server, keyed by parser language name, candidates in try
/// order. Built by the caller from its registry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageServers {
    by_language: BTreeMap<String, Vec<ServerCandidate>>,
}

impl LanguageServers {
    /// Keys are ASCII-lowercased so a registry spelling matches the parser's
    /// lowercase language names. A language given twice keeps the later list,
    /// matching the registry's one-row-per-language upsert.
    pub fn new(declarations: impl IntoIterator<Item = (String, Vec<ServerCandidate>)>) -> Self {
        Self {
            by_language: declarations
                .into_iter()
                .map(|(language, candidates)| (language.to_ascii_lowercase(), candidates))
                .collect(),
        }
    }

    /// The candidates declared for `language`, if any.
    pub fn candidates(&self, language: &str) -> Option<&[ServerCandidate]> {
        self.by_language
            .get(&language.to_ascii_lowercase())
            .map(Vec::as_slice)
    }
}

/// The first runnable candidate of one language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedServer {
    /// Parser language name.
    pub language: String,
    /// The candidate that spawned.
    pub server: ServerCandidate,
}

/// A declared candidate that did not spawn.
///
/// Serializable because every host surface (CLI `--json`, MCP error data, the
/// FE wire) carries the refusal as data a caller branches on, never a string
/// it must parse for the install hint.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UnrunnableServer {
    /// Executable as declared.
    pub command: String,
    /// Declared install hint, if any.
    pub install_hint: Option<String>,
    /// The OS refusal, verbatim.
    pub cause: String,
}

/// No declared candidate of a walked code language can run.
#[derive(Debug, Clone, PartialEq, Eq, Error, serde::Serialize)]
#[error(
    "ingest refused: `{language}` code needs its declared language server and none can run; {}",
    Candidates(expected)
)]
pub struct LanguageServerMissing {
    /// Parser language name.
    pub language: String,
    /// Every declared candidate, in try order, with why it did not run.
    pub expected: Vec<UnrunnableServer>,
}

struct Candidates<'a>(&'a [UnrunnableServer]);

impl fmt::Display for Candidates<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, server) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "`{}` ({}): ", server.command, server.cause)?;
            match &server.install_hint {
                Some(hint) => write!(f, "install it with `{hint}`")?,
                None => write!(
                    f,
                    "no install hint declared; install `{}` on PATH or declare another server",
                    server.command
                )?,
            }
        }
        Ok(())
    }
}

/// For each of `languages` with a declaration, the first candidate that
/// spawns. Languages are checked in name order so the refusal is
/// deterministic; the first language with no runnable candidate refuses.
///
/// # Errors
/// [`LanguageServerMissing`] naming the language and every candidate tried.
pub fn detect<'a>(
    languages: impl IntoIterator<Item = &'a str>,
    servers: &LanguageServers,
) -> Result<Vec<DetectedServer>, LanguageServerMissing> {
    let languages: BTreeSet<String> = languages.into_iter().map(str::to_ascii_lowercase).collect();
    let mut detected = Vec::new();
    for language in languages {
        let Some(candidates) = servers.candidates(&language) else {
            continue;
        };
        let mut expected = Vec::new();
        let mut found = None;
        for candidate in candidates {
            match spawnable(candidate) {
                Ok(()) => {
                    found = Some(candidate.clone());
                    break;
                }
                Err(cause) => expected.push(UnrunnableServer {
                    command: candidate.command.clone(),
                    install_hint: candidate.install_hint.clone(),
                    cause,
                }),
            }
        }
        match found {
            Some(server) => detected.push(DetectedServer { language, server }),
            None => return Err(LanguageServerMissing { language, expected }),
        }
    }
    Ok(detected)
}

/// Spawns the candidate with no stdio and kills it at once: success of the
/// spawn is the whole proof. The child is always reaped so a probe never
/// leaves a zombie.
fn spawnable(candidate: &ServerCandidate) -> Result<(), String> {
    let mut child = Command::new(&candidate.command)
        .args(&candidate.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    child
        .kill()
        .map_err(|e| format!("spawned but could not be stopped: {e}"))?;
    child
        .wait()
        .map_err(|e| format!("spawned but could not be reaped: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABSENT: &str = "hylla-ingest-detect-absent-server";

    fn candidate(command: &str, args: &[&str], hint: Option<&str>) -> ServerCandidate {
        ServerCandidate {
            command: command.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            install_hint: hint.map(Into::into),
        }
    }

    #[test]
    fn absent_server_refuses_naming_command_and_hint() {
        let servers = LanguageServers::new([(
            "Rust".to_owned(),
            vec![candidate(ABSENT, &[], Some("cargo install it"))],
        )]);
        let err = detect(["rust"], &servers).expect_err("absent server refuses");
        assert_eq!(err.language, "rust");
        assert_eq!(err.expected.len(), 1);
        let text = err.to_string();
        assert!(text.contains(ABSENT), "{text}");
        assert!(
            text.contains("install it with `cargo install it`"),
            "{text}"
        );
    }

    #[test]
    fn absent_server_without_hint_still_says_install() {
        let servers =
            LanguageServers::new([("rust".to_owned(), vec![candidate(ABSENT, &[], None)])]);
        let text = detect(["rust"], &servers)
            .expect_err("absent server refuses")
            .to_string();
        assert!(text.contains(ABSENT) && text.contains("install"), "{text}");
    }

    #[test]
    fn first_runnable_candidate_in_declared_order_wins() {
        let servers = LanguageServers::new([(
            "python".to_owned(),
            vec![
                candidate(ABSENT, &[], Some("hint")),
                candidate("sleep", &["3600"], None),
                candidate("true", &[], None),
            ],
        )]);
        let detected = detect(["python"], &servers).expect("second candidate runs");
        assert_eq!(
            detected,
            [DetectedServer {
                language: "python".into(),
                server: candidate("sleep", &["3600"], None),
            }]
        );
    }

    #[test]
    fn undeclared_language_needs_no_server() {
        let servers =
            LanguageServers::new([("rust".to_owned(), vec![candidate(ABSENT, &[], None)])]);
        assert_eq!(detect(["markdown", "json"], &servers), Ok(vec![]));
    }
}
