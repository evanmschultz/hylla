//! The fake model: bound to the generation it was prepared with, and
//! refusing any other, as the port requires.

use std::collections::HashSet;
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
    /// A batch holding any of these fails as a request.
    pub bad: HashSet<String>,
    pub too_long: HashSet<String>,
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
                prepares: Vec::new(),
                bound: None,
                calls: Vec::new(),
                at: Vec::new(),
                generations: Vec::new(),
                other_model: Vec::new(),
                down: None,
                hangs: false,
                bad: HashSet::new(),
                too_long: HashSet::new(),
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
        row.bound = (row.prepared == Prepared::Ready).then(|| generation.to_owned());
        Ok(row.prepared)
    }

    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
    ) -> Result<Vec<TextResult>, ModelFailure> {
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
        let hangs = self.row().hangs;
        if hangs {
            std::future::pending::<()>().await;
        }
        let row = self.row();
        if let Some(reason) = &row.down {
            return Err(ModelFailure::ProviderWide {
                reason: reason.clone(),
            });
        }
        if texts.iter().any(|text| row.bad.contains(text)) {
            return Err(ModelFailure::Request {
                reason: "the provider refused this text".to_owned(),
            });
        }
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
