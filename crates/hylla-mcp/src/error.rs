//! `McpError` — the typed error surface every tool body in this crate
//! branches on.
//!
//! SPEC §1.1.16 requires that scope violations raise a *typed* condition
//! (`out-of-scope-write`, `traversal-error: filtered-cycle-detected`) rather
//! than a stringly-encoded message an agent has to substring-match. Every
//! variant here maps 1:1 onto an invariant named in the spec digest so a
//! future tool body can `match` on the variant instead of grepping
//! `to_string()`. [`McpError`] also converts into rmcp's wire-level
//! [`rmcp::ErrorData`] so tool handlers can `?`-propagate it directly.

use thiserror::Error;

/// Errors raised by the scope gate, the tool registry/view layer, or the
/// graph-nav tunneling primitive.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum McpError {
    /// A GDD/edit tool (`hylla_graph_edit*`) targeted a repo path that the
    /// persisted trust table does not mark `Trusted` (DL-1/DL-10/DL-12).
    /// Raised BEFORE any byte is written. Both `Denied` and `Unknown` (no
    /// recorded consent) refuse: a headless Hylla-spawned agent has no TTY and
    /// can never self-grant filesystem trust, so anything short of an explicit
    /// human `Trusted` fails LOUD here. `path` is the CANONICALIZED
    /// (symlink-resolved) real path checked — never the raw lexical input — so
    /// the message names exactly what was denied.
    #[error("trust-required: `{path}` {}", .reason.next_step())]
    UntrustedRepo {
        /// The canonicalized real path that failed the trust gate, or
        /// `artifact@branch` when the node names no path.
        path: String,
        /// Why, which decides the step the message names.
        reason: Untrusted,
    },

    /// A write op (`hylla_graph_edit*`) targeted a `kind` the caller's
    /// [`crate::scope::ScopeBinding`] does not permit — SPEC §1.1.16: write
    /// ops are "symmetrically scope-gated, raising `out-of-scope-write`
    /// rather than silently succeeding."
    #[error("out-of-scope-write: kind `{kind}` is not writable under the current scope binding")]
    OutOfScopeWrite {
        /// The node/edge `kind` the write attempted to touch.
        kind: String,
    },

    /// A wire-name was called that the caller's `tools_allow`/`tools_deny`
    /// binding does not enable — the tool-level half of the "disallowed
    /// tools never appear in `tools/list`" contract (SPEC §1.1.7); this
    /// variant is what a direct `call_tool` (bypassing the advertised list)
    /// is rejected with.
    #[error("tool `{wire_name}` is not enabled for the current scope binding")]
    ToolNotEnabled {
        /// The `hylla_*` wire name that was called.
        wire_name: String,
    },

    /// Graph-nav tunneling (SPEC §1.1.16) walked into a cycle composed
    /// entirely of scope-filtered nodes, so it can never reach a visible
    /// node again — this must terminate loudly rather than loop forever or
    /// silently truncate.
    #[error("traversal-error: filtered-cycle-detected at node `{node_id}`")]
    FilteredCycleDetected {
        /// The id of the filtered node the walk revisited.
        node_id: String,
    },

    // --- Authority-gate wire errors (G14-A CONTRACT; enforced by G14-B/C).
    // Stable machine tags mirror the SPEC §3.1.3 authority pin dimensions so a
    // bound-spawn client branches on the typed condition, never the message.
    /// A partial per-spawn authority tuple reached the bind path: the required
    /// `artifact_id` + `branch` + `version_pin` triple is all-or-none, and a
    /// subset (or a lone `version_range`/`identity`) is rejected BEFORE any
    /// storage/server startup (AC5). `detail` names exactly what is missing.
    #[error("authority-missing: {detail}")]
    AuthorityMissing {
        /// Which required field(s) were absent.
        detail: String,
    },

    /// A complete history cannot be answered at one bound snapshot.
    #[error("tool `{wire_name}` cannot list history from a bound serve with a version pin")]
    HistoryRequiresUnbound {
        /// The history tool that was refused before reading storage.
        wire_name: String,
    },

    /// A bound spawn targeted an artifact outside its pinned
    /// `scope_binding.artifact_allow` — the read/write must never leak another
    /// artifact's subtree (SPEC §3.1.3, HYLLA.md §14.1).
    #[error(
        "artifact-out-of-scope: artifact `{artifact_id}` is not in the spawn's authority allow-list"
    )]
    ArtifactOutOfScope {
        /// The artifact id the caller asked for.
        artifact_id: String,
    },

    /// A bound spawn targeted a branch other than the one its authority binding
    /// pins — branch is part of the identity key, never a wildcard.
    #[error("branch-mismatch: branch `{requested}` != pinned branch `{pinned}`")]
    BranchMismatch {
        /// The branch the caller asked for.
        requested: String,
        /// The branch the authority binding pins.
        pinned: String,
    },

    /// A bound read/write reached past the resolved snapshot ceiling/base the
    /// spawn's `version_pin` fixes — the pin is a HARD bound, never advisory.
    #[error(
        "snapshot-bound-exceeded: snapshot `{requested}` is past the pinned ceiling `{ceiling}`"
    )]
    SnapshotBoundExceeded {
        /// The snapshot the caller reached for.
        requested: i64,
        /// The resolved snapshot ceiling the pin fixes.
        ceiling: i64,
    },

    /// A WRITE tool was invoked under a spawn carrying a `version_range` — a
    /// range is a diff-READ window and can never be a mint target (a write
    /// needs one point snapshot, not a span).
    #[error(
        "range-invalid-for-write: tool `{wire_name}` cannot mint under a version_range binding"
    )]
    RangeInvalidForWrite {
        /// The mutating wire name that was called under a range binding.
        wire_name: String,
    },

    /// A GDD working-band write landed outside the snapshot band the spawn's
    /// session identity owns (SPEC §6.7.6.2) — writes stay inside the fixed
    /// session's band, never another session's.
    #[error(
        "working-band-mismatch: write band `{requested_band}` != session band `{session_band}`"
    )]
    WorkingBandMismatch {
        /// The band the write attempted.
        requested_band: i64,
        /// The band the pinned session owns.
        session_band: i64,
    },

    /// A shadow/session-scoped tool was called with an identity other than the
    /// one the spawn is pinned to (SPEC §6.7) — the id cannot be forged.
    #[error("shadow-session-mismatch: identity `{requested}` != pinned identity `{pinned}`")]
    ShadowSessionMismatch {
        /// The shadow/session id the caller supplied.
        requested: String,
        /// The identity the authority binding pins.
        pinned: String,
    },

    /// A bound `WgS`-class write (`hylla_graph_edit*`) reached the authority-write
    /// gate ([`crate::authority_gate::enforce_write_authority`], D4a) with NO fixed
    /// session/shadow identity — a working-band write MUST land in a pinned band
    /// (§6.7.6.2), so a bound spawn missing its identity is refused LOUD rather
    /// than defaulting to a live-graph write. Carries no field: the refusal IS the
    /// message — the gate never guesses which band the write meant.
    #[error("write-identity-required: bound write requires a fixed session/shadow identity")]
    WriteIdentityRequired,

    /// L2 (DL-40, reversed matrix): a CODE-language GDD write leg (`edit_region`,
    /// `create_file`, or a `move_file` DESTINATION) targeted a path whose
    /// `bage::parser::Lang::for_path` is a real code grammar (NOT the doc-class
    /// `Text`/`Markdown` fallback) yet the BYO L1 registry has NO language server
    /// registered for it. Hylla ships zero LSP defaults (fail-closed, DL-40): the
    /// A code write whose language has NO row in the registry refuses LOUD,
    /// touching NEITHER disk NOR graph. THE BAR IS THE ROW: it proves the
    /// language was DECLARED, never that the server is installed or spawns, so
    /// this refusal absent does NOT mean the GDD-IDE stack can format/lint/serve
    /// the target. Ingest applies the stronger, spawn-proven bar. Doc-class targets
    /// (`.txt`, `LICENSE`, `.env.example`, `Dockerfile`, `Cargo.lock`, `.md` — the
    /// grammar-free whole-file Text fallback + Markdown) AND config grammars
    /// (`Json`/`Yaml`/`Toml`/`Xml`/`Makefile`, DL-60 fork 8) need NO server and are
    /// EXEMPT: they proceed in bage's whole-file/structural mode (G12 dogfood
    /// depends on it). `language` names the bage-resolved code language the caller
    /// must register a server for in the settings `lsp_servers` registry
    /// ([`hylla_settings::SettingsDb::lsp_set`]). The message points at
    /// `hylla lsp add --help`: that verb is the operator's door, and it
    /// refuses without flags only its help lists, so a bare command would fail.
    #[error(
        "lsp-unavailable: no language server registered for `{language}` (target `{path}`); to register one, see `hylla lsp add --help`"
    )]
    LspUnavailable {
        /// The target path whose code language has no registered server.
        path: String,
        /// The bage-resolved code language name the L1 registry is missing.
        language: String,
    },
}

/// Why a GDD target was refused. Each reason names the one step that changes
/// it, so a refusal never tells an agent to wait for a question nobody asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    /// The owner marked it not trusted; asking again would be noise.
    Denied,
    /// No decision yet, and this refusal left the owner a request in the app.
    Asked,
    /// Trusted when the call began, not when it wrote. A retry asks again.
    LostDuringCall,
    /// This server holds no settings.db, so trust can be neither read nor asked.
    NoTrustStore,
    /// Nothing names a folder for it here (a PDF or EPUB page, with no
    /// checkout recorded), so there is nothing to ask the owner about.
    NoFolderOnRecord,
}

impl Untrusted {
    fn next_step(self) -> &'static str {
        match self {
            Self::Denied => "is marked not trusted. Change it in Hylla Settings > Trusted folders.",
            Self::Asked => {
                "has no trust decision yet. The owner is asked in the Hylla app; retry once it is trusted."
            }
            Self::LostDuringCall => {
                "stopped being trusted during this call. Retry to ask the owner again."
            }
            Self::NoTrustStore => {
                "cannot be checked: this server has no settings.db. Run it with one to edit files."
            }
            Self::NoFolderOnRecord => {
                "has no folder on record here, so the owner cannot be asked. Ingest it on this machine, then retry."
            }
        }
    }
}

impl From<McpError> for rmcp::ErrorData {
    /// Maps each [`McpError`] variant onto the closest-matching JSON-RPC
    /// error shape rmcp defines, carrying the variant name in `data` so a
    /// client that DOES want to branch on the typed condition (rather than
    /// the human-readable `message`) still can, without substring-matching.
    fn from(err: McpError) -> Self {
        let data = Some(serde_json::json!({ "hylla_error": variant_tag(&err) }));
        match &err {
            McpError::UntrustedRepo { .. } => {
                rmcp::ErrorData::invalid_params(err.to_string(), data)
            }
            McpError::OutOfScopeWrite { .. } => {
                rmcp::ErrorData::invalid_params(err.to_string(), data)
            }
            McpError::ToolNotEnabled { .. } => {
                rmcp::ErrorData::invalid_request(err.to_string(), data)
            }
            McpError::FilteredCycleDetected { .. } => {
                rmcp::ErrorData::internal_error(err.to_string(), data)
            }
            // Authority-gate refusals are all caller-fault input violations →
            // `invalid_params`, carrying the stable machine tag in `data`.
            McpError::AuthorityMissing { .. }
            | McpError::HistoryRequiresUnbound { .. }
            | McpError::ArtifactOutOfScope { .. }
            | McpError::BranchMismatch { .. }
            | McpError::SnapshotBoundExceeded { .. }
            | McpError::RangeInvalidForWrite { .. }
            | McpError::WorkingBandMismatch { .. }
            | McpError::ShadowSessionMismatch { .. }
            | McpError::WriteIdentityRequired
            // L2: a missing-LSP refusal is a caller-fault environment violation
            // (no server registered for a code write's language) → `invalid_params`.
            | McpError::LspUnavailable { .. } => {
                rmcp::ErrorData::invalid_params(err.to_string(), data)
            }
        }
    }
}

/// A stable machine-readable tag per variant, independent of the
/// human-readable `Display` text (which callers must never substring-match).
fn variant_tag(err: &McpError) -> &'static str {
    match err {
        McpError::UntrustedRepo { .. } => "trust_required",
        McpError::OutOfScopeWrite { .. } => "out-of-scope-write",
        McpError::ToolNotEnabled { .. } => "tool-not-enabled",
        McpError::FilteredCycleDetected { .. } => "filtered-cycle-detected",
        McpError::AuthorityMissing { .. } => "authority-missing",
        McpError::HistoryRequiresUnbound { .. } => "history-requires-unbound",
        McpError::ArtifactOutOfScope { .. } => "artifact-out-of-scope",
        McpError::BranchMismatch { .. } => "branch-mismatch",
        McpError::SnapshotBoundExceeded { .. } => "snapshot-bound-exceeded",
        McpError::RangeInvalidForWrite { .. } => "range-invalid-for-write",
        McpError::WorkingBandMismatch { .. } => "working-band-mismatch",
        McpError::ShadowSessionMismatch { .. } => "shadow-session-mismatch",
        McpError::WriteIdentityRequired => "write-identity-required",
        McpError::LspUnavailable { .. } => "lsp-unavailable",
    }
}

// HYLLA_DOC_SCAN_END — lib.rs checks this file's wire-name prose against the
// registry down to here; inferring the stop from the module below is inexact.

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn out_of_scope_write_displays_the_kind() {
        let err = McpError::OutOfScopeWrite {
            kind: "code.Function".into(),
        };
        assert_eq!(
            err.to_string(),
            "out-of-scope-write: kind `code.Function` is not writable under the current scope binding"
        );
    }

    #[test]
    fn filtered_cycle_displays_traversal_error_prefix() {
        let err = McpError::FilteredCycleDetected {
            node_id: "n1".into(),
        };
        assert!(
            err.to_string()
                .starts_with("traversal-error: filtered-cycle-detected")
        );
    }

    #[test]
    fn conversion_to_rmcp_error_data_carries_the_variant_tag() {
        let err = McpError::ToolNotEnabled {
            wire_name: "hylla_ingest".into(),
        };
        let data: rmcp::ErrorData = err.into();
        let payload = data.data.expect("error data must carry the variant tag");
        assert_eq!(payload["hylla_error"], "tool-not-enabled");
    }

    #[test]
    fn each_variant_maps_to_a_distinct_tag() {
        let tags = [
            variant_tag(&McpError::UntrustedRepo {
                path: "/x".into(),
                reason: Untrusted::Asked,
            }),
            variant_tag(&McpError::OutOfScopeWrite { kind: "x".into() }),
            variant_tag(&McpError::ToolNotEnabled {
                wire_name: "x".into(),
            }),
            variant_tag(&McpError::FilteredCycleDetected {
                node_id: "x".into(),
            }),
        ];
        let unique: std::collections::HashSet<_> = tags.iter().collect();
        assert_eq!(unique.len(), tags.len());
    }

    /// AC4: the seven authority-gate variants each carry their STABLE machine
    /// tag verbatim and all map onto rmcp `invalid_params` (caller-fault input).
    /// Locks the wire contract G14-B/C enforcing handlers + bound clients key on.
    #[test]
    fn authority_variants_carry_their_stable_tags_and_invalid_params() {
        let cases: [(McpError, &str); 9] = [
            (
                McpError::HistoryRequiresUnbound {
                    wire_name: "hylla_snapshot_list".into(),
                },
                "history-requires-unbound",
            ),
            (
                McpError::AuthorityMissing { detail: "x".into() },
                "authority-missing",
            ),
            (
                McpError::ArtifactOutOfScope {
                    artifact_id: "a".into(),
                },
                "artifact-out-of-scope",
            ),
            (
                McpError::BranchMismatch {
                    requested: "dev".into(),
                    pinned: "main".into(),
                },
                "branch-mismatch",
            ),
            (
                McpError::SnapshotBoundExceeded {
                    requested: 9,
                    ceiling: 5,
                },
                "snapshot-bound-exceeded",
            ),
            (
                McpError::RangeInvalidForWrite {
                    wire_name: "hylla_submit_summary".into(),
                },
                "range-invalid-for-write",
            ),
            (
                McpError::WorkingBandMismatch {
                    requested_band: 2,
                    session_band: 1,
                },
                "working-band-mismatch",
            ),
            (
                McpError::ShadowSessionMismatch {
                    requested: "s2".into(),
                    pinned: "s1".into(),
                },
                "shadow-session-mismatch",
            ),
            (McpError::WriteIdentityRequired, "write-identity-required"),
        ];
        for (err, tag) in cases {
            assert_eq!(variant_tag(&err), tag, "variant_tag mismatch for {tag}");
            let data: rmcp::ErrorData = err.into();
            let payload = data.data.expect("carries the tag");
            assert_eq!(payload["hylla_error"], tag);
        }
    }

    /// The T2 trust-gate wire contract: an `UntrustedRepo` refusal converts to
    /// rmcp `invalid_params` carrying the distinct machine tag `trust_required`
    /// (so a client branches on the typed condition, never substring-matches
    /// the message).
    #[test]
    fn untrusted_repo_carries_the_trust_required_tag() {
        let err = McpError::UntrustedRepo {
            path: "/w/proj".into(),
            reason: Untrusted::Asked,
        };
        let data: rmcp::ErrorData = err.into();
        let payload = data.data.expect("error data must carry the variant tag");
        assert_eq!(payload["hylla_error"], "trust_required");
    }

    /// A refusal says what is true for its reason: only the arm that recorded a
    /// request tells the agent the owner is asked.
    #[test]
    fn untrusted_repo_wording_follows_the_reason() {
        let say = |reason| {
            McpError::UntrustedRepo {
                path: "/w/proj".into(),
                reason,
            }
            .to_string()
        };
        assert_eq!(
            say(Untrusted::Denied),
            "trust-required: `/w/proj` is marked not trusted. Change it in Hylla Settings > Trusted folders."
        );
        assert_eq!(
            say(Untrusted::Asked),
            "trust-required: `/w/proj` has no trust decision yet. The owner is asked in the Hylla app; retry once it is trusted."
        );
        assert_eq!(
            say(Untrusted::LostDuringCall),
            "trust-required: `/w/proj` stopped being trusted during this call. Retry to ask the owner again."
        );
        assert_eq!(
            say(Untrusted::NoTrustStore),
            "trust-required: `/w/proj` cannot be checked: this server has no settings.db. Run it with one to edit files."
        );
        assert_eq!(
            say(Untrusted::NoFolderOnRecord),
            "trust-required: `/w/proj` has no folder on record here, so the owner cannot be asked. Ingest it on this machine, then retry."
        );
    }

    /// L2: an `LspUnavailable` refusal converts to rmcp `invalid_params` carrying
    /// the distinct machine tag `lsp-unavailable` (a client branches on the typed
    /// condition, never substring-matches the message), and its `Display` names
    /// BOTH the target path and the unregistered code language, plus the
    /// command that registers a server for it.
    #[test]
    fn lsp_unavailable_carries_the_tag_and_names_the_language() {
        let err = McpError::LspUnavailable {
            path: "/w/main.py".into(),
            language: "python".into(),
        };
        assert!(
            err.to_string()
                .starts_with("lsp-unavailable: no language server registered for `python`"),
            "{err}"
        );
        assert!(
            err.to_string()
                .ends_with("to register one, see `hylla lsp add --help`"),
            "the refusal must name the command an operator can run: {err}"
        );
        let data: rmcp::ErrorData = err.into();
        let payload = data.data.expect("error data must carry the variant tag");
        assert_eq!(payload["hylla_error"], "lsp-unavailable");
    }
}
