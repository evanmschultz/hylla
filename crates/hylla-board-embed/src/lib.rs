//! The board embedding worker: its rules and its loop.
//!
//! Board text waits in a queue. One worker at a time, holding a lease, reads
//! a page of it, checks permission last, asks the model for vectors outside
//! any store call, and publishes them under its fence. Everything it touches
//! is a port, so the rules can be proven with fakes and the real store,
//! policy, model and clock plug in through adapters.

mod backoff;
mod error;
mod model;
mod pieces;
mod settings;
mod store;
mod timer;
mod turn;
mod worker;

pub use backoff::Backoff;
pub use error::{Fenced, PortError, Refused};
pub use model::{Admission, Model, ModelFailure, PROBE_TEXT, Prepared, TextResult};
pub use pieces::{Declared, PieceNow, Pieces};
pub use settings::Settings;
pub use store::{
    Fence, Page, Phase, PieceFailure, PieceResult, Published, SetAside, Store, StoreState, Waiting,
};
pub use timer::Timer;
pub use turn::Turn;
pub use worker::Worker;
