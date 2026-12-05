//! Every terminal the session service opens, heard as it opens, so the app
//! gives it a tab whoever opened it: a board launch, the CLI or another
//! program. Nothing runs in a terminal the person cannot see.

use std::thread;
use std::time::Duration;

use hylla_sessions::Listed;

/// The service's news of sessions as they become attachable, on one
/// connection at a time.
pub(super) trait Feed {
    /// Starts a new connection that hears of every session that becomes
    /// attachable from now on, in place of any before it.
    fn watch(&mut self) -> Result<(), String>;
    /// Every session the service holds now.
    fn list(&mut self) -> Result<Vec<Listed>, String>;
    /// The next session announced on the connection, waiting at most
    /// `within`; `None` when none came. An error ends the connection.
    fn next(&mut self, within: Duration) -> Result<Option<Listed>, String>;
}

/// How [`follow`] waits.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pace {
    /// The longest one wait for news, between two looks at whether to stop.
    pub listen: Duration,
    /// The wait before a new connection, after one ended or could not start.
    pub retry: Duration,
}

/// Follows `feed` until `stop` says so. After each new connection it lists
/// the service, so a session opened while no connection stood is never
/// missed, then hears each session as it opens. Each session of `project`
/// with a name this app gives, that `held` does not hold, goes to `take`.
pub(super) fn follow(
    feed: &mut impl Feed,
    project: Option<&str>,
    pace: Pace,
    held: &impl Fn(u32) -> bool,
    take: &mut impl FnMut(u32, &Listed),
    stop: &impl Fn() -> bool,
) {
    let mut offer = |found: &Listed| {
        if found.project.as_deref() != project {
            return;
        }
        let Some(id) = super::daemon::parse_name(&found.session) else {
            return;
        };
        if !held(id) {
            take(id, found);
        }
    };
    // Said once per spell of failing, so a service that stays away fills
    // no log.
    let mut failing = false;
    while !stop() {
        let listing = feed.watch().and_then(|()| feed.list());
        let listing = match listing {
            Ok(listing) => listing,
            Err(why) => {
                if !failing {
                    log::warn!(
                        "terminal sessions: not hearing of new terminals; trying again every \
                         {:?}: {why}",
                        pace.retry
                    );
                    failing = true;
                }
                thread::sleep(pace.retry);
                continue;
            }
        };
        if failing {
            log::info!("terminal sessions: hearing of new terminals again");
            failing = false;
        }
        for found in &listing {
            offer(found);
        }
        while !stop() {
            match feed.next(pace.listen) {
                Ok(Some(found)) => offer(&found),
                Ok(None) => {}
                Err(why) => {
                    log::info!("terminal sessions: the news of new terminals ended: {why}");
                    break;
                }
            }
        }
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

    /// One connection the fake service gives.
    enum Conn {
        /// The watch is refused, as by a service that is not running.
        Refused,
        /// The watch stands: `listing` is what a list then answers, and
        /// `news` is announced in order, after which the connection drops.
        Stands {
            listing: Vec<Listed>,
            news: Vec<Listed>,
        },
    }

    /// A service that gives `conns` in order, then refuses every watch and
    /// says it is done.
    struct Fake {
        conns: VecDeque<Conn>,
        listing: Vec<Listed>,
        news: VecDeque<Listed>,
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
                Some(Conn::Stands { listing, news }) => {
                    self.listing = listing;
                    self.news = news.into();
                    self.watching = true;
                    Ok(())
                }
            }
        }

        fn list(&mut self) -> Result<Vec<Listed>, String> {
            Ok(self.listing.clone())
        }

        fn next(&mut self, _within: Duration) -> Result<Option<Listed>, String> {
            if !self.watching {
                return Err("not watching".into());
            }
            match self.news.pop_front() {
                Some(news) => Ok(Some(news)),
                None => {
                    self.watching = false;
                    Err("the connection dropped".into())
                }
            }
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

    /// The ids `follow` hands on, in order, with `held` held from the start
    /// and each taken one held from then on, as the app's map holds it.
    fn taken(conns: Vec<Conn>, held: &[u32]) -> Vec<u32> {
        let done = Rc::new(Cell::new(false));
        let mut fake = Fake {
            conns: conns.into(),
            listing: Vec::new(),
            news: VecDeque::new(),
            watching: false,
            done: done.clone(),
        };
        let map: RefCell<BTreeSet<u32>> = RefCell::new(held.iter().copied().collect());
        let mut got = Vec::new();
        follow(
            &mut fake,
            None,
            Pace {
                listen: Duration::ZERO,
                retry: Duration::ZERO,
            },
            &|id| map.borrow().contains(&id),
            &mut |id, _| {
                map.borrow_mut().insert(id);
                got.push(id);
            },
            &|| done.get(),
        );
        got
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
        let cases: Vec<Case> = vec![
            (
                "news of a new terminal",
                vec![Conn::Stands {
                    listing: vec![],
                    news: vec![desktop(5)],
                }],
                vec![],
                vec![5],
            ),
            (
                "news of a terminal already held",
                vec![Conn::Stands {
                    listing: vec![],
                    news: vec![desktop(5)],
                }],
                vec![5],
                vec![],
            ),
            (
                "a terminal both listed and announced",
                vec![Conn::Stands {
                    listing: vec![desktop(5)],
                    news: vec![desktop(5)],
                }],
                vec![],
                vec![5],
            ),
            (
                "a name this app does not give",
                vec![Conn::Stands {
                    listing: vec![named("lsp-1")],
                    news: vec![named("other")],
                }],
                vec![],
                vec![],
            ),
            (
                "a terminal of another project",
                vec![Conn::Stands {
                    listing: vec![in_project(6, "elsewhere")],
                    news: vec![in_project(7, "elsewhere"), desktop(8)],
                }],
                vec![],
                vec![8],
            ),
            (
                "a drop, then one opened while no connection stood",
                vec![
                    Conn::Stands {
                        listing: vec![],
                        news: vec![desktop(5)],
                    },
                    Conn::Stands {
                        listing: vec![desktop(5), desktop(9)],
                        news: vec![desktop(10)],
                    },
                ],
                vec![],
                vec![5, 9, 10],
            ),
            (
                "a refused watch, then the service is back",
                vec![
                    Conn::Refused,
                    Conn::Stands {
                        listing: vec![desktop(11)],
                        news: vec![],
                    },
                ],
                vec![],
                vec![11],
            ),
        ];
        for (case, conns, held, want) in cases {
            assert_eq!(taken(conns, &held), want, "{case}");
        }
    }
}
