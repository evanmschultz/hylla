//! A board refresh fault for the real-app tests, built only with the `wdio`
//! feature, as part of `wdio_fault`. The launcher names one fixture card in
//! `HYLLA_WDIO_BOARD_REFRESH_CARD`; without it nothing here is armed.
//!
//! The fault arms only after a board read has returned that card, so the test
//! first sees a healthy board. While armed, every `hylla_kanban_board_mark`
//! fails, so the page keeps its saved board; the clear event lets the next
//! refresh through.

use std::sync::{Mutex, OnceLock};

use tauri::{AppHandle, Emitter, Listener};

/// The dotted key `hylla_config::Layer::from_env` makes of the variable
/// `HYLLA_WDIO_BOARD_REFRESH_CARD`, which the launcher sets to the fixture
/// card's id.
const CARD_KEY: &str = "wdio_board_refresh_card";

struct Fixture {
    card: String,
    state: Mutex<State>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    WaitingForRead,
    Ready,
    Armed,
}

impl Fixture {
    fn new(card: String) -> Self {
        Self {
            card,
            state: Mutex::new(State::WaitingForRead),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("board refresh fixture lock")
    }

    /// Moves `from` to `to`; false, and no change, from any other state.
    fn transition(&self, from: State, to: State) -> bool {
        let mut state = self.state();
        if *state != from {
            return false;
        }
        *state = to;
        true
    }

    /// Records a board read; the first one that holds the card makes the
    /// fixture ready to arm.
    fn saw(&self, holds_card: bool) {
        let mut state = self.state();
        if *state == State::WaitingForRead && holds_card {
            *state = State::Ready;
        }
    }

    fn failing(&self) -> bool {
        *self.state() == State::Armed
    }
}

static FIXTURE: OnceLock<Fixture> = OnceLock::new();

pub(super) fn install(app: &AppHandle) {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::from_env());
    let Some(card) = cascade
        .resolve_optional::<String>(CARD_KEY)
        .expect("board refresh fixture card id must be a string")
    else {
        return;
    };
    let card = card.value;
    assert!(
        !card.trim().is_empty(),
        "board refresh fixture needs a card id"
    );
    let fixture = FIXTURE.get_or_init(|| Fixture::new(card));
    for (event, ack, from, to) in [
        (
            "wdio-board-refresh-arm",
            "wdio-board-refresh-armed",
            State::Ready,
            State::Armed,
        ),
        (
            "wdio-board-refresh-clear",
            "wdio-board-refresh-cleared",
            State::Armed,
            State::Ready,
        ),
    ] {
        let handle = app.clone();
        app.listen_any(event, move |message| {
            if serde_json::from_str::<String>(message.payload())
                .as_ref()
                .ok()
                != Some(&fixture.card)
            {
                log::warn!("{event}: wrong fixture card");
                return;
            }
            if !fixture.transition(from, to) {
                log::warn!("{event}: fixture not ready for this transition");
                return;
            }
            if let Err(error) = handle.emit(ack, &fixture.card) {
                // An arming the test never hears of must not fail its reads.
                if to == State::Armed {
                    fixture.transition(to, from);
                }
                log::error!("{ack}: {error}");
            }
        });
    }
}

/// Records what a `hylla_kanban_board_since` read returned.
pub(crate) fn observed(read: &hylla_fe_api::KanbanBoardChanges) {
    let Some(fixture) = FIXTURE.get() else { return };
    fixture.saw(
        read.free_cards.iter().any(|card| card.id == fixture.card)
            || read.cards.iter().any(|card| card.id == fixture.card),
    );
}

/// Fails a `hylla_kanban_board_mark` while the fault is armed.
pub(crate) fn check_poll() -> Result<(), String> {
    if FIXTURE.get().is_some_and(Fixture::failing) {
        return Err("wdio: owned board refresh failed".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    enum Step {
        Arm,
        Clear,
        Read { holds_card: bool },
    }

    #[test]
    fn the_fault_arms_only_after_a_read_holds_the_card_and_clears_back() {
        let fixture = Fixture::new("fixture-card".to_owned());
        let cases = [
            (
                "arm before any read",
                Step::Arm,
                false,
                State::WaitingForRead,
            ),
            (
                "a read without the card",
                Step::Read { holds_card: false },
                true,
                State::WaitingForRead,
            ),
            (
                "a read with the card",
                Step::Read { holds_card: true },
                true,
                State::Ready,
            ),
            ("clear while not armed", Step::Clear, false, State::Ready),
            ("arm", Step::Arm, true, State::Armed),
            (
                "a read while armed",
                Step::Read { holds_card: true },
                true,
                State::Armed,
            ),
            ("clear", Step::Clear, true, State::Ready),
        ];
        for (name, step, moved, after) in cases {
            let did = match step {
                Step::Arm => fixture.transition(State::Ready, State::Armed),
                Step::Clear => fixture.transition(State::Armed, State::Ready),
                Step::Read { holds_card } => {
                    fixture.saw(holds_card);
                    true
                }
            };
            assert_eq!(did, moved, "{name}");
            assert_eq!(*fixture.state(), after, "{name}");
            assert_eq!(fixture.failing(), after == State::Armed, "{name}");
        }
    }
}
