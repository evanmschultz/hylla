//! The whole-run evidence of a run whose program starts children that leave its process group:
//! Playwright, knip and vitest ([`Boundary::Run`]). A cargo run keeps the group's evidence
//! ([`Boundary::Group`]) and calls nothing here. The command runner's module doc, "What this
//! proves, and what it does not", says what the two boundaries cover.
//!
//! No attribute of a process lasts through a child that calls `setsid` and whose parent then dies,
//! so the run is the union of three readings of the process table:
//! - the run's process group, which the owner reads as it does for a cargo run;
//! - the tracked set ([`RunWide`]): the leader, and each process that joined because the owner
//!   read it as the child of a process in the set. A process keeps its place after its parent dies
//!   and launchd takes it, for as long as its pid shows the start time it joined with;
//! - the token: one environment entry, [`RUN_TOKEN_ENV`], set to a random value per run. Once the
//!   group and the tracked set read empty, every process of this user that started at or after the
//!   leader is read for it. A process found only so holds the slot and is never signalled: any
//!   process of this user can copy the value, so it proves nothing about whose the process is.
//!   The kernel shows another process's environment only for some programs: Node's (Playwright,
//!   vitest, knip and their servers) and this repository's own binaries show it, while Apple's own
//!   platform binaries (`/bin/sh`, `perl`, `sleep`) show their arguments alone, so the token
//!   never finds one of those.
//!
//! A process joins the tracked set by a proven link only when its parent, read again after its
//! children were read, still shows the start time it is tracked with, so the parent's pid was not
//! reused meanwhile, and the child started no earlier than the parent. A child of a process whose
//! link is not proven, or that the token alone found, holds the slot and is never signalled.
//!
//! A reading that fails for any cause but a pid that is gone counts as a process that still runs:
//! unsure means held. A zombie counts as gone. A process whose program is a known shared daemon
//! ([`SHARED_DAEMONS`]) that serves other runs too neither holds the slot nor is signalled, and
//! its children are not tracked.
//!
//! A stop signals each straggler by its pid alone, never by its group. A process the token alone
//! found is signalled only on an operator's attested act ([`RunWide::stop_asked`]): one SIGTERM,
//! after its start time, its user and its token were read again, and never a SIGKILL.
//!
//! What still keeps the slot after the leader's reap is reported as it changes
//! ([`Settling`]): each process with its pid, program, start and how it was found, so the lane and
//! the operator can see it and stop it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::super::fixture_runner::Sys;

/// The environment key that carries a run's token. The request may never name it: only the
/// allowed extras pass the request's check, and the service sets it last, on the command it
/// spawns.
pub const RUN_TOKEN_ENV: &str = "HEAVY_RUN_TOKEN";

/// The programs whose server, once a run starts it, serves other runs and the gate too. Such a
/// process neither keeps the slot held nor is signalled: `sccache` is the `rustc-wrapper` of the
/// operator's own Cargo home, whose server outlives the build that started it.
pub const SHARED_DAEMONS: &[&str] = &["sccache"];

/// How soon a token sweep that could not read a process is taken again.
pub(super) const TOKEN_EVERY: Duration = Duration::from_millis(500);

/// How often a token sweep is taken for the view alone, while something other than the tracked
/// set keeps the slot (the group lists members, or a process holds the output). The first comes
/// this long after the first such look, so a run that ends at once takes none.
pub(super) const VIEW_SWEEP_EVERY: Duration = Duration::from_secs(5);

/// The first buffer of a listing of a parent's children, in pids; a full one is read again four
/// times larger.
const CHILDREN_START: usize = 64;
/// The first buffer of a listing of this user's processes, in pids.
const USER_START: usize = 2048;
/// The listings of this user's processes one token sweep takes at most before it reads as unread.
const SWEEP_LISTINGS: usize = 8;
/// Retries of a listing whose buffer came back full.
const LIST_RETRIES: usize = 4;
/// `SZOMB` of `<sys/proc.h>`: a process that exited and waits for its parent's reap.
const SZOMB: u32 = 5;
/// `PROC_UID_ONLY` and `PROC_PPID_ONLY` of `<sys/proc_info.h>`: listings by effective user and by
/// parent.
const PROC_UID_ONLY: u32 = 4;
const PROC_PPID_ONLY: u32 = 6;
/// The longest path `proc_pidpath` gives (`PROC_PIDPATHINFO_MAXSIZE`).
const PATH_MAX: usize = 4 * 1024;

/// Which evidence frees a run's slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boundary {
    /// The run's process group, its held pipe and its output: cargo, whose processes stay in the
    /// group.
    Group,
    /// All of [`Boundary::Group`], and every process of the whole run besides: Playwright, knip
    /// and vitest, whose Node children may leave the group.
    Run,
}

impl Boundary {
    /// The boundary of a run of `argv`, by the program word the request names first.
    pub fn of_argv(argv: &[String]) -> Self {
        match argv.first().map(String::as_str) {
            Some("playwright" | "knip" | "vitest") => Self::Run,
            _ => Self::Group,
        }
    }

    /// How the start line and the audit name it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Group => "group",
            Self::Run => "run",
        }
    }
}

/// One process as the whole-run scan reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunProc {
    pub(crate) ppid: i32,
    pub(crate) pgid: i32,
    /// The effective user.
    pub(crate) uid: u32,
    /// In microseconds since the epoch, as the spawn record reads it.
    pub(crate) start: u64,
    pub(crate) zombie: bool,
}

/// How a process came into the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// Through proven links from the leader: the run's own, so it may be signalled.
    Edge,
    /// Through the token, a link the scan could not prove, or below such a process: it holds the
    /// slot and is signalled only on an operator's attested act.
    HoldOnly,
}

/// How a process that still keeps a run's slot was found, as the views show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StragglerKind {
    /// Through proven links from the leader: a stop signals it.
    Tracked,
    /// Through the token or an unproven link: it holds the slot, and no stop signals it.
    TokenOnly,
    /// A known shared daemon the run started: it neither holds the slot nor is signalled.
    Shared,
}

impl StragglerKind {
    /// How the views name it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Tracked => "tracked",
            Self::TokenOnly => "token only",
            Self::Shared => "shared, left alone",
        }
    }
}

/// One process of a run whose leader was reaped, as the owner last read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Straggler {
    pub pid: i32,
    /// Its program's file name, when it could be read.
    pub program: Option<String>,
    /// Its start, in microseconds since the epoch.
    pub start_us: u64,
    pub kind: StragglerKind,
}

/// What still keeps a run's slot after its leader's reap, as its owner last read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settling {
    /// When the leader was reaped, in unix seconds.
    pub reaped_at: u64,
    pub stragglers: Vec<Straggler>,
    /// Whether the run's process group listed empty; `None` when it could not be read whole.
    pub group_empty: Option<bool>,
    /// Whether a process still holds the run's held pipe or its output open.
    pub output_open: bool,
    /// Why the run's processes could not all be read, when they could not.
    pub unread: Option<String>,
}

impl Settling {
    /// The processes that keep the slot held: all but the shared daemons.
    pub fn holding(&self) -> usize {
        self.stragglers
            .iter()
            .filter(|s| s.kind != StragglerKind::Shared)
            .count()
    }

    /// The view at unix second `now`: how long ago the main program ended, how many processes
    /// still keep the slot, and, when `detail`, each with its pid, program, age and kind. Without
    /// `detail` it gives counts only.
    pub fn text(&self, now: u64, detail: bool) -> String {
        let ended = format!(
            "main program ended {} ago",
            age_text(now.saturating_sub(self.reaped_at))
        );
        let holding = self.holding();
        let mut parts = vec![ended];
        parts.push(match holding {
            0 => "no process of the run was found alive".to_string(),
            1 => "1 process of the run still lives".to_string(),
            n => format!("{n} processes of the run still live"),
        });
        if detail && !self.stragglers.is_empty() {
            let now_us = now.saturating_mul(1_000_000);
            let each: Vec<String> = self
                .stragglers
                .iter()
                .map(|s| {
                    format!(
                        "{} {} {} ({})",
                        s.pid,
                        s.program.as_deref().unwrap_or("?"),
                        age_text(now_us.saturating_sub(s.start_us) / 1_000_000),
                        s.kind.word()
                    )
                })
                .collect();
            let last = parts.len() - 1;
            parts[last] = format!("{}: {}", parts[last], each.join(", "));
        }
        if self.group_empty != Some(true) {
            parts.push(match self.group_empty {
                Some(_) => "its process group still lists members".to_string(),
                None => "its process group cannot be read whole".to_string(),
            });
        }
        if self.output_open {
            parts.push("a process still holds its output open".to_string());
        }
        if let Some(why) = &self.unread {
            parts.push(format!("its processes cannot all be read ({why})"));
        }
        parts.join("; ")
    }
}

/// `secs` as a short age: seconds under two minutes, minutes under two hours, then hours.
pub fn age_text(secs: u64) -> String {
    match secs {
        0..120 => format!("{secs}s"),
        120..7200 => format!("{}m", secs / 60),
        _ => format!("{}h", secs / 3600),
    }
}

/// One operator's attested ask to stop a process of the run that the token alone found: its pid
/// and the start, in microseconds since the epoch, it was shown with.
pub(crate) type PidAsk = (i32, u64);

/// The asks the owner of a run takes at its next look ([`RunWide::stop_asked`]).
pub(crate) type PidAsks = Arc<Mutex<Vec<PidAsk>>>;

#[derive(Debug, Clone, Copy)]
struct Member {
    start: u64,
    pgid: i32,
    found: Found,
    /// A known shared daemon: it neither holds the slot nor is signalled.
    shared: bool,
    joined: Instant,
    /// When its one SIGTERM was sent or tried, by the group's signal or its own.
    termed: Option<Instant>,
    /// Its one SIGKILL was sent or tried.
    killed: bool,
}

/// What one look at the run's processes found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    /// No process of the run is left in what was read.
    Empty,
    /// These processes of the run still run.
    Live(Vec<i32>),
    /// The table could not be read whole: why.
    Unread(String),
}

/// Whether the run is being stopped now, whether its stop may end in a SIGKILL, and the grace
/// between a straggler's SIGTERM and its SIGKILL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stop {
    pub(crate) active: bool,
    pub(crate) kill: bool,
    pub(crate) grace: Duration,
}

/// The tracked set and the token of one `Run` run, kept by its owner from the spawn to its end.
#[derive(Debug)]
pub(crate) struct RunWide {
    leader: i32,
    leader_pgid: i32,
    /// The leader's start: a process the token finds counts only from here on.
    since: u64,
    uid: u32,
    own: i32,
    own_pgrp: i32,
    /// `RUN_TOKEN_ENV=<value>`, as the environment carries it.
    entry: String,
    members: BTreeMap<i32, Member>,
    /// Each member's program file name, as last read: a view names it, and a shared daemon is
    /// known by it.
    names: BTreeMap<i32, String>,
    /// The operator's attested asks to stop a process the token alone found.
    asks: PidAsks,
    /// Set by the service's stop at `leftover_stop_secs` ([`Self::leftovers_asked`]).
    leftovers: Arc<AtomicBool>,
    /// The last sweep that could not read a process, so the next waits [`TOKEN_EVERY`].
    unread_sweep: Option<(Instant, Look)>,
    token_every: Duration,
    /// When the last sweep for the view alone was taken, or the first look that could take one.
    view_sweep: Option<Instant>,
    view_every: Duration,
    /// The SIGTERMs and SIGKILLs sent to processes outside the leader's own signals.
    pub(crate) terms: u32,
    pub(crate) kills: u32,
}

impl RunWide {
    /// The run whose leader is `leader`, as the spawn record read it (`start`, `pgid`), with
    /// `token` in its environment; `uid` is this service's effective user, `own` its pid and
    /// `own_pgrp` its group.
    pub(crate) fn new(
        leader: i32,
        start: u64,
        pgid: i32,
        uid: u32,
        own: (i32, i32),
        token: &str,
    ) -> Self {
        let mut members = BTreeMap::new();
        members.insert(
            leader,
            Member {
                start,
                pgid,
                found: Found::Edge,
                shared: false,
                joined: Instant::now(),
                termed: None,
                killed: false,
            },
        );
        Self {
            leader,
            leader_pgid: pgid,
            since: start,
            uid,
            own: own.0,
            own_pgrp: own.1,
            entry: format!("{RUN_TOKEN_ENV}={token}"),
            members,
            names: BTreeMap::new(),
            asks: PidAsks::default(),
            leftovers: Arc::default(),
            unread_sweep: None,
            token_every: TOKEN_EVERY,
            view_sweep: None,
            view_every: VIEW_SWEEP_EVERY,
            terms: 0,
            kills: 0,
        }
    }

    /// This run with `asks` as the handle its operator's attested asks come through.
    pub(crate) fn with_asks(mut self, asks: PidAsks) -> Self {
        self.asks = asks;
        self
    }

    /// This run with `leftovers` as the flag the service's stop at `leftover_stop_secs` sets.
    pub(crate) fn with_leftovers(mut self, leftovers: Arc<AtomicBool>) -> Self {
        self.leftovers = leftovers;
        self
    }

    /// Whether the service asked to stop what this run left running after its leader's reap.
    pub(crate) fn leftovers_asked(&self) -> bool {
        self.leftovers.load(Ordering::SeqCst)
    }

    /// Another wait between sweeps that could not read, so a test need not wait.
    #[cfg(test)]
    pub(super) fn with_token_every(mut self, every: Duration) -> Self {
        self.token_every = every;
        self
    }

    /// Another wait between sweeps for the view alone, so a test need not wait.
    #[cfg(test)]
    pub(super) fn with_view_every(mut self, every: Duration) -> Self {
        self.view_every = every;
        self
    }

    /// Reads the tracked set again and grows it: each member still shows its start time or
    /// leaves, and each child of a member joins. With `names`, each member's program is read
    /// again too, so one that became a shared daemon by its exec stops holding the slot.
    pub(crate) fn scan(&mut self, sys: &mut dyn Sys, names: bool) -> Look {
        let mut unread: Option<String> = None;
        let pids: Vec<i32> = self.members.keys().copied().collect();
        for pid in pids {
            match self.still(sys, pid) {
                Ok(true) => {
                    if names
                        && self.read_shared(sys, pid)
                        && let Some(member) = self.members.get_mut(&pid)
                    {
                        member.shared = true;
                    }
                }
                Ok(false) => {
                    self.leave(pid);
                }
                Err(why) => {
                    unread.get_or_insert(why);
                }
            }
        }
        let mut todo: Vec<i32> = self
            .members
            .iter()
            .filter(|(_, member)| !member.shared)
            .map(|(pid, _)| *pid)
            .collect();
        while let Some(parent) = todo.pop() {
            let Some(member) = self.members.get(&parent).copied() else {
                continue;
            };
            let kids = match whole(|capacity| sys.child_pids(parent, capacity), CHILDREN_START) {
                Ok(kids) => kids,
                Err(e) => {
                    unread.get_or_insert(format!(
                        "the children of pid {parent} cannot be listed (errno {e})"
                    ));
                    continue;
                }
            };
            let mut seen = Vec::new();
            for kid in kids {
                if kid <= 1 || kid == self.own || self.members.contains_key(&kid) {
                    continue;
                }
                match sys.run_proc(kid) {
                    Ok(proc) if proc.zombie => {}
                    Ok(proc) if proc.ppid == parent => seen.push((kid, proc)),
                    // It left the parent between the listing and the read: the next scan reads it
                    // where it went, or the token does.
                    Ok(_) | Err(libc::ESRCH) => {}
                    Err(e) => {
                        unread.get_or_insert(format!("pid {kid} cannot be read (errno {e})"));
                    }
                }
            }
            if seen.is_empty() {
                continue;
            }
            // Read again after its children, the parent still showing its start time proves its pid
            // was not reused while they were read.
            let proven = matches!(self.still(sys, parent), Ok(true));
            let now = Instant::now();
            for (kid, proc) in seen {
                let found = if proven && member.found == Found::Edge && proc.start >= member.start {
                    Found::Edge
                } else {
                    Found::HoldOnly
                };
                let shared = self.read_shared(sys, kid);
                self.members.insert(
                    kid,
                    Member {
                        start: proc.start,
                        pgid: proc.pgid,
                        found,
                        shared,
                        joined: now,
                        termed: None,
                        killed: false,
                    },
                );
                if !shared {
                    todo.push(kid);
                }
            }
        }
        match unread {
            Some(why) => Look::Unread(why),
            None => self.live(),
        }
    }

    /// One look at the whole run once its leader was reaped: the tracked set read again, and,
    /// when it reads empty, a sweep for the token. When nothing else keeps the slot
    /// (`sweep_ready`: the run's group lists empty and no process holds its output), the sweep
    /// is taken now, so the last sweep comes right before the release; a sweep that could not
    /// read a process is taken again only [`TOKEN_EVERY`] later, and until then its reading
    /// stands. While something else keeps the slot, a sweep is taken for the view alone, the
    /// first [`VIEW_SWEEP_EVERY`] after the first such look and then once each
    /// [`VIEW_SWEEP_EVERY`]: so a process with the token that holds the output, out of the
    /// group, is named and can be stopped, and the table is not swept every `GROUP_POLL`.
    ///
    pub(crate) fn look(&mut self, sys: &mut dyn Sys, sweep_ready: bool, now: Instant) -> Look {
        let tracked = self.scan(sys, true);
        if tracked != Look::Empty {
            return tracked;
        }
        if !sweep_ready {
            let due = match self.view_sweep {
                None => {
                    self.view_sweep = Some(now);
                    false
                }
                Some(at) => at.checked_add(self.view_every).is_none_or(|due| now >= due),
            };
            if !due {
                return tracked;
            }
            self.view_sweep = Some(now);
            return self.sweep(sys);
        }
        if let Some((at, last)) = &self.unread_sweep
            && at
                .checked_add(self.token_every)
                .is_some_and(|due| now < due)
        {
            return last.clone();
        }
        let swept = self.sweep(sys);
        self.unread_sweep = matches!(swept, Look::Unread(_)).then(|| (now, swept.clone()));
        swept
    }

    /// Every process of this user that started at or after the leader and carries the token joins
    /// as a process that holds the slot only. Its children are tracked from the next scan on.
    ///
    /// One listing is not enough: a process read as gone may have forked between the listing and
    /// its read, and its child is in no listing yet. So the listing is taken again, and each
    /// process in it not read before (by pid and start time) is read, until a listing shows no
    /// change: a process read as gone, or a new process whose parent this sweep did not read
    /// alive. A new child of a process read alive is read, but is no change: it descends from one
    /// read alive. Every process alive at the end of the sweep then was in that last listing, or
    /// descends from one in it that was read alive, so a token it carries was read too. So a
    /// busy process table, whose live processes start children all the time, still lets a sweep
    /// end. A sweep whose listings still changed after [`SWEEP_LISTINGS`] listings reads as
    /// unread, and is taken again [`TOKEN_EVERY`] later.
    fn sweep(&mut self, sys: &mut dyn Sys) -> Look {
        let mut read: BTreeMap<i32, Option<u64>> = BTreeMap::new();
        let mut unread: Option<String> = None;
        for _ in 0..SWEEP_LISTINGS {
            let pids = match whole(|capacity| sys.uid_pids(self.uid, capacity), USER_START) {
                Ok(pids) => pids,
                Err(e) => {
                    return Look::Unread(format!(
                        "the processes of user {} cannot be listed (errno {e})",
                        self.uid
                    ));
                }
            };
            let mut fresh = false;
            for pid in pids {
                if pid <= 1 || pid == self.own || self.members.contains_key(&pid) {
                    continue;
                }
                let proc = match sys.run_proc(pid) {
                    Ok(proc) => proc,
                    // Gone, perhaps after a fork: the next listing shows a child it made.
                    Err(libc::ESRCH) => {
                        fresh |= read.insert(pid, None).is_none();
                        continue;
                    }
                    Err(e) => {
                        unread.get_or_insert(format!("pid {pid} cannot be read (errno {e})"));
                        continue;
                    }
                };
                if read.insert(pid, Some(proc.start)) == Some(Some(proc.start)) {
                    continue;
                }
                let parent_alive = matches!(read.get(&proc.ppid), Some(Some(_)))
                    || self.members.contains_key(&proc.ppid);
                fresh |= proc.ppid <= 1 || !parent_alive;
                if proc.zombie || proc.start < self.since {
                    continue;
                }
                match sys.has_env(pid, &self.entry) {
                    Ok(true) => {
                        let shared = self.read_shared(sys, pid);
                        self.members.insert(
                            pid,
                            Member {
                                start: proc.start,
                                pgid: proc.pgid,
                                found: Found::HoldOnly,
                                shared,
                                joined: Instant::now(),
                                termed: None,
                                killed: false,
                            },
                        );
                    }
                    Ok(false) => {}
                    // A process that ended or became a zombie while it was read is gone.
                    Err(e) => match sys.run_proc(pid) {
                        Ok(now) if now.start == proc.start && !now.zombie => {
                            unread.get_or_insert(format!(
                                "the environment of pid {pid} cannot be read (errno {e})"
                            ));
                        }
                        _ => {}
                    },
                }
            }
            if !fresh {
                return match unread {
                    Some(why) => Look::Unread(why),
                    None => self.live(),
                };
            }
        }
        Look::Unread(format!(
            "the processes of user {} still changed after {SWEEP_LISTINGS} listings",
            self.uid
        ))
    }

    /// The members that still hold the slot.
    fn live(&self) -> Look {
        let pids: Vec<i32> = self
            .members
            .iter()
            .filter(|(_, member)| !member.shared)
            .map(|(pid, _)| *pid)
            .collect();
        if pids.is_empty() {
            Look::Empty
        } else {
            Look::Live(pids)
        }
    }

    /// Whether `pid`, a member, still shows its start time and is no zombie; it then takes its
    /// group as read now. `Err` when it cannot be read for a cause other than its end.
    fn still(&mut self, sys: &mut dyn Sys, pid: i32) -> Result<bool, String> {
        let Some(member) = self.members.get_mut(&pid) else {
            return Ok(false);
        };
        match sys.run_proc(pid) {
            Ok(proc) if proc.start == member.start && !proc.zombie => {
                member.pgid = proc.pgid;
                Ok(true)
            }
            Ok(_) | Err(libc::ESRCH) => Ok(false),
            Err(e) => Err(format!("pid {pid} cannot be read (errno {e})")),
        }
    }

    /// Notes that the leader's group got its SIGTERM at `termed` or its SIGKILL at `killed`, each
    /// the moment right after the send: each member whose group, as the last scan read it, is the
    /// leader's and that joined before that moment had that signal, so it gets no SIGTERM, or no
    /// SIGKILL, of its own. A member that joined later gets its own. The caller scans after the
    /// send and before this, so a member that left the group before the send reads as gone from
    /// it; one first read after the send may get a second SIGTERM, never none.
    pub(crate) fn group_signalled(&mut self, termed: Option<Instant>, killed: Option<Instant>) {
        let leader_pgid = self.leader_pgid;
        for member in self.members.values_mut() {
            if member.pgid != leader_pgid {
                continue;
            }
            if let Some(at) = termed
                && member.joined <= at
            {
                member.termed.get_or_insert(at);
            }
            if let Some(at) = killed
                && member.joined <= at
            {
                member.killed = true;
            }
        }
    }

    /// Signals each straggler of a run being stopped: every member found through proven links,
    /// other than the leader, that is no shared daemon, by its pid alone. Each gets one SIGTERM, and, when `stop`
    /// allows a SIGKILL, one SIGKILL once `stop.grace` has passed since that SIGTERM. Each send
    /// is checked right before it goes ([`RunWide::proven`]); a check that fails sends nothing,
    /// and that signal is not tried again. `say` hears one line for each try.
    pub(crate) fn stop(
        &mut self,
        sys: &mut dyn Sys,
        stop: Stop,
        now: Instant,
        say: &mut dyn FnMut(String),
    ) {
        if !stop.active {
            return;
        }
        let pids: Vec<i32> = self.members.keys().copied().collect();
        for pid in pids {
            let Some(member) = self.members.get(&pid).copied() else {
                continue;
            };
            if pid == self.leader || member.found != Found::Edge || member.shared || member.killed {
                continue;
            }
            let (signal, name) = match member.termed {
                None => (libc::SIGTERM, "SIGTERM"),
                Some(at)
                    if stop.kill && at.checked_add(stop.grace).is_some_and(|due| now >= due) =>
                {
                    (libc::SIGKILL, "SIGKILL")
                }
                Some(_) => continue,
            };
            if let Some(member) = self.members.get_mut(&pid) {
                if signal == libc::SIGTERM {
                    member.termed = Some(now);
                } else {
                    member.killed = true;
                }
            }
            let tried = self.proven(sys, pid, &member).and_then(|_| {
                sys.signal_straggler(pid, signal)
                    .map_err(|e| format!("the send failed with errno {e}"))
            });
            let line = match tried {
                Ok(()) => {
                    if signal == libc::SIGTERM {
                        self.terms += 1;
                    } else {
                        self.kills += 1;
                    }
                    format!(
                        "[heavy queue: the run's stop sent {name} to pid {pid}, a process of the \
                         run outside the leader's own signal]\n"
                    )
                }
                Err(why) => {
                    format!("[heavy queue: the run's stop sent no {name} to pid {pid}: {why}]\n")
                }
            };
            say(line);
        }
    }

    /// The proof a signal to member `pid` stands on, read now: it still shows the start time it
    /// joined with, belongs to this user, is no zombie, is neither pid 1 nor this process, is not
    /// in this process's group, and its program is no shared daemon. A member that joined between
    /// a fork and the exec of a shared daemon is known as one here, so it is marked shared and
    /// never signalled. The signal then goes to the pid alone, never its group: a group a member
    /// leads may hold processes no scan proved the run's, a shared daemon among them.
    fn proven(&mut self, sys: &mut dyn Sys, pid: i32, member: &Member) -> Result<RunProc, String> {
        if pid <= 1 || pid == self.own {
            return Err("it is pid 1 or this process".to_string());
        }
        let proc = match sys.run_proc(pid) {
            Ok(proc)
                if proc.start == member.start
                    && proc.uid == self.uid
                    && !proc.zombie
                    && proc.pgid != self.own_pgrp =>
            {
                proc
            }
            Ok(_) => {
                return Err(
                    "its start time, its user or its group changed, or it is a zombie".to_string(),
                );
            }
            Err(e) => return Err(format!("it cannot be read (errno {e})")),
        };
        if self.read_shared(sys, pid) {
            if let Some(member) = self.members.get_mut(&pid) {
                member.shared = true;
            }
            return Err("its program is a shared daemon that serves other runs too".to_string());
        }
        Ok(proc)
    }

    /// Takes the operator's attested asks ([`Self::asks`]): each process the token alone found
    /// that still shows the start it was shown with gets one SIGTERM, to its pid alone, once its
    /// readings hold right before the send: the same start, this user, no zombie, started at or
    /// after the leader, neither pid 1, this process nor in its group, no shared daemon, and its
    /// environment still holds this run's token. Never a SIGKILL. `say` hears one line for each
    /// ask.
    pub(crate) fn stop_asked(&mut self, sys: &mut dyn Sys, say: &mut dyn FnMut(String)) {
        let asked: Vec<PidAsk> =
            std::mem::take(&mut *self.asks.lock().unwrap_or_else(PoisonError::into_inner));
        for (pid, start) in asked {
            let tried = self.prove_asked(sys, pid, start).and_then(|()| {
                if let Some(member) = self.members.get_mut(&pid) {
                    member.termed = Some(Instant::now());
                }
                sys.signal_straggler(pid, libc::SIGTERM)
                    .map_err(|e| format!("the send failed with errno {e}"))
            });
            let line = match tried {
                Ok(()) => {
                    self.terms += 1;
                    format!(
                        "[heavy queue: an operator's attested stop sent SIGTERM to pid {pid}, a \
                         process of the run the token alone found; no SIGKILL follows]\n"
                    )
                }
                Err(why) => format!(
                    "[heavy queue: an operator's attested stop sent no SIGTERM to pid {pid}: \
                     {why}]\n"
                ),
            };
            say(line);
        }
    }

    /// Why ask `(pid, start)` may not be sent, or nothing when it may: see [`Self::stop_asked`].
    fn prove_asked(&mut self, sys: &mut dyn Sys, pid: i32, start: u64) -> Result<(), String> {
        let Some(member) = self.members.get(&pid).copied() else {
            return Err("it is no process of this run".to_string());
        };
        if member.found != Found::HoldOnly {
            return Err("it is a tracked process; a stop of the run signals it".to_string());
        }
        if member.start != start {
            return Err("its start time is not the one it was shown with".to_string());
        }
        if member.termed.is_some() {
            return Err("it already had its one SIGTERM".to_string());
        }
        let proc = self.proven(sys, pid, &member)?;
        if proc.start < self.since {
            return Err("it started before the run's leader".to_string());
        }
        match sys.has_env(pid, &self.entry) {
            Ok(true) => Ok(()),
            Ok(false) => Err("its environment no longer holds this run's token".to_string()),
            Err(e) => Err(format!("its environment cannot be read (errno {e})")),
        }
    }

    /// Every member but the leader, as a view shows it, from what the last scan read.
    pub(crate) fn kept(&self) -> Vec<Straggler> {
        self.members
            .iter()
            .filter(|(pid, _)| **pid != self.leader)
            .map(|(pid, member)| Straggler {
                pid: *pid,
                program: self.names.get(pid).cloned(),
                start_us: member.start,
                kind: match (member.shared, member.found) {
                    (true, _) => StragglerKind::Shared,
                    (false, Found::Edge) => StragglerKind::Tracked,
                    (false, Found::HoldOnly) => StragglerKind::TokenOnly,
                },
            })
            .collect()
    }

    /// Reads `pid`'s program name again and keeps it; whether it is a known shared daemon. A
    /// program that cannot be read is not one, so it holds the slot.
    fn read_shared(&mut self, sys: &mut dyn Sys, pid: i32) -> bool {
        match sys.program_name(pid) {
            Ok(name) => {
                let shared = SHARED_DAEMONS.contains(&name.as_str());
                self.names.insert(pid, name);
                shared
            }
            Err(_) => {
                self.names.remove(&pid);
                false
            }
        }
    }

    /// Member `pid` left: its pid may be another process's from now on.
    fn leave(&mut self, pid: i32) {
        self.members.remove(&pid);
        self.names.remove(&pid);
    }

    /// The pids of the tracked set, for a test.
    #[cfg(test)]
    pub(super) fn tracked(&self) -> Vec<i32> {
        self.members.keys().copied().collect()
    }
}

/// One listing read whole through `read`, from a buffer of `start` pids that grows four times
/// while it comes back full. An error is the errno.
fn whole(
    mut read: impl FnMut(usize) -> Result<Vec<i32>, i32>,
    start: usize,
) -> Result<Vec<i32>, i32> {
    let mut capacity = start;
    for _ in 0..=LIST_RETRIES {
        let pids = read(capacity)?;
        if pids.len() < capacity {
            return Ok(pids);
        }
        capacity = capacity.saturating_mul(4);
    }
    Err(libc::ENOBUFS)
}

/// A new token: 16 random bytes from the kernel's generator, in hex.
pub(super) fn new_token() -> String {
    let mut bytes = [0u8; 16];
    // SAFETY: the buffer is live, writable and exactly its length long.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    bytes.iter().fold(String::with_capacity(32), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// The real process table's listing of the children of `ppid`, into a buffer of `capacity` pids.
pub(crate) fn child_pids(ppid: i32, capacity: usize) -> Result<Vec<i32>, i32> {
    let ppid = u32::try_from(ppid).map_err(|_| libc::ESRCH)?;
    list_pids(PROC_PPID_ONLY, ppid, capacity)
}

/// The real process table's listing of the processes of effective user `uid`.
pub(crate) fn uid_pids(uid: u32, capacity: usize) -> Result<Vec<i32>, i32> {
    list_pids(PROC_UID_ONLY, uid, capacity)
}

/// `proc_listpids(kind, info)` into a buffer of `capacity` pids: the pids it wrote. As many as
/// `capacity` may mean the buffer cut the list short.
fn list_pids(kind: u32, info: u32, capacity: usize) -> Result<Vec<i32>, i32> {
    let size = std::mem::size_of::<libc::pid_t>();
    let mut buf: Vec<libc::pid_t> = vec![0; capacity];
    let bytes = capacity
        .checked_mul(size)
        .and_then(|b| libc::c_int::try_from(b).ok())
        .ok_or(libc::EINVAL)?;
    // SAFETY: errno is this thread's own; cleared, it lets a 0 return tell a failed read.
    unsafe { *libc::__error() = 0 };
    // SAFETY: the buffer is live, writable and exactly `bytes` long. This call answers in bytes.
    let wrote = unsafe { libc::proc_listpids(kind, info, buf.as_mut_ptr().cast(), bytes) };
    if wrote < 0 {
        return Err(errno());
    }
    if wrote == 0 {
        let e = errno();
        if e != 0 {
            return Err(e);
        }
    }
    let count = usize::try_from(wrote).map_err(|_| libc::EIO)? / size;
    if count > capacity {
        return Err(libc::EIO);
    }
    buf.truncate(count);
    buf.retain(|pid| *pid > 0);
    Ok(buf)
}

/// The real process table's reading of `pid`, a zombie too.
pub(crate) fn run_proc(pid: i32) -> Result<RunProc, i32> {
    let size =
        libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).map_err(|_| libc::EIO)?;
    // SAFETY: an all-zero proc_bsdinfo is a valid value of a C struct of integers and byte
    // arrays; proc_pidinfo fills at most `size` bytes.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: errno is this thread's own; cleared, a failed call cannot carry a stale value.
    unsafe { *libc::__error() = 0 };
    // SAFETY: the buffer is live, writable and exactly `size` bytes long. The argument 1 asks the
    // kernel to answer for a zombie too, so a zombie reads as one and not as gone.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 1, (&raw mut info).cast(), size) };
    if got != size {
        let e = errno();
        return Err(if got <= 0 && e != 0 { e } else { libc::EIO });
    }
    Ok(RunProc {
        ppid: i32::try_from(info.pbi_ppid).map_err(|_| libc::EIO)?,
        pgid: i32::try_from(info.pbi_pgid).map_err(|_| libc::EIO)?,
        uid: info.pbi_uid,
        start: info
            .pbi_start_tvsec
            .saturating_mul(1_000_000)
            .saturating_add(info.pbi_start_tvusec),
        zombie: info.pbi_status == SZOMB,
    })
}

/// Whether the environment of `pid` holds `entry` (`KEY=value`) exactly, read through
/// `sysctl(KERN_PROCARGS2)` into a buffer of its own.
#[cfg(test)]
pub(crate) fn has_env(pid: i32, entry: &str) -> Result<bool, i32> {
    has_env_into(pid, entry, &mut Vec::new())
}

/// `has_env` into `buf`, which the caller keeps for its next read: a sweep reads many
/// processes, each up to the kernel's argument maximum.
pub(crate) fn has_env_into(pid: i32, entry: &str, buf: &mut Vec<u8>) -> Result<bool, i32> {
    let mut argmax: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: a two-word name and a live int-sized result slot with its length.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut argmax).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return Err(errno());
    }
    // Kept at its full size, so a read after the first neither allocates nor clears it.
    buf.resize(usize::try_from(argmax).map_err(|_| libc::EIO)?, 0);
    let mut len = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: a three-word name and a live buffer whose length `len` gives.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return Err(errno());
    }
    let read = buf.get(..len).ok_or(libc::EIO)?;
    env_holds(read, entry.as_bytes()).ok_or(libc::EIO)
}

/// Whether the environment in `args`, a `KERN_PROCARGS2` reading, holds `entry` exactly: the
/// reading is the argument count, the executable path, its padding, the arguments and then the
/// environment, each string ended by a zero byte, the environment by an empty string. `None` for
/// a reading of another shape.
pub(super) fn env_holds(args: &[u8], entry: &[u8]) -> Option<bool> {
    let count = args.get(..4)?;
    let argc = usize::try_from(i32::from_ne_bytes(count.try_into().ok()?)).ok()?;
    let mut at = 4;
    // The executable path, then its padding.
    at += args.get(at..)?.iter().position(|b| *b == 0)?;
    while args.get(at) == Some(&0) {
        at += 1;
    }
    for _ in 0..argc {
        at += args.get(at..)?.iter().position(|b| *b == 0)? + 1;
    }
    Some(
        args.get(at..)?
            .split(|b| *b == 0)
            .take_while(|s| !s.is_empty())
            .any(|s| s == entry),
    )
}

/// The file name of `pid`'s program, through `proc_pidpath`.
pub(crate) fn program_name(pid: i32) -> Result<String, i32> {
    let mut buf = vec![0u8; PATH_MAX];
    let size = u32::try_from(buf.len()).map_err(|_| libc::EIO)?;
    // SAFETY: the buffer is live, writable and exactly `size` bytes long.
    let wrote = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), size) };
    if wrote <= 0 {
        return Err(errno());
    }
    buf.truncate(usize::try_from(wrote).map_err(|_| libc::EIO)?);
    let path = String::from_utf8_lossy(&buf).into_owned();
    Ok(Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// `kill(pid, signal)`, to that one process.
pub(crate) fn signal_straggler(pid: i32, signal: i32) -> Result<(), i32> {
    // SAFETY: kill takes a pid and a signal and no pointers; the caller proved, right before,
    // that the process is the run's own and not this one.
    let sent = unsafe { libc::kill(pid, signal) };
    if sent == 0 { Ok(()) } else { Err(errno()) }
}

fn errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

#[cfg(test)]
pub(super) mod tests {
    //! The whole-run scan over a stand-in process table: what joins, what holds, what a stop
    //! signals, and what it never signals.

    use std::collections::BTreeSet;

    use super::*;
    use crate::heavy_queue::fixture_runner::{Decision, Event, ProcInfo, Wait};

    pub(in crate::heavy_queue::command_runner) const UID: u32 = 501;
    pub(in crate::heavy_queue::command_runner) const OWN: i32 = 100;
    pub(in crate::heavy_queue::command_runner) const LEADER: i32 = 1000;
    const TOKEN: &str = "t0";

    /// A stand-in process table: its processes, which carry the token, the program names, the
    /// reads that fail, how many more reads each pid survives, and every signal asked of it,
    /// none of which it sends.
    #[derive(Default)]
    pub(in crate::heavy_queue::command_runner) struct Table {
        pub(in crate::heavy_queue::command_runner) procs: BTreeMap<i32, RunProc>,
        /// Events to deliver in order. Exit reparents the leader's children.
        pub(in crate::heavy_queue::command_runner) events: std::collections::VecDeque<Event>,
        /// Closes the fake output on the next group listing, independently of notifications.
        pub(in crate::heavy_queue::command_runner) eof_on_listing:
            Option<std::sync::mpsc::Sender<std::io::Result<()>>>,
        tokens: BTreeSet<i32>,
        names: BTreeMap<i32, String>,
        fail_children: bool,
        fail_users: bool,
        /// Each pid here is gone once it has been read this many more times.
        pub(in crate::heavy_queue::command_runner) reads_left: BTreeMap<i32, u32>,
        /// After its children are listed, this pid reads as this other process.
        reused_after_listing: Option<(i32, RunProc)>,
        pub(in crate::heavy_queue::command_runner) sent: Vec<(i32, i32)>,
        /// When this pid is read, it forks this child and is gone: a fork and an exit between a
        /// listing and the read.
        forks_on_read: Option<(i32, i32, RunProc)>,
        /// Each listing of the user's processes finds one more process of this user, with no token.
        new_each_listing: bool,
        /// Each listing of the user's processes finds one more child of this process, with no
        /// token: a busy table whose live processes start children all the time.
        new_child_each_listing: Option<i32>,
        /// Listings of children or of the user's processes asked of it.
        pub(in crate::heavy_queue::command_runner) listings: usize,
        pub(in crate::heavy_queue::command_runner) decision: Decision,
    }

    /// A live process of this user.
    pub(in crate::heavy_queue::command_runner) fn proc(
        ppid: i32,
        pgid: i32,
        start: u64,
    ) -> RunProc {
        RunProc {
            ppid,
            pgid,
            uid: UID,
            start,
            zombie: false,
        }
    }

    impl Sys for Table {
        fn own_pid(&self) -> i32 {
            OWN
        }

        fn decision(&self) -> &Decision {
            &self.decision
        }

        fn watch_exit(&mut self, _pid: i32) -> Result<(), i32> {
            Ok(())
        }

        fn next_event(&mut self, _timeout: Option<Duration>) -> Result<Option<Event>, i32> {
            let event = self.events.pop_front();
            if matches!(event, Some(Event::Exit)) {
                self.procs.remove(&LEADER);
                for child in self.procs.values_mut().filter(|p| p.ppid == LEADER) {
                    child.ppid = 1;
                }
            }
            Ok(event)
        }

        fn reap(&mut self, _pid: i32) -> Result<Wait, i32> {
            Ok(Wait::Exited(0))
        }

        fn proc_info(&mut self, _pid: i32) -> Result<ProcInfo, i32> {
            Err(libc::ESRCH)
        }

        fn group_pids(&mut self, pgid: i32, _capacity: usize) -> Result<Vec<i32>, i32> {
            if let Some(end) = self.eof_on_listing.take() {
                end.send(Ok(())).unwrap();
            }
            Ok(self
                .procs
                .iter()
                .filter(|(_, proc)| proc.pgid == pgid)
                .map(|(pid, _)| *pid)
                .collect())
        }

        fn children_kept(&mut self) -> Result<bool, i32> {
            Ok(true)
        }

        fn terminate(&mut self, _pid: i32) -> Result<(), i32> {
            panic!("a whole-run stop never signals through terminate");
        }

        fn child_pids(&mut self, ppid: i32, _capacity: usize) -> Result<Vec<i32>, i32> {
            self.listings += 1;
            if self.fail_children {
                return Err(libc::EIO);
            }
            let kids = self
                .procs
                .iter()
                .filter(|(_, proc)| proc.ppid == ppid)
                .map(|(pid, _)| *pid)
                .collect();
            if let Some((pid, now)) = self.reused_after_listing
                && pid == ppid
            {
                self.procs.insert(pid, now);
                self.reused_after_listing = None;
            }
            Ok(kids)
        }

        fn uid_pids(&mut self, uid: u32, _capacity: usize) -> Result<Vec<i32>, i32> {
            self.listings += 1;
            if self.fail_users {
                return Err(libc::EIO);
            }
            if self.new_each_listing {
                let pid = 5000 + i32::try_from(self.listings).unwrap();
                self.procs.insert(pid, proc(1, pid, 50));
            }
            if let Some(parent) = self.new_child_each_listing {
                let pid = 6000 + i32::try_from(self.listings).unwrap();
                self.procs.insert(pid, proc(parent, parent, 60));
            }
            Ok(self
                .procs
                .iter()
                .filter(|(_, proc)| proc.uid == uid)
                .map(|(pid, _)| *pid)
                .collect())
        }

        fn run_proc(&mut self, pid: i32) -> Result<RunProc, i32> {
            if let Some((parent, kid, born)) = self.forks_on_read
                && parent == pid
            {
                self.forks_on_read = None;
                self.procs.remove(&parent);
                self.procs.insert(kid, born);
            }
            if let Some(left) = self.reads_left.get_mut(&pid) {
                if *left == 0 {
                    self.procs.remove(&pid);
                } else {
                    *left -= 1;
                }
            }
            self.procs.get(&pid).copied().ok_or(libc::ESRCH)
        }

        fn has_env(&mut self, pid: i32, entry: &str) -> Result<bool, i32> {
            Ok(self.tokens.contains(&pid) && entry == format!("{RUN_TOKEN_ENV}={TOKEN}"))
        }

        fn program_name(&mut self, pid: i32) -> Result<String, i32> {
            self.names.get(&pid).cloned().ok_or(libc::ESRCH)
        }

        fn signal_straggler(&mut self, pid: i32, signal: i32) -> Result<(), i32> {
            self.sent.push((pid, signal));
            Ok(())
        }
    }

    /// The table with the run's leader alone, and the run that tracks it.
    pub(in crate::heavy_queue::command_runner) fn leader_alone() -> (Table, RunWide) {
        let mut table = Table::default();
        table.procs.insert(LEADER, proc(OWN, LEADER, 10));
        let run = RunWide::new(LEADER, 10, LEADER, UID, (OWN, OWN), TOKEN)
            .with_token_every(Duration::ZERO);
        (table, run)
    }

    /// A stop that is on, with a SIGKILL allowed at once after each SIGTERM.
    const KILL_NOW: Stop = Stop {
        active: true,
        kill: true,
        grace: Duration::ZERO,
    };

    fn stop_twice(table: &mut Table, run: &mut RunWide, stop: Stop) {
        for _ in 0..2 {
            run.stop(table, stop, Instant::now(), &mut |_| {});
        }
    }

    #[test]
    fn a_child_that_leaves_its_session_and_loses_its_parent_holds_the_run_until_it_ends() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        assert_eq!(run.scan(&mut table, false), Look::Live(vec![LEADER, 1001]));
        // The leader exits and launchd takes its child.
        table.procs.remove(&LEADER);
        table.procs.insert(1001, proc(1, 1001, 11));
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![1001])
        );
        table.procs.remove(&1001);
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
    }

    #[test]
    fn a_zombie_counts_as_gone() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.procs.get_mut(&1001).unwrap().zombie = true;
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
    }

    #[test]
    fn a_reused_pid_with_another_start_time_is_neither_counted_nor_signalled() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        // Pid 1001 ended and a stranger has it now.
        table.procs.insert(1001, proc(1, 1001, 99));
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert!(table.sent.is_empty(), "{:?}", table.sent);
    }

    #[test]
    fn a_child_of_a_stranger_that_took_a_tracked_pid_never_joins() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        // Pid 1001 ended and went to a stranger, whose child names it as its parent.
        table.procs.insert(1001, proc(1, 1001, 50));
        table.procs.insert(1002, proc(1001, 1001, 51));
        assert_eq!(run.scan(&mut table, false), Look::Live(vec![LEADER]));
        assert_eq!(run.tracked(), vec![LEADER]);
    }

    #[test]
    fn a_child_read_while_its_parents_pid_was_reused_holds_the_run_and_is_never_signalled() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.insert(1002, proc(1001, 1002, 12));
        // Between the listing of 1001's children and its read again, its pid went to another.
        table.reused_after_listing = Some((1001, proc(1, 1001, 60)));
        let look = run.scan(&mut table, false);
        assert!(
            matches!(&look, Look::Live(pids) if pids.contains(&1002)),
            "{look:?}"
        );
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert!(
            table.sent.iter().all(|(pid, ..)| *pid != 1002),
            "{:?}",
            table.sent
        );
    }

    #[test]
    fn a_failed_read_holds_the_run_and_never_releases_it() {
        let (mut table, mut run) = leader_alone();
        table.fail_children = true;
        assert!(matches!(run.scan(&mut table, false), Look::Unread(_)));
        table.procs.remove(&LEADER);
        table.fail_children = false;
        table.fail_users = true;
        for _ in 0..3 {
            let look = run.look(&mut table, true, Instant::now());
            assert!(matches!(look, Look::Unread(_)), "{look:?}");
        }
        table.fail_users = false;
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
    }

    #[test]
    fn a_process_found_only_by_the_token_holds_the_run_and_gets_no_signal_nor_does_its_child() {
        let (mut table, mut run) = leader_alone();
        table.procs.remove(&LEADER);
        // An orphan that escaped every scan, and an older process of this user with the token.
        table.procs.insert(2000, proc(1, 2000, 20));
        table.procs.insert(3000, proc(1, 3000, 5));
        table.tokens.extend([2000, 3000]);
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![2000])
        );
        table.procs.insert(2001, proc(2000, 2000, 21));
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![2000, 2001])
        );
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert!(table.sent.is_empty(), "{:?}", table.sent);
        table.procs.remove(&2000);
        table.procs.remove(&2001);
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
    }

    #[test]
    fn the_token_is_swept_only_once_the_group_and_the_tracked_set_read_empty() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(2000, proc(1, 2000, 20));
        table.tokens.insert(2000);
        let before = table.listings;
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![LEADER])
        );
        table.procs.remove(&LEADER);
        assert_eq!(run.look(&mut table, false, Instant::now()), Look::Empty);
        assert_eq!(
            table.listings,
            before + 1,
            "one listing of the leader's children"
        );
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![2000])
        );
    }

    #[test]
    fn a_straggler_gets_one_sigterm_then_one_sigkill_after_the_grace_and_nothing_more() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        table.procs.insert(1002, proc(1001, 1001, 12));
        run.scan(&mut table, false);
        let off = Stop {
            active: false,
            ..KILL_NOW
        };
        run.stop(&mut table, off, Instant::now(), &mut |_| {});
        assert!(table.sent.is_empty(), "no stop, no signal");
        let later = Stop {
            grace: Duration::from_secs(3600),
            ..KILL_NOW
        };
        stop_twice(&mut table, &mut run, later);
        assert_eq!(
            table.sent,
            [(1001, libc::SIGTERM), (1002, libc::SIGTERM)],
            "one SIGTERM each, by its pid"
        );
        let mut lines = Vec::new();
        for _ in 0..3 {
            run.stop(&mut table, KILL_NOW, Instant::now(), &mut |line| {
                lines.push(line)
            });
        }
        assert_eq!(
            table.sent[2..],
            [(1001, libc::SIGKILL), (1002, libc::SIGKILL)]
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!((run.terms, run.kills), (2, 2));
    }

    #[test]
    fn a_stop_that_may_not_kill_sends_only_the_sigterm() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        let term_only = Stop {
            kill: false,
            ..KILL_NOW
        };
        for _ in 0..3 {
            run.stop(&mut table, term_only, Instant::now(), &mut |_| {});
        }
        assert_eq!(table.sent, [(1001, libc::SIGTERM)]);
    }

    #[test]
    fn a_straggler_whose_start_time_changed_before_the_kill_gets_no_signal() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        let later = Stop {
            grace: Duration::from_secs(3600),
            ..KILL_NOW
        };
        run.stop(&mut table, later, Instant::now(), &mut |_| {});
        assert_eq!(table.sent, [(1001, libc::SIGTERM)]);
        table.procs.insert(1001, proc(1, 1001, 77));
        let mut lines = Vec::new();
        run.stop(&mut table, KILL_NOW, Instant::now(), &mut |line| {
            lines.push(line)
        });
        assert_eq!(table.sent.len(), 1, "{:?}", table.sent);
        assert!(
            lines[0].contains("sent no SIGKILL to pid 1001"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_member_of_another_user_this_process_or_our_group_is_never_signalled() {
        let (mut table, mut run) = leader_alone();
        let mut other_user = proc(LEADER, 1001, 11);
        other_user.uid = UID + 1;
        table.procs.insert(1001, other_user);
        table.procs.insert(1002, proc(LEADER, OWN, 12));
        assert_eq!(
            run.scan(&mut table, false),
            Look::Live(vec![LEADER, 1001, 1002])
        );
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert!(table.sent.is_empty(), "{:?}", table.sent);
    }

    #[test]
    fn members_the_leaders_group_signal_reached_get_no_signal_of_their_own_but_a_later_one_does() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, LEADER, 11));
        run.scan(&mut table, false);
        let termed = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        // 1002 is first read after the group's SIGTERM and before its SIGKILL; 1003 after both.
        table.procs.insert(1002, proc(LEADER, LEADER, 12));
        run.scan(&mut table, false);
        let killed = Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        table.procs.insert(1003, proc(LEADER, LEADER, 13));
        run.scan(&mut table, false);
        run.group_signalled(Some(termed), None);
        let later = Stop {
            grace: Duration::from_secs(3600),
            ..KILL_NOW
        };
        run.stop(&mut table, later, Instant::now(), &mut |_| {});
        assert_eq!(
            table.sent,
            [(1002, libc::SIGTERM), (1003, libc::SIGTERM)],
            "1001 had the group's SIGTERM"
        );
        run.group_signalled(Some(termed), Some(killed));
        run.stop(&mut table, KILL_NOW, Instant::now(), &mut |_| {});
        assert_eq!(
            table.sent[2..],
            [(1003, libc::SIGKILL)],
            "1001 and 1002 had the group's SIGKILL"
        );
    }

    #[test]
    fn a_member_that_left_the_group_before_its_signal_gets_its_own() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, LEADER, 11));
        run.scan(&mut table, false);
        // It calls setsid, then the group gets its SIGTERM; the scan after the send reads it.
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        let termed = Instant::now();
        run.scan(&mut table, false);
        run.group_signalled(Some(termed), None);
        run.stop(&mut table, KILL_NOW, Instant::now(), &mut |_| {});
        assert_eq!(table.sent[..1], [(1001, libc::SIGTERM)]);
    }

    #[test]
    fn a_shared_daemon_in_the_group_a_member_leads_gets_no_signal() {
        let (mut table, mut run) = leader_alone();
        // 1001 leads its own group, and 1002, a shared daemon outside the run's tracked links,
        // sits in that group.
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        table.procs.insert(1002, proc(1, 1001, 12));
        table.names.insert(1002, "sccache".into());
        run.scan(&mut table, false);
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert_eq!(table.sent, [(1001, libc::SIGTERM), (1001, libc::SIGKILL)]);
    }

    #[test]
    fn a_process_that_forks_and_exits_while_a_sweep_reads_leaves_its_child_found() {
        let (mut table, mut run) = leader_alone();
        table.procs.remove(&LEADER);
        // 2000 is in the first listing; it forks 2001, which carries the token, and exits before
        // it is read.
        table.procs.insert(2000, proc(1, 2000, 20));
        table.tokens.extend([2000, 2001]);
        table.forks_on_read = Some((2000, 2001, proc(1, 2001, 21)));
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![2001])
        );
        table.procs.remove(&2001);
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
    }

    #[test]
    fn a_sweep_whose_listings_keep_changing_holds_until_they_stop() {
        let (mut table, mut run) = leader_alone();
        table.procs.remove(&LEADER);
        table.new_each_listing = true;
        let look = run.look(&mut table, true, Instant::now());
        assert!(
            matches!(&look, Look::Unread(why) if why.contains("still changed")),
            "{look:?}"
        );
        table.new_each_listing = false;
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
    }

    #[test]
    fn a_sweep_over_a_busy_table_whose_live_processes_start_children_still_ends() {
        let (mut table, mut run) = leader_alone();
        table.procs.remove(&LEADER);
        // A process of this user, older than the run, whose children come and go all the time.
        table.procs.insert(1500, proc(1, 1500, 5));
        table.new_child_each_listing = Some(1500);
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
        assert!(table.listings <= 3, "{} listings", table.listings);
    }

    #[test]
    fn a_look_takes_no_sweep_while_something_else_keeps_the_slot_and_sweeps_once_it_lets_go() {
        let (mut table, mut run) = leader_alone();
        table.procs.remove(&LEADER);
        table.procs.insert(2000, proc(1, 2000, 20));
        table.tokens.insert(2000);
        let before = table.listings;
        let now = Instant::now();
        for _ in 0..3 {
            assert_eq!(run.look(&mut table, false, now), Look::Empty);
        }
        assert_eq!(table.listings, before, "no sweep while the output is held");
        assert_eq!(run.look(&mut table, true, now), Look::Live(vec![2000]));
    }

    #[test]
    fn while_the_output_is_held_a_sweep_for_the_view_comes_only_each_view_every() {
        let (mut table, run) = leader_alone();
        let mut run = run.with_view_every(Duration::from_secs(5));
        table.procs.remove(&LEADER);
        let now = Instant::now();
        let at = |secs: u64| now + Duration::from_secs(secs);
        let before = table.listings;
        assert_eq!(run.look(&mut table, false, at(0)), Look::Empty);
        assert_eq!(run.look(&mut table, false, at(4)), Look::Empty);
        assert_eq!(table.listings, before, "none before view_every");
        // A process with the token that holds the output, out of the group, shows up.
        table.procs.insert(2000, proc(1, 2000, 20));
        table.tokens.insert(2000);
        assert_eq!(run.look(&mut table, false, at(5)), Look::Live(vec![2000]));
        assert!(table.listings > before, "the view's sweep came");
        assert_eq!(run.kept().len(), 1, "the view names it");
        table.procs.remove(&2000);
        assert_eq!(run.look(&mut table, false, at(6)), Look::Empty);
        let after = table.listings;
        assert_eq!(run.look(&mut table, false, at(9)), Look::Empty);
        assert_eq!(
            table.listings, after,
            "the next only view_every after the last"
        );
        run.look(&mut table, false, at(11));
        assert!(table.listings > after);
    }

    #[test]
    fn a_member_whose_program_became_a_shared_daemon_since_it_joined_gets_no_signal() {
        let (mut table, mut run) = leader_alone();
        // It joins between its fork and its exec, when its program reads as nothing known.
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        assert_eq!(run.scan(&mut table, false), Look::Live(vec![LEADER, 1001]));
        table.names.insert(1001, "sccache".into());
        let mut lines = Vec::new();
        for _ in 0..2 {
            run.stop(&mut table, KILL_NOW, Instant::now(), &mut |line| {
                lines.push(line)
            });
        }
        assert!(table.sent.is_empty(), "{:?}", table.sent);
        assert!(lines[0].contains("shared daemon"), "{lines:?}");
        assert_eq!(run.scan(&mut table, false), Look::Live(vec![LEADER]));
    }

    #[test]
    fn kept_names_each_process_how_it_was_found_and_a_shared_daemon_apart() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        table.names.insert(1001, "node".into());
        table.procs.insert(1002, proc(LEADER, 1002, 12));
        table.names.insert(1002, "sccache".into());
        run.scan(&mut table, false);
        let kinds = |run: &RunWide| -> Vec<(i32, Option<String>, StragglerKind)> {
            run.kept()
                .into_iter()
                .map(|s| (s.pid, s.program, s.kind))
                .collect()
        };
        assert_eq!(
            kinds(&run),
            [
                (1001, Some("node".into()), StragglerKind::Tracked),
                (1002, Some("sccache".into()), StragglerKind::Shared),
            ]
        );
        table.procs.remove(&LEADER);
        table.procs.remove(&1001);
        table.procs.insert(2000, proc(1, 2000, 20));
        table.tokens.insert(2000);
        table.names.insert(2000, "node".into());
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![2000])
        );
        assert_eq!(
            kinds(&run),
            [
                (1002, Some("sccache".into()), StragglerKind::Shared),
                (2000, Some("node".into()), StragglerKind::TokenOnly),
            ]
        );
        assert_eq!(run.kept()[1].start_us, 20);
    }

    #[test]
    fn the_view_names_each_process_to_its_own_lane_and_counts_only_to_others() {
        let now = 10_000;
        let view = Settling {
            reaped_at: now - 90,
            stragglers: vec![
                Straggler {
                    pid: 7,
                    program: Some("node".into()),
                    start_us: (now - 7_200) * 1_000_000,
                    kind: StragglerKind::Tracked,
                },
                Straggler {
                    pid: 8,
                    program: None,
                    start_us: (now - 30) * 1_000_000,
                    kind: StragglerKind::Shared,
                },
            ],
            group_empty: Some(false),
            output_open: true,
            unread: Some("pid 9 cannot be read (errno 1)".into()),
        };
        assert_eq!(view.holding(), 1);
        assert_eq!(
            view.text(now, true),
            "main program ended 90s ago; 1 process of the run still lives: 7 node 2h (tracked), \
             8 ? 30s (shared, left alone); its process group still lists members; a process \
             still holds its output open; its processes cannot all be read (pid 9 cannot be read \
             (errno 1))"
        );
        let counts = view.text(now, false);
        assert!(
            counts.starts_with("main program ended 90s ago; 1 process of the run still lives;")
        );
        assert!(!counts.contains("node"), "{counts}");
        assert_eq!(age_text(119), "119s");
        assert_eq!(age_text(120), "2m");
        assert_eq!(age_text(7_199), "119m");
        assert_eq!(age_text(7_200), "2h");
    }

    #[test]
    fn an_attested_ask_sends_a_token_only_process_one_sigterm_after_its_checks_and_never_a_sigkill()
    {
        let (mut table, mut run) = leader_alone();
        table.procs.remove(&LEADER);
        table.procs.insert(2000, proc(1, 2000, 20));
        table.procs.insert(3000, proc(1, 3000, 30));
        table.tokens.extend([2000, 3000]);
        assert_eq!(
            run.look(&mut table, true, Instant::now()),
            Look::Live(vec![2000, 3000])
        );
        let mut lines = Vec::new();
        let mut ask = |run: &mut RunWide, table: &mut Table, pid: i32, start: u64| {
            run.asks.lock().unwrap().push((pid, start));
            run.stop_asked(table, &mut |line| lines.push(line));
        };
        // Shown with another start, or no process of the run: nothing is sent.
        ask(&mut run, &mut table, 2000, 21);
        ask(&mut run, &mut table, 4000, 40);
        // Its token went from its environment.
        table.tokens.remove(&3000);
        ask(&mut run, &mut table, 3000, 30);
        assert!(table.sent.is_empty(), "{:?}", table.sent);
        ask(&mut run, &mut table, 2000, 20);
        assert_eq!(table.sent, [(2000, libc::SIGTERM)]);
        ask(&mut run, &mut table, 2000, 20);
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert_eq!(
            table.sent,
            [(2000, libc::SIGTERM)],
            "one SIGTERM, never a SIGKILL"
        );
        assert!(
            lines[0].contains("not the one it was shown with"),
            "{lines:?}"
        );
        assert!(lines[1].contains("no process of this run"), "{lines:?}");
        assert!(
            lines[2].contains("no longer holds this run's token"),
            "{lines:?}"
        );
        assert!(lines[3].contains("sent SIGTERM to pid 2000"), "{lines:?}");
        assert!(
            lines[4].contains("already had its one SIGTERM"),
            "{lines:?}"
        );
    }

    #[test]
    fn an_attested_ask_never_reaches_a_tracked_process_or_one_older_than_the_leader() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        run.asks.lock().unwrap().push((1001, 11));
        let mut lines = Vec::new();
        run.stop_asked(&mut table, &mut |line| lines.push(line));
        assert!(table.sent.is_empty(), "{:?}", table.sent);
        assert!(lines[0].contains("tracked process"), "{lines:?}");
        // A process the scan could not tie to the leader by a proven link, started before it.
        let mut early = proc(LEADER, 1002, 5);
        early.ppid = LEADER;
        table.procs.insert(1002, early);
        table.tokens.insert(1002);
        run.scan(&mut table, false);
        run.asks.lock().unwrap().push((1002, 5));
        run.stop_asked(&mut table, &mut |line| lines.push(line));
        assert!(table.sent.is_empty(), "{:?}", table.sent);
        assert!(
            lines[1].contains("started before the run's leader"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_shared_daemon_neither_holds_the_run_nor_is_signalled_nor_are_its_children_tracked() {
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        table.names.insert(1001, "sccache".into());
        table.procs.insert(1002, proc(1001, 1001, 12));
        assert_eq!(run.scan(&mut table, false), Look::Live(vec![LEADER]));
        table.procs.remove(&LEADER);
        table.procs.insert(1001, proc(1, 1001, 11));
        assert_eq!(run.look(&mut table, true, Instant::now()), Look::Empty);
        stop_twice(&mut table, &mut run, KILL_NOW);
        assert!(table.sent.is_empty(), "{:?}", table.sent);
    }

    #[test]
    fn the_environment_is_read_past_the_path_its_padding_and_every_argument() {
        let mut args = 2i32.to_ne_bytes().to_vec();
        args.extend_from_slice(b"/bin/node\0\0\0\0node\0HEAVY_RUN_TOKEN=t0\0A=1\0");
        args.extend_from_slice(b"HEAVY_RUN_TOKEN=t0\0\0ptr_munge=\0");
        assert_eq!(env_holds(&args, b"HEAVY_RUN_TOKEN=t0"), Some(true));
        let mut only_in_args = 2i32.to_ne_bytes().to_vec();
        only_in_args.extend_from_slice(b"/bin/node\0\0node\0HEAVY_RUN_TOKEN=t0\0A=1\0\0");
        assert_eq!(env_holds(&only_in_args, b"HEAVY_RUN_TOKEN=t0"), Some(false));
        assert_eq!(env_holds(&args, b"HEAVY_RUN_TOKEN=t"), Some(false));
        assert_eq!(env_holds(&[1, 0], b"A=1"), None);
    }

    #[test]
    fn a_new_token_is_32_hex_digits_and_another_each_time() {
        let (one, two) = (new_token(), new_token());
        assert_eq!(one.len(), 32);
        assert!(one.bytes().all(|b| b.is_ascii_hexdigit()), "{one}");
        assert_ne!(one, two);
    }

    #[test]
    fn the_real_table_reads_this_process_its_children_and_its_environment() {
        // SAFETY: getpid, getppid and geteuid take no arguments.
        let (own, parent, uid) = unsafe { (libc::getpid(), libc::getppid(), libc::geteuid()) };
        let me = run_proc(own).unwrap();
        assert_eq!((me.ppid, me.uid, me.zombie), (parent, uid, false));
        let kids = whole(|capacity| child_pids(parent, capacity), CHILDREN_START).unwrap();
        assert!(kids.contains(&own), "{kids:?}");
        let mine = whole(|capacity| uid_pids(uid, capacity), USER_START).unwrap();
        assert!(mine.contains(&own), "{} pids", mine.len());
        assert_eq!(has_env(own, "HEAVY_RUN_TOKEN=no-such-value"), Ok(false));
        assert!(!program_name(own).unwrap().is_empty());
        assert_eq!(run_proc(0x3fff_fff0), Err(libc::ESRCH));
    }
}
