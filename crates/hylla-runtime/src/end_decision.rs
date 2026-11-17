//! Whether Hylla may end an agent by itself, or must ask first.
//!
//! [`may_end_by_itself`](crate::end_decision::may_end_by_itself) decides only. It ends nothing,
//! and it reads no clock, database or setting: every value, the quiet time included, is an
//! argument the caller resolves and passes in [`EndFacts`](crate::end_decision::EndFacts).

use std::time::Duration;

use hylla_settings::FreshOrKept;

/// The verifier step of the agent's workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifierState {
    /// The workflow has no verifier step, so none must approve.
    NoneInWorkflow,
    /// The workflow's verifier approved the work.
    Approved,
    /// The workflow has a verifier, and it has not approved the work.
    NotApproved,
}

/// What the agent program's own prompt hook reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptHook {
    /// The program gives no hook, so nothing can say it waits at its prompt.
    NotProvided,
    /// The hook says the program waits at its prompt.
    WaitingAtPrompt,
    /// The hook says the program does not wait at its prompt.
    NotWaiting,
}

/// Everything the decision reads, each value resolved by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndFacts {
    /// Whether the agent is fresh or kept, as resolved for its type.
    pub fresh_or_kept: FreshOrKept,
    /// How many cards the agent holds.
    pub cards: u32,
    /// How many of the agent's cards are not closed.
    pub open_cards: u32,
    /// The verifier step, where the workflow has one.
    pub verifier: VerifierState,
    /// How long the agent's terminal has printed nothing.
    pub silent_for: Duration,
    /// The declared quiet time: a terminal silent this long or longer counts as quiet.
    pub quiet_after: Duration,
    /// What the agent program's prompt hook reports.
    pub prompt_hook: PromptHook,
    /// Whether the agent has said its work is done.
    pub said_done: bool,
}

/// Why Hylla must ask before ending the agent. The declared order is the order of the reasons in
/// [`EndDecision::Ask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskWhy {
    /// The agent is kept, so Hylla never ends it by itself.
    Kept,
    /// The agent holds no card. Whether such an agent may be ended by itself is not yet decided,
    /// so this takes the safe side and asks.
    NoCards,
    /// At least one of the agent's cards is not closed.
    CardOpen,
    /// The workflow's verifier has not approved the work.
    VerifierNotApproved,
    /// The terminal printed within the quiet time.
    TerminalNotSilent,
    /// The program gives no prompt hook, so it can never count as quiet.
    NoPromptHook,
    /// The prompt hook says the program does not wait at its prompt.
    NotAtPrompt,
}

/// The answer to "may Hylla end this agent by itself".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndDecision {
    /// Every condition holds and the agent said it is done: Hylla may end it.
    Yes,
    /// Ask a person first, naming every missing condition in [`AskWhy`]'s declared order.
    Ask(Vec<AskWhy>),
    /// Every condition holds, but the agent has not said it is done: ask the agent.
    AskTheAgent,
}

/// Decide whether Hylla may end the agent `facts` describes by itself.
///
/// Any missing condition gives [`EndDecision::Ask`] with every reason, whatever the agent said.
/// Only when none is missing does the agent's own word decide between [`EndDecision::Yes`] and
/// [`EndDecision::AskTheAgent`].
#[must_use]
pub fn may_end_by_itself(facts: &EndFacts) -> EndDecision {
    // Every match is exhaustive with no wildcard: a wildcard could let a new state pass to "yes".
    let kept = match facts.fresh_or_kept {
        FreshOrKept::Fresh => None,
        FreshOrKept::Kept => Some(AskWhy::Kept),
    };
    let no_cards = (facts.cards == 0).then_some(AskWhy::NoCards);
    let card_open = (facts.open_cards > 0).then_some(AskWhy::CardOpen);
    let verifier = match facts.verifier {
        VerifierState::NoneInWorkflow | VerifierState::Approved => None,
        VerifierState::NotApproved => Some(AskWhy::VerifierNotApproved),
    };
    let printed_lately = facts.silent_for < facts.quiet_after;
    let terminal = printed_lately.then_some(AskWhy::TerminalNotSilent);
    let hook = match facts.prompt_hook {
        PromptHook::WaitingAtPrompt => None,
        PromptHook::NotProvided => Some(AskWhy::NoPromptHook),
        PromptHook::NotWaiting => Some(AskWhy::NotAtPrompt),
    };

    let why: Vec<AskWhy> = [kept, no_cards, card_open, verifier, terminal, hook]
        .into_iter()
        .flatten()
        .collect();
    if !why.is_empty() {
        return EndDecision::Ask(why);
    }
    if facts.said_done {
        EndDecision::Yes
    } else {
        EndDecision::AskTheAgent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every condition present, the agent fresh and done: the one case that gives yes.
    fn all_present() -> EndFacts {
        EndFacts {
            fresh_or_kept: FreshOrKept::Fresh,
            cards: 2,
            open_cards: 0,
            verifier: VerifierState::Approved,
            silent_for: Duration::from_secs(90),
            quiet_after: Duration::from_secs(60),
            prompt_hook: PromptHook::WaitingAtPrompt,
            said_done: true,
        }
    }

    #[test]
    fn end_decision_all_present_and_fresh_gives_yes() {
        assert_eq!(may_end_by_itself(&all_present()), EndDecision::Yes);
    }

    #[test]
    fn end_decision_kept_gives_ask_kept_even_with_all_else_present() {
        let facts = EndFacts {
            fresh_or_kept: FreshOrKept::Kept,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::Kept])
        );
    }

    #[test]
    fn end_decision_kept_and_not_said_done_gives_ask_kept_not_ask_the_agent() {
        let facts = EndFacts {
            fresh_or_kept: FreshOrKept::Kept,
            said_done: false,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::Kept])
        );
    }

    #[test]
    fn end_decision_no_cards_gives_ask_no_cards() {
        let facts = EndFacts {
            cards: 0,
            open_cards: 0,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::NoCards])
        );
    }

    #[test]
    fn end_decision_an_open_card_gives_ask_card_open() {
        let facts = EndFacts {
            open_cards: 1,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::CardOpen])
        );
    }

    #[test]
    fn end_decision_a_verifier_not_approved_gives_ask() {
        let facts = EndFacts {
            verifier: VerifierState::NotApproved,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::VerifierNotApproved])
        );
    }

    #[test]
    fn end_decision_no_verifier_in_the_workflow_does_not_block_yes() {
        let facts = EndFacts {
            verifier: VerifierState::NoneInWorkflow,
            ..all_present()
        };
        assert_eq!(may_end_by_itself(&facts), EndDecision::Yes);
    }

    #[test]
    fn end_decision_a_terminal_that_printed_within_the_quiet_time_gives_ask() {
        let facts = EndFacts {
            silent_for: Duration::from_secs(59),
            quiet_after: Duration::from_secs(60),
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::TerminalNotSilent])
        );
    }

    #[test]
    fn end_decision_silence_exactly_at_the_quiet_time_counts_as_quiet() {
        let facts = EndFacts {
            silent_for: Duration::from_secs(60),
            quiet_after: Duration::from_secs(60),
            ..all_present()
        };
        assert_eq!(may_end_by_itself(&facts), EndDecision::Yes);
    }

    #[test]
    fn end_decision_a_program_with_no_prompt_hook_is_never_quiet_however_long_silent() {
        let facts = EndFacts {
            silent_for: Duration::from_secs(24 * 60 * 60),
            prompt_hook: PromptHook::NotProvided,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::NoPromptHook])
        );
    }

    #[test]
    fn end_decision_a_hook_that_says_not_at_prompt_gives_ask_not_at_prompt() {
        let facts = EndFacts {
            prompt_hook: PromptHook::NotWaiting,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::NotAtPrompt])
        );
    }

    #[test]
    fn end_decision_a_hook_at_prompt_alone_is_not_quiet_while_the_terminal_prints() {
        let facts = EndFacts {
            silent_for: Duration::from_secs(1),
            prompt_hook: PromptHook::WaitingAtPrompt,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::TerminalNotSilent])
        );
    }

    #[test]
    fn end_decision_a_silent_terminal_alone_is_not_quiet_while_the_hook_says_not_at_prompt() {
        let facts = EndFacts {
            silent_for: Duration::from_secs(600),
            prompt_hook: PromptHook::NotWaiting,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::NotAtPrompt])
        );
    }

    #[test]
    fn end_decision_not_said_done_alone_gives_ask_the_agent() {
        let facts = EndFacts {
            said_done: false,
            ..all_present()
        };
        assert_eq!(may_end_by_itself(&facts), EndDecision::AskTheAgent);
    }

    #[test]
    fn end_decision_not_said_done_and_an_open_card_gives_ask_not_ask_the_agent() {
        let facts = EndFacts {
            open_cards: 1,
            said_done: false,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![AskWhy::CardOpen])
        );
    }

    #[test]
    fn end_decision_several_missing_conditions_with_no_cards_name_every_reason_in_order() {
        let facts = EndFacts {
            fresh_or_kept: FreshOrKept::Kept,
            cards: 0,
            open_cards: 0,
            verifier: VerifierState::NotApproved,
            silent_for: Duration::from_secs(0),
            prompt_hook: PromptHook::NotProvided,
            said_done: false,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![
                AskWhy::Kept,
                AskWhy::NoCards,
                AskWhy::VerifierNotApproved,
                AskWhy::TerminalNotSilent,
                AskWhy::NoPromptHook,
            ])
        );
    }

    #[test]
    fn end_decision_several_missing_conditions_with_an_open_card_name_every_reason_in_order() {
        let facts = EndFacts {
            fresh_or_kept: FreshOrKept::Kept,
            cards: 3,
            open_cards: 2,
            verifier: VerifierState::NotApproved,
            silent_for: Duration::from_secs(0),
            prompt_hook: PromptHook::NotWaiting,
            said_done: false,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![
                AskWhy::Kept,
                AskWhy::CardOpen,
                AskWhy::VerifierNotApproved,
                AskWhy::TerminalNotSilent,
                AskWhy::NotAtPrompt,
            ])
        );
    }

    #[test]
    fn end_decision_inconsistent_card_counts_still_name_every_reason_in_order() {
        let facts = EndFacts {
            fresh_or_kept: FreshOrKept::Kept,
            cards: 0,
            open_cards: 1,
            verifier: VerifierState::NotApproved,
            silent_for: Duration::from_secs(0),
            prompt_hook: PromptHook::NotProvided,
            said_done: false,
            ..all_present()
        };
        assert_eq!(
            may_end_by_itself(&facts),
            EndDecision::Ask(vec![
                AskWhy::Kept,
                AskWhy::NoCards,
                AskWhy::CardOpen,
                AskWhy::VerifierNotApproved,
                AskWhy::TerminalNotSilent,
                AskWhy::NoPromptHook,
            ])
        );
    }
}
