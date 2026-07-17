//! xfile rust fixture: cfg-gated import — the edge exists only under one build
//! configuration, so a config-blind resolver cannot assert it
//! (expected-AMBIGUOUS: conditional_import).
#[cfg(feature = "extra")]
use crate::api::widget;
