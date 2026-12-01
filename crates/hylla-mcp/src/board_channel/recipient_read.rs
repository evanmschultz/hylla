//! The board read a poll makes once the board's mark or its settings moved.
//!
//! A serve holds one [`RecipientCursor`] for its session. While the settings a
//! scan depends on are as the last scan found them, a poll advances the cursor
//! instead of reading everything ever addressed to the session. A write that
//! reaches nothing the session holds then costs no head read and hands over
//! nothing, so the send queue stays as it is. A changed setting can change
//! what is due from the same head, and the cursor does not know settings, so
//! it drops the cursor and reads the head whole, as does any change the cursor
//! cannot fold.

use std::collections::{BTreeSet, HashSet};
use std::num::NonZeroU32;

use hylla_model::{NodeId, Snapshot};
use hylla_work::settings_request::DecisionsAhead;
use hylla_work::{CursorAdvance, CursorWake, RecipientCursor, WorkError, WorkGraph, WorkHead};

use super::{
    BoardChannelError, ChannelEvent, Watcher, decisions_a_scan_needs, declared_due_events,
    due_events,
};

/// The most changes one poll folds into the cursor; more read the head whole.
/// A change costs one index row, and a full read at 3,500 cards reads about
/// 7,000 addressed rows, so below this a full read is never the cheaper one on
/// a board of that size. Between two polls a second apart a session sees far
/// fewer changes; a bulk write such as a purge goes over and reads whole.
const CHANGES_PER_POLL: NonZeroU32 = NonZeroU32::new(2_048).expect("the limit is above zero");

/// What a session is owed, kept between its polls.
pub(super) struct RecipientRead {
    cursor: RecipientCursor,
    /// Every advance this serve made, oldest first, so a test can hold a poll
    /// to the path it took.
    #[cfg(test)]
    pub(super) advances: Vec<CursorAdvance>,
    /// How many read heads were scanned for what is due, so a test can tell
    /// a poll that kept its head from one that scanned a head again.
    #[cfg(test)]
    pub(super) scans: usize,
}

impl RecipientRead {
    /// Holds nothing: the first read is a full read.
    pub(super) fn new() -> Self {
        Self {
            cursor: RecipientCursor::new(CHANGES_PER_POLL),
            #[cfg(test)]
            advances: Vec::new(),
            #[cfg(test)]
            scans: 0,
        }
    }

    /// The head the last read built or kept; `None` before the first read
    /// and after a poll that failed.
    pub(super) fn view(&self) -> Option<&WorkHead> {
        self.cursor.head()
    }

    /// The mark the last read folded every change in at.
    pub(super) fn upto(&self) -> Option<Snapshot> {
        self.cursor.upto()
    }

    /// Drops what the cursor holds, so the next read is a full read.
    pub(super) fn forget(&mut self) {
        self.cursor = RecipientCursor::new(CHANGES_PER_POLL);
    }

    /// Brings the read to the board's latest write for a session going by
    /// `names`. `settings_same` says the settings a scan reads are as the
    /// last scan found them; when they are not, the head is read whole.
    /// Returns the head to scan, or `None` when nothing that changed reaches
    /// the session.
    ///
    /// # Errors
    /// As [`RecipientCursor::advance`]; the cursor then holds nothing.
    async fn read(
        &mut self,
        work: &WorkGraph,
        names: &[String],
        wake: CursorWake<'_>,
        settings_same: bool,
    ) -> Result<(Option<WorkHead>, CursorAdvance), WorkError> {
        if !settings_same {
            self.forget();
        }
        let advance = self.cursor.advance(work, names, wake).await?;
        #[cfg(test)]
        self.advances.push(advance);
        if advance.is_skip() {
            return Ok((None, advance));
        }
        // A clone shares the held rows and their decodes; the scan's question
        // words stay on the clone, as no later read reuses them.
        let head = self
            .cursor
            .head()
            .expect("an advance that returns holds a head")
            .clone();
        Ok((Some(head), advance))
    }
}

/// What one poll's read and scan found.
pub(super) struct Scan {
    /// The events due now, in the order they go.
    pub(super) events: Vec<ChannelEvent>,
    /// The mark of the head the events came from; `None` when the read kept
    /// the head it held, so the send queue stays as it is.
    pub(super) at: Option<Snapshot>,
    pub(super) rows_read: usize,
    /// Whether the settings were unchanged across the scan.
    pub(super) settled: bool,
}

/// A point in a scan where the person can change a column unseen by what the
/// scan has read so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanStage {
    /// Where each card is has been read: the board's rows and the person's
    /// decisions. The person's columns have not.
    PlacesRead,
    /// The person's columns have been read. Nothing is handed over yet.
    ColumnsRead,
}

impl Watcher {
    /// Reads what the session is owed and works out what is due from it.
    /// `settings_token` is the settings sample taken before the read, and
    /// `poll` when the poll started and how long its mark read took.
    /// `at_stage` runs at each [`ScanStage`] of a scan that has a head to
    /// judge.
    ///
    /// Where a card is, by its row and by the person's decision, is read
    /// before the person's columns, so a column turned private since hides its
    /// cards from this scan. A scan the settings moved under hands over
    /// nothing when the columns read after it are not the ones it judged by;
    /// nothing is marked as sent, and the next tick reads the board whole.
    ///
    /// # Errors
    /// A failed read of `work.db` or `settings.db`, or a malformed row. The
    /// caller then drops the cursor: what it folded in was never handed over.
    pub(super) async fn scan_owed<F, Fut>(
        &mut self,
        settings_token: Option<hylla_settings::SettingsChangeToken>,
        settings_same: bool,
        poll: (std::time::Instant, u128),
        at_stage: F,
    ) -> Result<Scan, BoardChannelError>
    where
        F: Fn(ScanStage) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let (poll_started, high_water_us) = poll;
        let head_started = std::time::Instant::now();
        let initial = self.read.view().is_none();
        let names = match &self.settings {
            Some(db) => db
                .board_names()
                .await?
                .all_names_of(self.channel.author.as_str()),
            None => vec![self.channel.author.as_str().to_owned()],
        };
        let policy = match &self.settings {
            Some(db) => Some(db.require_board_delivery().await?),
            None => None,
        };
        let wake = CursorWake {
            sent: &self.sent,
            waiting: policy.as_ref().is_some_and(|policy| {
                policy
                    .skip_states
                    .contains(&hylla_settings::BoardDeliveryState::Waiting)
            }),
        };
        let (head, advance) = self
            .read
            .read(&self.work, &names, wake, settings_same)
            .await?;
        let head_us = head_started.elapsed().as_micros();
        #[cfg(test)]
        {
            self.stages_us[0] = head_us;
        }
        tracing::info!(?advance, head_us, "board recipient read");
        #[cfg(test)]
        let started = std::time::Instant::now();
        let (events, judged_by, at, rows_read) = match head {
            Some(head) => {
                #[cfg(test)]
                {
                    self.read.scans += 1;
                    if self.settings.is_some() {
                        self.read_calls.columns += 1;
                    }
                }
                let rows_read = head.rows_read();
                let at = head.at();
                let (events, private) = self.due(head, &names, policy.as_ref(), &at_stage).await?;
                (events, Some(private), Some(at), rows_read)
            }
            None => (Vec::new(), None, None, self.rows_read),
        };
        // The rows are compared by content, so a write that changed them and
        // changed them back during the scan would compare equal while the scan
        // saw the middle state. A moved sample keeps no rows: the next tick
        // scans again.
        let settled = match &self.settings {
            Some(settings) => Some(settings.change_token().await?) == settings_token,
            None => true,
        };
        // A moved sample may be a column turned private after this scan read
        // the columns. The columns are compared, not the sample, which every
        // session's heartbeat moves.
        let events = match judged_by {
            Some(judged_by) if !settled && !events.is_empty() => {
                #[cfg(test)]
                {
                    self.read_calls.columns += 1;
                }
                if self.private_columns().await? == judged_by {
                    events
                } else {
                    Vec::new()
                }
            }
            _ => events,
        };
        #[cfg(test)]
        {
            self.stages_us[1] = started.elapsed().as_micros();
        }
        tracing::info!(
            recipient = self.channel.author.as_str(),
            initial,
            high_water_us,
            head_us,
            elapsed_us = poll_started.elapsed().as_micros(),
            rows_read,
            due = events.len(),
            "board channel poll"
        );
        Ok(Scan {
            events,
            at,
            rows_read,
            settled,
        })
    }

    /// The columns whose cards are the person's alone, read now. A serve with
    /// no `settings.db` declares no columns, so it knows of none.
    async fn private_columns(&self) -> Result<BTreeSet<String>, BoardChannelError> {
        match &self.settings {
            Some(db) => Ok(hylla_work::board_columns(db).await?.private()),
            None => Ok(BTreeSet::new()),
        }
    }

    /// The events due from `head` under the settings read for this poll, and
    /// the private columns they were judged by.
    async fn due<F, Fut>(
        &self,
        mut head: WorkHead,
        names: &[String],
        policy: Option<&hylla_settings::BoardDeliverySettings>,
        at_stage: &F,
    ) -> Result<(Vec<ChannelEvent>, BTreeSet<String>), BoardChannelError>
    where
        F: Fn(ScanStage) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let decided = match &self.settings {
            Some(db) => {
                let scan = (&self.channel, names, &self.sent);
                decisions_a_scan_needs(&self.work, &head, scan, db).await?
            }
            None => DecisionsAhead::default(),
        };
        at_stage(ScanStage::PlacesRead).await;
        // The person's columns are read after the rows and the decisions,
        // never before: a card's place is then judged by a list at least as
        // new as it.
        let private = self.private_columns().await?;
        at_stage(ScanStage::ColumnsRead).await;
        let sent: &HashSet<NodeId> = &self.sent;
        let events = due_events(&mut head, &self.channel, names, sent, &private, &decided).await?;
        let events = declared_due_events(
            &self.work,
            &head,
            events,
            &decided,
            policy,
            &mut Default::default(),
        )
        .await?;
        Ok((events, private))
    }
}
