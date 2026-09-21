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

use super::server::RemoteError;
use crate::modules::pty::fanout::Replay;
use crate::modules::pty::{RemoteSession, RemoteWriteError};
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

/// The declared filters every remote view of a desktop session runs through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SessionLimits {
    osc: OscPolicy,
    hold_max: usize,
    typing_hold: Duration,
    typing_wait_limit: Duration,
    typing_queue_max: usize,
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
        Ok(Self {
            osc: OscPolicy {
                selectors: selectors.into(),
                max_bytes: positive(cascade, OSC_MAX_BYTES_KEY)?,
            },
            hold_max: positive(cascade, REPLY_HOLD_MAX_KEY)?,
            typing_hold,
            typing_wait_limit: Duration::from_millis(
                positive(cascade, TYPING_WAIT_LIMIT_KEY)? as u64
            ),
            typing_queue_max: positive(cascade, TYPING_QUEUE_MAX_KEY)?,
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
    /// string the snapshot left open into the stream that continues it.
    pub(super) fn replay(&self, replay: &Replay) -> CleanReplay {
        let mut sanitizer = OutputSanitizer::new(self.osc.clone());
        let mut bytes = Vec::with_capacity(replay.bytes.len());
        sanitizer.process(&replay.bytes, &mut bytes);
        CleanReplay {
            truncated: replay.truncated,
            bytes,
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

pub(super) struct CleanReplay {
    pub truncated: bool,
    pub bytes: Vec<u8>,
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
}

/// One terminal's holder as both ends draw it. `hold_ms` rides along because
/// the view of a session someone ELSE holds DECAYS: only a holder still typing
/// renews it, so a link that dies cannot leave the other end dimmed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ownership {
    pub pty: u32,
    /// None means nobody holds it: either side may type with no wait at all.
    pub holder: Option<Holder>,
    pub hold_ms: u64,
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
/// number §1 requires the user to declare.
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
}

/// `session_held:` leads, and the wait is machine-readable, so the refused
/// side resends itself instead of surfacing a refusal anyone must clear.
impl std::fmt::Display for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "session_held: pty {} is being typed on by {:?} (connection {}); retry_after_ms={}",
            self.id,
            self.holder.device,
            self.holder.connection,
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
    let mut typists = typists();
    if let Some(typist) = typists.get(&id) {
        if typist.holder.connection != me.connection {
            let quiet = now.saturating_duration_since(typist.last);
            if quiet < hold {
                return Err(Held {
                    id,
                    holder: typist.holder.clone(),
                    retry_after: hold - quiet,
                });
            }
        }
    }
    let word = mark(&mut typists, id, me, now, Some(hold));
    drop(typists);
    if let Some(word) = word {
        tell(word);
    }
    Ok(())
}

/// Sets `me` as the holder and answers what the other end is owed: a word on a
/// change, and a renewal once the last one is half a hold old — half, because
/// the other end's view decays after a whole one. The word is returned rather
/// than sent, so the caller sends it with the map unlocked: a watcher reaching
/// back in would deadlock, and this one crosses into the host's emitter.
/// `hold` is None only where no bind is declared, and then nothing is
/// announced: with no link there is no second end, and the one end holds
/// everything it can see.
fn mark(
    typists: &mut HashMap<u32, Typist>,
    id: u32,
    me: &Holder,
    now: Instant,
    hold: Option<Duration>,
) -> Option<Ownership> {
    let before = typists.get(&id);
    let changed = before.is_none_or(|t| t.holder != *me);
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
        },
    );
    match (told, hold) {
        (true, Some(hold)) => Some(ownership(id, Some(me.clone()), hold)),
        _ => None,
    }
}

fn ownership(pty: u32, holder: Option<Holder>, hold: Duration) -> Ownership {
    Ownership {
        pty,
        holder,
        hold_ms: hold.as_millis() as u64,
    }
}

/// Who holds `id` NOW, or None for a session whose holder has gone quiet past
/// the declared hold — quiet that long is free, which is exactly what `claim`
/// would find. A view reads this on mount so it does not wait for a keystroke
/// to learn where it stands.
pub fn owner_of(id: u32) -> Option<Ownership> {
    owner_of_at(id, Instant::now())
}

fn owner_of_at(id: u32, now: Instant) -> Option<Ownership> {
    let hold = declared_hold()?;
    let typists = typists();
    let typist = typists.get(&id)?;
    (now.saturating_duration_since(typist.last) < hold)
        .then(|| ownership(id, Some(typist.holder.clone()), hold))
}

/// The machine's own keystrokes, which never travel through `claim` because
/// nothing may delay or refuse the keyboard the user is sitting at.
pub(crate) fn typed_locally(id: u32) {
    typed_locally_at(id, Instant::now(), declared_hold());
}

fn typed_locally_at(id: u32, now: Instant, hold: Option<Duration>) {
    let me = Holder {
        device: DESKTOP_DEVICE.to_owned(),
        connection: DESKTOP_CONNECTION,
    };
    let mut typists = typists();
    let word = mark(&mut typists, id, &me, now, hold);
    drop(typists);
    if let Some(word) = word {
        tell(word);
    }
}

/// The desktop taking a terminal by pointer rather than by keystroke. It goes
/// through the local path deliberately: a click at the machine the user is
/// sitting at carries the same authority its keyboard does, so nothing may
/// refuse or delay it.
pub fn take(id: u32) {
    typed_locally(id);
}

#[cfg(test)]
fn holder_of(id: u32) -> Option<Holder> {
    typists().get(&id).map(|t| t.holder.clone())
}

/// Frees `id` only if `connection` still typed on it last: a session another
/// side has since taken over belongs to that side.
/// A link that goes away while its phone held the terminal MUST free it here:
/// the other end is then told, rather than being left waiting on a device that
/// is no longer there.
pub(super) fn release(id: u32, connection: u64) {
    release_with(id, connection, declared_hold());
}

fn release_with(id: u32, connection: u64, hold: Option<Duration>) {
    let mut typists = typists();
    let freed = typists
        .get(&id)
        .is_some_and(|t| t.holder.connection == connection);
    if freed {
        typists.remove(&id);
    }
    drop(typists);
    if let (true, Some(hold)) = (freed, hold) {
        tell(ownership(id, None, hold));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per test, so two tests never contend for one pty's floor.
    fn pty() -> u32 {
        static NEXT: AtomicU64 = AtomicU64::new(9000);
        NEXT.fetch_add(1, Ordering::Relaxed) as u32
    }

    fn phone(connection: u64) -> Holder {
        Holder {
            device: format!("phone {connection}"),
            connection,
        }
    }

    const HOLD: Duration = Duration::from_millis(400);

    #[test]
    fn a_free_session_takes_the_first_typist_and_keeps_it_across_that_connections_burst() {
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

    #[test]
    fn a_refusal_names_the_holder_and_the_wait_so_the_refused_side_can_resend_itself() {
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
        let id = pty();
        let t0 = Instant::now();
        typed_locally_at(id, t0, None);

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

    /// One watcher slot serves the whole process, so the announcing tests take
    /// turns at it. Each reads only its own pty out of what it caught, so a
    /// session another test is typing into cannot reach its assertions.
    static SPEAKING: Mutex<()> = Mutex::new(());

    struct Heard(std::sync::Arc<Mutex<Vec<Ownership>>>);

    impl Heard {
        fn listening() -> (Self, MutexGuard<'static, ()>) {
            let turn = SPEAKING.lock().unwrap_or_else(PoisonError::into_inner);
            let caught: std::sync::Arc<Mutex<Vec<Ownership>>> = Default::default();
            let into = caught.clone();
            on_owner_change(Box::new(move |owner| {
                into.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(owner.clone());
            }));
            (Self(caught), turn)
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
    }

    impl Drop for Heard {
        fn drop(&mut self) {
            *WATCH.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
    }

    /// The cursor both ends draw. A holder who keeps typing announces its
    /// change once, so without the renewal the other end's view would decay out
    /// from under a session still being typed into.
    #[test]
    fn a_change_of_holder_is_announced_and_a_holder_still_typing_is_renewed() {
        let id = pty();
        let t0 = Instant::now();
        let (heard, _turn) = Heard::listening();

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
        typed_locally_at(id, t0 + Duration::from_secs(9), Some(HOLD));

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

    /// The worst outcome this design can produce is a Mac left dimmed because a
    /// phone in another room holds its terminal. The link going away frees it
    /// and SAYS so, rather than leaving the other end waiting on a device that
    /// is no longer there.
    #[test]
    fn a_link_that_goes_away_holding_the_terminal_frees_it_and_tells_the_other_end() {
        let id = pty();
        let t0 = Instant::now();
        let (heard, _turn) = Heard::listening();
        assert_eq!(claim_at(id, &phone(4), HOLD, t0), Ok(()));

        release_with(id, 4, Some(HOLD));
        // The desktop is free to type the instant it wants to, with no wait.
        let desktop_now = claim_at(
            id,
            &Holder {
                device: DESKTOP_DEVICE.to_owned(),
                connection: DESKTOP_CONNECTION,
            },
            HOLD,
            t0 + Duration::from_millis(1),
        );

        assert_eq!(
            (heard.about(id), desktop_now),
            (
                vec![
                    (Some(4), 400),
                    (None, 400),
                    (Some(DESKTOP_CONNECTION), 400),
                ],
                Ok(()),
            ),
        );
        release(id, DESKTOP_CONNECTION);
    }

    /// A holder that has gone quiet past the hold IS free — which is what
    /// `claim` finds — so the view a mounting end reads says so rather than
    /// dimming it for a burst that ended hours ago.
    #[test]
    fn the_mount_read_reports_a_live_hold_and_never_a_stale_one() {
        let id = pty();
        let t0 = Instant::now();
        let (_heard, _turn) = Heard::listening();
        remember_hold(HOLD);
        assert_eq!(claim_at(id, &phone(5), HOLD, t0), Ok(()));

        let live = owner_of_at(id, t0 + Duration::from_millis(399));
        let stale = owner_of_at(id, t0 + Duration::from_millis(400));

        assert_eq!(
            (live.and_then(|o| o.holder).map(|h| h.connection), stale),
            (Some(5), None),
        );
        release(id, 5);
    }

    /// Nothing to announce with no link declared: one end holds everything it
    /// can see, and a cursor over it would be noise.
    #[test]
    fn an_undeclared_hold_announces_nothing() {
        let id = pty();
        let (heard, _turn) = Heard::listening();

        typed_locally_at(id, Instant::now(), None);

        assert_eq!(heard.about(id), Vec::new());
        release(id, DESKTOP_CONNECTION);
    }

    #[test]
    fn release_frees_only_the_side_that_typed_last() {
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

        assert_eq!((after_stale, holder_of(id)), (Some(2), None));
    }
}
