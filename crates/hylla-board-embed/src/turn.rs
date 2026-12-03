//! What one turn of the worker did, and how long the loop waits after it.

use crate::error::Refused;
use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    /// Board embedding is off; no lease is kept.
    Off,
    /// A live lease refused the claim, whether it is another worker's or
    /// this worker's own older one: its owner and when it ends, as the
    /// store read them after the claim.
    NoLease {
        owner: Option<String>,
        lease_until_ms: Option<i64>,
    },
    /// The provider has no key; the lease was given up.
    NoKey { wait_ms: i64 },
    /// The model could not be readied for another reason; the lease was
    /// given up, and no claim is made for the same model before the wait
    /// a missing key has.
    Unusable { reason: String },
    /// The declared model's width differs; nothing is embedded.
    Stopped { reason: String },
    /// The provider is paused until its next probe.
    Paused { reason: String, wait_ms: i64 },
    /// One page of the close ran.
    Closed { more: bool },
    /// One page of the fill ran and nothing waited to embed.
    Filled { more: bool },
    /// Pieces were read, but none could be sent.
    NothingSent { held: u64, gone: u64 },
    /// One batch went to the model and its results were stored.
    Published {
        embedded: u64,
        too_long: u64,
        changed: u64,
        not_queued: u64,
        held: u64,
        gone: u64,
        /// Pieces whose text changed, or could not be read, after policy
        /// moved; nothing was stored for them.
        withdrawn: u64,
        /// Pieces charged a failed try.
        failed: u64,
    },
    /// Policy kept moving right before a request; nothing more was sent.
    PolicyMoving,
    /// The policy check right before a request kept using up the lease's
    /// time, even after a renewal; nothing more was sent.
    NoRoom,
    /// The next transport attempt would exceed this turn's allowance.
    RequestLimit,
    /// The model was bound to another generation; nothing was stored, and
    /// the next turn prepares it again.
    ModelChanged,
    /// Nothing waits.
    Idle { wait_ms: i64 },
    /// The fence no longer holds; the next turn claims anew.
    FenceLost,
    /// The store refused a call; the next turn starts over.
    Refused(Refused),
    /// A port failed; nothing more was done this turn.
    PortError { message: String },
}

impl Turn {
    /// How long the loop sleeps before the next turn. Only a turn that made
    /// progress goes on at once, so the paid model is never called again
    /// without a wait when nothing was stored.
    pub fn wait_ms(&self, settings: &Settings) -> i64 {
        match self {
            Self::NoKey { wait_ms } | Self::Paused { wait_ms, .. } | Self::Idle { wait_ms } => {
                *wait_ms
            }
            Self::Published {
                embedded, too_long, ..
            } if *embedded > 0 || *too_long > 0 => 0,
            Self::Closed { .. } | Self::Filled { .. } => 0,
            Self::Off
            | Self::NoLease { .. }
            | Self::Stopped { .. }
            | Self::Unusable { .. }
            | Self::NothingSent { .. }
            | Self::Published { .. }
            | Self::PolicyMoving
            | Self::RequestLimit
            | Self::NoRoom
            | Self::ModelChanged
            | Self::FenceLost
            | Self::Refused(_)
            | Self::PortError { .. } => settings.idle_wait_ms,
        }
    }
}
