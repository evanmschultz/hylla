//! Structural refusal of a template body that would place untrusted content
//! outside the fence (SPEC `INV-102`).
//!
//! The fence is TEXT IN THE BODY, so an editor may reword or replace the clause
//! freely; what may not change is the ARRANGEMENT. The decision is therefore
//! POSITIONAL over the markers [`crate::fence`] declares — a substring check on
//! our own phrasing would forbid exactly the rewording the fence contract
//! permits (DL-253 ruling 4).
//!
//! A failing body is refused before any string reaches a model, and never
//! repaired: production does not synthesise a fence a stored body does not
//! carry, because a fence the editor cannot see is one they will contradict
//! (DL-272).
//!
//! Reduces the injection surface; it does not close it.

use crate::fence::{CLAUSE_MARKER, HYLLA_DATA_CLOSE, HYLLA_DATA_OPEN, UNTRUSTED_SLOT, render_body};

use super::PromptError;

/// Renders `body` with `content` ONLY if every untrusted-slot occurrence is
/// enclosed: an opening marker before it, a closing marker after it, no closing
/// marker between that opening marker and the slot, and the clause marker ahead
/// of that opening marker.
///
/// A body declaring NO slot is refused as well: an enclosure predicate over zero
/// occurrences is vacuously true, so without this arm deleting the slot line
/// would become the way to obtain an unfenced prompt.
///
/// Refusal is [`PromptError::UnfencedContent`] naming the FIRST offending
/// occurrence by byte offset, so a caller branches on the variant and points at
/// the exact occurrence rather than matching message text.
///
/// ```
/// use hylla_llm::prompts::render::checked_render;
/// use hylla_llm::prompts::{CodeBlockKind, PromptKind, lookup};
///
/// let body = lookup(PromptKind::Code(CodeBlockKind::Function)).unwrap().body;
/// let out = checked_render(body, "fn f() {}").unwrap();
/// assert!(out.contains("⟪HYLLA_DATA⟫"));
/// assert!(out.contains("fn f() {}"));
/// // Editor-facing prose never reaches the model.
/// assert!(!out.contains("WHY THE FENCE"));
/// // A body that lost its fence is refused, not repaired.
/// assert!(checked_render("summarize ⟦HYLLA_CONTENT⟧", "fn f() {}").is_err());
/// ```
pub fn checked_render(body: &str, content: &str) -> Result<String, PromptError> {
    match unfenced_fault(body) {
        Some(fault) => Err(fault),
        None => Ok(render_body(body, content)),
    }
}

/// First enclosure violation in `body`, or `None` when every slot occurrence is
/// fenced. Occurrences are walked in body order because the first violation is
/// the one an editor fixes.
fn unfenced_fault(body: &str) -> Option<PromptError> {
    let clause = body.find(CLAUSE_MARKER);
    let mut occurrences = body.match_indices(UNTRUSTED_SLOT).peekable();
    if occurrences.peek().is_none() {
        return Some(PromptError::UnfencedContent {
            slot: UNTRUSTED_SLOT,
            offset: None,
        });
    }
    for (at, _) in occurrences {
        let fault = || {
            Some(PromptError::UnfencedContent {
                slot: UNTRUSTED_SLOT,
                offset: Some(at),
            })
        };
        // The nearest preceding opening marker is the only one that could
        // enclose this occurrence; an earlier one is already closed off.
        let Some(open) = body[..at].rfind(HYLLA_DATA_OPEN) else {
            return fault();
        };
        if clause.is_none_or(|clause| clause >= open) {
            return fault();
        }
        if body[open..at].contains(HYLLA_DATA_CLOSE) {
            return fault();
        }
        if !body[at + UNTRUSTED_SLOT.len()..].contains(HYLLA_DATA_CLOSE) {
            return fault();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four token kinds a body's arrangement is built from. Filler prose
    /// carries no marker bytes, so an arrangement index and a body byte offset
    /// order identically.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Tok {
        Clause,
        Open,
        Slot,
        Close,
    }

    const ALPHABET: [Tok; 4] = [Tok::Clause, Tok::Open, Tok::Slot, Tok::Close];

    /// Every arrangement of the four tokens up to length five, restricted to
    /// zero, one, two or three slot occurrences. Five is the shortest length at
    /// which one occurrence can be enclosed while a later one is not, so a
    /// shallower grid cannot tell a per-occurrence check from a first-occurrence
    /// check.
    ///
    /// GENERATED, not enumerated: a first-occurrence-only check, a
    /// refuse-every-multi-slot check and a bare marker-presence check all sit
    /// inside this grid by construction rather than by having been anticipated.
    /// BOUNDARY: it ranges over ARRANGEMENTS of the declared tokens only — not
    /// adversarial Unicode, not nesting deeper than the generated length, not
    /// markers a user redefines to collide with filler.
    fn grid() -> Vec<Vec<Tok>> {
        let mut all = Vec::new();
        for len in 1..=5 {
            let mut level: Vec<Vec<Tok>> = vec![Vec::new()];
            for _ in 0..len {
                let mut next = Vec::new();
                for prefix in &level {
                    for tok in ALPHABET {
                        let mut extended = prefix.clone();
                        extended.push(tok);
                        next.push(extended);
                    }
                }
                level = next;
            }
            all.extend(level.into_iter().filter(|a| slots(a).len() <= 3));
        }
        all
    }

    fn slots(arrangement: &[Tok]) -> Vec<usize> {
        arrangement
            .iter()
            .enumerate()
            .filter(|(_, tok)| **tok == Tok::Slot)
            .map(|(i, _)| i)
            .collect()
    }

    fn body_of(arrangement: &[Tok]) -> String {
        let mut body = String::from("editor prose the model never sees\n");
        for (i, tok) in arrangement.iter().enumerate() {
            body.push_str(match tok {
                Tok::Clause => CLAUSE_MARKER,
                Tok::Open => HYLLA_DATA_OPEN,
                Tok::Slot => UNTRUSTED_SLOT,
                Tok::Close => HYLLA_DATA_CLOSE,
            });
            body.push_str(&format!("\nfiller segment {i}\n"));
        }
        body
    }

    /// The specification, restated over the generated arrangement. Not a
    /// reimplementation: production must decide this for user text it has never
    /// seen, this decides it for a token sequence the test built itself.
    fn slot_enclosed(arrangement: &[Tok], slot: usize) -> bool {
        let Some(open) = arrangement[..slot].iter().rposition(|t| *t == Tok::Open) else {
            return false;
        };
        let Some(clause) = arrangement.iter().position(|t| *t == Tok::Clause) else {
            return false;
        };
        clause < open
            && !arrangement[open..slot].contains(&Tok::Close)
            && arrangement[slot + 1..].contains(&Tok::Close)
    }

    fn expected_ok(arrangement: &[Tok]) -> bool {
        let slots = slots(arrangement);
        !slots.is_empty() && slots.iter().all(|s| slot_enclosed(arrangement, *s))
    }

    /// Byte offset of the first offending occurrence, or `None` when the body
    /// declares no slot at all.
    fn expected_offset(arrangement: &[Tok], body: &str) -> Option<usize> {
        let slots = slots(arrangement);
        let nth = slots.iter().position(|s| !slot_enclosed(arrangement, *s))?;
        body.match_indices(UNTRUSTED_SLOT)
            .nth(nth)
            .map(|(at, _)| at)
    }

    #[test]
    fn generated_bodies_render_exactly_when_every_slot_is_enclosed() {
        let mut multi_offender_refusals = 0usize;
        for arrangement in grid() {
            let body = body_of(&arrangement);
            let verdict = checked_render(&body, "UNTRUSTED-PAYLOAD");
            assert_eq!(
                verdict.is_ok(),
                expected_ok(&arrangement),
                "verdict disagrees with the enclosure specification for {arrangement:?}"
            );
            let Err(err) = verdict else { continue };
            let PromptError::UnfencedContent { slot, offset } = err else {
                panic!(
                    "refusal must be the unfenced-content variant, got {err:?} for {arrangement:?}"
                )
            };
            assert_eq!(slot, UNTRUSTED_SLOT, "payload must name the slot");
            assert_eq!(
                offset,
                expected_offset(&arrangement, &body),
                "payload must carry the FIRST offending occurrence's byte offset for {arrangement:?}"
            );
            if slots(&arrangement)
                .iter()
                .filter(|s| !slot_enclosed(&arrangement, **s))
                .count()
                > 1
            {
                multi_offender_refusals += 1;
            }
        }
        assert!(
            multi_offender_refusals > 0,
            "grid must contain refusals with two or more offending occurrences at distinct offsets"
        );
    }
}
