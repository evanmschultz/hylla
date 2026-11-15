import type { BoardCopy } from "@/lib/boardSync";
import type { KanbanCard, KanbanFreeCard } from "@/lib/hylla";
import { historyApart } from "@/lib/hylla";
import { keptCard } from "@/lib/keptCard";

/** A card as a read holds it: a board's own card or a run's card. */
export type WholeCard = KanbanFreeCard | KanbanCard;

/** Which state of a card a read holds: a board card's version, a run card's last write. */
export function stamp(c: WholeCard): string {
  return "version" in c ? `version ${c.version}` : `write ${c.updated_seq}`;
}

/**
 * Whether a whole read is current to a light card: the same state, and the
 * same touched number, which moves with every write to the card, its
 * thread, its files and its receipts. A card without one is never current.
 */
export function currentTo(whole: WholeCard, light: WholeCard): boolean {
  return (
    stamp(whole) === stamp(light) &&
    whole.touched_seq !== undefined &&
    whole.touched_seq === light.touched_seq
  );
}

/**
 * Card `c` from the light list with its whole read `w` laid in. `unconfirmed`
 * says the read is a kept thread not known to be current. Each part equal to
 * the card shown before, `held`, is `held`'s own (`keptCard`).
 */
export function laidOver<T extends WholeCard>(
  w: T,
  c: T,
  unconfirmed: boolean,
  held?: T,
): T {
  return keptCard(held, laid(w, c, unconfirmed));
}

function laid<T extends WholeCard>(w: T, c: T, unconfirmed: boolean): T {
  if (
    !unconfirmed &&
    stamp(w) === stamp(c) &&
    !(
      w.touched_seq !== undefined &&
      c.touched_seq !== undefined &&
      w.touched_seq !== c.touched_seq
    )
  )
    return { ...w, position: c.position };
  return {
    ...c,
    questions: w.questions,
    comments: w.comments,
    history: w.history,
    thread_held: w.thread_held,
    thread_stale: true,
  };
}

/** Every entry a card lists, by id. */
function entryIds(c: WholeCard): string[] {
  return [
    ...c.comments.map((e) => e.id),
    ...c.questions.flatMap((q) => [q.id, ...q.answers.map((a) => a.id)]),
    ...c.outcomes.map((e) => e.id),
  ];
}

/**
 * Whether `kept` holds an entry the board's card no longer lists. An entry
 * goes only with its card (`lostThread` in `KanbanCardDetail.tsx`), so the
 * card is being deleted: shown, the kept thread would hold what is gone.
 */
export function lostEntries(kept: WholeCard, now: WholeCard): boolean {
  const listed = new Set(entryIds(now));
  return entryIds(kept).some((id) => !listed.has(id));
}

/**
 * `copy` with every card's history apart from its comments: a copy saved
 * before the desktop kept them apart holds its board-change lines among the
 * comments of every card not changed since, and the client's reads never
 * pass through it.
 */
export function historyApartIn(copy: BoardCopy): BoardCopy {
  const each = <T extends WholeCard>(
    cards: Record<string, T>,
  ): Record<string, T> =>
    Object.fromEntries(
      Object.entries(cards).map(([id, c]) => [id, historyApart(c)]),
    );
  return { ...copy, free: each(copy.free), runCards: each(copy.runCards) };
}

/**
 * Whether a light card reads differently from the one held before. Its seq
 * moves with every write to it; a decision the desktop holds before the
 * card's own row does changes its column, body and answers with no write, so
 * those are compared too.
 */
export function readsDifferently(was: WholeCard, now: WholeCard): boolean {
  const answers = (c: WholeCard): string =>
    c.questions.map((q) => `${q.id}:${q.answers.length}`).join(",");
  // A run's card carries no body of its own.
  const body = (c: WholeCard): string | null => ("body" in c ? c.body : null);
  return (
    was.touched_seq !== now.touched_seq ||
    was.column !== now.column ||
    body(was) !== body(now) ||
    answers(was) !== answers(now)
  );
}

/**
 * Whether the board's light card still reads as it did when a thread was
 * kept. A receipt moves the touched number too, so it costs a spare read,
 * never a missed change.
 */
export function unchangedSince(was: WholeCard, now: WholeCard): boolean {
  return (
    currentTo(was, now) &&
    !readsDifferently(was, now) &&
    entryIds(was).join("\n") === entryIds(now).join("\n")
  );
}
