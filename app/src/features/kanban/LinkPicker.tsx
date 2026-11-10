/**
 * The `[[` picker and its line chooser (DL-644 items 3, 4 and 7), one mode
 * at a time: File, Card or Comment (DL-687). People are picked with "@",
 * never here. A comment is picked inside its card, as lines are inside a
 * file.
 *
 * The query lives in cmdk's own combobox, so its keys and its ARIA are
 * cmdk's: the composer's box only says it has a list to offer. Picking
 * writes a plain Markdown link whose href names a key in the item's
 * `links`; the meaning is in `links`, never in the words (DL-650).
 */

import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import type {
  HyllaClient,
  LinkCandidate,
  LinkCandidates,
  LinkMode,
  LinkProbe,
  LinkRequest,
  LinkRequestTarget,
} from "@/lib/hylla";
import {
  Comment01Icon,
  File01Icon,
  Note01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type Dispatch,
  type KeyboardEvent,
  type ReactElement,
  type SetStateAction,
  type TouchEvent,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

/**
 * What a composer that links needs from its caller. A card being written on
 * comes with its title, so a link to one of its own comments names it.
 */
export type ComposerLinking = {
  /** The links picked into the text so far. */
  links: LinkRequest[];
  setLinks: Dispatch<SetStateAction<LinkRequest[]>>;
  /** The column a new card is made in, which decides private cards. */
  column?: string;
} & (
  | {
      /** The card being written on. */
      cardId: string;
      /** Its title, as a link to one of its own comments names it. */
      cardTitle: string;
    }
  | {
      /** A new card being written: there is no card yet. */
      cardId?: undefined;
      cardTitle?: undefined;
    }
);

/** The most one page asks for; the page still says how many match. */
const PAGE_LIMIT = 50;

/**
 * How long, in ms, the query must rest before it is asked: a burst of keys
 * asks once, for the words it ends on, and a person reads no lag.
 */
export const QUERY_REST_MS = 160;

/**
 * Whether going from `prev` to `next` was one `[` typed right after
 * another, the caret now after both.
 */
export function opensPicker(
  prev: string,
  next: string,
  caret: number,
): boolean {
  return (
    next.length === prev.length + 1 &&
    caret >= 2 &&
    next.slice(caret - 2, caret) === "[[" &&
    next.slice(0, caret - 1) + next.slice(caret) === prev
  );
}

/**
 * The links whose key the text still points at. A link the person deleted
 * or undid out of the text is not sent, so it attaches no file.
 */
export function linksInText(
  text: string,
  links: readonly LinkRequest[],
): LinkRequest[] {
  return links.filter((l) => text.includes(`](./ref/${l.key})`));
}

/**
 * The first `r<n>` neither a link in `links` nor the text holds: a key the
 * text still names, its link lost, would send its label to the new target.
 */
export function nextKey(links: readonly LinkRequest[], text: string): string {
  const taken = new Set(links.map((l) => l.key));
  let n = 1;
  while (taken.has(`r${n}`) || text.includes(`](./ref/r${n})`)) n++;
  return `r${n}`;
}

/** `label` safe inside a Markdown link's brackets. */
function bracketSafe(label: string): string {
  return label.replace(/[\\[\]]/g, (c) => `\\${c}`);
}

/** The Markdown a pick writes. */
export function linkMarkdown(label: string, key: string): string {
  return `[${bracketSafe(label)}](./ref/${key})`;
}

/**
 * Replaces `from`..`to` in `box` with `insert` as one typed edit, so one
 * Undo takes it out, and leaves the caret after it.
 */
export function putInBox(
  box: HTMLTextAreaElement,
  from: number,
  to: number,
  insert: string,
): string {
  box.setSelectionRange(from, to);
  const typed =
    typeof document.execCommand === "function" &&
    document.activeElement === box &&
    document.execCommand("insertText", false, insert);
  if (!typed) box.setRangeText(insert, from, to, "end");
  const end = from + insert.length;
  box.setSelectionRange(end, end);
  return box.value;
}

const ENTRY_WORD: Record<string, string> = {
  comment: "Comment",
  question: "Question",
  answer: "Reply",
  outcome: "Outcome",
};

function baseName(path: string): string {
  return path.split("/").pop() || path;
}

/** A card's title as a pick names it. */
function cardWords(title: string): string {
  return title.trim() === "" ? "Untitled card" : title;
}

/** The words a picked target is written with. */
function labelOf(c: LinkCandidate): string {
  switch (c.kind) {
    case "file":
      return baseName(c.relative);
    case "card":
      return cardWords(c.title);
    case "comment":
      return `${ENTRY_WORD[c.entry] ?? "Comment"} by ${c.author}`;
  }
}

function rowValue(c: LinkCandidate): string {
  return c.kind === "file" ? `file:${c.path}` : `${c.kind}:${c.id}`;
}

/** The modes, in the order the tab row shows them and a swipe moves. */
const MODES: { mode: LinkMode; word: string; empty: string }[] = [
  { mode: "file", word: "File", empty: "No file matches." },
  { mode: "card", word: "Card", empty: "No card matches." },
  { mode: "comment", word: "Comment", empty: "No comment matches." },
];

/** The mode `by` steps from `mode`, stopping at either end. */
function stepMode(mode: LinkMode, by: number): LinkMode {
  const at = MODES.findIndex((m) => m.mode === mode);
  const next = Math.min(MODES.length - 1, Math.max(0, at + by));
  return MODES[next]?.mode ?? mode;
}

/** How far a finger must move across, px, for a swipe to change the mode. */
const SWIPE_PX = 60;

/** The look the app's other focus rings use (`LinkRow`'s chips). */
const RING = "focus-visible:outline-2 focus-visible:outline-ring";

function Mark({ icon }: { icon: typeof File01Icon }): ReactElement {
  return (
    <HugeiconsIcon
      icon={icon}
      size={16}
      strokeWidth={2}
      aria-hidden="true"
      className="shrink-0"
    />
  );
}

function Row({
  c,
  phone,
  busy,
  onPick,
}: {
  c: LinkCandidate;
  phone: boolean;
  busy: boolean;
  onPick: (c: LinkCandidate) => void;
}): ReactElement {
  const icon =
    c.kind === "file"
      ? File01Icon
      : c.kind === "card"
        ? Note01Icon
        : Comment01Icon;
  // A file by its name, its folder beside it: a whole path in a narrow list
  // broke the name mid-word.
  const detail =
    c.kind === "file"
      ? c.relative.slice(0, -baseName(c.relative).length).replace(/\/$/, "")
      : c.kind === "card"
        ? c.column
        : c.first_line;
  return (
    <CommandItem
      value={rowValue(c)}
      data-link-row={rowValue(c)}
      onSelect={() => onPick(c)}
      aria-busy={busy || undefined}
      className={`${phone ? "min-h-12" : "min-h-9 py-1"} aria-busy:cursor-progress`}
    >
      <Mark icon={icon} />
      <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
        {/* Breaks between words, as the link row's names do; a word breaks
            only when it is wider than the list. */}
        <span className="min-w-0 [overflow-wrap:break-word]">{labelOf(c)}</span>
        {detail !== null && detail !== "" && (
          <span className="min-w-0 text-small text-muted-foreground [overflow-wrap:break-word]">
            {detail}
          </span>
        )}
      </span>
    </CommandItem>
  );
}

/** The words an error carries, or a plain line when it carries none. */
function wordsOf(e: unknown): string {
  return e instanceof Error && e.message !== ""
    ? e.message
    : "That did not work, and the app could not say why.";
}

type Probed =
  | { kind: "reading" }
  | { kind: "read"; probe: LinkProbe }
  | { kind: "refused"; words: string };

/** Picks lines of one file before it is linked (DL-644 item 4). */
function LineChooser({
  client,
  file,
  phone,
  onLink,
  onBack,
}: {
  client: HyllaClient;
  file: Extract<LinkCandidate, { kind: "file" }>;
  phone: boolean;
  onLink: (label: string, target: LinkRequestTarget) => void;
  onBack: () => void;
}): ReactElement {
  const id = useId();
  const name = baseName(file.relative);
  const [probed, setProbed] = useState<Probed>({ kind: "reading" });
  const [first, setFirst] = useState("");
  const [last, setLast] = useState("");
  const [wrong, setWrong] = useState<string | null>(null);
  const firstField = useRef<HTMLInputElement | null>(null);
  const back = useRef<HTMLButtonElement | null>(null);
  useEffect(() => {
    let live = true;
    client.linkProbe(file.path).then(
      (probe) => live && setProbed({ kind: "read", probe }),
      (e: unknown) => live && setProbed({ kind: "refused", words: wordsOf(e) }),
    );
    return () => {
      live = false;
    };
  }, [client, file.path]);
  // In the commit that draws the fields: until it moves, focus is in the
  // search box, hidden behind them, and a key pressed meanwhile goes there.
  useLayoutEffect(() => {
    if (probed.kind === "read") firstField.current?.focus();
    else if (probed.kind === "refused") back.current?.focus();
  }, [probed.kind]);

  const link = (): void => {
    if (probed.kind !== "read") return;
    const count = probed.probe.lines;
    const s = first.trim() === "" ? null : Number(first);
    const e = last.trim() === "" ? null : Number(last);
    if (s === null && e === null) {
      onLink(name, { kind: "file", path: file.path });
      return;
    }
    const start = s ?? e ?? 0;
    const end = e ?? s ?? 0;
    if (
      !Number.isInteger(start) ||
      !Number.isInteger(end) ||
      start < 1 ||
      end > count
    ) {
      setWrong(`This file has lines 1 to ${count}.`);
      return;
    }
    if (start > end) {
      setWrong("The first line must come before the last.");
      return;
    }
    onLink(start === end ? `${name} L${start}` : `${name} L${start}–${end}`, {
      kind: "file",
      path: file.path,
      lines: { start, end },
    });
  };
  // Return in a line field links; it never sends the item the box is in.
  const onFieldKey = (e: KeyboardEvent<HTMLInputElement>): void => {
    if (e.key === "Enter") {
      e.preventDefault();
      link();
    }
  };
  const field = phone ? "min-h-11" : "";
  const backButton = (
    <Button
      ref={back}
      type="button"
      variant="outline"
      size={phone ? "touch" : "default"}
      onClick={onBack}
    >
      Back
    </Button>
  );

  if (probed.kind === "reading") {
    return (
      <p role="status" className="px-3 py-2 text-body text-muted-foreground">
        Reading {name}…
      </p>
    );
  }
  if (probed.kind === "refused") {
    return (
      <div className="flex flex-col gap-2 p-2">
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {probed.words}
        </p>
        <div>{backButton}</div>
      </div>
    );
  }
  const { probe } = probed;
  return (
    <fieldset className="flex min-w-0 flex-col gap-2 p-2">
      <legend className="float-left mb-2 w-full text-label font-bold">
        Lines of {name}
      </legend>
      {probe.place === "untracked" && (
        <p className="text-body">
          Not committed. If this file changes, this link can't show these lines.
          Commit it to keep them.
        </p>
      )}
      {probe.place === "copied_in" && (
        <p className="text-body">Copied in: it is outside the project.</p>
      )}
      {probe.commit !== undefined && (
        <p className="text-body">
          {`Pinned to commit ${probe.commit.slice(0, 7)} on ${probe.branch}.`}
        </p>
      )}
      {probe.uncommitted_edits && (
        <p className="text-body">
          Your uncommitted edits are not in this link.
        </p>
      )}
      <p className="text-small text-muted-foreground">
        Adds to this card's files. It has {probe.lines}{" "}
        {probe.lines === 1 ? "line" : "lines"}; leave both empty for the whole
        file.
      </p>
      <div className="flex flex-wrap items-end gap-3">
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-first`}>First line</Label>
          <Input
            ref={firstField}
            id={`${id}-first`}
            type="number"
            inputMode="numeric"
            min={1}
            max={probe.lines}
            value={first}
            onChange={(e) => {
              setFirst(e.target.value);
              setWrong(null);
            }}
            onKeyDown={onFieldKey}
            className={`w-28 ${field}`}
          />
        </div>
        <div className="flex flex-col gap-1">
          <Label htmlFor={`${id}-last`}>Last line</Label>
          <Input
            id={`${id}-last`}
            type="number"
            inputMode="numeric"
            min={1}
            max={probe.lines}
            value={last}
            onChange={(e) => {
              setLast(e.target.value);
              setWrong(null);
            }}
            onKeyDown={onFieldKey}
            className={`w-28 ${field}`}
          />
        </div>
      </div>
      {wrong !== null && (
        <p
          role="alert"
          data-tone="error"
          className="text-body text-destructive"
        >
          {wrong}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button type="button" size={phone ? "touch" : "default"} onClick={link}>
          Link these lines
        </Button>
        {backButton}
      </div>
    </fieldset>
  );
}

/**
 * The picker under the composer's box. `onPick` gets the words and target
 * of what was picked; `onClose` the query, to keep as text after `[[`.
 * `listMax`, px, is the room its caller leaves the list, which never grows
 * past its own cap for it.
 */
export function LinkPicker({
  client,
  linking,
  phone,
  onPick,
  onClose,
  listMax = null,
}: {
  client: HyllaClient;
  linking: ComposerLinking;
  phone: boolean;
  onPick: (label: string, target: LinkRequestTarget) => void;
  onClose: (query: string) => void;
  listMax?: number | null;
}): ReactElement {
  const [query, setQuery] = useState("");
  // `q` is the query the page answers, which the box may have moved past;
  // `k` the list it is of, a mode and, in Comment mode, the card picked.
  const [shown, setPage] = useState<{
    n: number;
    q: string;
    k: string;
    page: LinkCandidates;
  } | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [file, setFile] = useState<Extract<
    LinkCandidate,
    { kind: "file" }
  > | null>(null);
  // Rows refused at the pick, as a card archived since the list was asked.
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set());
  const input = useRef<HTMLInputElement | null>(null);
  const { cardId, column } = linking;
  // One mode at a time (DL-687 item 2); Card first, which needs no project.
  const [mode, setModeShown] = useState<LinkMode>("card");
  // In Comment mode, the card whose comments are listed, once picked; until
  // then the list is of cards (DL-687 item 3).
  const [inCard, setInCard] = useState<{ id: string; title: string } | null>(
    null,
  );
  const tabs = useRef<Map<LinkMode, HTMLButtonElement>>(new Map());
  const setMode = (next: LinkMode, focusTab = false): void => {
    if (next !== mode) {
      setModeShown(next);
      setInCard(null);
      setGone(new Set());
      setRefused(null);
    }
    if (focusTab) tabs.current.get(next)?.focus();
  };
  const ask = useCallback(
    (q: string, cursor?: number) =>
      client.linkCandidates({
        // Comment mode lists cards until one is picked, then its comments.
        mode: mode === "comment" && inCard === null ? "card" : mode,
        ...(mode === "comment" && inCard !== null
          ? { in_card: inCard.id }
          : {}),
        ...(cardId === undefined ? {} : { card_id: cardId }),
        ...(cardId === undefined && column !== undefined ? { column } : {}),
        query: q,
        ...(cursor === undefined ? {} : { cursor }),
        limit: PAGE_LIMIT,
      }),
    [client, cardId, column, mode, inCard],
  );
  const listKey = `${mode}:${inCard?.id ?? ""}`;
  // A page of another list is never shown under this one's tab.
  const page = shown !== null && shown.k === listKey ? shown.page : null;
  // Only the newest ask's answer is shown.
  const asked = useRef(0);
  // The list the last ask was of: a new list is asked at once, and only
  // typing in the same list waits for the query to rest.
  const askedOf = useRef<typeof ask | null>(null);
  // The ask waiting for the query to rest, so a Return can send it at once.
  const resting = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The words and list the newest ask was for: a Return on a stale list
  // asks again only when no ask for its own words is on its way.
  const sentFor = useRef<{ q: string; k: string } | null>(null);
  // A Return pressed before the list for its words landed. It picks once
  // that list lands, and is dropped if the words or the list change first.
  const [pendingReturn, setPendingReturn] = useState<{
    q: string;
    k: string;
  } | null>(null);
  const send = (q: string): void => {
    if (resting.current !== null) {
      clearTimeout(resting.current);
      resting.current = null;
    }
    const n = ++asked.current;
    const k = listKey;
    sentFor.current = { q, k };
    ask(q).then(
      (p) => {
        if (n !== asked.current) return;
        setPage({ n, q, k, page: p });
        setFailed(null);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        setFailed(wordsOf(e));
        // The alert says why; a Return waiting on this list has none to pick.
        setPendingReturn(null);
      },
    );
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: `listKey` and `send` change with `ask`.
  useEffect(() => {
    if (askedOf.current !== ask) {
      askedOf.current = ask;
      send(query);
      return;
    }
    resting.current = setTimeout(() => {
      resting.current = null;
      send(query);
    }, QUERY_REST_MS);
    return () => {
      if (resting.current !== null) clearTimeout(resting.current);
      resting.current = null;
    };
  }, [ask, query]);
  const [loadingMore, setLoadingMore] = useState(false);
  const showMore = (): void => {
    const from = shown;
    if (from === null || from.page.next === undefined || loadingMore) return;
    setLoadingMore(true);
    ask(query, from.page.next).then(
      (p) => {
        setLoadingMore(false);
        // Only onto the list it follows: a new query asked meanwhile wins.
        setPage((s) =>
          s === null || s.n !== from.n || from.n !== asked.current
            ? s
            : { ...s, page: { ...p, items: [...s.page.items, ...p.items] } },
        );
      },
      (e: unknown) => {
        setLoadingMore(false);
        setFailed(wordsOf(e));
      },
    );
  };

  // cmdk chooses its first row as the query changes, before the page for
  // that query lands; once it has, a choice no longer on the list is moved
  // to the first row, by cmdk's own Home key, so Return picks what is seen
  // and the combobox names it. A row refused at the pick leaves the list too.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs as the rows shown change.
  useLayoutEffect(() => {
    const field = input.current;
    if (shown === null || field === null) return;
    const active = field.getAttribute("aria-activedescendant");
    const list = document.getElementById(
      field.getAttribute("aria-controls") ?? "",
    );
    const row = active === null ? null : document.getElementById(active);
    if (row !== null && list?.contains(row)) return;
    field.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Home", bubbles: true }),
    );
  }, [shown, gone]);

  // Back from the line chooser, focus is the list's again, on the row that
  // opened it. The list stays drawn, hidden, while the chooser shows: drawn
  // anew, cmdk chose a row without naming it in `aria-activedescendant`, and
  // Return did nothing.
  const wasChoosing = useRef(false);
  useLayoutEffect(() => {
    if (file === null && wasChoosing.current) input.current?.focus();
    wasChoosing.current = file !== null;
  }, [file]);

  // What the pick refused, said where the list's own failure is.
  const [refused, setRefused] = useState<string | null>(null);
  // The card being read before it is linked. The ref answers a second
  // Return in the same tick, before the state has drawn.
  const [checking, setChecking] = useState<LinkCandidate | null>(null);
  const reading = useRef(false);
  // A read that lands after the picker closed must link nothing: the person
  // left, and the box's caret may be anywhere now.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const pick = (c: LinkCandidate): void => {
    if (reading.current) return;
    setRefused(null);
    if (c.kind === "file") {
      setFile(c);
      return;
    }
    if (c.kind === "comment") {
      // The link names both, in its words as in its data.
      const on = inCard === null ? "" : ` on ${cardWords(inCard.title)}`;
      onPick(`${labelOf(c)}${on}`, { kind: "comment", id: c.id });
      return;
    }
    // In Comment mode a card opens its comments, as a file opens its lines.
    if (mode === "comment") {
      openCard({ id: c.id, title: c.title });
      return;
    }
    // Read now: the list was asked before, and a card archived since would
    // be linked to a place the reader cannot go.
    reading.current = true;
    setChecking(c);
    client
      .kanbanCard(c.id)
      .then(
        (read) => {
          if (!mounted.current) return;
          if (read.card !== null || read.free_card?.archived === false) {
            onPick(labelOf(c), { kind: "card", id: c.id });
            return;
          }
          setGone((was) => new Set(was).add(rowValue(c)));
          setRefused("That card is no longer on the board. Pick another.");
        },
        (e: unknown) => {
          if (mounted.current) setRefused(wordsOf(e));
        },
      )
      .finally(() => {
        reading.current = false;
        if (mounted.current) setChecking(null);
      });
  };

  // Escape goes back from the line chooser, or from a card's comments, to the
  // list, and closes the list. The card under the box closes on Escape too;
  // this one is the picker's.
  const onEscape = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    if (file !== null) setFile(null);
    else if (inCard !== null) backToCards();
    else onClose(query);
  };
  const backToCards = (): void => {
    setInCard(null);
    input.current?.focus();
  };
  // Into a card's comments with the search emptied: the words that found the
  // card name the card, not the comment wanted in it.
  const openCard = (card: { id: string; title: string }): void => {
    setInCard(card);
    setQuery("");
    setRefused(null);
  };
  // The rows on screen answer an older query, or another list, until the new
  // page lands.
  const searching =
    shown !== null &&
    (shown.q !== query || shown.k !== listKey) &&
    failed === null;
  // The tab row's keys, as tabs take them: the arrows, Home and End move the
  // mode and its tab takes focus.
  const onTabKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const to =
      e.key === "ArrowLeft"
        ? stepMode(mode, -1)
        : e.key === "ArrowRight"
          ? stepMode(mode, 1)
          : e.key === "Home"
            ? MODES[0]?.mode
            : e.key === "End"
              ? MODES[MODES.length - 1]?.mode
              : undefined;
    if (to === undefined) return;
    e.preventDefault();
    setMode(to, true);
  };
  // On the phone a swipe across the picker moves between the modes; one
  // mostly down the list is a scroll, and changes nothing.
  const swipeFrom = useRef<{ x: number; y: number } | null>(null);
  const onTouchStart = (e: TouchEvent<HTMLDivElement>): void => {
    const t = e.touches[0];
    swipeFrom.current =
      phone && t !== undefined && file === null
        ? { x: t.clientX, y: t.clientY }
        : null;
  };
  const onTouchEnd = (e: TouchEvent<HTMLDivElement>): void => {
    const from = swipeFrom.current;
    const t = e.changedTouches[0];
    swipeFrom.current = null;
    if (from === null || t === undefined) return;
    const dx = t.clientX - from.x;
    const dy = t.clientY - from.y;
    if (Math.abs(dx) < SWIPE_PX || Math.abs(dx) < 2 * Math.abs(dy)) return;
    setMode(stepMode(mode, dx < 0 ? 1 : -1));
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Backspace" && query === "" && e.target === input.current) {
      e.preventDefault();
      onClose("");
    }
    // Return on a list the typed words did not ask for would link a row
    // those words never named. It asks for those words now, without the
    // rest, and picks once their own list lands. The field's own value is
    // read, not the last render's. cmdk's root skips Return once it is
    // prevented here.
    if (
      e.key === "Enter" &&
      !e.nativeEvent.isComposing &&
      e.target === input.current &&
      (shown === null || shown.q !== input.current.value || shown.k !== listKey)
    ) {
      e.preventDefault();
      const q = input.current.value;
      const was = sentFor.current;
      if (
        resting.current !== null ||
        failed !== null ||
        was === null ||
        was.q !== q ||
        was.k !== listKey
      ) {
        send(q);
      }
      setPendingReturn({ q, k: listKey });
    }
  };

  const close = (
    <Button
      type="button"
      variant="ghost"
      size={phone ? "touch" : "icon-sm"}
      aria-label="Close, keep [[ as text"
      onClick={() => onClose(query)}
      className="shrink-0"
    >
      <span aria-hidden="true">×</span>
      {phone && <span aria-hidden="true">Close</span>}
    </Button>
  );
  const items = (page?.items ?? []).filter((c) => !gone.has(rowValue(c)));
  const total =
    page === null ? 0 : page.total - (page.items.length - items.length);
  const more = Math.min(PAGE_LIMIT, total - items.length);
  // In Comment mode the card being written on is offered first: its own
  // comments are the ones most often linked. The server never offers it,
  // since a card links itself nowhere.
  const thisCard =
    mode === "comment" &&
    inCard === null &&
    cardId !== undefined &&
    query.trim() === "";
  const empty =
    page === null && failed === null
      ? "Looking…"
      : mode === "file" && page !== null && page.project === undefined
        ? "Open a project to link its files."
        : (MODES.find((m) => m.mode === mode)?.empty ?? "Nothing matches.");

  // A Return held for the list of its own words picks once that list is
  // drawn, the row Return would: the chosen row if it is on this list, else
  // the first, as the Home key above moves it. Never a row of an older list.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs as the list, the words or the held Return change.
  useEffect(() => {
    const want = pendingReturn;
    const field = input.current;
    if (want === null || field === null) return;
    if (want.q !== field.value || want.k !== listKey) {
      setPendingReturn(null);
      return;
    }
    if (shown === null || shown.q !== want.q || shown.k !== want.k) return;
    setPendingReturn(null);
    const list = document.getElementById(
      field.getAttribute("aria-controls") ?? "",
    );
    if (list === null) return;
    const active = field.getAttribute("aria-activedescendant");
    const chosen = active === null ? null : document.getElementById(active);
    const row =
      chosen !== null && list.contains(chosen)
        ? chosen
        : list.querySelector("[data-link-row]");
    const value = row?.getAttribute("data-link-row") ?? null;
    if (value === "this-card" && cardId !== undefined) {
      openCard({ id: cardId, title: linking.cardTitle ?? "this card" });
      return;
    }
    const c = items.find((x) => rowValue(x) === value);
    if (c !== undefined) pick(c);
  }, [shown, pendingReturn, listKey, query]);

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: Escape is the picker's from anywhere in it, and a swipe on the phone moves its mode.
    <div
      data-link-picker=""
      data-link-mode={mode}
      className="rounded-2xl border bg-popover text-popover-foreground"
      onKeyDown={onEscape}
      onTouchStart={onTouchStart}
      onTouchEnd={onTouchEnd}
    >
      {/* Outside cmdk, whose root takes the arrow keys for its rows. */}
      {file === null && (
        <div
          role="tablist"
          aria-label="Link to what"
          className="flex flex-wrap gap-1 border-b p-1"
          onKeyDown={onTabKey}
        >
          {MODES.map(({ mode: m, word }) => (
            <Button
              key={m}
              ref={(el) => {
                if (el === null) tabs.current.delete(m);
                else tabs.current.set(m, el);
              }}
              type="button"
              role="tab"
              variant={m === mode ? "secondary" : "ghost"}
              size={phone ? "touch" : "sm"}
              aria-selected={m === mode}
              tabIndex={m === mode ? 0 : -1}
              data-link-mode-tab={m}
              onClick={() => setMode(m)}
              // As wide as its word, the three sharing what is left: equal
              // thirds pushed "Comment" past the picker's edge in a narrow
              // pane, where the row now wraps rather than run off it.
              className={`flex-auto px-2 ${RING}`}
            >
              {word}
            </Button>
          ))}
        </div>
      )}
      {file === null && inCard !== null && (
        <div className="flex flex-wrap items-center gap-2 px-2 pt-2">
          <Button
            type="button"
            variant="outline"
            size={phone ? "touch" : "sm"}
            onClick={backToCards}
          >
            Back to cards
          </Button>
          <p className="min-w-0 text-label font-bold [overflow-wrap:anywhere]">
            Comments on {cardWords(inCard.title)}
          </p>
        </div>
      )}
      {file !== null ? (
        // Outside cmdk: its root takes the arrow keys, Home and End, which a
        // number field needs for itself.
        <div className="flex items-start gap-1 p-1">
          <div className="min-w-0 flex-1">
            <LineChooser
              client={client}
              file={file}
              phone={phone}
              onLink={onPick}
              onBack={() => setFile(null)}
            />
          </div>
          {close}
        </div>
      ) : null}
      {/* Its own height, never the picker's: in a column that sizes the
          picker, a full-height list pushed the "Showing" line below the
          picker, over the fields after it. */}
      <Command
        label="Link to"
        shouldFilter={false}
        hidden={file !== null}
        onKeyDown={onKeyDown}
        className="h-auto rounded-2xl"
      >
        <div className="flex items-center gap-1">
          <div className="min-w-0 flex-1">
            <CommandInput
              ref={input}
              autoFocus
              value={query}
              onValueChange={(q) => {
                setQuery(q);
                // A new query is a new list to pick from, and a Return
                // pressed for the old words picks nothing from it.
                setRefused(null);
                setPendingReturn(null);
              }}
              placeholder="Search to link"
              // Brought into view clear of the composer's held label line,
              // as its box is, with the mode tabs above it in sight too: the
              // phone brought the field up as it took focus, and the tabs
              // went under the held line.
              className={`${RING} ${phone ? "scroll-mt-[calc(var(--composer-top,0px)+3.75rem)]" : "scroll-mt-[calc(var(--composer-top,0px)+3rem)]"}`}
            />
          </div>
          {close}
        </div>
        <CommandList
          label="What you can link"
          aria-busy={searching || undefined}
          // A finger scrolling past the list's end moves nothing under it.
          className="overscroll-contain"
          style={
            listMax === null
              ? undefined
              : { maxHeight: `min(18rem, ${listMax}px)` }
          }
        >
          {!thisCard && <CommandEmpty>{empty}</CommandEmpty>}
          {thisCard && (
            <CommandItem
              value="this-card"
              data-link-row="this-card"
              onSelect={() =>
                openCard({
                  id: cardId,
                  title: linking.cardTitle ?? "this card",
                })
              }
              className={`${phone ? "min-h-12" : "min-h-9 py-1"}`}
            >
              <Mark icon={Note01Icon} />
              <span className="min-w-0 [overflow-wrap:break-word]">
                This card
              </span>
            </CommandItem>
          )}
          {items.map((c) => (
            <Row
              key={rowValue(c)}
              c={c}
              phone={phone}
              busy={checking !== null && rowValue(checking) === rowValue(c)}
              onPick={pick}
            />
          ))}
        </CommandList>
      </Command>
      {file === null && (failed ?? refused) !== null && (
        <p
          role="alert"
          data-tone="error"
          className="px-3 py-2 text-body text-destructive"
        >
          {failed ?? refused}
        </p>
      )}
      {/* Always drawn, so a reader hears the words as they arrive. */}
      <div role="status">
        {file === null && checking !== null && (
          <p className="px-3 py-2 text-body text-muted-foreground">
            Checking {labelOf(checking)} is still on the board…
          </p>
        )}
        {file === null && checking === null && pendingReturn !== null && (
          <p className="px-3 py-2 text-body text-muted-foreground">
            Waiting for the list…
          </p>
        )}
        {file === null &&
          checking === null &&
          pendingReturn === null &&
          searching && (
            <p className="px-3 py-2 text-body text-muted-foreground">
              Searching…
            </p>
          )}
      </div>
      {/* Outside cmdk, whose root takes Return for the chosen row. */}
      {file === null && page !== null && total > items.length && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-3 pb-2">
          <p className="text-small text-muted-foreground">
            Showing {items.length} of {total}
          </p>
          {page.next !== undefined && (
            <Button
              type="button"
              variant="outline"
              size={phone ? "touch" : "sm"}
              // Not `disabled`: that would drop focus from under the press.
              aria-disabled={loadingMore || undefined}
              onClick={showMore}
            >
              {loadingMore ? "Showing more…" : `Show ${more} more`}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
