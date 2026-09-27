//! Where the owner answers a phone that scanned the code. The window showing the code asks in
//! its place; only when no window on screen shows it does the main window raise its own dialog.
//! One question in one place: a second prompt behind an always-on-top Settings window is one the
//! owner never sees, and two prompts for one scan read as two phones.

use std::collections::BTreeSet;
use std::sync::Mutex;

/// Labels of the windows whose pairing panel is mounted now.
#[derive(Debug, Default)]
pub struct PairingPanels(Mutex<BTreeSet<String>>);

/// What one window reports about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// On screen: shown and not minimized.
    pub visible: bool,
    pub focused: bool,
}

/// Where a scan is answered, for the main window's dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnsweredIn {
    /// A window on screen shows the code and asks in its place.
    pub panel: bool,
    /// That window is the one in front, so nothing outside the app need call the owner.
    pub focused: bool,
}

impl PairingPanels {
    pub fn set(&self, label: &str, shown: bool) {
        let mut labels = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if shown {
            labels.insert(label.to_owned());
        } else {
            labels.remove(label);
        }
    }

    /// `look` reports a window by label, `None` once it is gone; a gone window is forgotten, so
    /// a Settings window closed without unmounting cannot silence the main window's dialog.
    pub fn answered_in(&self, look: impl Fn(&str) -> Option<Seen>) -> AnsweredIn {
        let mut labels = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut found = AnsweredIn::default();
        labels.retain(|label| match look(label) {
            None => false,
            Some(seen) => {
                if seen.visible {
                    found.panel = true;
                    found.focused |= seen.focused;
                }
                true
            }
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: Seen = Seen {
        visible: true,
        focused: false,
    };

    #[test]
    fn a_panel_on_screen_answers_and_a_hidden_closed_or_unmounted_one_does_not() {
        let at = |windows: &[(&str, Seen)], mounted: &[&str], unmounted: &[&str]| {
            let panels = PairingPanels::default();
            for label in mounted {
                panels.set(label, true);
            }
            for label in unmounted {
                panels.set(label, false);
            }
            panels.answered_in(|label| {
                windows
                    .iter()
                    .find(|(l, _)| *l == label)
                    .map(|(_, seen)| *seen)
            })
        };
        let focused = Seen {
            visible: true,
            focused: true,
        };
        let hidden = Seen {
            visible: false,
            focused: false,
        };
        let answered = |panel, focused| AnsweredIn { panel, focused };
        assert_eq!(
            [
                at(&[("settings", SHOWN)], &["settings"], &[]),
                at(&[("settings", focused)], &["settings"], &[]),
                at(&[("settings", hidden)], &["settings"], &[]),
                at(&[], &["settings"], &[]),
                at(&[("settings", SHOWN)], &["settings"], &["settings"]),
                at(&[("settings", SHOWN)], &[], &[]),
                at(
                    &[("settings", hidden), ("main", focused)],
                    &["settings", "main"],
                    &[]
                ),
            ],
            [
                answered(true, false),
                answered(true, true),
                answered(false, false),
                answered(false, false),
                answered(false, false),
                answered(false, false),
                answered(true, true),
            ]
        );
    }

    #[test]
    fn a_window_that_is_gone_is_forgotten() {
        let panels = PairingPanels::default();
        panels.set("settings", true);
        let _gone = panels.answered_in(|_| None);
        assert_eq!(
            panels.answered_in(|_| Some(SHOWN)),
            AnsweredIn::default(),
            "a window that closed must not answer when a new one takes its label"
        );
    }
}
