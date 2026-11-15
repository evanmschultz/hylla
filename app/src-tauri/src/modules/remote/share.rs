//! What every remote path onto a desktop terminal shares: the declared
//! filters, the sanitized replay, and the typing floor that keeps two
//! keyboards from interleaving inside one word. `/ws` and `/rpc` both go
//! through here, so control follows whoever types on either.

#[path = "absorb.rs"]
mod absorb;
#[path = "sanitize.rs"]
mod sanitize;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hylla_config::Cascade;
use hylla_sessions::ring::SizeAt;

use super::server::RemoteError;
use crate::modules::pty::fanout::Replay;
use crate::modules::pty::{Grown, Printed, RemoteSession, RemoteWriteError};
use absorb::absorb_terminal_replies;
use sanitize::{OscPolicy, OutputSanitizer};

/// OSC selectors a phone may receive: comma-separated decimals.
pub const OSC_SELECTORS_KEY: &str = "remote_terminal.osc_selectors";
/// Bytes an OSC may run before it is discarded unforwarded.
pub const OSC_MAX_BYTES_KEY: &str = "remote_terminal.osc_max_bytes";
/// CSI parameter bytes scanned for a terminal reply in phone input.
pub const REPLY_HOLD_MAX_KEY: &str = "remote_terminal.reply_hold_max";
/// Milliseconds one side's keystrokes hold a shared session against the other.
/// Declared, because it is the speed at which control follows typing and only
/// the person switching between their own devices knows what that should be.
pub const TYPING_HOLD_KEY: &str = "remote_terminal.typing_hold_ms";
/// Milliseconds a held-off side keeps resending before it says so. Declared for
/// the same reason the hold is: only the person switching devices knows how
/// long their own keystrokes may wait before silence would be a lie.
pub const TYPING_WAIT_LIMIT_KEY: &str = "remote_terminal.typing_wait_limit_ms";
/// Input chunks one held-off viewer may have waiting. The wait limit bounds the
/// queue in TIME and nothing bounds it in COUNT, so a viewer held off while
/// pasting grows it without limit; only the person who knows their own sessions
/// knows how much typing-ahead is theirs to keep.
pub const TYPING_QUEUE_MAX_KEY: &str = "remote_terminal.typing_queue_max";
/// Milliseconds a full-screen program is kept one row taller, at least, when
/// it is made to redraw. A Node program (ink, so Claude Code) redraws only when the size
/// it reads on SIGWINCH differs from the last it saw, so it must read the
/// taller size before the size comes back. How long a busy program takes to
/// get to that read depends on the program, so it is declared.
pub const REPAINT_HOLD_KEY: &str = "remote_terminal.repaint_hold_ms";
/// Milliseconds, counted from when the resize call returned, that a repaint
/// waits at most before it sets the size back. It waits at least the hold,
/// and until output is counted after the resize call, at most this limit. It
/// bounds the wait, not the time at the taller size: setting the size back is
/// one more step after it. Counted output does not show that the program read
/// the new size. A busy machine
/// may not run the program within the hold, and a program that reads the size
/// only after it is back sees no change and never redraws. Declared, because
/// how late a program may run is the machine's and the person's to judge. At
/// least the hold.
pub const REPAINT_WAIT_LIMIT_KEY: &str = "remote_terminal.repaint_wait_limit_ms";

/// The declared filters every remote view of a desktop session runs through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SessionLimits {
    osc: OscPolicy,
    hold_max: usize,
    typing_hold: Duration,
    typing_wait_limit: Duration,
    typing_queue_max: usize,
    repaint_hold: Duration,
    repaint_wait_limit: Duration,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Selectors {
    One(u32),
    Many(Vec<u32>),
    Listed(String),
}

impl SessionLimits {
    /// Every key is required once a bind is declared: an absent bound would
    /// be a compiled one.
    pub(super) fn declared(cascade: &Cascade) -> Result<Self, RemoteError> {
        let selectors: Vec<u32> = match required::<Selectors>(cascade, OSC_SELECTORS_KEY)? {
            Selectors::One(n) => vec![n],
            Selectors::Many(list) => list,
            Selectors::Listed(text) => text
                .split(',')
                .map(|entry| {
                    let entry = entry.trim();
                    let canonical = entry == "0"
                        || (entry.starts_with(|c: char| ('1'..='9').contains(&c))
                            && entry.bytes().all(|b| b.is_ascii_digit()));
                    canonical
                        .then(|| entry.parse::<u32>().ok())
                        .flatten()
                        .ok_or_else(|| RemoteError::InvalidLimit {
                            key: OSC_SELECTORS_KEY,
                            value: text.clone(),
                            reason: "every entry must be a decimal OSC selector",
                        })
                })
                .collect::<Result<_, _>>()?,
        };
        if selectors.is_empty() {
            return Err(RemoteError::InvalidLimit {
                key: OSC_SELECTORS_KEY,
                value: String::new(),
                reason: "no selector declared",
            });
        }
        let typing_hold = Duration::from_millis(positive(cascade, TYPING_HOLD_KEY)? as u64);
        remember_hold(typing_hold);
        let osc = OscPolicy {
            selectors: selectors.into(),
            max_bytes: positive(cascade, OSC_MAX_BYTES_KEY)?,
        };
        let hold_max = positive(cascade, REPLY_HOLD_MAX_KEY)?;
        let typing_wait_limit =
            Duration::from_millis(positive(cascade, TYPING_WAIT_LIMIT_KEY)? as u64);
        let typing_queue_max = positive(cascade, TYPING_QUEUE_MAX_KEY)?;
        let repaint_hold = positive(cascade, REPAINT_HOLD_KEY)?;
        let repaint_wait_limit = positive(cascade, REPAINT_WAIT_LIMIT_KEY)?;
        // A limit under the hold would cut the hold itself short.
        if repaint_wait_limit < repaint_hold {
            return Err(RemoteError::InvalidLimit {
                key: REPAINT_WAIT_LIMIT_KEY,
                value: repaint_wait_limit.to_string(),
                reason: "must be at least remote_terminal.repaint_hold_ms",
            });
        }
        Ok(Self {
            osc,
            hold_max,
            typing_hold,
            typing_wait_limit,
            typing_queue_max,
            repaint_hold: Duration::from_millis(repaint_hold as u64),
            repaint_wait_limit: Duration::from_millis(repaint_wait_limit as u64),
        })
    }

    /// After a viewer was sent `replay`: a cut replay of a full-screen program
    /// holds only the program's newest changes to its screen, so the program
    /// draws the whole of it again (DL-488). The desktop knows the replay was
    /// cut, so the viewer never has to ask.
    ///
    /// The terminal is one row taller for at least the declared hold, and
    /// until output has been read after the resize call, at most the declared
    /// limit; then back. A program that runs in that time reads two sizes
    /// that differ from the one before. See [`repaint`] for what the wait can
    /// and cannot tell. The calling stream waits out the repaint and reads no output
    /// meanwhile, so its own viewer is never told of the passing taller size.
    /// The repaint runs as its own task, so a stream dropped mid-hold still
    /// has the size restored.
    pub(super) async fn repaint_after(&self, session: &RemoteSession, replay: &Replay) {
        if let Some(mut repaint) = self.repaint(session, replay) {
            repaint.finished().await;
        }
    }

    /// [`Self::repaint_after`] for a stream that must keep taking its viewer's
    /// typing during the hold: `None` when `replay` needs no repaint,
    /// otherwise the repaint under way, which the stream reads no output until.
    pub(super) fn repaint(&self, session: &RemoteSession, replay: &Replay) -> Option<Repaint> {
        if !replay.cut_on_alternate_screen() {
            return None;
        }
        Some(Repaint {
            id: session.id(),
            task: tokio::spawn(repaint(
                session.clone(),
                self.repaint_hold,
                self.repaint_wait_limit,
            )),
        })
    }

    /// How long the side that typed last keeps the session.
    pub(super) fn typing_hold(&self) -> Duration {
        self.typing_hold
    }

    /// How long a held-off side resends before it reports the loss.
    pub(super) fn typing_wait_limit(&self) -> Duration {
        self.typing_wait_limit
    }

    /// How many input chunks a held-off viewer may have waiting.
    pub(super) fn typing_queue_max(&self) -> usize {
        self.typing_queue_max
    }

    /// The snapshot through a fresh sanitizer; the returned `live` carries any
    /// string the snapshot left open into the stream that continues it. Marked
    /// cut only when the phone is missing history the computer still holds,
    /// since that is what the phone's note tells its reader.
    pub(super) fn replay(&self, replay: &Replay) -> CleanReplay {
        let mut sanitizer = OutputSanitizer::new(self.osc.clone());
        let mut bytes = Vec::with_capacity(replay.bytes.len());
        let mut sizes = Vec::with_capacity(replay.sizes.len());
        // Cleaned part by part, so each size names where its part begins in
        // the bytes the phone gets rather than in what the filter took in.
        let mut from = 0;
        for size in &replay.sizes {
            let at = usize::try_from(size.at)
                .unwrap_or(usize::MAX)
                .clamp(from, replay.bytes.len());
            sanitizer.process(&replay.bytes[from..at], &mut bytes);
            from = at;
            sizes.push(SizeAt {
                at: bytes.len() as u64,
                ..*size
            });
        }
        sanitizer.process(&replay.bytes[from..], &mut bytes);
        CleanReplay {
            truncated: replay.history_cut(),
            bytes,
            sizes,
            live: Live(sanitizer),
        }
    }

    /// Replies the phone's xterm generated are removed per frame, then the
    /// rest goes through the desktop's own writer off the async runtime,
    /// since the PTY write can block while the child is not reading.
    pub(super) async fn write_input(
        &self,
        session: &RemoteSession,
        payload: &[u8],
    ) -> Result<(), RemoteWriteError> {
        let mut typed = Vec::with_capacity(payload.len());
        absorb_terminal_replies(payload, &mut typed, self.hold_max);
        if typed.is_empty() {
            return Ok(());
        }
        let session = session.clone();
        tokio::task::spawn_blocking(move || session.write(&typed))
            .await
            .unwrap_or_else(|e| Err(RemoteWriteError::Io(std::io::Error::other(e))))
    }
}

/// A repaint under way for one viewer's replay. Dropping it leaves the repaint
/// running, so the size is still restored.
pub(super) struct Repaint {
    id: u32,
    task: tokio::task::JoinHandle<()>,
}

impl Repaint {
    /// Once the size is back. Cancel-safe: a `select!` that drops this
    /// future keeps the repaint for the next poll. Never awaited again once
    /// it has finished: the task's handle is spent.
    pub(super) async fn finished(&mut self) {
        if let Err(e) = (&mut self.task).await {
            log::warn!("remote: pty {} repaint did not finish: {e}", self.id);
        }
    }
}

/// One row taller, held at least `hold`, and until output has been read after
/// the resize call, at most `wait_limit`; then back. Both count from when the
/// resize call returned. A program reads the size only when it gets to run, so
/// one a busy machine runs late may still find the taller size and redraw.
/// One that prints all the time still gets the whole hold. A failure is said
/// and the stream goes on: the viewer keeps the replay it has, and the
/// program's next change still reaches it.
///
/// What ends the wait past the hold: any chunk counted after the count read
/// that follows the resize call (see [`RemoteSession::grow`]). It does not
/// show that the program read the new size. It can end the wait early: output
/// printed at the old size and read after the call ends it, whether it waited
/// in the terminal's buffer or, for a session the session daemon holds, the
/// daemon read it before applying the resize or it was still on its way. It
/// can extend the wait: a chunk counted between the resize call and the count
/// read is in that count, so it never ends the wait.
///
/// `wait_limit` bounds the wait from when the resize call returned. The
/// restore is one more blocking dispatch after it, so on a slow blocking pool
/// the terminal can stay taller a little past the limit.
///
/// When nothing is read after the resize call: the computer's own terminal
/// stays one row taller for about `wait_limit`, then goes back. A viewer sent
/// a cut replay may then keep a half-drawn screen until the program prints
/// again. Its live output starts after the repaint ends, so about as late.
async fn repaint(session: RemoteSession, hold: Duration, wait_limit: Duration) {
    let id = session.id();
    // A repaint already under way restores the size after this viewer's replay
    // was taken, so the program's redraw reaches this viewer too. Two at once
    // would each take the other's taller size for the size to restore, and
    // leave the terminal a row too tall.
    let Some(_turn) = Repainting::start(id) else {
        log::debug!("remote: pty {id} is already redrawing for another viewer");
        return;
    };
    let grow = session.clone();
    let grown = match tokio::task::spawn_blocking(move || grow.grow()).await {
        Ok(Ok(grown)) => grown,
        Ok(Err(e)) => return log::warn!("remote: pty {id} not repainted after a cut replay: {e}"),
        Err(e) => return log::warn!("remote: pty {id} repaint did not run: {e}"),
    };
    let printed = session.output();
    if !wait_for_answer(Resized::after(&grown), hold, wait_limit, printed.as_deref()).await {
        log::debug!(
            "remote: pty {id} printed nothing within {wait_limit:?} of growing; its size goes back"
        );
    }
    drop(printed);
    match tokio::task::spawn_blocking(move || session.restore(grown)).await {
        Ok(Ok(())) => log::debug!("remote: pty {id} repainted after a cut full-screen replay"),
        Ok(Err(e)) => log::warn!("remote: pty {id} left a row taller after a repaint: {e}"),
        Err(e) => log::warn!("remote: pty {id} size not restored after a repaint: {e}"),
    }
}

/// What a grow read just after its resize call returned: the time, and the
/// output count.
#[derive(Debug, Clone, Copy)]
struct Resized {
    at: tokio::time::Instant,
    printed: u64,
}

impl Resized {
    fn after(grown: &Grown) -> Self {
        Self {
            at: tokio::time::Instant::from_std(grown.at()),
            printed: grown.printed(),
        }
    }
}

/// Waits until `hold` has passed since `after.at`; then, until `printed`
/// counts past `after.printed` or `wait_limit` has passed since `after.at`.
/// False only when the limit ran out first. With no count, the hold alone.
/// The count rising says only that output was read, not what it answers.
async fn wait_for_answer(
    after: Resized,
    hold: Duration,
    wait_limit: Duration,
    printed: Option<&Printed>,
) -> bool {
    tokio::time::sleep_until(after.at + hold).await;
    let Some(printed) = printed else {
        return true;
    };
    tokio::time::timeout_at(after.at + wait_limit, printed.past(after.printed))
        .await
        .is_ok()
}

/// The sessions a repaint is under way on. Ids never repeat, so an entry
/// outliving its session names nothing.
static REPAINTING: LazyLock<Mutex<std::collections::HashSet<u32>>> = LazyLock::new(Mutex::default);

/// One session's repaint, ended when dropped.
struct Repainting(u32);

impl Repainting {
    /// `None` while another is under way on `id`.
    fn start(id: u32) -> Option<Self> {
        let mut under_way = REPAINTING.lock().unwrap_or_else(PoisonError::into_inner);
        // Lazily: a turn built and dropped here would take the lock again.
        under_way.insert(id).then(|| Self(id))
    }
}

impl Drop for Repainting {
    fn drop(&mut self) {
        REPAINTING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

pub(super) struct CleanReplay {
    pub truncated: bool,
    pub bytes: Vec<u8>,
    /// The size each part of `bytes` was drawn at, `at` counted in `bytes`.
    pub sizes: Vec<SizeAt>,
    pub live: Live,
}

/// One viewer's sanitizer state across live output.
pub(super) struct Live(OutputSanitizer);

impl Live {
    pub(super) fn clean(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(chunk.len());
        self.0.process(chunk, &mut out);
        out
    }
}

fn required<T: serde::de::DeserializeOwned>(
    cascade: &Cascade,
    key: &'static str,
) -> Result<T, RemoteError> {
    cascade
        .resolve_optional::<T>(key)
        .map_err(RemoteError::Config)?
        .map(|r| r.value)
        .ok_or(RemoteError::Undeclared { key })
}

pub(super) fn positive(cascade: &Cascade, key: &'static str) -> Result<usize, RemoteError> {
    match required::<usize>(cascade, key)? {
        0 => Err(RemoteError::InvalidLimit {
            key,
            value: "0".to_owned(),
            reason: "must be at least 1",
        }),
        n => Ok(n),
    }
}

/// Numbers every remote connection, `/ws` and `/rpc` alike, so a refusal can
/// name which connection holds a session even when two share a device label.
static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

pub(super) fn next_connection() -> u64 {
    NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed)
}

/// Who types into a desktop session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Holder {
    pub device: String,
    pub connection: u64,
    /// What the device is known by however often it reconnects: a phone's
    /// enrolled id, the computer's own word for itself. Control is kept under
    /// it, so a phone back on a new connection finds its control (DL-660).
    #[serde(skip)]
    pub key: String,
}

impl Holder {
    /// A connection that carries no enrolled id is known by nothing that
    /// outlives it.
    pub(super) fn of_connection(device: String, connection: u64, enrolled: Option<&str>) -> Self {
        let key = enrolled.map_or_else(|| format!("connection-{connection}"), str::to_owned);
        Self {
            device,
            connection,
            key,
        }
    }
}

/// One terminal's holder as both ends draw it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ownership {
    pub pty: u32,
    /// The typing floor: who is mid-burst, so the other side waits `hold_ms`.
    /// None means either side may type with no wait at all.
    pub holder: Option<Holder>,
    pub hold_ms: u64,
    /// Whoever interacted with the terminal last. Never decays: the terminal is
    /// sized to this side and stays theirs until the other side types or taps
    /// in it, so the other side's view stays blurred however long this one is
    /// idle. None means nobody has taken it, which leaves it the desktop's.
    pub owner: Option<Holder>,
    /// The size the PTY is at now. One PTY, one size (DL-361): the side that
    /// does NOT own the terminal has no other way to learn its grid moved, and
    /// a grid at a size the PTY is not at wraps every line at the wrong column.
    /// None where the session is no longer live.
    pub size: Option<Screen>,
}

type Watcher = Box<dyn Fn(&Ownership) + Send + Sync>;
static WATCH: LazyLock<Mutex<Option<Watcher>>> = LazyLock::new(Mutex::default);

/// The host's way of telling its windows; replacing one is how a restart
/// re-points it rather than accumulating dead emitters.
pub fn on_owner_change(watch: Watcher) {
    *WATCH.lock().unwrap_or_else(PoisonError::into_inner) = Some(watch);
}

/// The declared hold, kept where the paths that set a holder can read it. They
/// are reached from the desktop's own keyboard as well as from a connection, and
/// that path carries no declaration; taking one from thin air would compile the
/// number the user must declare (DL-157: Hylla hardcodes nothing).
static HOLD: LazyLock<Mutex<Option<Duration>>> = LazyLock::new(Mutex::default);

fn declared_hold() -> Option<Duration> {
    *HOLD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Undeclared until a remote bind is declared, and then nothing is announced:
/// with no link there is no second end, and one end holds everything it can see.
fn remember_hold(hold: Duration) {
    *HOLD.lock().unwrap_or_else(PoisonError::into_inner) = Some(hold);
}

fn tell(ownership: Ownership) {
    let watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(fn_) = watch.as_ref() {
        fn_(&ownership);
    }
}

/// `next_connection` starts at 1, so 0 can only be the machine itself.
pub(super) const DESKTOP_CONNECTION: u64 = 0;
const DESKTOP_DEVICE: &str = "this Mac";
/// The computer's key: a phone's enrolled id is never this word.
const DESKTOP_KEY: &str = "desktop";
/// The connection of a device with control that is not connected: no
/// connection is ever numbered this, so no view takes it for its own.
const AWAY_CONNECTION: u64 = u64::MAX;

fn desktop() -> Holder {
    Holder {
        device: DESKTOP_DEVICE.to_owned(),
        connection: DESKTOP_CONNECTION,
        key: DESKTOP_KEY.to_owned(),
    }
}

/// Who typed into a session, and when. The instant is the whole mechanism:
/// control follows whoever types and switches as soon as the other side has
/// stopped, so there is no lease to grant, hand over or lose.
struct Typist {
    holder: Holder,
    last: Instant,
    /// When the other end was last told. A holder who keeps typing emits one
    /// change and then nothing, so without a renewal the other end's view would
    /// decay out from under a session still being typed into.
    told: Instant,
    /// Not typing now, whatever `last` says: its link went, or it is what the
    /// daemon kept from before this launch. It still has control (DL-660), but
    /// holds nobody off.
    resting: bool,
    /// It opened the terminal and has not typed since (DL-657 item 2): it
    /// holds the other side off for one hold, as a typist does, but nobody is
    /// typing, so neither end is told anyone is.
    opening: bool,
}

impl Typist {
    /// Whether the ends are told this holder is typing now.
    fn typing(&self) -> bool {
        !self.resting && !self.opening
    }
}

/// Whether `me` typing into `id` is news to the other end: someone else had
/// it, or its holder was drawn as not typing.
fn is_change(typists: &HashMap<u32, Typist>, id: u32, me: &Holder) -> bool {
    typists
        .get(&id)
        .is_none_or(|t| t.holder != *me || !t.typing())
}

/// Per session, so two devices can drive two different terminals but never
/// interleave keystrokes into one.
static TYPISTS: LazyLock<Mutex<HashMap<u32, Typist>>> = LazyLock::new(Mutex::default);

fn typists() -> MutexGuard<'static, HashMap<u32, Typist>> {
    TYPISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A typist held off because the other side is mid-burst.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Held {
    pub id: u32,
    pub holder: Holder,
    /// After this, the same bytes go through untouched — which is why the
    /// refused side resends rather than telling anyone to press anything.
    pub retry_after: Duration,
    /// What the holder did, so whatever the refused side says is true.
    pub why: HeldWhy,
}

/// Why a holder holds a session off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeldWhy {
    /// It is mid-burst.
    Typing,
    /// It opened the terminal and has not typed since (DL-657 item 2).
    Opened,
}

impl HeldWhy {
    /// The `held_for=` field: the reason as the refused side reads it.
    fn field(self) -> &'static str {
        match self {
            Self::Typing => "typing",
            Self::Opened => "opened",
        }
    }

    /// The same reason in words, for a log or a person.
    fn words(self) -> &'static str {
        match self {
            Self::Typing => "is being typed on by",
            Self::Opened => "was just opened by",
        }
    }
}

/// `session_held:` leads, and the reason and the wait are machine-readable
/// fields, so the refused side resends itself instead of surfacing a refusal
/// anyone must clear, and says what is true when it does say something.
impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "session_held: pty {} {} {:?} (connection {}); held_for={}; retry_after_ms={}",
            self.id,
            self.why.words(),
            self.holder.device,
            self.holder.connection,
            self.why.field(),
            self.retry_after.as_millis()
        )
    }
}

/// Takes a session free or gone quiet for `hold`, keeps one `me` is already
/// typing into, and holds `me` off only while the other side is mid-burst.
pub(super) fn claim(id: u32, me: &Holder, hold: Duration) -> Result<(), Held> {
    claim_at(id, me, hold, Instant::now())
}

fn claim_at(id: u32, me: &Holder, hold: Duration, now: Instant) -> Result<(), Held> {
    claim_as(id, me, hold, now, false)
}

/// [`claim`] by the device that just opened `id`, as its first view of it:
/// it holds the terminal as a typist does, and nobody is told it types.
pub(super) fn claim_opened(id: u32, me: &Holder, hold: Duration) -> Result<(), Held> {
    claim_as(id, me, hold, Instant::now(), true)
}

fn claim_as(id: u32, me: &Holder, hold: Duration, now: Instant, opening: bool) -> Result<(), Held> {
    let mut typists = typists();
    if let Some(typist) = typists.get(&id) {
        if typist.holder.connection != me.connection && !typist.resting {
            let quiet = now.saturating_duration_since(typist.last);
            if quiet < hold {
                return Err(Held {
                    id,
                    holder: typist.holder.clone(),
                    retry_after: hold - quiet,
                    why: if typist.opening {
                        HeldWhy::Opened
                    } else {
                        HeldWhy::Typing
                    },
                });
            }
        }
    }
    let changed = is_change(&typists, id, me);
    let told = mark(&mut typists, id, me, now, Some(hold), opening);
    if changed {
        follow(&typists, id);
    }
    if told {
        announce_at(&typists, id, hold, now);
    }
    Ok(())
}

/// Sets `me` as the holder and answers whether the other end is owed a word: one
/// on a change, and a renewal once the last one is half a hold old — half,
/// because the other end's view decays after a whole one. Only the ANSWER is
/// returned, never the word: the word is `announce`'s, built and sent under the
/// same lock this writes the holder through.
/// `hold` is None only where no bind is declared, and then nothing is
/// announced: with no link there is no second end, and the one end holds
/// everything it can see. `opening`: `me` opened the terminal rather than
/// typed into it.
fn mark(
    typists: &mut HashMap<u32, Typist>,
    id: u32,
    me: &Holder,
    now: Instant,
    hold: Option<Duration>,
    opening: bool,
) -> bool {
    let changed = is_change(typists, id, me);
    let before = typists.get(&id);
    let moved = before.is_none_or(|t| t.holder.key != me.key);
    // Half a hold, so a renewal lands before the other end's view decays.
    let stale = hold.is_some_and(|hold| {
        before.is_some_and(|t| now.saturating_duration_since(t.told) >= hold / 2)
    });
    let told = (changed || stale) && hold.is_some();
    let kept = match (told, before) {
        (false, Some(t)) => t.told,
        _ => now,
    };
    typists.insert(
        id,
        Typist {
            holder: me.clone(),
            last: now,
            told: kept,
            resting: false,
            opening,
        },
    );
    if moved {
        keep(id, me);
    }
    told
}

/// Hands who now has control of `id` to the daemon, which outlives every app
/// and link (DL-660). Queued under the holder's lock and kept by one worker,
/// so the daemon ends at the last change made, and no lock waits on a socket.
fn keep(id: u32, holder: &Holder) {
    let owner = (id, holder.key.clone(), holder.device.clone());
    #[cfg(test)]
    {
        KEPT.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(owner.clone());
        // Most tests name terminals no daemon holds; only one that opened
        // its terminal in the daemon asks for the real keeper.
        if !IN_DAEMON
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&id)
        {
            return;
        }
    }
    if let Err(e) = keeper().send(owner) {
        log::error!("remote: control of terminal {id} could not be kept: {e}");
    }
}

fn keeper() -> MutexGuard<'static, std::sync::mpsc::Sender<(u32, String, String)>> {
    static KEEPER: LazyLock<Mutex<std::sync::mpsc::Sender<(u32, String, String)>>> =
        LazyLock::new(|| {
            let (send, owners) = std::sync::mpsc::channel::<(u32, String, String)>();
            let spawned = std::thread::Builder::new()
                .name("hylla-terminal-control".into())
                .spawn(move || {
                    for (id, key, label) in owners {
                        if let Err(e) = crate::modules::pty::keep_owner(id, &key, &label) {
                            log::error!("remote: control of terminal {id} was not kept: {e}");
                        }
                    }
                });
            if let Err(e) = spawned {
                log::error!("remote: nothing can keep who has control of a terminal: {e}");
            }
            Mutex::new(send)
        });
    KEEPER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The word, built AND sent while the holder's lock is still held, and with the
/// holder read back out of the map rather than taken from whoever is calling.
/// Both halves are load-bearing. Two racers that build the word after releasing
/// that lock interleave between the mark and the word, and both ends keep the
/// LAST one they were sent: the loser's word lands last, its own view reads
/// `owner` as itself and draws "Yours" instead of the blur, and the desktop snaps
/// its grid to a `size` the loser read at its own moment — a column count the PTY
/// is not at, which is the failure one-PTY-one-size exists to prevent. Nothing
/// types again to correct either.
/// Called after `follow`, so the size it reads is the one the PTY ended at.
/// A watcher MUST NOT reach back into this module: it runs under the lock, and
/// that is exactly what makes the order the ends observe the order the holder
/// actually changed in.
///
/// The word names a holder only while its burst is on, as [`owner_of`] does:
/// a word sent for another reason (a phone's screen size, a reconnect) long
/// after the last keystroke would otherwise be drawn as that device typing now.
fn announce(typists: &HashMap<u32, Typist>, id: u32, hold: Duration) {
    announce_at(typists, id, hold, Instant::now());
}

fn announce_at(typists: &HashMap<u32, Typist>, id: u32, hold: Duration, now: Instant) {
    let typist = typists.get(&id);
    let busy = |t: &&Typist| t.typing() && now.saturating_duration_since(t.last) < hold;
    tell(Ownership {
        holder: typist.filter(busy).map(|t| t.holder.clone()),
        ..ownership(id, typist.map(|t| t.holder.clone()), hold)
    });
}

/// A word sent at a change: whoever just took it is both mid-burst and owner.
fn ownership(pty: u32, holder: Option<Holder>, hold: Duration) -> Ownership {
    Ownership {
        pty,
        owner: holder.clone(),
        holder,
        hold_ms: hold.as_millis() as u64,
        size: crate::modules::pty::live_size(pty).map(|(cols, rows)| Screen { cols, rows }),
    }
}

/// Where `id` stands NOW. The floor reads free once its holder has gone quiet
/// past the declared hold — which is exactly what `claim` would find — while
/// the owner stays. A view reads this on mount so it does not wait for a
/// keystroke to learn where it stands.
pub fn owner_of(id: u32) -> Option<Ownership> {
    owner_of_at(id, Instant::now())
}

fn owner_of_at(id: u32, now: Instant) -> Option<Ownership> {
    let hold = declared_hold()?;
    let typists = typists();
    let typist = typists.get(&id)?;
    let busy = typist.typing() && now.saturating_duration_since(typist.last) < hold;
    Some(Ownership {
        holder: busy.then(|| typist.holder.clone()),
        ..ownership(id, Some(typist.holder.clone()), hold)
    })
}

/// Whether input is a person using the terminal. A terminal's own answers to
/// a query, and the focus reports a window switch sends, are sent unasked by
/// BOTH apps' terminals; counting them would hand the terminal to whichever
/// answered last, and to a side that only clicked somewhere else in its app.
/// A wheel step is someone reading (DL-488): scrolling a full-screen program
/// from the phone must neither take the terminal nor resize it.
pub(crate) fn is_interaction(bytes: &[u8]) -> bool {
    let mut typed = Vec::with_capacity(bytes.len());
    // A bound as long as the input: this only classifies, so nothing is held.
    absorb_terminal_replies(bytes, &mut typed, bytes.len());
    let mut rest = typed.as_slice();
    while let Some(after) = rest
        .strip_prefix(b"\x1b[I")
        .or_else(|| rest.strip_prefix(b"\x1b[O"))
        .or_else(|| after_wheel_step(rest))
    {
        rest = after;
    }
    !rest.is_empty()
}

/// The bytes after one wheel step at the front of `input`, in either encoding
/// xterm.js reports the mouse in: SGR (`CSI < b ; x ; y M`) or the default
/// (`CSI M` and three bytes, each 32 past its value). A wheel step carries 64
/// in `b`; the modifiers add 4, 8 and 16, motion adds 32, and 128 marks the
/// buttons past the wheel.
fn after_wheel_step(input: &[u8]) -> Option<&[u8]> {
    let wheel = |b: u32| b & 64 != 0 && b & (32 | 128) == 0;
    if let Some(sgr) = input.strip_prefix(b"\x1b[<") {
        let end = sgr.iter().position(|&b| b == b'M')?;
        let fields: Vec<&[u8]> = sgr[..end].split(|&b| b == b';').collect();
        let numbers = fields.len() == 3
            && fields
                .iter()
                .all(|f| !f.is_empty() && f.iter().all(u8::is_ascii_digit));
        let button: u32 = std::str::from_utf8(fields[0]).ok()?.parse().ok()?;
        return (numbers && wheel(button)).then(|| &sgr[end + 1..]);
    }
    match input.strip_prefix(b"\x1b[M")? {
        [cb, _, _, rest @ ..] => wheel(u32::from(*cb).checked_sub(32)?).then_some(rest),
        _ => None,
    }
}

/// The machine's own keystrokes. They never wait out another side's typing,
/// since nothing may delay the keyboard the user is sitting at; but the
/// opener's hold binds every device alike, keystrokes too (DL-686 item 1), so
/// inside another device's hold on a terminal it just opened the keystroke is
/// refused with the words a phone gets there, and goes nowhere.
pub(crate) fn typed_locally(id: u32) -> Result<(), String> {
    typed_locally_at(id, Instant::now(), declared_hold()).map_err(|held| held.to_string())
}

fn typed_locally_at(id: u32, now: Instant, hold: Option<Duration>) -> Result<(), Held> {
    desktop_uses(id, now, hold)
}

/// A desktop window opening terminal `id` (DL-657 item 2): the desktop holds
/// it first, and holds a phone off for one hold as its typing would, yet
/// nobody is typing, so no end is told the desktop is.
pub(crate) fn opened_locally(id: u32) {
    used_locally(id, Instant::now(), declared_hold(), true);
}

fn used_locally(id: u32, now: Instant, hold: Option<Duration>, opening: bool) {
    let mut typists = typists();
    mark_locally(&mut typists, id, now, hold, opening);
}

/// The desktop as the one using `id` now, under the lock its caller holds.
fn mark_locally(
    typists: &mut HashMap<u32, Typist>,
    id: u32,
    now: Instant,
    hold: Option<Duration>,
    opening: bool,
) {
    let me = desktop();
    let changed = is_change(typists, id, &me);
    let told = mark(typists, id, &me, now, hold, opening);
    if changed {
        follow(typists, id);
    }
    if let (true, Some(hold)) = (told, hold) {
        announce_at(typists, id, hold, now);
    }
}

/// The desktop taking a terminal by pointer rather than by keystroke. The
/// opener's hold binds every device alike (DL-685 item 1): inside another
/// device's hold on a terminal it just opened, the click is refused with the
/// words a phone's tap gets there. Past it, the click takes control.
/// The refusal is the `session_held:` line, which the cover reads.
pub fn take(id: u32) -> Result<(), String> {
    take_at(id, Instant::now(), declared_hold()).map_err(|held| held.to_string())
}

fn take_at(id: u32, now: Instant, hold: Option<Duration>) -> Result<(), Held> {
    desktop_uses(id, now, hold)
}

/// The desktop using `id` by click or keystroke: refused only inside another
/// device's opener hold, and otherwise the desktop's from now.
fn desktop_uses(id: u32, now: Instant, hold: Option<Duration>) -> Result<(), Held> {
    let mut typists = typists();
    if let (Some(hold), Some(typist)) = (hold, typists.get(&id)) {
        let quiet = now.saturating_duration_since(typist.last);
        let opened_elsewhere =
            typist.opening && !typist.resting && typist.holder.connection != DESKTOP_CONNECTION;
        if opened_elsewhere && quiet < hold {
            return Err(Held {
                id,
                holder: typist.holder.clone(),
                retry_after: hold - quiet,
                why: HeldWhy::Opened,
            });
        }
    }
    mark_locally(&mut typists, id, now, hold, false);
    Ok(())
}

/// A device attaching on a new connection. When it is the device with control,
/// control moves onto this connection: nothing moved between sides, so it is
/// not a take, and nothing waits on the floor.
pub(super) fn rebind(id: u32, me: &Holder) {
    let mut typists = typists();
    let Some(typist) = typists.get_mut(&id) else {
        return;
    };
    if typist.holder.key != me.key || typist.holder.connection == me.connection {
        return;
    }
    typist.holder = me.clone();
    follow(&typists, id);
    if let Some(hold) = declared_hold() {
        announce(&typists, id, hold);
    }
}

/// A device known by `key` back on `connection`: every terminal it has
/// control of moves onto that connection, not only the ones it attaches. A
/// phone opened again attaches only the terminal on its screen, and a hold
/// left on the old connection reads as someone else's on the phone and as
/// "not connected" on the desktop, while the device is on the link.
pub(super) fn device_back(key: &str, connection: u64) {
    let mut typists = typists();
    let mine: Vec<u32> = typists
        .iter()
        .filter(|(_, t)| t.holder.key == key && t.holder.connection != connection)
        .map(|(id, _)| *id)
        .collect();
    for id in mine {
        if let Some(typist) = typists.get_mut(&id) {
            typist.holder.connection = connection;
        }
        follow(&typists, id);
        if let Some(hold) = declared_hold() {
            announce(&typists, id, hold);
        }
    }
}

/// What the daemon kept of who has control of `id`, for a process that holds
/// nothing yet: the app just launched. A terminal this process already holds
/// keeps what it has, which is newer.
pub(crate) fn restore_owner(id: u32, key: &str, label: &str) {
    let mut typists = typists();
    if typists.contains_key(&id) {
        return;
    }
    let holder = if key == DESKTOP_KEY {
        desktop()
    } else {
        Holder {
            device: label.to_owned(),
            connection: AWAY_CONNECTION,
            key: key.to_owned(),
        }
    };
    let now = Instant::now();
    typists.insert(
        id,
        Typist {
            holder,
            last: now,
            told: now,
            resting: true,
            opening: false,
        },
    );
    if let Some(hold) = declared_hold() {
        announce(&typists, id, hold);
    }
}

#[cfg(test)]
static KEPT: Mutex<Vec<(u32, String, String)>> = Mutex::new(Vec::new());

/// Terminals whose control a test has the real keeper hand to the daemon.
#[cfg(test)]
static IN_DAEMON: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// What was handed to the daemon to keep for `id`, in order.
#[cfg(test)]
fn kept(id: u32) -> Vec<(String, String)> {
    KEPT.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(pty, ..)| *pty == id)
        .map(|(_, key, label)| (key.clone(), label.clone()))
        .collect()
}

#[cfg(test)]
pub(crate) fn holder_of(id: u32) -> Option<Holder> {
    typists().get(&id).map(|t| t.holder.clone())
}

/// What this process knew of `id`'s control, gone as it would be with the
/// process.
#[cfg(test)]
pub(crate) fn forget_control(id: u32) {
    typists().remove(&id);
}

/// A paired phone known by `key` attaching `id` on `connection`.
#[cfg(test)]
pub(crate) fn phone_attached(id: u32, connection: u64, key: &str) {
    rebind(
        id,
        &Holder::of_connection("iPhone".to_owned(), connection, Some(key)),
    );
}

/// Every terminal free, unsized and unheard, no hold declared, and the next
/// connection numbered 1, as a launch finds them. The connection number is
/// put back because a test reads it: a phone's first link is connection 1.
/// The keeper's thread and channel stay: they hold nothing a test reads, and
/// a test reaches them only for a terminal in `IN_DAEMON`, emptied here.
#[cfg(test)]
pub(super) fn reset() {
    REPAINTING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    NEXT_CONNECTION.store(1, Ordering::Relaxed);
    *WATCH.lock().unwrap_or_else(PoisonError::into_inner) = None;
    *HOLD.lock().unwrap_or_else(PoisonError::into_inner) = None;
    typists().clear();
    KEPT.lock().unwrap_or_else(PoisonError::into_inner).clear();
    IN_DAEMON
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    sizing().clear();
}

/// Names each of these statics a launch would not find as it is now.
#[cfg(test)]
pub(super) fn touched(found: &mut Vec<&'static str>) {
    let changed = [
        (
            "share::REPAINTING",
            !REPAINTING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
        ),
        (
            "share::NEXT_CONNECTION",
            NEXT_CONNECTION.load(Ordering::Relaxed) != 1,
        ),
        (
            "share::WATCH",
            WATCH
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some(),
        ),
        ("share::HOLD", declared_hold().is_some()),
        ("share::TYPISTS", !typists().is_empty()),
        (
            "share::KEPT",
            !KEPT
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
        ),
        (
            "share::IN_DAEMON",
            !IN_DAEMON
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
        ),
        ("share::SIZING", !sizing().is_empty()),
    ];
    found.extend(
        changed
            .into_iter()
            .filter(|(_, c)| *c)
            .map(|(name, _)| name),
    );
}

/// Frees the typing floor on `id` only if `connection` still typed on it last:
/// a session another side has since taken over belongs to that side.
/// A link that goes away mid-burst MUST free the floor here, and the other end
/// is told, rather than being left waiting on a device that is no longer
/// there. Control stays: a link dropping is not a person using the other side
/// (DL-660).
pub(super) fn release(id: u32, connection: u64) {
    release_with(id, connection, declared_hold());
}

fn release_with(id: u32, connection: u64, hold: Option<Duration>) {
    let mut typists = typists();
    let freed = typists
        .get_mut(&id)
        .filter(|t| t.holder.connection == connection && !t.resting)
        .map(|t| t.resting = true)
        .is_some();
    let gave_back = forget_screen(id, connection);
    if let (true, Some(hold)) = (freed || gave_back, hold) {
        announce(&typists, id, hold);
    }
}

/// A terminal's size follows whoever took it last. `desktop` is the size the
/// desktop last asked for while a phone had it, applied again the moment the
/// desktop takes it back; `phones` is each attached phone's own screen,
/// applied the moment that phone takes over. Recorded before it is needed, so
/// the switch happens on the keystroke or tap itself, with no round trip.
#[derive(Default)]
struct Sizing {
    by: Option<u64>,
    desktop: Option<(u16, u16)>,
    phones: HashMap<u64, Screen>,
}

/// One side's grid, in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
}

/// Taken AFTER the typists lock wherever both are held, never before: a holder
/// and the size following it change together or the size follows a side that is
/// not typing. One order, so there is no cycle to deadlock on.
static SIZING: LazyLock<Mutex<HashMap<u32, Sizing>>> = LazyLock::new(Mutex::default);

fn sizing() -> MutexGuard<'static, HashMap<u32, Sizing>> {
    SIZING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The phone the terminal is sized to, and that size.
#[cfg(test)]
fn sized_by(id: u32) -> Option<(u64, u16, u16)> {
    let all = sizing();
    let sizing = all.get(&id)?;
    let connection = sizing.by?;
    let screen = sizing.phones.get(&connection)?;
    Some((connection, screen.cols, screen.rows))
}

/// The size after whoever `typists` now records took the terminal. Takes that
/// map rather than a holder, so the size can only move under the lock that set
/// the holder: two connections claiming at once would otherwise apply their
/// sizes in the opposite order to their claims, leaving the terminal sized to
/// the side that did NOT end up with it, and nothing types again to correct it.
/// A phone that has not said what its screen is leaves the size where it is
/// rather than guessing one.
fn follow(typists: &HashMap<u32, Typist>, id: u32) {
    let mut all = sizing();
    let Some(sizing) = all.get_mut(&id) else {
        return;
    };
    let holder = typists.get(&id).map(|t| t.holder.connection);
    match holder.filter(|c| *c != DESKTOP_CONNECTION) {
        None => give_back(id, sizing),
        Some(phone) => {
            if let Some(screen) = sizing.phones.get(&phone).cloned() {
                take_size(id, sizing, phone, &screen);
            }
        }
    }
}

fn take_size(id: u32, sizing: &mut Sizing, phone: u64, screen: &Screen) {
    if sizing.by.is_none() {
        sizing.desktop = crate::modules::pty::live_size(id).or(sizing.desktop);
    }
    sizing.by = Some(phone);
    apply_size(id, screen.cols, screen.rows);
}

fn give_back(id: u32, sizing: &mut Sizing) {
    if sizing.by.take().is_none() {
        return;
    }
    if let Some((cols, rows)) = sizing.desktop.take() {
        apply_size(id, cols, rows);
    }
}

fn apply_size(id: u32, cols: u16, rows: u16) {
    if let Err(e) = crate::modules::pty::resize_live(id, cols, rows) {
        log::warn!("remote: pty {id} could not take {cols}x{rows}: {e}");
    }
}

/// A phone saying what fits its screen. Applied at once only while that phone
/// holds the terminal; otherwise kept for the moment it takes it.
/// The holder is read, the size applied and the word sent all under the SAME
/// critical section, so a claim landing between any two of them cannot leave the
/// terminal sized to a side that is not typing, nor the ends holding a word that
/// names one — nothing types again to correct either.
pub(super) fn phone_size(id: u32, me: &Holder, cols: u16, rows: u16) {
    let screen = Screen { cols, rows };
    let typists = typists();
    let holds = typists
        .get(&id)
        .is_some_and(|t| t.holder.connection == me.connection);
    let mut all = sizing();
    let sizing = all.entry(id).or_default();
    let unchanged =
        sizing.by == Some(me.connection) && sizing.phones.get(&me.connection) == Some(&screen);
    sizing.phones.insert(me.connection, screen);
    if !(holds && !unchanged) {
        return;
    }
    take_size(id, sizing, me.connection, &screen);
    drop(all);
    if let Some(hold) = declared_hold() {
        announce(&typists, id, hold);
    }
}

/// True when a phone has the terminal: the desktop's size is then kept for when
/// it comes back instead of being applied over the phone's.
/// A zero is not kept, so the caller's own write refuses it: stored, it would be
/// applied to the PTY later by `give_back`, where nothing is left to refuse it.
pub(crate) fn desktop_resize_held(id: u32, cols: u16, rows: u16) -> bool {
    if cols == 0 || rows == 0 {
        return false;
    }
    let mut all = sizing();
    match all.get_mut(&id) {
        Some(sizing) if sizing.by.is_some() => {
            sizing.desktop = Some((cols, rows));
            true
        }
        _ => false,
    }
}

/// A phone that went away takes its screen with it; a terminal still sized to
/// it goes back to the desktop's size rather than staying phone-shaped.
fn forget_screen(id: u32, connection: u64) -> bool {
    let mut all = sizing();
    let Some(sizing) = all.get_mut(&id) else {
        return false;
    };
    sizing.phones.remove(&connection);
    let gave_back = sizing.by == Some(connection);
    if gave_back {
        give_back(id, sizing);
    }
    if sizing.by.is_none() && sizing.phones.is_empty() {
        all.remove(&id);
    }
    gave_back
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::testing::fresh;
    use super::*;

    /// Per test, so two tests never contend for one pty's floor.
    fn pty() -> u32 {
        static NEXT: AtomicU64 = AtomicU64::new(9000);
        NEXT.fetch_add(1, Ordering::Relaxed) as u32
    }

    fn phone(connection: u64) -> Holder {
        Holder::of_connection(format!("phone {connection}"), connection, None)
    }

    /// A paired phone on `connection`, known by `key` across its links.
    fn enrolled(connection: u64, key: &str) -> Holder {
        Holder::of_connection("iPhone".to_owned(), connection, Some(key))
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Control is kept by the daemon, which outlives every app and link
    /// (DL-660): a take by the phone reaches it, and a later take by the
    /// desktop reaches it after, so the daemon ends at the last change.
    #[cfg(unix)]
    #[test]
    fn a_phone_take_then_a_desktop_take_both_reach_the_daemon_in_order() {
        let _fresh = fresh();
        use crate::modules::pty::daemon;
        let id = pty();
        let link = daemon::link().expect("the test daemon");
        let mut sh = portable_pty::CommandBuilder::new("/bin/sh");
        sh.env("PS1", "$ ");
        let open = daemon::open_request(daemon::session_name(id), &sh, 80, 24, 1 << 16)
            .expect("the request");
        let client = link.open(&open).expect("the terminal opens in the daemon");
        IN_DAEMON
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(id);
        let owner = || {
            link.list()
                .expect("the list")
                .into_iter()
                .find(|l| l.session == daemon::session_name(id))
                .and_then(|l| l.owner)
                .map(|o| (o.device, o.label))
        };
        let settles_at = |want: (&str, &str)| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while owner().as_ref().map(|(d, l)| (d.as_str(), l.as_str())) != Some(want) {
                assert!(
                    Instant::now() < deadline,
                    "the daemon kept {:?}, not {want:?}",
                    owner()
                );
                std::thread::sleep(ms(20));
            }
        };

        claim(id, &enrolled(4, "phone-7f3a"), ms(0)).expect("the phone takes it");
        settles_at(("phone-7f3a", "iPhone"));
        take(id).expect("the desktop takes it");
        settles_at((DESKTOP_KEY, DESKTOP_DEVICE));

        // Back to back, the later take is the one the daemon ends at.
        claim(id, &enrolled(5, "phone-7f3a"), ms(0)).expect("the phone takes it back");
        take(id).expect("the desktop takes it back");
        std::thread::sleep(ms(200));
        settles_at((DESKTOP_KEY, DESKTOP_DEVICE));
        assert_eq!(link.dismiss(&daemon::session_name(id)), Ok(()));
        drop(client);
    }

    /// Control is the terminal's, not the link's (DL-660). A phone whose link
    /// drops keeps control, with the floor freed so nobody waits on a device
    /// that is not there; back on a new connection it has control on that
    /// one, which is no take; another device attaching moves nothing; only
    /// the other side typing does.
    #[test]
    fn a_phone_back_on_a_new_connection_still_has_control() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let _heard = Heard::listening(&fresh);
        remember_hold(HOLD);
        let read = |at| {
            owner_of_at(id, t0 + at).map(|o| {
                (
                    o.holder.map(|h| h.connection),
                    o.owner.map(|h| h.connection),
                )
            })
        };
        assert_eq!(claim_at(id, &enrolled(4, "phone-7f3a"), HOLD, t0), Ok(()));

        release_with(id, 4, Some(HOLD));
        assert_eq!(
            read(ms(1)),
            Some((None, Some(4))),
            "the dropped link took control"
        );
        let desktop_waits = claim_at(id, &desktop(), HOLD, t0 + ms(1));
        assert_eq!(
            desktop_waits,
            Ok(()),
            "the desktop waited on a phone not there"
        );
        release(id, DESKTOP_CONNECTION);
        assert_eq!(
            claim_at(id, &enrolled(4, "phone-7f3a"), HOLD, t0 + ms(2)),
            Ok(())
        );
        release_with(id, 4, Some(HOLD));

        rebind(id, &enrolled(9, "phone-7f3a"));
        assert_eq!(read(ms(3)), Some((None, Some(9))));
        rebind(id, &enrolled(11, "phone-other"));
        assert_eq!(
            read(ms(4)),
            Some((None, Some(9))),
            "another phone took it by attaching"
        );

        typed_locally_at(id, t0 + ms(5), Some(HOLD)).expect("the desktop types");
        assert_eq!(
            read(ms(6)).and_then(|(_, owner)| owner),
            Some(DESKTOP_CONNECTION)
        );
    }

    /// A phone that opened a terminal and is back on a new link inside its own
    /// opening hold types at once: the hold moved with the device. Another
    /// device is still held off, now by the phone's new connection.
    #[test]
    fn a_phone_back_inside_its_own_opening_hold_types_at_once() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let _heard = Heard::listening(&fresh);
        remember_hold(HOLD);
        assert_eq!(
            claim_as(id, &enrolled(4, "phone-7f3a"), HOLD, t0, true),
            Ok(())
        );

        device_back("phone-7f3a", 6);

        let other = claim_at(id, &enrolled(9, "phone-other"), HOLD, t0 + ms(1))
            .expect_err("another device waits out the hold");
        assert_eq!((other.holder.connection, other.why), (6, HeldWhy::Opened));
        assert_eq!(
            claim_at(id, &enrolled(6, "phone-7f3a"), HOLD, t0 + ms(2)),
            Ok(()),
            "the phone was held off by its own earlier link"
        );
    }

    /// The app relaunching holds nothing; what the daemon kept is the owner
    /// until someone uses the terminal, named by its label while it is away,
    /// and on no connection a view could take for its own.
    #[test]
    fn a_relaunch_starts_from_the_control_the_daemon_kept() {
        let fresh = fresh();
        let id = pty();
        let _heard = Heard::listening(&fresh);
        remember_hold(HOLD);

        restore_owner(id, "phone-7f3a", "iPhone");
        let away = owner_of(id).expect("an owner").owner.expect("the phone");
        assert_eq!(
            (away.device.as_str(), away.connection),
            ("iPhone", AWAY_CONNECTION)
        );
        assert_eq!(
            claim_at(id, &desktop(), HOLD, Instant::now()),
            Ok(()),
            "a restored owner held the floor"
        );
        let restored_late = pty();
        typed_locally_at(restored_late, Instant::now(), Some(HOLD)).expect("the desktop types");
        restore_owner(restored_late, "phone-7f3a", "iPhone");
        assert_eq!(
            owner_of(restored_late)
                .and_then(|o| o.owner)
                .map(|h| h.connection),
            Some(DESKTOP_CONNECTION),
            "what this process saw happen is newer than what was kept"
        );

        let id = pty();
        restore_owner(id, "phone-7f3a", "iPhone");
        rebind(id, &enrolled(3, "phone-7f3a"));
        assert_eq!(
            owner_of(id).and_then(|o| o.owner).map(|h| h.connection),
            Some(3)
        );
        restore_owner(id, DESKTOP_KEY, DESKTOP_DEVICE);
        assert_eq!(
            owner_of(id).and_then(|o| o.owner).map(|h| h.connection),
            Some(3),
            "a later restore replaced a live owner"
        );
        let mac = pty();
        restore_owner(mac, DESKTOP_KEY, DESKTOP_DEVICE);
        assert_eq!(
            owner_of(mac).and_then(|o| o.owner).map(|h| h.connection),
            Some(DESKTOP_CONNECTION)
        );
    }

    /// Each change of who has control is kept, in the order it happened; a
    /// link dropping or coming back changes nothing to keep.
    #[test]
    fn every_change_of_control_and_only_that_is_kept() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let _heard = Heard::listening(&fresh);
        let phone = enrolled(4, "phone-7f3a");
        assert_eq!(claim_at(id, &phone, HOLD, t0), Ok(()));
        assert_eq!(claim_at(id, &phone, HOLD, t0 + ms(300)), Ok(()));
        release_with(id, 4, Some(HOLD));
        rebind(id, &enrolled(9, "phone-7f3a"));
        typed_locally_at(id, t0 + ms(1000), Some(HOLD)).expect("the desktop types");
        typed_locally_at(id, t0 + ms(1100), Some(HOLD)).expect("the desktop types");

        assert_eq!(
            kept(id),
            [
                ("phone-7f3a".to_owned(), "iPhone".to_owned()),
                (DESKTOP_KEY.to_owned(), DESKTOP_DEVICE.to_owned()),
            ]
        );
    }

    const HOLD: Duration = Duration::from_millis(400);

    #[test]
    fn a_free_session_takes_the_first_typist_and_keeps_it_across_that_connections_burst() {
        let _fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let me = phone(1);

        let first = claim_at(id, &me, HOLD, t0);
        let mid_burst = claim_at(id, &me, HOLD, t0 + Duration::from_millis(390));
        let long_after = claim_at(id, &me, HOLD, t0 + Duration::from_secs(30));

        assert_eq!(
            (first, mid_burst, long_after),
            (Ok(()), Ok(()), Ok(())),
            "one connection's own keystrokes never hold it off"
        );
        release(id, 1);
    }

    /// The whole switching rule: inside the window the other side waits and is
    /// told how long; past it, typing alone moves control with no take-over.
    #[test]
    fn the_other_side_waits_out_the_hold_and_then_takes_control_by_typing() {
        let _fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let mac = phone(1);
        let ipad = phone(2);
        assert_eq!(claim_at(id, &mac, HOLD, t0), Ok(()));

        let during = claim_at(id, &ipad, HOLD, t0 + Duration::from_millis(200));
        let after = claim_at(id, &ipad, HOLD, t0 + Duration::from_millis(400));
        let mac_now_waits = claim_at(id, &mac, HOLD, t0 + Duration::from_millis(401));

        assert_eq!(
            (
                during.clone().err().map(|h| (h.holder, h.retry_after)),
                after,
                mac_now_waits.is_err(),
            ),
            (
                Some((mac.clone(), Duration::from_millis(200))),
                Ok(()),
                true,
            ),
        );
        release(id, 2);
    }

    /// Inside an opener's hold nobody has typed, so a refusal there says the
    /// terminal was just opened, and says it as a field the refused side reads
    /// without parsing words meant for a person.
    #[test]
    fn a_refusal_inside_an_openers_hold_says_it_was_opened_not_typed_in() {
        let _fresh = fresh();
        let opened = pty();
        let typed = pty();
        let desktop_opened = pty();
        let t0 = Instant::now();
        assert_eq!(claim_as(opened, &phone(1), HOLD, t0, true), Ok(()));
        assert_eq!(claim_at(typed, &phone(1), HOLD, t0), Ok(()));
        used_locally(desktop_opened, t0, None, true);

        let in_open = claim_at(opened, &phone(2), HOLD, t0 + ms(100)).expect_err("held");
        let in_burst = claim_at(typed, &phone(2), HOLD, t0 + ms(100)).expect_err("held");
        let in_desktop_open =
            claim_at(desktop_opened, &phone(2), HOLD, t0 + ms(100)).expect_err("held");

        assert_eq!(
            (
                in_open.why,
                in_burst.why,
                in_desktop_open.why,
                in_open.to_string(),
                in_burst.to_string(),
            ),
            (
                HeldWhy::Opened,
                HeldWhy::Typing,
                HeldWhy::Opened,
                format!(
                    "session_held: pty {opened} was just opened by \"phone 1\" (connection 1); \
                     held_for=opened; retry_after_ms=300"
                ),
                format!(
                    "session_held: pty {typed} is being typed on by \"phone 1\" (connection 1); \
                     held_for=typing; retry_after_ms=300"
                ),
            ),
        );
        release(opened, 1);
        release(typed, 1);
    }

    /// The opener's hold binds every device alike (DL-685 item 1): a desktop
    /// click inside a phone's hold on a terminal it just opened is refused with
    /// the words a phone's tap gets there, and takes nothing. Past the hold, or
    /// against a phone that only typed, the click takes control.
    #[test]
    fn a_desktop_click_inside_a_phones_opener_hold_is_refused_and_takes_nothing() {
        let _fresh = fresh();
        let opened = pty();
        let typed = pty();
        let t0 = Instant::now();
        let iphone = enrolled(3, "phone-7f3a");
        assert_eq!(claim_as(opened, &iphone, HOLD, t0, true), Ok(()));
        assert_eq!(claim_at(typed, &iphone, HOLD, t0), Ok(()));

        let inside = take_at(opened, t0 + ms(100), Some(HOLD));
        let held_by = holder_of(opened).map(|h| h.connection);
        let after = take_at(opened, t0 + ms(400), Some(HOLD));
        let typed_click = take_at(typed, t0 + ms(100), Some(HOLD));

        assert_eq!(
            (
                inside.map_err(|h| h.to_string()),
                held_by,
                after,
                holder_of(opened).map(|h| h.connection),
                typed_click,
            ),
            (
                Err(format!(
                    "session_held: pty {opened} was just opened by \"iPhone\" (connection 3); \
                     held_for=opened; retry_after_ms=300"
                )),
                Some(3),
                Ok(()),
                Some(DESKTOP_CONNECTION),
                Ok(()),
            ),
        );
        release(opened, DESKTOP_CONNECTION);
        release(typed, DESKTOP_CONNECTION);
    }

    #[test]
    fn a_refusal_names_the_holder_and_the_wait_so_the_refused_side_can_resend_itself() {
        let _fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        assert_eq!(claim_at(id, &phone(1), HOLD, t0), Ok(()));

        let refusal = claim_at(id, &phone(2), HOLD, t0 + Duration::from_millis(150))
            .expect_err("the holder is mid-burst");

        assert_eq!(
            (
                refusal.to_string().starts_with("session_held: "),
                refusal.to_string().contains("retry_after_ms=250"),
                refusal.to_string().contains("\"phone 1\""),
            ),
            (true, true, true),
            "{refusal}"
        );
        release(id, 1);
    }

    /// The desktop's own keystrokes never travel through `claim`, so without
    /// this the phone would out-type the machine the user is sitting at.
    #[test]
    fn desktop_typing_holds_a_phone_off_and_the_phone_takes_over_once_it_stops() {
        let _fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        typed_locally_at(id, t0, None).expect("the desktop types");

        let during = claim_at(id, &phone(7), HOLD, t0 + Duration::from_millis(100));
        let after = claim_at(id, &phone(7), HOLD, t0 + Duration::from_millis(500));

        assert_eq!(
            (
                during.err().map(|h| h.holder.connection),
                after,
                holder_of(id).map(|h| h.connection),
            ),
            (Some(DESKTOP_CONNECTION), Ok(()), Some(7)),
        );
        release(id, 7);
    }

    /// One watcher slot serves the whole process, so a listener holds the
    /// test's turn: no other test can replace the watcher or clear it.
    pub(crate) struct Heard(std::sync::Arc<Mutex<Vec<Ownership>>>);

    impl Heard {
        pub(crate) fn listening(_turn: &super::super::testing::Fresh) -> Self {
            let caught: std::sync::Arc<Mutex<Vec<Ownership>>> = Default::default();
            let into = caught.clone();
            on_owner_change(Box::new(move |owner| {
                into.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(owner.clone());
            }));
            Self(caught)
        }

        fn about(&self, id: u32) -> Vec<(Option<u64>, u64)> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|o| o.pty == id)
                .map(|o| (o.holder.as_ref().map(|h| h.connection), o.hold_ms))
                .collect()
        }

        /// Every size the words about `id` carried, in order. The desktop's grid
        /// follows this field, so the FIRST word after a take must already carry
        /// the size the PTY ended at; a word built before the size followed
        /// carries the size it was leaving and nothing types again to correct it.
        pub(crate) fn sizes_about(&self, id: u32) -> Vec<Option<(u16, u16)>> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|o| o.pty == id)
                .map(|o| o.size.map(|s| (s.cols, s.rows)))
                .collect()
        }

        /// The word a view ends up keeping: later words overwrite earlier ones,
        /// so only the last one is what either end draws.
        fn last_about(&self, id: u32) -> Option<u64> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .rfind(|o| o.pty == id)
                .and_then(|o| o.owner.as_ref().map(|h| h.connection))
        }
    }

    impl Drop for Heard {
        fn drop(&mut self) {
            *WATCH.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
    }

    /// Proof x09a: the desktop's list said "iPhone is typing" while the phone
    /// had not typed. A word sent for any other reason than a keystroke (the
    /// phone telling its screen size as it lands on the terminal, or coming
    /// back on a new connection) carried the holder of a burst long over, and
    /// the desktop draws a word's holder as typing now. A word names a holder
    /// only while its burst is still on.
    #[test]
    fn a_word_sent_long_after_the_last_keystroke_names_nobody_typing() {
        let fresh = fresh();
        let id = pty();
        let heard = Heard::listening(&fresh);
        remember_hold(HOLD);
        let me = enrolled(4, "phone-7f3a");
        let long_ago = Instant::now()
            .checked_sub(HOLD * 10)
            .expect("the clock reaches back ten holds");
        assert_eq!(claim_at(id, &me, HOLD, long_ago), Ok(()));
        let typed = heard.about(id);

        phone_size(id, &me, 100, 30);
        device_back("phone-7f3a", 6);

        let after: Vec<Option<u64>> = heard.about(id)[typed.len()..]
            .iter()
            .map(|(holder, _)| *holder)
            .collect();
        assert_eq!(
            (typed.last().map(|(h, _)| *h), after),
            (Some(Some(4)), vec![None, None]),
            "a word after the burst named the phone as typing"
        );
    }

    /// The cursor both ends draw. A holder who keeps typing announces its
    /// change once, so without the renewal the other end's view would decay out
    /// from under a session still being typed into.
    #[test]
    fn a_change_of_holder_is_announced_and_a_holder_still_typing_is_renewed() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let heard = Heard::listening(&fresh);

        assert_eq!(claim_at(id, &phone(1), HOLD, t0), Ok(()));
        // Inside the same half-hold: the other end already knows this.
        assert_eq!(
            claim_at(id, &phone(1), HOLD, t0 + Duration::from_millis(100)),
            Ok(())
        );
        // Past it, still the same holder: a renewal, so the view stays up.
        assert_eq!(
            claim_at(id, &phone(1), HOLD, t0 + Duration::from_millis(220)),
            Ok(())
        );
        typed_locally_at(id, t0 + Duration::from_secs(9), Some(HOLD)).expect("the desktop types");

        assert_eq!(
            heard.about(id),
            vec![
                (Some(1), 400),
                (Some(1), 400),
                (Some(DESKTOP_CONNECTION), 400),
            ],
        );
        release(id, DESKTOP_CONNECTION);
    }

    /// The side that opens a terminal holds it (DL-657 item 2) and holds the
    /// other side off for one hold, but nobody is typing: both ends are told
    /// it owns the terminal and that no one types, until it really types.
    #[test]
    fn an_opener_holds_the_terminal_for_a_hold_and_is_never_said_to_type() {
        let fresh = fresh();
        let opened_here = pty();
        let opened_there = pty();
        let t0 = Instant::now();
        let heard = Heard::listening(&fresh);
        used_locally(opened_here, t0, Some(HOLD), true);
        let phone_in_hold = claim_at(opened_here, &phone(5), HOLD, t0 + ms(10));
        typed_locally_at(opened_here, t0 + ms(20), Some(HOLD)).expect("the desktop types");
        assert_eq!(claim_as(opened_there, &phone(6), HOLD, t0, true), Ok(()));
        let desktop_tap_in_hold = claim_at(opened_there, &desktop(), HOLD, t0 + ms(10));
        let phone_after_hold = claim_at(opened_here, &phone(5), HOLD, t0 + HOLD + ms(30));
        let words = |id: u32| {
            heard
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|o| o.pty == id)
                .map(|o| {
                    (
                        o.owner.as_ref().map(|h| h.connection),
                        o.holder.as_ref().map(|h| h.connection),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            (
                phone_in_hold.map_err(|h| h.holder.connection),
                desktop_tap_in_hold.map_err(|h| h.holder.connection),
                phone_after_hold,
                words(opened_here),
                words(opened_there),
            ),
            (
                Err(DESKTOP_CONNECTION),
                Err(6),
                Ok(()),
                vec![
                    (Some(DESKTOP_CONNECTION), None),
                    (Some(DESKTOP_CONNECTION), Some(DESKTOP_CONNECTION)),
                    (Some(5), Some(5)),
                ],
                vec![(Some(6), None)],
            ),
        );
        release(opened_here, 5);
        release(opened_there, 6);
    }

    /// A link that goes away mid-burst frees the typing floor and SAYS so,
    /// rather than leaving the other end waiting on a device that is no longer
    /// there. Control itself stays with the phone (DL-660).
    #[test]
    fn a_link_that_goes_away_frees_the_floor_and_tells_the_other_end() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let heard = Heard::listening(&fresh);
        assert_eq!(claim_at(id, &phone(4), HOLD, t0), Ok(()));

        release_with(id, 4, Some(HOLD));
        // The desktop is free to type the instant it wants to, with no wait.
        let desktop_now = claim_at(id, &desktop(), HOLD, t0 + Duration::from_millis(1));

        assert_eq!(
            (heard.about(id), desktop_now),
            (
                vec![(Some(4), 400), (None, 400), (Some(DESKTOP_CONNECTION), 400),],
                Ok(()),
            ),
        );
        release(id, DESKTOP_CONNECTION);
    }

    /// A holder that has gone quiet past the hold frees the typing floor —
    /// which is what `claim` finds — but the terminal stays its owner's: it
    /// changes hands only when the other side uses it.
    #[test]
    fn the_mount_read_frees_the_floor_after_the_hold_but_keeps_the_owner() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let _heard = Heard::listening(&fresh);
        remember_hold(HOLD);
        assert_eq!(claim_at(id, &phone(5), HOLD, t0), Ok(()));

        let read = |at| {
            owner_of_at(id, t0 + Duration::from_millis(at)).map(|o| {
                (
                    o.holder.map(|h| h.connection),
                    o.owner.map(|h| h.connection),
                )
            })
        };

        assert_eq!(
            (read(399), read(400), read(3_600_000)),
            (
                Some((Some(5), Some(5))),
                Some((None, Some(5))),
                Some((None, Some(5)))
            ),
        );
        release(id, 5);
        assert_eq!(
            owner_of_at(id, t0).map(|o| (o.holder, o.owner.map(|h| h.connection))),
            Some((None, Some(5))),
            "a dropped link is not a person using the terminal (DL-660)"
        );
    }

    /// Both apps' terminals answer queries and report focus unasked; only a
    /// person's input may move a terminal between them.
    #[test]
    fn only_a_persons_input_counts_as_using_the_terminal() {
        let cases: [&[u8]; 8] = [
            b"a",
            b"\r",
            b"\x1b[A",
            b"\x1b[24;80R",
            b"\x1b[?62;22c",
            b"\x1b[I",
            b"\x1b[O\x1b[I",
            b"\x1b[24;80Rq",
        ];
        assert_eq!(
            cases.map(is_interaction),
            [true, true, true, false, false, false, false, true],
        );
    }

    /// Scrolling reads; it is not typing (DL-488). A wheel step in either
    /// encoding xterm.js sends, with or without a modifier, moves nothing,
    /// while a click, a drag with a button held, or a key beside a wheel
    /// step is a person using the terminal.
    #[test]
    fn a_wheel_step_is_not_using_the_terminal_and_a_click_is() {
        let scrolls: [&[u8]; 8] = [
            b"\x1b[<64;10;5M",
            b"\x1b[<65;80;24M",
            b"\x1b[<68;1;1M",
            b"\x1b[<80;12;7M",
            b"\x1b[<64;10;5M\x1b[<64;10;5M\x1b[<64;10;5M",
            b"\x1b[M`*%",
            b"\x1b[Ma!!",
            b"\x1b[I\x1b[<65;3;3M",
        ];
        let uses: [&[u8]; 7] = [
            b"\x1b[<0;10;5M",
            b"\x1b[<0;10;5m",
            b"\x1b[<32;11;5M",
            b"\x1b[M !!",
            b"\x1b[<64;10;5Mq",
            b"q\x1b[<64;10;5M",
            b"\x1b[<64;10;5",
        ];
        assert_eq!(
            (scrolls.map(is_interaction), uses.map(is_interaction)),
            ([false; 8], [true; 7]),
        );
    }

    /// Two viewers of one cut full-screen program, the second sent its replay
    /// while the first's repaint holds the terminal a row taller. The second
    /// must not take that taller size for the one to come back to: the
    /// terminal ends at its own size, and the program redraws at it.
    #[cfg(unix)]
    type Printed = std::sync::Arc<Mutex<Vec<u8>>>;

    /// The resize listener, printed past its replay, and what it printed.
    #[cfg(unix)]
    fn cut_listener(id: u32) -> (crate::modules::pty::test_support::Spawned, Printed) {
        use crate::modules::pty::test_support::{resize_listener, Flood};
        let printed = Printed::default();
        let into = printed.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        (resize_listener(id, Flood::AtStart, channel), printed)
    }

    /// `false` once 10 s pass without `needle`.
    #[cfg(unix)]
    async fn shows(printed: &Printed, needle: &[u8]) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !printed
            .lock()
            .unwrap()
            .windows(needle.len())
            .any(|w| w == needle)
        {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        true
    }

    #[cfg(unix)]
    fn holding_repaints_for(ms: &str) -> SessionLimits {
        let mut cascade = Cascade::new();
        cascade.push(hylla_config::Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", ms),
                // Every program here prints after the resize, so its repaint
                // ends near the hold; the limit only bounds one that is silent.
                ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "10000"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        SessionLimits::declared(&cascade).expect("a whole declaration")
    }

    // Named apart from the unix tests' own `Printed`, the screen they record.
    use crate::modules::pty::Printed as Counted;

    /// How long [`wait_for_answer`] took from a resize that left `printed` at
    /// `at_resize`, failing loudly past 10 s rather than hanging the suite.
    async fn answered_after(
        at_resize: u64,
        hold: Duration,
        wait_limit: Duration,
        printed: Option<&Counted>,
    ) -> (bool, Duration) {
        let after = Resized {
            at: tokio::time::Instant::now(),
            printed: at_resize,
        };
        let answered = tokio::time::timeout(
            Duration::from_secs(10),
            wait_for_answer(after, hold, wait_limit, printed),
        )
        .await
        .expect("the wait ends");
        (answered, after.at.elapsed())
    }

    /// A program that prints all the time, from before the hold ends, still
    /// has the whole hold: output alone never cuts it short.
    #[tokio::test]
    async fn a_program_printing_all_the_time_still_has_the_whole_hold() {
        let printed = std::sync::Arc::new(Counted::default());
        printed.mark();
        let at_resize = printed.count();
        let printer = printed.clone();
        let printing = tokio::spawn(async move {
            loop {
                printer.mark();
                tokio::time::sleep(ms(5)).await;
            }
        });
        let (answered, took) = answered_after(at_resize, ms(200), ms(60_000), Some(&printed)).await;
        printing.abort();
        assert_eq!((answered, took >= ms(200)), (true, true), "{took:?}");
    }

    /// A count that rises only after the hold is waited for past the hold,
    /// and the wait ends when it rises, not at the limit.
    #[tokio::test]
    async fn a_program_that_answers_after_the_hold_ends_the_wait_when_it_does() {
        let printed = std::sync::Arc::new(Counted::default());
        let printer = printed.clone();
        let late = tokio::spawn(async move {
            tokio::time::sleep(ms(150)).await;
            printer.mark();
        });
        let (answered, took) = answered_after(0, ms(20), ms(60_000), Some(&printed)).await;
        late.abort();
        assert_eq!((answered, took >= ms(150)), (true, true), "{took:?}");
    }

    /// A count that never rises is waited for only to the limit.
    #[tokio::test]
    async fn a_program_that_never_answers_is_waited_for_only_to_the_limit() {
        let printed = Counted::default();
        let (answered, took) = answered_after(0, ms(20), ms(150), Some(&printed)).await;
        assert_eq!((answered, took >= ms(150)), (false, true), "{took:?}");
    }

    /// A count already at the baseline it is given, never rising, does not
    /// end the wait: it runs past the hold to the limit. The baseline is
    /// supplied here; the grow boundary is tested below with a real session.
    #[tokio::test]
    async fn a_count_equal_to_the_baseline_does_not_end_the_wait() {
        let printed = Counted::default();
        printed.mark();
        let baseline = printed.count();
        let (answered, took) = answered_after(baseline, ms(20), ms(150), Some(&printed)).await;
        assert_eq!((answered, took >= ms(150)), (false, true), "{took:?}");
    }

    /// A count already past its baseline before the wait is first polled
    /// ends the wait at the hold: the wait compares with the baseline it is
    /// given, not with the count when it starts.
    #[tokio::test]
    async fn a_count_past_the_baseline_before_the_first_poll_ends_the_wait_at_the_hold() {
        let printed = Counted::default();
        let baseline = printed.count();
        printed.mark();
        let (answered, took) = answered_after(baseline, ms(20), ms(60_000), Some(&printed)).await;
        assert_eq!((answered, took >= ms(20)), (true, true), "{took:?}");
    }

    /// A program on a real terminal that prints one chunk per line typed into
    /// it, once it has said it is ready, and nothing else. Echo is off, so a
    /// typed line is never a second chunk.
    #[cfg(unix)]
    fn one_chunk_per_line(
        id: u32,
    ) -> (
        crate::modules::pty::test_support::Spawned,
        RemoteSession,
        std::sync::Arc<Counted>,
    ) {
        let mut program = portable_pty::CommandBuilder::new("/bin/sh");
        program.arg("-c");
        program.arg("stty -echo; echo ready; while read -r line; do printf %s \"$line\"; done");
        let spawned = crate::modules::pty::test_support::spawn(
            id,
            program,
            tauri::ipc::Channel::new(|_| Ok(())),
        );
        let remote = crate::modules::pty::remote_attach(id)
            .expect("a shared session")
            .session;
        let output = remote.output().expect("a live session");
        counted_past(&output, 0);
        (spawned, remote, output)
    }

    /// Blocks until `output` counts past `seen`, then a moment more for any
    /// chunk still on its way, and answers the count then.
    #[cfg(unix)]
    fn counted_past(output: &Counted, seen: u64) -> u64 {
        let deadline = Instant::now() + Duration::from_secs(10);
        while output.count() <= seen {
            assert!(Instant::now() < deadline, "no output counted past {seen}");
            std::thread::sleep(ms(5));
        }
        std::thread::sleep(ms(100));
        output.count()
    }

    /// The production wait on a real grow: whether it ended before the limit,
    /// and how long after the grow's resize call it ended.
    #[cfg(unix)]
    async fn waited(
        grown: &Grown,
        hold: Duration,
        wait_limit: Duration,
        output: &Counted,
    ) -> (bool, Duration) {
        let answered = tokio::time::timeout(
            Duration::from_secs(10),
            wait_for_answer(Resized::after(grown), hold, wait_limit, Some(output)),
        )
        .await
        .expect("the wait ends");
        (answered, grown.at().elapsed())
    }

    /// Output the reader counted before the resize call is in the grow's
    /// baseline, so it never ends the wait. The grow is held in its sizing
    /// turn just before the resize call while the program prints and the
    /// reader counts it; then the grow goes on. With the program silent
    /// after that, the wait runs to the limit.
    #[cfg(unix)]
    #[tokio::test]
    async fn output_counted_before_the_resize_call_is_in_the_grow_baseline() {
        let _fresh = fresh();
        let id = pty();
        let (_spawned, remote, output) = one_chunk_per_line(id);
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        crate::modules::pty::hold_next_grow(id, move || {
            let _ = held_tx.send(());
            // Goes on when told, or once the test is gone.
            let _ = go_rx.recv();
        });
        let grower = remote.clone();
        let growing = std::thread::spawn(move || grower.grow());
        held_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the grow reaches its resize call");
        let before = output.count();
        remote.write(b"old size\n").expect("typed");
        let counted = counted_past(&output, before);
        let _ = go_tx.send(());
        let grown = growing.join().expect("the grow runs").expect("grown");

        let (answered, took) = waited(&grown, ms(20), ms(300), &output).await;
        remote.restore(grown).expect("restored");

        assert_eq!(
            (grown.printed() >= counted, answered, took >= ms(300)),
            (true, false, true),
            "baseline {} counted {counted} took {took:?}",
            grown.printed()
        );
    }

    /// Output the reader counts after the grow returned, even before the
    /// wait is first polled, ends the wait at the hold, well before the limit.
    #[cfg(unix)]
    #[tokio::test]
    async fn output_counted_after_the_grow_returned_ends_the_wait_at_the_hold() {
        let _fresh = fresh();
        let id = pty();
        let (_spawned, remote, output) = one_chunk_per_line(id);
        let grown = remote.grow().expect("grown");
        remote.write(b"late\n").expect("typed");
        counted_past(&output, grown.printed());

        let (answered, took) = waited(&grown, ms(20), ms(5_000), &output).await;
        remote.restore(grown).expect("restored");

        assert_eq!(
            (answered, took >= ms(20), took < ms(5_000)),
            (true, true, true),
            "{took:?}"
        );
    }

    /// A session already closed has no output to count, and keeps the hold
    /// alone.
    #[tokio::test]
    async fn a_closed_session_ends_the_wait_at_the_hold() {
        let printed = RemoteSession::closed(1).output();
        let (answered, took) = answered_after(0, ms(20), ms(60_000), printed.as_deref()).await;
        assert_eq!(
            (printed.is_none(), answered, took >= ms(20)),
            (true, true, true),
            "{took:?}"
        );
    }

    /// A wait limit under the hold is refused by name, never cut to the hold.
    #[test]
    fn a_repaint_wait_limit_under_the_hold_is_refused() {
        // Reading the declaration keeps its typing hold, which a launch does not find.
        let _fresh = fresh();
        let mut cascade = Cascade::new();
        cascade.push(hylla_config::Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "99"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        let refused = SessionLimits::declared(&cascade).expect_err("refused");
        assert!(
            matches!(
                &refused,
                RemoteError::InvalidLimit { key: REPAINT_WAIT_LIMIT_KEY, value, .. } if value == "99"
            ),
            "{refused}"
        );
    }

    /// DL-529: the phone's note tells its reader older output is still on the
    /// computer, so a replay is marked cut only while that is true. One that
    /// dropped output and then had the screen and its history cleared is not:
    /// the computer holds nothing older either.
    #[cfg(unix)]
    #[test]
    fn a_replay_is_marked_cut_only_while_the_computer_holds_older_output() {
        let _fresh = fresh();
        let limits = holding_repaints_for("1");
        let marked = |bytes: &[u8], truncated: bool| {
            limits
                .replay(&Replay {
                    bytes: bytes.to_vec(),
                    truncated,
                    sizes: Vec::new(),
                })
                .truncated
        };

        assert_eq!(
            (
                marked(b"line 9000\r\nline 9001\r\n", true),
                marked(b"line 9000\r\n\x1b[H\x1b[2J\x1b[3J% ", true),
                marked(b"line 1\r\n", false),
            ),
            (true, false, false),
        );
    }

    /// A viewer whose stream is dropped while its repaint holds the terminal a
    /// row taller (the phone hung up): the terminal still comes back to its
    /// size, and the program redraws at it.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stream_dropped_mid_repaint_still_restores_the_size() {
        let _fresh = fresh();
        use crate::modules::pty::test_support::REDRAWN_AT_ITS_SIZE;
        use crate::modules::pty::{live_size, remote_attach};
        const PTY: u32 = 9312;
        let (spawned, printed) = cut_listener(PTY);
        let ready = shows(&printed, b"ready-42").await;
        let limits = holding_repaints_for("300");
        let viewer = remote_attach(PTY).expect("a shared session");

        let dropped = tokio::time::timeout(
            Duration::from_millis(100),
            limits.repaint_after(&viewer.session, &viewer.replay),
        )
        .await
        .is_err();
        let mid_hold = live_size(PTY);
        let redrawn = shows(&printed, REDRAWN_AT_ITS_SIZE).await;

        assert_eq!(
            (
                ready,
                dropped,
                mid_hold,
                live_size(PTY),
                redrawn,
                spawned.alive()
            ),
            (true, true, Some((80, 25)), Some((80, 24)), true, true),
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_second_viewer_mid_repaint_leaves_the_terminal_at_its_size() {
        let _fresh = fresh();
        use crate::modules::pty::test_support::REDRAWN_AT_ITS_SIZE;
        use crate::modules::pty::{live_size, remote_attach};
        const PTY: u32 = 9311;
        let (spawned, screen) = cut_listener(PTY);
        let ready = shows(&screen, b"ready-42").await;
        // Long enough for the second viewer to land inside it.
        let limits = holding_repaints_for("500");
        let first = remote_attach(PTY).expect("a shared session");
        let second = remote_attach(PTY).expect("a shared session");
        let cut = (
            first.replay.cut_on_alternate_screen(),
            second.replay.cut_on_alternate_screen(),
        );

        let late = async {
            let deadline = Instant::now() + Duration::from_secs(5);
            while live_size(PTY) != Some((80, 25)) && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let grown = live_size(PTY);
            limits.repaint_after(&second.session, &second.replay).await;
            grown
        };
        let ((), grown) = tokio::join!(limits.repaint_after(&first.session, &first.replay), late);
        let redrawn = shows(&screen, REDRAWN_AT_ITS_SIZE).await;
        let printed = screen.lock().unwrap().clone();

        assert_eq!(
            (ready, cut, grown, live_size(PTY), redrawn, spawned.alive()),
            (
                true,
                (true, true),
                Some((80, 25)),
                Some((80, 24)),
                true,
                true
            ),
            "program ends {:?}",
            String::from_utf8_lossy(&printed[printed.len().saturating_sub(200)..]),
        );
    }

    /// Runs `meanwhile` once a repaint has made the terminal `grown`, waits
    /// for the repaint to end, and answers the size `meanwhile` found.
    #[cfg(unix)]
    async fn during_a_repaint(
        pty: u32,
        grown: (u16, u16),
        meanwhile: impl FnOnce() + Send + 'static,
    ) -> Option<(u16, u16)> {
        use crate::modules::pty::{live_size, remote_attach};
        // Long enough for `meanwhile` to land inside it.
        let limits = holding_repaints_for("500");
        let viewer = remote_attach(pty).expect("a shared session");
        let resize_mid_hold = async {
            let deadline = Instant::now() + Duration::from_secs(5);
            while live_size(pty) != Some(grown) && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let found = live_size(pty);
            tokio::task::spawn_blocking(meanwhile)
                .await
                .expect("the resize runs");
            found
        };
        let ((), found) = tokio::join!(
            limits.repaint_after(&viewer.session, &viewer.replay),
            resize_mid_hold
        );
        found
    }

    /// The desktop window resized while a repaint holds the terminal a row
    /// taller: that size is the one the program must end at, so the repaint
    /// leaves it rather than putting back the size from before.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_desktop_resize_during_a_repaint_is_the_size_it_ends_at() {
        let _fresh = fresh();
        use crate::modules::pty::live_size;
        use crate::modules::pty::test_support::desktop_resize;
        const PTY: u32 = 9313;
        let (spawned, printed) = cut_listener(PTY);
        let ready = shows(&printed, b"ready-42").await;

        let found = during_a_repaint(PTY, (80, 25), || {
            desktop_resize(PTY, 100, 30).expect("the desktop resizes");
        })
        .await;
        let redrawn = shows(&printed, b"resized-100x30").await;

        assert_eq!(
            (ready, found, live_size(PTY), redrawn, spawned.alive()),
            (true, Some((80, 25)), Some((100, 30)), true, true),
        );
    }

    /// The phone that holds the terminal saying its screen changed while a
    /// repaint holds the terminal a row taller: the terminal ends at that
    /// screen, not at the size from before the repaint.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_owning_phones_size_during_a_repaint_is_the_size_it_ends_at() {
        let _fresh = fresh();
        use crate::modules::pty::live_size;
        const PTY: u32 = 9314;
        const CONNECTION: u64 = 9314;
        let (spawned, printed) = cut_listener(PTY);
        let ready = shows(&printed, b"ready-42").await;
        let me = phone(CONNECTION);
        phone_size(PTY, &me, 43, 28);
        let took = claim_at(PTY, &me, HOLD, Instant::now());
        let owned = live_size(PTY);

        let turned = me.clone();
        let found = during_a_repaint(PTY, (43, 29), move || {
            phone_size(PTY, &turned, 50, 30);
        })
        .await;
        let ended = live_size(PTY);
        release(PTY, CONNECTION);

        assert_eq!(
            (ready, took, owned, found, ended, spawned.alive()),
            (
                true,
                Ok(()),
                Some((43, 28)),
                Some((43, 29)),
                Some((50, 30)),
                true
            ),
        );
    }

    /// Size follows control, not the typing floor: a phone's screen is kept
    /// from the moment it is said, used only once that phone takes the
    /// terminal, still reported after its typing has gone quiet, and given
    /// back the moment the desktop takes it.
    #[test]
    fn the_size_is_the_screen_of_whoever_took_the_terminal_last() {
        let fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        let _heard = Heard::listening(&fresh);
        remember_hold(HOLD);
        let me = phone(6);

        phone_size(id, &me, 43, 28);
        let said_only = sized_by(id);
        let mac_before = desktop_resize_held(id, 100, 30);
        assert_eq!(claim_at(id, &me, HOLD, t0), Ok(()));
        let taken = sized_by(id);
        let mac_while_phone = desktop_resize_held(id, 120, 40);
        let quiet = owner_of_at(id, t0 + Duration::from_secs(9))
            .map(|o| (o.holder, o.owner.map(|h| h.connection), sized_by(id)));
        typed_locally_at(id, t0 + Duration::from_secs(9), Some(HOLD)).expect("the desktop types");
        let given_back = sized_by(id);
        let mac_after = desktop_resize_held(id, 120, 40);

        assert_eq!(
            (
                said_only,
                mac_before,
                taken,
                mac_while_phone,
                quiet,
                given_back,
                mac_after
            ),
            (
                None,
                false,
                Some((6, 43, 28)),
                true,
                Some((None, Some(6), Some((6, 43, 28)))),
                None,
                false,
            ),
        );
        release(id, 6);
        release(id, DESKTOP_CONNECTION);
    }

    /// A phone that goes away holding the size must not leave the desktop
    /// drawing a phone-shaped terminal.
    #[test]
    fn a_phone_that_goes_away_gives_the_size_back() {
        let _fresh = fresh();
        let id = pty();
        let me = phone(8);
        phone_size(id, &me, 43, 28);
        assert_eq!(claim_at(id, &me, HOLD, Instant::now()), Ok(()));
        let held = sized_by(id).is_some();

        release(id, 8);

        assert_eq!(
            (held, sized_by(id), desktop_resize_held(id, 1, 1)),
            (true, None, false)
        );
    }

    /// This label reaches a reader as free text inside a refusal string, and the
    /// view that maps it onto a word a person recognises can only match on the
    /// word itself. A rename here leaves both suites green and shows the phone's
    /// reader the raw Rust label, so the two files are tied from this side — the
    /// side that owns the name.
    #[test]
    fn a_reader_maps_the_desktops_own_label_onto_its_own_word() {
        let view = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../src/modules/terminal/lib/terminalOwner.ts");
        let source = std::fs::read_to_string(&view).expect("the view that reads the label");

        assert!(
            source.contains(&format!(
                "export const DESKTOP_DEVICE = {DESKTOP_DEVICE:?};"
            )),
            "{} must declare DESKTOP_DEVICE as {DESKTOP_DEVICE:?}",
            view.display()
        );
    }

    /// The quoted names in the TypeScript array literal `const <name>` opens
    /// in `source`; `None` when `source` declares no such array.
    fn ts_string_array(source: &str, name: &str) -> Option<Vec<String>> {
        let at = source.find(&format!("const {name}"))?;
        let rest = &source[at..];
        let open = rest.find("= [")? + "= [".len();
        let close = open + rest[open..].find(']')?;
        Some(
            rest[open..close]
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| item.trim_matches('"').to_owned())
                .collect(),
        )
    }

    /// The array reader takes each quoted name, and no name from beyond the
    /// array or from another one.
    #[test]
    fn the_array_reader_takes_only_the_named_arrays_names() {
        let source = "const OTHER = [\"x\"];\nconst HELD_FOR: readonly string[] = [\n  \"typing\",\n  \"opened\",\n] satisfies readonly HeldFor[];\nconst AFTER = [\"y\"];";
        assert_eq!(
            (
                ts_string_array(source, "HELD_FOR"),
                ts_string_array(source, "MISSING")
            ),
            (Some(vec!["typing".to_owned(), "opened".to_owned()]), None)
        );
    }

    /// The views read why a refusal holds them off from its `held_for` field
    /// and know only the reasons in their `HELD_FOR` list, so that list is
    /// tied to every reason this side writes, both ways, from here, the side
    /// that owns the reasons: a reason the views lack would read as no hold,
    /// and one this side never writes is dead.
    #[test]
    fn the_views_know_every_reason_a_refusal_carries() {
        const EVERY: [HeldWhy; 2] = [HeldWhy::Typing, HeldWhy::Opened];
        // A new reason fails to build here until it joins EVERY.
        let _ = |why: HeldWhy| match why {
            HeldWhy::Typing => EVERY[0],
            HeldWhy::Opened => EVERY[1],
        };
        let view = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../src/modules/sidebar/lib/desktopSession.ts");
        let source = std::fs::read_to_string(&view).expect("the view that reads a refusal");
        let mut listed = ts_string_array(&source, "HELD_FOR")
            .unwrap_or_else(|| panic!("{} declares no HELD_FOR list", view.display()));
        listed.sort_unstable();
        let mut written: Vec<String> = EVERY.map(|why| why.field().to_owned()).to_vec();
        written.sort_unstable();
        assert_eq!(
            (listed, source.contains("held_for=")),
            (written, true),
            "{} must read held_for and list exactly the reasons this side writes",
            view.display()
        );
    }

    /// A zero kept as the desktop's size is applied to the PTY later, by
    /// `give_back`, where there is no caller left to refuse it — so it is refused
    /// where it would be kept, and the real size it would have replaced survives.
    #[test]
    fn a_zero_is_never_kept_as_the_size_the_desktop_comes_back_to() {
        let _fresh = fresh();
        let id = pty();
        let me = phone(9);
        phone_size(id, &me, 43, 28);
        assert_eq!(claim_at(id, &me, HOLD, Instant::now()), Ok(()));
        let real = desktop_resize_held(id, 120, 40);

        let no_cols = desktop_resize_held(id, 0, 40);
        let no_rows = desktop_resize_held(id, 120, 0);

        release(id, 9);
        assert_eq!(
            (real, no_cols, no_rows, desktop_resize_held(id, 1, 1)),
            (true, false, false, false),
            "a phone gone gives the terminal back, so nothing holds a size now"
        );
    }

    /// Nothing to announce with no link declared: one end holds everything it
    /// can see, and a cursor over it would be noise.
    #[test]
    fn an_undeclared_hold_announces_nothing() {
        let fresh = fresh();
        let id = pty();
        let heard = Heard::listening(&fresh);

        typed_locally_at(id, Instant::now(), None).expect("the desktop types");

        assert_eq!(heard.about(id), Vec::new());
        release(id, DESKTOP_CONNECTION);
    }

    /// Two connections claiming at once must leave the size on whoever ended up
    /// holding it. Nothing types again to correct it: the next thing the loser's
    /// screen does is size the terminal for a side that is not using it.
    /// Same instrument as its sibling below: contention on the size map is what
    /// makes the window wide enough to be caught rather than merely to exist.
    #[test]
    fn concurrent_claims_leave_the_size_on_whoever_ends_up_holding_it() {
        let _fresh = fresh();
        remember_hold(HOLD);
        let contending = std::sync::atomic::AtomicBool::new(true);
        let mut split = 0;
        std::thread::scope(|noise| {
            noise.spawn(|| {
                while contending.load(Ordering::Relaxed) {
                    drop(sizing());
                }
            });
            // Zero only as the CLAIM's hold, so neither side is ever held off
            // and both reach the size change: the race is the point, not the
            // floor.
            for _ in 0..400 {
                let id = pty();
                let (a, b) = (phone(1), phone(2));
                phone_size(id, &a, 40, 10);
                phone_size(id, &b, 90, 30);

                let gate = std::sync::Barrier::new(2);
                std::thread::scope(|s| {
                    s.spawn(|| {
                        gate.wait();
                        claim(id, &a, Duration::ZERO)
                    });
                    s.spawn(|| {
                        gate.wait();
                        claim(id, &b, Duration::ZERO)
                    });
                });

                if holder_of(id).map(|h| h.connection) != sized_by(id).map(|(c, ..)| c) {
                    split += 1;
                }
                release(id, 1);
                release(id, 2);
            }
            contending.store(false, Ordering::Relaxed);
        });
        assert_eq!(split, 0, "of 400 concurrent pairs");
    }

    /// A screen said while the other side is taking the terminal must not land
    /// after it. The sayer HELD it when it spoke, so a holder read outside the
    /// write leaves the terminal sized to the side that just lost it, and
    /// nothing types again to correct that.
    ///
    /// The contender is the instrument. Left to chance the window is 3 pairs in
    /// 20_000 — real, and far too rare for a test to be a net; holding the size
    /// map against both racers puts the take mid-flight where the say lands.
    #[test]
    fn a_screen_said_as_the_other_side_takes_over_leaves_the_size_on_the_taker() {
        let _fresh = fresh();
        remember_hold(HOLD);
        let contending = std::sync::atomic::AtomicBool::new(true);
        let mut split = 0;
        std::thread::scope(|noise| {
            noise.spawn(|| {
                while contending.load(Ordering::Relaxed) {
                    drop(sizing());
                }
            });
            for _ in 0..400 {
                let id = pty();
                let (a, b) = (phone(1), phone(2));
                phone_size(id, &a, 40, 10);
                phone_size(id, &b, 90, 30);
                // Zero as the claim's hold, so b never holds a off: the race is
                // the point, not the floor.
                claim(id, &b, Duration::ZERO).expect("b takes it first");

                let gate = std::sync::Barrier::new(2);
                std::thread::scope(|s| {
                    s.spawn(|| {
                        gate.wait();
                        claim(id, &a, Duration::ZERO)
                    });
                    s.spawn(|| {
                        gate.wait();
                        phone_size(id, &b, 91, 31);
                    });
                });

                if holder_of(id).map(|h| h.connection) != sized_by(id).map(|(c, ..)| c) {
                    split += 1;
                }
                release(id, 1);
                release(id, 2);
            }
            contending.store(false, Ordering::Relaxed);
        });
        assert_eq!(split, 0, "of 400 concurrent say-and-take pairs");
    }

    /// Contention on every lock the word passes through, so the window between
    /// deciding the holder and naming it is wide enough for a test to be a net
    /// rather than merely wide enough to exist.
    fn contended(run: impl Fn() -> usize) -> usize {
        let contending = std::sync::atomic::AtomicBool::new(true);
        let split = std::thread::scope(|noise| {
            noise.spawn(|| {
                while contending.load(Ordering::Relaxed) {
                    drop(sizing());
                }
            });
            noise.spawn(|| {
                while contending.load(Ordering::Relaxed) {
                    drop(typists());
                }
            });
            noise.spawn(|| {
                while contending.load(Ordering::Relaxed) {
                    drop(WATCH.lock().unwrap_or_else(PoisonError::into_inner));
                }
            });
            let split = run();
            contending.store(false, Ordering::Relaxed);
            split
        });
        split
    }

    /// Both ends keep the LAST word they were sent, so a word built after its
    /// holder's lock was released is a wrong view that nothing corrects: the
    /// loser reads `owner` as itself and draws "Yours" instead of the blur, and
    /// `followOwner` snaps the desktop's grid to the `size` the loser read at its
    /// own moment — a column count the PTY is not at.
    #[test]
    fn the_last_word_of_a_race_between_two_phones_names_whoever_ended_up_holding_it() {
        let fresh = fresh();
        remember_hold(HOLD);
        let heard = Heard::listening(&fresh);
        let inverted = contended(|| {
            let mut inverted = 0;
            for _ in 0..400 {
                let id = pty();
                let (a, b) = (phone(1), phone(2));
                let gate = std::sync::Barrier::new(2);
                // Zero as the hold, so neither side is ever held off and both
                // reach the word: the race is the point, not the floor.
                std::thread::scope(|s| {
                    s.spawn(|| {
                        gate.wait();
                        claim(id, &a, Duration::ZERO)
                    });
                    s.spawn(|| {
                        gate.wait();
                        claim(id, &b, Duration::ZERO)
                    });
                });
                if heard.last_about(id) != holder_of(id).map(|h| h.connection) {
                    inverted += 1;
                }
                release(id, 1);
                release(id, 2);
            }
            inverted
        });
        assert_eq!(inverted, 0, "of 400 concurrent pairs, last word vs holder");
    }

    /// The desktop's own keystrokes reach the same maps by their own path, and
    /// that path emits its own word. A Mac and a phone typing at once must not
    /// leave the Mac drawing a terminal a phone holds, or sized to its screen.
    #[test]
    fn the_last_word_of_a_race_between_the_desktop_and_a_phone_names_the_holder() {
        let fresh = fresh();
        remember_hold(HOLD);
        let heard = Heard::listening(&fresh);
        let inverted = contended(|| {
            let mut inverted = 0;
            for _ in 0..400 {
                let id = pty();
                let it = phone(3);
                let gate = std::sync::Barrier::new(2);
                std::thread::scope(|s| {
                    s.spawn(|| {
                        gate.wait();
                        claim(id, &it, Duration::ZERO)
                    });
                    s.spawn(|| {
                        gate.wait();
                        // A phone that typed holds the desktop off for nothing.
                        typed_locally_at(id, Instant::now(), Some(HOLD)).expect("the desktop types")
                    });
                });
                if heard.last_about(id) != holder_of(id).map(|h| h.connection) {
                    inverted += 1;
                }
                release(id, 3);
                release(id, DESKTOP_CONNECTION);
            }
            inverted
        });
        assert_eq!(
            inverted, 0,
            "of 400 concurrent desktop-and-phone pairs, last word vs holder"
        );
    }

    /// A phone saying its screen, and a link going away, each emit their own
    /// word, so each is the same race from another side: a say or a release that
    /// names a holder after its lock is gone can land after the word of the claim
    /// that took the terminal.
    #[test]
    fn the_last_word_of_a_race_with_a_screen_said_or_a_link_lost_names_the_holder() {
        let fresh = fresh();
        remember_hold(HOLD);
        let heard = Heard::listening(&fresh);
        let inverted = contended(|| {
            let mut inverted = 0;
            for _ in 0..400 {
                let (said, lost) = (pty(), pty());
                let (a, b) = (phone(1), phone(2));
                phone_size(said, &b, 90, 30);
                claim(said, &b, Duration::ZERO).expect("b takes the said one first");
                claim(lost, &b, Duration::ZERO).expect("b takes the lost one first");

                let gate = std::sync::Barrier::new(4);
                std::thread::scope(|s| {
                    s.spawn(|| {
                        gate.wait();
                        claim(said, &a, Duration::ZERO)
                    });
                    s.spawn(|| {
                        gate.wait();
                        phone_size(said, &b, 91, 31);
                    });
                    s.spawn(|| {
                        gate.wait();
                        claim(lost, &a, Duration::ZERO)
                    });
                    s.spawn(|| {
                        gate.wait();
                        release(lost, 2);
                    });
                });

                for id in [said, lost] {
                    if heard.last_about(id) != holder_of(id).map(|h| h.connection) {
                        inverted += 1;
                    }
                    release(id, 1);
                    release(id, 2);
                }
            }
            inverted
        });
        assert_eq!(
            inverted, 0,
            "of 800 concurrent say-or-lose words, last word vs holder"
        );
    }

    /// The word as the views parse it. A renamed or dropped field leaves the
    /// side that does not own the terminal with no size to follow, silently.
    #[test]
    fn the_word_carries_the_size_under_the_names_the_views_read() {
        let word = Ownership {
            pty: 3,
            holder: None,
            hold_ms: 400,
            owner: None,
            size: Some(Screen { cols: 43, rows: 28 }),
        };

        assert_eq!(
            serde_json::to_value(&word).expect("the word serializes"),
            serde_json::json!({
                "pty": 3,
                "holder": null,
                "holdMs": 400,
                "owner": null,
                "size": {"cols": 43, "rows": 28},
            }),
        );
    }

    #[test]
    fn release_frees_only_the_side_that_typed_last() {
        let _fresh = fresh();
        let id = pty();
        let t0 = Instant::now();
        assert_eq!(claim_at(id, &phone(1), HOLD, t0), Ok(()));
        assert_eq!(
            claim_at(id, &phone(2), HOLD, t0 + Duration::from_secs(5)),
            Ok(())
        );

        release(id, 1);
        let after_stale = holder_of(id).map(|h| h.connection);
        release(id, 2);
        // The floor is free at once; the terminal stays the phone's (DL-660).
        let still = holder_of(id).map(|h| h.connection);
        let next = claim_at(id, &phone(3), HOLD, t0 + Duration::from_millis(5_001));

        assert_eq!((after_stale, still, next), (Some(2), Some(2), Ok(())));
    }

    /// A test that changes the remote module's state without its turn is
    /// named by the next turn taken, so it cannot quietly share a process
    /// with another; and a turn put back leaves nothing for the next to find.
    /// The changes are made under a turn and checked by the very check
    /// `fresh()` runs, so no other test ever sees them.
    #[test]
    fn a_change_made_without_a_turn_is_named_and_every_turn_puts_all_back() {
        let turn = fresh();
        let id = pty();
        let me = phone(1);
        // A number no server mints: a server task still ending after the
        // last test's turn drops its own connection's row, and the counter
        // starts at 1 again for every test.
        let unminted = u64::MAX - 1;
        std::mem::forget(super::super::presence::join(
            super::super::presence::LiveConnection {
                connection: unminted,
                device_id: "01".to_owned(),
                label: "a phone".to_owned(),
            },
        ));
        super::super::presence::on_change(Box::new(|_| {}));
        std::mem::forget(super::super::requests::ask(
            "a phone".to_owned(),
            "ff".to_owned(),
            "000 000".to_owned(),
        ));
        super::super::requests::on_change(Box::new(|_| {}));
        super::super::rpc::viewed_without_a_shell(id, 1);
        std::mem::forget(Repainting::start(id).expect("no repaint is under way"));
        next_connection();
        on_owner_change(Box::new(|_| {}));
        remember_hold(HOLD);
        phone_size(id, &me, 80, 24);
        assert_eq!(claim_at(id, &me, HOLD, Instant::now()), Ok(()));
        IN_DAEMON
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(id);

        let named = std::panic::catch_unwind(super::super::testing::refuse_touched)
            .expect_err("the check found nothing changed")
            .downcast::<String>()
            .map(|said| *said)
            .unwrap_or_default();
        drop(turn);
        // Panics, naming what is left, unless the dropped turn put it all back.
        let _again = fresh();

        let every = [
            "presence::PRESENT",
            "presence::NOTIFY",
            "requests::WAITING",
            "requests::NOTIFY",
            "rpc::pty::ATTACHED",
            "rpc::pty::OPENED_BY",
            "share::REPAINTING",
            "share::NEXT_CONNECTION",
            "share::WATCH",
            "share::HOLD",
            "share::TYPISTS",
            "share::KEPT",
            "share::IN_DAEMON",
            "share::SIZING",
            "awake::AWAKE",
        ];
        assert!(
            named.contains(&format!("changed {} without", every.join(", "))),
            "{named}"
        );
    }
}
