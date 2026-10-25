/**
 * The "@" picker (DL-681): typing "@" at the start of a word offers who the
 * text may go to, and a pick adds them as a recipient and writes a mention,
 * a person link the item holds beside its text. Nothing is ever read out of
 * the text: an "@" not picked is plain text.
 *
 * It never takes focus or a key it does not use. The box keeps focus and its
 * caret, and names the chosen row with `aria-activedescendant`, so a phone's
 * keyboard stays up; the list closes on the first key that matches no one,
 * and typing goes on in the box as if it had never opened.
 */

import { useTap } from "@/modules/terminal/lib/useTap";
import { type ReactElement, useEffect, useRef } from "react";
import { type Aliases, currentName } from "./recipients";

/**
 * Whether an "@" at `at` in `text` starts a word: at the text's start, or
 * after a space or an opening mark. Never inside a word or an address, so
 * `a@b.c` and `https://x/@y` never open the list.
 */
export function startsWord(text: string, at: number): boolean {
  if (at === 0) return true;
  return !/[\p{L}\p{N}_.\-@/:]/u.test(text[at - 1] ?? "");
}

/**
 * Whether going from `prev` to `next` was one "@" typed at the start of a
 * word, the caret now after it. Pasted text, or an "@" an input method
 * composes, is not a typed key.
 */
export function opensMention(
  prev: string,
  next: string,
  caret: number,
): boolean {
  return (
    next.length === prev.length + 1 &&
    caret >= 1 &&
    next[caret - 1] === "@" &&
    next.slice(0, caret - 1) + next.slice(caret) === prev &&
    startsWord(next, caret - 1)
  );
}

/**
 * The name typed after the "@" at `at`, up to the caret; `null` once the "@"
 * is gone, the caret has left it, or what is typed can be no board name.
 */
export function mentionQuery(
  text: string,
  at: number,
  caret: number,
): string | null {
  if (text[at] !== "@" || caret < at + 1) return null;
  const typed = text.slice(at + 1, caret);
  return /^[A-Za-z0-9._-]*$/.test(typed) ? typed : null;
}

/**
 * The names in `choices` that `query` may mean, case-blind: those it starts
 * first, then those holding it, then those an older name of theirs holds
 * (`aliases`), each once, in the order offered.
 */
export function mentionMatches(
  choices: readonly string[],
  aliases: Aliases,
  query: string,
): string[] {
  const q = query.toLowerCase();
  const olderNames = (name: string): string[] =>
    Object.keys(aliases).filter(
      (old) => currentName(old, { aliases }) === name && old !== name,
    );
  const rank = (name: string): number | null => {
    const n = name.toLowerCase();
    if (n.startsWith(q)) return 0;
    if (n.includes(q)) return 1;
    if (olderNames(name).some((o) => o.toLowerCase().includes(q))) return 2;
    return null;
  };
  return choices
    .map((name, i) => ({ name, i, at: rank(name) }))
    .filter((r): r is { name: string; i: number; at: number } => r.at !== null)
    .sort((a, b) => a.at - b.at || a.i - b.i)
    .map((r) => r.name);
}

/** The id of the row for `name` in the list `listId`. */
export function mentionOptionId(listId: string, index: number): string {
  return `${listId}-${index}`;
}

function MentionOption({
  id,
  name,
  active,
  phone,
  onPick,
}: {
  id: string;
  name: string;
  active: boolean;
  phone: boolean;
  onPick: (name: string) => void;
}): ReactElement {
  const tap = useTap(() => onPick(name));
  return (
    // The box owns keyboard selection; touch must not wait for WebKit's click.
    // biome-ignore lint/a11y/useKeyWithClickEvents: chosen by the box's keys, through aria-activedescendant.
    <div
      id={id}
      role="option"
      tabIndex={-1}
      aria-selected={active}
      data-mention-name={name}
      onMouseDown={(e) => e.preventDefault()}
      {...tap}
      className={`flex cursor-pointer items-center rounded-xl px-3 text-body aria-selected:bg-accent aria-selected:text-accent-foreground ${phone ? "min-h-12" : "min-h-9"}`}
    >
      <span className="min-w-0 [overflow-wrap:anywhere]">{name}</span>
    </div>
  );
}

/**
 * The list of names under the box. A press keeps focus in the box, so the
 * phone's keyboard stays, and picks on its click.
 */
export function MentionList({
  id,
  names,
  active,
  phone,
  listMax,
  onPick,
}: {
  id: string;
  names: readonly string[];
  active: number;
  phone: boolean;
  listMax: number | null;
  onPick: (name: string) => void;
}): ReactElement {
  // Focus stays in the box, so the browser never scrolls the chosen row into
  // sight as it would a focused one: a row an arrow chose below a long list's
  // fold is brought in here, or a keyboard picks a name it cannot see. Only
  // on a move, so opening the list never scrolls the page under it.
  const shownActive = useRef(active);
  useEffect(() => {
    if (shownActive.current === active) return;
    shownActive.current = active;
    document
      .getElementById(mentionOptionId(id, active))
      ?.scrollIntoView?.({ block: "nearest" });
  }, [id, active]);
  return (
    <div
      data-mention-picker=""
      className="rounded-2xl border bg-popover text-popover-foreground"
    >
      <div
        id={id}
        role="listbox"
        aria-label="Who to mention"
        className="max-h-72 overflow-y-auto overscroll-contain p-1"
        style={
          listMax === null
            ? undefined
            : { maxHeight: `min(18rem, ${listMax}px)` }
        }
      >
        {names.map((name, i) => (
          <MentionOption
            key={name}
            id={mentionOptionId(id, i)}
            name={name}
            active={i === active}
            phone={phone}
            onPick={onPick}
          />
        ))}
      </div>
    </div>
  );
}
