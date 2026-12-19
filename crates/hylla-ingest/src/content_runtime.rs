//! The ONE embedding route: a declared `models.<algo>` entry → a timeout-bounded
//! OpenAI-compatible client plus its input guard, for every surface that embeds.
//!
//! WHY ONE: two resolvers drift. Corpus content and board search both embed
//! through [`resolve_declared_embedder`]; content adds only what a corpus needs
//! on top (its width, its over-cap fallback, its split size). No provider is
//! assumed anywhere here: the route is whatever `models.<algo>.model` names.
//!
//! Typed errors, never `anyhow`: every caller decides where a failure surfaces,
//! and a server that cannot embed still serves everything else.

use std::collections::{BTreeMap, HashMap};
use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use hylla_config::login_shell::{
    LOOKED_IN_THIS_PROCESS, LOOKED_IN_WORKER_FAILED, LOOKED_IN_WORKER_TIMED_OUT, TerminalAnswer,
};
use hylla_config::{
    Cascade, ConfigError, EnvThenLoginShell, EnvVarName, ModelEntry, Provenance, Resolved,
    ResolvedProviderModel, resolve_max_batch_tokens, resolve_provider_model,
    resolve_secret_from_env, resolve_split_max_chars,
};
use hylla_llm::{
    ApiKeyLater, BatchLimits, BoundedEmbedder, DeclaredWidth, GuardConfig, LlmError, OpenAiCompat,
    TokenCounter,
};
use thiserror::Error;

use crate::embedding::{ContentEmbeddingRuntime, EmbeddingRuntimeError};
use crate::split::SplitSizeError;

/// The ONE algo key every surface resolves `models.embed_content.*` under;
/// defined in `hylla-config` so a run binding its servers reads it too.
pub const EMBED_CONTENT_ALGO: &str = hylla_config::EMBED_CONTENT_ALGO;

/// Fail-loud reasons a content-embedding runtime could not be resolved.
///
/// Every variant names the DECLARATION at fault: a missing key is invalid input
/// the surface REJECTS before publication, never a Hylla-chosen default nor a
/// silent vector-less downgrade. Payload-carrying
/// variants keep the underlying typed source rather than restating it as prose.
/// Deliberately NOT `PartialEq`/`Eq`: wrapped sources need not be either.
#[derive(Debug, Error)]
pub enum ContentRuntimeError {
    /// Corpus opened vector-less, so an embedding has nowhere to land. Formerly
    /// an `Ok(None)` silent downgrade; now it is a reject.
    #[error("corpus was opened vector-less; declare models.embed_content.embedding_dim")]
    CorpusWidthUnresolved,
    /// The corpus width is declared but does not resolve, so the corpus was
    /// opened vector-less. The config authority's own reason names the key.
    #[error("corpus was opened vector-less: models.embed_content's width does not resolve")]
    CorpusWidthInvalid {
        /// The config authority's reason, naming the key at fault.
        #[source]
        source: Box<ConfigError>,
    },
    /// The declared width disagrees with the width the corpus's vectors were
    /// written at, so the corpus was opened vector-less and its vector history
    /// left as it stands. Hylla coerces to neither width.
    #[error(
        "corpus was opened vector-less: its vectors are {existing} wide, but models.embed_content.embedding_dim declares {declared} (from {provenance}); declare {existing} to use them"
    )]
    CorpusWidthDisagrees {
        /// The width the corpus's vector table holds.
        existing: usize,
        /// The width the declaration names.
        declared: NonZeroU32,
        /// The layer that declared it.
        provenance: Provenance,
    },
    /// A settings.db row this route reads could not be read as a declaration,
    /// so it was left out. Carries the row key and the reader's reason.
    #[error("settings.db row `{key}` is not a readable declaration: {reason}")]
    DeclarationRowUnreadable {
        /// The settings.db row key, e.g. `models.embed_content`.
        key: String,
        /// Why the row could not be read.
        reason: String,
    },
    /// Model entry present but declares no width — cannot guess one.
    #[error("models.{algo}.embedding_dim is required")]
    MissingEmbeddingDim {
        /// The declared model id.
        algo: String,
    },
    /// No tokenizer, so the pre-flight token guard cannot count input.
    #[error("models.{algo}.tokenizer is required to count embedding input tokens")]
    MissingTokenizer {
        /// The declared model id.
        algo: String,
    },
    /// No input cap, so the guard has no bound to enforce (NO SILENT CAPS).
    #[error("models.{algo}.max_input_tokens is required")]
    MissingMaxInputTokens {
        /// The declared model id.
        algo: String,
    },
    /// No over-cap policy; split-vs-reject is the operator's call, never ours.
    #[error("models.embed_content.fallback_policy is required (split|reject for content)")]
    MissingFallbackPolicy,
    /// `auth_mode = "api_key"` but the NAMED variable is unset/blank everywhere
    /// it was looked for. Carries the variable NAME only — the secret value
    /// never enters an error, log, or store.
    #[error(
        "api key environment variable `{var}` (providers.<p>.key_env_var, for models.{algo}) is unset or blank in {looked_in}"
    )]
    ApiKeyEnvVarUnset {
        /// The declared model id whose provider names the variable.
        algo: String,
        /// Variable name declared by `providers.<p>.key_env_var`.
        var: String,
        /// Where it was looked for: this process's environment alone, or a new
        /// terminal's too, and why that one was not read when it was not.
        looked_in: &'static str,
    },
    /// Model-entry width contradicts the width the corpus was opened at. Carries
    /// BOTH widths AND BOTH provenances so the operator sees which declaration
    /// disagreed with which; Hylla coerces to neither side.
    #[error(
        "models.embed_content.embedding_dim {entry_dim} (from {entry_provenance}) disagrees with the width the corpus was opened at, {corpus_dim} (from {corpus_provenance})"
    )]
    DimensionMismatch {
        /// Width declared by the `models.embed_content` entry.
        entry_dim: NonZeroU32,
        /// Layer that supplied `entry_dim`.
        entry_provenance: Provenance,
        /// Width the corpus vector index was opened at.
        corpus_dim: NonZeroU32,
        /// Layer that supplied `corpus_dim`.
        corpus_provenance: Provenance,
    },
    /// `models.<algo>` names no resolvable provider/model route; the cascade's
    /// own typed reason is kept as the source, never restated.
    #[error("resolve models.{algo} provider route")]
    ProviderRouteUnresolved {
        /// The declared model id.
        algo: String,
        /// The config authority's own reason, naming the key. Boxed so every
        /// `Result` carrying this error stays small.
        #[source]
        source: Box<ConfigError>,
    },
    /// The DECLARATION was fine but the local HTTP stack could not be built
    /// (`OpenAiCompat::new` → reqwest TLS backend / system resolver init),
    /// so no `BoundedEmbedder` exists to embed with. Kept distinct from every
    /// config variant so an operator is not sent to edit a correct cascade.
    #[error("build the timeout-bounded embedding client for models.{algo}")]
    EmbedderBuildFailed {
        /// The declared model id.
        algo: String,
        /// Underlying client-build failure.
        #[source]
        source: LlmError,
    },
    /// Declared tokenizer is not one this build can construct, so the
    /// pre-flight guard cannot be armed. Names the DECLARED tokenizer.
    #[error("models.{algo}.tokenizer `{tokenizer}` could not be resolved")]
    TokenizerUnresolved {
        /// The declared model id.
        algo: String,
        /// Tokenizer id declared by `models.<algo>.tokenizer`.
        tokenizer: String,
        /// Underlying resolve failure.
        #[source]
        source: LlmError,
    },
    /// A declared token count exceeds this platform's `usize`. Names the KEY so
    /// the operator knows which declaration to shrink.
    #[error("{key} value {value} exceeds this platform's usize")]
    TokenCountOverflow {
        /// Overflowing key: `…max_input_tokens` or `…margin`.
        key: String,
        /// Declared value that would not convert.
        value: u64,
    },
    /// A per-request batch bound is absent from BOTH the model leaf and the
    /// shipped `embeddings.batch` definition, or resolved non-positive. Kept
    /// distinct from [`Self::ProviderRouteUnresolved`] for the same reason every
    /// other config variant is: the route resolved fine, and an unlimited batch
    /// is never the answer. The typed source names the exact keypath.
    #[error("resolve the embeddings per-request batch bounds for models.{algo}")]
    BatchBoundsUnresolved {
        /// The declared model id.
        algo: String,
        /// Underlying keyed config reason, boxed as the route's is.
        #[source]
        source: Box<ConfigError>,
    },
    /// Declared fallback token has no counterpart in the embedding fallback
    /// domain — bridged by the SHARED canonical token, never a hand-written map.
    #[error("models.embed_content.fallback_policy `{token}` maps to no embedding fallback policy")]
    FallbackPolicyUnmapped {
        /// The declared, unmapped token.
        token: String,
    },
    /// Dependencies resolved; the runtime rejected them (blank or mismatched
    /// model id, content-illegal `resummarize`).
    #[error("construct the content embedding runtime")]
    RuntimeInvalid(#[from] EmbeddingRuntimeError),
    /// Every ingest cuts content at a size, and none resolved or it was not
    /// positive. The typed source names the key.
    #[error("resolve ingest.split.max_chars, the size every ingest cuts content at")]
    SplitSizeUnresolved {
        /// Underlying keyed config reason.
        #[source]
        source: ConfigError,
    },
    /// The declared split size is one no piece could ever be embedded at.
    #[error("ingest.split.max_chars does not fit models.embed_content")]
    SplitSizeAboveModelCap(#[from] SplitSizeError),
}

impl ContentRuntimeError {
    /// This error's own name, stable for a client to branch on, where the
    /// sentence is for a person. Exhaustive: a new variant names itself here
    /// before it compiles.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::CorpusWidthUnresolved => "corpus-width-unresolved",
            Self::CorpusWidthInvalid { .. } => "corpus-width-invalid",
            Self::CorpusWidthDisagrees { .. } => "corpus-width-disagrees",
            Self::DeclarationRowUnreadable { .. } => "declaration-row-unreadable",
            Self::MissingEmbeddingDim { .. } => "missing-embedding-dim",
            Self::MissingTokenizer { .. } => "missing-tokenizer",
            Self::MissingMaxInputTokens { .. } => "missing-max-input-tokens",
            Self::MissingFallbackPolicy => "missing-fallback-policy",
            Self::ApiKeyEnvVarUnset { .. } => "api-key-env-var-unset",
            Self::DimensionMismatch { .. } => "dimension-mismatch",
            Self::ProviderRouteUnresolved { .. } => "provider-route-unresolved",
            Self::EmbedderBuildFailed { .. } => "embedder-build-failed",
            Self::TokenizerUnresolved { .. } => "tokenizer-unresolved",
            Self::TokenCountOverflow { .. } => "token-count-overflow",
            Self::BatchBoundsUnresolved { .. } => "batch-bounds-unresolved",
            Self::FallbackPolicyUnmapped { .. } => "fallback-policy-unmapped",
            Self::RuntimeInvalid(_) => "runtime-invalid",
            Self::SplitSizeUnresolved { .. } => "split-size-unresolved",
            Self::SplitSizeAboveModelCap(_) => "split-size-above-model-cap",
        }
    }

    /// This error and every cause under it, joined into one line, so a
    /// surface that shows one sentence still names the key or variable at
    /// fault rather than only the stage that failed.
    #[must_use]
    pub fn explain(&self) -> String {
        // A cause's own Display may span lines (a TOML parse error does); one
        // line is what this promises.
        let one_line = |part: String| {
            part.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut text = one_line(self.to_string());
        let mut cause = std::error::Error::source(self);
        while let Some(inner) = cause {
            text.push_str(": ");
            text.push_str(&one_line(inner.to_string()));
            cause = inner.source();
        }
        text
    }

    /// This error, or the settings.db row that caused it: a key missing only
    /// because its row in `unreadable` (row key → reason) was left out names
    /// that row, so the operator is sent to the row to fix rather than told to
    /// declare a key that is declared.
    #[must_use]
    pub fn naming_unreadable(self, unreadable: &BTreeMap<String, String>) -> Self {
        let row_of = |algo: &str| unreadable.get_key_value(&format!("models.{algo}"));
        let row = match &self {
            Self::CorpusWidthUnresolved | Self::MissingFallbackPolicy => row_of(EMBED_CONTENT_ALGO),
            Self::CorpusWidthInvalid { source } | Self::ProviderRouteUnresolved { source, .. } => {
                missing_under(source, unreadable)
            }
            Self::MissingEmbeddingDim { algo }
            | Self::MissingTokenizer { algo }
            | Self::MissingMaxInputTokens { algo } => row_of(algo),
            _ => None,
        };
        match row {
            Some((key, reason)) => Self::DeclarationRowUnreadable {
                key: key.clone(),
                reason: reason.clone(),
            },
            None => self,
        }
    }
}

/// The row in `unreadable` a missing key lies under, if any.
fn missing_under<'a>(
    source: &ConfigError,
    unreadable: &'a BTreeMap<String, String>,
) -> Option<(&'a String, &'a String)> {
    let ConfigError::MissingKey(key) = source else {
        return None;
    };
    unreadable.iter().find(|(row, _)| {
        key.strip_prefix(row.as_str())
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Every keypath that may supply one aggregate batch bound. Both are named
/// because the value falls back from the model leaf to the shipped definition,
/// and an operator sent to only one of them may edit a file that is not in force.
fn batch_keys(algo: &str, leaf: &str) -> String {
    format!("models.{algo}.{leaf} or embeddings.batch.{leaf}")
}

/// Narrows a resolved batch bound to the planner's [`NonZeroUsize`].
///
/// Zero is unrepresentable downstream, and coercing it to `1` or to an unbounded
/// request is exactly a forbidden silent cap — so it fails loud with the
/// keypath even though `hylla-config` already gates both bounds `> 0`.
fn batch_bound(algo: &str, value: u64, key: &str) -> Result<NonZeroUsize, ContentRuntimeError> {
    let widened = usize::try_from(value).map_err(|_| ContentRuntimeError::TokenCountOverflow {
        key: key.to_owned(),
        value,
    })?;
    NonZeroUsize::new(widened).ok_or_else(|| ContentRuntimeError::BatchBoundsUnresolved {
        algo: algo.to_owned(),
        source: Box::new(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: 0,
        }),
    })
}

/// Lowers a `models.embed_content` entry into the pre-flight guard
/// dependencies: cap+margin, aggregate batch bounds, token counter, over-cap
/// policy.
///
/// WHY SPLIT OUT: this is the config→guard half of the shared resolver, and it
/// needs no network client, so it is unit-testable from a TOML fixture alone.
///
/// WHY THE `Cascade` AND NOT THE ENTRY ALONE: an absent per-model batch budget
/// resolves through the shipped `embeddings.batch` definition, which lives in
/// the cascade rather than on the entry. Hylla compiles no batch
/// number, so there is nothing to read when the cascade is out of reach.
///
/// EVERY absent key is a REJECT, never a Hylla-chosen value. The lone
/// exception is `margin`, whose `None`→`0` is the config authority's documented
/// honest no-buffer (`ModelEntry::margin_tokens`): the hard cap still enforces,
/// so absence caps nothing silently.
///
/// # Errors
/// [`ContentRuntimeError::MissingTokenizer`] /
/// [`ContentRuntimeError::MissingMaxInputTokens`] /
/// [`ContentRuntimeError::MissingFallbackPolicy`] for absent declarations;
/// [`ContentRuntimeError::TokenizerUnresolved`] when the declared tokenizer is
/// not wired in this build; [`ContentRuntimeError::TokenCountOverflow`] when a
/// declared count exceeds this platform's `usize`;
/// [`ContentRuntimeError::FallbackPolicyUnmapped`] when the declared token has
/// no embedding-domain counterpart (e.g. content-illegal `resummarize`);
/// [`ContentRuntimeError::BatchBoundsUnresolved`] when neither the model leaf
/// nor the shipped definition supplies a positive aggregate batch bound.
pub fn resolve_embedding_guard_deps(
    cascade: &Cascade,
    entry: &ModelEntry,
) -> Result<(GuardConfig, TokenCounter, hylla_llm::FallbackPolicy), ContentRuntimeError> {
    let (guard, counter) = declared_guard(cascade, EMBED_CONTENT_ALGO, entry)?;
    Ok((guard, counter, declared_fallback(entry)?))
}

/// The input guard and token counter `models.<algo>` declares: cap, margin,
/// aggregate batch bounds and tokenizer. Every surface's guard comes from here,
/// so no two surfaces can cap the same model differently.
fn declared_guard(
    cascade: &Cascade,
    algo: &str,
    entry: &ModelEntry,
) -> Result<(GuardConfig, TokenCounter), ContentRuntimeError> {
    let tokenizer =
        entry
            .tokenizer
            .as_ref()
            .ok_or_else(|| ContentRuntimeError::MissingTokenizer {
                algo: algo.to_owned(),
            })?;
    let counter = TokenCounter::resolve(&tokenizer.value).map_err(|source| {
        ContentRuntimeError::TokenizerUnresolved {
            algo: algo.to_owned(),
            tokenizer: tokenizer.value.clone(),
            source,
        }
    })?;
    // The discarded `ConfigError` only names the algo, which the variant carries.
    let cap = entry.require_max_input_tokens(algo).map_err(|_| {
        ContentRuntimeError::MissingMaxInputTokens {
            algo: algo.to_owned(),
        }
    })?;
    let margin = entry.margin_tokens();
    // The route resolved, so an absent or non-positive batch bound is named as
    // a batch bound, never relabelled as a route failure.
    let tokens = resolve_max_batch_tokens(cascade, entry).map_err(|source| {
        ContentRuntimeError::BatchBoundsUnresolved {
            algo: algo.to_owned(),
            source: Box::new(source),
        }
    })?;
    // `None` item bound is the token budget deciding alone, NOT an unbounded
    // array: the config authority already folds the shipped definition into the
    // entry, and a cascade carrying neither layer fails loud on the token axis
    // above before this line is reached.
    let items = entry
        .max_batch_items
        .as_ref()
        .map(|items| batch_bound(algo, items.value, &batch_keys(algo, "max_batch_items")))
        .transpose()?;
    let bytes = entry
        .max_batch_bytes
        .as_ref()
        .map(|bytes| batch_bound(algo, bytes.value, &batch_keys(algo, "max_batch_bytes")))
        .transpose()?;
    let guard = GuardConfig {
        max_input_tokens: usize::try_from(cap.value).map_err(|_| {
            ContentRuntimeError::TokenCountOverflow {
                key: format!("models.{algo}.max_input_tokens"),
                value: cap.value,
            }
        })?,
        margin: usize::try_from(margin).map_err(|_| ContentRuntimeError::TokenCountOverflow {
            key: format!("models.{algo}.margin"),
            value: margin,
        })?,
        batch: BatchLimits {
            max_batch_tokens: batch_bound(
                algo,
                tokens.value,
                &batch_keys(algo, "max_batch_tokens"),
            )?,
            max_batch_items: items,
            max_batch_bytes: bytes,
        },
    };
    Ok((guard, counter))
}

/// The over-cap policy content declares. Content alone needs one: a board text
/// over its cap is a typed per-item outcome, never split or rejected for it.
fn declared_fallback(entry: &ModelEntry) -> Result<hylla_llm::FallbackPolicy, ContentRuntimeError> {
    let declared = entry
        .fallback_policy
        .as_ref()
        .ok_or(ContentRuntimeError::MissingFallbackPolicy)?;
    // Two distinct enums bridged by the SHARED canonical token per
    // `hylla_llm::fallback`'s contract — never a hand-written variant map that
    // could drift as either domain grows. `from_token` is `Option`, so the
    // unmapped arm is an explicit typed reject, not a `?`-propagated default.
    let token = declared.value.as_str();
    hylla_llm::FallbackPolicy::from_token(token).ok_or_else(|| {
        ContentRuntimeError::FallbackPolicyUnmapped {
            token: token.to_owned(),
        }
    })
}

/// One declared embedding model, resolved and ready: the client, its guard,
/// and what the declaration said about it.
pub struct DeclaredEmbedder {
    /// The timeout-bounded client, checked against the declared width.
    pub embedder: BoundedEmbedder,
    /// The model's declared input cap and batch bounds.
    pub guard: GuardConfig,
    /// The model's declared tokenizer.
    pub counter: TokenCounter,
    /// The declared width, with the layer that declared it.
    pub dim: Resolved<NonZeroU32>,
    /// The model id the provider receives.
    pub wire_model: String,
    /// The whole resolved `models.<algo>` entry.
    pub entry: ModelEntry,
    pending_key: Option<Arc<KeyFromTerminal>>,
}

/// `models.<algo>` and the provider it names, as declared. The one place an
/// embedding route is resolved; [`resolve_declared_embedder`] and
/// [`declared_key_variable`] both start here.
fn declared_route(
    cascade: &Cascade,
    algo: &str,
) -> Result<ResolvedProviderModel, ContentRuntimeError> {
    resolve_provider_model(cascade, algo).map_err(|source| {
        ContentRuntimeError::ProviderRouteUnresolved {
            algo: algo.to_owned(),
            source: Box::new(source),
        }
    })
}

/// The key variable `models.<algo>`'s provider names, if it names one, read
/// off the declared route alone: no value is read and no client is built, so
/// a host handing the variable on to a server it starts learns its NAME
/// through the same route the server embeds by.
///
/// # Errors
/// [`ContentRuntimeError::ProviderRouteUnresolved`] naming the key at fault.
pub fn declared_key_variable(
    cascade: &Cascade,
    algo: &str,
) -> Result<Option<EnvVarName>, ContentRuntimeError> {
    Ok(declared_route(cascade, algo)?
        .provider
        .key_env_var
        .map(|name| name.value))
}

/// The card that rules the terminal read below, named wherever it shows.
const STOPGAP_CARD: &str = "82aac4a9-1203-46f7-8272-88dd3d0837ad";

/// Embedding key variables read from this process's environment, else, once
/// its host turns that on ([`KeyReader::read_from_terminal`]), from a new
/// terminal's.
///
/// WHY: a stopgap until Valv holds the model key, ruled on card
/// 82aac4a9-1203-46f7-8272-88dd3d0837ad. A terminal's answer is kept in memory
/// only, written nowhere. A value is kept; a refusal can be retried by a request
/// 30 seconds after completion. Requests never wait for that retry. This
/// process's environment wins on every read.
pub struct KeyReader {
    /// The terminal asked for a key this process lacks; unset, nothing is asked.
    terminal: OnceLock<Arc<dyn Terminal>>,
    process_key: fn(&EnvVarName) -> Option<String>,
    /// One cell per variable name. Held only to find or add a cell, never
    /// across a terminal read.
    cells: Mutex<HashMap<String, Arc<KeyCell>>>,
    now: Arc<dyn Fn() -> std::time::Instant + Send + Sync>,
    launch: Box<dyn Fn(KeyJob) -> std::io::Result<()> + Send + Sync>,
}

trait Terminal: Send + Sync {
    fn no_terminal(&self) -> Option<&'static str>;
    fn ask(&self, name: &EnvVarName) -> TerminalAnswer;
}

impl Terminal for (EnvThenLoginShell, &'static Mutex<()>) {
    fn no_terminal(&self) -> Option<&'static str> {
        self.0.no_terminal()
    }

    fn ask(&self, name: &EnvVarName) -> TerminalAnswer {
        self.0.ask_terminal(name, self.1)
    }
}

type KeyJob = Box<dyn FnOnce() + Send>;

/// What one variable's terminal read stands at.
#[derive(Default)]
struct KeyCell {
    state: Mutex<CellState>,
    changed: Condvar,
}

type KeyAnswer = Result<String, &'static str>;
const TERMINAL_KEY_RETRY_AFTER: Duration = Duration::from_secs(30);
const FIRST_WAIT: Duration = hylla_config::login_shell::CAPTURE_TIMEOUT;

struct Round {
    answer: tokio::sync::watch::Sender<Option<KeyAnswer>>,
    deadline: std::time::Instant,
}

#[derive(Default)]
struct CellState {
    completed: Option<(KeyAnswer, std::time::Instant)>,
    active: Option<Arc<Round>>,
    // A waiter can expire while its terminal is still reading. Only that
    // worker may repair the refusal, and only until a retry starts.
    timed_out: Option<Arc<Round>>,
}

impl KeyCell {
    fn lock(&self) -> std::sync::MutexGuard<'_, CellState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[derive(Clone)]
struct Reading {
    cell: Arc<KeyCell>,
    round: Arc<Round>,
}

impl Reading {
    fn finish(&self, answer: KeyAnswer, now: std::time::Instant) {
        let mut state = self.cell.lock();
        if state
            .active
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(r, &self.round))
        {
            let round = state.active.take();
            if matches!(answer, Err(LOOKED_IN_WORKER_TIMED_OUT)) {
                state.timed_out = round;
            }
            state.completed = Some((answer.clone(), now));
            self.round.answer.send_replace(Some(answer));
            self.cell.changed.notify_all();
        } else if answer.is_ok()
            && state
                .timed_out
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &self.round))
        {
            // Keep the original waiters' answer stable. New requests see the key.
            state.timed_out = None;
            state.completed = Some((answer, now));
        }
    }

    fn remaining(&self, keys: &KeyReader) -> Duration {
        self.round.deadline.saturating_duration_since((keys.now)())
    }

    fn timeout(&self, keys: &KeyReader) -> KeyAnswer {
        self.finish(Err(LOOKED_IN_WORKER_TIMED_OUT), (keys.now)());
        self.round.answer.borrow().clone().expect("round completed")
    }

    async fn wait(&self, keys: &KeyReader) -> KeyAnswer {
        let mut rx = self.round.answer.subscribe();
        if let Some(answer) = rx.borrow().clone() {
            return answer;
        }
        match tokio::time::timeout(self.remaining(keys), rx.wait_for(Option::is_some)).await {
            Ok(Ok(answer)) => answer.clone().expect("round completed"),
            _ => self.timeout(keys),
        }
    }
}

struct Worker {
    reading: Reading,
    now: Arc<dyn Fn() -> std::time::Instant + Send + Sync>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.reading
            .finish(Err(LOOKED_IN_WORKER_FAILED), (self.now)());
    }
}

enum Lookup {
    Answer(KeyAnswer),
    First(Reading),
}

impl Lookup {
    async fn wait(self, keys: &KeyReader) -> KeyAnswer {
        match self {
            Self::Answer(answer) => answer,
            Self::First(reading) => reading.wait(keys).await,
        }
    }
}

impl Default for KeyReader {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyReader {
    /// A reader of this process's environment alone, until
    /// [`Self::read_from_terminal`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            terminal: OnceLock::new(),
            process_key: |name| resolve_secret_from_env(name).ok(),
            cells: Mutex::new(HashMap::new()),
            now: Arc::new(std::time::Instant::now),
            launch: Box::new(|job| {
                std::thread::Builder::new()
                    .name("hylla-key-read".into())
                    .spawn(job)
                    .map(drop)
            }),
        }
    }

    /// Reads a key this process lacks from `terminal` too. The first call
    /// wins; a later one changes nothing. It starts no shell itself.
    pub fn read_from_terminal(&self, terminal: EnvThenLoginShell, fork_lock: &'static Mutex<()>) {
        // WHY: a second call keeps the first terminal, so one process asks one.
        let _ = self.terminal.set(Arc::new((terminal, fork_lock)));
    }

    fn cell(&self, name: &EnvVarName) -> Arc<KeyCell> {
        let mut cells = self.cells.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(cells.entry(name.as_str().to_owned()).or_default())
    }

    /// The value of `name` this process knows now: its own environment's, else
    /// the one a terminal already gave. Never starts a shell or waits for one,
    /// so a host can hand it to a server it starts.
    #[must_use]
    pub fn known(&self, name: &EnvVarName) -> Option<String> {
        match self.for_child(name)? {
            Lookup::Answer(answer) => answer.ok(),
            Lookup::First(_) => None,
        }
    }

    fn for_child(&self, name: &EnvVarName) -> Option<Lookup> {
        if let Some(value) = (self.process_key)(name) {
            return Some(Lookup::Answer(Ok(value)));
        }
        let cells = self.cells.lock().unwrap_or_else(PoisonError::into_inner);
        let cell = cells.get(name.as_str())?;
        let state = cell.lock();
        // A retry never delays launch: the prior refusal leaves recovery to the child.
        if let Some((answer, _)) = &state.completed {
            return Some(Lookup::Answer(answer.clone()));
        }
        Some(Lookup::First(Reading {
            cell: cell.clone(),
            round: state.active.clone()?,
        }))
    }

    fn lookup(&self, name: &EnvVarName, retry: bool) -> Lookup {
        if let Some(value) = (self.process_key)(name) {
            return Lookup::Answer(Ok(value));
        }
        let Some(terminal) = self.terminal.get() else {
            return Lookup::Answer(Err(LOOKED_IN_THIS_PROCESS));
        };
        let cell = self.cell(name);
        let mut state = cell.lock();
        let prior = match &state.completed {
            Some((Ok(value), _)) => return Lookup::Answer(Ok(value.clone())),
            Some((Err(reason), ended)) => {
                if !retry
                    || state.active.is_some()
                    || (self.now)().duration_since(*ended) < TERMINAL_KEY_RETRY_AFTER
                {
                    return Lookup::Answer(Err(reason));
                }
                Some(*reason)
            }
            None => None,
        };
        if let Some(round) = &state.active {
            return Lookup::First(Reading {
                cell: cell.clone(),
                round: round.clone(),
            });
        }
        if prior.is_none()
            && let Some(reason) = terminal.no_terminal()
        {
            state.completed = Some((Err(reason), (self.now)()));
            return Lookup::Answer(Err(reason));
        }
        let reading = Reading {
            cell: Arc::clone(&cell),
            round: Arc::new(Round {
                answer: tokio::sync::watch::Sender::new(None),
                deadline: (self.now)() + FIRST_WAIT,
            }),
        };
        state.timed_out = None;
        state.active = Some(Arc::clone(&reading.round));
        drop(state);
        let worker = Worker {
            reading: reading.clone(),
            now: Arc::clone(&self.now),
        };
        let terminal = Arc::clone(terminal);
        let name = name.clone();
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        let job = Box::new(move || {
            let answer = match terminal.ask(&name) {
                TerminalAnswer::Value(value) => {
                    tracing::dispatcher::with_default(&dispatch, || {
                        tracing::warn!(
                            variable = name.as_str(),
                            card = STOPGAP_CARD,
                            "embedding key read from a new terminal's environment, a stopgap until Valv holds it"
                        )
                    });
                    Ok(value)
                }
                TerminalAnswer::Absent { looked_in } | TerminalAnswer::Unread { looked_in } => {
                    Err(looked_in)
                }
            };
            worker.reading.finish(answer, (worker.now)());
            drop(worker);
        });
        if !matches!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.launch)(job))),
            Ok(Ok(()))
        ) {
            reading.finish(Err(LOOKED_IN_WORKER_FAILED), (self.now)());
        }
        prior.map_or(Lookup::First(reading), |reason| Lookup::Answer(Err(reason)))
    }

    /// Reads the environment first. Only the initial terminal read can block,
    /// for at most the remaining first-read wait. A retry returns the prior refusal.
    ///
    /// # Errors
    /// Names the places checked and why a read failed, never a value.
    pub fn ask(&self, name: &EnvVarName) -> Result<String, &'static str> {
        match self.lookup(name, true) {
            Lookup::Answer(answer) => answer,
            Lookup::First(reading) => {
                let (state, _) = reading
                    .cell
                    .changed
                    .wait_timeout_while(reading.cell.lock(), reading.remaining(self), |_| {
                        reading.round.answer.borrow().is_none()
                    })
                    .unwrap_or_else(PoisonError::into_inner);
                drop(state);
                let answer = reading.round.answer.borrow().clone();
                answer.unwrap_or_else(|| reading.timeout(self))
            }
        }
    }
}

/// The key reader every embedding route of this process shares.
static KEYS: LazyLock<Arc<KeyReader>> = LazyLock::new(|| Arc::new(KeyReader::new()));

/// Turns on, for this process, reading an embedding key it lacks from
/// `terminal`, a new terminal's environment. A host calls it once at its start;
/// until then, and in every program that never calls it, keys are read from
/// this process's environment alone. It starts no shell: the first route that
/// needs the key starts the read on a thread of its own.
pub fn read_keys_from_terminal(terminal: EnvThenLoginShell, fork_lock: &'static Mutex<()>) {
    KEYS.read_from_terminal(terminal, fork_lock);
}

/// The key this process knows immediately, without waiting or starting a shell.
#[must_use]
pub fn known_key(name: &EnvVarName) -> Option<String> {
    KEYS.known(name)
}

/// The key to hand to a child. Joins an initial read until its existing deadline,
/// but neither starts a shell nor waits for a retry. A refusal passes no value.
pub async fn key_for_child(name: &EnvVarName) -> Option<String> {
    KEYS.for_child(name)?.wait(&KEYS).await.ok()
}

/// Checks the provider's declared key before [`resolve_declared_embedder`] or
/// [`resolve_declared_embedder_with_observer`]. If an initial terminal read is
/// needed, the caller awaits its bounded result without blocking a runtime worker.
/// This check neither starts nor waits for a retry; the resolver handles refusals.
pub async fn ask_key_off_runtime(cascade: &Cascade, algo: &str) {
    ask_off_runtime(Arc::clone(&KEYS), cascade, algo).await;
}

async fn ask_off_runtime(keys: Arc<KeyReader>, cascade: &Cascade, algo: &str) {
    let Ok(Some(name)) = declared_key_variable(cascade, algo) else {
        return;
    };
    // The resolver owns any retry and must return the prior refusal to its caller.
    let _ = keys.lookup(&name, false).wait(&keys).await;
}

/// The startup round is observed separately from live requests, which may retry.
struct KeyFromTerminal {
    first: Option<Reading>,
    keys: Arc<KeyReader>,
    name: EnvVarName,
    algo: String,
}

impl KeyFromTerminal {
    async fn value(&self) -> Result<String, ContentRuntimeError> {
        self.keys
            .lookup(&self.name, true)
            .wait(&self.keys)
            .await
            .map_err(|reason| self.error(reason))
    }

    fn error(&self, looked_in: &'static str) -> ContentRuntimeError {
        ContentRuntimeError::ApiKeyEnvVarUnset {
            algo: self.algo.clone(),
            var: self.name.as_str().to_owned(),
            looked_in,
        }
    }
}

/// A route's shared key reader, exposing only availability.
#[derive(Clone)]
pub struct PendingContentKey(Arc<KeyFromTerminal>);

impl PendingContentKey {
    /// Checks the current answer. An expired refusal starts one background retry.
    ///
    /// # Errors
    /// Names the missing variable and where the read looked.
    pub async fn ready(&self) -> Result<(), ContentRuntimeError> {
        self.0.value().await.map(drop)
    }

    /// Observes only the startup read, without starting a retry.
    ///
    /// # Errors
    /// Names the variable and the reason the startup read did not supply it.
    pub async fn observe_first(&self) -> Result<(), ContentRuntimeError> {
        let Some(first) = &self.0.first else {
            return Ok(());
        };
        first
            .wait(&self.0.keys)
            .await
            .map(drop)
            .map_err(|reason| self.0.error(reason))
    }
}

#[async_trait::async_trait]
impl ApiKeyLater for KeyFromTerminal {
    async fn api_key(&self) -> Result<String, LlmError> {
        self.value()
            .await
            .map_err(|cause| LlmError::ApiKeyUnavailable {
                reason: cause.to_string(),
            })
    }
}

/// THE embedding route: `models.<algo>` → its provider → one timeout-bounded
/// OpenAI-compatible client, plus the input guard the same entry declares.
///
/// No provider is assumed: whatever `providers.<p>` the model's prefix names is
/// dialled at its declared `base_url`, with its declared timeouts.
///
/// AUTH = THE DECLARATION: `auth_mode = "api_key"` reads the variable NAMED by
/// `key_env_var` at THIS call, through `hylla-config` (the sole env reader):
/// this process's environment, else, when the host turned it on
/// ([`read_keys_from_terminal`]), a new terminal's ([`KeyReader`]). This call
/// never waits for that terminal. Each request consults the current key; only
/// the initial read can make it wait. A refusal names the variable, not its value.
///
/// WIRE MODEL, NOT PREFIXED ID: the client is built with `route.wire_model`,
/// which is what `Embedder::model_id()` echoes back.
///
/// # Errors
/// [`ContentRuntimeError`] naming `models.<algo>` and the key at fault, or the
/// unset key variable by name.
pub fn resolve_declared_embedder(
    cascade: &Cascade,
    algo: &str,
) -> Result<DeclaredEmbedder, ContentRuntimeError> {
    resolve_declared_embedder_observing(cascade, algo, None, &KEYS)
}

/// Resolves the same declared route with caller-owned HTTP accounting and admission.
pub fn resolve_declared_embedder_with_observer(
    cascade: &Cascade,
    algo: &str,
    observer: std::sync::Arc<dyn hylla_llm::EmbeddingRequestObserver>,
) -> Result<DeclaredEmbedder, ContentRuntimeError> {
    resolve_declared_embedder_observing(cascade, algo, Some(observer), &KEYS)
}

/// `keys` is where the key variable is read: the process's shared reader in
/// every caller, one over a stand-in shell in tests.
fn resolve_declared_embedder_observing(
    cascade: &Cascade,
    algo: &str,
    observer: Option<std::sync::Arc<dyn hylla_llm::EmbeddingRequestObserver>>,
    keys: &Arc<KeyReader>,
) -> Result<DeclaredEmbedder, ContentRuntimeError> {
    let resolved = declared_route(cascade, algo)?;
    let entry = resolved.model;
    let dim = entry
        .require_embedding_dim(algo)
        .map_err(|_| ContentRuntimeError::MissingEmbeddingDim {
            algo: algo.to_owned(),
        })?
        .clone();
    // WHY: a stopgap until Valv holds the model key (card
    // 82aac4a9-1203-46f7-8272-88dd3d0837ad); see [`KeyReader`].
    let key_later = match &resolved.provider.key_env_var {
        None => None,
        Some(name) => {
            let first = match keys.lookup(&name.value, true) {
                Lookup::Answer(Ok(_)) => None,
                Lookup::First(first) => Some(first),
                Lookup::Answer(Err(looked_in)) => {
                    return Err(ContentRuntimeError::ApiKeyEnvVarUnset {
                        algo: algo.to_owned(),
                        var: name.value.as_str().to_owned(),
                        looked_in,
                    });
                }
            };
            Some(Arc::new(KeyFromTerminal {
                first,
                keys: Arc::clone(keys),
                name: name.value.clone(),
                algo: algo.to_owned(),
            }))
        }
    };
    let wire_model = resolved.route.wire_model.as_str().to_owned();
    let embedder = OpenAiCompat::new(
        resolved.provider.base_url.value.as_str(),
        &wire_model,
        None,
        Duration::from_millis(resolved.provider.timeout_ms.value.get()),
        Duration::from_millis(resolved.provider.connect_timeout_ms.value.get()),
    )
    .map_err(|source| ContentRuntimeError::EmbedderBuildFailed {
        algo: algo.to_owned(),
        source,
    })?;
    let embedder = match observer {
        Some(observer) => embedder.with_embedding_observer(observer),
        None => embedder,
    };
    let declared_width = DeclaredWidth {
        width: dim.value,
        request: entry.request_dimensions.as_ref().is_some_and(|r| r.value),
    };
    let embedder = match key_later.clone() {
        Some(later) => embedder.into_bounded_with_key_later(declared_width, later),
        None => embedder.into_bounded(declared_width),
    };
    let (guard, counter) = declared_guard(cascade, algo, &entry)?;
    Ok(DeclaredEmbedder {
        pending_key: key_later,
        embedder,
        guard,
        counter,
        dim,
        wire_model,
        entry,
    })
}

/// The corpus's [`ContentEmbeddingRuntime`]: the one route
/// ([`resolve_declared_embedder`] over `models.embed_content`) plus what only a
/// corpus needs. Absence of ANY declaration is a REJECT, never `None`.
///
/// WHY `&Cascade`, NOT a config path: one borrowed cascade means the corpus
/// width and the runtime width cannot come from two different reads.
///
/// WHY `corpus_dim` is `&Resolved`, not `Option`: a vector-less corpus has
/// nowhere for a vector to land, so this fn never downgrades to a silent
/// no-embeddings ingest; the caller holds that case as an error of its own.
///
/// # Errors
/// Every [`resolve_declared_embedder`] variant;
/// [`ContentRuntimeError::DimensionMismatch`] when the declared width disagrees
/// with `corpus_dim`; [`ContentRuntimeError::MissingFallbackPolicy`] /
/// [`ContentRuntimeError::FallbackPolicyUnmapped`] for the over-cap policy;
/// [`ContentRuntimeError::RuntimeInvalid`] when the runtime rejects the
/// assembled dependencies; the split-size variants under `split`.
pub fn resolve_content_embedding_runtime(
    cascade: &Cascade,
    corpus_dim: &Resolved<NonZeroU32>,
) -> Result<ContentEmbeddingRuntime, ContentRuntimeError> {
    content_runtime_with_key_read(cascade, corpus_dim).map(|(runtime, _)| runtime)
}

/// Resolves the content runtime and returns its key reader, if authentication
/// is declared, so a host can check availability before a model request.
///
/// # Errors
/// The same declaration errors as [`resolve_content_embedding_runtime`].
pub fn content_runtime_with_key_read(
    cascade: &Cascade,
    corpus_dim: &Resolved<NonZeroU32>,
) -> Result<(ContentEmbeddingRuntime, Option<PendingContentKey>), ContentRuntimeError> {
    let declared = resolve_declared_embedder(cascade, EMBED_CONTENT_ALGO)?;
    if declared.dim.value != corpus_dim.value {
        return Err(ContentRuntimeError::DimensionMismatch {
            entry_dim: declared.dim.value,
            entry_provenance: declared.dim.provenance.clone(),
            corpus_dim: corpus_dim.value,
            corpus_provenance: corpus_dim.provenance.clone(),
        });
    }
    let fallback = declared_fallback(&declared.entry)?;
    let runtime = ContentEmbeddingRuntime::new(
        declared.embedder,
        declared.guard,
        declared.counter,
        &declared.wire_model,
        corpus_dim.value,
        fallback,
    )?;
    Ok((
        bind_declared_split_size(cascade, runtime)?,
        declared.pending_key.map(PendingContentKey),
    ))
}

/// Binds the declared split size under either fallback, so an over-size unit
/// becomes `_N` nodes and an enriched graph holds the nodes a structure-only
/// one does. The fallback decides only what happens to a piece still over the
/// model's cap.
///
/// # Errors
/// [`ContentRuntimeError::SplitSizeUnresolved`] when no positive size
/// resolves; [`ContentRuntimeError::SplitSizeAboveModelCap`] when the size
/// cannot fit the model's cap.
fn bind_declared_split_size(
    cascade: &Cascade,
    runtime: ContentEmbeddingRuntime,
) -> Result<ContentEmbeddingRuntime, ContentRuntimeError> {
    let size = resolve_ingest_split_size(Some(cascade), None)
        .map_err(|source| ContentRuntimeError::SplitSizeUnresolved { source })?;
    Ok(runtime.with_split_size(size)?)
}

/// The size one ingest cuts content at, the same for every ingest: the call's
/// own size when it names one, else `ingest.split.max_chars` from `cascade`,
/// else, for a host that holds no cascade, the shipped definition.
///
/// # Errors
/// [`ConfigError::MissingKey`] when `cascade` declares no size;
/// [`ConfigError::InvalidCap`] when the size it declares is not positive.
pub fn resolve_ingest_split_size(
    cascade: Option<&Cascade>,
    per_call: Option<NonZeroUsize>,
) -> Result<NonZeroUsize, ConfigError> {
    match (per_call, cascade) {
        (Some(chars), _) => Ok(chars),
        (None, Some(cascade)) => resolve_split_max_chars(cascade).map(|size| size.value),
        (None, None) => Ok(shipped_split_chars()),
    }
}

/// The shipped split size, read from its definition layer.
///
/// # Panics
/// Never on a released build: the definition's validity is asserted by test.
#[must_use]
pub(crate) fn shipped_split_chars() -> NonZeroUsize {
    let mut shipped = Cascade::new();
    shipped.push(
        hylla_config::Layer::defaults(hylla_config::SPLIT_DEFAULTS_TOML)
            .expect("the shipped split definition is valid TOML"),
    );
    resolve_split_max_chars(&shipped)
        .expect("the shipped split definition declares a positive size")
        .value
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    fn fixture_terminal(reader: &KeyReader, terminal: EnvThenLoginShell) {
        static FORK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        reader.read_from_terminal(terminal, &FORK_LOCK);
    }

    use std::error::Error as _;

    use hylla_config::{
        Cascade, EMBED_BATCH_DEFAULTS_TOML, Layer, SPLIT_DEFAULTS_TOML, resolve_provider_model,
    };

    use super::*;
    use crate::split::SplitSize;

    const CAP: &str = "max_input_tokens = 8192";
    const TOK: &str = r#"tokenizer = "cl100k_base""#;
    const FB: &str = r#"fallback_policy = "split""#;

    /// Authless local provider: reaching it is never attempted here — every
    /// resolver test fails, or constructs a client, BEFORE any request.
    const OLLAMA: &str = "[providers.ollama]\nbase_url = \"http://127.0.0.1:11434/v1\"\nauth_mode = \"none\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n";

    /// The `models.embed_content` env names that would inject a REAL declaration
    /// into a fixture cascade and silently falsify an "absent" case. Derived
    /// from the config authority's own probe inventory through
    /// `Layer::from_env`'s projection — a hand-listed set stops covering the
    /// case it exists to prevent the moment a leaf is added.
    fn hermetic_env_names() -> Vec<String> {
        hylla_config::models::algo_probe_keys(EMBED_CONTENT_ALGO)
            .expect("the algo id is canonical")
            .into_iter()
            .map(|key| {
                format!(
                    "{}{}",
                    hylla_config::layers::ENV_PREFIX,
                    key.to_ascii_uppercase().replace('.', "__")
                )
            })
            .collect()
    }

    /// Asserted unset — never mutated; a test that writes the process env is not
    /// hermetic.
    fn assert_hermetic_env_unset() {
        for name in hermetic_env_names() {
            assert!(
                std::env::var_os(&name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
    }

    /// A REAL cascade over a DECLARED fixture TOML — the resolver's own input
    /// type, so "absent" means genuine cascade absence, not a stubbed `None`.
    ///
    /// The shipped batch definition rides underneath, as it does on a real
    /// surface: it is the layer an absent per-model batch bound falls through to.
    fn cascade(body: &str) -> Cascade {
        assert_hermetic_env_unset();
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(EMBED_BATCH_DEFAULTS_TOML).expect("valid definition toml"));
        cascade.push(Layer::defaults(SPLIT_DEFAULTS_TOML).expect("valid definition toml"));
        cascade.push(Layer::defaults(body).expect("valid fixture toml"));
        cascade
    }

    fn route(fallback: &str, extra: &str) -> String {
        format!(
            "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\n{CAP}\n{TOK}\nfallback_policy = \"{fallback}\"\n\n{OLLAMA}\n{extra}"
        )
    }

    fn resolve(cascade: &Cascade) -> Result<ContentEmbeddingRuntime, ContentRuntimeError> {
        resolve_content_embedding_runtime(cascade, &corpus_width(8, Provenance::Default))
    }

    /// `split` binds the DECLARED size — the operator's number over the
    /// shipped one — so every ingest host that resolves a runtime splits.
    #[test]
    fn split_binds_the_declared_size_over_the_shipped_definition() {
        let shipped = resolve(&cascade(&route("split", ""))).expect("shipped size resolves");
        assert_eq!(shipped.split_size().map(SplitSize::chars), Some(4000));
        let declared = resolve(&cascade(&route(
            "split",
            "[ingest.split]\nmax_chars = 120\n",
        )))
        .expect("declared size resolves");
        assert_eq!(declared.split_size().map(SplitSize::chars), Some(120));
    }

    /// Both fallbacks bind the same size, so an ingest's nodes do not depend
    /// on what happens to a piece still over the model's cap.
    #[test]
    fn both_fallbacks_bind_the_same_declared_size() {
        for fallback in ["split", "reject"] {
            for (extra, chars) in [("", 4000), ("[ingest.split]\nmax_chars = 120\n", 120)] {
                let runtime = resolve(&cascade(&route(fallback, extra)))
                    .unwrap_or_else(|e| panic!("{fallback} {chars}: {e}"));
                assert_eq!(
                    runtime.split_size().map(SplitSize::chars),
                    Some(chars),
                    "{fallback} {chars}"
                );
            }
        }
    }

    /// Every ingest resolves its size the same way: the call's own size
    /// first, then the setting, then, with no cascade at all, the shipped
    /// definition. A cascade that declares none is loud, never a default.
    #[test]
    fn an_ingest_resolves_its_split_size_from_the_call_then_the_setting() {
        let per_call = NonZeroUsize::new(60).expect("positive");
        let declared = cascade("[ingest.split]\nmax_chars = 120\n");
        let shipped = cascade("");
        let cases: [(&str, Option<&Cascade>, Option<NonZeroUsize>, usize); 4] = [
            ("the call's own size", Some(&declared), Some(per_call), 60),
            ("the user's setting", Some(&declared), None, 120),
            ("the shipped definition layer", Some(&shipped), None, 4000),
            ("no cascade at all", None, None, 4000),
        ];
        for (case, cascade, per_call, chars) in cases {
            let size = resolve_ingest_split_size(cascade, per_call)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(size.get(), chars, "{case}");
        }
        assert_hermetic_env_unset();
        let err = resolve_ingest_split_size(Some(&Cascade::new()), None)
            .expect_err("a cascade that declares no size");
        assert!(matches!(err, ConfigError::MissingKey(_)), "{err:?}");
    }

    /// No layer declaring a size under `split` is loud, never an unlimited unit.
    #[test]
    fn split_with_no_declared_size_is_refused_naming_the_key() {
        assert_hermetic_env_unset();
        let mut bare = Cascade::new();
        bare.push(Layer::defaults(EMBED_BATCH_DEFAULTS_TOML).expect("valid definition toml"));
        bare.push(Layer::defaults(&route("split", "")).expect("valid fixture toml"));
        let err = resolve(&bare).expect_err("split needs a size");
        assert!(
            matches!(&err, ContentRuntimeError::SplitSizeUnresolved { source }
                if matches!(source, ConfigError::MissingKey(key) if key == "ingest.split.max_chars")),
            "{err:?}"
        );
    }

    /// A size the model cannot take fails at resolution, before any ingest.
    #[test]
    fn a_split_size_above_the_model_cap_is_refused_at_resolution() {
        let err = resolve(&cascade(&route(
            "split",
            "[ingest.split]\nmax_chars = 9000\n",
        )))
        .expect_err("9000 chars cannot fit an 8192-token cap");
        assert!(
            matches!(
                err,
                ContentRuntimeError::SplitSizeAboveModelCap(SplitSizeError::AboveModelCap {
                    chars: 9000,
                    cap_tokens: 8192
                })
            ),
            "{err:?}"
        );
        let chain = format!("{err}: {}", err.source().expect("typed source kept"));
        assert!(chain.contains("9000") && chain.contains("8192"), "{chain}");
    }

    /// The already-opened corpus width the caller passes in, with the provenance
    /// a mismatch diagnostic must name.
    fn corpus_width(dim: u32, provenance: Provenance) -> Resolved<NonZeroU32> {
        Resolved {
            value: NonZeroU32::new(dim).expect("nonzero fixture width"),
            provenance,
        }
    }

    #[test]
    fn declared_and_agreeing_binds_the_runtime_to_the_wire_model_and_width() {
        let cascade = cascade(&format!(
            "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\n{CAP}\n{TOK}\n{FB}\n\n{OLLAMA}"
        ));
        let runtime =
            resolve_content_embedding_runtime(&cascade, &corpus_width(8, Provenance::Default))
                .expect("a complete, agreeing declaration resolves");
        // Wire model, never the `ollama/`-prefixed config value.
        assert_eq!(runtime.model(), "nomic-embed-text");
        assert_eq!(runtime.embedder().model_id(), "nomic-embed-text");
        assert_eq!(runtime.dimension().get(), 8);
    }

    /// A route whose provider is a loopback fixture, so the runtime's own
    /// client is what reaches the wire.
    fn fixture_route(base_url: &str, extras: &str) -> Cascade {
        cascade(&format!(
            "[models.embed_content]\nmodel = \"fx/emb\"\nembedding_dim = 3\n{CAP}\n{TOK}\n{FB}\n{extras}\n\n[providers.fx]\nbase_url = \"{base_url}\"\nauth_mode = \"none\"\ntimeout_ms = 10000\nconnect_timeout_ms = 10000\n"
        ))
    }

    const THREE_WIDE: &[u8] = br#"{"object":"list","data":[{"embedding":[0.1,0.2,0.3]}]}"#;

    /// The declared width reaches the request the runtime sends, not only the
    /// client type: `request_dimensions` is read off the route.
    #[tokio::test]
    async fn runtime_request_carries_the_declared_width_when_asked() {
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            THREE_WIDE.to_vec(),
        );
        let cascade = fixture_route(&base_url, "request_dimensions = true");
        let runtime =
            resolve_content_embedding_runtime(&cascade, &corpus_width(3, Provenance::Default))
                .expect("route resolves");

        runtime.embedder().embed(&["a"]).await.expect("embed");

        // The server logs before it replies, so a returned `embed` means the
        // entry exists.
        let body = seen.lock().expect("fixture log")[0].json();
        assert_eq!(body["dimensions"], 3, "body: {body}");
    }

    /// A model that cannot shorten vectors rejects a `dimensions` field, so an
    /// undeclared or `false` choice must leave it off the wire.
    #[tokio::test]
    async fn runtime_request_omits_the_width_unless_asked() {
        for extras in ["", "request_dimensions = false"] {
            let (base_url, seen) =
                hylla_test_support::fixture_server::spawn_recording_fixture_server(
                    200,
                    THREE_WIDE.to_vec(),
                );
            let cascade = fixture_route(&base_url, extras);
            let runtime =
                resolve_content_embedding_runtime(&cascade, &corpus_width(3, Provenance::Default))
                    .expect("route resolves");

            runtime.embedder().embed(&["a"]).await.expect("embed");

            let body = seen.lock().expect("fixture log")[0].json();
            assert!(
                body.get("dimensions").is_none(),
                "{extras:?} must not ask for a width: {body}"
            );
        }
    }

    /// A provider answering at a width other than the declared one is refused
    /// by the runtime's client before anything reaches storage.
    #[tokio::test]
    async fn runtime_refuses_a_returned_width_other_than_declared() {
        let base_url = hylla_test_support::fixture_server::spawn_fixture_server(
            200,
            br#"{"object":"list","data":[{"embedding":[0.1,0.2]}]}"#.to_vec(),
        );
        let cascade = fixture_route(&base_url, "");
        let runtime =
            resolve_content_embedding_runtime(&cascade, &corpus_width(3, Provenance::Default))
                .expect("route resolves");

        let err = runtime
            .embedder()
            .embed(&["a"])
            .await
            .expect_err("a two-wide vector under a three-wide declaration");

        assert!(
            matches!(
                err,
                LlmError::WidthMismatch {
                    declared: 3,
                    returned: 2,
                    index: 0
                }
            ),
            "{err:?}"
        );
    }

    /// A settings.db model row is a declaration layer above the TOML: its batch
    /// bounds are the ones the guard splits on.
    #[test]
    fn settings_row_batch_bounds_reach_the_guard() {
        let row = hylla_config::AlgoModelSetting {
            model: "ollama/nomic-embed-text".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: Some(2),
            max_batch_bytes: Some(17),
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        row.validate(EMBED_CONTENT_ALGO).expect("valid row");
        let (mut cascade, _) = entry(&format!("{CAP}\n{TOK}\n{FB}"));
        cascade.push(Layer::from_typed_pairs(
            row.to_layer_pairs(EMBED_CONTENT_ALGO)
                .expect("row projects")
                .into_iter(),
        ));
        let entry = resolve_provider_model(&cascade, EMBED_CONTENT_ALGO)
            .expect("route resolves")
            .model;

        let (guard, _, _) = resolve_embedding_guard_deps(&cascade, &entry).expect("guard deps");

        assert_eq!(guard.batch.max_batch_items.map(NonZeroUsize::get), Some(2));
        assert_eq!(guard.batch.max_batch_bytes.map(NonZeroUsize::get), Some(17));
    }

    /// Both provenances must RENDER, not just both integers: the operator has to
    /// know WHICH layer supplied each width to fix the right declaration.
    #[test]
    fn width_disagreement_names_both_widths_and_both_provenances() {
        let cascade = cascade(&format!(
            "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 1536\n{CAP}\n{TOK}\n{FB}\n\n{OLLAMA}"
        ));
        let corpus = corpus_width(
            384,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned()),
        );
        let err = resolve_content_embedding_runtime(&cascade, &corpus)
            .expect_err("Hylla coerces to neither declared width");
        assert!(
            matches!(err, ContentRuntimeError::DimensionMismatch { .. }),
            "{err:?}"
        );
        let rendered = err.to_string();
        assert!(rendered.contains("1536"), "{rendered}");
        assert!(rendered.contains("built-in default"), "{rendered}");
        assert!(rendered.contains("384"), "{rendered}");
        assert!(
            rendered.contains("env:HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM"),
            "{rendered}"
        );
    }

    /// A stand-in for the person's login shell, written into `dir`: it runs
    /// `first`, exports `exports` as their startup files would, then runs the
    /// command it was given. Each start adds the arguments it was given, as one
    /// line, to `dir/started`, which [`shells_started`] counts. No test starts
    /// the developer's own shell.
    #[cfg(unix)]
    fn stand_in_shell(
        dir: &std::path::Path,
        first: &str,
        exports: &[(&str, &str)],
    ) -> EnvThenLoginShell {
        let mut script = format!(
            "#!/bin/sh\necho \"$*\" | /usr/bin/tr '\\n' ' ' >> '{started}'\necho >> '{started}'\n{first}\n",
            started = dir.join("started").display()
        );
        for (name, value) in exports {
            script.push_str(&format!("export {name}='{value}'\n"));
        }
        script.push_str("while [ \"$#\" -gt 0 ] && [ \"$1\" != -c ]; do shift; done\n");
        script.push_str("exec /bin/sh \"$@\"\n");
        let path = dir.join("stand-in-login-shell");
        hylla_test_support::warm_up::write_admitted_script(&path, &script);
        EnvThenLoginShell::shell(path.to_str().expect("a utf-8 path"))
    }

    /// A reader turned on over a stand-in shell exporting `exports`.
    #[cfg(unix)]
    fn terminal_exporting(dir: &std::path::Path, exports: &[(&str, &str)]) -> Arc<KeyReader> {
        let reader = Arc::new(KeyReader::new());
        fixture_terminal(&reader, stand_in_shell(dir, "", exports));
        reader
    }

    /// How many times the stand-in shell in `dir` started, for any name.
    #[cfg(unix)]
    fn shells_started(dir: &std::path::Path) -> usize {
        shells_started_for(dir, "")
    }

    /// How many times the stand-in shell in `dir` started asked for `name`.
    #[cfg(unix)]
    fn shells_started_for(dir: &std::path::Path, name: &str) -> usize {
        std::fs::read_to_string(dir.join("started"))
            .map_or(0, |s| s.lines().filter(|line| line.contains(name)).count())
    }

    /// A named pipe at `path`: opening it waits for the other end, so a test
    /// and a stand-in shell meet there with no sleep and no clock.
    #[cfg(unix)]
    fn pipe_at(path: &std::path::Path) {
        let made = std::process::Command::new("/usr/bin/mkfifo")
            .arg(path)
            .status()
            .expect("start mkfifo");
        assert!(made.success(), "mkfifo {}", path.display());
    }

    /// The shell lines that hold a start asked for `name` until the test lets it
    /// go: it opens `dir/ready` (the test's read returns once the shell is
    /// running), then waits on `dir/go`.
    #[cfg(unix)]
    fn held_for(dir: &std::path::Path, name: &str) -> String {
        pipe_at(&dir.join("ready"));
        pipe_at(&dir.join("go"));
        format!(
            "case \"$*\" in *{name}*) echo > '{ready}'; read _ < '{go}';; esac",
            ready = dir.join("ready").display(),
            go = dir.join("go").display()
        )
    }

    /// A board route whose provider names `key` and dials `base_url`.
    fn keyed_route(key: &str, base_url: &str) -> Cascade {
        cascade(&format!(
            "[models.{BOARD}]\nmodel = \"localcompat/embedder\"\nembedding_dim = 8\n{CAP}\n{TOK}\n\n[providers.localcompat]\nbase_url = \"{base_url}\"\nauth_mode = \"api_key\"\nkey_env_var = \"{key}\"\ntimeout_ms = 1000\nconnect_timeout_ms = 1000\n"
        ))
    }

    struct FakeTerminal {
        unavailable: Option<&'static str>,
        answers: Mutex<std::collections::VecDeque<TerminalAnswer>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl Terminal for FakeTerminal {
        fn no_terminal(&self) -> Option<&'static str> {
            self.unavailable
        }

        fn ask(&self, _: &EnvVarName) -> TerminalAnswer {
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.answers
                .lock()
                .expect("answers")
                .pop_front()
                .expect("unexpected terminal read")
        }
    }

    fn state_reader() -> KeyReader {
        let now = std::time::Instant::now();
        KeyReader {
            now: Arc::new(move || now),
            process_key: |_| None,
            launch: Box::new(|job| {
                job();
                Ok(())
            }),
            ..KeyReader::new()
        }
    }

    fn fake_terminal(
        keys: &KeyReader,
        unavailable: Option<&'static str>,
        answers: impl IntoIterator<Item = TerminalAnswer>,
    ) -> Arc<FakeTerminal> {
        let terminal = Arc::new(FakeTerminal {
            unavailable,
            answers: Mutex::new(answers.into_iter().collect()),
            calls: Default::default(),
        });
        assert!(keys.terminal.set(terminal.clone()).is_ok());
        terminal
    }

    fn key_name(name: &str) -> EnvVarName {
        EnvVarName::parse("test", name.to_owned()).expect("a variable name")
    }

    #[test]
    fn unset_api_key_variable_rejects_naming_only_the_variable() {
        // A name nothing sets, so the unset-variable path is the one reached.
        const ABSENT: &str = "CONTENT_RUNTIME_TEST_ABSENT_EMBED_KEY";
        assert!(std::env::var_os(ABSENT).is_none(), "{ABSENT} must be unset");
        let cascade = cascade(&format!(
            "[models.embed_content]\nmodel = \"openrouter/text-embedding-3-small\"\nembedding_dim = 8\n{CAP}\n{TOK}\n{FB}\n\n[providers.openrouter]\nbase_url = \"https://openrouter.ai/api/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"{ABSENT}\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n"
        ));
        let err =
            resolve_content_embedding_runtime(&cascade, &corpus_width(8, Provenance::Default))
                .expect_err("an unset key must not silently build an authless client");
        assert!(
            matches!(&err, ContentRuntimeError::ApiKeyEnvVarUnset { var, .. } if var == ABSENT),
            "{err:?}"
        );
        assert!(format!("{err:?}").contains(ABSENT), "{err:?}");
    }

    /// A RESOLVED secret never reaches an error surface: `PATH` stands in for a
    /// SET key variable, read before the corpus-width check, and the later
    /// width disagreement must carry neither its `Display` nor its `Debug` form.
    #[test]
    fn a_resolved_key_value_never_appears_in_an_error_display_or_debug() {
        let secret = std::env::var("PATH").expect("PATH is set in every test process");
        assert!(!secret.is_empty());
        let cascade = cascade(&format!(
            "[models.embed_content]\nmodel = \"openrouter/text-embedding-3-small\"\nembedding_dim = 8\n{CAP}\n{TOK}\n{FB}\n\n[providers.openrouter]\nbase_url = \"https://openrouter.ai/api/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"PATH\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n"
        ));
        let err =
            resolve_content_embedding_runtime(&cascade, &corpus_width(16, Provenance::Default))
                .expect_err("a width the corpus was not opened at is refused");
        assert!(
            matches!(err, ContentRuntimeError::DimensionMismatch { .. }),
            "the key resolved and a later step refused: {err:?}"
        );
        let rendered = format!("{} {err:?}", err.explain());
        assert!(rendered.contains("16"), "real cause: {rendered}");
        assert!(
            !rendered.contains(&secret),
            "a resolved key value must never survive into an error"
        );
    }

    /// No `models.embed_content` at all is a REJECT, proving no `Ok`/`None`
    /// vector-less path exists through this resolver.
    #[test]
    fn absent_embed_content_table_rejects_with_the_cascade_reason_kept() {
        let cascade = cascade(OLLAMA);
        let err =
            resolve_content_embedding_runtime(&cascade, &corpus_width(8, Provenance::Default))
                .expect_err("a missing declaration is invalid input, never a silent None");
        assert!(
            matches!(err, ContentRuntimeError::ProviderRouteUnresolved { .. }),
            "{err:?}"
        );
        assert!(err.source().is_some(), "typed cascade source dropped");
    }

    /// The guard deps are asserted at their own layer too; this locks that they
    /// still surface DISTINCTLY end-to-end through the composed resolver.
    #[test]
    fn absent_guard_declarations_surface_distinctly_through_the_resolver() {
        let reject = |extras: &str| {
            let cascade = cascade(&format!(
                "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\n{extras}\n\n{OLLAMA}"
            ));
            resolve_content_embedding_runtime(&cascade, &corpus_width(8, Provenance::Default))
                .expect_err("an absent guard declaration rejects")
        };
        let err = reject(&format!("{CAP}\n{FB}"));
        assert!(
            matches!(err, ContentRuntimeError::MissingTokenizer { .. }),
            "{err:?}"
        );
        let err = reject(&format!("{TOK}\n{FB}"));
        assert!(
            matches!(err, ContentRuntimeError::MissingMaxInputTokens { .. }),
            "{err:?}"
        );
        let err = reject(&format!("{CAP}\n{TOK}"));
        assert!(
            matches!(err, ContentRuntimeError::MissingFallbackPolicy),
            "{err:?}"
        );
    }

    /// Real `Cascade`/`Layer` + real `resolve_provider_model`, no network and no
    /// doubles: `entry_extras` are the DECLARED optional `models.embed_content`
    /// keys under test, so "absent" is genuine cascade absence, not a stubbed
    /// `None`. Every numeric here is a fixture DECLARATION, never a Hylla default.
    ///
    /// Returns the cascade too: the batch bounds resolve through it, so a test
    /// handing the resolver an entry alone could not observe the layer that
    /// actually supplied them.
    fn entry(entry_extras: &str) -> (Cascade, ModelEntry) {
        let toml = format!(
            r#"
[models.embed_content]
model = "ollama/nomic-embed-text"
embedding_dim = 8
{entry_extras}

[providers.ollama]
base_url = "http://127.0.0.1:11434/v1"
auth_mode = "none"
timeout_ms = 30000
connect_timeout_ms = 5000
"#
        );
        let cascade = cascade(&toml);
        let entry = resolve_provider_model(&cascade, EMBED_CONTENT_ALGO)
            .expect("fixture route resolves")
            .model;
        (cascade, entry)
    }

    #[test]
    fn complete_entry_yields_declared_cap_zero_margin_and_a_live_counter() {
        let (cascade, entry) = entry(&format!("{CAP}\n{TOK}\n{FB}"));
        let (guard, counter, fallback) =
            resolve_embedding_guard_deps(&cascade, &entry).expect("complete declaration resolves");
        assert_eq!(guard.max_input_tokens, 8192);
        // `margin` undeclared ⇒ 0: honest no-buffer, hard cap still enforced.
        assert_eq!(guard.margin, 0);
        assert_eq!(guard.effective_cap(), 8192);
        assert_eq!(counter.count("hello world"), 2);
        assert_eq!(fallback, hylla_llm::FallbackPolicy::Split);
    }

    /// The declaration arm of the two-case discriminating set: both bounds are
    /// declared at the model leaf, at values matching NEITHER the shipped
    /// definition nor each other, so a literal in either field fails here.
    #[test]
    fn both_batch_bounds_come_from_the_model_declaration() {
        let (cascade, entry) = entry(&format!(
            "{CAP}\n{TOK}\n{FB}\nmax_batch_tokens = 4096\nmax_batch_items = 7\nmax_batch_bytes = 5003"
        ));
        let (guard, _, _) = resolve_embedding_guard_deps(&cascade, &entry)
            .expect("a declared batch bound resolves");
        assert_eq!(guard.batch.max_batch_tokens.get(), 4096);
        assert_eq!(guard.batch.max_batch_items.map(NonZeroUsize::get), Some(7));
        assert_eq!(
            guard.batch.max_batch_bytes.map(NonZeroUsize::get),
            Some(5003)
        );
    }

    /// The definition arm: no per-model bound, and the shipped asset EDITED away
    /// from its own numbers — so a field hardcoded to either the declaration
    /// values above or the asset's shipped values fails one of the two cases.
    #[test]
    fn absent_batch_declaration_resolves_through_the_edited_definition() {
        assert_hermetic_env_unset();
        let edited = EMBED_BATCH_DEFAULTS_TOML
            .replace("max_batch_tokens = 300000", "max_batch_tokens = 111")
            .replace("max_batch_items = 2048", "max_batch_items = 9")
            .replace("max_batch_bytes = 1200000", "max_batch_bytes = 13");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(&edited).expect("valid definition toml"));
        cascade.push(
            Layer::defaults(&format!(
                "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\n{CAP}\n{TOK}\n{FB}\n\n{OLLAMA}"
            ))
            .expect("valid fixture toml"),
        );
        let entry = resolve_provider_model(&cascade, EMBED_CONTENT_ALGO)
            .expect("fixture route resolves")
            .model;
        assert!(entry.max_batch_tokens.is_none(), "no declared token budget");

        let (guard, _, _) = resolve_embedding_guard_deps(&cascade, &entry)
            .expect("the shipped definition answers an absent declaration");
        assert_eq!(guard.batch.max_batch_tokens.get(), 111);
        assert_eq!(guard.batch.max_batch_items.map(NonZeroUsize::get), Some(9));
        assert_eq!(guard.batch.max_batch_bytes.map(NonZeroUsize::get), Some(13));
    }

    /// Neither layer present is LOUD: an unbounded request is never the answer,
    /// and no compiled number stands in for the definition.
    #[test]
    fn neither_declaration_nor_definition_rejects_rather_than_batching_unbounded() {
        assert_hermetic_env_unset();
        let mut cascade = Cascade::new();
        cascade.push(
            Layer::defaults(&format!(
                "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\n{CAP}\n{TOK}\n{FB}\n\n{OLLAMA}"
            ))
            .expect("valid fixture toml"),
        );
        let entry = resolve_provider_model(&cascade, EMBED_CONTENT_ALGO)
            .expect("fixture route resolves")
            .model;
        let err = resolve_embedding_guard_deps(&cascade, &entry)
            .expect_err("an unresolvable batch bound is a reject");
        assert!(
            matches!(&err, ContentRuntimeError::BatchBoundsUnresolved { source, .. }
                if matches!(source.as_ref(), ConfigError::MissingKey(key)
                    if key == "embeddings.batch.max_batch_tokens")),
            "{err:?}"
        );
        assert!(
            !matches!(err, ContentRuntimeError::ProviderRouteUnresolved { .. }),
            "an absent batch bound collapsed into the route variant: {err:?}"
        );
    }

    #[test]
    fn absent_tokenizer_rejects() {
        let (cascade, entry) = entry(&format!("{CAP}\n{FB}"));
        let err =
            resolve_embedding_guard_deps(&cascade, &entry).expect_err("no tokenizer declared");
        assert!(
            matches!(err, ContentRuntimeError::MissingTokenizer { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn absent_fallback_policy_rejects() {
        let (cascade, entry) = entry(&format!("{CAP}\n{TOK}"));
        let err = resolve_embedding_guard_deps(&cascade, &entry).expect_err("no fallback declared");
        assert!(
            matches!(err, ContentRuntimeError::MissingFallbackPolicy),
            "{err:?}"
        );
    }

    /// Locks the `map_err`: `require_max_input_tokens` returns `ConfigError`,
    /// which `ProviderRouteUnresolved` accepts via `#[from]`, so a bare `?` would
    /// mislabel a missing cap as a route failure. Both arms asserted.
    #[test]
    fn absent_cap_rejects_as_missing_cap_never_as_a_route_failure() {
        let (cascade, entry) = entry(&format!("{TOK}\n{FB}"));
        let err = resolve_embedding_guard_deps(&cascade, &entry).expect_err("no cap declared");
        assert!(
            matches!(err, ContentRuntimeError::MissingMaxInputTokens { .. }),
            "{err:?}"
        );
        assert!(
            !matches!(err, ContentRuntimeError::ProviderRouteUnresolved { .. }),
            "missing cap collapsed into the route variant: {err:?}"
        );
    }

    #[test]
    fn unwired_tokenizer_rejects_naming_the_declared_id() {
        let (cascade, entry) = entry(&format!("{CAP}\ntokenizer = \"not-a-tokenizer\"\n{FB}"));
        let err = resolve_embedding_guard_deps(&cascade, &entry).expect_err("tokenizer not wired");
        assert!(
            matches!(&err, ContentRuntimeError::TokenizerUnresolved { tokenizer, .. } if tokenizer == "not-a-tokenizer"),
            "{err:?}"
        );
        assert!(err.to_string().contains("not-a-tokenizer"), "{err}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    #[test]
    fn embedder_build_failed_names_the_stage_and_keeps_the_typed_source() {
        let err = ContentRuntimeError::EmbedderBuildFailed {
            algo: EMBED_CONTENT_ALGO.to_owned(),
            source: LlmError::Transport("bounded client build failed".to_owned()),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("models.embed_content"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    #[test]
    fn unset_api_key_display_names_the_variable_never_a_value() {
        let err = ContentRuntimeError::ApiKeyEnvVarUnset {
            algo: EMBED_CONTENT_ALGO.to_owned(),
            var: "OPENROUTER_API_KEY".to_string(),
            looked_in: LOOKED_IN_THIS_PROCESS,
        };
        let rendered = err.to_string();
        assert!(rendered.contains("OPENROUTER_API_KEY"), "{rendered}");
    }

    /// The key-resolution variant is the ONLY place a secret could leak; lock
    /// the shape so a later `value`/source field cannot smuggle one into `{:?}`.
    #[test]
    fn key_resolution_debug_never_carries_the_secret_value() {
        let secret = "sk-fake-0123456789abcdef";
        let err = ContentRuntimeError::ApiKeyEnvVarUnset {
            algo: EMBED_CONTENT_ALGO.to_owned(),
            var: "OPENROUTER_API_KEY".to_string(),
            looked_in: LOOKED_IN_THIS_PROCESS,
        };
        let debug = format!("{err:?}");
        assert!(!debug.contains(secret), "{debug}");
        assert!(debug.contains("OPENROUTER_API_KEY"), "{debug}");
    }

    #[test]
    fn dimension_mismatch_displays_both_widths_and_both_provenances() {
        let err = ContentRuntimeError::DimensionMismatch {
            entry_dim: NonZeroU32::new(1536).expect("nonzero"),
            entry_provenance: Provenance::Settings("models.embed_content".to_string()),
            corpus_dim: NonZeroU32::new(384).expect("nonzero"),
            corpus_provenance: Provenance::Env("HYLLA_MODELS__EMBED_CONTENT".to_string()),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("1536"), "{rendered}");
        assert!(
            rendered.contains("settings:models.embed_content"),
            "{rendered}"
        );
        assert!(rendered.contains("384"), "{rendered}");
        assert!(
            rendered.contains("env:HYLLA_MODELS__EMBED_CONTENT"),
            "{rendered}"
        );
    }

    #[test]
    fn provider_route_displays_the_key_and_keeps_the_typed_source() {
        let err = ContentRuntimeError::ProviderRouteUnresolved {
            algo: EMBED_CONTENT_ALGO.to_owned(),
            source: Box::new(ConfigError::SecretEnvVarUnset {
                var: "OPENROUTER_API_KEY".to_string(),
            }),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("models.embed_content"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    #[test]
    fn tokenizer_unresolved_displays_the_declared_tokenizer_name() {
        let err = ContentRuntimeError::TokenizerUnresolved {
            algo: EMBED_CONTENT_ALGO.to_owned(),
            tokenizer: "not-a-tokenizer".to_string(),
            source: LlmError::UnknownTokenizer {
                name: "not-a-tokenizer".to_string(),
            },
        };
        let rendered = err.to_string();
        assert!(rendered.contains("not-a-tokenizer"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    #[test]
    fn token_count_overflow_displays_the_offending_key() {
        let err = ContentRuntimeError::TokenCountOverflow {
            key: "models.embed_content.max_input_tokens".to_string(),
            value: u64::MAX,
        };
        let rendered = err.to_string();
        assert!(
            rendered.contains("models.embed_content.max_input_tokens"),
            "{rendered}"
        );
    }

    #[test]
    fn fallback_policy_unmapped_displays_the_declared_token() {
        let err = ContentRuntimeError::FallbackPolicyUnmapped {
            token: "resummarize".to_string(),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("resummarize"), "{rendered}");
    }

    #[test]
    fn runtime_invalid_displays_the_stage_and_keeps_the_typed_source() {
        let err = ContentRuntimeError::RuntimeInvalid(EmbeddingRuntimeError::BlankModel);
        let rendered = err.to_string();
        assert!(rendered.contains("content embedding runtime"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    /// A model id other than `embed_content`, so a key hardcoded to the
    /// content model in any message fails here.
    const BOARD: &str = "embed_board";

    fn board_route(extras: &str) -> Cascade {
        cascade(&format!(
            "[models.{BOARD}]\nmodel = \"ollama/nomic-embed-text\"\n{extras}\n\n{OLLAMA}"
        ))
    }

    /// Every refusal the shared route raises for a model names THAT model's
    /// keys, so a board refusal never sends the operator to edit
    /// `models.embed_content`.
    #[test]
    fn the_shared_route_names_the_declared_model_in_every_refusal() {
        let refusal = |extras: &str| {
            resolve_declared_embedder(&board_route(extras), BOARD)
                .err()
                .expect("an incomplete declaration is refused")
        };
        let cases = [
            ("", format!("models.{BOARD}.embedding_dim")),
            (
                &format!("embedding_dim = 8\n{CAP}") as &str,
                format!("models.{BOARD}.tokenizer"),
            ),
            (
                &format!("embedding_dim = 8\n{TOK}"),
                format!("models.{BOARD}.max_input_tokens"),
            ),
            (
                &format!("embedding_dim = 8\n{CAP}\ntokenizer = \"not-a-tokenizer\""),
                format!("models.{BOARD}.tokenizer"),
            ),
        ];
        for (extras, key) in cases {
            let text = refusal(extras).explain();
            assert!(text.contains(&key), "{extras:?}: {text}");
            assert!(!text.contains("embed_content"), "{extras:?}: {text}");
        }
        let unrouted = resolve_declared_embedder(&cascade(OLLAMA), BOARD)
            .err()
            .expect("no models.embed_board at all");
        assert!(
            matches!(&unrouted, ContentRuntimeError::ProviderRouteUnresolved { algo, .. } if algo == BOARD),
            "{unrouted:?}"
        );
        assert!(unrouted.explain().contains(BOARD), "{}", unrouted.explain());
    }

    /// The batch keys a board refusal names are the board model's.
    #[test]
    fn a_board_batch_bound_refusal_names_the_board_keys() {
        assert_hermetic_env_unset();
        let mut bare = Cascade::new();
        bare.push(
            Layer::defaults(&format!(
                "[models.{BOARD}]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\n{CAP}\n{TOK}\n\n{OLLAMA}"
            ))
            .expect("valid fixture toml"),
        );
        let err = resolve_declared_embedder(&bare, BOARD)
            .err()
            .expect("no batch bound anywhere");
        assert!(
            matches!(&err, ContentRuntimeError::BatchBoundsUnresolved { algo, .. } if algo == BOARD),
            "{err:?}"
        );
        assert!(err.to_string().contains(BOARD), "{err}");
    }

    /// A board model declares no over-cap policy: an over-cap card text is a
    /// typed per-item outcome there, so the shared route must not demand one.
    #[test]
    fn the_shared_route_resolves_without_a_fallback_policy() {
        let declared = resolve_declared_embedder(
            &board_route(&format!("embedding_dim = 8\n{CAP}\n{TOK}")),
            BOARD,
        )
        .unwrap_or_else(|e| panic!("{}", e.explain()));
        assert_eq!(declared.dim.value.get(), 8);
        assert_eq!(declared.wire_model, "nomic-embed-text");
        assert_eq!(declared.embedder.as_arc().model_id(), "nomic-embed-text");
        assert_eq!(declared.guard.max_input_tokens, 8192);
    }

    /// An unset key variable is named, with the model whose provider declares
    /// it, and with where it was looked for: a reader no host turned on looked
    /// in this process's environment alone, so the refusal sends nobody to a
    /// terminal's startup file.
    #[test]
    fn an_unset_key_names_the_variable_and_the_model() {
        const ABSENT: &str = "CONTENT_RUNTIME_TEST_ABSENT_BOARD_KEY";
        assert!(std::env::var_os(ABSENT).is_none(), "{ABSENT} must be unset");
        let err = resolve_declared_embedder(&keyed_route(ABSENT, "http://127.0.0.1:1/v1"), BOARD)
            .err()
            .expect("the key is unset");
        assert!(
            matches!(&err, ContentRuntimeError::ApiKeyEnvVarUnset { algo, var, looked_in }
                if algo == BOARD && var == ABSENT && *looked_in == LOOKED_IN_THIS_PROCESS),
            "{err:?}"
        );
        let shown = err.to_string();
        assert!(!shown.contains("terminal"), "{shown}");
    }

    /// Without host opt-in, the reader refuses by this process's environment alone.
    #[test]
    fn a_reader_no_host_turned_on_starts_no_shell() {
        const ABSENT: &str = "CONTENT_RUNTIME_TEST_NO_HOST_KEY";
        let keys = Arc::new(state_reader());
        let got = resolve_declared_embedder_observing(
            &keyed_route(ABSENT, "http://127.0.0.1:1/v1"),
            BOARD,
            None,
            &keys,
        );
        assert!(
            matches!(&got, Err(ContentRuntimeError::ApiKeyEnvVarUnset { looked_in, .. })
                if *looked_in == LOOKED_IN_THIS_PROCESS),
            "{:?}",
            got.err()
        );
    }

    /// A host that knows no terminal refuses at once and starts nothing.
    #[test]
    fn a_host_that_knows_no_terminal_refuses_at_once() {
        const ABSENT: &str = "CONTENT_RUNTIME_TEST_NO_SHELL_KEY";
        let keys = Arc::new(state_reader());
        fake_terminal(&keys, Some("no login shell is known"), []);
        let got = resolve_declared_embedder_observing(
            &keyed_route(ABSENT, "http://127.0.0.1:1/v1"),
            BOARD,
            None,
            &keys,
        );
        assert!(
            matches!(&got, Err(ContentRuntimeError::ApiKeyEnvVarUnset { looked_in, .. })
                if looked_in.contains("no login shell is known")),
            "{:?}",
            got.err()
        );
    }

    /// A key this process lacks is read from a new terminal once a host turned
    /// that on, as the developer ruled until Valv holds the key (card
    /// 82aac4a9-1203-46f7-8272-88dd3d0837ad). A key in neither place, or blank
    /// there, is refused by name, saying a terminal was read, and no value
    /// either place held reaches the refusal.
    #[cfg(unix)]
    #[test]
    fn a_key_this_process_lacks_is_read_from_a_new_terminal() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_TERMINAL_KEY";
        const OTHER: &str = "CONTENT_RUNTIME_TEST_OTHER_KEY";
        const SECRET: &str = "sk-fake-from-the-terminal-0123456789";
        assert!(std::env::var_os(KEY).is_none(), "{KEY} must be unset");
        let declared = keyed_route(KEY, "http://127.0.0.1:1/v1");
        let cases = [
            ("the terminal exports it", &[(KEY, SECRET)][..], true),
            (
                "the terminal exports another key",
                &[(OTHER, SECRET)],
                false,
            ),
            (
                "the terminal holds it blank",
                &[(KEY, "  "), (OTHER, SECRET)],
                false,
            ),
        ];
        for (case, exports, builds) in cases {
            let dir = tempfile::tempdir().expect("tempdir");
            let keys = terminal_exporting(dir.path(), exports);
            let asked = keys.ask(&key_name(KEY));
            assert_eq!(asked.is_ok(), builds, "{case}");
            let got = resolve_declared_embedder_observing(&declared, BOARD, None, &keys);
            match got {
                Ok(_) => assert!(builds, "{case}: built with no key"),
                Err(err) => {
                    assert!(!builds, "{case}: {}", err.explain());
                    assert!(
                        matches!(&err, ContentRuntimeError::ApiKeyEnvVarUnset { algo, var, .. } if algo == BOARD && var == KEY),
                        "{case}: {err:?}"
                    );
                    for shown in [err.to_string(), format!("{err:?}"), err.explain()] {
                        assert!(!shown.contains(SECRET), "{case}: {shown}");
                        assert!(shown.contains("a new terminal"), "{case}: {shown}");
                    }
                }
            }
            assert_eq!(shells_started(dir.path()), 1, "{case}");
        }
    }

    /// A route resolved at a host's start returns before the terminal answers:
    /// the read runs on a thread of its own, and the client reads the key at its
    /// first request, then sends it.
    #[cfg(unix)]
    #[test]
    fn a_start_up_resolve_returns_before_the_terminal_answers() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_SLOW_KEY";
        const SECRET: &str = "sk-fake-slow-terminal-0123456789";
        assert!(std::env::var_os(KEY).is_none(), "{KEY} must be unset");
        let dir = tempfile::tempdir().expect("tempdir");
        let keys = Arc::new(KeyReader::new());
        fixture_terminal(
            &keys,
            stand_in_shell(dir.path(), &held_for(dir.path(), KEY), &[(KEY, SECRET)]),
        );
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            br#"{"object":"list","data":[{"object":"embedding","embedding":[0,0,0,0,0,0,0,1]}]}"#
                .to_vec(),
        );

        let declared =
            resolve_declared_embedder_observing(&keyed_route(KEY, &base_url), BOARD, None, &keys)
                .expect("the route resolves while the terminal is still to answer");

        // Only now is the shell let go: the resolve above did not wait for it.
        std::fs::read(dir.path().join("ready")).expect("the shell is running");
        assert_eq!(
            keys.known(&key_name(KEY)),
            None,
            "the terminal has not answered"
        );
        std::fs::write(dir.path().join("go"), b"\n").expect("let the shell answer");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime
            .block_on(declared.embedder.as_arc().embed(&["a"]))
            .expect("the first request reads the key and sends it");
        let log = seen.lock().expect("fixture log");
        assert_eq!(
            log[0].header_values("authorization"),
            [format!("Bearer {SECRET}").as_str()]
        );
        assert_eq!(shells_started_for(dir.path(), KEY), 1);
    }

    /// A key this process's environment holds is read as it is, spaces and
    /// all, and no terminal is asked: a server a host starts with the key in
    /// its environment starts no shell.
    #[test]
    fn a_key_the_environment_holds_asks_no_terminal_and_keeps_its_value() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_SPACED_KEY";
        const HELD: &str = "  sk-fake-spaced-0123456789  ";
        let keys = Arc::new(KeyReader {
            process_key: |name| (name.as_str() == KEY).then(|| HELD.to_owned()),
            ..state_reader()
        });
        let terminal = fake_terminal(&keys, None, []);
        let name = key_name(KEY);
        let read = (keys.ask(&name), keys.known(&name));
        let resolved = resolve_declared_embedder_observing(
            &keyed_route(KEY, "http://127.0.0.1:1/v1"),
            BOARD,
            None,
            &keys,
        )
        .is_ok();
        assert!(read == (Ok(HELD.to_owned()), Some(HELD.to_owned())));
        assert!(resolved);
        assert_eq!(terminal.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn an_unread_terminal_refuses_the_next_embedder_resolve() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_UNREAD_RESOLVE_KEY";
        let keys = Arc::new(state_reader());
        fake_terminal(
            &keys,
            None,
            [TerminalAnswer::Unread {
                looked_in: "unread",
            }],
        );
        let reason = keys.ask(&key_name(KEY)).expect_err("unread terminal");
        let declared = keyed_route(KEY, "http://127.0.0.1:1/v1");
        for _ in 0..2 {
            let got = resolve_declared_embedder_observing(&declared, BOARD, None, &keys);
            assert!(
                matches!(got, Err(ContentRuntimeError::ApiKeyEnvVarUnset { looked_in, .. }) if looked_in == reason)
            );
        }
    }

    #[tokio::test]
    async fn key_round_regression_recovers_without_waiting_for_retry() {
        use futures::FutureExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        const KEY: &str = "CONTENT_RUNTIME_TEST_ROUNDS";
        for (first, expected) in [
            (
                TerminalAnswer::Absent {
                    looked_in: "missing",
                },
                "missing",
            ),
            (
                TerminalAnswer::Unread {
                    looked_in: "unread",
                },
                "unread",
            ),
        ] {
            let seconds = Arc::new(AtomicU64::new(0));
            let base = std::time::Instant::now();
            let clock = Arc::clone(&seconds);
            let (send, jobs) = std::sync::mpsc::channel::<KeyJob>();
            let keys = Arc::new(KeyReader {
                now: Arc::new(move || base + Duration::from_secs(clock.load(Ordering::SeqCst))),
                launch: Box::new(move |job| {
                    send.send(job).expect("job queue");
                    Ok(())
                }),
                ..state_reader()
            });
            fake_terminal(
                &keys,
                None,
                [first, TerminalAnswer::Value("fixture".into())],
            );
            let declared = keyed_route(KEY, "http://127.0.0.1:1/v1");
            let route = resolve_declared_embedder_observing(&declared, BOARD, None, &keys)
                .expect("startup does not wait");
            let later = route.pending_key.expect("key read");
            let job = jobs.try_recv().expect("first read dispatched");
            let child = keys
                .for_child(&key_name(KEY))
                .expect("child joins first read");
            let mut child = Box::pin(child.wait(&keys));
            assert!(child.as_mut().now_or_never().is_none());
            assert!(later.value().now_or_never().is_none());
            assert!(later.value().now_or_never().is_none());
            assert!(jobs.try_recv().is_err());
            seconds.store(13, Ordering::SeqCst);
            job();
            assert!(child.await == Err(expected));
            let reason = later.value().await.expect_err("first refusal").explain();
            assert!(reason.ends_with(expected));
            seconds.store(42, Ordering::SeqCst);
            assert_eq!(later.value().await.unwrap_err().explain(), reason);
            assert!(jobs.try_recv().is_err());
            seconds.store(43, Ordering::SeqCst);
            let pending = PendingContentKey(Arc::clone(&later));
            assert_eq!(pending.observe_first().await.unwrap_err().explain(), reason);
            assert!(keys.known(&key_name(KEY)).is_none());
            assert!(jobs.try_recv().is_err());
            for _ in 0..2 {
                assert_eq!(
                    later
                        .value()
                        .now_or_never()
                        .expect("retry never waits")
                        .unwrap_err()
                        .explain(),
                    reason
                );
            }
            assert!(matches!(
                keys.for_child(&key_name(KEY)),
                Some(Lookup::Answer(Err(_)))
            ));
            jobs.try_recv().expect("retry dispatched")();
            assert!(jobs.try_recv().is_err());
            assert_eq!(later.value().await.expect("recovered"), "fixture");
            pending
                .clone()
                .ready()
                .await
                .expect("current key available");
            assert_eq!(pending.observe_first().await.unwrap_err().explain(), reason);
        }
    }

    #[tokio::test]
    async fn key_round_regression_late_success_recovers_before_retry() {
        let clock = Arc::new(Mutex::new(std::time::Instant::now()));
        let now = Arc::clone(&clock);
        let (send, jobs) = std::sync::mpsc::channel::<KeyJob>();
        let keys = Arc::new(KeyReader {
            now: Arc::new(move || *now.lock().expect("clock")),
            launch: Box::new(move |job| {
                send.send(job).expect("job queue");
                Ok(())
            }),
            ..state_reader()
        });
        const KEY: &str = "CONTENT_RUNTIME_TEST_LATE_SUCCESS";
        fake_terminal(&keys, None, [TerminalAnswer::Value("late".into())]);
        let route = resolve_declared_embedder_observing(
            &keyed_route(KEY, "http://127.0.0.1:1/v1"),
            BOARD,
            None,
            &keys,
        )
        .expect("startup route");
        let pending = PendingContentKey(route.pending_key.expect("key read"));
        *clock.lock().expect("clock") += FIRST_WAIT;
        pending.ready().await.expect_err("first wait expired");
        jobs.try_recv().expect("held read")();
        pending.ready().await.expect("late key is usable now");
        assert_eq!(keys.ask(&key_name(KEY)).as_deref(), Ok("late"));
    }

    #[tokio::test]
    async fn key_round_regression_late_first_worker_cannot_replace_retry() {
        let clock = Arc::new(Mutex::new(std::time::Instant::now()));
        let now = Arc::clone(&clock);
        let (send, jobs) = std::sync::mpsc::channel::<KeyJob>();
        let keys = KeyReader {
            now: Arc::new(move || *now.lock().expect("clock")),
            launch: Box::new(move |job| {
                send.send(job).expect("job queue");
                Ok(())
            }),
            ..state_reader()
        };
        let name = key_name("CONTENT_RUNTIME_TEST_STALE_ROUND");
        fake_terminal(&keys, None, [TerminalAnswer::Value("late".into())]);
        let first = keys.lookup(&name, true);
        let late = jobs.try_recv().expect("first read dispatched");
        *clock.lock().expect("clock") += FIRST_WAIT;
        assert_eq!(first.wait(&keys).await, Err(LOOKED_IN_WORKER_TIMED_OUT));
        *clock.lock().expect("clock") += TERMINAL_KEY_RETRY_AFTER;
        assert_eq!(keys.ask(&name), Err(LOOKED_IN_WORKER_TIMED_OUT));
        let retry = jobs.try_recv().expect("retry dispatched");
        drop(retry);
        late();
        assert_eq!(keys.ask(&name), Err(LOOKED_IN_WORKER_FAILED));
    }

    #[tokio::test]
    async fn key_round_regression_lost_worker_refuses() {
        for mode in ["spawn", "drop", "panic"] {
            let keys = Arc::new(KeyReader {
                launch: Box::new(move |job| match mode {
                    "spawn" => Err(std::io::Error::other("fixture")),
                    "drop" => {
                        drop(job);
                        Ok(())
                    }
                    _ => panic!("fixture launch panic"),
                }),
                ..state_reader()
            });
            let terminal = fake_terminal(&keys, None, []);
            let route = resolve_declared_embedder_observing(
                &keyed_route("CONTENT_RUNTIME_TEST_WORKER", "http://127.0.0.1:1/v1"),
                BOARD,
                None,
                &keys,
            )
            .expect("startup route");
            let err = route
                .pending_key
                .expect("key read")
                .value()
                .await
                .expect_err("worker failed");
            assert_eq!(err.kind(), "api-key-env-var-unset");
            assert!(err.explain().contains("worker"), "{mode}: {err}");
            assert_eq!(terminal.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        }
    }

    /// Repeated reads before the retry interval use the same answer.
    #[test]
    fn repeated_reads_keep_the_terminal_answer_before_expiry() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_KEPT_KEY";
        for (case, answer, expected) in [
            (
                "present",
                TerminalAnswer::Value("fixture".into()),
                Ok("fixture"),
            ),
            (
                "absent",
                TerminalAnswer::Absent {
                    looked_in: "missing",
                },
                Err("missing"),
            ),
            (
                "unread",
                TerminalAnswer::Unread {
                    looked_in: "unread",
                },
                Err("unread"),
            ),
        ] {
            let keys = state_reader();
            let terminal = fake_terminal(&keys, None, [answer]);
            for read in 1..=3 {
                assert!(
                    keys.ask(&key_name(KEY))
                        .as_deref()
                        .map_err(|reason| *reason)
                        == expected,
                    "{case}, read {read}"
                );
            }
            assert_eq!(
                terminal.calls.load(std::sync::atomic::Ordering::Relaxed),
                1,
                "{case}"
            );
        }
    }

    /// Hold just one name on the reader's own thread. A second name must
    /// be able to answer while the first is still in flight.
    #[cfg(unix)]
    struct HeldTerminal {
        held: (&'static str, &'static str),
        quick: Option<(&'static str, &'static str)>,
        started: std::sync::mpsc::Sender<()>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
        calls: std::sync::atomic::AtomicUsize,
        caller: std::thread::ThreadId,
    }

    #[cfg(unix)]
    impl Terminal for HeldTerminal {
        fn no_terminal(&self) -> Option<&'static str> {
            None
        }

        fn ask(&self, name: &EnvVarName) -> TerminalAnswer {
            if let Some((quick, value)) = self.quick
                && name.as_str() == quick
            {
                return TerminalAnswer::Value(value.into());
            }
            assert_eq!(name.as_str(), self.held.0);
            assert_ne!(std::thread::current().id(), self.caller, "read ran inline");
            self.calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.started.send(()).expect("announce read");
            self.release
                .lock()
                .expect("gate")
                .recv()
                .expect("release read");
            TerminalAnswer::Value(self.held.1.into())
        }
    }

    #[cfg(unix)]
    fn hold_terminal(
        keys: &KeyReader,
        held: (&'static str, &'static str),
        quick: Option<(&'static str, &'static str)>,
    ) -> (
        Arc<HeldTerminal>,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (started, ready) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let terminal = Arc::new(HeldTerminal {
            held,
            quick,
            started,
            release: Mutex::new(wait),
            calls: Default::default(),
            caller: std::thread::current().id(),
        });
        assert!(keys.terminal.set(terminal.clone()).is_ok());
        (terminal, ready, release)
    }

    /// Two reads of one name start one shell, and a read of another name is
    /// not held by it: no lock is held across a terminal read.
    #[cfg(unix)]
    #[test]
    fn one_name_starts_one_shell_and_never_holds_another_name() {
        const SLOW: &str = "CONTENT_RUNTIME_TEST_HELD_KEY";
        const QUICK: &str = "CONTENT_RUNTIME_TEST_QUICK_KEY";
        let keys = Arc::new(KeyReader::new());
        let (terminal, ready, release) = hold_terminal(
            &keys,
            (SLOW, "sk-fake-held"),
            Some((QUICK, "sk-fake-quick")),
        );
        let read_slow = || {
            let keys = Arc::clone(&keys);
            std::thread::spawn(move || keys.ask(&key_name(SLOW)))
        };

        let first = read_slow();
        ready.recv().expect("the held shell is running");
        let second = read_slow();
        let quick = keys.ask(&key_name(QUICK));
        release.send(()).expect("let the held shell answer");

        assert_eq!(quick, Ok("sk-fake-quick".to_owned()));
        for read in [first, second] {
            assert_eq!(read.join().expect("a read"), Ok("sk-fake-held".to_owned()));
        }
        assert_eq!(terminal.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    /// A key a terminal gave is known at once to a server the host starts,
    /// with no second shell; before the terminal answered, nothing is known and
    /// nothing is started.
    #[test]
    fn a_key_the_terminal_gave_is_known_without_a_second_shell() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_CHILD_KEY";
        const SECRET: &str = "sk-fake-for-a-child";
        let keys = state_reader();
        fake_terminal(&keys, None, [TerminalAnswer::Value(SECRET.into())]);
        let name = key_name(KEY);

        assert!(keys.known(&name).is_none());
        keys.ask(&name).expect("the terminal exports it");
        assert!(keys.known(&name).as_deref() == Some(SECRET));
    }

    /// The stopgap shows: a key read from a terminal is logged once, by its
    /// variable's name and the ruling's card, never by its value.
    #[cfg(unix)]
    #[test]
    fn a_key_read_from_a_terminal_is_logged_by_name_never_by_value() {
        const KEY: &str = "CONTENT_RUNTIME_TEST_LOGGED_KEY";
        const SECRET: &str = "sk-fake-logged-0123456789";
        assert!(std::env::var_os(KEY).is_none(), "{KEY} must be unset");
        let keys = KeyReader::new();
        fake_terminal(&keys, None, [TerminalAnswer::Value(SECRET.into())]);
        let lines = Arc::new(Mutex::new(Vec::new()));

        tracing::subscriber::with_default(Lines(Arc::clone(&lines)), || {
            for _ in 0..2 {
                keys.ask(&key_name(KEY)).expect("the terminal exports it");
            }
        });

        let lines = lines.lock().expect("lines");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains(KEY) && lines[0].contains(STOPGAP_CARD),
            "{lines:?}"
        );
        assert!(!lines[0].contains(SECRET), "{lines:?}");
    }

    /// Every event's fields, one line per event.
    struct Lines(Arc<Mutex<Vec<String>>>);

    impl tracing::Subscriber for Lines {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Text(String);
            impl tracing::field::Visit for Text {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.0.push_str(&format!("{}={value:?} ", field.name()));
                }
            }
            let mut text = Text(String::new());
            event.record(&mut text);
            self.0.lock().expect("lines").push(text.0);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// An async caller's ask runs the login shell on a blocking thread, so a
    /// slow startup file never holds the runtime's worker; the route resolved
    /// after it reads that answer and starts no second shell.
    #[cfg(unix)]
    #[test]
    fn an_async_ask_leaves_the_runtime_worker_free() {
        use std::future::Future;
        use std::task::Poll;

        const KEY: &str = "CONTENT_RUNTIME_TEST_OFF_RUNTIME_KEY";
        const SECRET: &str = "sk-fake-off-runtime-0123456789";
        assert!(std::env::var_os(KEY).is_none(), "{KEY} must be unset");
        let declared = keyed_route(KEY, "http://127.0.0.1:1/v1");
        let keys = Arc::new(KeyReader::new());
        let (terminal, _ready, release) = hold_terminal(&keys, (KEY, SECRET), None);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            let mut ask = std::pin::pin!(ask_off_runtime(Arc::clone(&keys), &declared, BOARD));
            let first = std::future::poll_fn(|cx| Poll::Ready(ask.as_mut().poll(cx))).await;
            assert!(first.is_pending(), "the shell ran on the runtime's worker");
            release.send(()).expect("let the reader answer");
            ask.await;
        });
        assert_eq!(terminal.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(keys.known(&key_name(KEY)), Some(SECRET.to_owned()));
        resolve_declared_embedder_observing(&declared, BOARD, None, &keys)
            .expect("the key the ask read");
        assert_eq!(terminal.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    /// `explain` carries the cause a one-line surface would otherwise drop:
    /// the route stage alone does not say which key is missing.
    #[test]
    fn explain_carries_every_cause_in_the_chain() {
        let err = resolve_content_embedding_runtime(
            &cascade(OLLAMA),
            &corpus_width(8, Provenance::Default),
        )
        .expect_err("no models.embed_content");
        let cause = err.source().expect("typed cause").to_string();
        assert!(!err.to_string().contains(&cause), "precondition: {err}");
        let text = err.explain();
        assert!(text.starts_with(&err.to_string()), "{text}");
        assert!(text.contains(&cause), "{text}");
    }

    /// A width that does not parse keeps the key in its one-line explanation,
    /// though the parser's own message spans lines.
    #[test]
    fn a_width_that_does_not_parse_explains_on_one_line_naming_the_key() {
        let source = hylla_config::models::resolve_optional_embedding_dim(
            &cascade("[models.embed_content]\nmodel = \"ollama/x\"\nembedding_dim = \"wide\"\n"),
            EMBED_CONTENT_ALGO,
        )
        .expect_err("a width that is not a number");
        let err = ContentRuntimeError::CorpusWidthInvalid {
            source: Box::new(source),
        };
        let text = err.explain();
        assert!(!text.contains('\n'), "{text:?}");
        assert!(
            text.contains("models.embed_content.embedding_dim"),
            "{text}"
        );
    }

    /// The three reasons a corpus opens without vectors each carry their own
    /// name, so a client tells "nothing declared" from "declared but broken"
    /// from "declared at a width the corpus cannot take" without reading the
    /// sentence; the disagreement names both widths and the declaring layer.
    #[test]
    fn each_corpus_width_reason_names_itself() {
        let source = hylla_config::models::resolve_optional_embedding_dim(
            &cascade("[models.embed_content]\nmodel = \"ollama/x\"\nembedding_dim = \"wide\"\n"),
            EMBED_CONTENT_ALGO,
        )
        .expect_err("a width that is not a number");
        let disagrees = ContentRuntimeError::CorpusWidthDisagrees {
            existing: 8,
            declared: NonZeroU32::new(16).expect("non-zero"),
            provenance: Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned()),
        };
        let kinds = [
            ContentRuntimeError::CorpusWidthUnresolved.kind(),
            ContentRuntimeError::CorpusWidthInvalid {
                source: Box::new(source),
            }
            .kind(),
            disagrees.kind(),
        ];
        assert_eq!(
            kinds,
            [
                "corpus-width-unresolved",
                "corpus-width-invalid",
                "corpus-width-disagrees"
            ]
        );
        let text = disagrees.explain();
        for part in [
            "8 wide",
            "declares 16",
            "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM",
        ] {
            assert!(text.contains(part), "{part:?} unnamed: {text}");
        }
    }

    /// The key variable comes off the declared route with no value read, and
    /// a keyless provider names none; a route that does not resolve is the
    /// route's own typed refusal.
    #[test]
    fn the_key_variable_comes_off_the_declared_route() {
        const ABSENT: &str = "CONTENT_RUNTIME_TEST_ABSENT_ROUTE_KEY";
        assert!(std::env::var_os(ABSENT).is_none(), "{ABSENT} must be unset");
        let keyed = cascade(&format!(
            "[models.{BOARD}]\nmodel = \"localcompat/embedder\"\n\n[providers.localcompat]\nbase_url = \"http://127.0.0.1:1/v1\"\nauth_mode = \"api_key\"\nkey_env_var = \"{ABSENT}\"\ntimeout_ms = 1000\nconnect_timeout_ms = 1000\n"
        ));
        assert_eq!(
            declared_key_variable(&keyed, BOARD)
                .expect("a declared route")
                .map(|name| name.as_str().to_owned()),
            Some(ABSENT.to_owned())
        );
        assert_eq!(
            declared_key_variable(&board_route(""), BOARD).expect("a keyless route"),
            None
        );
        assert!(matches!(
            declared_key_variable(&cascade(OLLAMA), BOARD),
            Err(ContentRuntimeError::ProviderRouteUnresolved { .. })
        ));
    }

    /// A key missing because its row was left out names the row; a key
    /// missing under no left-out row, or a row under another model, keeps
    /// the error as it was.
    #[test]
    fn a_key_missing_under_an_unreadable_row_names_the_row() {
        let unreadable = BTreeMap::from([
            ("models.embed_board".to_owned(), "not a string".to_owned()),
            ("providers.localcompat".to_owned(), "bad url".to_owned()),
        ]);
        let named = |err: ContentRuntimeError| match err.naming_unreadable(&unreadable) {
            ContentRuntimeError::DeclarationRowUnreadable { key, .. } => Some(key),
            _ => None,
        };
        let route = |key: &str| ContentRuntimeError::ProviderRouteUnresolved {
            algo: BOARD.to_owned(),
            source: Box::new(ConfigError::MissingKey(key.to_owned())),
        };
        assert_eq!(
            named(route("models.embed_board.model")).as_deref(),
            Some("models.embed_board")
        );
        assert_eq!(
            named(route("providers.localcompat.base_url")).as_deref(),
            Some("providers.localcompat")
        );
        assert_eq!(named(route("models.embed_boarding.model")), None);
        assert_eq!(named(route("providers.other.base_url")), None);
        assert_eq!(
            named(ContentRuntimeError::MissingTokenizer {
                algo: BOARD.to_owned()
            })
            .as_deref(),
            Some("models.embed_board")
        );
        assert_eq!(named(ContentRuntimeError::CorpusWidthUnresolved), None);

        let content = BTreeMap::from([("models.embed_content".to_owned(), "x".to_owned())]);
        let shown = ContentRuntimeError::CorpusWidthUnresolved.naming_unreadable(&content);
        assert!(
            shown
                .to_string()
                .contains("settings.db row `models.embed_content`"),
            "{shown}"
        );
    }
}
