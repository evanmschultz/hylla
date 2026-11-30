//! Where each terminal sits, the same for every client that lists it. A session is nested in a
//! project and a space. It belongs to one tab, which every shell of a split shares. The tab has a
//! place within its project and space, and the shell has a place within its tab, both whole
//! numbers counted from 0. Places stay whole: in every project and space the tabs hold 0..n, and
//! in every tab the shells hold 0..k, with no gap and no repeat. The daemon changes places only
//! under its registry lock, so every listing reads one whole picture.
//!
//! A tab's id is the session id of its first shell, so the id needs no counter, and a handover
//! carries nothing new for it. The tab keeps its id after that first shell goes. No two live tabs
//! share an id: should a session id that a live tab still holds come back, the new tab's id is
//! that session id with `+` and the lowest number no live tab holds. A tab id is not kept once
//! its tab is gone: the daemon takes a session id again after its dismissal, and the new tab then
//! has the old tab's id.
//!
//! A hidden session (one made for a space whose opener has not let go) holds no place. It takes
//! its place, at the end, when it becomes ready. A place held from creation would leave a gap in
//! every listing until then, and a client could read that gap as a tab it lost.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::daemon::About;

/// A placed session's tab and places, as [`About`] holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) tab: String,
    pub(crate) at: u64,
    pub(crate) pane: u64,
}

impl About {
    /// Its place; `None` while it has none.
    pub(crate) fn place(&self) -> Option<Place> {
        Some(Place {
            tab: self.tab.clone()?,
            at: self.at?,
            pane: self.pane?,
        })
    }

    pub(crate) fn set_place(&mut self, place: Place) {
        self.tab = Some(place.tab);
        self.at = Some(place.at);
        self.pane = Some(place.pane);
    }

    /// Takes away its project and place, as a handover record of version 1 carries it.
    pub(crate) fn unplace(&mut self) {
        self.project = None;
        self.tab = None;
        self.at = None;
        self.pane = None;
    }

    fn in_group(&self, project: Option<&str>, space: Option<&str>) -> bool {
        self.project.as_deref() == project && self.space.as_deref() == space
    }
}

/// A project id is kept as given, as a space id is. It goes into listing and log lines, which are
/// one line each, so it cannot be empty or break a line.
pub(crate) fn check_project(project: &str) -> Result<(), String> {
    if project.is_empty() || project.chars().any(char::is_control) {
        return Err("a terminal's project must not be empty or hold a control character".into());
    }
    Ok(())
}

/// The place a new session takes. `others` are the other sessions in the registry; a hidden one
/// among them has no place and counts for nothing. With no `join`, the session opens a new tab at
/// the end of its project and space. With `join`, it becomes the last shell of that tab, which
/// must be open in the same project and space; any other is refused.
pub(crate) fn new_place(
    others: &[&About],
    session: &str,
    project: Option<&str>,
    space: Option<&str>,
    join: Option<&str>,
) -> Result<Place, String> {
    if let Some(project) = project {
        check_project(project)?;
    }
    let Some(tab) = join else {
        return Ok(new_tab(others, session, project, space));
    };
    let shells: Vec<Place> = others
        .iter()
        .filter(|about| about.in_group(project, space))
        .filter_map(|about| about.place())
        .filter(|place| place.tab == tab)
        .collect();
    let Some(at) = shells.first().map(|place| place.at) else {
        return Err(format!(
            "there is no open tab {tab:?} in this terminal's project and space to join"
        ));
    };
    let pane = shells
        .iter()
        .map(|place| place.pane)
        .max()
        .map_or(0, |last| last + 1);
    Ok(Place {
        tab: tab.to_owned(),
        at,
        pane,
    })
}

/// A new tab of its own for `session`, at the end of its project and space.
pub(crate) fn new_tab(
    others: &[&About],
    session: &str,
    project: Option<&str>,
    space: Option<&str>,
) -> Place {
    let at = others
        .iter()
        .filter(|about| about.in_group(project, space))
        .filter_map(|about| about.at)
        .max()
        .map_or(0, |last| last + 1);
    let taken: HashSet<&str> = others
        .iter()
        .filter_map(|about| about.tab.as_deref())
        .collect();
    Place {
        tab: tab_id(|id| taken.contains(id), session),
        at,
        pane: 0,
    }
}

/// `session` as a tab id, or, while a live tab holds that id, `session` with `+` and the lowest
/// number none holds.
fn tab_id(taken: impl Fn(&str) -> bool, session: &str) -> String {
    if !taken(session) {
        return session.to_owned();
    }
    let mut n: u64 = 1;
    loop {
        let id = format!("{session}+{n}");
        if !taken(&id) {
            return id;
        }
        n += 1;
    }
}

/// Closes the gap `gone` leaves. `rest` are the sessions still in the registry. When a shell of
/// `gone`'s tab is left, the shells behind it in the tab move up by one; when `gone` was its tab's
/// last shell, the tabs behind it in its project and space move up by one. A session that had no
/// place leaves no gap.
pub(crate) fn close_gap(rest: &mut [&mut About], gone: &About) {
    let Some(place) = gone.place() else {
        return;
    };
    let (project, space) = (gone.project.as_deref(), gone.space.as_deref());
    let tab_lives = rest.iter().any(|about| {
        about.in_group(project, space) && about.tab.as_deref() == Some(place.tab.as_str())
    });
    for about in rest.iter_mut() {
        if !about.in_group(project, space) {
            continue;
        }
        if tab_lives {
            if about.tab.as_deref() == Some(place.tab.as_str())
                && let Some(pane) = about.pane.as_mut()
                && *pane > place.pane
            {
                *pane -= 1;
            }
        } else if let Some(at) = about.at.as_mut()
            && *at > place.at
        {
            *at -= 1;
        }
    }
}

/// One tab while [`settle`] numbers it: where it was, its id and its shells.
struct Tab {
    at: u64,
    id: String,
    shells: Vec<usize>,
}

/// Makes every place whole and places every session that has none but a hidden one, for sessions
/// that arrive together, as at a handover. Placed tabs keep their order. Each unplaced session
/// becomes a tab of its own, after them, in the order of [`id_order`].
pub(crate) fn settle(seats: &mut [(&str, &mut About)]) {
    let mut groups: BTreeMap<(Option<String>, Option<String>), Vec<usize>> = BTreeMap::new();
    for (i, (_, about)) in seats.iter().enumerate() {
        if !about.pending {
            let group = (about.project.clone(), about.space.clone());
            groups.entry(group).or_default().push(i);
        }
    }
    let mut taken: HashSet<String> = seats
        .iter()
        .filter(|(_, about)| !about.pending)
        .filter_map(|(_, about)| about.place().map(|place| place.tab))
        .collect();
    for members in groups.into_values() {
        let mut tabs: Vec<Tab> = Vec::new();
        // Where each tab id sits in `tabs`, so a shell finds its tab without a walk.
        let mut tab_at: HashMap<String, usize> = HashMap::new();
        let mut unplaced = Vec::new();
        for i in members {
            let Some(place) = seats[i].1.place() else {
                unplaced.push(i);
                continue;
            };
            match tab_at.get(&place.tab) {
                Some(&found) => {
                    let tab = &mut tabs[found];
                    tab.at = tab.at.min(place.at);
                    tab.shells.push(i);
                }
                None => {
                    tab_at.insert(place.tab.clone(), tabs.len());
                    tabs.push(Tab {
                        at: place.at,
                        id: place.tab,
                        shells: vec![i],
                    });
                }
            }
        }
        tabs.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
        unplaced.sort_by_key(|&i| id_order(seats[i].0));
        for i in unplaced {
            let id = tab_id(|id| taken.contains(id), seats[i].0);
            taken.insert(id.clone());
            tabs.push(Tab {
                at: u64::MAX,
                id,
                shells: vec![i],
            });
        }
        for (at, tab) in tabs.into_iter().enumerate() {
            let mut shells = tab.shells;
            shells.sort_by_key(|&i| (seats[i].1.pane, id_order(seats[i].0)));
            for (pane, i) in shells.into_iter().enumerate() {
                seats[i].1.set_place(Place {
                    tab: tab.id.clone(),
                    at: at as u64,
                    pane: pane as u64,
                });
            }
        }
    }
}

/// The order of sessions placed together with no place of their own: by the text before the
/// number a session id ends in, then by that number, of any length, so `desktop-2` comes before
/// `desktop-10`; an id that ends in no number comes before every numbered one with the same text
/// before it. The whole id breaks a tie, such as `7` and `007`.
fn id_order(session: &str) -> (&str, usize, &str, &str) {
    let digits = session.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (stem, number) = session.split_at(session.len() - digits);
    let number = number.trim_start_matches('0');
    (stem, number.len(), number, session)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sessions as the registry holds them, in the order they opened.
    #[derive(Default)]
    struct Registry {
        held: Vec<(String, About)>,
    }

    impl Registry {
        fn open(
            &mut self,
            session: &str,
            project: Option<&str>,
            space: Option<&str>,
            join: Option<&str>,
        ) -> Result<Place, String> {
            let others: Vec<&About> = self.held.iter().map(|(_, about)| about).collect();
            let place = new_place(&others, session, project, space, join)?;
            let mut about = About {
                project: project.map(str::to_owned),
                space: space.map(str::to_owned),
                ..About::default()
            };
            about.set_place(place.clone());
            self.held.push((session.to_owned(), about));
            Ok(place)
        }

        fn tab(&mut self, session: &str, project: Option<&str>, space: Option<&str>) -> Place {
            self.open(session, project, space, None)
                .expect("a new tab is never refused")
        }

        fn dismiss(&mut self, session: &str) {
            let i = self
                .held
                .iter()
                .position(|(name, _)| name == session)
                .expect("a held session");
            let (_, gone) = self.held.remove(i);
            let mut rest: Vec<&mut About> = self.held.iter_mut().map(|(_, about)| about).collect();
            close_gap(&mut rest, &gone);
        }

        fn place_of(&self, session: &str) -> Place {
            self.held
                .iter()
                .find(|(name, _)| name == session)
                .and_then(|(_, about)| about.place())
                .expect("a placed session")
        }
    }

    fn at(tab: &str, at: u64, pane: u64) -> Place {
        Place {
            tab: tab.into(),
            at,
            pane,
        }
    }

    /// Every project and space holds tabs 0..n, every tab shells 0..k, and one tab holds one place.
    fn assert_whole(abouts: &[&About]) {
        type Tabs<'a> = BTreeMap<u64, Vec<(&'a str, u64)>>;
        let mut groups: BTreeMap<(Option<&str>, Option<&str>), Tabs<'_>> = BTreeMap::new();
        for about in abouts {
            let place = about.place().expect("every listed session is placed");
            groups
                .entry((about.project.as_deref(), about.space.as_deref()))
                .or_default()
                .entry(place.at)
                .or_default()
                .push((about.tab.as_deref().expect("a tab"), place.pane));
        }
        for (group, tabs) in groups {
            let ats: Vec<u64> = tabs.keys().copied().collect();
            let whole: Vec<u64> = (0..ats.len() as u64).collect();
            assert_eq!(ats, whole, "{group:?}");
            for (at, mut shells) in tabs {
                let ids: HashSet<&str> = shells.iter().map(|(tab, _)| *tab).collect();
                assert_eq!(ids.len(), 1, "{group:?} at {at}: {shells:?}");
                shells.sort_by_key(|(_, pane)| *pane);
                let panes: Vec<u64> = shells.iter().map(|(_, pane)| *pane).collect();
                let whole: Vec<u64> = (0..panes.len() as u64).collect();
                assert_eq!(panes, whole, "{group:?} at {at}");
            }
        }
    }

    impl Registry {
        fn assert_whole(&self) {
            let abouts: Vec<&About> = self.held.iter().map(|(_, about)| about).collect();
            assert_whole(&abouts);
        }
    }

    /// It fails when new tabs do not go to the end of their own project and space, or when the
    /// same space id under two projects, or two spaces, share one count.
    #[test]
    fn three_tabs_in_one_space_take_0_1_2_and_each_space_and_project_counts_apart() {
        let mut held = Registry::default();
        assert_eq!(held.tab("a", None, Some("work")), at("a", 0, 0));
        assert_eq!(held.tab("b", None, Some("work")), at("b", 1, 0));
        assert_eq!(held.tab("c", None, Some("work")), at("c", 2, 0));
        assert_eq!(held.tab("d", None, Some("play")), at("d", 0, 0));
        assert_eq!(held.tab("e", Some("p1"), Some("work")), at("e", 0, 0));
        assert_eq!(held.tab("f", Some("p2"), Some("work")), at("f", 0, 0));
        assert_eq!(held.tab("g", Some("p1"), Some("work")), at("g", 1, 0));
        assert_eq!(held.tab("h", None, None), at("h", 0, 0));
        assert_eq!(held.tab("i", None, Some("work")), at("i", 3, 0));
        held.assert_whole();
    }

    /// It fails when a split does not take the next pane at its tab's place, or when a tab that
    /// is not open in the same project and space can be joined.
    #[test]
    fn joining_a_live_tab_takes_the_next_pane_and_a_tab_that_names_nothing_is_refused() {
        let mut held = Registry::default();
        held.tab("a", None, Some("work"));
        held.tab("b", None, Some("work"));
        assert_eq!(
            held.open("b2", None, Some("work"), Some("b")),
            Ok(at("b", 1, 1))
        );
        assert_eq!(
            held.open("b3", None, Some("work"), Some("b")),
            Ok(at("b", 1, 2))
        );
        for (project, space, tab) in [
            (None, Some("work"), "nothing"),
            (None, Some("play"), "b"),
            (Some("p1"), Some("work"), "b"),
            (None, None, "b"),
        ] {
            let refused = held
                .open("x", project, space, Some(tab))
                .expect_err("refused");
            assert!(refused.contains("no open tab"), "{refused}");
        }
        assert_eq!(held.tab("c", None, Some("work")), at("c", 2, 0));
        held.assert_whole();
    }

    /// It fails when an empty project, or one that breaks a line, is kept, or when any other is
    /// changed.
    #[test]
    fn a_project_is_checked_as_a_space_is() {
        let mut held = Registry::default();
        for bad in ["", "p\n1", "p\u{7}"] {
            let refused = held.open("x", Some(bad), None, None).expect_err("refused");
            assert!(refused.contains("project"), "{refused}");
        }
        assert!(held.held.is_empty());
        held.tab("x", Some("Équipe 7 / ü"), None);
        assert_eq!(held.held[0].1.project.as_deref(), Some("Équipe 7 / ü"));
    }

    /// It fails when a dismissed middle pane or tab leaves a gap, when a tab whose first shell
    /// went loses its id, or when another group moves.
    #[test]
    fn a_dismissed_pane_or_tab_moves_the_ones_behind_it_up() {
        let mut held = Registry::default();
        held.tab("a", None, Some("work"));
        held.tab("b", None, Some("work"));
        held.open("b2", None, Some("work"), Some("b")).unwrap();
        held.open("b3", None, Some("work"), Some("b")).unwrap();
        held.tab("c", None, Some("work"));
        held.tab("d", None, Some("work"));
        held.tab("o", None, Some("play"));
        held.tab("o2", None, Some("play"));

        held.dismiss("b2");
        assert_eq!(held.place_of("b"), at("b", 1, 0));
        assert_eq!(held.place_of("b3"), at("b", 1, 1));
        assert_eq!(held.place_of("c"), at("c", 2, 0));
        held.assert_whole();

        // The tab's first shell goes; the tab keeps its id and its place.
        held.dismiss("b");
        assert_eq!(held.place_of("b3"), at("b", 1, 0));
        assert_eq!(held.place_of("c"), at("c", 2, 0));

        // The tab's last shell goes: the tabs behind it move up, the other space does not.
        held.dismiss("b3");
        assert_eq!(held.place_of("a"), at("a", 0, 0));
        assert_eq!(held.place_of("c"), at("c", 1, 0));
        assert_eq!(held.place_of("d"), at("d", 2, 0));
        assert_eq!(held.place_of("o2"), at("o2", 1, 0));
        held.assert_whole();
    }

    /// It fails when a session id that comes back while a live tab holds it gets that tab's id.
    #[test]
    fn a_tab_id_a_live_tab_holds_is_never_given_again() {
        let mut held = Registry::default();
        held.tab("s", None, None);
        held.open("t", None, None, Some("s")).unwrap();
        held.dismiss("s");
        assert_eq!(held.tab("s", None, None), at("s+1", 1, 0));
        assert_eq!(held.place_of("t"), at("s", 0, 0));
        held.assert_whole();
    }

    /// It fails when ids are not ordered by the number they end in, whatever its length, or when
    /// an id with no number does not come first among those with the same text before it.
    #[test]
    fn ids_go_by_the_number_they_end_in_of_any_length() {
        let mut ids = [
            "desktop-99999999999999999999999",
            "desktop-10",
            "desktop-2",
            "desktop-",
            "desktop-007",
            "desktop-7",
            "phone-1",
        ];
        ids.sort_by_key(|&id| id_order(id));
        assert_eq!(
            ids,
            [
                "desktop-",
                "desktop-2",
                "desktop-007",
                "desktop-7",
                "desktop-10",
                "desktop-99999999999999999999999",
                "phone-1",
            ]
        );
    }

    /// It fails when sessions that arrive with no place are not placed at the end of their own
    /// project and space in the order of the number their id ends in, when placed ones lose
    /// their order or keep a gap, or when a hidden one is placed.
    #[test]
    fn settling_keeps_placed_order_closes_gaps_and_places_the_rest_by_id_number() {
        let placed = |space: Option<&str>, tab: &str, n: u64, pane: u64| {
            let mut about = About {
                space: space.map(str::to_owned),
                ..About::default()
            };
            about.set_place(Place {
                tab: tab.into(),
                at: n,
                pane,
            });
            about
        };
        let bare = |space: Option<&str>| About {
            space: space.map(str::to_owned),
            ..About::default()
        };
        let mut held = [
            ("desktop-10".to_owned(), bare(None)),
            ("s".to_owned(), bare(None)),
            ("desktop-2".to_owned(), bare(None)),
            ("w9".to_owned(), placed(Some("work"), "w9", 7, 0)),
            ("w1".to_owned(), placed(Some("work"), "w1", 3, 0)),
            ("w1b".to_owned(), placed(Some("work"), "w1", 3, 4)),
            ("w-new".to_owned(), bare(Some("work"))),
            (
                "hidden".to_owned(),
                About {
                    pending: true,
                    ..bare(Some("work"))
                },
            ),
        ];
        let mut seats: Vec<(&str, &mut About)> = held
            .iter_mut()
            .map(|(name, about)| (name.as_str(), about))
            .collect();
        settle(&mut seats);
        let place_of = |session: &str| {
            held.iter()
                .find(|(name, _)| name == session)
                .and_then(|(_, about)| about.place())
        };
        assert_eq!(place_of("desktop-2"), Some(at("desktop-2", 0, 0)));
        assert_eq!(place_of("desktop-10"), Some(at("desktop-10", 1, 0)));
        assert_eq!(place_of("s"), Some(at("s", 2, 0)));
        assert_eq!(place_of("w1"), Some(at("w1", 0, 0)));
        assert_eq!(place_of("w1b"), Some(at("w1", 0, 1)));
        assert_eq!(place_of("w9"), Some(at("w9", 1, 0)));
        assert_eq!(place_of("w-new"), Some(at("w-new", 2, 0)));
        assert_eq!(place_of("hidden"), None);
        let listed: Vec<&About> = held
            .iter()
            .filter(|(_, about)| !about.pending)
            .map(|(_, about)| about)
            .collect();
        assert_whole(&listed);
    }
}
