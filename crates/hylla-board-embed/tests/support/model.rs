//! The fake model: bound to the generation it was prepared with, and
//! refusing any other, as the port requires.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use hylla_board_embed::{Model, ModelFailure, PortError, Prepared, TextResult, Timer};

use super::{FakeTimer, Hook, Log, StoreRow, lock};

/// When a call came, the time it was given, and when the stored lease ended
/// at that moment.
#[derive(Debug, Clone, Copy)]
pub struct CallAt {
    pub at_ms: i64,
    pub timeout_ms: i64,
    pub lease_until_ms: i64,
}

pub struct ModelRow {
    pub prepared: Prepared,
    /// When set, every prepare fails with this message, as a broken
    /// provider declaration does.
    pub prepare_fails: Option<String>,
    /// The generation of every prepare.
    pub prepares: Vec<String>,
    /// The generation the model is bound to; set by a ready prepare.
    pub bound: Option<String>,
    /// Every batch of texts sent and the timeout it came with.
    pub calls: Vec<(Vec<String>, i64)>,
    /// The clock and the lease at every batch sent.
    pub at: Vec<CallAt>,
    /// The generation of every batch sent.
    pub generations: Vec<String>,
    /// The generation of every request refused as another model's.
    pub other_model: Vec<String>,
    /// When set, every call fails provider-wide with this reason.
    pub down: Option<String>,
    /// When set, a call never answers.
    pub hangs: bool,
    /// A batch holding any of these never answers, so it uses the whole
    /// timeout.
    pub slow: HashSet<String>,
    /// A batch holding any of these fails as a request.
    pub bad: HashSet<String>,
    /// A batch holding any of these fails provider-wide, as a provider that
    /// answers 5xx or drops the connection for one text does.
    pub wide: HashSet<String>,
    /// A batch holding any of these is told to come back later, as a
    /// provider that rate-limits a long text does.
    pub later: HashSet<String>,
    pub too_long: HashSet<String>,
    /// A batch that is answered takes, on the fake clock, the longest time
    /// given here for any of its texts, so a real answer can be slow.
    pub answers_after_ms: HashMap<String, i64>,
    /// How long each call takes on the fake clock.
    pub takes_ms: i64,
    /// Runs inside each call, after the texts were received.
    pub hook: Option<Hook>,
}

#[derive(Clone)]
pub struct FakeModel {
    pub row: Arc<Mutex<ModelRow>>,
    timer: FakeTimer,
    /// The store's row, read for the lease at each call.
    store: Arc<Mutex<StoreRow>>,
    log: Log,
}

impl FakeModel {
    pub(super) fn new(timer: FakeTimer, store: Arc<Mutex<StoreRow>>, log: Log) -> Self {
        Self {
            row: Arc::new(Mutex::new(ModelRow {
                prepared: Prepared::Ready,
                prepare_fails: None,
                prepares: Vec::new(),
                bound: None,
                calls: Vec::new(),
                at: Vec::new(),
                generations: Vec::new(),
                other_model: Vec::new(),
                down: None,
                hangs: false,
                slow: HashSet::new(),
                bad: HashSet::new(),
                wide: HashSet::new(),
                later: HashSet::new(),
                too_long: HashSet::new(),
                answers_after_ms: HashMap::new(),
                takes_ms: 0,
                hook: None,
            })),
            timer,
            store,
            log,
        }
    }

    pub fn row(&self) -> MutexGuard<'_, ModelRow> {
        lock(&self.row)
    }

    pub fn texts(&self) -> Vec<Vec<String>> {
        self.row()
            .calls
            .iter()
            .map(|(texts, _)| texts.clone())
            .collect()
    }

    pub fn on_call(&self, hook: impl FnMut() + Send + 'static) {
        self.row().hook = Some(Box::new(hook));
    }
}

#[async_trait]
impl Model for FakeModel {
    async fn prepare(&self, generation: &str) -> Result<Prepared, PortError> {
        self.log.push(format!("model.prepare {generation}"));
        let mut row = self.row();
        row.prepares.push(generation.to_owned());
        if let Some(message) = row.prepare_fails.clone() {
            row.bound = None;
            return Err(PortError::new(message));
        }
        row.bound = (row.prepared == Prepared::Ready).then(|| generation.to_owned());
        Ok(row.prepared)
    }

    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
        admission: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<TextResult>, ModelFailure> {
        if !admission.admit().await {
            return Err(ModelFailure::NotSent);
        }
        self.log.push("model.embed");
        let at = CallAt {
            at_ms: self.timer.now_ms(),
            timeout_ms,
            lease_until_ms: lock(&self.store).lease_until_ms,
        };
        let (takes, hook) = {
            let mut row = self.row();
            if row.bound.as_deref() != Some(generation) {
                row.other_model.push(generation.to_owned());
                return Err(ModelFailure::OtherModel);
            }
            if !admission.dispatch() {
                return Err(ModelFailure::NotSent);
            }
            row.calls.push((texts.clone(), timeout_ms));
            row.at.push(at);
            row.generations.push(generation.to_owned());
            (row.takes_ms, row.hook.take())
        };
        self.timer.advance(takes);
        if let Some(mut hook) = hook {
            hook();
            self.row().hook = Some(hook);
        }
        let hangs = {
            let row = self.row();
            row.hangs || texts.iter().any(|text| row.slow.contains(text))
        };
        if hangs {
            std::future::pending::<()>().await;
        }
        let row = self.row();
        if let Some(reason) = &row.down {
            return Err(ModelFailure::ProviderWide {
                reason: reason.clone(),
            });
        }
        if texts.iter().any(|text| row.later.contains(text)) {
            return Err(ModelFailure::Later {
                reason: "the provider asked to come back later (status 429)".to_owned(),
            });
        }
        if texts.iter().any(|text| row.wide.contains(text)) {
            return Err(ModelFailure::ProviderWide {
                reason: "the provider answered status 500".to_owned(),
            });
        }
        if texts.iter().any(|text| row.bad.contains(text)) {
            return Err(ModelFailure::Request {
                reason: "the provider refused this text".to_owned(),
            });
        }
        let answers_after = texts
            .iter()
            .filter_map(|text| row.answers_after_ms.get(text).copied())
            .max()
            .unwrap_or(0);
        self.timer.advance(answers_after);
        Ok(texts
            .iter()
            .map(|text| {
                if row.too_long.contains(text) {
                    TextResult::TooLong
                } else {
                    TextResult::Vector(vec![text.len() as f32])
                }
            })
            .collect())
    }
}
