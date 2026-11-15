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
import type {
  HyllaClient,
  LinkCandidate,
  LinkCandidates,
  LinkMode,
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
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { columnLabel } from "./board";
import { BoardColumnsContext } from "./boardNames";
import { baseName, LineChooser, wordsOf } from "./LinkLineChooser";
import { useFirstRowOnNewWords } from "./linkPickerChoice";
import { ArchivedMark, useLinkPickerFilters } from "./linkPickerFilters";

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
 * How long typing must pause before the picker asks for the words: each ask
 * is a read, over the link on the phone.
 */
export const LINK_PICKER_PAUSE_MS = 150;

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
  const columns = useContext(BoardColumnsContext);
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
        ? columnLabel(columns, c.column)
        : c.first_line;
  return (
    <CommandItem
      value={rowValue(c)}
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
        {c.kind === "card" && c.archived === true && <ArchivedMark />}
      </span>
    </CommandItem>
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
  // The words asked for. Typing moves them after a pause; anything else
  // asks for the words in the box at once.
  const [wanted, setWanted] = useState("");
  const pause = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const askNow = (q: string): void => {
    clearTimeout(pause.current);
    pause.current = undefined;
    setWanted(q);
  };
  const typed = (q: string): void => {
    setQuery(q);
    clearTimeout(pause.current);
    pause.current = setTimeout(() => {
      pause.current = undefined;
      setWanted(q);
    }, LINK_PICKER_PAUSE_MS);
  };
  useEffect(() => () => clearTimeout(pause.current), []);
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
      askNow(query);
      setModeShown(next);
      setInCard(null);
      setGone(new Set());
      setRefused(null);
    }
    if (focusTab) tabs.current.get(next)?.focus();
  };
  // A filter changed is a new list, as a mode is.
  const filters = useLinkPickerFilters({
    client,
    phone,
    applies: mode === "card" || (mode === "comment" && inCard === null),
    onChange: () => {
      askNow(query);
      setGone(new Set());
      setRefused(null);
    },
  });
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
        ...filters.request,
        query: q,
        ...(cursor === undefined ? {} : { cursor }),
        limit: PAGE_LIMIT,
      }),
    [client, cardId, column, mode, inCard, filters.request],
  );
  const listKey = `${mode}:${inCard?.id ?? ""}${filters.key}`;
  // A page of another list is never shown under this one's tab.
  const page = shown !== null && shown.k === listKey ? shown.page : null;
  // Only the newest ask's answer is shown.
  const asked = useRef(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `listKey` changes with `ask`.
  useEffect(() => {
    const n = ++asked.current;
    ask(wanted).then(
      (p) => {
        if (n !== asked.current) return;
        setPage({ n, q: wanted, k: listKey, page: p });
        setFailed(null);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        setFailed(wordsOf(e));
      },
    );
  }, [ask, wanted]);
  const [loadingMore, setLoadingMore] = useState(false);
  const showMore = (): void => {
    const from = shown;
    if (from === null || from.page.next === undefined || loadingMore) return;
    setLoadingMore(true);
    // The words of the list on screen: the box may hold newer ones not yet
    // asked, whose page is not this one.
    ask(from.q, from.page.next).then(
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

  // A page for new words chooses its first row, the best match.
  useFirstRowOnNewWords(input, shown, gone);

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
          // An archived card is linked only when it was offered as one.
          const archived = c.archived === true && read.free_card !== null;
          if (
            read.card !== null ||
            read.free_card?.archived === false ||
            archived
          ) {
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
    askNow(query);
    setInCard(null);
    input.current?.focus();
  };
  // Into a card's comments with the search emptied: the words that found the
  // card name the card, not the comment wanted in it.
  const openCard = (card: { id: string; title: string }): void => {
    setInCard(card);
    setQuery("");
    askNow("");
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
    // those words never named; it waits for the person to press again on
    // the new list. The field's own value is read, not the last render's.
    // cmdk's root skips Return once it is prevented here. Return in the
    // pause after typing asks for the words at once.
    if (
      e.key === "Enter" &&
      !e.nativeEvent.isComposing &&
      e.target === input.current &&
      (shown === null || shown.q !== input.current.value || shown.k !== listKey)
    ) {
      e.preventDefault();
      if (pause.current !== undefined) askNow(input.current.value);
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
  // Rows of older words stay while newer ones are asked, but an empty list of
  // them says nothing of the words in the box.
  const empty =
    (page === null || searching) && failed === null
      ? "Looking…"
      : mode === "file" && page !== null && page.project === undefined
        ? "Open a project to link its files."
        : (MODES.find((m) => m.mode === mode)?.empty ?? "Nothing matches.");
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
                typed(q);
                // A new query is a new list to pick from.
                setRefused(null);
              }}
              placeholder="Search to link"
              // Brought into view clear of the composer's held label line,
              // as its box is, with the mode tabs above it in sight too: the
              // phone brought the field up as it took focus, and the tabs
              // went under the held line.
              className={`${RING} ${phone ? "scroll-mt-[calc(var(--composer-top,0px)+3.75rem)]" : "scroll-mt-[calc(var(--composer-top,0px)+3rem)]"}`}
            />
          </div>
          {filters.button}
          {close}
        </div>
        {filters.row}
        <CommandList
          label="What you can link"
          aria-busy={searching || undefined}
          // A finger scrolling past the list's end moves nothing under it.
          className="overscroll-contain"
          style={filters.listStyle(listMax)}
        >
          {!thisCard && <CommandEmpty>{empty}</CommandEmpty>}
          {thisCard && (
            <CommandItem
              value="this-card"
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
        {file === null && checking === null && searching && (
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
