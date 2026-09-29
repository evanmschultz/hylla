//! `hylla routes {set,list}`: the operator door onto the `agent_routes`
//! declarations ([`SettingsDb::routes_set`]/`routes_list`).
//!
//! Without it the registry is writable only from MCP, fe-api and Tauri, so
//! `hylla workflow run <id>` refuses with `RuntimeError::UnroutedStep` and the
//! CLI carries no way to answer it.
//!
//! ONE store, not a second path to the data: this surface calls the same
//! `settings.db` repo `hylla_admin_routes_set` calls, including the
//! undeclared-profile probe, so a route declared here and a route declared over
//! MCP are the same row under the same refusals.
//!
//! SECRETS: `--env-name` takes variable NAMES. The repo refuses an element that
//! is not a canonical name ahead of serialization, and the refusal names the
//! column and the position only — the rejected element may BE a pasted value.

use anyhow::Context;
use camino::Utf8Path;
use hylla_settings::{AgentRouteRow, SettingsDb};
use serde::Serialize;
use time::OffsetDateTime;

use crate::cmd::common;

/// The `routes` subcommand tree.
#[derive(Debug, clap::Args)]
pub struct RoutesArgs {
    /// Which registry action to run.
    #[command(subcommand)]
    pub action: RoutesAction,
}

/// `hylla routes` actions — thin projections of the route repo.
///
/// Parsed once per process, so `Set`'s size costs nothing a box would buy back.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, clap::Subcommand)]
pub enum RoutesAction {
    /// Lists every declared route (drained; `--limit` reports truncation).
    List {
        /// Cap the rows returned; omit to drain the table.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        limit: Option<u64>,
    },
    /// Declares (upsert) the route one `agent_type` spawns through.
    Set {
        /// Declaration key a spawn resolves this route by.
        agent_type: String,
        /// Harness kind label, kept verbatim — no compiled vocabulary.
        #[arg(long)]
        kind: String,
        /// `harness_profiles.name` this route spawns through.
        #[arg(long = "profile")]
        profile_name: String,
        /// Model id handed to the harness.
        #[arg(long)]
        model: String,
        /// Name of the sealed lagom ceiling (`hylla settings list` shows the declared names).
        #[arg(long = "base-policy-ref")]
        base_policy_ref: String,
        /// `argv[0]` of the upstream command.
        #[arg(long = "upstream-command")]
        upstream_command: String,
        /// One upstream argument; repeat for more. Bare `--arg` declares none.
        /// A hyphen-leading argument attaches its value (`--arg=-p`), so a bare
        /// occurrence can never silently swallow the next flag.
        #[arg(long = "arg", required = true, num_args = 0..=1)]
        args: Vec<String>,
        /// NAME of one environment variable the upstream command needs; repeat
        /// for more. Bare `--env-name` declares none. NEVER a value — a pasted
        /// value is refused by the store.
        #[arg(long = "env-name", required = true, num_args = 0..=1)]
        env_names: Vec<String>,
        /// Name of the builtin-tool deny set (`claude-default` ships one per
        /// harness). OMITTING it is ABSENCE — no declaration at all — and a route
        /// with no declaration is REFUSED at spawn, never given a compiled
        /// default. A name nothing declares is refused at the write.
        #[arg(long = "deny-set-ref")]
        deny_set_ref: Option<String>,
        /// Reasoning effort the harness is launched at, in its own vocabulary (`low`, `high`,
        /// …). Omit to declare none: the harness runs its own default.
        #[arg(long)]
        effort: Option<String>,
    },
}

/// One route, flattened for `--json` ([`AgentRouteRow`] carries no `serde`
/// derive). `updated_at` is the repo's own stamp, rendered RFC 3339.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct RouteEntry {
    /// Declaration key a spawn resolves by.
    pub agent_type: String,
    /// Harness kind label, verbatim.
    pub kind: String,
    /// Harness profile this route spawns through.
    pub profile_name: String,
    /// Model id handed to the harness.
    pub model: String,
    /// Name of the sealed lagom ceiling.
    pub base_policy_ref: String,
    /// Upstream executable.
    pub upstream_command: String,
    /// Upstream argv tail, exactly as declared.
    pub upstream_args: Vec<String>,
    /// Environment variable NAMES, never their values.
    pub upstream_env_names: Vec<String>,
    /// Name of the deny set; `null` is ABSENT.
    pub deny_set_ref: Option<String>,
    /// Declared reasoning effort; `null` is none declared.
    pub effort: Option<String>,
    /// Last-write time the repo stamped, RFC 3339.
    pub updated_at: String,
}

/// `hylla routes`'s typed result, tagged by `action` so `--json`
/// self-describes.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum RoutesReport {
    /// `routes list` — the routes plus whether `--limit` cut the drain.
    List {
        /// Listed routes, `agent_type`-ordered.
        entries: Vec<RouteEntry>,
        /// True iff an explicit `--limit` truncated.
        truncated: bool,
    },
    /// `routes set` — the declaration actually persisted, read back. Boxed
    /// because a ten-column route dwarfs the list arm's two fields.
    Declared(Box<RouteEntry>),
}

/// Runs a `routes` action against the `settings.db` resolved from `config_path`.
pub async fn run(config_path: Option<&Utf8Path>, args: RoutesArgs) -> anyhow::Result<RoutesReport> {
    let db = common::open_settings_db(config_path).await?;
    // A route names a `harness_profiles` row, which is a live foreign key: a
    // fresh data root has none, so the referent must exist before the probe
    // below can distinguish "never declared" from "not seeded yet".
    let seeded = db
        .seed_default_harness_profiles()
        .await
        .context("seed the shipped harness profiles a route can name")?;
    for name in &seeded.edited_kept {
        tracing::warn!(
            "{}",
            hylla_settings::kept_edit_warning(&hylla_settings::shipped_row_id(
                hylla_settings::PROFILE_SEED_SET,
                name
            ))
        );
    }
    dispatch(&db, args.action).await
}

/// Dispatches a parsed action against an already-open store (the testable core).
async fn dispatch(db: &SettingsDb, action: RoutesAction) -> anyhow::Result<RoutesReport> {
    match action {
        RoutesAction::List { limit } => {
            let listing = db
                .routes_list(limit.map(|n| usize::try_from(n).unwrap_or(usize::MAX)))
                .await
                .context("routes_list")?;
            Ok(RoutesReport::List {
                entries: listing.items.into_iter().map(to_entry).collect(),
                truncated: listing.truncated,
            })
        }
        RoutesAction::Set {
            agent_type,
            kind,
            profile_name,
            model,
            base_policy_ref,
            upstream_command,
            args,
            env_names,
            deny_set_ref,
            effort,
        } => {
            let route = AgentRouteRow {
                agent_type,
                kind,
                profile_name,
                model,
                base_policy_ref,
                upstream_command,
                upstream_args: args,
                upstream_env_names: env_names,
                // Placeholder: the repo owns the clock and re-stamps on every
                // write, so a caller cannot backdate a declaration through here.
                updated_at: OffsetDateTime::UNIX_EPOCH,
                deny_set_ref,
                effort,
            };
            // The probe does not REPLACE the foreign key and is not claimed to:
            // a profile retired between the probe and the write still fails the
            // key, in the transaction. It converts the ordinary case — a name
            // never declared — from a driver fault into a line that says which
            // name missed.
            if db
                .harness_get(&route.profile_name)
                .await
                .with_context(|| format!("harness_get {}", route.profile_name))?
                .is_none()
            {
                anyhow::bail!(
                    "route names harness profile {:?}, which is not declared",
                    route.profile_name
                );
            }
            db.routes_set(&route)
                .await
                .with_context(|| format!("routes_set {}", route.agent_type))?;
            let stored = db
                .routes_get(&route.agent_type)
                .await
                .with_context(|| format!("routes_get {}", route.agent_type))?
                .context("the route just written was not readable back")?;
            Ok(RoutesReport::Declared(Box::new(to_entry(stored))))
        }
    }
}

/// Flattens a stored [`AgentRouteRow`] into the serializable [`RouteEntry`].
fn to_entry(row: AgentRouteRow) -> RouteEntry {
    RouteEntry {
        agent_type: row.agent_type,
        kind: row.kind,
        profile_name: row.profile_name,
        model: row.model,
        base_policy_ref: row.base_policy_ref,
        upstream_command: row.upstream_command,
        upstream_args: row.upstream_args,
        upstream_env_names: row.upstream_env_names,
        deny_set_ref: row.deny_set_ref,
        effort: row.effort,
        updated_at: row
            .updated_at
            .format(&time::format_description::well_known::Rfc3339)
            // The repo wrote this stamp from its own clock; a value it can
            // format on write is formattable on read.
            .unwrap_or_else(|_| row.updated_at.unix_timestamp().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::{Cli, Commands};
    use clap::Parser;

    async fn open_seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles()
            .await
            .expect("seed referents");
        db
    }

    fn set(agent_type: &str, profile: &str) -> RoutesAction {
        RoutesAction::Set {
            agent_type: agent_type.to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: profile.to_owned(),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            args: vec!["-p".to_owned()],
            // Synthetic NAME outside the reserved `HYLLA_` prefix; no real
            // credential appears here.
            env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned()],
            deny_set_ref: Some("claude-default".to_owned()),
            effort: Some("low".to_owned()),
        }
    }

    /// Round trip through a REAL `SettingsDb`: set persists the exact
    /// declaration and list reads it back — the same store the MCP tool writes.
    #[tokio::test]
    async fn set_then_list_round_trips_the_declaration() {
        let db = open_seeded().await;
        match dispatch(&db, set("enrichment", "claude"))
            .await
            .expect("set")
        {
            RoutesReport::Declared(e) => {
                assert_eq!(e.agent_type, "enrichment");
                assert_eq!(e.kind, "claude-code");
                assert_eq!(e.profile_name, "claude");
                assert_eq!(e.model, "opus");
                assert_eq!(e.upstream_command, "claude");
                assert_eq!(e.upstream_args, vec!["-p".to_string()]);
                assert_eq!(
                    e.upstream_env_names,
                    vec!["SYNTHETIC_TOKEN_NAME".to_string()]
                );
                assert_eq!(e.deny_set_ref.as_deref(), Some("claude-default"));
                assert_eq!(e.effort.as_deref(), Some("low"));
            }
            other => panic!("expected Declared, got {other:?}"),
        }

        match dispatch(&db, RoutesAction::List { limit: None })
            .await
            .expect("list")
        {
            RoutesReport::List { entries, truncated } => {
                assert!(!truncated, "a limit-less list is a full drain");
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].agent_type, "enrichment");
            }
            other => panic!("expected List, got {other:?}"),
        }
    }

    /// The route this CLI writes is the one `hylla workflow run` resolves:
    /// `routes_get` — the production lookup `hylla_runtime::step::declared_routes`
    /// calls — answers with the declaration, where before it answered `None` and
    /// the run refused as unrouted.
    #[tokio::test]
    async fn a_route_set_here_is_what_the_workflow_lookup_resolves() {
        let db = open_seeded().await;
        assert_eq!(
            db.routes_get("enrichment").await.expect("get"),
            None,
            "the gap this surface closes"
        );
        dispatch(&db, set("enrichment", "claude"))
            .await
            .expect("set");
        let resolved = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("the workflow lookup must now resolve");
        assert_eq!(resolved.profile_name, "claude");
        assert_eq!(resolved.model, "opus");
    }

    /// An undeclared profile is named, not surfaced as a driver constraint
    /// fault, and nothing persists. The control declares a real referent
    /// straight afterwards, so the refusal is the missing name and not a broken
    /// write door.
    #[tokio::test]
    async fn an_undeclared_profile_is_named_and_writes_nothing() {
        let db = open_seeded().await;
        let err = dispatch(&db, set("enrichment", "no-such-profile"))
            .await
            .expect_err("must refuse");
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains("no-such-profile") && rendered.contains("not declared"),
            "refusal must name the missing profile: {rendered}"
        );
        assert!(
            db.routes_list(None).await.expect("list").items.is_empty(),
            "a refused declaration must leave no row"
        );

        dispatch(&db, set("enrichment", "claude"))
            .await
            .expect("control");
        assert_eq!(db.routes_list(None).await.expect("list").items.len(), 1);
    }

    /// A blank or whitespace effort is refused at the write, naming the column, and writes
    /// nothing; the control lands a well-formed level straight afterwards.
    #[tokio::test]
    async fn a_blank_or_whitespace_effort_is_refused_and_writes_nothing() {
        let db = open_seeded().await;
        for bad in ["", " ", "lo w", "low\n"] {
            let mut action = set("enrichment", "claude");
            if let RoutesAction::Set { effort, .. } = &mut action {
                *effort = Some(bad.to_owned());
            }
            let err = dispatch(&db, action).await.expect_err("must refuse");
            assert!(
                format!("{err:#}").contains("agent_routes.effort"),
                "{bad:?}: {err:#}"
            );
            assert!(
                db.routes_list(None).await.expect("list").items.is_empty(),
                "{bad:?} left a row"
            );
        }
        dispatch(&db, set("enrichment", "claude"))
            .await
            .expect("control");
    }

    /// ABSENCE persists as `null` across the CLI seam, while `--deny-set-ref ''` or a
    /// path to an old asset file names no deny set and is refused, naming the column,
    /// writing nothing.
    #[tokio::test]
    async fn absent_deny_set_ref_persists_and_an_undeclared_name_is_refused() {
        let db = open_seeded().await;
        let declared = |agent_type: &str, deny: Option<String>| {
            let mut action = set(agent_type, "claude");
            if let RoutesAction::Set { deny_set_ref, .. } = &mut action {
                *deny_set_ref = deny;
            }
            action
        };
        dispatch(&db, declared("absent", None))
            .await
            .expect("absent");
        for (key, bad) in [
            ("empty", ""),
            ("path", "packaging/lagom/deny/claude-default.toml"),
        ] {
            let err = dispatch(&db, declared(key, Some(bad.to_owned())))
                .await
                .expect_err("an undeclared deny set must refuse");
            assert!(format!("{err:#}").contains("deny_set_ref"), "{err:#}");
            assert_eq!(db.routes_get(key).await.expect("get"), None, "{bad:?}");
        }
        assert_eq!(
            db.routes_get("absent")
                .await
                .expect("get")
                .expect("route present")
                .deny_set_ref,
            None
        );
    }

    /// An explicit `--limit` TRUNCATES and the truncation is REPORTED, never
    /// silent: three routes listed under `--limit 2` return two rows and
    /// `truncated: true`, while the limit-less drain returns all three with
    /// `truncated: false`.
    #[tokio::test]
    async fn an_explicit_limit_reports_its_truncation() {
        let db = open_seeded().await;
        for key in ["a-enrichment", "b-judge", "c-auditor"] {
            dispatch(&db, set(key, "claude")).await.expect("set");
        }
        match dispatch(&db, RoutesAction::List { limit: Some(2) })
            .await
            .expect("list")
        {
            RoutesReport::List { entries, truncated } => {
                assert_eq!(entries.len(), 2);
                assert!(truncated, "an explicit limit that cut rows must REPORT it");
            }
            other => panic!("expected List, got {other:?}"),
        }
        match dispatch(&db, RoutesAction::List { limit: None })
            .await
            .expect("drain")
        {
            RoutesReport::List { entries, truncated } => {
                assert_eq!(entries.len(), 3, "the drain is the default");
                assert!(!truncated);
            }
            other => panic!("expected List, got {other:?}"),
        }
    }

    /// Through the REAL command tree: hyphenated upstream args survive, and a
    /// bare `--arg`/`--env-name` is the explicit empty declaration.
    #[test]
    fn parses_set_through_the_real_command_tree() {
        let cli = Cli::parse_from([
            "hylla",
            "routes",
            "set",
            "enrichment",
            "--kind",
            "claude-code",
            "--profile",
            "claude",
            "--model",
            "opus",
            "--base-policy-ref",
            "researcher",
            "--upstream-command",
            "claude",
            "--arg=-p",
            "--env-name",
            "SYNTHETIC_TOKEN_NAME",
            "--effort",
            "low",
        ]);
        match cli.command {
            Commands::Routes(RoutesArgs {
                action:
                    RoutesAction::Set {
                        agent_type,
                        kind,
                        profile_name,
                        model,
                        base_policy_ref,
                        upstream_command,
                        args,
                        env_names,
                        deny_set_ref,
                        effort,
                    },
            }) => {
                assert_eq!(effort.as_deref(), Some("low"));
                assert_eq!(agent_type, "enrichment");
                assert_eq!(kind, "claude-code");
                assert_eq!(profile_name, "claude");
                assert_eq!(model, "opus");
                assert_eq!(base_policy_ref, "researcher");
                assert_eq!(upstream_command, "claude");
                assert_eq!(args, vec!["-p".to_string()]);
                assert_eq!(env_names, vec!["SYNTHETIC_TOKEN_NAME".to_string()]);
                assert_eq!(deny_set_ref, None, "omission is ABSENCE, never empty");
            }
            other => panic!("expected Routes/Set, got {other:?}"),
        }

        let bare = Cli::parse_from([
            "hylla",
            "routes",
            "set",
            "enrichment",
            "--kind",
            "k",
            "--profile",
            "claude",
            "--model",
            "m",
            "--base-policy-ref",
            "r",
            "--upstream-command",
            "c",
            "--arg",
            "--env-name",
            "--deny-set-ref",
            "",
        ]);
        match bare.command {
            Commands::Routes(RoutesArgs {
                action:
                    RoutesAction::Set {
                        args,
                        env_names,
                        deny_set_ref,
                        ..
                    },
            }) => {
                assert!(args.is_empty());
                assert!(env_names.is_empty());
                assert_eq!(
                    deny_set_ref.as_deref(),
                    Some(""),
                    "an explicit empty is a DECLARED choice"
                );
            }
            other => panic!("expected Routes/Set, got {other:?}"),
        }
    }

    /// Omitting `--arg` or `--env-name` is a clap REFUSAL, not a silent empty
    /// default — the declaration must be stated (HARDCODES NOTHING).
    #[test]
    fn missing_arg_or_env_name_declaration_is_rejected() {
        let base = [
            "hylla",
            "routes",
            "set",
            "enrichment",
            "--kind",
            "k",
            "--profile",
            "claude",
            "--model",
            "m",
            "--base-policy-ref",
            "r",
            "--upstream-command",
            "c",
        ];
        for tail in [vec!["--arg"], vec!["--env-name"]] {
            let mut argv = base.to_vec();
            argv.extend(tail);
            let err = Cli::try_parse_from(argv).expect_err("must require both declarations");
            assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        }
        // Control: with BOTH stated, the same tree parses.
        let mut argv = base.to_vec();
        argv.extend(["--arg", "--env-name"]);
        assert!(Cli::try_parse_from(argv).is_ok(), "control must parse");
    }

    /// A zero `--limit` is a degenerate cap, not a request for nothing: clap
    /// refuses it rather than silently returning an empty listing.
    #[test]
    fn a_zero_limit_is_rejected() {
        let err = Cli::try_parse_from(["hylla", "routes", "list", "--limit", "0"])
            .expect_err("zero must be refused");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
        assert!(Cli::try_parse_from(["hylla", "routes", "list", "--limit", "1"]).is_ok());
    }
}
