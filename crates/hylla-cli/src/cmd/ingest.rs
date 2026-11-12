//! `hylla ingest repo <repo>` — walks a repo, structurally parses it, and
//! lands it in the graph via [`hylla_ingest::IngestPipeline`]; and
//! `hylla ingest retractions` — the veracity-reconcile leg (see
//! [`crate::cmd::retraction`]). The two are clap SUBCOMMANDS under `ingest`
//! ([`IngestAction`]) so the retraction leg can carry its own required args
//! without contorting the repo-ingest positional (the `subcommand_negates_reqs`
//! pattern mixes a required positional with a peer subcommand poorly — clean
//! sibling arms beat that).
//!
//! The ingest snapshot is auto-derived by ingest-count (next committed band
//! after the artifact's current max; first ingest = band 1) — the KILLED
//! unix-timestamp default is gone. Release identity is a SEPARATE axis:
//! optional `--release-version`/`--release-label` is recorded write-once in the
//! snapshot↔version mapping, except for `--allow-dirty` ingests (F11), which
//! claim none. A git ingest records the raw commit `git_hash` AND — when no
//! explicit `--release-version` is given — the HEAD first-parent `ordinal` as a
//! scheme-tagged `GitOrdinal` release value (DL-24, reversing the DL-22
//! `version=NULL` interim). An explicit `--release-version` takes DL-3
//! precedence: it records a `SemverBitpack` value and the ordinal is dropped (the
//! `git_hash` still rides along). The per-row `scheme` discriminator keeps the
//! two encodings from ever cross-comparing, so V4's release-range resolver stays
//! WITHIN one scheme.
//!
//! Binding the native pdfium library is opt-in and platform-specific: this
//! command resolves the `doc.pdfium_lib_path` config key (`hylla-config`'s
//! `HYLLA_DOC__PDFIUM_LIB_PATH` env convention) and, when set, binds
//! [`PdfiumDocLoader`] at that path so PDFs in the walk are actually loaded.
//! When the key is unset, `doc_loader` stays `None` and a PDF in the walk
//! refuses the whole ingest before any write, naming the key (SPEC INV-218).

use std::num::{NonZeroU32, NonZeroUsize};

use anyhow::Context;
use camino::{Utf8Path, Utf8PathBuf};
use clap::{Args, Subcommand, ValueEnum};
use hylla_blob_fs::FsBlobStore;
use hylla_config::{Cascade, Resolved};
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::{
    CommitProvenance, GitError, IngestError, IngestPipeline, IngestReport, head_provenance,
    normalize_doi,
};
use hylla_model::{ArtifactRef, NodeQuery, ReleaseStamp, Scope, Snapshot, Version};
use hylla_storage::{SnapshotVersion, Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use serde::Serialize;

use crate::cmd::common;
use crate::cmd::retraction::RetractionArgs;

/// The `hylla ingest` subcommand tree: structural repo/doc ingest, or the
/// retraction veracity-reconcile leg. Two peer arms (never a repo-positional +
/// negated-req contortion) so each carries only its own args.
#[derive(Debug, Subcommand)]
pub enum IngestAction {
    /// Ingest a repo/artifact/doc into the graph (`hylla ingest repo <repo>`).
    /// WARNING: ingestion runs language servers, which EXECUTE code from the
    /// ingested source. Ingest only trusted code.
    /// Hylla does not check language project-config files such as
    /// `tsconfig.json`. A malformed one neither stops nor warns this command,
    /// and the language server's own complaint about it is not relayed.
    Repo(IngestArgs),
    /// Reconcile retraction-source facts into paper `veracity`
    /// (`hylla ingest retractions`) — see [`crate::cmd::retraction`].
    Retractions(RetractionArgs),
    /// Clear a retained ingest checkpoint wedging an artifact, so a stuck
    /// artifact recovers without hand-written SQL (`hylla ingest abandon`).
    ///
    /// The door
    /// [`hylla_storage::StorageError::IngestPayloadVersionUnsupported`] names.
    // `long_about = None`: an operator reading `--help` gets the summary, never
    // rustdoc intra-doc link syntax.
    #[command(long_about = None)]
    Abandon(AbandonArgs),
}

/// CLI arguments for `hylla ingest abandon`.
///
/// Flag spellings are load-bearing: the refusal that sends an operator here
/// renders this exact invocation, so a rename breaks the only door out of a
/// wedged artifact.
#[derive(Debug, Args)]
pub struct AbandonArgs {
    /// Stable artifact identifier of the wedged artifact.
    #[arg(long)]
    pub artifact_id: String,
    /// Branch line the retained checkpoint is scoped to.
    #[arg(long, default_value = "main")]
    pub branch: String,
    /// Packed candidate snapshot, copied verbatim from the refusal. An IDENTITY
    /// match against the retained row, NOT a confirmation — a finalized
    /// candidate is the artifact's published head and readable without ever
    /// inspecting the checkpoint.
    #[arg(long)]
    pub candidate: i64,
}

/// Destroys the retained ingest checkpoint blocking `--artifact-id`/`--branch`,
/// so recovery runs through the product instead of hand-written SQL.
///
/// Prints its own report (like `skill install`) rather than joining the shared
/// `Report` seam, whose enum is outside this unit's file scope.
///
/// # Errors
/// Every storage refusal — absent checkpoint, mismatched candidate — surfaces
/// as a non-zero exit; a no-op never reads as a rescue.
pub async fn abandon(env: &common::HostEnv, args: AbandonArgs, json: bool) -> anyhow::Result<()> {
    let (dirs, cascade, embedding_dim) = common::resolve_dirs_and_embedding_dim(env).await?;
    let admission = common::resolve_root_admission(&cascade)?;
    let write_contention = common::resolve_write_contention(&cascade)?;
    let vector_index = common::resolve_vector_index(&cascade)?;
    let storage = common::open_corpus_storage_at_dim(
        &dirs.root,
        &dirs.corpus_db,
        admission,
        embedding_dim.as_ref(),
        write_contention,
        vector_index,
    )
    .await?;
    let artifact = ArtifactRef::new(args.artifact_id, args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    // Through the PORT, never the adapter inherent: the operator-facing refusal
    // text is `StorageError`'s.
    let destroyed =
        Storage::abandon_ingest_candidate(&storage, &artifact, Snapshot::new(args.candidate))
            .await
            .with_context(|| {
                format!("abandon ingest candidate {} for {artifact}", args.candidate)
            })?;
    let state = destroyed.state;
    let candidate = destroyed.candidate_snapshot.value();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "artifact_id": destroyed.artifact.artifact_id.as_str(),
                "branch": destroyed.artifact.branch.as_str(),
                "candidate": candidate,
                "state": state.as_str(),
            })
        );
    } else {
        println!("abandoned {artifact} checkpoint at candidate {candidate} (state {state})");
    }
    Ok(())
}

/// Which ingest tiers one `hylla ingest repo` run performs. The narrow tiers
/// are OPT-IN: an operator who says nothing gets [`IngestMode::Full`], so this
/// surface can never quietly hand back less than a summarized graph. Summaries
/// are the substrate concept mapping and grounded serving read, so a
/// structure-only default would make the degenerate graph the normal one.
///
/// Spellings match `hylla_ingest`'s wire tokens — one vocabulary across the two
/// surfaces, since a mode that means different things per surface is worse than
/// no mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum IngestMode {
    /// Structural + embeddings + summaries. The DEFAULT, and the only mode that
    /// yields a graph the rest of Hylla can work over. Unreachable today — see
    /// [`EnrichmentUnavailable`].
    #[default]
    Full,
    /// Structural + embeddings, no summaries.
    Embeddings,
    /// Structural only: nodes and edges, NO embeddings and NO summaries (DL-320
    /// item 4). Vector search cannot find the result by meaning, so every node
    /// and the artifact metadata carry `structural_only: true` and the report
    /// warns. Refused over a graph that already holds embeddings or summaries.
    Structural,
}

impl std::fmt::Display for IngestMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Through clap's own possible-value name, so the accepted spelling, the
        // rendered help and the declared default cannot drift apart.
        f.write_str(
            self.to_possible_value()
                .expect("no IngestMode variant is value-skipped")
                .get_name(),
        )
    }
}

/// [`IngestMode::Full`] was asked for — including by OMITTING `--mode`, which
/// is what makes `full` the default rather than an opt-in. Summaries are
/// generated by spawned harness agents and this command declares no enrichment
/// route, so there is nothing here to reach. The only alternative to refusing is
/// running the structural tiers and reporting success, which lands a
/// summary-less graph an operator cannot tell from a summarized one.
///
/// Raised BEFORE the corpus is opened and before a band is derived, so a refused
/// run leaves ZERO nodes. Distinct from — and ahead of — the pipeline's
/// EMBEDDINGS REQUIRED reject, which decides a different question (eligible
/// content with no vector route) and stays the single enforcement point for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnrichmentUnavailable;

impl std::fmt::Display for EnrichmentUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "hylla ingest repo cannot serve `--mode full`: summaries are written by spawned \
             harness agents and this command declares no enrichment route, so NOTHING was \
             ingested. Ingest with `--mode embeddings` (structural + embeddings) or `--mode \
             structural`, then summarize the result with `hylla workflow run enrich \
             --artifact-id <id> --branch <branch> --snapshot <n>`, which drives the shipped \
             enrichment definition and needs an `enrichment` agent route declared for your \
             harness.",
        )
    }
}

impl std::error::Error for EnrichmentUnavailable {}

/// CLI arguments for `hylla ingest repo`.
#[derive(Debug, Args)]
pub struct IngestArgs {
    /// Path to the repo root to ingest.
    pub repo: Utf8PathBuf,
    /// Which ingest tiers to run. OMITTED means [`IngestMode::Full`] — a
    /// default that only applied when named would not be a default.
    #[arg(long, value_enum, default_value_t = IngestMode::Full)]
    pub mode: IngestMode,
    /// Stable artifact identifier (e.g. a repo URL) — part of the
    /// identity-triple foundation key every node/edge is scoped to.
    #[arg(long)]
    pub artifact_id: String,
    /// The branch/edition/revision line this ingest pins to.
    #[arg(long, default_value = "main")]
    pub branch: String,
    /// Semantic release version (`major.minor.patch`) to record for this
    /// ingest's auto snapshot in the snapshot↔version mapping (F9). Optional;
    /// when given it takes DL-3 precedence and records a `SemverBitpack` release
    /// stamp. When OMITTED, a git ingest instead records the HEAD first-parent
    /// ordinal as a `GitOrdinal` stamp (DL-24), and a non-git ingest with no
    /// release flags records no mapping row at all. Bit-packed via the SHARED
    /// [`Version::parse_semver`] (the exact encoding MCP/fe-api use; fail-loud
    /// when a component is ≥ 2^21). Any prerelease/build tail goes in
    /// `--release-label`, never here.
    #[arg(long)]
    pub release_version: Option<String>,
    /// Prerelease/build/display label (`rc.1`, `build.7`, …) recorded in the
    /// mapping row's `label` column (F9). ORDER-NEUTRAL — never itself packed
    /// into the release identity.
    #[arg(long)]
    pub release_label: Option<String>,
    /// Ingest without recording any snapshot↔version mapping row (F11): a
    /// dirty work tree matches no commit, so claiming a release identity for
    /// it would be a lie. Suppresses the row even when `--release-version` is
    /// given; no effect on non-git ingests (which already record no row).
    #[arg(long)]
    pub allow_dirty: bool,
    /// Bind this DOI to the ingested paper's `doc.Doc` root (OQ5)
    /// so a later `hylla ingest retractions` run can match a retraction-source
    /// fact to the node whose `veracity` it grounds. The DOI is NORMALIZED
    /// ([`normalize_doi`]) before binding so it keys identically to the
    /// normalized DOI the retraction match side re-derives.
    ///
    /// FAIL-LOUD single-root (DL-42): the bind targets the SINGLE `doc.Doc`
    /// root the ingest produced. Zero roots (e.g. a `--doi` on a code repo) or
    /// MORE THAN ONE (a multi-paper walk) is a typed [`DoiBindError`], never a
    /// silent partial binding to an arbitrary root.
    #[arg(long)]
    pub doi: Option<String>,
    /// Content-split size in characters for THIS ingest, overriding whatever
    /// `ingest.split.max_chars` the cascade declares globally (DL-319: settable
    /// globally AND per ingest).
    ///
    /// Checked against the declared embedding model's cap on the SAME
    /// constructor the global value goes through, so a size no piece could ever
    /// be embedded at refuses before any write rather than reaching the walk.
    ///
    /// A run that splits nothing — `--mode structural`, an undeclared embedding
    /// route, or `fallback_policy = "reject"` — REFUSES this flag instead of
    /// dropping it. An ambient global may sit inert under such a declaration;
    /// a size typed for this one call and silently ignored is the quiet degrade
    /// splitting exists to prevent.
    #[arg(long)]
    pub split_max_chars: Option<NonZeroUsize>,
    /// What this artifact IS — `code`, `docs`, `paper`, `ebook`, or a type you
    /// declared. Required: every kind the walk finds must be one it covers.
    #[arg(long = "type")]
    pub artifact_type: String,
    /// The prompt set this corpus is summarized under (DL-253) — a user-named
    /// set such as `math-books` or `rust-project`, declared to serve `--type`.
    /// Required, every call: nothing is filled in for you. Checked BEFORE any
    /// write: a set that is undeclared, serves another type, or holds no body
    /// for a kind this ingest will summarize refuses with the graph
    /// byte-identical.
    #[arg(long)]
    pub prompt_profile: String,
    /// A gitignore-style pattern to leave out of THIS ingest, beyond
    /// `.gitignore`. Repeat for more. Not saved: pass it every call.
    #[arg(long = "ignore")]
    pub ignore: Vec<String>,
    /// Write LSP request events to this new JSONL file. No path disables the file.
    #[arg(
        long,
        requires = "request_trace_capacity",
        conflicts_with = "allow_dirty"
    )]
    pub request_trace_path: Option<Utf8PathBuf>,
    /// Maximum queued trace events. Required with the trace path.
    #[arg(long, requires = "request_trace_path")]
    pub request_trace_capacity: Option<NonZeroUsize>,
    /// Split otherwise unparseable text files as plain text. The result is weaker:
    /// chunks do not preserve the file's structure. Reports name every such file.
    #[arg(long)]
    pub plain_text: bool,
}

/// A per-ingest `--split-max-chars` this run has nowhere to apply.
///
/// Typed so an operator branches the two shapes rather than substring-matching,
/// and raised BEFORE any write so a refused flag leaves zero nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSizeUnusable {
    /// The run writes no embeddings, so no unit is an embedding unit to split.
    NoEmbeddingRoute,
    /// The declared fallback is `reject`: the operator asked for refusal of an
    /// over-cap unit, and a per-call size cannot quietly convert that to a
    /// split.
    FallbackRejects,
}

impl std::fmt::Display for SplitSizeUnusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SplitSizeUnusable::NoEmbeddingRoute => f.write_str(
                "--split-max-chars declares the size content is EMBEDDED in, but this ingest \
                 writes no embeddings (`--mode structural`, or no models.embed_content \
                 declaration resolved), so nothing was ingested. Drop the flag, or ingest with \
                 `--mode embeddings` and a declared embedding route.",
            ),
            SplitSizeUnusable::FallbackRejects => f.write_str(
                "--split-max-chars needs models.embed_content.fallback_policy = \"split\"; this \
                 declaration says \"reject\", which refuses an over-cap unit rather than \
                 splitting it, so nothing was ingested. Declare `split` to split at the size you \
                 asked for.",
            ),
        }
    }
}

impl std::error::Error for SplitSizeUnusable {}

/// The CLI-side result of `hylla ingest repo`: the committed [`IngestReport`]
/// PLUS an optional post-ingest `--doi` bind failure.
///
/// The `--doi` bind runs AFTER the graph is committed (its `doc.Doc` root must
/// exist at HEAD), so a bind failure must NOT erase the truthful record of the
/// nodes/edges already written. It is REPORTED here — surfaced in both `--json`
/// (an additive `doi_bind_error` field) and the human line — while the process
/// still exits non-zero (fail-loud, DL-46 / SPEC §1.1.22 NO SILENT CAPS; see
/// [`crate::report::Report::exit_code`]). `#[serde(flatten)]` keeps the
/// committed counts at the top level so a harness reading `nodes_written` etc.
/// is unbroken; `doi_bind_error` is omitted entirely on a clean run.
#[derive(Debug, Serialize)]
pub struct IngestRunReport {
    /// The committed structural-ingest counts (nodes/edges/blobs/windows).
    #[serde(flatten)]
    pub ingest: IngestReport,
    /// A post-ingest `--doi` bind failure, if any — the `Display` (with
    /// `anyhow` context) of the typed [`DoiBindError`]. `None` on a clean run;
    /// a non-`None` value drives a non-zero process exit while this report is
    /// still printed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doi_bind_error: Option<String>,
}

/// Ingests `args.repo` at `args.artifact_id`/`args.branch` through the storage
/// backend `env` and its rows declare, at the auto ingest-count snapshot, then
/// records the optional snapshot↔version mapping.
pub async fn run(env: &common::HostEnv, args: IngestArgs) -> anyhow::Result<IngestRunReport> {
    // FIRST, ahead of every read and every write: a mode this command cannot
    // serve must leave the corpus byte-identical, or the refusal is
    // indistinguishable from the silent partial ingest it exists to prevent.
    // Matched exhaustively so a fourth tier fails to COMPILE rather than
    // silently inheriting whichever behaviour a wildcard named.
    let request_trace = match (&args.request_trace_path, args.request_trace_capacity) {
        (Some(path), Some(capacity)) if !args.allow_dirty => {
            Some(hylla_ingest::lsp::trace::TraceDeclaration {
                path: path.clone(),
                capacity,
            })
        }
        (None, None) => None,
        _ => anyhow::bail!(
            "request trace requires a path and capacity, and cannot use --allow-dirty"
        ),
    };
    let embed_content = match args.mode {
        IngestMode::Full => return Err(EnrichmentUnavailable.into()),
        IngestMode::Embeddings => true,
        IngestMode::Structural => false,
    };
    // Beside the mode it contradicts, so the refusal costs no corpus open.
    if !embed_content && args.split_max_chars.is_some() {
        return Err(SplitSizeUnusable::NoEmbeddingRoute.into());
    }

    // Validate + bit-pack `--release-version` FIRST, before ANY write: a bad
    // flag must leave the band uncommitted. The packed value, when present,
    // takes DL-3 precedence as a `SemverBitpack` release stamp; with no
    // `--release-version` a git ingest records a `GitOrdinal` stamp (DL-24),
    // resolved in `build_release_mapping`.
    let release_version = args
        .release_version
        .as_deref()
        .map(parse_release_version)
        .transpose()?
        .map(Version::value);
    let call_ignore = hylla_ingest::CallIgnore::new(&args.ignore)?;

    // Locations resolve through the app_data_dir model (INV-010, INV-011):
    // corpus db
    // + blob root come from the resolved data-dir set, never a cwd-relative
    // `.hylla/…` path. The SAME cascade also resolves the corpus vector width
    // (dimension-FIRST): a missing/invalid `models.embed_content.embedding_dim`
    // fails loud here, before any corpus file exists, and the blob root below
    // reuses this exact resolved set rather than rebuilding a second cascade.
    let (dirs, cascade, embedding_dim) = common::resolve_dirs_and_embedding_dim(env).await?;
    let artifact = ArtifactRef::new(&args.artifact_id, &args.branch)
        .context("construct ArtifactRef from --artifact-id/--branch")?;
    // Opening seeds the shipped unit rules and server declarations, so the data
    // dir an ingest writes never lacks the declarations its graph is read by.
    let settings = common::open_settings_db(env).await?;
    // Servers are rooted at a copy under the resolved data dir, never at the
    // repository: a server writes into the tree it is rooted at, and ingest
    // must leave the checkout exactly as it found it.
    let language_servers = hylla_mcp::tools::ingest::declared_language_servers(
        &settings,
        Some(dirs.lsp_workspaces().path.as_path()),
    )
    .await
    .context("read the declared language servers ingest detects")?;
    let embedding_units = hylla_mcp::tools::ingest::declared_embedding_units(&settings)
        .await
        .context("read the declared per-language embedding units")?;
    let language_containers = settings
        .unit_language_containers()
        .await
        .context("read the declared container above the file per language")?;
    // Read BEFORE the corpus opens; the gate itself runs inside the pipeline,
    // after the walk and before the first write, on the kinds THIS ingest will
    // summarize. A body discovered missing after publication would leave a
    // graph only partly summarizable and nothing to say which nodes those are.
    let declaration =
        resolve_ingest_declaration(&settings, &args.artifact_type, &args.prompt_profile).await?;
    // Read before the corpus opens, so a malformed row refuses with nothing
    // written.
    let skip_list = hylla_mcp::tools::ingest::declared_skip_list(&settings)
        .await
        .context("read the declared ingest skip list")?;
    drop(settings);
    let admission = common::resolve_root_admission(&cascade)?;
    let write_contention = common::resolve_write_contention(&cascade)?;
    let vector_index = common::resolve_vector_index(&cascade)?;
    let storage = common::open_corpus_storage_at_dim(
        &dirs.root,
        &dirs.corpus_db,
        admission,
        embedding_dim.as_ref(),
        write_contention,
        vector_index,
    )
    .await?;

    // Default snapshot = ingest-count (band N+1 after the artifact's current
    // max; first ingest = band 1). Replaces the KILLED unix-timestamp default
    // so snapshots stay dense + monotonic per (artifact_id, branch).
    let snapshot = next_committed_snapshot(&storage, &artifact).await?;
    // Blob root = the resolved data-dir `blobs/`, NOT a cwd-relative
    // `.hylla/blobs` (INV-010): a `data_dir`/`HYLLA_DATA_DIR` override or
    // the platform default owns it, so ingest never writes under `pwd`.
    let blobs = FsBlobStore::new(dirs.blobs.path.clone());

    let doc_loader = resolve_doc_loader(&cascade)?;
    let pipeline = declaration.install(
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), doc_loader, blobs)
            .with_language_servers(language_servers)
            .with_language_containers(language_containers)
            .with_embedding_units(embedding_units)
            .with_call_ignore(call_ignore)
            .with_skip_list(skip_list)
            .with_plain_text(args.plain_text),
    );
    // A PRESENT declaration resolves through the SHARED
    // `resolve_content_embedding_runtime`, against the SAME cascade the corpus
    // width came from — the identical call `serve` makes at serve.rs:145, so
    // the two surfaces cannot disagree about a declaration that is there.
    //
    // ABSENCE STAYS THE PIPELINE GUARD'S CALL, unlike `serve`, which refuses a
    // widthless corpus outright because a vector-less corpus has nowhere for an
    // embedding to land (serve.rs:137-140), while this one-shot ingest already
    // knows its own corpus, and only the guard knows whether THIS walk carries
    // eligible content (pipeline.rs:1125-1130). Refusing here would reject a
    // contentless ingest the guard legitimately permits; deferring keeps the
    // eligible-node-count reject (`IngestError::MissingEmbeddingDeclaration`)
    // as the single enforcement point (pipeline.rs:1128, the one construction
    // site). What the resolve checks (content_runtime.rs:305-353) fails loud
    // here, before a graph row is written, though on the on-disk path the
    // corpus file and its schema already exist by then (common.rs:285-321, run
    // at :246). An unreachable `base_url` or a wire model the provider rejects
    // surfaces only at request time, mid-ingest (openai_compat.rs:88-106 builds
    // a client and stores strings).
    //
    // `--mode structural` WITHHOLDS the runtime even when the declaration
    // resolves, and DECLARES the ingest structural-only, which is what lets
    // eligible content publish vector-less under a label rather than refuse.
    let pipeline = match embedding_dim.as_ref().filter(|_| embed_content) {
        Some(corpus_dim) => {
            let runtime = hylla_ingest::resolve_content_embedding_runtime(&cascade, corpus_dim)
                .context("resolve the content-embedding runtime this ingest writes through")?;
            // The per-ingest half of DL-319, rebound on the SAME cap-checking
            // constructor the global declaration goes through, so one route
            // decides every split size and none of them can skip the check.
            let runtime = match args.split_max_chars {
                None => runtime,
                Some(chars) => {
                    if runtime.fallback() != hylla_ingest::embedding::ContentFallback::Split {
                        return Err(SplitSizeUnusable::FallbackRejects.into());
                    }
                    runtime
                        .with_split_size(chars)
                        .context("bind the --split-max-chars size this ingest splits content at")?
                }
            };
            pipeline.with_content_embedding(runtime)
        }
        None => {
            if args.split_max_chars.is_some() {
                return Err(SplitSizeUnusable::NoEmbeddingRoute.into());
            }
            if embed_content {
                pipeline
            } else {
                pipeline.with_structural_only()
            }
        }
    };
    // The mapping publishes in the SAME transaction as the graph head, so a
    // mapping the store would refuse — this commit already ingested — refuses
    // the whole ingest before any write instead of after it. A dirty tree
    // matches no commit, so `--allow-dirty` claims no release identity (F11).
    // The refusal is lifted out of `IngestError`: its transparent variant
    // forwards `source()`, so left wrapped the typed refusal is never a chain
    // element and `--json` could not report it as data.
    let ingested = if args.allow_dirty {
        pipeline
            .ingest_allow_dirty(&args.repo, artifact.clone(), snapshot, true)
            .await
    } else {
        let mapping = release_mapping(
            snapshot,
            &args.repo,
            release_version,
            args.release_label.clone(),
        )?;
        pipeline
            .ingest_with_publication_and_trace(
                &args.repo,
                artifact.clone(),
                snapshot,
                mapping,
                request_trace.as_ref(),
            )
            .await
    };
    let report = ingested
        .map_err(|err| match err {
            IngestError::LanguageServerMissing(missing) => anyhow::Error::new(missing),
            IngestError::Unparseable(refusal) => anyhow::Error::new(refusal),
            IngestError::UnsupportedLanguage(refusal) => anyhow::Error::new(refusal),
            IngestError::Refused(refusal) => anyhow::Error::new(*refusal),
            IngestError::TypeDoesNotCover(refusal) => anyhow::Error::new(refusal),
            IngestError::TypeSplitMismatch(refusal) => anyhow::Error::new(refusal),
            IngestError::EditSessionOpen(refusal) => anyhow::Error::new(refusal),
            IngestError::PlanRefused(refusal) => {
                match refusal.downcast::<hylla_prompt::ProfileResolveError>() {
                    Ok(refused) => anyhow::Error::new(*refused),
                    Err(other) => anyhow::Error::new(
                        IngestError::<hylla_doc::DocLoadError>::PlanRefused(other),
                    ),
                }
            }
            other => anyhow::Error::new(other),
        })
        .with_context(|| format!("ingest {}", args.repo))?;

    // The checkout these path ids are relative to (DL-348 item 4). Recorded
    // AFTER a successful ingest, so a refused one leaves no root behind, and
    // CANONICAL so it is the same string the GDD trust gate resolves a target
    // to. Nothing else on the machine can supply it: the corpus deliberately
    // holds no absolute path, and one trusted directory may cover many
    // artifacts, so a later reader could not tell which is which.
    let root = Utf8PathBuf::from_path_buf(
        std::fs::canonicalize(args.repo.as_std_path())
            .with_context(|| format!("canonicalize the ingested checkout {}", args.repo))?,
    )
    .map_err(|bad| anyhow::anyhow!("ingested checkout is not UTF-8: {}", bad.display()))?;
    let settings = common::open_settings_db(env).await?;
    settings
        .artifact_root_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            &root,
        )
        .await
        .context("record the checkout this artifact's path ids are relative to")?;
    // ACCEPTED RESIDUAL: the pin lands AFTER publication and cannot join the
    // corpus transaction, because the corpus and settings are separate databases
    // by ruling. A failure here is loud and a re-ingest re-records it.
    settings
        .artifact_prompt_profile_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            declaration.group(),
        )
        .await
        .context("record the prompt profile this artifact is summarized under")?;

    // OQ5 DOI binding: recorded AFTER a successful ingest so the `doc.Doc`
    // root it targets actually exists at HEAD. A binding failure (no root /
    // multi-root, DL-42) is REPORTED-NOT-FATAL (DL-46): the ingest itself
    // stands (the graph is already committed — tearing it down would be the
    // real data loss), so the committed [`IngestReport`] stays visible in
    // `--json`, and the typed bind error rides on `doi_bind_error`. The process
    // still exits non-zero (see [`crate::report::Report::exit_code`]) so the
    // operator never believes a veracity anchor was set when it was not — a
    // fail-loud surface, not a swallowed error.
    let doi_bind_error = match args.doi.as_deref() {
        Some(doi) => match bind_doi_to_single_root(&storage, &artifact, doi).await {
            Ok(()) => None,
            Err(err) => Some(format!("{err:#}")),
        },
        None => None,
    };
    Ok(IngestRunReport {
        ingest: report,
        doi_bind_error,
    })
}

/// The type and prompt set this ingest declared, through the shared entry
/// point every ingest host calls.
///
/// This function is the CLI's ADAPTER — it reads this surface's declarations and
/// adds this surface's context to a refusal. The rule itself is `hylla-prompt`'s:
/// a second copy here is how two ingest surfaces come to accept different
/// declarations for one corpus.
///
/// # Errors
/// Every refusal the shared resolution raises, each before any corpus write.
async fn resolve_ingest_declaration(
    settings: &hylla_settings::SettingsDb,
    artifact_type: &str,
    prompt_set: &str,
) -> anyhow::Result<hylla_prompt::IngestDeclaration> {
    let taxonomy = hylla_prompt::Taxonomy::resolve(Some(settings))
        .await
        .context("read the declared prompt node-type taxonomy")?;
    hylla_prompt::resolve_ingest_declaration(
        &taxonomy,
        settings,
        artifact_type,
        prompt_set,
        hylla_prompt::SUMMARIZE_ACTION,
    )
    .await
    .context("resolve the type and prompt set this ingest declared")
}

/// A `--doi` bind could not resolve to exactly ONE `doc.Doc` root (DL-42) —
/// typed so a caller branches the two fail-loud shapes rather than string-
/// matching, and the exact `Display` line is what a scripting operator sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoiBindError {
    /// The ingested artifact carried NO `doc.Doc` root to bind (e.g. `--doi`
    /// on a code-only repo, or a PDF that produced no doc spine).
    NoDocRoot {
        /// The DOI that had nothing to bind to.
        doi: String,
        /// The `artifact_id/branch` that produced no doc root.
        artifact: String,
    },
    /// The ingest produced MORE THAN ONE `doc.Doc` root; `--doi` binds a single
    /// paper, so a multi-paper walk is refused whole rather than bound to an
    /// arbitrary root (never a silent partial binding).
    MultipleDocRoots {
        /// The DOI that could not be unambiguously bound.
        doi: String,
        /// The `artifact_id/branch` with the ambiguous roots.
        artifact: String,
    },
}

impl std::fmt::Display for DoiBindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DoiBindError::NoDocRoot { doi, artifact } => write!(
                f,
                "--doi {doi} binds a doc.Doc root, but ingest of {artifact} produced none"
            ),
            DoiBindError::MultipleDocRoots { doi, artifact } => write!(
                f,
                "--doi {doi} binds a SINGLE doc.Doc root, but ingest of {artifact} produced more than one (refusing to bind an arbitrary one)"
            ),
        }
    }
}

impl std::error::Error for DoiBindError {}

/// Binds `doi` to the single `doc.Doc` root at HEAD in this artifact scope, or
/// fails loud ([`DoiBindError`]) when there is not exactly one.
///
/// Probes HEAD for `doc.Doc` nodes with an EXPLICIT `limit` of 2 (never an
/// unbounded drain, SPEC §1.1.22): one page of ≤2 is all the single-vs-many
/// decision needs — `len >= 2` (or a truncated page) is unambiguously
/// multi-root, `len == 1` is the bind target, `len == 0` is none. The DOI is
/// normalized before the write so it keys identically to the retraction match
/// side's re-derived key. Idempotent at the storage layer (re-binding the same
/// `(doi, scope, node)` is a no-op), so a re-ingest of the same paper never
/// fails on a benign repeat.
async fn bind_doi_to_single_root(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
    doi: &str,
) -> anyhow::Result<()> {
    let scope = Scope::Artifact(artifact.clone());
    let query = NodeQuery {
        scope: Some(scope.clone()),
        kinds: vec!["doc.Doc".into()],
        file_path: None,
        snapshot: None,
    };
    // limit=2: enough to distinguish none / one / many without draining.
    let page = Storage::nodes_page(storage, query, NonZeroU32::new(2).unwrap(), None)
        .await
        .context("probe doc.Doc roots for --doi binding")?;
    let artifact_label = format!("{}/{}", artifact.artifact_id, artifact.branch);
    if page.items.len() >= 2 || (page.truncated && !page.items.is_empty()) {
        return Err(DoiBindError::MultipleDocRoots {
            doi: doi.to_string(),
            artifact: artifact_label,
        }
        .into());
    }
    let Some(root) = page.items.into_iter().next() else {
        return Err(DoiBindError::NoDocRoot {
            doi: doi.to_string(),
            artifact: artifact_label,
        }
        .into());
    };
    let normalized = normalize_doi(doi).context("normalize --doi before binding")?;
    Storage::record_doi_binding(storage, &normalized, &scope, &root.core.id)
        .await
        .with_context(|| format!("bind DOI {normalized} to {}", root.core.id))?;
    Ok(())
}

/// Next COMMITTED ingest snapshot for `artifact`: band `N+1` where `N` is the
/// artifact's currently-recorded max committed band, or band `1` for a first
/// ingest (no artifact row yet). Ingest-count semantics (three-tier temporal
/// model) — the killed unix-timestamp default is gone, so repeat ingests
/// advance by exactly one dense band instead of jumping by wall-clock seconds.
/// Fail-loud on any storage read error or band overflow; never a coerced
/// snapshot. The result is strictly forward of `latest_version`, so the
/// pipeline's own forward-only guard always admits it.
pub(crate) async fn next_committed_snapshot(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
) -> anyhow::Result<Snapshot> {
    let next_band = match Storage::get_artifact(storage, artifact).await {
        Ok(meta) => meta
            .latest_version
            .band()
            .checked_add(1)
            .context("committed snapshot band overflow computing next ingest snapshot")?,
        Err(StorageError::ArtifactNotFound(_)) => 1,
        Err(other) => {
            return Err(anyhow::Error::new(other)
                .context("read artifact latest_version for default ingest snapshot"));
        }
    };
    Snapshot::committed(next_band).context("construct next committed ingest snapshot")
}

/// Parses `--release-version` into the bit-packed release identity ([`Version`])
/// through the SHARED [`Version::parse_semver`] (F2 single-source) — the ONE
/// semver→identity encoding CLI/MCP/fe-api all use, so the
/// `snapshot_versions.version` column stays one comparable encoding (a
/// hand-rolled duplicate here previously risked divergence from that shared
/// parser). The typed [`hylla_model::release::SemverParseError`] is wrapped with
/// the CLI flag name as `anyhow` context (fail-loud: exactly three dot-separated
/// `u32` components each `< 2^21`; a prerelease/build tail belongs in
/// `--release-label`, so `1.2.3-rc.1` is a loud error, never a truncated
/// `1.2.3`).
fn parse_release_version(s: &str) -> anyhow::Result<Version> {
    Version::parse_semver(s).with_context(|| {
        format!("--release-version {s:?} (put any prerelease/build tail in --release-label)")
    })
}

/// The snapshot↔version mapping this ingest publishes, or `None` when there is
/// no release identity to claim.
///
/// A non-git root carries no provenance; any other git error is fail-loud,
/// before any write.
fn release_mapping(
    snapshot: Snapshot,
    repo: &Utf8Path,
    release_version: Option<i64>,
    release_label: Option<String>,
) -> anyhow::Result<Option<SnapshotVersion>> {
    let provenance = match head_provenance(repo) {
        Ok(prov) => Some(prov),
        Err(GitError::NotAGitRepo { .. }) => None,
        Err(other) => {
            return Err(anyhow::Error::new(other)
                .context("resolve git HEAD provenance for snapshot↔version mapping"));
        }
    };
    Ok(build_release_mapping(
        snapshot,
        release_version,
        release_label,
        provenance.as_ref(),
    ))
}

/// Composes the write-once snapshot↔version mapping row (pure, no I/O), or
/// `None` when there is no release identity to claim (a non-git ingest with no
/// `--release-version`/`--release-label`).
///
/// SCHEME-TAGGED `version` (DL-24/DL-25 [`ReleaseStamp`]). The recorded release
/// value is one of two scheme-tagged encodings, chosen by DL-3 precedence:
/// - EXPLICIT `--release-version` ⇒ a `SemverBitpack` stamp (the pre-bit-packed
///   value). An explicit release WINS even on a git repo, so the git ordinal is
///   NOT recorded — only `git_hash` rides along as raw provenance.
/// - AUTO-GIT (git provenance present, no explicit release) ⇒ a `GitOrdinal`
///   stamp of the HEAD first-parent `ordinal` (VD3 — reversing the DL-22
///   `version=NULL` interim). The ordinal is now a first-class range-queryable
///   version WITHIN the `GitOrdinal` scheme; the persisted per-row `scheme`
///   discriminator keeps it from ever cross-comparing against a `SemverBitpack`
///   value, so V4's resolver stays within one scheme (the DL-22 mis-order is now
///   structurally impossible, not avoided by dropping the ordinal).
/// - NO provenance + no explicit release ⇒ `version: None` (a label-only row, or
///   nothing to claim), unchanged.
fn build_release_mapping(
    snapshot: Snapshot,
    release_version: Option<i64>,
    release_label: Option<String>,
    provenance: Option<&CommitProvenance>,
) -> Option<SnapshotVersion> {
    let git_hash = provenance.map(|p| p.hash.clone());
    // DL-3 precedence + DL-24 recording. An explicit `--release-version` WINS as
    // a `SemverBitpack` stamp (the git ordinal, if any, is dropped — only its
    // `git_hash` is kept below). With no explicit release, an auto-git ingest
    // stamps the HEAD first-parent `ordinal` as a `GitOrdinal` release value; its
    // scheme tag keeps it range-queryable WITHIN its own scheme, never cross-
    // compared against a `SemverBitpack` value. A non-git ingest (no provenance)
    // with no explicit release has no version to claim.
    let version = match (release_version, provenance) {
        (Some(packed), _) => Some(ReleaseStamp::semver_bitpack(packed)),
        (None, Some(prov)) => Some(ReleaseStamp::git_ordinal(prov.ordinal)),
        (None, None) => None,
    };
    if version.is_none() && release_label.is_none() && git_hash.is_none() {
        return None;
    }
    Some(SnapshotVersion {
        snapshot,
        version,
        label: release_label,
        git_hash,
    })
}

/// Resolves `doc.pdfium_lib_path` from `cascade` and, when set, binds
/// [`PdfiumDocLoader`] at that path under the declared `doc.pdf_gate` caps.
///
/// `cascade` is the settings-aware one, so the `doc` and `doc.pdf_gate` rows
/// reach the loader. A binding failure (e.g. the configured path has no native
/// pdfium library) is a loud, typed error via `anyhow::Context` — never silently
/// falling back to "no doc loader" the way an unset key does, because the
/// operator explicitly asked for PDF support and got a broken path instead.
fn resolve_doc_loader(cascade: &Cascade) -> anyhow::Result<Option<PdfiumDocLoader>> {
    let lib_path: Option<Resolved<String>> =
        hylla_config::resolve_pdfium_lib_path(cascade).context("resolve doc.pdfium_lib_path")?;
    let Some(lib_path) = lib_path else {
        return Ok(None);
    };
    let declared = hylla_config::resolve_pdf_gate_caps(cascade)
        .context("resolve the doc.pdf_gate caps every PDF is screened under")?;
    let caps = hylla_doc::PdfGateCaps::from_declared(&declared)
        .context("read the declared doc.pdf_gate caps")?;
    let loader =
        PdfiumDocLoader::bind_at(&pdfium_lib_dir(&lib_path.value), caps).with_context(|| {
            format!(
                "bind native pdfium library at doc.pdfium_lib_path={}",
                lib_path.value
            )
        })?;
    Ok(Some(loader))
}

/// [`PdfiumDocLoader::bind_at`] wants the DIRECTORY containing the native
/// library, but `doc.pdfium_lib_path` (matching the value operators
/// naturally have on hand — the full path to `libpdfium.dylib`/`.so`/`.dll`
/// itself) may name the library file directly. When the configured path is
/// an existing file, this resolves to its parent directory; otherwise the
/// configured path is assumed to already be a directory.
fn pdfium_lib_dir(configured: &str) -> Utf8PathBuf {
    let path = Utf8Path::new(configured);
    if path.is_file() {
        path.parent()
            .map(Utf8Path::to_owned)
            .unwrap_or_else(|| path.to_owned())
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use pretty_assertions::assert_eq;

    use super::*;

    use hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM;

    /// A `models.embed_content` declaration routed at a LIVE loopback echo
    /// endpoint.
    ///
    /// Ingest DIALS the declared route (unlike `serve`, which only resolves
    /// it), so a declaration pointing nowhere trades the missing-declaration
    /// reject for a transport error. The endpoint echoes one vector per posted
    /// input, so no fixture pins a count these real-corpus walks decide.
    fn embed_declaration() -> Vec<(&'static str, serde_json::Value)> {
        let base_url =
            hylla_test_support::fixture_server::spawn_echo_embeddings_server(FIXTURE_EMBEDDING_DIM);
        hylla_test_support::embed_content_rows(&format!("{base_url}/v1"))
            .into_iter()
            .map(|(key, value)| (key, serde_json::from_str(&value).expect("a json row")))
            .collect()
    }

    /// A data root at `root` whose real `settings.db` holds `rows` plus the
    /// `storage` row placing the corpus at `db_path`, and the environment
    /// naming the root — never the platform app_data_dir.
    async fn data_root(
        root: &std::path::Path,
        db_path: &str,
        rows: Vec<(&str, serde_json::Value)>,
    ) -> common::HostEnv {
        let root = camino::Utf8PathBuf::from_path_buf(root.to_path_buf()).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let db = hylla_settings::SettingsDb::open(&root.join("settings.db"))
            .await
            .expect("open settings.db");
        db.setting_set(
            hylla_config::STORAGE_ROW,
            &serde_json::json!({ "db_path": db_path }),
        )
        .await
        .expect("write the storage row");
        for (key, value) in rows {
            db.setting_set(key, &value).await.expect("write the row");
        }
        common::HostEnv::with_data_dir(&root)
    }

    /// Real, no-Docker fast-tier smoke test: ingests a tiny real fixture
    /// repo (one Rust source file, real bage parsing — no mocks) into an
    /// in-memory SQLite-backed store and asserts real, non-zero counts
    /// (SPEC §1.1.22 — the whole point of `IngestReport` existing is to
    /// never report a placeholder zero on a successful ingest).
    #[tokio::test]
    async fn ingest_smoke_on_a_real_fixture_repo_reports_non_zero_counts() {
        let repo_dir = tempfile::tempdir().unwrap();
        hylla_test_support::fixtures::write_rust_crate(
            repo_dir.path(),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        );

        let config_dir = tempfile::tempdir().unwrap();
        // The data root keeps blobs/settings under the temp dir (never the real
        // platform app_data_dir) while `:memory:` keeps the corpus off disk.
        let config_path = data_root(config_dir.path(), ":memory:", embed_declaration()).await;

        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();
        let report = run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/cli-ingest-fixture".to_string(),
                branch: "main".to_string(),
                release_version: None,
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect("ingest a real fixture repo");

        // lib.rs and its Cargo.toml.
        assert_eq!(report.ingest.files_walked, 2);
        assert_eq!(report.ingest.files_ingested, 2);
        assert_eq!(report.ingest.files_skipped, 0);
        assert!(
            report.ingest.nodes_written > 0,
            "expected real non-zero node count"
        );
        assert!(report.doi_bind_error.is_none(), "no --doi given");
    }

    /// A one-Rust-file repo — real bage parsing, real eligible content — plus a
    /// data root under `config_dir` whose `settings.db` holds `declaration`.
    /// Returns the environment the `run` calls below drive.
    ///
    /// The corpus is ON DISK, under `config_dir`: `:memory:` dies with the
    /// storage handle `run` owns, leaving a caller nothing to read back, and
    /// what this ingest actually persisted is the only honest oracle.
    async fn repo_and_config(
        repo_dir: &tempfile::TempDir,
        config_dir: &tempfile::TempDir,
        declaration: Vec<(&str, serde_json::Value)>,
    ) -> (camino::Utf8PathBuf, common::HostEnv) {
        hylla_test_support::fixtures::write_rust_crate(
            repo_dir.path(),
            "pub fn greet() -> &'static str {\n    \"hello\"\n}\n",
        );
        let config_path = data_root(
            config_dir.path(),
            config_dir.path().join("corpus.sqlite3").to_str().unwrap(),
            declaration,
        )
        .await;
        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();
        (repo, config_path)
    }

    /// Every pre-existing arm asserts a STRUCTURAL outcome, so it asks for the
    /// tier it actually exercises. `full` is exercised by the arms that own it.
    fn ingest_args(repo: camino::Utf8PathBuf, artifact_id: &str) -> IngestArgs {
        IngestArgs {
            repo,
            mode: IngestMode::Embeddings,
            artifact_id: artifact_id.to_string(),
            branch: "main".to_string(),
            release_version: None,
            release_label: None,
            allow_dirty: false,
            doi: None,
            split_max_chars: None,
            request_trace_path: None,
            request_trace_capacity: None,
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            plain_text: false,
        }
    }

    /// Reopens the corpus `config_path`'s own declarations resolve, so an arm
    /// reads back what the run under test really persisted rather than what it
    /// reported.
    async fn reopen_corpus(config_path: &common::HostEnv) -> SqliteStorage {
        let (dirs, cascade, embedding_dim) = common::resolve_dirs_and_embedding_dim(config_path)
            .await
            .expect("resolve the corpus location from the same cascade the run under test used");
        let write_contention =
            common::resolve_write_contention(&cascade).expect("declared contention policy");
        let vector_index =
            common::resolve_vector_index(&cascade).expect("declared search.vector index");
        let admission =
            common::resolve_root_admission(&cascade).expect("declared root admission wait");
        common::open_corpus_storage_at_dim(
            &dirs.root,
            &dirs.corpus_db,
            admission,
            embedding_dim.as_ref(),
            write_contention,
            vector_index,
        )
        .await
        .expect("reopen the corpus the run under test owned")
    }

    /// An embedding is a GRAPH-VALIDITY property, not a provider preference: an
    /// ingest carrying eligible content may never publish a vector-less result.
    /// Enforcing that is NOT this surface's call — it defers to the pipeline's
    /// eligible-node-count guard (pipeline.rs:1125-1130), which refuses only
    /// when the walk carries eligible content and lets a contentless ingest
    /// publish. Asserted on the OUTCOME both ways: an UNDECLARED walk carrying
    /// eligible content is REFUSED with the typed eligible-count reject and
    /// publishes no node, while the DECLARED control over the identical repo
    /// leaves real vector rows behind.
    ///
    /// Both arms read the CORPUS, never the run's receipt: a report can be green
    /// over a wholly vector-less publish, which is precisely the falsifier. `k`
    /// exceeds the published node count, so a nonempty hit set cannot be a
    /// truncation artifact, and the probe vector carries the width the declared
    /// endpoint answers in.
    ///
    /// The control is the load-bearing half — a resolver that refused
    /// unconditionally would satisfy the reject arm alone.
    #[tokio::test]
    async fn undeclared_cli_ingest_is_refused_while_the_declared_control_embeds() {
        let undeclared_repo = tempfile::tempdir().unwrap();
        let undeclared_config = tempfile::tempdir().unwrap();
        let (repo, config_path) =
            repo_and_config(&undeclared_repo, &undeclared_config, Vec::new()).await;
        let error = run(
            &config_path,
            ingest_args(repo, "github.com/hylla-io/cli-undeclared-fixture"),
        )
        .await
        .expect_err("an undeclared ingest carrying eligible content must be refused");
        let typed = error
            .downcast_ref::<hylla_ingest::IngestError<hylla_doc::DocLoadError>>()
            .unwrap_or_else(|| panic!("expected a typed IngestError, got {error:#}"));
        assert!(
            matches!(
                typed,
                hylla_ingest::IngestError::MissingEmbeddingDeclaration { eligible_nodes }
                    if *eligible_nodes > 0
            ),
            "expected MissingEmbeddingDeclaration naming a real eligible count, got {typed:?}"
        );
        // A first-ever ingest has no closed history, so the open head IS the
        // artifact's whole committed footprint.
        let refused = Scope::Artifact(
            ArtifactRef::new("github.com/hylla-io/cli-undeclared-fixture", "main").unwrap(),
        );
        let storage = reopen_corpus(&config_path).await;
        assert_eq!(
            Storage::graph_head(&storage, Some(refused))
                .await
                .expect("read the refused artifact's head")
                .node_count,
            0,
            "a refused ingest publishes no node"
        );

        let declared_repo = tempfile::tempdir().unwrap();
        let declared_config = tempfile::tempdir().unwrap();
        let (repo, config_path) =
            repo_and_config(&declared_repo, &declared_config, embed_declaration()).await;
        run(
            &config_path,
            ingest_args(repo, "github.com/hylla-io/cli-declared-fixture"),
        )
        .await
        .expect("a declared ingest over the identical repo must publish");

        let declared = Scope::Artifact(
            ArtifactRef::new("github.com/hylla-io/cli-declared-fixture", "main").unwrap(),
        );
        let storage = reopen_corpus(&config_path).await;
        let published = Storage::graph_head(&storage, Some(declared.clone()))
            .await
            .expect("read the declared artifact's head")
            .node_count;
        assert!(published > 0, "the declared control published no node");
        let k = NonZeroU32::new(
            u32::try_from(published)
                .expect("fixture node count fits u32")
                .saturating_add(1),
        )
        .expect("k exceeds the published node count");
        let vectors = Storage::vector(&storage)
            .expect("a declared corpus carries vector capability")
            .top_k(&[0.5_f32; FIXTURE_EMBEDDING_DIM], k, Some(&declared))
            .await
            .expect("read the persisted vectors back");
        assert!(
            !vectors.is_empty(),
            "the declared control left no open node_embeddings row"
        );
    }

    /// The load-bearing live-wiring proof: with `doc.pdfium_lib_path` declared
    /// in the `doc` settings row to the native pdfium library FILE, ingesting
    /// a two-PDF corpus loads and parses both PDFs, every page of each — not
    /// skipped as `NoDocLoaderConfigured`.
    #[tokio::test]
    async fn ingest_wires_the_configured_pdfium_lib_path_and_loads_real_pdfs() {
        let Some(dir) = hylla_test_support::pdfium::pdfium_lib_dir_or_skip(
            "ingest_wires_the_configured_pdfium_lib_path_and_loads_real_pdfs",
        ) else {
            return;
        };
        let lib_path = dir.join(hylla_test_support::pdfium::LIBRARY_NAME);
        let papers = tempfile::tempdir().unwrap();
        for (name, pages) in [
            (
                "one.pdf",
                &[&["Paper one, page one."][..], &["Page two."]][..],
            ),
            (
                "two.pdf",
                &[&["Paper two.", "", "Its second line."][..]][..],
            ),
        ] {
            std::fs::write(
                papers.path().join(name),
                hylla_test_support::pdf::paged_pdf_bytes(pages),
            )
            .unwrap();
        }
        let papers_dir = camino::Utf8PathBuf::from_path_buf(papers.path().to_path_buf()).unwrap();

        let config_dir = tempfile::tempdir().unwrap();
        // The data root keeps blobs/settings under the temp dir (never the real
        // platform app_data_dir) while `:memory:` keeps the corpus off disk.
        let mut rows = embed_declaration();
        rows.push((
            hylla_config::DOC_ROW,
            serde_json::json!({"pdfium_lib_path": lib_path.to_str().expect("utf8 pdfium path")}),
        ));
        let config_path = data_root(config_dir.path(), ":memory:", rows).await;

        let report = run(
            &config_path,
            IngestArgs {
                repo: papers_dir,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/pdf-wiring-fixture".to_string(),
                branch: "main".to_string(),
                release_version: None,
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "paper".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect("ingest the PDF corpus with pdfium wired");

        assert_eq!(report.ingest.files_ingested, 2, "both PDFs must be loaded");
        assert_eq!(
            report.ingest.files_skipped, 0,
            "no PDF should be skipped once doc.pdfium_lib_path is wired: {report:?}"
        );
        // Two `doc.Doc` + three `doc.Page` + at least one `doc.Chunk` per page:
        // only a loader that read every page reaches it.
        assert!(
            report.ingest.nodes_written >= 8,
            "expected a doc, its pages and their chunks for both PDFs, got: {report:?}"
        );
    }

    /// A `doc.pdf_gate` row stored through `hylla settings set` reaches the
    /// loader an ingest binds: a PDF over the row's cap is refused by the gate,
    /// naming that cap. The shipped cap is 256 MiB, so `cap of 64` can only
    /// come from the row.
    ///
    /// pdfium comes from the shared test finder, declared through the `doc`
    /// row.
    #[tokio::test]
    async fn a_settings_row_pdf_gate_cap_refuses_an_ingested_pdf() {
        let Some(lib_dir) = hylla_test_support::pdfium::pdfium_lib_dir_or_skip(
            "a_settings_row_pdf_gate_cap_refuses_an_ingested_pdf",
        ) else {
            return;
        };
        let library = lib_dir.to_str().expect("utf8 pdfium dir");

        let config_dir = tempfile::tempdir().unwrap();
        let mut rows = embed_declaration();
        rows.push((
            hylla_config::DOC_ROW,
            serde_json::json!({ "pdfium_lib_path": library }),
        ));
        let config_path = data_root(config_dir.path(), ":memory:", rows).await;
        crate::cmd::settings::run(
            &config_path,
            crate::cmd::settings::SettingsArgs {
                action: crate::cmd::settings::SettingsAction::Set {
                    key: "doc.pdf_gate".into(),
                    value: Some(r#"{"max_file_bytes": 64}"#.into()),
                    file: None,
                    expected: None,
                },
            },
        )
        .await
        .expect("store the doc.pdf_gate row");

        let repo_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            repo_dir.path().join("paper.pdf"),
            format!("%PDF-1.4\n{}", "%".repeat(200)),
        )
        .unwrap();
        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();

        let result = run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/pdf-gate-row".to_string(),
                branch: "main".to_string(),
                release_version: None,
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "paper".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await;
        let chain = format!("{:#}", result.expect_err("the row's cap refuses the pdf"));
        assert!(
            chain.contains("pdf too large") && chain.contains("cap of 64"),
            "expected the declared cap to refuse: {chain}"
        );
    }

    /// An invalid `--artifact-id` surfaces as an error whose ROOT CAUSE is
    /// still the concrete typed `hylla_model::ModelError` (reachable via
    /// `anyhow::Error::downcast_ref`, never lost behind a flattened
    /// string) — the pipeline's own `IngestError::NotForward`
    /// forward-only-guard coverage lives in `hylla-ingest`'s own test suite
    /// (it needs a shared store across two `apply` calls, which is that
    /// crate's fixture, not this CLI wiring's concern).
    #[tokio::test]
    async fn invalid_artifact_id_error_downcasts_to_the_typed_model_error() {
        let repo_dir = tempfile::tempdir().unwrap();
        std::fs::write(repo_dir.path().join("lib.rs"), "pub fn f() {}\n").unwrap();
        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();

        let config_dir = tempfile::tempdir().unwrap();
        // The data root keeps blobs/settings under the temp dir (never the real
        // platform app_data_dir) while `:memory:` keeps the corpus off disk.
        let config_path = data_root(config_dir.path(), ":memory:", Vec::new()).await;

        let err = run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: String::new(),
                branch: "main".to_string(),
                release_version: None,
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect_err("empty artifact_id must be rejected");
        assert_eq!(
            err.downcast_ref::<hylla_model::ModelError>(),
            Some(&hylla_model::ModelError::EmptyArtifactId)
        );
    }

    /// A fresh data root whose `storage` row points at a real on-disk SQLite
    /// file — so successive `run` calls (and a post-run read-back handle) all
    /// share ONE database, which `:memory:` cannot provide — holding `rows`
    /// too (none for the arms that reject before any content is reached and
    /// so declare no embedding route).
    ///
    /// The root is the sandbox's own: the `storage` row moves the corpus only,
    /// so without it `settings.db` and `blobs/` would resolve under the
    /// developer's real platform root. The caller holds the root for as long
    /// as the test runs: nothing removes it at process exit.
    async fn write_file_db_config(
        db_path: &std::path::Path,
        rows: Vec<(&str, serde_json::Value)>,
    ) -> (tempfile::TempDir, common::HostEnv) {
        let config_dir = tempfile::tempdir().unwrap();
        let env = data_root(config_dir.path(), db_path.to_str().unwrap(), rows).await;
        (config_dir, env)
    }

    fn assert_file_db_config_leaves_nothing_behind(test: &str) {
        let left = hylla_test_support::tmp_leak::left_in_tmp(
            &format!("cmd::ingest::tests::{test}"),
            false,
        );
        assert_eq!(
            left,
            Vec::<String>::new(),
            "{test}: a data root outlived it"
        );
    }

    // Each child needs its own test budget and post-exit cleanup check.
    #[test]
    fn file_db_config_leaves_nothing_behind_after_allow_dirty() {
        assert_file_db_config_leaves_nothing_behind(
            "allow_dirty_records_no_mapping_row_even_with_release_version",
        );
    }

    #[test]
    fn file_db_config_leaves_nothing_behind_after_repeat_ingests() {
        assert_file_db_config_leaves_nothing_behind(
            "default_snapshot_is_monotonic_ingest_count_across_repeat_ingests",
        );
    }

    #[test]
    fn file_db_config_leaves_nothing_behind_after_doi_bind_failure() {
        assert_file_db_config_leaves_nothing_behind(
            "doi_bind_failure_is_reported_not_fatal_report_prints_but_exits_nonzero",
        );
    }

    #[test]
    fn file_db_config_leaves_nothing_behind_after_malformed_release_version() {
        assert_file_db_config_leaves_nothing_behind(
            "malformed_release_version_rejected_before_any_write_leaves_no_artifact",
        );
    }

    #[test]
    fn file_db_config_leaves_nothing_behind_after_non_numeric_release_version() {
        assert_file_db_config_leaves_nothing_behind(
            "non_numeric_release_version_rejected_before_any_write_leaves_no_artifact",
        );
    }

    #[test]
    fn file_db_config_leaves_nothing_behind_after_release_label() {
        assert_file_db_config_leaves_nothing_behind(
            "release_label_only_records_a_version_null_labelled_row",
        );
    }

    #[test]
    fn file_db_config_leaves_nothing_behind_after_release_version() {
        assert_file_db_config_leaves_nothing_behind(
            "release_version_bitpacks_into_a_write_once_mapping_row",
        );
    }

    /// A one-file repo in a language no server reads. The tests using it are
    /// about what an ingest records (bands, release rows, the DOI bind, the
    /// data root), not about any language, and a Rust crate would start a
    /// cold rust-analyzer for each ingest: seconds alone, and far more on a
    /// loaded machine. The Rust smoke test above keeps that path covered.
    fn tiny_repo() -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let repo_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            repo_dir.path().join("NOTES.md"),
            "# Notes\n\nOne paragraph to ingest.\n",
        )
        .unwrap();
        let repo = camino::Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).unwrap();
        (repo_dir, repo)
    }

    /// Default snapshot = ingest-count (NOT the killed unix-timestamp): two
    /// successive ingests of the same repo into ONE real on-disk SQLite db
    /// advance the artifact's recorded snapshot by exactly one committed band
    /// (1 → 2), monotonic per (artifact, branch).
    #[tokio::test]
    async fn default_snapshot_is_monotonic_ingest_count_across_repeat_ingests() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), embed_declaration()).await;

        let mk = || IngestArgs {
            repo: repo.clone(),
            mode: IngestMode::Embeddings,
            artifact_id: "github.com/hylla-io/monotonic".to_string(),
            branch: "main".to_string(),
            release_version: None,
            release_label: None,
            allow_dirty: false,
            doi: None,
            split_max_chars: None,
            request_trace_path: None,
            request_trace_capacity: None,
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
            plain_text: false,
        };
        let artifact = ArtifactRef::new("github.com/hylla-io/monotonic", "main").unwrap();

        run(&config_path, mk()).await.expect("first ingest");
        let storage = common::open_storage(&config_path).await.unwrap();
        assert_eq!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(1).unwrap(),
            "first ingest lands committed band 1"
        );
        drop(storage);

        run(&config_path, mk()).await.expect("second ingest");
        let storage = common::open_storage(&config_path).await.unwrap();
        assert_eq!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(2).unwrap(),
            "repeat ingest advances by exactly one band (ingest-count, not timestamp)"
        );
    }

    /// `--release-version 1.2.3` on a NON-git fixture records ONE write-once
    /// mapping row whose `version` is the bit-packed identity; `git_hash`/
    /// `label` stay `None`, keyed at the auto ingest-count snapshot (band 1).
    #[tokio::test]
    async fn release_version_bitpacks_into_a_write_once_mapping_row() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), embed_declaration()).await;

        run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/release".to_string(),
                branch: "main".to_string(),
                release_version: Some("1.2.3".to_string()),
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect("ingest with a release version");

        let storage = common::open_storage(&config_path).await.unwrap();
        let artifact = ArtifactRef::new("github.com/hylla-io/release", "main").unwrap();
        let rows = Storage::snapshot_versions(&storage, &artifact)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "one mapping row: {rows:?}");
        let row = &rows[0];
        assert_eq!(row.snapshot, Snapshot::committed(1).unwrap());
        assert_eq!(
            row.version,
            Some(ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap())),
            "explicit --release-version stamps SemverBitpack"
        );
        assert_eq!(row.label, None);
        assert_eq!(row.git_hash, None, "non-git fixture claims no hash");
    }

    /// `--release-label` with NO `--release-version` records a `version: None`
    /// row carrying just the order-neutral label (F9 label-only path).
    #[tokio::test]
    async fn release_label_only_records_a_version_null_labelled_row() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), embed_declaration()).await;

        run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/labelled".to_string(),
                branch: "main".to_string(),
                release_version: None,
                release_label: Some("rc.1".to_string()),
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect("ingest with a release label only");

        let storage = common::open_storage(&config_path).await.unwrap();
        let artifact = ArtifactRef::new("github.com/hylla-io/labelled", "main").unwrap();
        let rows = Storage::snapshot_versions(&storage, &artifact)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "one mapping row: {rows:?}");
        assert_eq!(rows[0].version, None, "label-only claims no release value");
        assert_eq!(rows[0].label, Some("rc.1".to_string()));
        assert_eq!(rows[0].git_hash, None);
    }

    /// F11: `allow_dirty` records NO mapping row even when `--release-version`
    /// is supplied — a dirty tree matches no commit, so it claims no release
    /// identity. `snapshot_versions` stays empty.
    #[tokio::test]
    async fn allow_dirty_records_no_mapping_row_even_with_release_version() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), embed_declaration()).await;

        run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/dirty".to_string(),
                branch: "main".to_string(),
                release_version: Some("9.9.9".to_string()),
                release_label: Some("rc.1".to_string()),
                allow_dirty: true,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect("ingest with allow_dirty");

        let storage = common::open_storage(&config_path).await.unwrap();
        let artifact = ArtifactRef::new("github.com/hylla-io/dirty", "main").unwrap();
        let rows = Storage::snapshot_versions(&storage, &artifact)
            .await
            .unwrap();
        assert!(rows.is_empty(), "allow_dirty must record no row: {rows:?}");
    }

    /// REFUTE-1 lock: a malformed/overflowing `--release-version` is rejected
    /// BEFORE `pipeline.ingest` runs, so NO committed band is consumed — the
    /// artifact must be ABSENT after the error. `2097152.0.0` = component ≥
    /// 2^21 (a typed overflow),
    /// exercising the pack path, not just the split path.
    #[tokio::test]
    async fn malformed_release_version_rejected_before_any_write_leaves_no_artifact() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), Vec::new()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/overflow", "main").unwrap();

        let err = run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/overflow".to_string(),
                branch: "main".to_string(),
                release_version: Some("2097152.0.0".to_string()),
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect_err("component >= 2^21 must be rejected up-front");
        assert!(
            format!("{err:#}").contains("release-version"),
            "error is the release-version pack failure: {err:#}"
        );

        // Band never consumed: the artifact row does not exist. If parsing had
        // (as in the pre-fix code) run AFTER `ingest`, band 1 would be committed
        // and `get_artifact` would succeed.
        let storage = common::open_storage(&config_path).await.unwrap();
        let missing = Storage::get_artifact(&storage, &artifact).await;
        assert!(
            matches!(missing, Err(StorageError::ArtifactNotFound(_))),
            "malformed --release-version must not consume a band: {missing:?}"
        );
    }

    /// Companion to the overflow case: a malformed (non-numeric) triple is ALSO
    /// rejected before any write. Locks that the parse-before-ingest hoist
    /// covers the whole `parse_release_version` fail surface, not one variant.
    ///
    /// GAP (honest): the git-repo mapping path — where no `--release-version` is
    /// given and the recorded row is a `GitOrdinal` stamp + `git_hash` (DL-24) —
    /// has its version-SELECTION logic locked by
    /// `auto_git_ingest_records_git_ordinal_stamp_keeping_git_hash` and its
    /// record→read-back→resolve composition locked by
    /// `auto_git_rows_resolve_by_ordinal_and_git_hash_identically` /
    /// `mixed_scheme_rows_ambiguous_none_resolve_per_scheme` (synthetic
    /// [`CommitProvenance`] into REAL SQLite + the REAL `hylla_mcp` resolver). The
    /// `head_provenance` WIRING through `run` is NOT exercised end-to-end here.
    /// This crate's `gix` dev-dependency can commit the fixture such a test
    /// needs; until one exists, the first-parent ordinals themselves — two
    /// commits ⇒ consecutive ordinals 1,2 — are covered by `hylla-ingest`'s own
    /// `git.rs` `head_provenance` tests against real gix fixtures, and this
    /// suite composes onto those verified ordinals.
    #[tokio::test]
    async fn non_numeric_release_version_rejected_before_any_write_leaves_no_artifact() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), Vec::new()).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/badver", "main").unwrap();

        let err = run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/badver".to_string(),
                branch: "main".to_string(),
                release_version: Some("1.2.x".to_string()),
                release_label: None,
                allow_dirty: false,
                doi: None,
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect_err("non-numeric component must be rejected up-front");
        // IDENTITY, not merely "some error": a FOREIGN reject (this config
        // declares no embedding route, so the pipeline guard is one ordering
        // regression away from firing first) leaves the artifact absent too, and
        // the absence assertion below would stay green over a broken ordering.
        assert_eq!(
            err.downcast_ref::<hylla_model::release::SemverParseError>(),
            Some(&hylla_model::release::SemverParseError::Component {
                component: "patch",
                value: "x".to_owned(),
            }),
            "reject must be the up-front release-version parse: {err:#}"
        );

        let storage = common::open_storage(&config_path).await.unwrap();
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "malformed --release-version must not consume a band"
        );
    }

    /// `parse_release_version` bit-packs a well-formed triple identically to
    /// the model constructor, and fails LOUD (never a silent truncation) on a
    /// wrong component count, a non-numeric component, a prerelease tail, and a
    /// component ≥ 2^21.
    #[test]
    fn parse_release_version_round_trips_and_fails_loud() {
        assert_eq!(
            parse_release_version("1.2.3").unwrap().value(),
            Version::from_semver(1, 2, 3).unwrap().value()
        );
        assert!(parse_release_version("1.2").is_err(), "too few components");
        assert!(
            parse_release_version("1.2.3.4").is_err(),
            "too many components"
        );
        assert!(
            parse_release_version("1.2.x").is_err(),
            "non-numeric component"
        );
        assert!(
            parse_release_version("1.2.3-rc.1").is_err(),
            "prerelease tail belongs in --release-label"
        );
        assert!(
            parse_release_version("2097152.0.0").is_err(),
            "component >= 2^21 is a typed overflow"
        );
    }

    /// F2 single-source: the CLI `parse_release_version` produces the EXACT
    /// packed value the shared `Version::parse_semver` does (they ARE the same
    /// call now — this locks that they never diverge). The recorded encoding is
    /// therefore byte-identical to the MCP/fe-api surfaces.
    #[test]
    fn parse_release_version_is_the_shared_parse_semver_encoding() {
        for s in ["0.0.0", "1.2.3", "1.10.0", "2097151.2097151.2097151"] {
            assert_eq!(
                parse_release_version(s).unwrap().value(),
                Version::parse_semver(s).unwrap().value()
            );
        }
    }

    /// DL-24 (VD3): an AUTO-GIT ingest (git provenance present, NO explicit
    /// `--release-version`) records the first-parent `ordinal` as a `GitOrdinal`
    /// [`ReleaseStamp`] AND keeps `git_hash` — reversing the DL-22 `version=NULL`
    /// interim. Locks the reversal at the exact composition point (a synthetic
    /// [`CommitProvenance`] stands in for `head_provenance`, so no git fixture /
    /// forbidden subprocess is needed to exercise the version-selection logic).
    #[test]
    fn auto_git_ingest_records_git_ordinal_stamp_keeping_git_hash() {
        let prov = CommitProvenance {
            ordinal: 42,
            hash: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string(),
        };
        let mapping = build_release_mapping(
            Snapshot::committed(1).unwrap(),
            None, // no explicit --release-version
            None, // no --release-label
            Some(&prov),
        )
        .expect("git provenance ⇒ a row is recorded");
        assert_eq!(
            mapping.version,
            Some(ReleaseStamp::git_ordinal(42)),
            "auto git ordinal is recorded as a GitOrdinal-scheme release value"
        );
        assert_eq!(
            mapping.version.map(|s| s.scheme),
            Some(hylla_model::VersionScheme::GitOrdinal),
            "the stamp's scheme discriminator is GitOrdinal, never SemverBitpack"
        );
        assert_eq!(
            mapping.git_hash.as_deref(),
            Some("deadbeefdeadbeefdeadbeefdeadbeefdeadbeef"),
            "git_hash is kept alongside the ordinal as raw provenance"
        );
        assert_eq!(mapping.label, None);
    }

    /// DL-24 label-only ON a git repo: no `--release-version` but a
    /// `--release-label` present with git provenance still records the
    /// `GitOrdinal` ordinal stamp (the commit IS a real release position),
    /// carrying the order-neutral label. Distinguishes the git label-only path
    /// (ordinal recorded) from the NON-git label-only path (version None), which
    /// `release_label_only_records_a_version_null_labelled_row` locks.
    #[test]
    fn auto_git_label_only_still_records_ordinal_stamp() {
        let prov = CommitProvenance {
            ordinal: 5,
            hash: "0011223344556677889900112233445566778899".to_string(),
        };
        let mapping = build_release_mapping(
            Snapshot::committed(2).unwrap(),
            None,
            Some("rc.1".to_string()),
            Some(&prov),
        )
        .expect("git provenance ⇒ a row");
        assert_eq!(mapping.version, Some(ReleaseStamp::git_ordinal(5)));
        assert_eq!(mapping.label.as_deref(), Some("rc.1"));
        assert_eq!(
            mapping.git_hash.as_deref(),
            Some("0011223344556677889900112233445566778899")
        );
    }

    /// DL-3 precedence: an EXPLICIT `--release-version` (already bit-packed) WINS
    /// even with git provenance present — a `SemverBitpack` stamp is recorded, the
    /// git ordinal is DROPPED (never leaks into the value under either scheme),
    /// the hash still kept. Records byte-identically to the model bit-pack.
    #[test]
    fn explicit_release_version_wins_precedence_dropping_ordinal_keeping_hash() {
        let prov = CommitProvenance {
            ordinal: 7,
            hash: "cafebabecafebabecafebabecafebabecafebabe".to_string(),
        };
        let packed = Version::from_semver(1, 2, 3).unwrap().value();
        let mapping = build_release_mapping(
            Snapshot::committed(1).unwrap(),
            Some(packed),
            None,
            Some(&prov),
        )
        .expect("explicit release ⇒ a row");
        assert_eq!(
            mapping.version,
            Some(ReleaseStamp::semver_bitpack(packed)),
            "explicit bit-packed semver is the recorded value (SemverBitpack scheme)"
        );
        assert_eq!(
            mapping.version.map(|s| s.scheme),
            Some(hylla_model::VersionScheme::SemverBitpack),
            "explicit release records SemverBitpack, never GitOrdinal"
        );
        assert_ne!(
            mapping.version.map(|s| s.value),
            Some(prov.ordinal),
            "the git ordinal (7) is dropped, never recorded as the value"
        );
        assert_eq!(
            mapping.git_hash.as_deref(),
            Some("cafebabecafebabecafebabecafebabecafebabe"),
            "hash still recorded alongside the explicit version"
        );
    }

    /// A non-git ingest with no release flags claims NOTHING → no row composed.
    #[test]
    fn non_git_no_flags_composes_no_mapping_row() {
        assert!(
            build_release_mapping(Snapshot::committed(1).unwrap(), None, None, None).is_none(),
            "nothing to claim ⇒ no row"
        );
    }

    /// Composition lock (acceptance 4 intent): two AUTO-GIT ingests at CONSECUTIVE
    /// first-parent ordinals (1, 2) record two `GitOrdinal` rows into REAL
    /// embedded SQLite; the REAL `hylla_mcp` resolver then resolves an ordinal
    /// version-range `[1, 2]` to the SAME [`SnapshotBounds`] as the equivalent
    /// git-hash range over the two commit hashes — byte-equal, matching the two
    /// committed snapshots. Provenance is synthetic (ordinals 1,2 + hashes) so no
    /// git fixture is needed; `hylla-ingest`'s
    /// `git.rs` `head_provenance` tests prove a real two-commit repo yields exactly
    /// those consecutive ordinals, so this composes onto verified inputs.
    #[tokio::test]
    async fn auto_git_rows_resolve_by_ordinal_and_git_hash_identically() {
        use hylla_mcp::tools::resolve::{
            ReleaseBound, resolve_git_hash_range, resolve_version_range,
        };
        use hylla_model::VersionScheme;

        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let artifact = ArtifactRef::new("github.com/hylla-io/auto-git", "main").unwrap();

        // Two successive auto-git ingests: ordinal 1 @ snapshot 1, ordinal 2 @
        // snapshot 2 — the consecutive first-parent ordinals two real commits give.
        for (snap, ord, hash) in [(1_i64, 1_i64, "c1"), (2, 2, "c2")] {
            let prov = CommitProvenance {
                ordinal: ord,
                hash: hash.to_string(),
            };
            let mapping =
                build_release_mapping(Snapshot::committed(snap).unwrap(), None, None, Some(&prov))
                    .expect("auto-git row");
            Storage::record_snapshot_version(&storage, &artifact, &mapping)
                .await
                .unwrap();
        }

        let rows = Storage::snapshot_versions(&storage, &artifact)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2, "two GitOrdinal rows: {rows:?}");
        assert_eq!(
            rows.iter().map(|r| r.version).collect::<Vec<_>>(),
            vec![
                Some(ReleaseStamp::git_ordinal(1)),
                Some(ReleaseStamp::git_ordinal(2)),
            ],
            "both rows carry consecutive GitOrdinal stamps"
        );

        let by_ordinal = resolve_version_range(
            &rows,
            Some(VersionScheme::GitOrdinal),
            Some(ReleaseBound::Ordinal(1)),
            Some(ReleaseBound::Ordinal(2)),
        )
        .unwrap();
        let by_hash = resolve_git_hash_range(&rows, Some("c1"), Some("c2")).unwrap();
        assert_eq!(
            by_ordinal, by_hash,
            "ordinal version-range resolves byte-equal to the git-hash range"
        );
        assert_eq!(by_ordinal.lower, Some(Snapshot::committed(1).unwrap()));
        assert_eq!(by_ordinal.upper, Some(Snapshot::committed(2).unwrap()));
    }

    /// Composition lock (acceptance 5 intent): the SAME artifact ingested auto-git
    /// once (`GitOrdinal`) AND with `--release-version 1.2.3` once
    /// (`SemverBitpack`) yields TWO rows of TWO schemes in REAL SQLite. A
    /// `scheme: None` range query over the REAL resolver is
    /// [`ResolveError::AmbiguousScheme`] (incomparable axes, both listed in
    /// snapshot-ascending first-seen order); each EXPLICIT scheme resolves ONLY
    /// its own row.
    #[tokio::test]
    async fn mixed_scheme_rows_ambiguous_none_resolve_per_scheme() {
        use hylla_mcp::tools::resolve::{ReleaseBound, ResolveError, resolve_version_range};
        use hylla_model::VersionScheme;

        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let artifact = ArtifactRef::new("github.com/hylla-io/mixed", "main").unwrap();
        let v123 = Version::from_semver(1, 2, 3).unwrap();

        // snap 1: auto-git ordinal 1 (GitOrdinal). snap 2: explicit 1.2.3
        // (SemverBitpack) — still a git repo, so DL-3 precedence drops its ordinal
        // but keeps the hash.
        let auto = build_release_mapping(
            Snapshot::committed(1).unwrap(),
            None,
            None,
            Some(&CommitProvenance {
                ordinal: 1,
                hash: "g1".to_string(),
            }),
        )
        .unwrap();
        let explicit = build_release_mapping(
            Snapshot::committed(2).unwrap(),
            Some(v123.value()),
            None,
            Some(&CommitProvenance {
                ordinal: 2,
                hash: "g2".to_string(),
            }),
        )
        .unwrap();
        Storage::record_snapshot_version(&storage, &artifact, &auto)
            .await
            .unwrap();
        Storage::record_snapshot_version(&storage, &artifact, &explicit)
            .await
            .unwrap();

        let rows = Storage::snapshot_versions(&storage, &artifact)
            .await
            .unwrap();
        assert_eq!(rows.len(), 2, "two rows of two schemes: {rows:?}");
        assert_eq!(rows[0].version, Some(ReleaseStamp::git_ordinal(1)));
        assert_eq!(rows[1].version, Some(ReleaseStamp::semver(v123)));

        // scheme: None cannot pick between incomparable axes → AmbiguousScheme
        // listing both, snapshot-ascending first-seen (GitOrdinal @ snap1 first).
        let ambiguous =
            resolve_version_range(&rows, None, Some(ReleaseBound::Ordinal(1)), None).unwrap_err();
        assert_eq!(
            ambiguous,
            ResolveError::AmbiguousScheme {
                schemes: vec![VersionScheme::GitOrdinal, VersionScheme::SemverBitpack],
            }
        );

        // Each EXPLICIT scheme resolves ONLY its own row.
        let git = resolve_version_range(
            &rows,
            Some(VersionScheme::GitOrdinal),
            Some(ReleaseBound::Ordinal(1)),
            Some(ReleaseBound::Ordinal(1)),
        )
        .unwrap();
        assert_eq!(git.lower, Some(Snapshot::committed(1).unwrap()));
        assert_eq!(git.upper, Some(Snapshot::committed(1).unwrap()));

        let sem = resolve_version_range(
            &rows,
            Some(VersionScheme::SemverBitpack),
            Some(ReleaseBound::Semver(v123)),
            Some(ReleaseBound::Semver(v123)),
        )
        .unwrap();
        assert_eq!(sem.lower, Some(Snapshot::committed(2).unwrap()));
        assert_eq!(sem.upper, Some(Snapshot::committed(2).unwrap()));
    }

    // --- `--doi` single-root binding (DL-42), tested against REAL SQLite ---

    fn doi_artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/doi-bind", "main").unwrap()
    }

    /// Seeds `n` `doc.Doc` roots into a fresh in-memory store under
    /// [`doi_artifact`], each at committed band 1.
    async fn seed_doc_roots(n: usize) -> SqliteStorage {
        use hylla_model::{Node, NodeCore, NodeIdBuilder, SnapshotWindow};

        let storage = SqliteStorage::open_in_memory().await.unwrap();
        Storage::ensure_schema(&storage).await.unwrap();
        let scope = Scope::Artifact(doi_artifact());
        let nodes = (0..n)
            .map(|i| Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&doi_artifact())
                        .segment(format!("paper{i}.pdf"))
                        .build(),
                    scope: scope.clone(),
                    kind: "doc.Doc".into(),
                    name: format!("Paper {i}").into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                enrichment: None,
            })
            .collect();
        Storage::apply(
            &storage,
            hylla_model::ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            },
        )
        .await
        .unwrap();
        storage
    }

    /// One `doc.Doc` root + `--doi` binds it (NORMALIZED), so a later retraction
    /// match resolves the DOI to that node.
    #[tokio::test]
    async fn doi_binds_the_single_doc_root_normalized() {
        let storage = seed_doc_roots(1).await;
        bind_doi_to_single_root(&storage, &doi_artifact(), "https://doi.org/10.1234/AbC")
            .await
            .expect("single root binds");

        // The binding keys on the NORMALIZED DOI (bare, lowercased), matching
        // the retraction match side.
        let bindings = Storage::doi_bindings(&storage, "10.1234/abc")
            .await
            .expect("read bindings");
        assert_eq!(bindings.len(), 1, "exactly one binding recorded");
        assert_eq!(bindings[0].scope, Scope::Artifact(doi_artifact()));
    }

    /// Two `doc.Doc` roots + `--doi` = typed [`DoiBindError::MultipleDocRoots`]
    /// with the EXACT message, and NO partial binding (DL-42).
    #[tokio::test]
    async fn doi_multi_root_is_typed_fail_loud_with_no_partial_binding() {
        let storage = seed_doc_roots(2).await;
        let err = bind_doi_to_single_root(&storage, &doi_artifact(), "10.1/x")
            .await
            .expect_err("two roots must be refused");

        // Typed + exact Display (a scripting operator reads this line verbatim).
        let typed = err
            .downcast_ref::<DoiBindError>()
            .expect("typed DoiBindError survives anyhow");
        assert_eq!(
            *typed,
            DoiBindError::MultipleDocRoots {
                doi: "10.1/x".to_string(),
                artifact: "github.com/hylla-io/doi-bind/main".to_string(),
            }
        );
        assert_eq!(
            err.to_string(),
            "--doi 10.1/x binds a SINGLE doc.Doc root, but ingest of \
             github.com/hylla-io/doi-bind/main produced more than one \
             (refusing to bind an arbitrary one)"
        );

        // NO partial binding: nothing was written for the DOI.
        let bindings = Storage::doi_bindings(&storage, "10.1/x")
            .await
            .expect("read bindings");
        assert!(
            bindings.is_empty(),
            "multi-root must record no binding: {bindings:?}"
        );
    }

    /// Zero `doc.Doc` roots (e.g. `--doi` on a code repo) = typed
    /// [`DoiBindError::NoDocRoot`] with the EXACT message.
    #[tokio::test]
    async fn doi_no_root_is_typed_fail_loud() {
        let storage = seed_doc_roots(0).await;
        let err = bind_doi_to_single_root(&storage, &doi_artifact(), "10.2/y")
            .await
            .expect_err("no root must be refused");
        let typed = err.downcast_ref::<DoiBindError>().expect("typed error");
        assert_eq!(
            *typed,
            DoiBindError::NoDocRoot {
                doi: "10.2/y".to_string(),
                artifact: "github.com/hylla-io/doi-bind/main".to_string(),
            }
        );
        assert_eq!(
            err.to_string(),
            "--doi 10.2/y binds a doc.Doc root, but ingest of \
             github.com/hylla-io/doi-bind/main produced none"
        );
    }

    /// F4 (DL-46) reported-not-fatal: `--doi` on a repo with no paged document
    /// (one Markdown file, zero `doc.Doc` roots) commits the structural ingest
    /// and then fails the bind. `run` must return `Ok` (the graph committed —
    /// not torn down), the committed counts stay real + visible in `--json`,
    /// `doi_bind_error` carries the typed
    /// NoDocRoot line, and the wrapped [`Report`](crate::report::Report) exits
    /// non-zero. Locks the exact JSON shape a scripting harness reads on a
    /// bind-failure run.
    #[tokio::test]
    async fn doi_bind_failure_is_reported_not_fatal_report_prints_but_exits_nonzero() {
        let (_repo_dir, repo) = tiny_repo();
        let data_dir = tempfile::tempdir().unwrap();
        let (_config_dir, config_path) =
            write_file_db_config(&data_dir.path().join("db.sqlite3"), embed_declaration()).await;

        // A one-Markdown-file repo produces NO `doc.Doc` root, so the post-commit
        // `--doi` bind fails NoDocRoot — but the structural ingest already
        // committed and must survive.
        let report = run(
            &config_path,
            IngestArgs {
                repo,
                mode: IngestMode::Embeddings,
                artifact_id: "github.com/hylla-io/doi-nofatal".to_string(),
                branch: "main".to_string(),
                release_version: None,
                release_label: None,
                allow_dirty: false,
                doi: Some("10.5/z".to_string()),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                plain_text: false,
            },
        )
        .await
        .expect("bind failure is reported-not-fatal, not a run error");

        // Committed counts are real + preserved (the ingest was NOT torn down).
        assert!(
            report.ingest.nodes_written > 0,
            "committed ingest counts survive a bind failure: {report:?}"
        );
        // WHOLE line, never fragments: a substring pair is satisfied by any
        // longer or decorated string, so it cannot tell the typed NoDocRoot line
        // from an error that merely quotes it.
        let expected_bind_err = "--doi 10.5/z binds a doc.Doc root, but ingest of \
             github.com/hylla-io/doi-nofatal/main produced none";
        assert_eq!(
            report.doi_bind_error.as_deref(),
            Some(expected_bind_err),
            "reported bind error is exactly the typed NoDocRoot line"
        );

        // The committed graph actually persisted (band 1 recorded).
        let storage = common::open_storage(&config_path).await.unwrap();
        let artifact = ArtifactRef::new("github.com/hylla-io/doi-nofatal", "main").unwrap();
        assert_eq!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(1).unwrap(),
            "the ingest committed despite the bind failure"
        );

        // Wrapped in the Report seam: it still exits NON-ZERO (fail-loud) even
        // though the report prints, and the `--json` shape carries BOTH the
        // committed counts AND `doi_bind_error`.
        let wrapped = crate::report::Report::Ingest(Box::new(report));
        assert_eq!(
            format!("{:?}", wrapped.exit_code()),
            format!("{:?}", std::process::ExitCode::FAILURE),
            "a reported-not-fatal bind failure exits non-zero"
        );
        let json = serde_json::to_string(&wrapped).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["kind"], "Ingest");
        assert!(
            v["nodes_written"].as_u64().unwrap() > 0,
            "committed counts flatten to the top level: {json}"
        );
        assert_eq!(
            v["doi_bind_error"].as_str(),
            Some(expected_bind_err),
            "the bind error is additive on the JSON, verbatim: {json}"
        );
    }

    /// The untrusted-code warning as an OPERATOR reads it: one contiguous span
    /// covering both sentences, with NO terminal period because clap strips it
    /// from `about`. Spelled here rather than read from the source string, a
    /// constant or a doc comment — a rule sourcing the expectation from
    /// anywhere but the render cannot see the render drift.
    const RENDERED_WARNING_SPAN: &str = "WARNING: ingestion runs language servers, \
         which EXECUTE code from the ingested source. Ingest only trusted code";

    /// Clap renders a command's help exactly TWO ways and an operator reaches
    /// both: `-h` takes the short render, `--help` and the `help` subcommand
    /// take the long one.
    ///
    /// Enumerating the two RENDERS is what makes the invocation list derivable
    /// instead of hand-kept — every operator spelling selects one of these two.
    #[derive(Clone, Copy)]
    enum HelpRender {
        /// `-h`.
        Short,
        /// `--help` and `help <path>`.
        Long,
    }

    /// Operator spellings of every help invocation of `path`, each paired with
    /// the render clap performs for it.
    ///
    /// The `help` form is spelled from the ROOT (`hylla help ingest repo`)
    /// because a leaf taking a positional swallows a trailing `help` as an
    /// argument; equivalent nested spellings (`hylla ingest help repo`) select
    /// the same long render, so they are labels for a render already checked,
    /// never an unchecked surface.
    fn help_invocations(path: &str) -> Vec<(String, HelpRender)> {
        let help_form = match path.split_once(' ') {
            Some((root, rest)) => format!("{root} help {rest}"),
            None => format!("{path} help"),
        };
        vec![
            (format!("{path} -h"), HelpRender::Short),
            (format!("{path} --help"), HelpRender::Long),
            (help_form, HelpRender::Long),
        ]
    }

    /// Command paths whose help must carry the warning, WALKED OUT OF CLAP'S
    /// OWN TREE: the `ingest` root — whose subcommand list is where an operator
    /// first meets `repo` — plus every command in the `repo` subtree, each
    /// spelled once per name it answers to.
    ///
    /// Derived rather than listed, so a subcommand or alias added under `repo`
    /// later is covered without touching this test.
    ///
    /// THE BOUND IS THE WALK'S SHAPE, never the command list of a given day:
    /// `ingest` is pushed WITHOUT recursion, so EVERY sibling of `repo` is
    /// outside this check — the ones present now and any added later alike —
    /// and only the `repo` subtree is followed down. A leg that starts a
    /// language server therefore has to sit under `repo`, or earn its own
    /// coverage here.
    ///
    /// WHAT IT ALSO MISSES: anything clap does not parse — a README, a man
    /// page, an MCP tool definition — is outside this walk, and a warning there
    /// is not evidence from here.
    fn warning_bearing_surfaces(root: &clap::Command) -> Vec<(String, clap::Command)> {
        let ingest = root
            .find_subcommand("ingest")
            .expect("`hylla ingest` is a subcommand of `hylla`");
        let repo = ingest
            .find_subcommand("repo")
            .expect("`repo` is a subcommand of `hylla ingest`");
        let mut surfaces = Vec::new();
        push_command(&mut surfaces, "hylla", ingest, false);
        push_command(&mut surfaces, "hylla ingest", repo, true);
        surfaces
    }

    /// Appends `command` under `parent_path` once per name it answers to, and
    /// its whole subtree when `recurse`.
    ///
    /// Clap's generated `help` subcommand is skipped: it renders its PARENT's
    /// help, already covered as that parent's long render.
    fn push_command(
        surfaces: &mut Vec<(String, clap::Command)>,
        parent_path: &str,
        command: &clap::Command,
        recurse: bool,
    ) {
        for name in std::iter::once(command.get_name()).chain(command.get_all_aliases()) {
            surfaces.push((format!("{parent_path} {name}"), command.clone()));
        }
        if !recurse {
            return;
        }
        let path = format!("{parent_path} {}", command.get_name());
        for child in command
            .get_subcommands()
            .filter(|child| child.get_name() != "help")
        {
            push_command(surfaces, &path, child, true);
        }
    }

    /// Reports `invocation` when the help clap actually renders for it does not
    /// carry [`RENDERED_WARNING_SPAN`] whole.
    ///
    /// The warning is the whole trust control, so half of it reaching the
    /// operator is the failure this reports. Naming the INVOCATION is what
    /// attributes a short-versus-long or parent-versus-child divergence to the
    /// surface that lost the text.
    ///
    /// A BLANK LINE ENDS A CANDIDATE SPAN; a line break inside a block does
    /// not. Clap wraps to terminal width, so folding intra-block whitespace is
    /// what keeps rewrapped source from reading as an absence — but a blank
    /// line is authored prose structure the operator sees as two separate
    /// paragraphs, so a span may not be reassembled across one.
    ///
    /// Insensitive to indentation, wrap column, and block ORDER: it asks only
    /// whether SOME single block carries the span, never where.
    fn help_surface_missing_warning(
        invocation: &str,
        render: HelpRender,
        command: &mut clap::Command,
    ) -> Option<String> {
        let rendered = match render {
            HelpRender::Short => command.render_help(),
            HelpRender::Long => command.render_long_help(),
        }
        .to_string();
        let lines: Vec<&str> = rendered.lines().collect();
        let carried = lines.split(|line| line.trim().is_empty()).any(|block| {
            let flattened = block
                .iter()
                .flat_map(|line| line.split_whitespace())
                .collect::<Vec<_>>()
                .join(" ");
            flattened.contains(RENDERED_WARNING_SPAN)
        });
        (!carried).then(|| invocation.to_owned())
    }

    // Control surface for the assertion below. Both real renders are already
    // green, so an accept-only check is an armed guard an inert tree satisfies;
    // this type is the arm that makes the SPAN observable. Its doc comment
    // deliberately drops `Ingest only trusted code`, so a looser rule either
    // sentence alone contents finds nothing missing here and reds.
    /// WARNING: ingestion runs language servers, which EXECUTE code from the
    /// ingested source.
    #[derive(Debug, clap::Parser)]
    #[command(name = "control-warning-only")]
    struct ControlWarningWithoutImperative {}

    #[test]
    fn ingest_root_and_every_repo_subtree_help_invocation_renders_the_whole_untrusted_code_warning()
    {
        use clap::CommandFactory;

        let root = crate::cmd::Cli::command();
        let surfaces = warning_bearing_surfaces(&root);
        // Guard, never the oracle: a walk that reached nothing would report
        // nothing missing and read as a pass.
        assert!(
            surfaces.iter().any(|(path, _)| path == "hylla ingest repo"),
            "the walk must reach the repo-ingest leg, found: {:?}",
            surfaces.iter().map(|(path, _)| path).collect::<Vec<_>>()
        );

        // The span is observable only if some surface CAN report: both real
        // renders are green today, so an accept-only check is an armed guard an
        // inert tree satisfies.
        let mut control = ControlWarningWithoutImperative::command();
        let control_reports: Vec<String> = [HelpRender::Short, HelpRender::Long]
            .into_iter()
            .filter_map(|render| {
                help_surface_missing_warning("control: no imperative", render, &mut control)
            })
            .collect();
        assert_eq!(
            control_reports.len(),
            2,
            "the control drops the imperative, so BOTH its renders must report"
        );

        let reported: Vec<String> = surfaces
            .into_iter()
            .flat_map(|(path, mut command)| {
                help_invocations(&path)
                    .into_iter()
                    .filter_map(|(invocation, render)| {
                        help_surface_missing_warning(&invocation, render, &mut command)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();

        assert_eq!(
            reported,
            Vec::<String>::new(),
            "these help invocations lost the untrusted-code warning"
        );
    }

    /// The oracle: a bare `hylla ingest repo` — no `--mode` — is `full`, and
    /// `full` REFUSES while no enrichment route exists, leaving the corpus
    /// untouched.
    ///
    /// The declaration is PRESENT here, which is what makes the arm
    /// discriminating: with an embedding route resolvable, the mode refusal is
    /// the only reason this run can fail, so the assertion cannot be satisfied
    /// by the pipeline's EMBEDDINGS REQUIRED reject wearing the same exit code.
    ///
    /// The zero-nodes half is what separates REFUSED from SILENTLY DEGRADED: an
    /// `Err` alone is also what this command returns after committing a
    /// structural graph and reporting a `--doi` problem, and that graph is
    /// indistinguishable from a summarized one to anyone reading the corpus.
    #[tokio::test]
    async fn an_omitted_mode_is_full_and_refuses_leaving_the_corpus_empty() {
        let repo_dir = tempfile::tempdir().unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let (repo, config_path) =
            repo_and_config(&repo_dir, &config_dir, embed_declaration()).await;
        let artifact_id = "github.com/hylla-io/cli-default-mode-fixture";

        // Parsed, never hand-built: the default under test is clap's, and a
        // struct literal would assert the field rather than the declaration.
        let cli = crate::cmd::Cli::parse_from([
            "hylla",
            "ingest",
            "repo",
            repo.as_str(),
            "--artifact-id",
            artifact_id,
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ]);
        let crate::cmd::Commands::Ingest {
            action: IngestAction::Repo(args),
        } = cli.command
        else {
            panic!("expected ingest repo");
        };
        assert_eq!(args.mode, IngestMode::Full, "omission means full");

        let error = run(&config_path, args)
            .await
            .expect_err("full has no enrichment route on this surface");
        assert!(
            error.downcast_ref::<EnrichmentUnavailable>().is_some(),
            "the refusal must be the typed mode refusal, not an incidental \
             failure: {error:#}"
        );
        let rendered = format!("{error:#}");
        assert!(
            rendered.contains("declares no enrichment route"),
            "the refusal must NAME what is missing: {rendered}"
        );
        // A refusal that names no way forward leaves the corpus permanently
        // summary-less, which is the defect this surface is accused of.
        assert!(
            rendered.contains("hylla workflow run enrich"),
            "the refusal must NAME the command that does produce summaries: {rendered}"
        );

        // A first-ever ingest has no closed history, so the open head IS the
        // artifact's whole committed footprint.
        let refused = Scope::Artifact(ArtifactRef::new(artifact_id, "main").unwrap());
        let storage = reopen_corpus(&config_path).await;
        assert_eq!(
            Storage::graph_head(&storage, Some(refused))
                .await
                .expect("read the refused artifact's head")
                .node_count,
            0,
            "a refused ingest publishes no node"
        );
    }

    /// The guard: the refusal is scoped to `full` alone, so the tiers that
    /// legitimately do less still run.
    ///
    /// Both narrow tiers are driven, because each fails differently under a
    /// refusal widened to every mode. `embeddings` is the arm that COMPLETES
    /// over real eligible content and lands rows. `structural` runs a walk
    /// carrying no embeddable content and completes with the embedder
    /// withheld; its eligible-content arm is
    /// `structural_mode_publishes_eligible_content_labelled`.
    #[tokio::test]
    async fn the_narrow_modes_are_not_refused_and_still_complete() {
        let repo_dir = tempfile::tempdir().unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let (repo, config_path) =
            repo_and_config(&repo_dir, &config_dir, embed_declaration()).await;
        let embeddings_id = "github.com/hylla-io/cli-embeddings-mode-fixture";

        let mut args = ingest_args(repo, embeddings_id);
        args.mode = IngestMode::Embeddings;
        let report = run(&config_path, args)
            .await
            .expect("an explicitly declared narrow ingest is not refused");
        assert!(
            report.ingest.nodes_written > 0,
            "the narrow tier publishes: {report:?}"
        );

        // Read back, never the receipt: a report can be green over a corpus
        // that holds nothing.
        let storage = reopen_corpus(&config_path).await;
        let published = Storage::graph_head(
            &storage,
            Some(Scope::Artifact(
                ArtifactRef::new(embeddings_id, "main").unwrap(),
            )),
        )
        .await
        .expect("read the embeddings artifact's head")
        .node_count;
        assert!(published > 0, "the report's count must be backed by rows");

        // No source file: nothing embeddable. The declaration stays PRESENT,
        // so a completion here proves the tier WITHHELD the embedder rather
        // than never having had one.
        let structural_repo = tempfile::tempdir().unwrap();
        let structural_config = tempfile::tempdir().unwrap();
        let (empty, structural_path) =
            repo_and_config(&structural_repo, &structural_config, embed_declaration()).await;
        for file in ["lib.rs", hylla_test_support::fixtures::RUST_CRATE_MANIFEST] {
            std::fs::remove_file(structural_repo.path().join(file)).unwrap();
        }
        let mut args = ingest_args(empty, "github.com/hylla-io/cli-structural-mode-fixture");
        args.mode = IngestMode::Structural;
        run(&structural_path, args)
            .await
            .expect("structural over content with nothing embeddable must complete");
    }

    /// DL-320 item 4 through the CLI entry: `--mode structural` over a real
    /// Rust crate WITH eligible content completes, and what it published says
    /// so on every node and on the artifact. Read back from the corpus, never
    /// the report. The embedding declaration stays present, so the ingest
    /// really withheld it.
    #[tokio::test]
    async fn structural_mode_publishes_eligible_content_labelled() {
        let repo_dir = tempfile::tempdir().unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let (repo, config_path) =
            repo_and_config(&repo_dir, &config_dir, embed_declaration()).await;
        let artifact_id = "github.com/hylla-io/cli-structural-labelled-fixture";
        let mut args = ingest_args(repo, artifact_id);
        args.mode = IngestMode::Structural;
        let report = run(&config_path, args)
            .await
            .expect("structural over eligible content completes");
        assert!(report.ingest.structural_only.is_some(), "{report:?}");
        assert!(report.ingest.embedding.is_vectorless(), "{report:?}");

        let storage = reopen_corpus(&config_path).await;
        let artifact = ArtifactRef::new(artifact_id, "main").unwrap();
        let page = Storage::nodes_page(
            &storage,
            hylla_model::NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            },
            std::num::NonZeroU32::new(1000).unwrap(),
            None,
        )
        .await
        .expect("read the published nodes");
        assert!(!page.truncated, "the read must see every node");
        let nodes = page.items;
        assert!(
            nodes.iter().any(|n| matches!(
                n.core.embedding_eligibility(),
                hylla_model::EmbeddingEligibility::Eligible
            )),
            "the fixture must carry eligible content or it proves nothing: {nodes:?}"
        );
        let unlabelled: Vec<&str> = nodes
            .iter()
            .filter(|n| !n.core.structural_only)
            .map(|n| n.core.id.as_str())
            .collect();
        assert!(unlabelled.is_empty(), "unlabelled nodes: {unlabelled:?}");
        assert!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .expect("artifact metadata")
                .structural_only
        );
    }

    /// The selector is DECLARED on the command line, so an operator discovers it
    /// from `--help` rather than guessing. Says nothing about any mode ever
    /// enriching here.
    ///
    /// The accepted spellings are checked by parsing the tokens themselves,
    /// never by substring-matching rendered help — a longer neighbouring token
    /// would satisfy a `contains`.
    #[test]
    fn the_mode_selector_is_declared_with_full_as_the_default() {
        for (token, expected) in [
            ("full", IngestMode::Full),
            ("embeddings", IngestMode::Embeddings),
            ("structural", IngestMode::Structural),
        ] {
            let cli = crate::cmd::Cli::parse_from([
                "hylla",
                "ingest",
                "repo",
                "/tmp/repo",
                "--artifact-id",
                "github.com/me/foo",
                "--mode",
                token,
                "--type",
                "code",
                "--prompt-profile",
                "default",
            ]);
            let crate::cmd::Commands::Ingest {
                action: IngestAction::Repo(args),
            } = cli.command
            else {
                panic!("expected ingest repo");
            };
            assert_eq!(args.mode, expected, "declared spelling {token}");
            // The Display the clap default is rendered from must round-trip, or
            // the default and the accepted spelling could drift apart.
            assert_eq!(expected.to_string(), token);
        }
    }

    /// The flag is DECLARED on this command line, not only on `serve` — DL-253
    /// puts the choice AT INGEST, so an artifact ingested through the CLI has to
    /// be able to record one. Parsed from the tokens rather than matched against
    /// rendered help, which a neighbouring token would satisfy.
    #[test]
    fn the_prompt_profile_is_declarable_on_the_ingest_command_line() {
        let cli = crate::cmd::Cli::parse_from([
            "hylla",
            "ingest",
            "repo",
            "/tmp/repo",
            "--artifact-id",
            "github.com/me/foo",
            "--type",
            "code",
            "--prompt-profile",
            "math-books",
            "--ignore",
            "*.jl",
            "--ignore",
            "LICENSE",
        ]);
        let crate::cmd::Commands::Ingest {
            action: IngestAction::Repo(args),
        } = cli.command
        else {
            panic!("expected ingest repo");
        };
        assert_eq!(args.prompt_profile, "math-books");
        assert_eq!(args.artifact_type, "code");
        assert_eq!(args.ignore, ["*.jl", "LICENSE"]);
    }

    #[test]
    fn request_trace_arguments_require_a_positive_paired_declaration() {
        let base = [
            "hylla",
            "ingest",
            "repo",
            "/fixture/repo",
            "--artifact-id",
            "trace-fixture",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ];
        for extra in [
            vec!["--request-trace-path", "requests.jsonl"],
            vec!["--request-trace-capacity", "64"],
            vec![
                "--request-trace-path",
                "requests.jsonl",
                "--request-trace-capacity",
                "0",
            ],
        ] {
            assert!(crate::cmd::Cli::try_parse_from(base.iter().copied().chain(extra)).is_err());
        }
        for extra in [
            Vec::new(),
            vec![
                "--request-trace-path",
                "requests.jsonl",
                "--request-trace-capacity",
                "64",
            ],
        ] {
            let cli = crate::cmd::Cli::try_parse_from(base.iter().copied().chain(extra))
                .expect("absent or complete declaration is accepted");
            let crate::cmd::Commands::Ingest {
                action: IngestAction::Repo(args),
            } = cli.command
            else {
                panic!("expected ingest repo");
            };
            assert_eq!(
                args.request_trace_path.is_some(),
                args.request_trace_capacity.is_some()
            );
        }
    }

    #[test]
    fn plain_text_is_an_explicit_boolean_opt_in() {
        let base = [
            "hylla",
            "ingest",
            "repo",
            "/tmp/repo",
            "--artifact-id",
            "example/plain-text",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ];
        for (extra, expected) in [(&[][..], false), (&["--plain-text"][..], true)] {
            let cli = crate::cmd::Cli::try_parse_from(base.iter().chain(extra))
                .expect("parse the plain-text choice");
            let crate::cmd::Commands::Ingest {
                action: IngestAction::Repo(args),
            } = cli.command
            else {
                panic!("expected ingest repo");
            };
            assert_eq!(args.plain_text, expected);
            assert_eq!(args.artifact_type, "code");
            assert_eq!(args.prompt_profile, "default");
        }
        assert!(
            crate::cmd::Cli::try_parse_from(base.iter().chain(["--plain-text", "false"].iter()))
                .is_err(),
            "plain-text is a flag, not a string-valued option"
        );
    }

    /// Neither the type nor the prompt set is ever filled in: leaving either
    /// out is a usage error before anything runs.
    #[test]
    fn a_missing_type_or_prompt_set_is_refused() {
        use clap::Parser as _;
        let base = [
            "hylla",
            "ingest",
            "repo",
            "/tmp/repo",
            "--artifact-id",
            "github.com/me/foo",
        ];
        for (extra, missing) in [
            (&["--prompt-profile", "default"][..], "--type"),
            (&["--type", "code"][..], "--prompt-profile"),
        ] {
            let err = crate::cmd::Cli::try_parse_from(base.iter().chain(extra))
                .expect_err("a required declaration is missing");
            assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
            assert!(err.to_string().contains(missing), "{err}");
        }
    }

    /// Declares `group` in `config_path`'s settings.db and gives it a body at
    /// every coordinate the taxonomy that ingest will build requires.
    async fn seed_cli_profile(config_path: &common::HostEnv, group: &str) {
        let db = common::open_settings_db(config_path)
            .await
            .expect("settings.db");
        let name = hylla_settings::ProfileName::parse(group).expect("usable profile name");
        db.group_create(&name).await.expect("create profile");
        let taxonomy = hylla_mcp::prompt_profile::Taxonomy::resolve(Some(&db))
            .await
            .expect("the taxonomy this ingest will read");
        for (node_type, action) in taxonomy.required_coordinates() {
            db.prompt_upsert(
                &[],
                &name,
                &node_type,
                &action,
                &format!("{group} {node_type}"),
            )
            .await
            .expect("seed body");
        }
        db.prompt_group_types_set(
            &name,
            &[hylla_settings::ProfileName::parse("code").unwrap()],
        )
        .await
        .expect("serve code");
    }

    async fn recorded_profile(config_path: &common::HostEnv, artifact_id: &str) -> Option<String> {
        common::open_settings_db(config_path)
            .await
            .expect("settings.db")
            .artifact_prompt_profile_get(artifact_id, "main")
            .await
            .expect("read the recorded profile")
            .map(|p| p.as_str().to_owned())
    }

    /// END TO END on the CLI surface: the declared profile is RECORDED, and an
    /// undeclared one is refused with the corpus untouched.
    #[tokio::test]
    async fn a_cli_declared_prompt_profile_is_recorded_and_an_undeclared_one_refuses() {
        const ARTIFACT: &str = "github.com/hylla-io/cli-prompt-profile-fixture";
        let repo_dir = tempfile::tempdir().unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let (repo, config_path) =
            repo_and_config(&repo_dir, &config_dir, embed_declaration()).await;
        seed_cli_profile(&config_path, "math-books").await;

        // THE CONTROL, FIRST: a profile nobody declared must refuse with the
        // graph byte-identical, or the accept half below proves only that a run
        // finished.
        let mut refused = ingest_args(repo.clone(), ARTIFACT);
        refused.prompt_profile = "no-such-profile".to_owned();
        let err = run(&config_path, refused)
            .await
            .expect_err("an undeclared profile cannot serve an ingest");
        assert!(
            format!("{err:#}").contains("no-such-profile"),
            "the refusal must name what was declared: {err:#}"
        );
        assert_eq!(
            Storage::graph_head(
                &reopen_corpus(&config_path).await,
                Some(Scope::Artifact(ArtifactRef::new(ARTIFACT, "main").unwrap()))
            )
            .await
            .expect("read the refused artifact's head")
            .node_count,
            0,
            "a refused profile published nodes"
        );
        assert_eq!(recorded_profile(&config_path, ARTIFACT).await, None);

        let mut accepted = ingest_args(repo, ARTIFACT);
        accepted.prompt_profile = "math-books".to_owned();
        run(&config_path, accepted)
            .await
            .expect("a covered profile ingests");
        assert_eq!(
            recorded_profile(&config_path, ARTIFACT).await.as_deref(),
            Some("math-books"),
            "the CLI ingest recorded no profile, so enrichment would run without one"
        );
    }

    /// THE §1 ROUTE ON THIS SURFACE: an operator's stored node-type row
    /// reaches the taxonomy the CLI ingest enforces coverage against. The
    /// declaration files a kind under a key the shipped taxonomy never names,
    /// so a profile covering only the shipped coordinates is REFUSED naming
    /// that key — which no compiled taxonomy could produce.
    #[tokio::test]
    async fn an_operator_node_type_row_reaches_the_cli_ingest_gate() {
        const ARTIFACT: &str = "github.com/hylla-io/cli-node-type-declaration";
        const DECLARED_KEY: &str = "operator.function";
        let repo_dir = tempfile::tempdir().unwrap();
        let config_dir = tempfile::tempdir().unwrap();
        let (repo, config_path) = repo_and_config(&repo_dir, &config_dir, Vec::new()).await;
        let db = common::open_settings_db(&config_path)
            .await
            .expect("settings.db");
        db.prompt_node_type_upsert(
            "code.function_item",
            &hylla_config::NodeType {
                semantic: "operator-fn".to_owned(),
                required: vec![hylla_config::RequiredPrompt {
                    action: "summarize".to_owned(),
                    key: DECLARED_KEY.to_owned(),
                }],
            },
        )
        .await
        .expect("store the node-type declaration");
        let name = hylla_settings::ProfileName::parse("math-books").expect("usable name");
        db.group_create(&name).await.expect("create profile");
        // The SHIPPED coordinates only, so the one the declaration added is the
        // single gap — an accept-versus-control on the declaration itself.
        for (node_type, action) in hylla_mcp::prompt_profile::Taxonomy::shipped()
            .expect("the shipped taxonomy reads")
            .required_coordinates()
        {
            assert_ne!(
                node_type, DECLARED_KEY,
                "the shipped taxonomy already names it"
            );
            db.prompt_upsert(&[], &name, &node_type, &action, "shipped body")
                .await
                .expect("seed body");
        }
        db.prompt_group_types_set(
            &name,
            &[hylla_settings::ProfileName::parse("code").unwrap()],
        )
        .await
        .expect("serve code");
        drop(db);

        let mut args = ingest_args(repo, ARTIFACT);
        args.mode = IngestMode::Structural;
        args.prompt_profile = "math-books".to_owned();
        let err = run(&config_path, args)
            .await
            .expect_err("the declared coordinate has no body");
        assert!(
            format!("{err:#}").contains(DECLARED_KEY),
            "the operator's declaration did not reach the gate: {err:#}"
        );
    }
}
