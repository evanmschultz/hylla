//! The ingest ask on the daemon's side: the slot the host sets its handler in, the reply the
//! handler answers through, and the connection's own loop that streams progress, sends the one
//! answer and turns a cancel frame or a dropped connection into a stop.
//!
//! The ingest itself runs wherever the handler puts it, never on the connection's thread or the
//! accept loop. What waits to be sent is bounded: at most one progress frame, which a newer one
//! replaces, and the answer. So a slow or gone asker never blocks the ingest or grows memory,
//! and the answer is never dropped for progress.

use std::io;
use std::os::unix::net::UnixStream;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use crate::daemon::{lock, log, shutdown};
use crate::proto::{
    self, INGEST_BUILD, INGEST_FRAME_BOUND, IngestAnswer, IngestAnswered, IngestAsk,
    IngestProgress, NOT_HOSTED_CODE, ProtoError, Tag,
};

/// The code of the answer to an ingest whose handler panicked as it was handed the ask.
pub const INGEST_PANICKED_CODE: &str = "ingest-panicked";

/// The code of the answer to an ingest that ended with no answer from its handler.
pub const INGEST_UNANSWERED_CODE: &str = "ingest-unanswered";

/// The code of the answer to an ingest ask this daemon cannot read.
pub const INGEST_UNREADABLE_CODE: &str = "ingest-ask-unreadable";

/// The code of the answer that stands for one too large to send.
pub const INGEST_ANSWER_TOO_LARGE_CODE: &str = "ingest-answer-too-large";

/// The most characters of a progress frame's phase that are sent.
const PHASE_CAP: usize = 200;

/// What answers a [`Tag::IngestAsk`]. It runs on the asking connection's own thread under a
/// catch of panics, and must return at once: it starts the ingest elsewhere and gives back how
/// to stop it. The ingest says how it goes, and how it ended, through the [`IngestReply`].
pub type IngestHandler = Box<dyn Fn(IngestAsk, IngestReply) -> IngestStop + Send + Sync>;

/// Stops an ingest a handler started: called once, when the asker sends a cancel frame or
/// leaves. The ingest's answer still comes after it.
pub type IngestStop = Box<dyn FnOnce() + Send>;

/// One daemon's ingest handler, set at most once. A clone shares the slot. While no handler is
/// set, every ask is refused before anything runs.
#[derive(Clone, Default)]
pub struct IngestSlot(Arc<OnceLock<IngestHandler>>);

impl IngestSlot {
    /// Sets the handler. A slot already set keeps the handler it has, and `handler` comes back
    /// as the error.
    pub fn answer_with(&self, handler: IngestHandler) -> Result<(), IngestHandler> {
        self.0.set(handler)
    }

    fn get(&self) -> Option<&IngestHandler> {
        self.0.get()
    }
}

/// What waits to go to the asker. At most one progress frame and one answer, so it never grows.
#[derive(Default)]
struct Waiting {
    progress: Option<IngestProgress>,
    /// Progress frames replaced before they were sent, since the last one sent.
    dropped: u64,
    answer: Option<IngestAnswer>,
    /// The reply is gone, answered or not.
    reply_gone: bool,
    /// The asker sent a cancel frame or left, and the stop is not yet called.
    stop: bool,
}

/// What the connection and the ingest share.
#[derive(Default)]
struct Pending {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Pending {
    fn with(&self, change: impl FnOnce(&mut Waiting)) {
        change(&mut lock(&self.waiting));
        self.changed.notify_all();
    }

    /// The next thing to do, waiting at most `beat` for one: the answer first, then a stop,
    /// then progress. With nothing after `beat`, a beat.
    fn next(&self, beat: Duration) -> Next {
        let mut waiting = lock(&self.waiting);
        let mut waited = false;
        loop {
            if let Some(answer) = waiting.answer.take() {
                return Next::Answer(answer);
            }
            if std::mem::take(&mut waiting.stop) {
                return Next::Stop;
            }
            if let Some(mut progress) = waiting.progress.take() {
                progress.dropped = std::mem::take(&mut waiting.dropped);
                return Next::Progress(progress);
            }
            if waiting.reply_gone {
                return Next::Unanswered;
            }
            if waited {
                return Next::Progress(IngestProgress {
                    phase: "running".to_owned(),
                    dropped: std::mem::take(&mut waiting.dropped),
                });
            }
            let (again, timeout) = self
                .changed
                .wait_timeout(waiting, beat)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            waiting = again;
            waited = timeout.timed_out();
        }
    }
}

/// What the connection does next.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Answer(IngestAnswer),
    Stop,
    Progress(IngestProgress),
    Unanswered,
}

/// How a handler's ingest answers its asker. Dropping it with no answer gives the asker an
/// answer that says so.
pub struct IngestReply(Arc<Pending>);

impl IngestReply {
    /// Where the ingest says how it goes; see [`ProgressSink`].
    #[must_use]
    pub fn progress(&self) -> ProgressSink {
        ProgressSink(Arc::clone(&self.0))
    }

    /// Gives the asker the ingest's end. It never waits on the asker.
    pub fn answer(self, answer: IngestAnswer) {
        self.0.with(|waiting| waiting.answer = Some(answer));
    }
}

impl Drop for IngestReply {
    fn drop(&mut self) {
        self.0.with(|waiting| waiting.reply_gone = true);
    }
}

/// Where an ingest says how it goes. It never waits: a frame not yet sent is replaced by the
/// newer one, and the count of those replaced rides on the next frame sent.
#[derive(Clone)]
pub struct ProgressSink(Arc<Pending>);

impl ProgressSink {
    /// Says the ingest is at `phase`; only its first [`PHASE_CAP`] characters are sent.
    pub fn say(&self, phase: &str) {
        let phase: String = phase.chars().take(PHASE_CAP).collect();
        self.0.with(|waiting| {
            if waiting
                .progress
                .replace(IngestProgress { phase, dropped: 0 })
                .is_some()
            {
                waiting.dropped += 1;
            }
        });
    }
}

/// The answer to an ask no handler can take, by the words of the reason.
pub(crate) fn refusal(code: &str, words: &str) -> IngestAnswer {
    IngestAnswer::Refused {
        code: code.to_owned(),
        words: words.to_owned(),
    }
}

/// The words of the refusal a daemon whose host set no ingest handler answers.
pub const NOT_HOSTED_INGEST_WORDS: &str =
    "this terminal service hosts no core; nothing was ingested";

/// The words of the refusal of an ingest ask this daemon cannot read.
pub const INGEST_UNREADABLE_WORDS: &str =
    "the session daemon cannot read this ingest ask; nothing was ingested";

/// Answers an ingest ask on the asking connection's own thread, with no lock of the daemon
/// held. The handler starts the ingest and returns; this thread sends each progress frame, at
/// least one each `beat`, then the answer, and closes. A cancel frame or the asker's leaving
/// calls the handler's stop once; the answer is still sent if the asker reads. A write that
/// fails, the asker gone or stuck past the connection's write bound, stops the ingest and ends
/// the connection. A handler that panics costs only this ask: it is answered as failed.
pub(crate) fn answer_ingest(
    id: u64,
    mut stream: UnixStream,
    slot: &IngestSlot,
    ask: IngestAsk,
    beat: Duration,
) -> Result<(), ProtoError> {
    let Some(handler) = slot.get() else {
        let answered = write_answer(
            &mut stream,
            refusal(NOT_HOSTED_CODE, NOT_HOSTED_INGEST_WORDS),
        );
        shutdown(&stream);
        return answered;
    };
    let pending = Arc::new(Pending::default());
    if let Err(e) = watch_the_asker(id, &stream, &pending) {
        log!("hylla-sessions: client {id}: cannot watch the ingest's asker: {e}");
        let answered = write_answer(
            &mut stream,
            IngestAnswer::Refused {
                code: INGEST_UNANSWERED_CODE.to_owned(),
                words: format!(
                    "the session daemon cannot watch this asker ({e}); nothing was ingested"
                ),
            },
        );
        shutdown(&stream);
        return answered;
    }
    let reply = IngestReply(Arc::clone(&pending));
    let mut stop = match panic::catch_unwind(AssertUnwindSafe(|| handler(ask, reply))) {
        Ok(stop) => Some(stop),
        Err(_) => {
            log!(
                "hylla-sessions: client {id}: the ingest handler panicked; the ask is answered as failed"
            );
            let answered = write_answer(
                &mut stream,
                IngestAnswer::Failed {
                    code: INGEST_PANICKED_CODE.to_owned(),
                    words: "the daemon's ingest handler panicked; nothing was ingested; the \
                            daemon serves on"
                        .to_owned(),
                },
            );
            shutdown(&stream);
            return answered;
        }
    };
    let call_stop = |stop: &mut Option<IngestStop>| {
        if let Some(stop) = stop.take()
            && panic::catch_unwind(AssertUnwindSafe(stop)).is_err()
        {
            log!("hylla-sessions: client {id}: stopping the ingest panicked");
        }
    };
    let ended = loop {
        match pending.next(beat) {
            Next::Answer(answer) => break write_answer(&mut stream, answer),
            Next::Stop => call_stop(&mut stop),
            Next::Progress(progress) => {
                if let Err(e) = proto::write_json(&mut stream, Tag::IngestProgress, &progress) {
                    log!(
                        "hylla-sessions: client {id}: the ingest's asker is gone ({e}); stopping it"
                    );
                    call_stop(&mut stop);
                    break Ok(());
                }
            }
            Next::Unanswered => {
                break write_answer(
                    &mut stream,
                    IngestAnswer::Failed {
                        code: INGEST_UNANSWERED_CODE.to_owned(),
                        words: "the ingest ended with no answer; whether it published is not known"
                            .to_owned(),
                    },
                );
            }
        }
    };
    // Also ends the watcher's read, so its thread goes.
    shutdown(&stream);
    ended
}

/// Starts a thread that reads what the asker sends after its ask: a cancel frame, or the end of
/// the connection, asks for the stop. It ends with the connection.
fn watch_the_asker(id: u64, stream: &UnixStream, pending: &Arc<Pending>) -> io::Result<()> {
    let mut reader = stream.try_clone()?;
    let pending = Arc::clone(pending);
    thread::Builder::new()
        .name("hylla-sessions-ingest-asker".into())
        .spawn(move || {
            loop {
                match proto::read_frame(&mut reader) {
                    Ok(Some((Tag::IngestCancel, _))) => {
                        pending.with(|waiting| waiting.stop = true);
                    }
                    Ok(Some((tag, _))) => {
                        log!(
                            "hylla-sessions: client {id}: a {tag:?} frame during an ingest stops it"
                        );
                        pending.with(|waiting| waiting.stop = true);
                        return;
                    }
                    Ok(None) | Err(_) => {
                        pending.with(|waiting| waiting.stop = true);
                        return;
                    }
                }
            }
        })?;
    Ok(())
}

/// Writes `answer` with this daemon's build, or, when that frame is larger than
/// [`INGEST_FRAME_BOUND`], a failure that says so. Every ingest answer this daemon sends goes
/// through here, so each one names the build that gave it.
pub(crate) fn write_answer(
    stream: &mut UnixStream,
    answer: IngestAnswer,
) -> Result<(), ProtoError> {
    let answered = IngestAnswered {
        answer,
        build: Some(INGEST_BUILD.to_owned()),
    };
    let body = serde_json::to_vec(&answered).map_err(|source| ProtoError::Json {
        tag: Tag::IngestAnswer,
        source,
    })?;
    if body.len() <= INGEST_FRAME_BOUND {
        return proto::write_frame(stream, Tag::IngestAnswer, &body);
    }
    let too_large = IngestAnswered {
        answer: IngestAnswer::Failed {
            code: INGEST_ANSWER_TOO_LARGE_CODE.to_owned(),
            words: format!(
                "the ingest's answer is {} bytes, past the {INGEST_FRAME_BOUND}-byte bound; it \
                 ended as the answer said, which was not sent",
                body.len()
            ),
        },
        build: answered.build,
    };
    proto::write_json(stream, Tag::IngestAnswer, &too_large)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> (IngestReply, Arc<Pending>) {
        let pending = Arc::new(Pending::default());
        (IngestReply(Arc::clone(&pending)), pending)
    }

    /// It fails when progress that waits grows past one frame, when the count of those
    /// replaced is lost, or when the answer waits behind progress or a stop.
    #[test]
    fn progress_is_replaced_never_queued_and_the_answer_goes_first() {
        let (reply, pending) = reply();
        let sink = reply.progress();
        for n in 0..100 {
            sink.say(&format!("file {n}"));
        }
        assert_eq!(
            pending.next(Duration::ZERO),
            Next::Progress(IngestProgress {
                phase: "file 99".into(),
                dropped: 99
            })
        );
        sink.say("late");
        pending.with(|waiting| waiting.stop = true);
        reply.answer(IngestAnswer::Cancelled { words: "w".into() });
        assert_eq!(
            pending.next(Duration::ZERO),
            Next::Answer(IngestAnswer::Cancelled { words: "w".into() })
        );
        assert_eq!(pending.next(Duration::ZERO), Next::Stop);
        assert_eq!(
            pending.next(Duration::ZERO),
            Next::Progress(IngestProgress {
                phase: "late".into(),
                dropped: 0
            })
        );
        assert_eq!(pending.next(Duration::ZERO), Next::Unanswered);
    }

    /// It fails when a quiet ingest sends nothing within its beat, or when a reply dropped with
    /// no answer is waited on for good.
    #[test]
    fn a_quiet_ingest_beats_and_an_unanswered_one_ends() {
        let (reply, pending) = reply();
        assert_eq!(
            pending.next(Duration::ZERO),
            Next::Progress(IngestProgress {
                phase: "running".into(),
                dropped: 0
            })
        );
        drop(reply);
        assert_eq!(pending.next(Duration::ZERO), Next::Unanswered);
    }

    /// It fails when a phase past its cap is sent whole.
    #[test]
    fn a_long_phase_is_cut_to_its_cap() {
        let (reply, pending) = reply();
        reply.progress().say(&"é".repeat(PHASE_CAP * 3));
        let Next::Progress(progress) = pending.next(Duration::ZERO) else {
            panic!("no progress");
        };
        assert_eq!(progress.phase.chars().count(), PHASE_CAP);
    }
}
