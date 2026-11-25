//! The process-wide logging seam, held in ONE crate because a per-host filter
//! drifts out of step with its siblings.
//!
//! The guarantee is refusal on the slot THIS bridge needs, narrower than
//! exclusive ownership. An already-claimed tracing dispatcher refuses both
//! bridges by type
//! (`the_devserver_seam_refuses_when_the_tracing_dispatcher_is_already_claimed`,
//! `the_desktop_seam_refuses_when_the_tracing_dispatcher_is_already_claimed`);
//! an already-claimed `log` logger refuses the `Capture` bridge while the
//! declared filter stays live
//! (`the_devserver_seam_refuses_when_the_log_logger_is_already_claimed`), and
//! the `Leave` bridge installs anyway
//! (`the_tauri_seam_installs_over_an_already_claimed_log_logger`).
//!
//! A record on the selected sink reaches no other stream
//! (`the_stderr_sink_writes_no_record_to_stdout`,
//! `the_stdout_sink_writes_no_record_to_stderr`).
//!
//! A host may HOLD a named target at a level whatever the declaration says
//! ([`HeldTarget`], [`init_logging_held`]), for a dependency whose verbose
//! records carry what no log may hold. The hold is a filter composed with the
//! declared one, so no directive lifts it, a more specific one included
//! (`a_more_specific_directive_does_not_lift_a_hold`). It is never silent:
//! when the declaration would have admitted the held target above its level,
//! one WARN record names the target, the level and the reason
//! (`a_held_target_is_cut_above_its_level_while_others_keep_the_declared_one`).
//!
//! Placement, measured not gate-enforced:
//! `cargo tree -e normal -i tracing-subscriber --workspace` reports `hylla-log`
//! as the sole workspace parent on the normal edge, and
//! `cargo tree -e normal -i axum --workspace` puts `axum` under `hylla-fe-api`.

/// Floor that keeps a NO-SILENT-CAPS report visible.
///
/// The embeddings guard reports partitions and over-cap fallbacks at WARN;
/// `tracing_subscriber`'s own env-filter default admits ERROR only, so an unset
/// `RUST_LOG` would turn every reported cap into a silent one.
///
/// HARDCODES-NOTHING: a compiled fallback is legitimate only because it is the
/// floor an ABSENT declaration falls back to, and the operator overrides it
/// with `RUST_LOG`. It decides nothing the operator declared.
const DEFAULT_LOG_DIRECTIVE: &str = "info";

/// Whether the host claims the `log` crate's process-global logger.
///
/// Not a preference: on the desktop host `tauri-plugin-log` owns `log`, and a
/// second claim makes its plugin setup return `Err`, which Tauri turns into a
/// startup panic. The devserver owns `log` itself and wants `log` records in
/// its `tracing` stream.
pub enum LogBridge {
    /// Route `log` records into `tracing`; refuses if `log` is already taken.
    Capture,
    /// Leave `log` alone entirely.
    Leave,
}

/// Which standard stream formatted records land on.
///
/// Not cosmetic: the CLI host serves MCP over stdio, where stdout carries the
/// JSON-RPC stream, so a single formatted record there corrupts the protocol.
/// The FE hosts have no protocol on stdout, and the devserver's e2e readiness
/// probe reads what it prints there.
pub enum LogSink {
    /// The stream the FE hosts already publish on.
    Stdout,
    /// The only stream safe beside a stdio protocol.
    Stderr,
}

/// A log seam refusal. Never a fallback — the operator's declaration is either
/// honoured or the process fails. The one narrowing is a target the host holds
/// ([`HeldTarget`]), and a WARN record tells it.
#[derive(Debug, thiserror::Error)]
pub enum LogInitError {
    /// `RUST_LOG` is present but unreadable.
    #[error("RUST_LOG could not be read: {0}")]
    Declaration(#[from] hylla_config::ConfigError),
    /// `RUST_LOG` parsed to nothing usable.
    ///
    /// The parser's text never names the offending directive - tracing-subscriber
    /// `filter/directive.rs:414-424` renders each rejection kind without the
    /// declaration - so the DECLARATION is carried beside it. Without it the
    /// operator learns only that something in the value was wrong.
    #[error("RUST_LOG={declared:?} is not a valid tracing filter: {parse_error}")]
    Directive {
        declared: String,
        parse_error: String,
    },
    /// Something already owns the slot this host needs.
    ///
    /// What survives the refusal differs by bridge, so each arm supplies its
    /// own text rather than one message that is false on the other path.
    #[error("{0}")]
    AlreadyInstalled(String),
}

/// Filter plus whether the declaration was present-but-blank.
#[derive(Debug)]
struct ResolvedFilter {
    filter: tracing_subscriber::EnvFilter,
    declared_blank: bool,
    /// The declaration as the parser saw it, trimmed per segment; `None` when
    /// the compiled default stands.
    parsed: Option<String>,
}

/// A target the host holds at a level, whatever `RUST_LOG` declares.
///
/// It names the target and every target under it (`target::…`), never a
/// sibling that only shares its first letters (`rmcpx` is not under `rmcp`).
/// Only events are held: a held target's spans stay as declared.
#[derive(Debug, Clone, Copy)]
pub struct HeldTarget {
    /// A module path, as a record's target names it.
    pub target: &'static str,
    /// The most verbose level of the target's events that reaches the sink.
    pub at_most: tracing::Level,
    /// Why the host holds it, written in the WARN record that tells the hold.
    pub because: &'static str,
}

impl HeldTarget {
    /// Whether `target` is this target or one under it.
    fn covers(&self, target: &str) -> bool {
        target
            .strip_prefix(self.target)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
    }

    /// Whether the hold drops a record of this metadata.
    fn holds(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.is_event() && *metadata.level() > self.at_most && self.covers(metadata.target())
    }
}

/// How far a declaration reaches into a held target.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    /// It admits nothing of the target above the held level.
    Within,
    /// It admits some of the target above the held level.
    Beyond,
    /// It carries a directive whose reach the seam cannot judge.
    Unjudged,
}

/// The level one step more verbose than `level`; none above TRACE.
fn more_verbose(level: tracing::Level) -> Option<tracing::Level> {
    use tracing::Level;
    [
        Level::ERROR,
        Level::WARN,
        Level::INFO,
        Level::DEBUG,
        Level::TRACE,
    ]
    .into_iter()
    .find(|candidate| *candidate > level)
}

/// How far `parsed`, a declaration the env filter accepted, reaches into `held`.
///
/// `Targets` parses the same static directives the env filter does, but it
/// reads a span segment as part of the target's name (tracing-subscriber
/// 0.3.23 `filter/directive.rs:341` splits only at `[{`) and never matches a
/// field directive by target (`:187`), so a declaration carrying either is
/// not judged.
///
/// A directive reaches the held subtree in one of two ways. It names the held
/// target, a prefix of it, or no target at all: then `would_enable` on the held
/// target picks the one that governs it there. Or it names a target inside
/// the subtree: then it governs that target itself, since no longer directive
/// can match a shorter name. A directive that is a prefix of `target::` but
/// longer than `target` (`rmcp:`) governs `target::`.
fn reach_into_hold(parsed: &str, held: &HeldTarget) -> Reach {
    let Some(above) = more_verbose(held.at_most) else {
        return Reach::Within;
    };
    if parsed.contains(['[', '{']) {
        return Reach::Unjudged;
    }
    let Ok(targets) = parsed.parse::<tracing_subscriber::filter::Targets>() else {
        return Reach::Unjudged;
    };
    let nested = format!("{}::", held.target);
    let mut probes: Vec<&str> = vec![held.target];
    probes.extend(targets.iter().filter_map(|(directive, _)| {
        if held.covers(directive) {
            Some(directive)
        } else if directive.len() > held.target.len() && nested.starts_with(directive) {
            Some(nested.as_str())
        } else {
            None
        }
    }));
    if probes
        .iter()
        .any(|probe| targets.would_enable(probe, &above))
    {
        Reach::Beyond
    } else {
        Reach::Within
    }
}

/// The words of the WARN record a hold is owed, or `None` when the
/// declaration stays within it. No declaration, or a blank one, stands on the
/// compiled default, which the host chose, so it is owed nothing.
fn hold_notice(declared: Option<&str>, parsed: Option<&str>, held: &HeldTarget) -> Option<String> {
    // The declaration itself is never repeated: a field directive can carry private text.
    let (Some(_), Some(parsed)) = (declared, parsed) else {
        return None;
    };
    let HeldTarget {
        target,
        at_most,
        because,
    } = held;
    match reach_into_hold(parsed, held) {
        Reach::Within => None,
        Reach::Beyond => Some(format!(
            "RUST_LOG admits {target} records more verbose than {at_most}; {target} is held at {at_most}: {because}"
        )),
        Reach::Unjudged => Some(format!(
            "RUST_LOG carries a directive whose reach into {target} cannot be judged; {target} is held at {at_most} whatever it admits: {because}"
        )),
    }
}

/// Writes a hold's notice as one WARN record.
///
/// The declaration may admit no record of this crate (`rmcp::service=trace`
/// names only that target), and a hold the operator is never told of is a
/// silent cap, so then the same words go to the host's sink unformatted.
fn tell_hold(notice: &str, on_stderr: bool) {
    if tracing::event_enabled!(tracing::Level::WARN) {
        tracing::warn!("{notice}");
    } else if on_stderr {
        eprintln!("WARN {}: {notice}", module_path!());
    } else {
        println!("WARN {}: {notice}", module_path!());
    }
}

/// A declaration carrying no directive at all.
///
/// Same split as the parser, blank PER SEGMENT by trim where the parser drops
/// only the EMPTY segment (tracing-subscriber 0.3.23
/// `filter/env/builder.rs:175`) — a deliberate superset, so a declaration
/// carrying no directive falls back whether the parser would empty it (`","`)
/// or reject it (`" , "`). The two are not one outcome: `","` parses to a
/// filter holding no directive, which drops every event with no error, while
/// `" , "` is refused outright. The fallback covers both.
fn declaration_is_blank(declared: &str) -> bool {
    !declared
        .split(',')
        .any(|segment| !segment.trim().is_empty())
}

/// Builds the filter from an EXPLICIT declaration, so every arm is reachable
/// without touching process env.
///
/// A declaration yielding ZERO directives drops every event — the silent cap
/// this seam exists to prevent — so it falls back to the compiled default and
/// is reported. That is `""`, whitespace, and equally `","` or `" , "`: with
/// EVERY segment blank the parser would empty the first and REJECT the second,
/// and the fallback covers both. A blank segment beside real directives never
/// reaches the parser at all — see below.
///
/// Each segment is trimmed before the parser sees it, so the parser judges the
/// same value this classification judged. The parser half-trims: it walks the
/// TRIMMED segment but slices the UNTRIMMED one (tracing-subscriber 0.3.23
/// `filter/env/directive.rs:143` against `:215`/`:228`), so `" info"` fails
/// `LevelFilter::from_str` and falls back to a TARGET named `" info"` at TRACE —
/// a target no realistic module path starts with, admitting nothing, with no
/// error. A leading space would turn a declared LEVEL into silence.
/// `hylla_config` hands the declaration back verbatim, so this is the sole
/// owner of that semantics.
/// A segment carrying no directive is not a declaration, so a whitespace-only
/// one beside real directives is dropped here rather than reaching a parser
/// that keeps it (`filter/env/builder.rs:175` drops only the EMPTY segment) and
/// then fails the whole value on it (`directive.rs:234`).
///
/// NOT CAUGHT, and deliberately: a syntactically valid directive naming a
/// target nothing emits (`RUST_LOG=garbage` parses as that target at TRACE)
/// installs a filter that drops everything else. It is indistinguishable from
/// a correct declaration for a target that is merely quiet, so it is the
/// operator's declaration and is enforced as declared.
fn default_log_filter_from(declared: Option<&str>) -> Result<ResolvedFilter, LogInitError> {
    let blank = |declared_blank| ResolvedFilter {
        filter: tracing_subscriber::EnvFilter::new(DEFAULT_LOG_DIRECTIVE),
        declared_blank,
        parsed: None,
    };
    match declared {
        None => Ok(blank(false)),
        Some(v) if declaration_is_blank(v) => Ok(blank(true)),
        Some(v) => {
            let trimmed = v
                .split(',')
                .map(str::trim)
                .filter(|segment| !segment.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            tracing_subscriber::EnvFilter::try_new(&trimmed)
                .map(|filter| ResolvedFilter {
                    filter,
                    declared_blank: false,
                    parsed: Some(trimmed),
                })
                .map_err(|e| LogInitError::Directive {
                    declared: v.to_string(),
                    parse_error: e.to_string(),
                })
        }
    }
}

fn init_logging_with(
    declared: Option<&str>,
    bridge: LogBridge,
    sink: LogSink,
) -> Result<(), LogInitError> {
    init_logging_held_with(declared, bridge, sink, &[])
}

fn init_logging_held_with(
    declared: Option<&str>,
    bridge: LogBridge,
    sink: LogSink,
    held: &[HeldTarget],
) -> Result<(), LogInitError> {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    let resolved = default_log_filter_from(declared)?;
    let notices: Vec<String> = held
        .iter()
        .filter_map(|target| hold_notice(declared, resolved.parsed.as_deref(), target))
        .collect();
    let on_stderr = matches!(sink, LogSink::Stderr);
    // Boxed so both arms are ONE subscriber type: the writer decides where every
    // record lands, and a per-arm subscriber type would need the install and the
    // refusal texts duplicated per sink, which is where the two would drift.
    let writer = match sink {
        LogSink::Stdout => tracing_subscriber::fmt::writer::BoxMakeWriter::new(std::io::stdout),
        LogSink::Stderr => tracing_subscriber::fmt::writer::BoxMakeWriter::new(std::io::stderr),
    };
    // A global filter, not a per-layer one: the hold binds every sink this
    // subscriber carries, and a callsite it refuses is never interested, so a
    // held record's fields are never formatted. Bridged `log` records meet it
    // too: tracing-log 0.2.0 asks `enabled` with the record's own target
    // (`lib.rs:168-169`) before it dispatches on its static `log` callsite.
    let held_here = held.to_vec();
    let hold = tracing_subscriber::filter::filter_fn(move |metadata| {
        !held_here.iter().any(|target| target.holds(metadata))
    });
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(resolved.filter)
        .with_writer(writer)
        .finish()
        .with(hold);
    match bridge {
        // `try_init` claims the dispatcher slot FIRST and bridges `log` after
        // (tracing-subscriber 0.3.23 `util.rs:62` then `:69-74`), so WHICH slot
        // was already taken decides what survives the refusal. `TryInitError`
        // is opaque — one `Box<dyn Error>` over both — so the arm cannot branch
        // on it and names both outcomes, leaving the appended source Display
        // (`util.rs:137-142`, the inner error verbatim) to say which happened.
        LogBridge::Capture => subscriber.try_init().map_err(|e| {
            LogInitError::AlreadyInstalled(format!(
                "a global logger is already installed: either the tracing dispatcher slot was taken, in which case nothing this call built is installed and the declared filter is discarded, or only the `log` bridge was refused, leaving the declared filter live and `log` records unbridged; the error below names which: {e}"
            ))
        })?,
        LogBridge::Leave => tracing::subscriber::set_global_default(subscriber).map_err(|e| {
            LogInitError::AlreadyInstalled(format!(
                "a tracing subscriber is already installed, so nothing this call built is installed and the declared filter is discarded: {e}"
            ))
        })?,
    }
    if resolved.declared_blank {
        // The blank arm always installs the compiled info default, which admits
        // WARN, so the installed filter cannot swallow this.
        tracing::warn!("RUST_LOG is set but blank; using the compiled default");
    }
    for notice in &notices {
        tell_hold(notice, on_stderr);
    }
    Ok(())
}

/// Install the process-wide subscriber, on the stream the host names.
///
/// WHY IT LIVES HERE: all three hosts install logging, `app/src-tauri` takes no
/// `tracing-subscriber` dependency and reaches it only through this crate, and
/// a per-host filter drifts — one host would keep dropping the warnings
/// another shows.
///
/// WHY `RUST_LOG` AND NOT A CASCADE KEY: it is the declaration every Rust
/// logging stack already reads, and it must be usable BEFORE any layer stack
/// is built — the devserver resolves its cascade after this call, so a
/// `logging.directive` key could not configure the logging of its own
/// resolution. A cascade key layered ABOVE `RUST_LOG` is owed once a host
/// wants a persisted, per-profile filter; it is DEFERRED, not designed away,
/// and nothing here forecloses it.
///
/// HOW EACH HOST DELIVERS A REFUSAL, which differs because each has a
/// different surface a human can actually read. The desktop app writes this
/// error's `Display` to a file under the hylla-config-resolved data root, names
/// that file on stderr and exits non-zero — a windowless launch has no terminal
/// to read, and a dialog plugin needs an `AppHandle` that exists only after
/// `Builder::run`, which the app has not yet reached. The devserver prints the
/// `Display` on stderr and exits non-zero, always, because it is launched from
/// the terminal that shows it. The CLI does the same, always, and its stderr is
/// the only stream it may use: `serve` speaks MCP on stdout.
///
/// RESIDUAL: when the desktop's data root does not resolve or the write fails,
/// only stderr carries the refusal, which a windowless launch cannot read.
///
/// RESIDUAL: the desktop host takes [`LogSink::Stdout`], so a bundled `.app`
/// launched without a terminal formats installed RECORDS to a stdout no user
/// reads. Routing them to a durable target is not fixed here.
pub fn init_logging_to(bridge: LogBridge, sink: LogSink) -> Result<(), LogInitError> {
    init_logging_with(
        hylla_config::resolve_log_directive()?.as_deref(),
        bridge,
        sink,
    )
}

/// [`init_logging_to`], with targets the host holds at a level whatever
/// `RUST_LOG` declares.
///
/// The hold is a filter composed with the declared one: a record passes only
/// when both admit it, so no directive lifts a hold, a more specific one
/// (`rmcp::service=trace`) included. After the install, each hold the
/// declaration would have admitted more of is told in one WARN record naming
/// the target, its level and `because`; a declaration this seam cannot judge
/// (a span or field directive) is told too. With no declaration, or a blank
/// one, nothing is told: the compiled default is the host's own choice.
pub fn init_logging_held(
    bridge: LogBridge,
    sink: LogSink,
    held: &[HeldTarget],
) -> Result<(), LogInitError> {
    init_logging_held_with(
        hylla_config::resolve_log_directive()?.as_deref(),
        bridge,
        sink,
        held,
    )
}

/// [`init_logging_to`] on stdout — the seam's whole contract, including how a
/// refusal reaches a human, is documented there.
///
/// Exists because both FE host call sites name only the bridge, and a stream
/// they never chose does not belong in their argument lists.
pub fn init_logging(bridge: LogBridge) -> Result<(), LogInitError> {
    init_logging_to(bridge, LogSink::Stdout)
}

#[cfg(test)]
mod logging_tests {
    use super::*;

    /// Stands in for `tauri-plugin-log`: only its OWNERSHIP of the `log`
    /// logger matters here, never what it does with a record.
    struct NoopLogger;

    impl log::Log for NoopLogger {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            false
        }
        fn log(&self, _: &log::Record<'_>) {}
        fn flush(&self) {}
    }

    /// Marks the child re-spawn, carrying the NAME of the test whose body is to
    /// run. The child branch requires equality, so an ambient value — a stray
    /// export, a runner env file — matches no test and leaves every one of them
    /// on the parent branch instead of racing three global-slot bodies through
    /// one process.
    const OWN_PROCESS: &str = "HYLLA_LOG_TEST_CHILD";

    /// Carries the parent's freshly minted token to the child.
    const MINTED_TOKEN: &str = "HYLLA_LOG_TEST_TOKEN";

    /// Generous: it exists to turn a child that never exits into a failure
    /// carrying its output, never to bound how long a passing child may take.
    const CHILD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

    /// A declaration minted for THIS run.
    ///
    /// A test declaring a compiled constant is satisfied by an implementation
    /// that installs that same constant in place of the operator's value; the
    /// two are only distinguishable against a target no compiled string can
    /// name. The sibling carries a DIFFERENT prefix because a directive matches
    /// targets by `starts_with` (tracing-subscriber 0.3.23
    /// `filter/directive.rs:250`), so a suffixed sibling would be admitted by
    /// the declaration itself and could never be asserted denied.
    struct Minted {
        target: String,
        sibling: String,
    }

    impl Minted {
        fn from_token(token: &str) -> Self {
            Self {
                target: format!("hylla_probe_{token}"),
                sibling: format!("hylla_sibling_{token}"),
            }
        }

        /// TRACE: no compiled fallback in this file reaches it.
        fn declaration(&self) -> String {
            format!("{}=trace", self.target)
        }
    }

    /// Unique per spawn: the pid separates concurrent runners, the nanosecond
    /// clock separates spawns within one.
    fn mint_token() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos();
        format!("{}_{nanos}", std::process::id())
    }

    /// A callsite for metadata minted at RUNTIME.
    ///
    /// `event_enabled!` builds its metadata in a `static`, so its target must be
    /// a compiled literal — the one thing a declaration minted this run can
    /// never be. `Metadata`'s target is BORROWED (tracing-core 0.1.36
    /// `metadata.rs:252-261`), so only the `FieldSet` needs a `'static`
    /// callsite; and a static directive is matched on target and level alone
    /// (tracing-subscriber `filter/directive.rs:138-144`), so one shared
    /// callsite cannot serve one target's answer for another.
    static PROBE_CALLSITE: tracing::callsite::DefaultCallsite =
        tracing::callsite::DefaultCallsite::new(&PROBE_METADATA);

    static PROBE_METADATA: tracing::Metadata<'static> = tracing::Metadata::new(
        "hylla_log_probe",
        "hylla_log_probe",
        tracing::Level::TRACE,
        None,
        None,
        None,
        tracing::field::FieldSet::new(&[], tracing::callsite::Identifier(&PROBE_CALLSITE)),
        tracing::metadata::Kind::EVENT,
    );

    /// Whether the INSTALLED dispatcher admits `target` at `level`.
    fn installed_admits(target: &str, level: tracing::Level) -> bool {
        let probe = tracing::Metadata::new(
            "hylla_log_probe",
            target,
            level,
            None,
            None,
            None,
            tracing::field::FieldSet::new(&[], tracing::callsite::Identifier(&PROBE_CALLSITE)),
            tracing::metadata::Kind::EVENT,
        );
        tracing::dispatcher::get_default(|dispatch| dispatch.enabled(&probe))
    }

    /// The INSTALLED filter is the one this run declared, both halves.
    ///
    /// Neither half alone discriminates: admission is also what a
    /// trace-everything filter answers, and denial is also what an install of
    /// nothing answers. Shared rather than restated per test because a restated
    /// pair drifts to one half. `context` is what the caller observed this claim
    /// against, so a failure carries the evidence the caller already holds. The
    /// denial ranges over every level because a filter admitting the sibling at
    /// any one of them is already wider than the declaration, and a level-keyed
    /// widening hides from a sample taken at one point of the range.
    fn the_installed_filter_is_the_minted_declaration(minted: &Minted, context: &str) {
        assert!(
            installed_admits(&minted.target, tracing::Level::TRACE),
            "the installed filter denies the target this run declared, so it is a filter built from something other than the declaration: {context}"
        );
        for level in [
            tracing::Level::ERROR,
            tracing::Level::WARN,
            tracing::Level::INFO,
            tracing::Level::DEBUG,
            tracing::Level::TRACE,
        ] {
            assert!(
                !installed_admits(&minted.sibling, level),
                "the installed filter admits at {level} a target the declaration never named, so it is wider than the declaration and the admission above holds whatever was installed: {context}"
            );
        }
    }

    /// The child's half of [`in_its_own_process`].
    struct OwnProcess {
        minted: Minted,
        completed: String,
    }

    impl OwnProcess {
        /// The parent requires this line, and the body must be what prints it:
        /// a print the HELPER makes after `body()` survives an emptied body, so
        /// it would say only that the closure was called.
        fn finished(&self) {
            println!("{}", self.completed);
        }
    }

    /// Runs `body` in a CHILD copy of this test binary, so a test that claims a
    /// process-global slot owns that slot by construction rather than by the
    /// runner's grace.
    ///
    /// `log`'s logger and tracing's dispatcher are both one-shot per process, so
    /// the second claimant dies at SETUP where every runner shares a process.
    /// Process-per-test hides that, which makes the premise a declaration no
    /// test can check; self-spawning makes it a property.
    ///
    /// The child's filter is derived from the closure's type name, which carries
    /// the defining function's path, so renaming the test moves the spawn with
    /// it. A libtest filter matching nothing still exits 0 — a silent skip — so
    /// the child brackets its body with sentinels and the parent requires both.
    fn in_its_own_process<F: FnOnce(&OwnProcess)>(body: F) {
        in_its_own_process_checking(body, |_, _, _| {});
    }

    /// [`in_its_own_process`] plus a check the PARENT runs over the child's two
    /// captured streams, holding the same minted values the child got.
    ///
    /// WHICH stream a record landed on is invisible from inside the child — the
    /// parent holds the pipes — so a sink claim has no other oracle.
    fn in_its_own_process_checking<F, C>(body: F, streams: C)
    where
        F: FnOnce(&OwnProcess),
        C: FnOnce(&Minted, &str, &str),
    {
        let rendered = std::any::type_name::<F>();
        let defined_in = rendered
            .strip_suffix("::{{closure}}")
            .unwrap_or_else(|| panic!("{rendered} no longer names the function that defined it"));
        let name = defined_in
            .split_once("::")
            .unwrap_or_else(|| panic!("{defined_in} carries no crate prefix to strip"))
            .1;
        let entered = format!("{OWN_PROCESS} entered {name}");
        let completed = format!("{OWN_PROCESS} completed {name}");

        if std::env::var(OWN_PROCESS).as_deref() == Ok(name) {
            let token = std::env::var(MINTED_TOKEN)
                .unwrap_or_else(|e| panic!("the parent mints {MINTED_TOKEN} per spawn: {e}"));
            println!("{entered}");
            body(&OwnProcess {
                minted: Minted::from_token(&token),
                completed,
            });
            return;
        }

        let token = mint_token();
        let minted = Minted::from_token(&token);
        let exe = std::env::current_exe().expect("a running test binary has a path");
        let mut child = std::process::Command::new(&exe)
            .args(["--exact", name, "--nocapture"])
            .env(OWN_PROCESS, name)
            .env(MINTED_TOKEN, &token)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("could not re-spawn {exe:?} for {name}: {e}"));

        // Polled, never blocked on: an unbounded wait turns a child stuck on a
        // contended global into a hung gate reporting nothing. One test's
        // `--nocapture` output stays far inside the pipe buffer, so draining
        // only after exit cannot itself stall the child.
        let deadline = std::time::Instant::now() + CHILD_DEADLINE;
        let exited = loop {
            let polled = child.try_wait().expect("a spawned child can be polled");
            match polled {
                Some(status) => break Some(status),
                None if std::time::Instant::now() >= deadline => {
                    // Already failing; a kill error here would replace the
                    // child's captured output with a less useful message.
                    let _ = child.kill();
                    break None;
                }
                None => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };

        let done = child
            .wait_with_output()
            .unwrap_or_else(|e| panic!("could not read {name}'s output: {e}"));
        let out = String::from_utf8_lossy(&done.stdout);
        let err = String::from_utf8_lossy(&done.stderr);
        let status = exited.unwrap_or_else(|| {
            panic!(
                "{name} was still running after {CHILD_DEADLINE:?} and was killed:\n{out}\n{err}"
            )
        });
        assert!(
            status.success(),
            "{name} failed in its own process ({status}):\n{out}\n{err}"
        );
        assert!(
            out.contains(&entered),
            "{name} never ran: a libtest filter matching nothing exits 0:\n{out}\n{err}"
        );
        assert!(
            out.contains(&completed),
            "{name} never reached the end of its body, so what it asserted is unknown:\n{out}\n{err}"
        );
        streams(&minted, &out, &err);
    }

    fn claim_the_log_logger() {
        log::set_boxed_logger(Box::new(NoopLogger))
            .expect("the body runs in its own process, so `log` is free here");
    }

    #[test]
    fn the_tauri_seam_installs_over_an_already_claimed_log_logger() {
        in_its_own_process(|run| {
            claim_the_log_logger();

            init_logging_with(None, LogBridge::Leave, LogSink::Stdout)
                .expect("the desktop host must never contest tauri-plugin-log for `log`");

            assert!(
                tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                "the installed filter drops the embeddings guard's partition report: a silent cap"
            );

            run.finished();
        });
    }

    /// The desktop's REAL ordering: `app/src-tauri` installs this seam BEFORE
    /// `tauri-plugin-log` registers, so `log` is free when `Leave` runs.
    /// `the_tauri_seam_installs_over_an_already_claimed_log_logger` pre-claims
    /// `log`, the inverse ordering, so it cannot see a `Leave` arm that started
    /// claiming `log` itself — such an arm keeps the suite green and panics the
    /// desktop at plugin setup.
    #[test]
    fn the_tauri_seam_leaves_a_free_log_logger_unclaimed() {
        in_its_own_process(|run| {
            init_logging_with(None, LogBridge::Leave, LogSink::Stdout)
                .expect("the body runs in its own process, so the global slot is free here");

            assert!(
                tracing::subscriber::set_global_default(tracing_subscriber::registry()).is_err(),
                "the dispatcher slot is still free, so this call installed nothing and an untouched `log` would say nothing about the bridge"
            );

            log::set_boxed_logger(Box::new(NoopLogger)).expect(
                "the Leave bridge took `log`, which tauri-plugin-log owns: its setup returns Err and Tauri turns that into a startup panic",
            );

            // Positive control: `Ok` above is not what this call always answers.
            // `Capture` cannot be the control in this process — it claims the
            // dispatcher slot the install already holds — so the discriminating
            // difference is a `log` logger that is taken.
            assert!(
                log::set_boxed_logger(Box::new(NoopLogger)).is_err(),
                "`log` accepts a second logger, so the claim above passes whether or not the bridge took it"
            );

            run.finished();
        });
    }

    /// The same ordering under a LIVE declaration. Production reaches this seam
    /// through `init_logging_to`, which forwards `RUST_LOG` whenever it is set,
    /// while every other successful `Leave` install here declares nothing — so a
    /// `Leave` arm claiming `log` only when a directive is present keeps the
    /// whole suite green and still panics the desktop at plugin setup.
    ///
    /// The declaration is minted this run, so an inherited `RUST_LOG` cannot be
    /// the value under test.
    #[test]
    fn the_tauri_seam_leaves_a_free_log_logger_unclaimed_under_a_declaration() {
        in_its_own_process(|run| {
            init_logging_with(
                Some(&run.minted.declaration()),
                LogBridge::Leave,
                LogSink::Stdout,
            )
            .expect("the body runs in its own process, so the global slot is free here");

            // Control on the arm under test: without it the `log` claim below
            // says nothing about a declaration ever reaching the arm.
            the_installed_filter_is_the_minted_declaration(&run.minted, &run.minted.declaration());

            log::set_boxed_logger(Box::new(NoopLogger)).expect(
                "the Leave bridge took `log` once a directive was declared, which tauri-plugin-log owns: its setup returns Err and Tauri turns that into a startup panic",
            );

            // Positive control: `Ok` above is not what this call always answers.
            assert!(
                log::set_boxed_logger(Box::new(NoopLogger)).is_err(),
                "`log` accepts a second logger, so the claim above passes whether or not the bridge took it"
            );

            run.finished();
        });
    }

    /// The `log`-taken exit of `try_init`: the dispatcher slot was free, so the
    /// DECLARED filter is installed and only the bridge is refused.
    ///
    /// The occupancy predicate is a second `set_global_default` returning `Err`.
    /// `has_been_set` cannot serve: it reads a never-cleared flag that scoped
    /// `set_default` also raises (tracing-core 0.1.36 `dispatcher.rs:340-341`
    /// against `:849`), so it is monotone and scope-blind — true even where
    /// nothing global was ever installed.
    #[test]
    fn the_devserver_seam_refuses_when_the_log_logger_is_already_claimed() {
        in_its_own_process(|run| {
            claim_the_log_logger();

            // Minted by the parent this run, so no constant this crate compiled
            // can equal it: TRACE for a target that did not exist at build time,
            // and nothing for a sibling of it.
            let err = init_logging_with(
                Some(&run.minted.declaration()),
                LogBridge::Capture,
                LogSink::Stdout,
            )
            .expect_err("the bridge cannot claim a logger something else owns");

            assert!(
                matches!(err, LogInitError::AlreadyInstalled(_)),
                "the devserver seam must refuse by type, not by silent fallback: {err}"
            );
            assert!(
                tracing::subscriber::set_global_default(tracing_subscriber::registry()).is_err(),
                "the global slot is still free after the refusal, so nothing was installed and the arm's `log`-taken branch is false: {err}"
            );

            let rendered = err.to_string();
            assert!(
                rendered.contains("only the `log` bridge was refused"),
                "the refusal never offers the exit that was actually taken, so the operator is told the declared filter is gone when it is live: {rendered}"
            );
            assert!(
                rendered.contains(
                    "attempted to set a logger after the logging system was already initialized"
                ),
                "the appended source does not carry `log`'s own refusal, so nothing in the text says WHICH slot was taken: {rendered}"
            );

            the_installed_filter_is_the_minted_declaration(&run.minted, &rendered);

            run.finished();
        });
    }

    /// The dispatcher-taken exit of `try_init`: it refuses at `util.rs:62`
    /// before the bridge, so nothing this call built is installed.
    #[test]
    fn the_devserver_seam_refuses_when_the_tracing_dispatcher_is_already_claimed() {
        in_its_own_process(|run| {
            use tracing_subscriber::layer::SubscriberExt;

            tracing::subscriber::set_global_default(
                tracing_subscriber::registry().with(tracing_subscriber::EnvFilter::new("warn")),
            )
            .expect("the body runs in its own process, so the global slot is free here");

            let err = init_logging_with(Some("debug"), LogBridge::Capture, LogSink::Stdout)
                .expect_err("the seam cannot install over a dispatcher something else owns");

            assert!(
                matches!(err, LogInitError::AlreadyInstalled(_)),
                "a taken dispatcher must refuse by type, not by silent fallback: {err}"
            );

            let rendered = err.to_string();
            assert!(
                rendered.contains("nothing this call built is installed"),
                "the refusal never offers the exit that was actually taken, so the operator is told a filter is live that was discarded: {rendered}"
            );
            assert!(
                rendered.contains("a global default trace dispatcher has already been set"),
                "the appended source does not carry tracing-core's own refusal, so nothing in the text says WHICH slot was taken: {rendered}"
            );

            assert!(
                tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                "the foreign subscriber admits nothing, so the DEBUG denial below would hold whatever this call did"
            );
            assert!(
                !tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::DEBUG),
                "DEBUG is admitted, so the foreign warn filter is no longer the one governing: {rendered}"
            );

            run.finished();
        });
    }

    /// The desktop host's arm: `set_global_default` refuses outright, so there
    /// is no half-installed exit to distinguish and the operator's declared
    /// filter is discarded whole. Executed by nothing before this test, while
    /// it is the arm `app/src-tauri` takes on every launch.
    #[test]
    fn the_desktop_seam_refuses_when_the_tracing_dispatcher_is_already_claimed() {
        in_its_own_process(|run| {
            use tracing_subscriber::layer::SubscriberExt;

            tracing::subscriber::set_global_default(
                tracing_subscriber::registry().with(tracing_subscriber::EnvFilter::new("warn")),
            )
            .expect("the body runs in its own process, so the global slot is free here");

            let err = init_logging_with(
                Some(&run.minted.declaration()),
                LogBridge::Leave,
                LogSink::Stdout,
            )
            .expect_err("the desktop seam cannot install over a dispatcher something else owns");

            assert!(
                matches!(err, LogInitError::AlreadyInstalled(_)),
                "a taken dispatcher must refuse by type, not by silent fallback: {err}"
            );

            let rendered = err.to_string();
            assert!(
                rendered.contains("a tracing subscriber is already installed"),
                "the Leave arm renders text the Capture arm owns, so this path's refusal is indistinguishable from a half-installed one: {rendered}"
            );
            assert!(
                rendered.contains("nothing this call built is installed"),
                "the refusal never says the declared filter was discarded, so the operator is told a filter is live that is not: {rendered}"
            );
            assert!(
                rendered.contains("a global default trace dispatcher has already been set"),
                "the appended source does not carry tracing-core's own refusal, so nothing in the text says what refused: {rendered}"
            );

            assert!(
                installed_admits(&run.minted.target, tracing::Level::WARN),
                "the probe denies WARN under the foreign warn filter, so the TRACE denial below holds whatever this call did"
            );
            assert!(
                !installed_admits(&run.minted.target, tracing::Level::TRACE),
                "the declaration this run minted is live, so the refusal installed it anyway: {rendered}"
            );

            run.finished();
        });
    }

    /// The CLI host's arm. Its `serve` speaks MCP JSON-RPC on stdout, so a
    /// formatted record landing there corrupts a live protocol stream — the one
    /// failure in this crate that damages a peer rather than the operator.
    ///
    /// The sibling below covers the other sink: a subscriber installs once per
    /// process, so one process can witness one sink.
    #[test]
    fn the_stderr_sink_writes_no_record_to_stdout() {
        in_its_own_process_checking(
            |run| {
                init_logging_with(None, LogBridge::Leave, LogSink::Stderr)
                    .expect("the body runs in its own process, so the global slot is free here");

                // The minted target rides in the MESSAGE: a record's own target
                // is a compiled literal, and a literal this crate could name is
                // one an unrelated line of output could carry too.
                tracing::warn!("{}", run.minted.target);

                run.finished();
            },
            |minted, out, err| {
                assert!(
                    err.contains(&minted.target),
                    "{} is absent from stderr, the stream this install named, so the stdout assertion below holds whatever the sink did:\nstdout:\n{out}\nstderr:\n{err}",
                    minted.target
                );
                assert!(
                    !out.contains(&minted.target),
                    "a record reached stdout, where this host's MCP protocol stream lives:\nstdout:\n{out}"
                );
            },
        );
    }

    /// The FE hosts' arm: the devserver's e2e readiness probe reads its stdout,
    /// so the record must be there and the refusal channel must stay clean.
    #[test]
    fn the_stdout_sink_writes_no_record_to_stderr() {
        in_its_own_process_checking(
            |run| {
                init_logging_with(None, LogBridge::Leave, LogSink::Stdout)
                    .expect("the body runs in its own process, so the global slot is free here");

                tracing::warn!("{}", run.minted.target);

                run.finished();
            },
            |minted, out, err| {
                assert!(
                    out.contains(&minted.target),
                    "{} is absent from stdout, the stream this install named, so the stderr assertion below holds whatever the sink did:\nstdout:\n{out}\nstderr:\n{err}",
                    minted.target
                );
                assert!(
                    !err.contains(&minted.target),
                    "a record reached stderr, so the two sinks are one and the CLI arm proves nothing about the FE hosts:\nstderr:\n{err}"
                );
            },
        );
    }

    /// The CLI host's REAL pairing, and the one the sink split exists for: it
    /// runs `Capture` on `Stderr` while its `serve` speaks MCP JSON-RPC on
    /// stdout. Both sibling sink tests install `Leave`, so a writer chosen
    /// INSIDE the bridge match — stdout on the `Capture` arm — corrupts that
    /// protocol while they stay green.
    ///
    /// A `log` record is emitted beside the `tracing` one because `Capture`
    /// converts the first into the second: bridged records routed elsewhere
    /// damage the peer just as surely as the sink would.
    ///
    /// The claim ranges over LEVEL, over SOURCE and over TARGET, because a
    /// writer is handed each record's metadata and may key on any of them: each
    /// source emits at every level, so a split at either end of the range has
    /// nowhere to hide. Three targets reach the writer: this module's compiled
    /// one on five records, `log` on the five bridged ones (tracing-log
    /// dispatches them on its own static metadata, so a `MakeWriter` never sees
    /// the emitting module), and a foreign one on the last. A writer scoped to
    /// `hylla_` therefore already reddens on the bridged five; the foreign
    /// record is what reddens a writer whose keep-set also spells `log`. The
    /// install is DECLARED, so a writer chosen from `declared.is_some()` is
    /// visible too.
    #[test]
    fn the_capture_bridge_on_the_stderr_sink_writes_no_record_to_stdout() {
        // One needle per (source, level): a single needle cannot tell a writer
        // that split on level from one that routed everything correctly, and a
        // split at either END of the range is invisible to a sample taken in
        // its middle.
        const TRACING_ERROR: &str = "capture-tracing-error";
        const TRACING_WARN: &str = "capture-tracing-warn";
        const TRACING_INFO: &str = "capture-tracing-info";
        const TRACING_DEBUG: &str = "capture-tracing-debug";
        const TRACING_TRACE: &str = "capture-tracing-trace";
        const BRIDGED_ERROR: &str = "capture-log-error";
        const BRIDGED_WARN: &str = "capture-log-warn";
        const BRIDGED_INFO: &str = "capture-log-info";
        const BRIDGED_DEBUG: &str = "capture-log-debug";
        const BRIDGED_TRACE: &str = "capture-log-trace";

        // A target really present in the CLI process; production keeps off stdout,
        // so a prefix key keeping this probe on stderr keeps the `rmcp::service`
        // subtree with it. The sibling rmcp modules (`rmcp::transport`, `rmcp::handler`)
        // emit no record here, so their routing is outside what this probe decides.
        const FOREIGN_TARGET: &str = "rmcp::service";
        const FOREIGN_NEEDLE: &str = "capture-foreign-warn";

        in_its_own_process_checking(
            |run| {
                // The emitting module is declared beside the minted directive
                // because a declaration naming only targets admits nothing else
                // (tracing-subscriber 0.3.23 `filter/directive.rs:138-143`), so
                // without it every record below is dropped before any writer
                // sees it and its absence would read as a sink failure. The
                // MINTED half is what proves the declaration reached the
                // install; the compiled half only keeps the records alive.
                let declared = format!(
                    "{},{}=trace,{FOREIGN_TARGET}=trace",
                    run.minted.declaration(),
                    module_path!()
                );
                init_logging_with(Some(&declared), LogBridge::Capture, LogSink::Stderr)
                    .expect("the body runs in its own process, so both global slots are free here");

                the_installed_filter_is_the_minted_declaration(&run.minted, &declared);

                // The minted target rides in the MESSAGE: a record's own target
                // is a compiled literal, and a literal this crate could name is
                // one an unrelated line of output could carry too.
                tracing::error!("{} {}", TRACING_ERROR, run.minted.target);
                tracing::warn!("{} {}", TRACING_WARN, run.minted.target);
                tracing::info!("{} {}", TRACING_INFO, run.minted.target);
                tracing::debug!("{} {}", TRACING_DEBUG, run.minted.target);
                tracing::trace!("{} {}", TRACING_TRACE, run.minted.target);
                log::error!("{} {}", BRIDGED_ERROR, run.minted.target);
                log::warn!("{} {}", BRIDGED_WARN, run.minted.target);
                log::info!("{} {}", BRIDGED_INFO, run.minted.target);
                log::debug!("{} {}", BRIDGED_DEBUG, run.minted.target);
                log::trace!("{} {}", BRIDGED_TRACE, run.minted.target);
                tracing::warn!(target: FOREIGN_TARGET, "{} {}", FOREIGN_NEEDLE, run.minted.target);

                // Positive control on the bridge: `Capture` must have TAKEN
                // `log`, or the records above reached the sink by some route
                // this bridge does not own and say nothing about it.
                assert!(
                    log::set_boxed_logger(Box::new(NoopLogger)).is_err(),
                    "`log` is still free after a Capture install, so the bridge never claimed it"
                );

                run.finished();
            },
            |minted, out, err| {
                for token in [
                    TRACING_ERROR,
                    TRACING_WARN,
                    TRACING_INFO,
                    TRACING_DEBUG,
                    TRACING_TRACE,
                    BRIDGED_ERROR,
                    BRIDGED_WARN,
                    BRIDGED_INFO,
                    BRIDGED_DEBUG,
                    BRIDGED_TRACE,
                    FOREIGN_NEEDLE,
                ] {
                    let needle = format!("{token} {}", minted.target);
                    assert!(
                        err.contains(&needle),
                        "{needle} is absent from stderr, the stream this install named, so the stdout assertion below holds whatever the writer did:\nstdout:\n{out}\nstderr:\n{err}"
                    );
                    assert!(
                        !out.contains(&needle),
                        "{needle} reached stdout, where this host's MCP protocol stream lives:\nstdout:\n{out}"
                    );
                }
            },
        );
    }

    #[test]
    fn a_blank_declaration_falls_back_and_is_recorded_while_an_invalid_one_fails_loud() {
        use tracing_subscriber::layer::SubscriberExt;

        let blank = default_log_filter_from(Some(""))
            .expect("a blank declaration falls back, it never fails");
        assert!(
            blank.declared_blank,
            "a blank RUST_LOG must be recorded, or the operator is never told their declaration was ignored"
        );
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(blank.filter),
            || {
                assert!(
                    tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                    "a blank RUST_LOG yielded a filter that drops WARN: a silent cap"
                );
            },
        );

        let err = default_log_filter_from(Some("hylla_llm::guard=offf"))
            .expect_err("a mistyped directive must never be indistinguishable from a working one");
        let LogInitError::Directive { parse_error, .. } = &err else {
            panic!("an invalid directive must be typed as such: {err}");
        };
        assert!(
            !parse_error.is_empty(),
            "the refusal must carry the parse error so the operator can see what they mistyped"
        );

        let whitespace = default_log_filter_from(Some("   "))
            .expect("a whitespace-only declaration falls back, it never fails");
        assert!(
            whitespace.declared_blank,
            "a whitespace-only RUST_LOG must be recorded, or the operator is never told their declaration was ignored"
        );

        let unset = default_log_filter_from(None).expect("the compiled default always parses");
        assert!(
            !unset.declared_blank,
            "an absent variable is not a blank one"
        );
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(unset.filter),
            || {
                assert!(
                    tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                    "the default filter drops the embeddings guard's partition report: a silent cap"
                );
                assert!(
                    !tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::DEBUG),
                    "the default filter admits DEBUG"
                );
            },
        );
    }

    /// The parser's text names no offending directive, so a refusal carrying
    /// only that text tells the operator nothing about WHICH value was refused.
    #[test]
    fn the_refusal_names_rust_log_and_quotes_the_declared_value() {
        // Padded and carrying a hollow segment, so the RAW declaration and the
        // trimmed one the parser saw are different strings. The second ends in
        // a newline, which a shell-set value carries and which only the raw
        // form shows.
        for declared in [" hylla_llm::guard=offf , ", " hylla_llm::guard=offf ,\n"] {
            let err = default_log_filter_from(Some(declared))
                .expect_err("a mistyped level is not a filter");

            let rendered = err.to_string();
            assert!(
                rendered.contains("RUST_LOG"),
                "the refusal never names the variable the operator set: {rendered}"
            );
            assert!(
                rendered.contains(&format!("{declared:?}")),
                "the refusal does not carry the quoted raw declaration, so its bounding whitespace cannot be seen: {rendered}"
            );
        }
    }

    #[test]
    fn a_declaration_of_only_separators_falls_back_like_an_empty_one() {
        use tracing_subscriber::layer::SubscriberExt;

        for declared in [",", ",,", " , "] {
            let resolved = default_log_filter_from(Some(declared)).unwrap_or_else(|e| {
                panic!("a declaration carrying no directive falls back, it never fails: {declared:?}: {e}")
            });
            assert!(
                resolved.declared_blank,
                "{declared:?} parses to zero directives, so it must be recorded as blank"
            );
            tracing::subscriber::with_default(
                tracing_subscriber::registry().with(resolved.filter),
                || {
                    assert!(
                        tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                        "{declared:?} yielded a filter that drops WARN: a silent cap"
                    );
                },
            );
        }

        let declared = default_log_filter_from(Some("info"))
            .expect("a directive among the separators is a real declaration");
        assert!(
            !declared.declared_blank,
            "a parseable directive must never be classified blank, or the operator's declaration is discarded"
        );
    }

    /// `(INFO, WARN, DEBUG)` admitted for the embeddings guard's target, under a
    /// thread-local subscriber so the process-global slot stays free for the
    /// tests that need it.
    fn guard_admits(filter: tracing_subscriber::EnvFilter) -> (bool, bool, bool) {
        use tracing_subscriber::layer::SubscriberExt;

        tracing::subscriber::with_default(tracing_subscriber::registry().with(filter), || {
            (
                tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::INFO),
                tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::WARN),
                tracing::event_enabled!(target: "hylla_llm::guard", tracing::Level::DEBUG),
            )
        })
    }

    #[test]
    fn surrounding_whitespace_never_becomes_a_target() {
        for declared in [" info", "info "] {
            let resolved = default_log_filter_from(Some(declared))
                .unwrap_or_else(|e| panic!("a padded level is still a level: {declared:?}: {e}"));
            assert!(
                !resolved.declared_blank,
                "{declared:?} carries a directive, so it is not blank"
            );
            let (info, _, debug) = guard_admits(resolved.filter);
            assert!(
                info,
                "{declared:?} yielded a filter admitting nothing: the declared level became a target"
            );
            assert!(
                !debug,
                "{declared:?} admitted DEBUG: the filter is permissive, so the level assertion proves nothing"
            );
        }

        let padded_target = default_log_filter_from(Some(" hylla_llm::guard=warn "))
            .expect("a padded target directive is a directive, not a parse error");
        let (info, warn, debug) = guard_admits(padded_target.filter);
        assert!(
            warn,
            "a padded target directive dropped the embeddings guard's partition report: a silent cap"
        );
        assert!(!debug, "a padded target directive admitted DEBUG");
        assert!(
            !info,
            "a padded target directive admitted INFO: guard-at-WARN admits no INFO, so the declaration was discarded for the compiled default"
        );

        let padded_segment = default_log_filter_from(Some("info, warn"))
            .expect("a space after a comma is separator whitespace, never a directive");
        let (info, warn, debug) = guard_admits(padded_segment.filter);
        assert!(warn, "the segment following ', ' admitted nothing");
        assert!(!debug, "the segment following ', ' admitted DEBUG");
        // Two target-less level directives compare Equal, so the second REPLACES
        // the first and `info,warn` is global WARN.
        assert!(
            !info,
            "'info, warn' admitted INFO: the segments reached the parser in an order the operator did not declare"
        );

        // Last-wins, so the declared INFO is the live one; reordering the
        // segments would install WARN instead.
        let last_wins = default_log_filter_from(Some("warn,info"))
            .expect("two target-less levels are a declaration");
        assert_eq!(
            guard_admits(last_wins.filter),
            (true, true, false),
            "'warn,info' did not settle on the declared INFO: the segments reached the parser in another order"
        );

        let silenced =
            default_log_filter_from(Some("off")).expect("an explicit silence is a valid directive");
        assert!(
            !silenced.declared_blank,
            "an explicit silence is the operator's declaration, not a blank one"
        );
        assert_eq!(
            guard_admits(silenced.filter),
            (false, false, false),
            "the operator declared silence and trimming must not widen it"
        );
    }

    /// A separator space belongs to the separator, never to the target that
    /// follows it: trimming the WHOLE value leaves it inside segment two.
    #[test]
    fn a_separator_space_is_not_part_of_the_next_targets_name() {
        let scoped = default_log_filter_from(Some("info, hylla_llm::guard=warn"))
            .expect("a target directive after a separator space is a directive, not a parse error");
        let (info, warn, debug) = guard_admits(scoped.filter);
        assert!(
            warn,
            "the guard's own directive admitted nothing: its leading space became part of the target"
        );
        assert!(
            !info,
            "the guard's own directive is WARN, so a filter admitting INFO for it is not the declared one"
        );
        assert!(
            !debug,
            "the guard's own directive is WARN, so DEBUG is not admitted"
        );
    }

    /// A segment carrying no directive is not a declaration, so it is dropped
    /// beside real ones instead of failing the whole value at the parser.
    #[test]
    fn a_hollow_segment_beside_real_directives_is_dropped_not_an_error() {
        let hollow = default_log_filter_from(Some("info, ,warn"))
            .expect("a segment carrying no directive never fails the operator's real ones");
        assert!(
            !hollow.declared_blank,
            "real directives beside a hollow segment are still a declaration"
        );
        let without_it = default_log_filter_from(Some("info,warn"))
            .expect("the same declaration without the hollow segment is a directive");
        assert_eq!(
            guard_admits(hollow.filter),
            guard_admits(without_it.filter),
            "the hollow segment changed what the operator's real directives admit"
        );
    }

    /// The guard's directive is never last here, so an implementation keeping
    /// only the last segment silently discards it while every other case still
    /// passes; in the final input it is MIDDLE, where keeping only the two ends
    /// discards it just as silently.
    #[test]
    fn a_declared_directive_that_is_not_last_still_reaches_the_parser() {
        for declared in [
            "hylla_llm::guard=warn,hylla_ingest=debug",
            " hylla_llm::guard=warn , hylla_ingest=debug",
            "hylla_llm::guard=warn,hylla_ingest=debug,hylla_mcp=trace",
            "hylla_ingest=debug,hylla_llm::guard=warn,hylla_mcp=trace",
        ] {
            let resolved = default_log_filter_from(Some(declared)).unwrap_or_else(|e| {
                panic!("several target directives are a declaration: {declared:?}: {e}")
            });
            assert!(
                !resolved.declared_blank,
                "{declared:?} carries real directives, so it is not blank"
            );
            assert_eq!(
                guard_admits(resolved.filter),
                (false, true, false),
                "{declared:?} lost the guard's own directive: it is not the last segment"
            );
        }
    }

    /// The two halves of the declaration have OPPOSITE case rules, so folding
    /// the value to one case cannot preserve both: `LevelFilter::from_str`
    /// compares levels with `eq_ignore_ascii_case` (tracing-core
    /// `metadata.rs:799-804`) while a target is matched by `starts_with`
    /// (tracing-subscriber `filter/directive.rs:250`). A capitalised target
    /// therefore matches nothing, and that silence is the operator's own
    /// declaration to keep, not a typo to repair.
    #[test]
    fn a_capital_is_a_level_the_parser_folds_and_a_target_it_does_not() {
        use tracing_subscriber::layer::SubscriberExt;

        let level = default_log_filter_from(Some("hylla_llm::guard=WARN"))
            .expect("an upper-case level is the same level: the parser folds it");
        assert_eq!(
            guard_admits(level.filter),
            (false, true, false),
            "an upper-case level stopped naming WARN: the declaration was case-folded away"
        );

        let target = default_log_filter_from(Some("HYLLA_LLM::guard=warn"))
            .expect("an upper-case target is a valid directive, it simply names no live module");
        assert_eq!(
            guard_admits(target.filter),
            (false, false, false),
            "an upper-case target matched the guard: the value was lower-cased, so a target the operator never declared is now live"
        );

        // Positive control: the silence above is that target matching no
        // callsite, not a filter that was never installed.
        let installed = default_log_filter_from(Some("HYLLA_LLM::guard=warn"))
            .expect("an upper-case target is a valid directive");
        tracing::subscriber::with_default(
            tracing_subscriber::registry().with(installed.filter),
            || {
                assert!(
                    tracing::event_enabled!(target: "HYLLA_LLM::guard", tracing::Level::WARN),
                    "the capitalised directive admits nothing at all, so the guard's silence says nothing about case"
                );
            },
        );
    }

    /// The reason every hold under test carries, so its notice is countable.
    const HOLD_REASON: &str = "hold-probe-reason";

    /// The CLI host's hold, with this module's reason.
    const RMCP_HELD: HeldTarget = HeldTarget {
        target: "rmcp",
        at_most: tracing::Level::INFO,
        because: HOLD_REASON,
    };

    /// The notice a declaration earns under [`RMCP_HELD`], judged as the
    /// install judges it: on the declaration the parser saw.
    fn rmcp_notice(declared: Option<&str>) -> Option<String> {
        let resolved = default_log_filter_from(declared)
            .unwrap_or_else(|e| panic!("{declared:?} is a valid declaration: {e}"));
        hold_notice(declared, resolved.parsed.as_deref(), &RMCP_HELD)
    }

    #[test]
    fn a_hold_is_told_only_when_the_declaration_would_have_lifted_it() {
        for declared in [
            "debug",
            "trace",
            "rmcp",
            "rmcp=debug",
            "rmcp::service=trace",
            " rmcp::service=trace , info",
            "info,rmcp::transport::io=debug",
            "warn,rm=debug",
            "rmcp:=debug",
        ] {
            let notice = rmcp_notice(Some(declared)).unwrap_or_else(|| {
                panic!("{declared:?} admits rmcp above INFO, and the hold went untold")
            });
            for part in ["rmcp is held at INFO", HOLD_REASON] {
                assert!(
                    notice.contains(part),
                    "{declared:?}: the notice never says {part:?}: {notice}"
                );
            }
            assert!(
                notice.starts_with("RUST_LOG admits rmcp records"),
                "{declared:?}: the notice does not say what it judged: {notice}"
            );
        }
        for declared in [
            None,
            Some("info"),
            Some("warn"),
            Some("off"),
            Some("hylla_mcp=debug"),
            Some("rmcpx=debug"),
            Some("debug,rmcp=info"),
            Some(""),
            Some(" , "),
        ] {
            assert_eq!(
                rmcp_notice(declared),
                None,
                "{declared:?} admits nothing of rmcp above INFO, so a notice would cry wolf"
            );
        }
    }

    /// A span or field directive reaches targets by span or field, which the
    /// seam cannot judge by target, so the hold is told whatever it admits.
    #[test]
    fn a_declaration_the_seam_cannot_judge_is_told_the_hold_anyway() {
        for declared in [
            "rmcp[serve_inner]=debug",
            "[serve_inner]=trace",
            "rmcp[{request}]=debug",
        ] {
            let notice = rmcp_notice(Some(declared)).unwrap_or_else(|| {
                panic!("{declared:?} may admit rmcp above INFO, and the hold went untold")
            });
            assert!(
                notice.contains("cannot be judged") && notice.contains("rmcp is held at INFO"),
                "{declared:?}: {notice}"
            );
        }
    }

    /// The notice names the target, its level and the reason, and never repeats the
    /// declaration: a field directive's value, or a target's name, can be private text.
    #[test]
    fn a_hold_notice_never_repeats_the_declaration() {
        const SENTINEL: &str = "hold-sentinel-7c1e";
        for declared in [
            format!("rmcp[serve_inner{{request=\"{SENTINEL}\"}}]=debug"),
            format!("[{{secret=\"{SENTINEL}\"}}]=trace"),
            format!("debug,{SENTINEL}=trace"),
            format!("rmcp::{SENTINEL}=trace"),
        ] {
            let notice = rmcp_notice(Some(&declared)).unwrap_or_else(|| {
                panic!("{declared:?} may admit rmcp above INFO, and the hold went untold")
            });
            assert!(
                notice.contains("rmcp is held at INFO"),
                "{declared:?}: {notice}"
            );
            assert!(
                !notice.contains(SENTINEL),
                "the notice repeats the declaration: {notice}"
            );
        }
    }

    /// A hold at TRACE holds nothing, so nothing is owed.
    #[test]
    fn a_hold_at_trace_is_never_told() {
        let held = HeldTarget {
            at_most: tracing::Level::TRACE,
            ..RMCP_HELD
        };
        let resolved = default_log_filter_from(Some("trace")).expect("a level is a declaration");
        assert_eq!(
            hold_notice(Some("trace"), resolved.parsed.as_deref(), &held),
            None
        );
    }

    /// The hold's subtree ends at a whole path segment: a target whose next
    /// characters are not `::` is a sibling, never under the held one.
    #[test]
    fn a_hold_covers_its_target_and_the_paths_under_it_only() {
        for target in ["rmcp", "rmcp::service", "rmcp::transport::io"] {
            assert!(RMCP_HELD.covers(target), "{target} is under rmcp");
        }
        for target in ["rmcpx", "rmcp:x", "rmcp_", "rm", "hylla_mcp::rmcp"] {
            assert!(!RMCP_HELD.covers(target), "{target} is not under rmcp");
        }
    }

    /// Lines of `stream` carrying the hold's reason: one per notice.
    fn notices_in(stream: &str) -> usize {
        stream
            .lines()
            .filter(|line| line.contains(HOLD_REASON))
            .count()
    }

    /// The CLI host's pairing under a global DEBUG: rmcp's debug and trace
    /// events, `tracing` and bridged `log` alike, reach no sink, its INFO
    /// does, and every other target keeps the declared DEBUG, `rmcpx` too.
    #[test]
    fn a_held_target_is_cut_above_its_level_while_others_keep_the_declared_one() {
        const HELD_DEBUG: &str = "hold-rmcp-debug";
        const HELD_TRACE: &str = "hold-rmcp-trace";
        const HELD_BRIDGED_DEBUG: &str = "hold-rmcp-log-debug";
        const HELD_INFO: &str = "hold-rmcp-info";
        const SIBLING_DEBUG: &str = "hold-rmcpx-debug";
        const OWN_DEBUG: &str = "hold-own-debug";
        const BRIDGED_SIBLING_DEBUG: &str = "hold-rmcpx-log-debug";

        in_its_own_process_checking(
            |run| {
                init_logging_held_with(
                    Some("debug"),
                    LogBridge::Capture,
                    LogSink::Stderr,
                    &[RMCP_HELD],
                )
                .expect("the body runs in its own process, so both global slots are free here");

                let token = &run.minted.target;
                tracing::debug!(target: "rmcp::service", "{HELD_DEBUG} {token}");
                tracing::trace!(target: "rmcp::service", "{HELD_TRACE} {token}");
                log::debug!(target: "rmcp::service", "{HELD_BRIDGED_DEBUG} {token}");
                tracing::info!(target: "rmcp::service", "{HELD_INFO} {token}");
                tracing::debug!(target: "rmcpx", "{SIBLING_DEBUG} {token}");
                tracing::debug!("{OWN_DEBUG} {token}");
                log::debug!(target: "rmcpx", "{BRIDGED_SIBLING_DEBUG} {token}");

                run.finished();
            },
            |minted, out, err| {
                for token in [HELD_DEBUG, HELD_TRACE, HELD_BRIDGED_DEBUG] {
                    let needle = format!("{token} {}", minted.target);
                    assert!(
                        !err.contains(&needle) && !out.contains(&needle),
                        "{needle} reached a sink past the hold:\nstdout:\n{out}\nstderr:\n{err}"
                    );
                }
                for token in [HELD_INFO, SIBLING_DEBUG, OWN_DEBUG, BRIDGED_SIBLING_DEBUG] {
                    let needle = format!("{token} {}", minted.target);
                    assert!(
                        err.contains(&needle),
                        "{needle} is absent from stderr, so the absences above hold whatever the hold did:\nstdout:\n{out}\nstderr:\n{err}"
                    );
                }
                assert_eq!(
                    notices_in(err),
                    1,
                    "the declared DEBUG would have admitted rmcp, so the hold is told exactly once:\nstderr:\n{err}"
                );
                assert_eq!(notices_in(out), 0, "the notice reached stdout:\n{out}");
            },
        );
    }

    /// A directive more specific than the held target wins over the held
    /// target's own in the env filter, so a hold appended there would lose.
    /// This one also names no target of this crate, so the notice takes the
    /// unformatted path.
    #[test]
    fn a_more_specific_directive_does_not_lift_a_hold() {
        const HELD_DEBUG: &str = "specific-rmcp-debug";
        const HELD_TRACE: &str = "specific-rmcp-trace";
        const HELD_INFO: &str = "specific-rmcp-info";

        in_its_own_process_checking(
            |run| {
                init_logging_held_with(
                    Some("rmcp::service=trace"),
                    LogBridge::Leave,
                    LogSink::Stderr,
                    &[RMCP_HELD],
                )
                .expect("the body runs in its own process, so the global slot is free here");

                let token = &run.minted.target;
                tracing::debug!(target: "rmcp::service", "{HELD_DEBUG} {token}");
                tracing::trace!(target: "rmcp::service", "{HELD_TRACE} {token}");
                tracing::info!(target: "rmcp::service", "{HELD_INFO} {token}");

                run.finished();
            },
            |minted, out, err| {
                for token in [HELD_DEBUG, HELD_TRACE] {
                    let needle = format!("{token} {}", minted.target);
                    assert!(
                        !err.contains(&needle) && !out.contains(&needle),
                        "{needle} reached a sink: the more specific directive lifted the hold:\nstderr:\n{err}"
                    );
                }
                let needle = format!("{HELD_INFO} {}", minted.target);
                assert!(
                    err.contains(&needle),
                    "{needle} is absent from stderr, so the declaration never reached the install:\nstderr:\n{err}"
                );
                assert_eq!(
                    notices_in(err),
                    1,
                    "the declaration would have admitted rmcp::service at TRACE, so the hold is told exactly once:\nstderr:\n{err}"
                );
                assert_eq!(notices_in(out), 0, "the notice reached stdout:\n{out}");
            },
        );
    }

    /// A declaration within the hold, and none at all, earn no notice, while
    /// the held target's INFO still reaches the sink.
    #[test]
    fn a_hold_within_the_declaration_is_not_told() {
        const HELD_INFO: &str = "within-rmcp-info";
        in_its_own_process_checking(
            |run| {
                init_logging_held_with(
                    Some("info"),
                    LogBridge::Leave,
                    LogSink::Stderr,
                    &[RMCP_HELD],
                )
                .expect("the body runs in its own process, so the global slot is free here");
                tracing::info!(target: "rmcp::service", "{HELD_INFO} {}", run.minted.target);
                run.finished();
            },
            |minted, out, err| {
                assert!(
                    err.contains(&format!("{HELD_INFO} {}", minted.target)),
                    "rmcp's INFO is absent, so the missing notice says nothing:\nstderr:\n{err}"
                );
                assert_eq!(notices_in(err) + notices_in(out), 0, "{err}");
            },
        );
    }

    #[test]
    fn a_hold_under_no_declaration_is_not_told() {
        in_its_own_process_checking(
            |run| {
                init_logging_held_with(None, LogBridge::Leave, LogSink::Stderr, &[RMCP_HELD])
                    .expect("the body runs in its own process, so the global slot is free here");
                tracing::warn!("{}", run.minted.target);
                run.finished();
            },
            |minted, out, err| {
                assert!(
                    err.contains(&minted.target),
                    "the compiled default's WARN is absent, so the missing notice says nothing:\nstderr:\n{err}"
                );
                assert_eq!(notices_in(err) + notices_in(out), 0, "{err}");
            },
        );
    }

    /// A hold never turns a mistyped declaration into a working one.
    #[test]
    fn a_hold_leaves_an_invalid_declaration_refused() {
        in_its_own_process(|run| {
            let err = init_logging_held_with(
                Some("rmcp=offf"),
                LogBridge::Capture,
                LogSink::Stderr,
                &[RMCP_HELD],
            )
            .expect_err("a mistyped level is not a filter, held or not");
            assert!(
                matches!(err, LogInitError::Directive { .. }),
                "an invalid declaration must be typed as such: {err}"
            );
            assert!(
                tracing::subscriber::set_global_default(tracing_subscriber::registry()).is_ok(),
                "the refusal installed a subscriber anyway: {err}"
            );
            run.finished();
        });
    }
}
