//! Every terminal the session service opens, heard as it opens, so the app
//! gives it a tab whoever opened it: a board launch, the CLI or another
//! program. Nothing runs in a terminal the person cannot see.

use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::Listed;

/// The service's news of sessions as they become attachable, on one
/// connection at a time.
pub(super) trait Feed {
    /// Starts a new connection that hears of every session that becomes
    /// attachable from now on, in place of any before it.
    fn watch(&mut self) -> Result<(), String>;
    /// Every session the service holds now.
    fn list(&mut self) -> Result<Vec<Listed>, String>;
    /// The names of the sessions a person closed. The service lists a closed
    /// session until its shell is gone.
    fn closed(&mut self) -> Result<Vec<String>, String>;
    /// The next session announced on the connection, waiting at most
    /// `within`; `None` when none came. An error ends the connection.
    fn next(&mut self, within: Duration) -> Result<Option<Listed>, String>;
}

/// The time [`follow`] reads and waits on.
pub(super) trait Clock {
    fn now(&self) -> Instant;
    fn sleep(&mut self, wait: Duration);
}

/// The clock of this computer.
pub(super) struct Wall;

impl Clock for Wall {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&mut self, wait: Duration) {
        thread::sleep(wait);
    }
}

/// How [`follow`] waits.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pace {
    /// The longest one wait for news, between two looks at whether to stop.
    pub listen: Duration,
    /// The wait before a new connection after one that worked ended. Each
    /// connection after that which fails, or ends having worked too little,
    /// doubles it, up to `longest_retry`.
    pub first_retry: Duration,
    pub longest_retry: Duration,
    /// How long a connection that brought no news must stand to count as
    /// one that worked.
    pub lasted: Duration,
}

/// Follows `feed` until `stop` says so. After each new connection it lists
/// the service, so a session opened while no connection stood is never
/// missed, then hears each session as it opens. Each session of `project`
/// with a name this app gives, that `held` does not hold and no person
/// closed, goes to `take`.
pub(super) fn follow(
    feed: &mut impl Feed,
    clock: &mut impl Clock,
    project: Option<&str>,
    pace: Pace,
    held: &impl Fn(u32) -> bool,
    take: &mut impl FnMut(u32, &Listed),
    stop: &impl Fn() -> bool,
) {
    let mut offer = |found: &Listed, closed: &[String]| {
        if found.project.as_deref() != project || closed.contains(&found.session) {
            return;
        }
        let Some(id) = super::daemon::parse_name(&found.session) else {
            return;
        };
        if !held(id) {
            take(id, found);
        }
    };
    let mut retry = pace.first_retry;
    // Said once per spell of failing, so a service that stays away fills
    // no log.
    let mut failing = false;
    while !stop() {
        let began = clock.now();
        let mut worked = false;
        // The closed names are read after the listing: a close between the
        // two is then in them.
        let listing = feed
            .watch()
            .and_then(|()| feed.list())
            .and_then(|listing| feed.closed().map(|closed| (listing, closed)));
        let why = match listing {
            Err(why) => why,
            Ok((listing, closed)) => {
                for found in &listing {
                    offer(found, &closed);
                }
                loop {
                    if stop() {
                        return;
                    }
                    let heard = match feed.next(pace.listen) {
                        Ok(heard) => heard,
                        Err(why) => break why,
                    };
                    if let Some(found) = &heard {
                        // A session announced as its opener lets go can have
                        // been closed while it opened.
                        match feed.closed() {
                            Ok(closed) => offer(found, &closed),
                            Err(why) => break why,
                        }
                    }
                    if !worked && (heard.is_some() || clock.now() - began >= pace.lasted) {
                        worked = true;
                        retry = pace.first_retry;
                        if failing {
                            log::info!("terminal sessions: hearing of new terminals again");
                            failing = false;
                        }
                    }
                }
            }
        };
        if stop() {
            return;
        }
        if !failing {
            log::warn!(
                "terminal sessions: not hearing of new terminals; trying again in {retry:?}, then \
                 less often, up to every {:?}: {why}",
                pace.longest_retry
            );
            failing = true;
        }
        clock.sleep(retry);
        retry = retry.saturating_mul(2).min(pace.longest_retry);
    }
}

/// The session service on `link`, heard without ever starting it: a service
/// that is gone is heard again once something else starts it.
pub(super) struct Service {
    link: &'static super::daemon::Link,
    watch: Option<hylla_sessions::client::Watch>,
}

impl Service {
    pub(super) fn new(link: &'static super::daemon::Link) -> Self {
        Self { link, watch: None }
    }
}

impl Feed for Service {
    fn watch(&mut self) -> Result<(), String> {
        self.watch = None;
        self.watch = Some(self.link.watch()?);
        Ok(())
    }

    fn list(&mut self) -> Result<Vec<Listed>, String> {
        self.link.listed()
    }

    fn closed(&mut self) -> Result<Vec<String>, String> {
        self.link.closed_running()
    }

    fn next(&mut self, within: Duration) -> Result<Option<Listed>, String> {
        let watch = self.watch.as_mut().ok_or("not watching")?;
        let next = watch.next_opened(within).map_err(|e| e.to_string());
        if next.is_err() {
            self.watch = None;
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::{BTreeSet, VecDeque};
    use std::rc::Rc;

    use super::*;

    /// What happens on a standing connection of the fake service, in order.
    #[derive(Clone)]
    enum Step {
        /// The service announces this session.
        News(Listed),
        /// A session is opened in a space: the service neither lists nor
        /// announces it while its opener holds it.
        OpenHeld(Listed),
        /// The opener of the held session of this id lets go: the service
        /// lists it from now on and announces it.
        LetGo(u32),
        /// A person closes the session of this id: the service still lists
        /// it until its shell is gone, and records it as closed.
        Close(u32),
        /// No news within the listen bound, `for` this long.
        Quiet(Duration),
    }

    /// One connection the fake service gives.
    enum Conn {
        /// The watch is refused, as by a service that is not running.
        Refused,
        /// The watch is refused, and meanwhile `steps` happen in the service.
        Down(Vec<Step>),
        /// The watch stands: `steps` run in order, after which the
        /// connection drops.
        Stands(Vec<Step>),
    }

    /// The fake's whole state, shared with its clock.
    struct World {
        now: Instant,
        slept: Vec<Duration>,
        /// What the service holds, each with whether its opener still holds
        /// it.
        sessions: Vec<(Listed, bool)>,
        closed: Vec<String>,
    }

    type Shared = Rc<RefCell<World>>;

    /// A service that gives `conns` in order, then refuses every watch and
    /// says it is done. It keeps a session opened in a space out of every
    /// listing and all news until its opener lets go, as the daemon does:
    /// `pending: open.space.is_some()` (hylla-sessions `daemon.rs`
    /// `open_session`), `entry` returns `None` while `about.pending`
    /// (`daemon.rs` `entry`, under `listing`), an ordinary session is
    /// announced at once and a spaced one only by `make_ready` when its
    /// opener's `LetGo` drops. A closed session stays listed until its shell
    /// goes, and its name is in the closed record (`daemon.rs` `dismiss`).
    struct Fake {
        world: Shared,
        conns: VecDeque<Conn>,
        steps: VecDeque<Step>,
        watching: bool,
        done: Rc<Cell<bool>>,
    }

    impl Feed for Fake {
        fn watch(&mut self) -> Result<(), String> {
            self.watching = false;
            match self.conns.pop_front() {
                None => {
                    self.done.set(true);
                    Err("the script ended".into())
                }
                Some(Conn::Refused) => Err("refused".into()),
                Some(Conn::Down(steps)) => {
                    for step in steps {
                        apply(&mut self.world.borrow_mut(), step);
                    }
                    Err("refused".into())
                }
                Some(Conn::Stands(steps)) => {
                    self.steps = steps.into();
                    self.watching = true;
                    Ok(())
                }
            }
        }

        fn list(&mut self) -> Result<Vec<Listed>, String> {
            let world = self.world.borrow();
            Ok(world
                .sessions
                .iter()
                .filter(|(_, held)| !held)
                .map(|(listed, _)| listed.clone())
                .collect())
        }

        fn closed(&mut self) -> Result<Vec<String>, String> {
            Ok(self.world.borrow().closed.clone())
        }

        fn next(&mut self, _within: Duration) -> Result<Option<Listed>, String> {
            if !self.watching {
                return Err("not watching".into());
            }
            let Some(step) = self.steps.pop_front() else {
                self.watching = false;
                return Err("the connection dropped".into());
            };
            Ok(apply(&mut self.world.borrow_mut(), step))
        }
    }

    /// Makes `step` happen in the service: what it announces, if anything.
    fn apply(world: &mut World, step: Step) -> Option<Listed> {
        match step {
            Step::News(listed) => {
                world.sessions.push((listed.clone(), false));
                Some(listed)
            }
            Step::OpenHeld(listed) => {
                world.sessions.push((listed, true));
                None
            }
            Step::LetGo(id) => {
                let name = hylla_sessions::terminals::session_name(id);
                let found = world
                    .sessions
                    .iter_mut()
                    .find(|(l, _)| l.session == name)
                    .expect("a held session to let go");
                found.1 = false;
                Some(found.0.clone())
            }
            Step::Close(id) => {
                world
                    .closed
                    .push(hylla_sessions::terminals::session_name(id));
                None
            }
            Step::Quiet(spell) => {
                world.now += spell;
                None
            }
        }
    }

    struct FakeClock(Shared);

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            self.0.borrow().now
        }

        fn sleep(&mut self, wait: Duration) {
            let mut world = self.0.borrow_mut();
            world.slept.push(wait);
            world.now += wait;
        }
    }

    fn desktop(id: u32) -> Listed {
        Listed {
            session: hylla_sessions::terminals::session_name(id),
            ..Listed::default()
        }
    }

    fn in_project(id: u32, project: &str) -> Listed {
        Listed {
            project: Some(project.to_owned()),
            ..desktop(id)
        }
    }

    fn named(name: &str) -> Listed {
        Listed {
            session: name.to_owned(),
            ..Listed::default()
        }
    }

    const PACE: Pace = Pace {
        listen: Duration::ZERO,
        first_retry: Duration::from_secs(2),
        longest_retry: Duration::from_secs(60),
        lasted: Duration::from_secs(60),
    };

    /// What one run of `follow` did.
    struct Run {
        /// The ids handed on, in order.
        taken: Vec<u32>,
        /// Each id handed on, with what the service listed at that moment.
        listed_when_taken: Vec<(u32, bool)>,
        /// Every wait before a new connection, in order.
        slept: Vec<Duration>,
    }

    /// Runs `follow` over `conns`, the service holding `already` from the
    /// start (`true`: its opener still holds it), with `held` held by the app
    /// from the start and each taken one held from then on, as the app's map
    /// holds it.
    fn run(conns: Vec<Conn>, already: Vec<(Listed, bool)>, held: &[u32]) -> Run {
        let done = Rc::new(Cell::new(false));
        let world = Rc::new(RefCell::new(World {
            now: Instant::now(),
            slept: Vec::new(),
            sessions: already,
            closed: Vec::new(),
        }));
        let mut fake = Fake {
            world: world.clone(),
            conns: conns.into(),
            steps: VecDeque::new(),
            watching: false,
            done: done.clone(),
        };
        let mut clock = FakeClock(world.clone());
        let map: RefCell<BTreeSet<u32>> = RefCell::new(held.iter().copied().collect());
        let mut taken = Vec::new();
        let mut listed_when_taken = Vec::new();
        follow(
            &mut fake,
            &mut clock,
            None,
            PACE,
            &|id| map.borrow().contains(&id),
            &mut |id, _| {
                map.borrow_mut().insert(id);
                taken.push(id);
                let name = hylla_sessions::terminals::session_name(id);
                let listed = world
                    .borrow()
                    .sessions
                    .iter()
                    .any(|(l, opener_holds)| l.session == name && !opener_holds);
                listed_when_taken.push((id, listed));
            },
            &|| done.get(),
        );
        let slept = world.borrow().slept.clone();
        Run {
            taken,
            listed_when_taken,
            slept,
        }
    }

    /// A case's name, its connections, the ids held from the start and the
    /// ids taken.
    type Case = (&'static str, Vec<Conn>, Vec<u32>, Vec<u32>);

    /// It fails when news of a new terminal is not taken, when one the app
    /// already holds is taken again, when a name this app does not give or a
    /// terminal of another project is taken, when a terminal opened while the
    /// connection was down is missed after the reconnect, or when a refused
    /// watch ends the following instead of being tried again.
    #[test]
    fn follow_takes_each_new_terminal_of_its_project_once_across_drops() {
        use Step::News;
        let cases: Vec<Case> = vec![
            (
                "news of a new terminal",
                vec![Conn::Stands(vec![News(desktop(5))])],
                vec![],
                vec![5],
            ),
            (
                "news of a terminal already held",
                vec![Conn::Stands(vec![News(desktop(5))])],
                vec![5],
                vec![],
            ),
            (
                "a terminal both listed and announced",
                vec![
                    Conn::Stands(vec![News(desktop(5))]),
                    Conn::Stands(vec![News(desktop(5))]),
                ],
                vec![],
                vec![5],
            ),
            (
                "a name this app does not give",
                vec![Conn::Stands(vec![
                    News(named("lsp-1")),
                    News(named("other")),
                ])],
                vec![],
                vec![],
            ),
            (
                "a terminal of another project",
                vec![Conn::Stands(vec![
                    News(in_project(7, "elsewhere")),
                    News(desktop(8)),
                ])],
                vec![],
                vec![8],
            ),
            (
                "a refused watch, then the service is back",
                vec![Conn::Refused, Conn::Stands(vec![News(desktop(11))])],
                vec![],
                vec![11],
            ),
        ];
        for (case, conns, held, want) in cases {
            assert_eq!(run(conns, Vec::new(), &held).taken, want, "{case}");
        }
    }

    /// A terminal opened while no connection stood is found by the listing
    /// of the next one.
    #[test]
    fn a_terminal_opened_while_no_connection_stood_is_taken_at_the_reconnect() {
        let taken = run(
            vec![Conn::Stands(vec![]), Conn::Stands(vec![])],
            vec![(desktop(9), false)],
            &[],
        )
        .taken;
        assert_eq!(taken, vec![9]);
    }

    /// A board launch opens its terminal in a space, so the service keeps it
    /// from every other client until the core has typed the agent's line and
    /// let go: an attach before that would take the terminal over from the
    /// core, and the line would never be typed. Neither the news nor the
    /// listing of a reconnect may bring it before the let-go; after it, it is
    /// taken once. The hold is the daemon's, and the follower relies on it.
    ///
    /// Red: open the launch with `News` in place of `OpenHeld`, as the
    /// daemon treats a session opened with no space.
    #[test]
    fn a_launch_still_held_by_its_opener_is_taken_only_once_it_lets_go() {
        use Step::{LetGo, News, OpenHeld};
        let cases: Vec<(&str, Vec<Conn>)> = vec![
            (
                "the let-go on the same connection",
                vec![Conn::Stands(vec![
                    OpenHeld(desktop(5)),
                    News(desktop(6)),
                    LetGo(5),
                ])],
            ),
            (
                "a reconnect while it is held, then the let-go",
                vec![
                    Conn::Stands(vec![OpenHeld(desktop(5))]),
                    Conn::Stands(vec![News(desktop(6)), LetGo(5)]),
                ],
            ),
            (
                "the let-go while no connection stood",
                vec![
                    Conn::Stands(vec![OpenHeld(desktop(5)), News(desktop(6))]),
                    Conn::Down(vec![LetGo(5)]),
                    Conn::Stands(vec![]),
                ],
            ),
        ];
        for (case, conns) in cases {
            let got = run(conns, Vec::new(), &[]);
            assert_eq!(got.taken, vec![6, 5], "{case}");
            assert!(
                got.listed_when_taken.iter().all(|(_, listed)| *listed),
                "{case}: a session was taken while its opener held it: {:?}",
                got.listed_when_taken
            );
        }
    }

    /// A terminal the person closed stays listed until its shell is gone; a
    /// reconnect in that time must not bring it back as a tab. An ended
    /// terminal nobody closed is still taken, as at the app's start.
    ///
    /// Red: drop the closed check in `follow`'s offer.
    #[test]
    fn a_terminal_the_person_closed_never_comes_back_at_a_reconnect() {
        use Step::Close;
        let ended = Listed {
            exited: Some(hylla_sessions::Exited {
                code: Some(0),
                signal: None,
            }),
            ..desktop(7)
        };
        let got = run(
            vec![Conn::Down(vec![Close(5)]), Conn::Stands(vec![])],
            vec![(desktop(5), false), (ended, false)],
            &[],
        );
        assert_eq!(got.taken, vec![7]);
    }

    /// A launch the core gave up on is closed while it is still held, and
    /// announced as its opener lets go: it must get no tab.
    #[test]
    fn a_launch_closed_before_its_opener_let_go_is_never_taken() {
        use Step::{Close, LetGo, OpenHeld};
        let got = run(
            vec![Conn::Stands(vec![OpenHeld(desktop(5)), Close(5), LetGo(5)])],
            Vec::new(),
            &[],
        );
        assert_eq!(got.taken, Vec::<u32>::new());
    }

    /// The waits before each new connection: 2 s, doubling to 60 s, and back
    /// to 2 s after a connection that brought news or stood for the lasting
    /// spell. A connection that drops at once with no news is no reset.
    ///
    /// Red: sleep a fixed retry in `follow`.
    #[test]
    fn follow_waits_longer_after_each_failure_and_starts_over_after_one_that_worked() {
        use Step::{News, Quiet};
        let s = Duration::from_secs;
        let cases: Vec<(&str, Vec<Conn>, Vec<Duration>)> = vec![
            (
                "refusals double the wait",
                vec![Conn::Refused, Conn::Refused, Conn::Refused],
                vec![s(2), s(4), s(8)],
            ),
            (
                "the wait stops at its longest",
                (0..8).map(|_| Conn::Refused).collect(),
                vec![s(2), s(4), s(8), s(16), s(32), s(60), s(60), s(60)],
            ),
            (
                "news starts the wait over",
                vec![
                    Conn::Refused,
                    Conn::Refused,
                    Conn::Stands(vec![News(desktop(5))]),
                    Conn::Refused,
                ],
                vec![s(2), s(4), s(2), s(4)],
            ),
            (
                "a connection that stood long starts the wait over",
                vec![
                    Conn::Refused,
                    Conn::Refused,
                    Conn::Stands(vec![Quiet(s(61))]),
                    Conn::Refused,
                ],
                vec![s(2), s(4), s(2), s(4)],
            ),
            (
                "a connection that drops at once does not",
                vec![
                    Conn::Refused,
                    Conn::Stands(vec![Quiet(s(1))]),
                    Conn::Refused,
                ],
                vec![s(2), s(4), s(8)],
            ),
        ];
        for (case, conns, want) in cases {
            assert_eq!(run(conns, Vec::new(), &[]).slept, want, "{case}");
        }
    }
}
