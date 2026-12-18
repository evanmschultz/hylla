//! Slots no run this service started can free by itself. A claim counts while an ordinary run's
//! record keeps it after the run ended for its client and its lock may stand: its slot still
//! carries its line, or a search finds its holder's line, or the locks cannot be read. A record
//! whose lock the slots read as free (a release whose record failed, a take that left nothing)
//! refuses no run. A slot a live run this service started holds is not counted, since that run will
//! end. An operator job's run takes no slot, and its kept hold has its own limit. A lock folder no
//! run of this service claims (the old locks' own holders) counts as busy only within the waiting
//! limit, as below. A lock whose whole holder line names a run of this service that has no record,
//! read or set aside, and that this service neither runs nor keeps a claim of in memory, is this
//! service's own claim whose record a person removed by hand while its lock stood. Nothing frees it
//! by itself, so it counts as lost while that line stands ([`recordless`]), and `reconcile <run id>
//! attest` frees it on the operator's word (`super::console`). A line with no service id that names
//! a run number this store never gave out, one at or above its counter ([`Store::issued_below`]),
//! is another holder's, such as another run service's on the same disk: it counts as busy only
//! within the waiting limit, and frees when its holder ends. A holder that is a run service that no
//! longer runs never ends, so the attested reconcile's refusal of such a lock names its folder and
//! its way out: `free-lock <folder> attest` at the console frees it on the operator's word after
//! the checks the service can make, and a person at a shell with no console removes it by hand
//! ([`dead_holder_way_out`]). `held` names it unasked: its folder, the run and holder its line
//! names, its service id when it has one, that it counts as busy only, and that way out
//! ([`others_held_lines`]). While every slot is busy, the hold every queued run hears adds how many
//! busy slots are another holder's and points to `held` for their way out
//! ([`Shared::with_slots_wait`]); with none, it keeps the slots' own words.
//!
//! Every lock line this service takes carries its id (`<holder> run=r<N> svc=<id>`,
//! [`ServiceId`]), made once, kept in the state folder and read at every start. One predicate
//! says whose a whole holder line is ([`Mine::owns`]), and every reader here and in the console
//! uses it: a line with this service's id is its own whatever its number, since only this service
//! writes that id, so no counter guard applies to it; a line with another id is another
//! service's whatever its number; a line with no id, as this store wrote before its lines carried
//! one, is its own only when it names a number below the counter. Another service's line counts as
//! busy only, the start line does not name it, `held` names it as another holder's lock as above,
//! a strict operator job does not wait on it, and `reconcile <run id> attest` refuses it and says
//! so. A run's record keeps the exact line its take wrote, and every release and every check of a
//! recorded line compares those bytes, so a lock taken before lines carried an id still matches
//! its record and frees as before. A recorded line is this store's own take's bytes, so its check
//! asks only for the run's holder form, whatever id it carries ([`RunId::is_line_of`]); only a
//! line found by a search of the locks needs [`Mine::owns`]. The start keeps every number a lock
//! with this service's id names from being given out again ([`LockNames::own_runs`]), so a new
//! run never takes that stale lock for its own: it raises the counter past one within
//! [`PASS_MAX`] of it, and a take passes over one further above, which the start line and the
//! audit name ([`far_own_line`]), since any process of this user can write such a line. Each
//! submit searches the locks once more, and its take passes over every number a lock with this
//! service's id names then, so a line written since the start does not share its number with a
//! new run. That search is best effort: a lock it could not read names nothing, so a line in such
//! a lock can still share a number. A line written after a run's submit and before its admission
//! can still name that run's number: the number is taken at submit. The start raises the counter
//! past no lock with no id, since such a line cannot say whose it is; it starts past every number
//! the store knows it gave out, so a lock of a run whose folder is gone still reads as this
//! store's. Another service's line with no id that names a number below the
//! counter, once this store's own record of it is swept, reads as this store's lost claim, and its
//! attested reconcile frees it: nothing in that line tells the two apart. When the id file cannot
//! be read or holds no id, the store makes a new id and the start line says so
//! ([`service_id_replaced_line`]). A run whose record names its lock line keeps its own claim and
//! its way out, since its recorded line is checked by holder form only, and `held` does not also
//! call that lock another holder's ([`recorded_lines`]). Every other standing lock with the old id
//! then reads as another service's, busy only, and `held` names each one's folder and its way out,
//! `free-lock` or its removal by hand, once a person checked that none of its run's processes
//! remain.
//!
//! A counted claim is waiting or lost. It is waiting while the scheduler's tick frees it by
//! itself once its run's processes end ([`Shared::tick_frees_by_itself`]): the tick runs, the
//! claim is one of its candidates, its plain proof applies ([`super::leftovers::proof_of`]), and
//! no reading refuses that proof for good. That covers a run a restart found admitting, one a
//! restart found spawning or running with its spawn recorded, one that ended with its slot kept
//! for its group (`group-live`, `cancelled`, a stop at the output bound or at its run limit), and
//! one that ended with its slot kept because its output stayed open (`no-eof`, alone or after
//! `cancelled; `). A process table reading that fails keeps it waiting, since the tick reads
//! again. So does a process outside the run's group that keeps its output or hold file locked, or
//! its held pipe open: the tick frees the claim once that process ends.
//!
//! Every other counted claim is lost: only an operator's act frees it. That is a claim with no
//! recorded proof, a spawn never recorded, a claim with no exact slot and lock line, a release that
//! failed, an end the store could not record, a claim kept for `no-eof` whose held pipe this
//! service keeps no read end of (its watch failed at its end, or the service started again since)
//! and that was started with no hold file, a claim kept for its group that was started with no
//! hold file, and every claim while the tick is off. A claim the
//! tick refuses for a reason no end of the run's own processes lifts is lost too, while that reason
//! stands: a recorded lock line not in the run's holder form, a recorded pid or group that cannot
//! be a run's child, a group whose leader's pid has another start time while the group lists
//! members (the kernel gave the group's number to a new process, whose end nothing ties to the
//! run), a restart-left run or one kept for `no-eof` or for its group whose child and group are
//! gone while a probe of its output or hold file, or of its held pipe, fails or the file at a
//! path is not shown to be the one its child got (a failed probe is read again at each tick, and
//! the claim waits again once it passes; only `reconcile <run id> attest` frees a file not shown
//! to be the child's), and a restart-left admitting run whose lock no search of the slot locks
//! names or reads whole.
//!
//! A run whose record does not parse is set aside by the store: its state is unknown, so its slot
//! may be held. Unless it is a live run this service started, it counts as lost while a slot's
//! holder line names it, or while the slot locks cannot be read whole ([`SetAsideEvidence`]). When
//! every lock reads and none names it, it holds no slot: admission takes a slot by making its lock
//! folder, which fails while any lock stands, so a run no lock names holds nothing a take could
//! hand out twice. It counts as lost then only within the waiting limit, `waiting_limit_secs`,
//! from its first sighting, so a bad record cannot refuse every session for good. That sighting
//! lives in memory only, as a waiting claim's does: a restart counts it again from its own first
//! look, so the limit bounds each start of the service, not the span across restarts. A strict
//! operator job waits on such a run by the same count ([`Shared::set_aside_may_hold`]), its first
//! sighting taken by the job's wait too; on a live run this service started it waits as on any
//! live run that drains, until that run ends or the job's `max_drain_secs`, whatever the count
//! says. One search of the slot locks per read
//! serves every set-aside run. The slot of a set-aside run frees once no lock names it: the tick
//! frees it on its held reason's proof while this service keeps the claim its end kept in memory
//! (`super::leftovers`), and `reconcile <run id> attest` frees it on the operator's word, after a
//! restart too (`super::console`). The record itself stays set aside until a person repairs or
//! removes it by hand; no restart is needed for that. Once it is removed, a lock that still names
//! the run is a claim with no record, as above.
//!
//! A waiting claim has a time limit, the config's `waiting_limit_secs`. It is counted from the
//! end the run's record names ([`waiting_since`]): for a run a restart found live, the end that
//! restart wrote, which a later restart keeps; for a run that ended under the service with its
//! slot kept (for its group or for `no-eof`), the end it took.
//! When that end is later than the first second this service counted the claim (an end in the
//! future, or a clock stepped back), the count starts at that first sighting instead
//! ([`waiting_start`]), so every waiting claim reaches the limit. A sighting later than the clock
//! now counts as now. The first sighting lives in memory only: a restart counts it again from its
//! own first look, one limit per start. A sighting is kept while the run's record keeps its claim,
//! even through a read that leaves the claim uncounted. A waiting claim at or past its limit counts
//! as lost for admission only. The limit frees no slot, signals nothing and changes no record: the
//! tick still frees the claim once its proof holds, and the denial then lifts at the next read. A
//! claim kept waiting by a reading that keeps failing falls under the same limit.
//!
//! Claims that cannot be read (the runs folder cannot be listed, or a count panics) have a time
//! limit too, the same `waiting_limit_secs`, counted from the first failed read since the service
//! started. Runs already queued stay queued while they cannot be read; a new submit may fail on the
//! store's own read until they read again. Every session's hold says since when ([`Unread`]). The
//! stretch gets one `slot-claims-unread` audit line with the error and one console line. Once it
//! has lasted the limit, while the slots say every slot is busy, or their count says so beneath
//! a volume's floor ([`Shared::busy_under`]), no run this
//! service started is live and no claim the tick frees by itself is within its own waiting limit,
//! each submit and each queued head is refused with [`CLAIMS_UNREAD`]: the busy slots may hold
//! ended runs' claims or the old locks' own holders, and the service cannot tell which. A live run
//! this service started ends by itself, so it keeps the refusal off. The live runs hold only the
//! runs this start handed to the runner, so a run an earlier start left building is not among them:
//! it frees its slot through the tick, and like a run that ended with its slot kept it keeps the
//! refusal off while it is waiting, read from its own record ([`Shared::leftover_waits`]). The
//! first good read ends the stretch, with one `slot-claims-read` audit line, and lifts the refusal.
//!
//! When the lost claims reach the number of slots the service may take ([`Slots::count`]),
//! every ordinary run would wait without end, so each submit and each queued head is refused
//! with [`ALL_SLOTS_LOST`] instead. When lost and waiting claims together take every slot and
//! one is waiting, runs queue as they do behind live runs, and the slots' hold names the wait
//! ([`SlotsWait`]). Both are read from the records, never latched: at each submit, each end that
//! keeps a claim, the scheduler's start, each look at a held head and `held`; and, while an
//! episode stands, at the queue's head, each list and each free, so it lifts the moment one
//! claim is freed, and a waiting claim that turns lost is counted lost at the next read.
//!
//! Each episode, from the moment every slot is lost to the moment one is not, gets one
//! `all-slots-lost` audit line with the runs and whether each is lost outright or past the
//! waiting limit, one line on the serving console's output, and one
//! `all-slots-lost-ended` audit line when it ends. Every session's list shows the same text as
//! its hold, and `held` at the console names the runs.
//!
//! A standing lock folder this service cannot end has a time limit too, the same
//! `waiting_limit_secs`: a wait that can stop every session's work has a limit. Every standing
//! folder among the names the slots count as busy ([`Slots::standing`]) falls in one class, by
//! exclusion. The folder a live run of this service holds is not counted, since that run ends.
//! The folder of a claim this service keeps, counted or not, is counted as that claim, never
//! twice: its record names its exact line, or that line's slot while the folder there shows no
//! readable line (a release cut off half way leaves no holder file), or its slot when no line
//! was recorded and no other holder's line stands there, or its holder's
//! form when neither was, or its whole line is this service's own ([`Mine::owns`]) for a run with
//! no readable record ([`OwnHolds`]). Every other standing folder takes a clock
//! ([`Shared::other_clocks`]): another service's line, a line with no id this store does not own,
//! one with no id whose number a record of this store names with other bytes, a folder with no
//! holder file and one whose holder file cannot be read. A folder with no readable line may be
//! the lock of a claim of this service that no search can tie to a folder (a run cut off
//! admitting before its line was recorded, a set-aside run while the locks cannot be read whole),
//! so one such folder per such claim is not counted. In heavy-run's own lock folders a line takes
//! the clock only when heavy-run's rule ([`judge`](crate::heavy_run::judge)) does not read it as
//! live: a live one is never counted. One it reads ended, idle or unsure takes the clock: only a
//! later heavy-run frees an ended one, and none may come, so its refusal still names the old
//! route. A lock orch takes by hand, such as
//! the reservation `heavy accept` reads, reads as its line does: unsure when the line names no
//! process, live while the process its last `pid=` word names runs, idle once that process is
//! gone. So it takes the clock unless the process it names lives.
//!
//! A folder's clock starts at the earlier of its holder file's modified time and the first second
//! this service saw that folder with that line. A time later than now counts as now, so a time in
//! the future, an unreadable time and a folder with no holder file count from the first sighting.
//! The sighting is keyed by the folder and its exact line, or no line: a new take writes a new
//! token, so it starts a new clock, and a touched file does not move one. A sighting goes only when
//! a read of every name finds its folder gone or its line changed; a read that fails keeps it,
//! and a holder file that cannot be read keeps the clock of the newest line seen there. The
//! sightings live in memory only; across a restart the holder file's own time carries the clock.
//! A folder at or past the limit counts as lost for admission. When the lost claims and such
//! folders together reach the number of slots while the slots say every slot is busy, each submit
//! and each queued head is refused with [`OTHERS_PAST_LIMIT`], or with [`OTHERS_PAST_LIMIT_HELD`]
//! when one of heavy-run's own lock folders whose hold heavy-run cannot judge is among them:
//! heavy-run's own wait never frees such a folder, and once every slot has stood so for
//! [`STUCK_LIMIT`](crate::heavy_run::STUCK_LIMIT) it gives up with exit code 69 and runs nothing,
//! so the old route is no help. It is read at each submit, at each look at a head that every busy
//! slot holds, whatever this service runs, and at `held`, which names each such folder: its line,
//! where its clock started, how long it stood, the limit, whether it is past it, and its way out.
//! Each episode gets one `other-locks-past-limit` audit line and one line on the serving
//! console's output, and it lifts at the first read of every lock after one folder goes or one
//! claim is freed; a read that misses a lock keeps it. The limit removes, rewrites and signals
//! nothing: a slot frees only on proof or on an operator's word.
//! That word is the console's `free-lock <folder> attest` (`super::console`), keyed by the
//! folder's name, never by a run number another store may also have given out. It refuses the
//! folder of a live run of this service and the folder of a claim it keeps, which
//! `reconcile <run id>` frees ([`Shared::folder_class`]).
//!
//! Every pid and time read here assumes one machine: the services and tools that share the lock
//! root run on the host that reads it, so a lock written by another host would read as gone or
//! old. A forward step of the clock, or a machine that slept, makes every folder look old at once;
//! the cost is refusals only, since the limit frees nothing, and they lift as the folders go.

use super::console::{Short, kept_of, rest_of_proof, without_hold_file};
use super::leftovers::{Proof, proof_of};
use super::*;
use crate::heavy_queue::store::{Mine, PASS_MAX, ServiceId};

pub(super) const LIGHT_LOST: &str =
    "both light slots are held past the service's limits; orch checks `held` at the console";

/// What every session's hold says of the claims the tick frees by itself.
pub(super) const SLOTS_COME_BACK: &str = "their slots come back by themselves when they end";

/// The denial of a submit, and the end reason of a queued run at the head, once the slot claims
/// have not been read for the config's `waiting_limit_secs` while the slots say every slot is
/// busy, no run this service started is live and no run it waits for is within the waiting limit.
/// It names no run: without the records the service cannot tell ended runs' claims from the old
/// locks' own holders. It lifts at the first good read.
pub(super) const CLAIMS_UNREAD: &str = "the service could not read its slot claims for its \
     waiting limit (`waiting_limit_secs`) while every slot was busy, no run it started was live \
     and no run it waits for was within that limit, so it cannot tell whether ended runs or \
     holders of the old locks hold them; orch looks at the console (`held`). Until the claims \
     read again, the old locks (`cargo xtask heavy-run`) are the route";

/// The denial of a submit, and the end reason of a queued run at the head, while the slots say
/// every slot is busy and other holders' locks that stood past the config's `waiting_limit_secs`,
/// with the lost claims, reach the number of slots, and none of those locks is one of heavy-run's
/// own lock folders. It names no lock; `held` names each one. It lifts at the first read after
/// one of them goes or one claim is freed.
pub(super) const OTHERS_PAST_LIMIT: &str = "every slot is busy, and other holders' locks that \
     stood unchanged past the service's waiting limit (`waiting_limit_secs`), with runs whose end \
     was not proven, hold them all; orch reads `held` at the console, which names each lock and \
     its way out. Until one goes, the old locks (`cargo xtask heavy-run`) are the route";

/// [`OTHERS_PAST_LIMIT`] when one of those locks is one of heavy-run's own lock folders whose hold
/// heavy-run cannot judge: the old locks' own wait never frees that folder and, once every slot
/// has stood so for [`STUCK_LIMIT`](crate::heavy_run::STUCK_LIMIT), gives up with exit code 69
/// and runs nothing, so it names no route but `held`.
pub(super) const OTHERS_PAST_LIMIT_HELD: &str = "every slot is busy, and other holders' locks \
     that stood unchanged past the service's waiting limit (`waiting_limit_secs`), with runs \
     whose end was not proven, hold them all; orch reads `held` at the console, which names each \
     lock and its way out";

/// A standing lock folder's sighting key: the folder and its exact line, or none when no line was
/// read.
pub(super) type FolderKey = (PathBuf, Option<String>);

/// An episode in which other holders' locks past the waiting limit, with the lost claims, hold
/// every slot: those folders, the lost runs, the number of slots, the limit, and whether one of
/// the folders is one of heavy-run's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OthersLost {
    pub(super) folders: Vec<PathBuf>,
    pub(super) lost: Vec<RunId>,
    pub(super) slots: usize,
    pub(super) limit_secs: u64,
    pub(super) old_route: bool,
}

impl OthersLost {
    /// The fixed refusal of this episode.
    pub(super) fn reason(&self) -> &'static str {
        if self.old_route {
            OTHERS_PAST_LIMIT_HELD
        } else {
            OTHERS_PAST_LIMIT
        }
    }

    /// The console's line for this episode.
    pub(super) fn line(&self) -> String {
        let folders = self
            .folders
            .iter()
            .map(|folder| folder.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let lost = if self.lost.is_empty() {
            String::new()
        } else {
            format!(
                " beside runs {} whose end was not proven",
                join_ids(&self.lost)
            )
        };
        format!(
            "heavy: all {} slots are busy and other holders' locks {folders} stood past the {}s \
             waiting limit{lost}; every session's runs are denied until one goes; `held` names \
             each lock and its way out",
            self.slots, self.limit_secs
        )
    }
}

/// Where a standing lock folder's clock started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClockFrom {
    /// Its holder file's modified time.
    Modified,
    /// The first second this service saw the folder with that line.
    Sighting,
}

/// A standing lock folder no live run or claim of this service holds, with its clock read at one
/// moment: the unix second it started, where from, how long it stood, whether it is at or past
/// the limit, and whether it is left uncounted because it may be the lock of a claim of this
/// service that no search can tie to a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OtherClock {
    pub(super) folder: Standing,
    pub(super) since: u64,
    pub(super) from: ClockFrom,
    pub(super) age: u64,
    pub(super) past: bool,
    pub(super) maybe_own: bool,
}

impl OtherClock {
    /// Whether it counts as lost for admission now.
    pub(super) fn counted(&self) -> bool {
        self.past && !self.maybe_own
    }

    /// The `held` line of this folder, with the waiting limit `limit`.
    fn line(&self, limit: u64) -> String {
        let slot = &self.folder.slot;
        let what = match &self.folder.holder {
            HolderRead::Line(line) => match line_run(line) {
                Some((id, holder, Some(service))) => format!(
                    "with a line that names {id} ({holder}) with the run service id \
                     svc={service:08x}"
                ),
                Some((id, holder, None)) => {
                    format!("with a line that names {id} ({holder}) with no service id")
                }
                None => format!("with the line {:?}", line.trim_end()),
            },
            HolderRead::NoHolder => "with no holder file".to_string(),
            HolderRead::Unreadable(why) => {
                format!("with a holder file that cannot be read ({why})")
            }
        };
        let from = match self.from {
            ClockFrom::Modified => "its holder file's modified time",
            ClockFrom::Sighting => "this service's first sighting of it",
        };
        let judged = match &self.folder.old_route {
            Some(OldRouteVerdict::Unproven(why)) => format!(
                "; it is one of heavy-run's own lock folders, and heavy-run's rule reads it so: \
                 {why}"
            ),
            Some(OldRouteVerdict::Ended) => "; it is one of heavy-run's own lock folders, and \
                                             heavy-run's rule reads its work ended: the next \
                                             heavy-run that waits for a lock frees it"
                .to_string(),
            Some(OldRouteVerdict::Live) | None => String::new(),
        };
        let counts = if self.maybe_own {
            "it is not counted, since it may be the lock of a claim of this service that no search \
             can tie to a folder"
        } else if self.past {
            "past the limit, so it counts as lost for admission"
        } else {
            "within the limit, so it counts as a busy slot only"
        };
        format!(
            "{} stands {what}, and no run or claim of this service holds it: its clock started at \
             unix second {}, from {from}; it has stood {}s of the {limit}s waiting limit, {counts}\
             {judged}; {}",
            slot.display(),
            self.since,
            self.age,
            dead_holder_way_out(slot)
        )
    }
}

/// What of the standing locks this service's own runs and claims hold, read with the claims: the
/// exact lines its live runs and open records name, with their slots when they name one, the
/// slots of open records that name no line with each one's run and holder, the holder forms of
/// open records that name neither, the runs with a readable record, and how many counted claims
/// no search ties to a folder.
#[derive(Debug, Default)]
pub(super) struct OwnHolds {
    lines: BTreeSet<String>,
    pairs: BTreeSet<(PathBuf, String)>,
    slots: Vec<(PathBuf, RunId, String)>,
    forms: Vec<(RunId, String)>,
    known: BTreeSet<RunId>,
    unlocated: usize,
}

impl OwnHolds {
    /// Notes the lock open record `meta` names: its line with its slot, else its slot with its
    /// run and holder, else its holder's form.
    fn hold(&mut self, meta: &Meta) {
        match (&meta.lock_line, &meta.slot) {
            (Some(line), slot) => {
                self.lines.insert(line.clone());
                if let Some(slot) = slot {
                    self.pairs.insert((slot.clone(), line.clone()));
                }
            }
            (None, Some(slot)) => self
                .slots
                .push((slot.clone(), meta.id, meta.holder.clone())),
            (None, None) => self.forms.push((meta.id, meta.holder.clone())),
        }
    }

    /// Whether `folder` is held by a live run or a claim of this service, with `mine` saying whose
    /// a line is.
    fn holds(&self, folder: &Standing, mine: Mine) -> bool {
        let line = folder.line();
        // A folder in a slot this service's line was recorded for, whose line cannot be read, is
        // that claim's as far as any read shows: a release cut off half way leaves it so.
        let recorded = self.pairs.iter().any(|(slot, held)| {
            *slot == folder.slot && line.is_none_or(|found| found == held.as_str())
        });
        // A record that names only its slot holds it only while no line of another holder is there.
        let slot_only = self.slots.iter().any(|(slot, id, holder)| {
            *slot == folder.slot && line.is_none_or(|found| id.owns_line(found, holder, mine))
        });
        if recorded || slot_only {
            return true;
        }
        let Some(line) = line else {
            return false;
        };
        self.lines.contains(line)
            || self
                .forms
                .iter()
                .any(|(id, holder)| id.owns_line(line, holder, mine))
            || line_run(line)
                .is_some_and(|(id, _, service)| mine.owns(id, service) && !self.known.contains(&id))
    }
}

/// What this service's own live runs and claims say of one standing lock folder, for
/// `free-lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FolderClass {
    /// A live run of this service holds it; it frees when that run ends.
    Live(RunId),
    /// A claim this service keeps holds it, counted or not: the run, when one can be named.
    Claim(Option<RunId>),
    /// No live run or claim of this service holds it. `maybe_own` when it shows no readable line
    /// while this service keeps a claim no search can tie to a folder, so it may be that claim's.
    Other { maybe_own: bool },
}

/// A stretch in which the slot claims cannot be read: the unix second of its first failed read,
/// and whether its refusal stands, so the refusal's lines come once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unread {
    pub(super) since: u64,
    pub(super) refused: bool,
}

impl Unread {
    /// What every session's hold adds while the claims cannot be read: a time, no path or error.
    pub(super) fn shown(&self, limit_secs: u64) -> String {
        format!(
            "the service cannot read its slot claims, unread since unix second {}; runs already \
             queued stay queued, and a new submit may fail until the claims read again; once \
             they are unread for {limit_secs}s while every slot is busy, no run this service \
             started is live and no run it waits for is within that limit, runs are refused",
            self.since
        )
    }

    /// The console's `held` line for this stretch at unix second `now`: since when, the limit,
    /// and the refusal it brings.
    fn line(&self, now: u64, limit_secs: u64) -> String {
        let ago = now.saturating_sub(self.since);
        let standing = if self.refused {
            "; that refusal stands now"
        } else {
            ""
        };
        format!(
            "heavy: the slot claims are unread since unix second {}, {ago}s ago; once they are \
             unread for the {limit_secs}s waiting limit while every slot is busy, no run this \
             service started is live and no run it waits for is within that limit, every submit \
             and every queued head is denied until they read again{standing}",
            self.since
        )
    }
}

/// An episode in which every slot is lost: the runs that hold them, those of them that waited
/// past the waiting limit, the number of slots and the limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AllLost {
    pub(super) ids: Vec<RunId>,
    pub(super) past_limit: Vec<RunId>,
    pub(super) slots: usize,
    pub(super) limit_secs: u64,
}

impl AllLost {
    /// The console's line for this episode.
    pub(super) fn line(&self) -> String {
        let outright = outright(&self.ids, &self.past_limit);
        let mut parts = Vec::new();
        if !outright.is_empty() {
            parts.push(format!(
                "runs {} hold them and no end was proven",
                join_ids(&outright)
            ));
        }
        if !self.past_limit.is_empty() {
            parts.push(format!(
                "runs {} waited past the {}s waiting limit, and the scheduler still frees each \
                 once its processes end",
                join_ids(&self.past_limit),
                self.limit_secs
            ));
        }
        format!(
            "heavy: all {} slots are lost: {}; every session's runs are denied until one is \
             freed",
            self.slots,
            parts.join("; ")
        )
    }

    /// Each run with whether it is lost outright or waited past the limit, for the audit.
    fn kinds(&self) -> Vec<Value> {
        self.ids
            .iter()
            .map(|id| {
                let lost = if self.past_limit.contains(id) {
                    "past-waiting-limit"
                } else {
                    "outright"
                };
                json!({ "id": id.to_string(), "lost": lost })
            })
            .collect()
    }
}

/// Every slot is claimed by ended runs, and the tick frees some of them by itself: the runs it
/// waits for within the waiting limit, the lost runs, those of them that waited past the limit,
/// and the limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SlotsWait {
    pub(super) waiting: Vec<RunId>,
    pub(super) lost: Vec<RunId>,
    pub(super) past_limit: Vec<RunId>,
    pub(super) limit_secs: u64,
}

impl SlotsWait {
    /// What every session's hold adds: counts only, so it names no other session's run. A run
    /// past the waiting limit is named apart from the outright-lost ones, since the scheduler
    /// still frees it once its processes end.
    pub(super) fn shown(&self) -> String {
        let waiting = self.waiting.len();
        let runs = if waiting == 1 { "run" } else { "runs" };
        let mut text = format!(
            "waiting for {waiting} restart-left or kept {runs} to end; {SLOTS_COME_BACK}; \
             past {}s a waiting run counts as lost",
            self.limit_secs
        );
        match outright(&self.lost, &self.past_limit).len() {
            0 => {}
            1 => text.push_str("; 1 more is held by a run only an operator's act frees"),
            lost => text.push_str(&format!(
                "; {lost} more are held by runs only an operator's act frees"
            )),
        }
        match self.past_limit.len() {
            0 => {}
            1 => text.push_str(
                "; 1 more waited past the limit and counts as lost until the scheduler frees it",
            ),
            past => text.push_str(&format!(
                "; {past} more waited past the limit and count as lost until the scheduler frees \
                 them"
            )),
        }
        text
    }

    /// The console's line for this wait.
    pub(super) fn line(&self) -> String {
        let mut text = format!(
            "heavy: every slot is claimed by an ended run: runs {} wait for their processes to \
             end, and the scheduler frees each by itself then; each counts as lost for admission \
             once it has waited {}s",
            join_ids(&self.waiting),
            self.limit_secs
        );
        let outright = outright(&self.lost, &self.past_limit);
        if !outright.is_empty() {
            text.push_str(&format!(
                "; runs {} only an operator's act frees",
                join_ids(&outright)
            ));
        }
        if !self.past_limit.is_empty() {
            text.push_str(&format!(
                "; runs {} waited past the {}s waiting limit and count as lost until the \
                 scheduler frees them",
                join_ids(&self.past_limit),
                self.limit_secs
            ));
        }
        text
    }
}

/// The counted claims, read at one moment: the number of slots, the lost claims, the waiting
/// ones, the lost ones that are lost only because they waited past the limit, every run whose
/// record keeps a claim, counted or not, what of the standing locks this service holds, and the
/// search of the slot locks the read made.
struct Claims {
    light_lost: usize,
    light_seen: Vec<RunId>,
    count: usize,
    lost: Vec<RunId>,
    waiting: Vec<RunId>,
    past_limit: Vec<RunId>,
    kept: BTreeSet<RunId>,
    owned: OwnHolds,
    names: LockNames,
}

/// A search of the slot locks: the slot and line found, none, or why not every lock was read.
pub(super) type Found = std::result::Result<Option<(PathBuf, String)>, String>;

/// What the slot locks say of a run whose record does not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetAsideEvidence {
    /// A slot's holder line names the run, so its slot is held.
    Named,
    /// Every lock was read and none names the run.
    NoneNamed,
    /// Not every lock could be read, or the search panicked: the run may hold a slot.
    Unknown,
}

impl SetAsideEvidence {
    /// The evidence a search of the slot locks gives.
    pub(super) fn of(search: &std::thread::Result<Found>) -> Self {
        match search {
            Ok(Ok(Some(_))) => Self::Named,
            Ok(Ok(None)) => Self::NoneNamed,
            Ok(Err(_)) | Err(_) => Self::Unknown,
        }
    }
}

/// Whether a set-aside run with `evidence` counts as a lost claim at unix second `now`: always
/// while a slot names it or the locks cannot be read whole, and otherwise only within `limit`
/// seconds of `seen`, its first sighting. A sighting later than `now`, or none yet, counts as
/// `now`.
pub(super) fn set_aside_counts(
    evidence: SetAsideEvidence,
    seen: Option<u64>,
    now: u64,
    limit: u64,
) -> bool {
    match evidence {
        SetAsideEvidence::Named | SetAsideEvidence::Unknown => true,
        SetAsideEvidence::NoneNamed => {
            now < seen.map_or(now, |seen| seen.min(now)).saturating_add(limit)
        }
    }
}

/// Whether `line` is a whole holder line of run `id` that `mine` owns, whatever its holder.
pub(super) fn names_run(line: &str, id: RunId, mine: Mine) -> bool {
    run_of_line(line, mine).is_some_and(|(named, _)| named == id)
}

/// The run, its holder and the id of the service that wrote it, when `line` is a whole holder
/// line in a run service's form, read by [`QueueName::parse`], whoever wrote it. The number
/// counts only in the one spelling the store writes, so `r01` names no run.
///
/// [`QueueName::parse`]: crate::heavy_run::QueueName::parse
pub(super) fn line_run(line: &str) -> Option<(RunId, &str, Option<u32>)> {
    let name = crate::heavy_queue::store::lock_line_name(line)?;
    let id = RunId(name.run_number()?);
    id.is_named_by(&name)
        .then_some((id, name.holder, name.service))
}

/// The run and its holder that `line` names, when it is a whole holder line that `mine` owns
/// ([`Mine::owns`]): one with this service's id, or one with no id that names a number below the
/// counter. Any other whole holder line is another holder's, and holds a busy slot only.
pub(super) fn run_of_line(line: &str, mine: Mine) -> Option<(RunId, &str)> {
    let (id, holder, service) = line_run(line)?;
    mine.owns(id, service).then_some((id, holder))
}

/// The slot of `slots` whose lock carries a whole holder line of run `id` whose service id, or
/// none, `keep` accepts, with that exact line, if a search finds one.
fn lock_naming(
    slots: &dyn Slots,
    id: RunId,
    keep: impl Fn(Option<u32>) -> bool,
) -> Option<(PathBuf, String)> {
    let owns = |line: &str| matches!(line_run(line), Some((named, _, service)) if named == id && keep(service));
    panic::catch_unwind(AssertUnwindSafe(|| slots.find_line(&owns)))
        .ok()
        .and_then(std::result::Result::ok)
        .flatten()
}

/// The slot of `slots` whose lock names run `id` with the id of a service other than `mine`'s,
/// and that id, if a search finds one. Such a lock is that other service's.
pub(super) fn foreign_naming(slots: &dyn Slots, id: RunId, mine: Mine) -> Option<(PathBuf, u32)> {
    let foreign = |service: Option<u32>| service.is_some() && !mine.owns(id, service);
    let (slot, line) = lock_naming(slots, id, foreign)?;
    let (_, _, service) = line_run(&line)?;
    Some((slot, service?))
}

/// Why the attested reconcile refuses run `id` when the lock in `slot` names it with the id of
/// another service, `service`, while this service's lines carry `own`. Nothing ends a holder
/// that no longer runs, so it names the way out ([`dead_holder_way_out`]).
pub(super) fn foreign_lock(slot: &Path, id: RunId, service: u32, own: ServiceId) -> String {
    format!(
        "{} names {id} but carries another run service's id (svc={service:08x}); this service's \
         lines carry its own id (svc={own}), so that lock is the other service's, holds a busy \
         slot only and frees when that holder ends, if it still runs; reconcile does not free it; \
         {}",
        slot.display(),
        dead_holder_way_out(slot)
    )
}

/// The start line when the service id file could not be read or held no id, `why`, so the store
/// made the new id `service`.
pub(super) fn service_id_replaced_line(why: &str, service: &str) -> String {
    format!(
        "heavy: the service id file could not be read ({why}), so this service made a new id, \
         svc={service}; a slot lock whose line carries the old id and that no record of this \
         service names now reads as another service's: it counts as a busy slot only, and \
         `held` names its folder and its way out, `free-lock` at the console or its removal by \
         hand, once you checked that none of its run's processes remain; a run whose record names \
         its lock line keeps its own way out"
    )
}

/// The way out of a slot lock in `slot` that another holder took, when that holder is another
/// run service that no longer runs: nothing ends it, so the operator frees it on their word with
/// `free-lock` at this console (`super::console`), after the checks the service can make, or a
/// person at a shell with no console removes it by hand.
pub(super) fn dead_holder_way_out(slot: &Path) -> String {
    let name = slot.file_name().map_or_else(
        || slot.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!(
        "if that holder is another run service that no longer runs, nothing ends it: once you \
         checked by hand that none of its processes remain, `free-lock {name} attest` at this \
         service's console frees it on your word after the checks it can make; at a shell with no \
         console, remove the lock folder {} by hand",
        slot.display()
    )
}

/// What one search of the slot locks found: every whole holder line in a run service's form,
/// whether every lock was read, or why not, and what that says of a run no lock names. Whose each
/// line is, is read against a store's [`Mine`] when asked.
pub(super) struct LockNames {
    pub(super) whole: std::result::Result<(), String>,
    unnamed: SetAsideEvidence,
    /// Every whole holder line in a run service's form, as read, one per lock, with or without a
    /// service id.
    lines: Vec<String>,
}

impl LockNames {
    /// How many locks name each run in a line `mine` owns.
    pub(super) fn named(&self, mine: Mine) -> BTreeMap<RunId, usize> {
        let mut named = BTreeMap::new();
        for (id, _) in self.lines.iter().filter_map(|line| run_of_line(line, mine)) {
            *named.entry(id).or_insert(0) += 1;
        }
        named
    }

    /// How many locks name run `id` in a line `mine` owns.
    pub(super) fn naming(&self, id: RunId, mine: Mine) -> usize {
        self.lines
            .iter()
            .filter(|line| names_run(line, id, mine))
            .count()
    }

    /// Every run a lock names in a line with `service`'s id, whatever its number. A search that
    /// did not read every lock gives the lines it read.
    pub(super) fn own_runs(&self, service: ServiceId) -> BTreeSet<RunId> {
        self.lines
            .iter()
            .filter_map(|line| line_run(line))
            .filter(|&(_, _, svc)| svc == Some(service.0))
            .map(|(run, _, _)| run)
            .collect()
    }
}

/// The exact lock lines the records of `runs` name for claims still open. Each is this store's own
/// take's bytes, whatever service id it carries, so none of them is another holder's lock.
pub(super) fn recorded_lines(runs: &Runs) -> BTreeSet<&str> {
    runs.metas
        .iter()
        .filter(|meta| meta.lock_open())
        .filter_map(|meta| meta.lock_line.as_deref())
        .collect()
}

/// One search of `slots`' locks, with a panic caught. The search is offered every line and takes
/// none, so it reads every lock: a lock it could not read is named in `whole`.
pub(super) fn lock_names(slots: &dyn Slots) -> LockNames {
    let lines = std::cell::RefCell::new(Vec::new());
    let owns = |line: &str| {
        if line_run(line).is_some() {
            lines.borrow_mut().push(line.to_string());
        }
        false
    };
    let search = panic::catch_unwind(AssertUnwindSafe(|| slots.find_line(&owns)));
    let unnamed = SetAsideEvidence::of(&search);
    let whole = match search {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("searching the slot locks panicked".to_string()),
    };
    LockNames {
        whole,
        unnamed,
        lines: lines.into_inner(),
    }
}

/// A holder line of [`LockNames`] that is another holder's, as read: the run and holder it names,
/// and the id of the service that wrote it, when it carries one.
struct OtherLine<'a> {
    line: &'a str,
    id: RunId,
    holder: &'a str,
    service: Option<u32>,
}

/// The lines of `names` that `mine` does not own ([`Mine::owns`]): one with another service's id
/// whatever its number, and one with no id that names a number this store never gave out. A line
/// a record names (`recorded`, [`recorded_lines`]) is this store's own and never among them.
fn other_lines<'a>(
    names: &'a LockNames,
    mine: Mine,
    recorded: &'a BTreeSet<&str>,
) -> impl Iterator<Item = OtherLine<'a>> {
    names.lines.iter().filter_map(move |line| {
        let (id, holder, service) = line_run(line)?;
        (!mine.owns(id, service) && !recorded.contains(line.as_str())).then_some(OtherLine {
            line: line.as_str(),
            id,
            holder,
            service,
        })
    })
}

/// How many locks of `names` are another holder's ([`other_lines`]), each distinct line counted
/// once, as [`others_held_lines`] names them.
pub(super) fn others_count(names: &LockNames, mine: Mine, recorded: &BTreeSet<&str>) -> usize {
    other_lines(names, mine, recorded)
        .map(|other| other.line)
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

/// What `held` says of each lock of `names` that is another holder's: its folder, the run and
/// holder its line names, its service id when it has one, that it counts as busy only, and its
/// way out ([`dead_holder_way_out`]). The search that read `names` gives no folder, so each line is
/// looked up once by its exact text; a lock gone since then is not named.
pub(super) fn others_held_lines(
    slots: &dyn Slots,
    names: &LockNames,
    mine: Mine,
    recorded: &BTreeSet<&str>,
) -> Vec<String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for other in other_lines(names, mine, recorded) {
        if seen.contains(&other.line) {
            continue;
        }
        seen.push(other.line);
        let exact = |line: &str| line == other.line;
        let found = panic::catch_unwind(AssertUnwindSafe(|| slots.find_line(&exact)))
            .ok()
            .and_then(std::result::Result::ok)
            .flatten();
        if let Some((slot, _)) = found {
            out.push(other_lock_line(&slot, &other));
        }
    }
    out
}

/// The `held` line of the lock in `slot` whose line `other` is another holder's.
fn other_lock_line(slot: &Path, other: &OtherLine<'_>) -> String {
    let whose = match other.service {
        Some(service) => format!("with another run service's id (svc={service:08x})"),
        None => "a run number this store never gave out".to_string(),
    };
    format!(
        "{} is another holder's lock: its line names {} ({}), {whose}; it counts as a busy slot \
         only and frees when that holder ends, if it still runs; {}",
        slot.display(),
        other.id,
        other.holder,
        dead_holder_way_out(slot)
    )
}

/// What the hold of every slot busy adds when `others` of the busy slots are another holder's
/// locks: their count, and where their way out is. Nothing when none is.
fn others_shown(others: usize) -> Option<String> {
    match others {
        0 => None,
        1 => Some(
            "1 of them is another holder's lock, which counts as busy only; `held` at the \
             console names its folder and its way out"
                .to_string(),
        ),
        n => Some(format!(
            "{n} of them are other holders' locks, which count as busy only; `held` at the \
             console names their folders and their way out"
        )),
    }
}

/// The slot of `slots` whose lock names run `id` in a line `mine` owns, with its exact line, if a
/// search finds one.
pub(super) fn slot_naming(slots: &dyn Slots, id: RunId, mine: Mine) -> Option<(PathBuf, String)> {
    lock_naming(slots, id, |service| mine.owns(id, service))
}

/// The slot of `slots` whose lock names run `id` in a line `mine` does not own, another
/// holder's, with its exact line, if a search finds one.
pub(super) fn other_naming(slots: &dyn Slots, id: RunId, mine: Mine) -> Option<(PathBuf, String)> {
    lock_naming(slots, id, |service| !mine.owns(id, service))
}

/// The runs a lock of `names` names in a line `mine` owns that have no record in `runs`, read
/// or set aside. A line with no id that names a number at or above the counter was never this
/// store's: it is another holder's, such as another run service's on the same disk, so it frees
/// by itself as the old locks' holders do; so is a line with another service's id. A line of
/// another service with no id that names a lower number cannot be told from this store's own, so
/// it is kept here.
pub(super) fn recordless(runs: &Runs, names: &LockNames, mine: Mine) -> Vec<RunId> {
    names
        .named(mine)
        .into_keys()
        .filter(|&id| !runs.ids().any(|known| known == id))
        .collect()
}

/// What the start line and `held` say of run `id`, which a slot's lock names in a line `mine`
/// owns and which has no record: the slot, and the one command that frees it.
pub(super) fn recordless_line(slots: &dyn Slots, id: RunId, mine: Mine) -> String {
    let free = format!(
        "which has no record: reconcile {id} attest frees it, on your word, once you checked by \
         hand that none of its processes remain"
    );
    match slot_naming(slots, id, mine) {
        Some((slot, line)) => {
            let holder = line_run(&line).map_or("", |(_, holder, _)| holder);
            format!(
                "{} is held by a line naming {id} ({holder}), {free}",
                slot.display()
            )
        }
        None => format!("a slot's lock names {id}, {free}"),
    }
}

/// What the start line says of run `id`, which the lock in `slot` (or a lock, when no search
/// names it now) names with this service's id more than [`PASS_MAX`] above the counter
/// `issued_below`: the counter does not move to it, and no new run is given that number.
pub(super) fn far_own_line(slot: Option<&Path>, id: RunId, issued_below: u64) -> String {
    let lock = slot.map_or_else(
        || "a slot's lock".to_string(),
        |slot| format!("the lock {}", slot.display()),
    );
    format!(
        "heavy: {lock} carries this service's id and names run {id}, more than {PASS_MAX} above \
         the counter {issued_below}, more than this store can have given out: the counter does \
         not move to it and no new run is given that number; the lock stays this service's claim \
         with no record"
    )
}

/// The runs of `ids` not in `past_limit`: those lost outright.
fn outright(ids: &[RunId], past_limit: &[RunId]) -> Vec<RunId> {
    ids.iter()
        .filter(|id| !past_limit.contains(*id))
        .copied()
        .collect()
}

/// The unix second run `meta`'s waiting claim counts toward the waiting limit from: the end its
/// record names, or its submit when no end is recorded. A restart that finds a run live writes
/// that end once, and a later restart finds the run ended and keeps it.
fn waiting_since(meta: &Meta) -> u64 {
    meta.ended_at.unwrap_or(meta.submitted_at)
}

/// The unix second run `meta`'s waiting claim counts from, read at unix second `now`: the
/// earlier of [`waiting_since`] and `seen`, the first second this service counted the claim. A
/// sighting later than `now`, or none yet, counts as `now`, so an end in the future reaches the
/// limit one limit after the first sighting.
fn waiting_start(meta: &Meta, seen: Option<u64>, now: u64) -> u64 {
    let seen = seen.map_or(now, |seen| seen.min(now));
    waiting_since(meta).min(seen)
}

/// Keeps on `inner` the first unix second each claim `claims` counts was seen, a sighting later
/// than `now` moved to `now`. A sighting goes only once the run's record keeps no claim, so a
/// lock read as free for one read does not start the count again.
fn note_seen(inner: &mut Inner, claims: &Claims, now: u64) {
    inner.claims_seen.retain(|id, _| claims.kept.contains(id));
    for &id in claims
        .lost
        .iter()
        .chain(&claims.waiting)
        .chain(&claims.light_seen)
    {
        let seen = inner.claims_seen.entry(id).or_insert(now);
        *seen = (*seen).min(now);
    }
}

fn join_ids(ids: &[RunId]) -> String {
    ids.iter()
        .map(RunId::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl Shared {
    /// Whether run `meta`'s record keeps a slot claim no live run this service started owns,
    /// with a lock that may still stand.
    fn counts_as_claim(&self, inner: &Inner, meta: &Meta) -> bool {
        let ended = meta.state.is_finished() || inner.unrecorded.contains_key(&meta.id);
        meta.lock_open()
            && ended
            && !self.operator_run(inner, meta)
            && self.lock_may_stand(meta, inner.store.mine())
    }

    /// Whether the lock run `meta` claims may still stand: its slot carries its exact line, or,
    /// with no line recorded, some slot carries a line in its holder's form that `mine` owns. A
    /// lock that cannot be read, or a check that panics, counts as standing; only a lock read as
    /// free does not.
    fn lock_may_stand(&self, meta: &Meta, mine: Mine) -> bool {
        let read = match (&meta.slot, &meta.lock_line) {
            (Some(slot), Some(line)) => {
                panic::catch_unwind(AssertUnwindSafe(|| self.slots.holds(slot, line)))
            }
            _ => self
                .find_holder_line(meta, mine)
                .map(|found| found.map(|line| line.is_some())),
        };
        !matches!(read, Ok(Ok(false)))
    }

    /// A search of the slot locks for a line in run `meta`'s holder form that `mine` owns, with a
    /// panic caught.
    fn find_holder_line(&self, meta: &Meta, mine: Mine) -> std::thread::Result<Found> {
        let owns = |line: &str| meta.id.owns_line(line, &meta.holder, mine);
        panic::catch_unwind(AssertUnwindSafe(|| self.slots.find_line(&owns)))
    }

    /// What the slot locks of `names`, one search, say of each set-aside run of `ids`: a run a
    /// line `mine` owns names is named, and every other one is named by none only when every lock
    /// read.
    fn set_aside_evidence(
        ids: &[RunId],
        names: &LockNames,
        mine: Mine,
    ) -> Vec<(RunId, SetAsideEvidence)> {
        ids.iter()
            .map(|&id| match names.unnamed {
                SetAsideEvidence::NoneNamed if names.naming(id, mine) > 0 => {
                    (id, SetAsideEvidence::Named)
                }
                whole => (id, whole),
            })
            .collect()
    }

    /// The set-aside runs of `ids` that may hold a slot at unix second `now`, as the claims count
    /// them: a slot names it, the locks cannot be read whole, or its first sighting is within the
    /// waiting limit. It searches the slot locks once, and not at all for no run.
    pub(super) fn set_aside_may_hold(&self, inner: &Inner, ids: &[RunId], now: u64) -> Vec<RunId> {
        if ids.is_empty() {
            return Vec::new();
        }
        self.set_aside_counted(inner, ids, now, &lock_names(&*self.slots))
    }

    /// [`Shared::set_aside_may_hold`] on the search `names`.
    fn set_aside_counted(
        &self,
        inner: &Inner,
        ids: &[RunId],
        now: u64,
        names: &LockNames,
    ) -> Vec<RunId> {
        let limit = self.config.waiting_limit_secs;
        Self::set_aside_evidence(ids, names, inner.store.mine())
            .into_iter()
            .filter(|&(id, evidence)| {
                set_aside_counts(evidence, inner.claims_seen.get(&id).copied(), now, limit)
            })
            .map(|(id, _)| id)
            .collect()
    }

    /// The runs of [`recordless`] whose slot nothing but an operator's act frees: those this
    /// service neither runs nor keeps a claim of in memory, since a live run's end, and a kept
    /// claim held in memory, decide their slot.
    pub(super) fn recordless_claims(
        &self,
        inner: &Inner,
        runs: &Runs,
        names: &LockNames,
    ) -> Vec<RunId> {
        recordless(runs, names, inner.store.mine())
            .into_iter()
            .filter(|id| !inner.live.contains(id) && !inner.unparsed_kept.contains_key(id))
            .collect()
    }

    /// Whether the scheduler's tick frees run `meta`'s counted claim by itself once its run's
    /// processes end: the tick runs, the claim is its candidate, its plain proof applies, and no
    /// reading refuses that proof for good.
    fn tick_frees_by_itself(&self, inner: &Inner, meta: &Meta) -> bool {
        if !self.frees_leftovers || !inner.leftovers.contains(&meta.id) {
            return false;
        }
        let mine = inner.store.mine();
        // The recorded line is this store's own take's bytes, whatever service id it carries.
        let foreign_line = meta
            .lock_line
            .as_deref()
            .is_some_and(|line| !meta.id.is_line_of(line, &meta.holder));
        if meta.interrupted.is_some() && foreign_line {
            return false;
        }
        match proof_of(self, inner, meta) {
            None => false,
            Some(Proof::StartedNothing) => {
                meta.lock_line.is_some()
                    || matches!(self.find_holder_line(meta, mine), Ok(Ok(Some(_))))
            }
            Some(Proof::ChildGone) => {
                !self.group_refused_for_good(meta) && !self.rest_lost(inner, meta)
            }
        }
    }

    /// Whether a reading of what run `meta`'s child inherited keeps its claim lost now, so only an
    /// operator's act frees it while that reading stands. At any time: the run was started with no
    /// hold file and its kept reason has no older proof. Once its recorded child is gone and its
    /// group lists empty: a probe of its output or hold file, or of its held pipe, failed (the tick
    /// reads it again, and a later read may pass), or the file at a path is not shown to be the one
    /// its child got. A process that still keeps its output or hold file locked, or its held pipe
    /// open, keeps the claim waiting instead: the tick frees it once that process ends, and past
    /// the waiting limit it counts as lost for admission only.
    fn rest_lost(&self, inner: &Inner, meta: &Meta) -> bool {
        let output = inner.store.output_path(meta.id);
        let Some(kept) = kept_of(inner, meta, &output) else {
            return false;
        };
        let (Some(pid), Some(pgid), Some(start)) =
            (meta.child_pid, meta.pgid, meta.child_start_time)
        else {
            return false;
        };
        let leader_gone = matches!(self.processes.start_time(pid), Ok(now) if now != Some(start));
        if !(leader_gone && self.processes.group_is_empty(pgid) == Some(true)) {
            return without_hold_file(self, meta.id, kept).is_some();
        }
        matches!(
            rest_of_proof(self, meta.id, kept),
            Err(Short::Unread(_) | Short::Attest(_))
        )
    }

    /// Whether the plain proof that run `meta`'s recorded child is gone can never hold: its pid or
    /// group cannot be a run's child, or its group's leader was the child and that pid now has
    /// another start time while the group lists members, so the members are a new process's.
    fn group_refused_for_good(&self, meta: &Meta) -> bool {
        let (Some(pid), Some(pgid), Some(start)) =
            (meta.child_pid, meta.pgid, meta.child_start_time)
        else {
            return true;
        };
        if pid <= 1 || pgid <= 1 {
            return true;
        }
        let pid_reused = matches!(self.processes.start_time(pid), Ok(Some(now)) if now != start);
        pid == pgid && pid_reused && self.processes.group_is_empty(pgid) == Some(false)
    }

    /// The counted claims read at unix second `now`: none when the slots do not say their count,
    /// and why not when the runs folder cannot be listed or the count panics. A waiting claim at
    /// or past the waiting limit is lost. A set-aside run whose record does not parse is lost
    /// while [`Shared::set_aside_may_hold`] says so, unless it is a live run this service
    /// started, which ends by itself. A lock that names a run with no record is lost while it
    /// stands ([`Shared::recordless_claims`]). A kept end whose record is gone, held in memory
    /// ([`Inner::unparsed_kept`]), is lost when only the attested reconcile frees it, and
    /// otherwise waits as a readable kept claim does. Every set-aside run stays kept, so its first
    /// sighting stays too. One search of the slot locks serves both.
    fn claims(&self, inner: &Inner, now: u64) -> std::result::Result<Option<Claims>, String> {
        let count = match panic::catch_unwind(AssertUnwindSafe(|| self.slots.count())) {
            Ok(Some(count)) => count,
            Ok(None) => return Ok(None),
            Err(_) => return Err("the slots' count panicked".to_string()),
        };
        let runs = inner.store.read_runs().map_err(|e| format!("{e:#}"))?;
        let limit = self.config.waiting_limit_secs;
        // Its state is unknown, so its slot may be held: it counts while a slot names it, the locks
        // cannot be read whole, or its first sighting is within the waiting limit.
        let set_aside: Vec<RunId> = runs
            .unreadable
            .iter()
            .map(|bad| bad.id)
            .filter(|id| !inner.live.contains(id))
            .collect();
        let names = lock_names(&*self.slots);
        // Nothing frees such a lock by itself, so it counts for as long as it names the run.
        let recordless = self.recordless_claims(inner, &runs, &names);
        let mine = inner.store.mine();
        let mut lost = self.set_aside_counted(inner, &set_aside, now, &names);
        // A set-aside run counted while the locks cannot be read whole may hold any folder.
        let mut unlocated = lost
            .iter()
            .filter(|&&id| {
                names.unnamed == SetAsideEvidence::Unknown && names.naming(id, mine) == 0
            })
            .count();
        lost.extend(&recordless);
        // A kept end whose record is gone is held in memory only: the tick frees it within the
        // waiting limit when its proof applies, and otherwise only the attested reconcile does.
        let gone_kept: Vec<Meta> = inner
            .unparsed_kept
            .iter()
            .filter(|(id, _)| !inner.live.contains(*id) && !runs.ids().any(|known| known == **id))
            .map(|(&id, kept)| kept.meta(id))
            .collect();
        let mut claims = Claims {
            light_lost: 0,
            light_seen: Vec::new(),
            count,
            lost,
            waiting: Vec::new(),
            past_limit: Vec::new(),
            kept: runs
                .metas
                .iter()
                .filter(|meta| meta.lock_open())
                .map(|meta| meta.id)
                .chain(set_aside)
                .chain(recordless)
                .chain(gone_kept.iter().map(|meta| meta.id))
                .collect(),
            owned: OwnHolds::default(),
            names,
        };
        // So may a claim that names neither slot nor line, whose holder's form no lock carries.
        let unlocated_by = |meta: &Meta| {
            meta.lock_line.is_none()
                && meta.slot.is_none()
                && !claims
                    .names
                    .lines
                    .iter()
                    .any(|line| meta.id.owns_line(line, &meta.holder, mine))
        };
        for meta in &gone_kept {
            unlocated += usize::from(unlocated_by(meta));
            let by_tick = self.frees_leftovers
                && super::leftovers::proof_of_claim(self, inner, meta).is_some()
                && !self.rest_lost(inner, meta);
            if !by_tick {
                claims.lost.push(meta.id);
            } else if now
                >= waiting_start(meta, inner.claims_seen.get(&meta.id).copied(), now)
                    .saturating_add(limit)
            {
                claims.lost.push(meta.id);
                claims.past_limit.push(meta.id);
            } else {
                claims.waiting.push(meta.id);
            }
        }
        for meta in runs
            .metas
            .iter()
            .filter(|meta| self.counts_as_claim(inner, meta))
        {
            unlocated += usize::from(unlocated_by(meta));
            if !self.tick_frees_by_itself(inner, meta) {
                claims.lost.push(meta.id);
            } else if now
                >= waiting_start(meta, inner.claims_seen.get(&meta.id).copied(), now)
                    .saturating_add(limit)
            {
                claims.lost.push(meta.id);
                claims.past_limit.push(meta.id);
            } else {
                claims.waiting.push(meta.id);
            }
        }
        let mut owned = OwnHolds {
            known: runs.metas.iter().map(|meta| meta.id).collect(),
            unlocated,
            ..OwnHolds::default()
        };
        for claim in inner.live_claims.values() {
            owned.lines.insert(claim.line.clone());
            owned.pairs.insert((claim.slot.clone(), claim.line.clone()));
        }
        for meta in runs.metas.iter().filter(|meta| meta.lock_open()) {
            owned.hold(meta);
        }
        for meta in &gone_kept {
            owned.hold(meta);
        }
        claims.owned = owned;
        // Keep both pools in ownership and recovery. Only the capacity that a lost
        // lock actually occupies is unavailable; a pre-upgrade fmt may own a builder slot.
        let light = |id: &RunId| {
            let recorded = runs
                .metas
                .iter()
                .chain(&gone_kept)
                .find(|m| m.id == *id)
                .and_then(|m| m.slot.as_deref());
            match recorded {
                Some(slot) => self.slots.is_light_slot(slot),
                None => slot_naming(&*self.slots, *id, mine)
                    .is_some_and(|(slot, _)| self.slots.is_light_slot(&slot)),
            }
        };
        claims.light_seen = claims.lost.iter().filter(|id| light(id)).copied().collect();
        claims.light_lost = claims.light_seen.len();
        claims
            .light_seen
            .extend(claims.waiting.iter().filter(|id| light(id)).copied());
        claims.lost.retain(|id| !claims.light_seen.contains(id));
        claims.waiting.retain(|id| !claims.light_seen.contains(id));
        claims
            .past_limit
            .retain(|id| !claims.light_seen.contains(id));
        claims.lost.sort();
        Ok(Some(claims))
    }

    /// [`Shared::claims`], with the stretch in which they cannot be read kept on `inner`: started,
    /// audited with its error and told on the console at its first failed read, and ended and
    /// audited at the first good one.
    fn read_claims(&self, inner: &mut Inner, now: u64) -> Option<Claims> {
        match self.claims(inner, now) {
            Ok(claims) => {
                if let Some(claims) = &claims {
                    note_seen(inner, claims, now);
                }
                if let Some(was) = inner.claims_unread.take() {
                    self.audit.write(
                        "slot-claims-read",
                        json!({
                            "unread_since": was.since,
                            "unread_secs": now.saturating_sub(was.since),
                        }),
                    );
                }
                claims
            }
            Err(why) => {
                if inner.claims_unread.is_none() {
                    let limit = self.config.waiting_limit_secs;
                    self.audit.write(
                        "slot-claims-unread",
                        json!({
                            "since": now,
                            "error": cut_to(&why, AUDIT_DETAIL_MAX),
                            "waiting_limit_secs": limit,
                        }),
                    );
                    warn(format_args!(
                        "heavy: the service cannot read its slot claims: {why}; runs already \
                         queued stay queued, a new submit may fail until they read again, and \
                         once the claims are unread for {limit}s while every slot is busy, no \
                         run this service started is live and no run it waits for is within \
                         that limit, every session's runs are denied"
                    ));
                    inner.claims_unread = Some(Unread {
                        since: now,
                        refused: false,
                    });
                }
                None
            }
        }
    }

    /// The console's `held` line while the slot claims cannot be read, as the last read left them,
    /// with whether their refusal stands judged now.
    pub(super) fn unread_line(&self, inner: &mut Inner) -> Option<String> {
        let now = unix_now();
        self.unread_refusal(inner, now);
        let unread = inner.claims_unread.as_ref()?;
        Some(unread.line(now, self.config.waiting_limit_secs))
    }

    /// Reuse the same proof and wait limits, but never add builder locks to the light count.
    pub(super) fn light_refusal(
        &self,
        inner: &mut Inner,
        now: u64,
    ) -> (Option<&'static str>, Option<LockNames>) {
        let Some(claims) = self.read_claims(inner, now) else {
            return (
                self.unread_refusal(inner, now).then_some(CLAIMS_UNREAD),
                None,
            );
        };
        let other = self
            .other_clocks(inner, &claims.owned, now)
            .map_or(0, |(clocks, _)| {
                clocks
                    .iter()
                    .filter(|c| c.counted() && self.slots.is_light_slot(&c.folder.slot))
                    .count()
            });
        let lost =
            claims.light_lost + other >= crate::heavy_queue::measured_slots::LIGHT_SLOTS as usize;
        (lost.then_some(LIGHT_LOST), Some(claims.names))
    }

    /// The fixed reason every submit and every queued head is refused with now:
    /// [`ALL_SLOTS_LOST`] while every slot is lost; [`OTHERS_PAST_LIMIT`] or
    /// [`OTHERS_PAST_LIMIT_HELD`] while every slot is busy and other holders' locks past the
    /// waiting limit, with the lost claims, reach the number of slots; and [`CLAIMS_UNREAD`] while
    /// the claims cannot be read past the waiting limit, every slot is busy, no run this service
    /// started is live and no run it waits for is within that limit. With it comes the search of
    /// the slot locks its read of the claims made, so a submit passes over the numbers that search
    /// found and does not search again. No search comes when the claims were not read: the slots
    /// do not say their count, the count panicked, or the runs folder cannot be listed.
    pub(super) fn slots_refusal(
        &self,
        inner: &mut Inner,
    ) -> (Option<&'static str>, Option<LockNames>) {
        self.slots_refusal_searched_at(inner, unix_now())
    }

    /// The reason of [`Shared::slots_refusal`] at unix second `now`, which every limit is
    /// measured on. One read of the claims serves both episodes.
    pub(super) fn slots_refusal_at(&self, inner: &mut Inner, now: u64) -> Option<&'static str> {
        self.slots_refusal_searched_at(inner, now).0
    }

    /// [`Shared::slots_refusal`] at unix second `now`.
    fn slots_refusal_searched_at(
        &self,
        inner: &mut Inner,
        now: u64,
    ) -> (Option<&'static str>, Option<LockNames>) {
        let Some(claims) = self.read_claims(inner, now) else {
            return (
                self.unread_refusal(inner, now).then_some(CLAIMS_UNREAD),
                None,
            );
        };
        if self.episode(inner, &claims).is_some() {
            inner.others_lost = None;
            return (Some(ALL_SLOTS_LOST), Some(claims.names));
        }
        let refusal = self
            .others_refusal(inner, &claims, now, None)
            .or_else(|| self.unread_refusal(inner, now).then_some(CLAIMS_UNREAD));
        (refusal, Some(claims.names))
    }

    /// [`Shared::slots_refusal`] only while an episode or an unread stretch stands, so a caller
    /// on a hot path reads the records only then.
    pub(super) fn still_refused(&self, inner: &mut Inner) -> Option<&'static str> {
        self.still_refused_at(inner, unix_now())
    }

    /// [`Shared::still_refused`] at unix second `now`.
    pub(super) fn still_refused_at(&self, inner: &mut Inner, now: u64) -> Option<&'static str> {
        if inner.all_lost.is_none() && inner.claims_unread.is_none() && inner.others_lost.is_none()
        {
            return None;
        }
        self.slots_refusal_at(inner, now)
    }

    /// Whether a submit is refused with [`CLAIMS_UNREAD`], the claims read again now. It reads
    /// the records only while an unread stretch stands, so a submit reaches it before its own
    /// reads of the store.
    pub(super) fn claims_unread_refused(&self, inner: &mut Inner) -> bool {
        if inner.claims_unread.is_none() {
            return false;
        }
        let now = unix_now();
        self.read_claims(inner, now);
        self.unread_refusal(inner, now)
    }

    /// Whether the unread stretch, as the last read left it, refuses runs at unix second `now`:
    /// it has lasted the waiting limit, no run this service started is live, the slots say every
    /// slot is busy, and no claim the tick frees by itself is within its own waiting limit. The
    /// refusal is audited and told on the console once each time it starts.
    fn unread_refusal(&self, inner: &mut Inner, now: u64) -> bool {
        let limit = self.config.waiting_limit_secs;
        let Some(since) = inner.claims_unread.as_ref().map(|unread| unread.since) else {
            return false;
        };
        let refused = now >= since.saturating_add(limit)
            && inner.live.is_empty()
            && self.slots_busy()
            && !self.leftover_waits(inner, now);
        let Some(unread) = inner.claims_unread.as_mut() else {
            return false;
        };
        if refused && !unread.refused {
            self.audit.write(
                "slot-claims-unread-refused",
                json!({ "since": since, "waiting_limit_secs": limit }),
            );
            warn(format_args!(
                "heavy: the slot claims have been unread since unix second {since}, past the \
                 {limit}s waiting limit, while every slot is busy, no run this service started \
                 is live and no run it waits for is within that limit; every session's runs are \
                 denied until the claims read again"
            ));
        }
        unread.refused = refused;
        refused
    }

    /// Whether a claim the scheduler's tick frees by itself is within its own waiting limit at unix
    /// second `now`: a run an earlier start left, or one that ended with its slot kept. Each is
    /// read from its own record, which reads while the runs folder cannot be listed. Such a run
    /// frees its slot by itself, as a live run does, so it keeps the unread refusal off for as long
    /// as the readable claims would count it waiting, and no longer. Its first sighting is kept as
    /// a good read keeps it, so an end in the future still reaches the limit. A record that cannot
    /// be read keeps nothing off.
    fn leftover_waits(&self, inner: &mut Inner, now: u64) -> bool {
        if !self.frees_leftovers {
            return false;
        }
        let limit = self.config.waiting_limit_secs;
        let ids: Vec<RunId> = inner.leftovers.iter().copied().collect();
        let mut waits = false;
        for id in ids {
            let Ok(Some(meta)) = inner.store.meta(id) else {
                continue;
            };
            if !self.counts_as_claim(inner, &meta) || !self.tick_frees_by_itself(inner, &meta) {
                continue;
            }
            let seen = inner.claims_seen.entry(id).or_insert(now);
            *seen = (*seen).min(now);
            let seen = Some(*seen);
            waits |= now < waiting_start(&meta, seen, now).saturating_add(limit);
        }
        waits
    }

    /// The episode when every slot is lost now, read from the records, with the audit and the
    /// console told once when an episode starts or ends. Slots that do not say their count give
    /// none. Claims that cannot be read give none here too, and their stretch is bounded by
    /// [`Shared::slots_refusal`].
    pub(super) fn all_slots_lost(&self, inner: &mut Inner) -> Option<AllLost> {
        self.all_slots_lost_at(inner, unix_now())
    }

    /// [`Shared::all_slots_lost`] at unix second `now`, which the waiting limit is measured on,
    /// so a test passes a moment at the limit and sleeps for none.
    pub(super) fn all_slots_lost_at(&self, inner: &mut Inner, now: u64) -> Option<AllLost> {
        let claims = self.read_claims(inner, now)?;
        self.episode(inner, &claims)
    }

    /// The episode `claims` show, told once at its start and once at its end.
    fn episode(&self, inner: &mut Inner, claims: &Claims) -> Option<AllLost> {
        let (count, ids) = (claims.count, &claims.lost);
        if count > 0 && ids.len() >= count {
            let lost = AllLost {
                ids: ids.clone(),
                past_limit: claims.past_limit.clone(),
                slots: count,
                limit_secs: self.config.waiting_limit_secs,
            };
            if inner.all_lost.is_none() {
                self.audit.write(
                    "all-slots-lost",
                    json!({
                        "ids": lost.ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                        "runs": lost.kinds(),
                        "slots": count,
                        "waiting_limit_secs": lost.limit_secs,
                    }),
                );
                warn(lost.line());
            }
            inner.all_lost = Some(lost.clone());
            return Some(lost);
        }
        if let Some(was) = inner.all_lost.take() {
            self.audit.write(
                "all-slots-lost-ended",
                json!({
                    "ids": was.ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "lost_now": ids.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "slots": count,
                }),
            );
        }
        None
    }

    /// [`Shared::all_slots_lost`] only while an episode stands, so a caller on a hot path reads
    /// the records only then.
    pub(super) fn still_all_lost(&self, inner: &mut Inner) -> Option<AllLost> {
        inner.all_lost.as_ref()?;
        self.all_slots_lost(inner)
    }

    /// The wait when ended runs' claims take every slot, not every one is lost, and at least one
    /// is waiting. It reads the records only while the tick has candidates, and it starts or ends
    /// an episode as [`Shared::all_slots_lost`] does, so a waiting claim that turned lost is
    /// counted at once.
    pub(super) fn slots_wait(&self, inner: &mut Inner) -> Option<SlotsWait> {
        self.slots_wait_at(inner, unix_now())
    }

    /// [`Shared::slots_wait`] at unix second `now`, which the waiting limit is measured on.
    pub(super) fn slots_wait_at(&self, inner: &mut Inner, now: u64) -> Option<SlotsWait> {
        if !self.frees_leftovers || inner.leftovers.is_empty() {
            return None;
        }
        let claims = self.read_claims(inner, now)?;
        if self.episode(inner, &claims).is_some()
            || claims.waiting.is_empty()
            || claims.lost.len() + claims.waiting.len() < claims.count
        {
            return None;
        }
        Some(SlotsWait {
            waiting: claims.waiting,
            lost: claims.lost,
            past_limit: claims.past_limit,
            limit_secs: self.config.waiting_limit_secs,
        })
    }

    /// The slots' `hold`, with the wait added to its reason while one stands, and the unread
    /// claims while they cannot be read. While the slots say every slot is busy, the claims are
    /// read even when the tick has no candidates, whatever this service runs, so a read that fails
    /// there starts its stretch; while no run this service started is live too, every slot lost
    /// there starts its episode. The other holders' locks' clocks are read with those claims, so
    /// every slot held by locks past the limit and lost claims starts its episode here, and the
    /// next head look ends the queued run. While every slot is busy and some busy
    /// slots are another holder's locks, it adds their count and points to `held`, which names
    /// each one's folder and way out; with none, the slots' own words stay as they are.
    pub(super) fn with_slots_wait(&self, inner: &mut Inner, hold: Hold) -> Hold {
        self.with_slots_wait_at(inner, hold, unix_now())
    }

    /// [`Shared::with_slots_wait`] at unix second `now`, which every limit is measured on.
    pub(super) fn with_slots_wait_at(&self, inner: &mut Inner, mut hold: Hold, now: u64) -> Hold {
        // A floor hold read first never hides every slot busy beneath it.
        let all_busy = self.busy_under(&hold);
        let read_by_wait = self.frees_leftovers && !inner.leftovers.is_empty();
        if let Some(wait) = self.slots_wait_at(inner, now) {
            hold.reason = format!("{}; {}", hold.reason, wait.shown());
        } else if !read_by_wait
            && inner.claims_unread.is_none()
            && inner.live.is_empty()
            && all_busy
        {
            // A hand edit, such as a removed record, may have made every slot lost with no event
            // to say so: the episode starts here, so the next head look ends the queued run.
            self.all_slots_lost_at(inner, now);
        }
        // Another holder's lock ends by no act of this service, so no live run of its own and no
        // leftover keeps this read off.
        if all_busy && let Some(claims) = self.read_claims(inner, now) {
            self.others_refusal(inner, &claims, now, Some(true));
        }
        if let Some(unread) = &inner.claims_unread {
            let shown = unread.shown(self.config.waiting_limit_secs);
            hold.reason = format!("{}; {shown}", hold.reason);
        }
        if all_busy {
            let runs = inner.store.read_runs().ok();
            let recorded = runs.as_ref().map(recorded_lines).unwrap_or_default();
            let others = others_count(&lock_names(&*self.slots), inner.store.mine(), &recorded);
            if let Some(shown) = others_shown(others) {
                hold.reason = format!("{}; {shown}", hold.reason);
            }
        }
        hold
    }

    /// Each standing lock folder that no live run or claim of this service holds, as `owned` says,
    /// with its clock at unix second `now`, and whether every name was read; `None` when the slots
    /// do not list their folders or the listing panics. The first sightings are kept on `inner`:
    /// one goes only when a read of every name finds its folder gone or its line changed. A folder
    /// heavy-run's rule reads live takes no clock. Of the folders with no readable line,
    /// as many as `owned` counts claims no search ties to a folder are left uncounted, those past
    /// the limit first.
    fn other_clocks(
        &self,
        inner: &mut Inner,
        owned: &OwnHolds,
        now: u64,
    ) -> Option<(Vec<OtherClock>, bool)> {
        let read = panic::catch_unwind(AssertUnwindSafe(|| self.slots.standing()))
            .ok()
            .flatten()?;
        let whole = read.whole.is_ok();
        if whole {
            inner.others_seen.retain(|(slot, line), _| {
                read.folders.iter().any(|folder| {
                    folder.slot == *slot
                        && (matches!(folder.holder, HolderRead::Unreadable(_))
                            || folder.line() == line.as_deref())
                })
            });
        }
        let mine = inner.store.mine();
        let limit = self.config.waiting_limit_secs;
        let mut clocks = Vec::new();
        for folder in read.folders {
            // A lock heavy-run reads live is its holder's to end. One it reads ended takes the
            // clock: only a later heavy-run frees it, and none may come.
            if owned.holds(&folder, mine) || matches!(folder.old_route, Some(OldRouteVerdict::Live))
            {
                continue;
            }
            let key = (folder.slot.clone(), folder.line().map(str::to_string));
            let first = inner.others_seen.entry(key).or_insert(now);
            *first = (*first).min(now);
            let mut seen = *first;
            // A holder file that cannot be read for a moment keeps the clock of the newest line
            // seen in its folder.
            if matches!(folder.holder, HolderRead::Unreadable(_)) {
                seen = inner
                    .others_seen
                    .iter()
                    .filter(|((slot, line), _)| *slot == folder.slot && line.is_some())
                    .map(|(_, &at)| at)
                    .max()
                    .unwrap_or(seen);
            }
            let (since, from) = match folder.modified.filter(|&modified| modified <= now) {
                // On a tie the file's time is named: it is the one a restart still reads.
                Some(modified) if modified <= seen => (modified, ClockFrom::Modified),
                _ => (seen, ClockFrom::Sighting),
            };
            clocks.push(OtherClock {
                folder,
                since,
                from,
                age: now.saturating_sub(since),
                past: now >= since.saturating_add(limit),
                maybe_own: false,
            });
        }
        let mut cover = owned.unlocated;
        for past in [true, false] {
            for clock in clocks
                .iter_mut()
                .filter(|clock| clock.past == past && clock.folder.line().is_none())
            {
                if cover == 0 {
                    break;
                }
                clock.maybe_own = true;
                cover -= 1;
            }
        }
        Some((clocks, whole))
    }

    /// The episode `claims` and the other holders' locks show at unix second `now`: the lost
    /// claims fall short of the number of slots, the locks past the limit make up the rest, and the
    /// slots say every slot is busy (`busy`, or the slots' hold read now, as
    /// [`Shared::busy_under`] reads it, when it is `None`); with
    /// whether the locks were read whole, so only a whole read that finds none ends an episode.
    fn others_past(
        &self,
        inner: &mut Inner,
        claims: &Claims,
        now: u64,
        busy: Option<bool>,
    ) -> (Option<OthersLost>, bool) {
        let Some((clocks, whole)) = self.other_clocks(inner, &claims.owned, now) else {
            return (None, false);
        };
        let past: Vec<&OtherClock> = clocks
            .iter()
            .filter(|clock| clock.counted() && !self.slots.is_light_slot(&clock.folder.slot))
            .collect();
        let (count, lost) = (claims.count, claims.lost.len());
        if past.is_empty() || lost >= count || lost + past.len() < count {
            return (None, whole);
        }
        let busy = busy.unwrap_or_else(|| self.slots_busy());
        let found = busy.then(|| OthersLost {
            folders: past.iter().map(|clock| clock.folder.slot.clone()).collect(),
            lost: claims.lost.clone(),
            slots: count,
            limit_secs: self.config.waiting_limit_secs,
            // A waiting heavy-run frees a lock it reads ended, so only an unproven one makes the
            // old route no help.
            old_route: past
                .iter()
                .any(|clock| matches!(clock.folder.old_route, Some(OldRouteVerdict::Unproven(_)))),
        });
        (found, whole)
    }

    /// The refusal of the episode [`Shared::others_past`] finds, with its audit line and console
    /// line told once when it starts; none, and the episode ended, when a read of every lock finds
    /// none. A read that misses a lock keeps the episode as it stands.
    fn others_refusal(
        &self,
        inner: &mut Inner,
        claims: &Claims,
        now: u64,
        busy: Option<bool>,
    ) -> Option<&'static str> {
        let (found, whole) = self.others_past(inner, claims, now, busy);
        let Some(lost) = found else {
            if whole {
                inner.others_lost = None;
            }
            return inner.others_lost.as_ref().map(OthersLost::reason);
        };
        if inner.others_lost.is_none() {
            self.audit.write(
                "other-locks-past-limit",
                json!({
                    "folders": lost
                        .folders
                        .iter()
                        .map(|folder| folder.display().to_string())
                        .collect::<Vec<_>>(),
                    "lost": lost.lost.iter().map(RunId::to_string).collect::<Vec<_>>(),
                    "slots": lost.slots,
                    "waiting_limit_secs": lost.limit_secs,
                    "old_route": lost.old_route,
                }),
            );
            warn(lost.line());
        }
        let reason = lost.reason();
        inner.others_lost = Some(lost);
        Some(reason)
    }

    /// The console's `held` lines of the other holders' locks at unix second `now`: the episode
    /// while one stands, judged now, then one line per standing lock folder no live run or claim of
    /// this service holds, with its clock and its way out.
    pub(super) fn other_clock_lines_at(&self, inner: &mut Inner, now: u64) -> Vec<String> {
        let Some(claims) = self.read_claims(inner, now) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        if self.episode(inner, &claims).is_none() {
            self.others_refusal(inner, &claims, now, None);
            lines.extend(inner.others_lost.as_ref().map(OthersLost::line));
        }
        let limit = self.config.waiting_limit_secs;
        let clocks = self
            .other_clocks(inner, &claims.owned, now)
            .map(|(clocks, _)| clocks)
            .unwrap_or_default();
        lines.extend(clocks.iter().map(|clock| clock.line(limit)));
        lines
    }

    /// What holds `folder` among this service's live runs and claims, read with the claims at unix
    /// second `now` by the same exclusion the clocks use ([`OwnHolds`]); or why the claims cannot
    /// be read, so the folder's class cannot be told.
    pub(super) fn folder_class(
        &self,
        inner: &Inner,
        folder: &Standing,
        now: u64,
    ) -> std::result::Result<FolderClass, String> {
        if let Some((&id, _)) = inner
            .live_claims
            .iter()
            .find(|(_, claim)| claim.slot == folder.slot)
        {
            return Ok(FolderClass::Live(id));
        }
        let claims = match self.claims(inner, now) {
            Ok(Some(claims)) => claims,
            Ok(None) => {
                return Err(
                    "the slots do not say how many slots a run may take, so this service reads \
                     no claims against them and cannot tell whether one holds the folder"
                        .to_string(),
                );
            }
            Err(why) => {
                return Err(format!(
                    "the service cannot read its slot claims ({why}), so whether one of them \
                     holds the folder cannot be told; type it again once `held` shows them read"
                ));
            }
        };
        let mine = inner.store.mine();
        if claims.owned.holds(folder, mine) {
            let named = folder.line().and_then(line_run).map(|(id, _, _)| id);
            let recorded = || {
                let runs = inner.store.read_runs().ok()?;
                runs.metas
                    .iter()
                    .find(|meta| meta.lock_open() && meta.slot.as_ref() == Some(&folder.slot))
                    .map(|meta| meta.id)
            };
            return Ok(FolderClass::Claim(named.or_else(recorded)));
        }
        Ok(FolderClass::Other {
            maybe_own: claims.owned.unlocated > 0 && folder.line().is_none(),
        })
    }

    /// The `held` clock line of the standing lock folder `slot` at unix second `now`, when it has
    /// one: a folder no live run or claim of this service holds, which heavy-run's rule does not
    /// read live or ended.
    pub(super) fn other_clock_line_of(
        &self,
        inner: &mut Inner,
        slot: &Path,
        now: u64,
    ) -> Option<String> {
        let claims = self.claims(inner, now).ok().flatten()?;
        let (clocks, _) = self.other_clocks(inner, &claims.owned, now)?;
        let limit = self.config.waiting_limit_secs;
        clocks
            .iter()
            .find(|clock| clock.folder.slot == slot)
            .map(|clock| clock.line(limit))
    }
}
