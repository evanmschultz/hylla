/**
 * The `[[` picker and its line chooser (DL-644 items 3, 4 and 7).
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
  CommandGroup,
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
  LinkProbe,
  LinkRequest,
  LinkRequestTarget,
} from "@/lib/hylla";
import {
  Comment01Icon,
  File01Icon,
  Note01Icon,
  UserIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type Dispatch,
  type KeyboardEvent,
  type ReactElement,
  type SetStateAction,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

/** What a composer that links needs from its caller. */
export interface ComposerLinking {
  /** The links picked into the text so far. */
  links: LinkRequest[];
  setLinks: Dispatch<SetStateAction<LinkRequest[]>>;
  /** The card being written on; absent while a new card is written. */
  cardId?: string;
  /** The column a new card is made in, which decides private cards. */
  column?: string;
}

/** The most one page asks for; the page still says how many match. */
const PAGE_LIMIT = 50;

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

/** The first `r<n>` no link in `links` holds. */
export function nextKey(links: readonly LinkRequest[]): string {
  const taken = new Set(links.map((l) => l.key));
  let n = 1;
  while (taken.has(`r${n}`)) n++;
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

/** The words a picked target is written with. */
function labelOf(c: LinkCandidate): string {
  switch (c.kind) {
    case "file":
      return baseName(c.relative);
    case "card":
      return c.title.trim() === "" ? "Untitled card" : c.title;
    case "comment":
      return `${ENTRY_WORD[c.entry] ?? "Comment"} by ${c.author}`;
    case "person":
      return `@${c.name}`;
  }
}

function rowValue(c: LinkCandidate): string {
  switch (c.kind) {
    case "file":
      return `file:${c.path}`;
    case "person":
      return `person:${c.name}`;
    default:
      return `${c.kind}:${c.id}`;
  }
}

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
  onPick,
}: {
  c: LinkCandidate;
  phone: boolean;
  onPick: (c: LinkCandidate) => void;
}): ReactElement {
  const noId = c.kind === "person" && c.id === undefined;
  const icon =
    c.kind === "file"
      ? File01Icon
      : c.kind === "card"
        ? Note01Icon
        : c.kind === "comment"
          ? Comment01Icon
          : UserIcon;
  // A file by its name, its folder beside it: a whole path in a narrow list
  // broke the name mid-word.
  const detail =
    c.kind === "file"
      ? c.relative.slice(0, -baseName(c.relative).length).replace(/\/$/, "")
      : c.kind === "card"
        ? c.column
        : c.kind === "comment"
          ? c.first_line
          : c.kind === "person"
            ? noId
              ? "No id for this name yet"
              : c.why.join(", ")
            : null;
  return (
    <CommandItem
      value={rowValue(c)}
      disabled={noId}
      onSelect={() => onPick(c)}
      className={phone ? "min-h-12" : "min-h-[34px] py-1"}
    >
      <Mark icon={icon} />
      <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
        {/* Breaks between words, as the link row's names do; a word breaks
            only when it is wider than the list. */}
        <span className="min-w-0 [overflow-wrap:break-word]">
          {c.kind === "file"
            ? baseName(c.relative)
            : c.kind === "person"
              ? c.name
              : labelOf(c)}
        </span>
        {detail !== null && detail !== "" && (
          <span className="min-w-0 text-small text-muted-foreground [overflow-wrap:break-word]">
            {detail}
          </span>
        )}
      </span>
    </CommandItem>
  );
}

const GROUPS: { kind: LinkCandidate["kind"]; heading: string }[] = [
  { kind: "file", heading: "Files" },
  { kind: "card", heading: "Cards" },
  { kind: "comment", heading: "Comments on this card" },
  { kind: "person", heading: "People and agents on this card" },
];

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
  useEffect(() => {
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
 */
export function LinkPicker({
  client,
  linking,
  phone,
  onPick,
  onClose,
}: {
  client: HyllaClient;
  linking: ComposerLinking;
  phone: boolean;
  onPick: (label: string, target: LinkRequestTarget) => void;
  onClose: (query: string) => void;
}): ReactElement {
  const [query, setQuery] = useState("");
  const [shown, setPage] = useState<{ n: number; page: LinkCandidates } | null>(
    null,
  );
  const page = shown?.page ?? null;
  const [failed, setFailed] = useState<string | null>(null);
  const [file, setFile] = useState<Extract<
    LinkCandidate,
    { kind: "file" }
  > | null>(null);
  const input = useRef<HTMLInputElement | null>(null);
  const { cardId, column } = linking;
  // Only the newest ask's answer is shown.
  const asked = useRef(0);
  useEffect(() => {
    const n = ++asked.current;
    client
      .linkCandidates({
        ...(cardId === undefined ? {} : { card_id: cardId }),
        ...(cardId === undefined && column !== undefined ? { column } : {}),
        query,
        limit: PAGE_LIMIT,
      })
      .then(
        (p) => {
          if (n !== asked.current) return;
          setPage({ n, page: p });
          setFailed(null);
        },
        (e: unknown) => {
          if (n !== asked.current) return;
          setFailed(wordsOf(e));
        },
      );
  }, [client, cardId, column, query]);

  // cmdk chooses its first row as the query changes, before the page for
  // that query lands; once it has, a choice no longer on the list is moved
  // to the first row, by cmdk's own Home key, so Return picks what is seen
  // and the combobox names it.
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
  }, [shown]);

  const pick = (c: LinkCandidate): void => {
    if (c.kind === "file") {
      setFile(c);
      return;
    }
    if (c.kind === "person") {
      if (c.id === undefined) return;
      onPick(labelOf(c), { kind: "person", id: c.id });
      return;
    }
    onPick(labelOf(c), { kind: c.kind, id: c.id });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      // The card under the box closes on Escape too; this one is the picker's.
      e.preventDefault();
      e.stopPropagation();
      onClose(query);
    } else if (
      e.key === "Backspace" &&
      query === "" &&
      e.target === input.current
    ) {
      e.preventDefault();
      onClose("");
    }
  };

  const close = (
    <Button
      type="button"
      variant="ghost"
      size={phone ? "touch" : "icon-sm"}
      aria-label="Close, keep [[ as text"
      onClick={() => onClose(query)}
      className={`shrink-0 ${phone ? "min-h-11 min-w-11" : ""}`}
    >
      <span aria-hidden="true">×</span>
      {phone && <span aria-hidden="true">Close</span>}
    </Button>
  );
  const items = page?.items ?? [];
  return (
    <div
      data-link-picker=""
      className="rounded-2xl border bg-popover text-popover-foreground"
    >
      {file !== null ? (
        // Outside cmdk: its root takes the arrow keys, Home and End, which a
        // number field needs for itself.
        // biome-ignore lint/a11y/noStaticElementInteractions: Escape goes back to the list from anywhere in the chooser.
        <div
          className="flex items-start gap-1 p-1"
          onKeyDown={(e) => {
            if (e.key !== "Escape") return;
            e.preventDefault();
            e.stopPropagation();
            setFile(null);
          }}
        >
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
      ) : (
        <Command
          label="Link to"
          shouldFilter={false}
          onKeyDown={onKeyDown}
          className="rounded-2xl"
        >
          <div className="flex items-center gap-1">
            <div className="min-w-0 flex-1">
              <CommandInput
                ref={input}
                autoFocus
                value={query}
                onValueChange={setQuery}
                placeholder="Find a file, card, comment or person"
                className={RING}
              />
            </div>
            {close}
          </div>
          <CommandList label="What you can link">
            <CommandEmpty>
              {page === null && failed === null
                ? "Looking…"
                : "Nothing matches."}
            </CommandEmpty>
            {GROUPS.map(({ kind, heading }) => {
              const of = items.filter((c) => c.kind === kind);
              return of.length === 0 ? null : (
                <CommandGroup key={kind} heading={heading}>
                  {of.map((c) => (
                    <Row key={rowValue(c)} c={c} phone={phone} onPick={pick} />
                  ))}
                </CommandGroup>
              );
            })}
          </CommandList>
          {failed !== null && (
            <p
              role="alert"
              data-tone="error"
              className="px-3 py-2 text-body text-destructive"
            >
              {failed}
            </p>
          )}
          {page !== null && page.total > items.length && (
            <p className="px-3 pb-2 text-small text-muted-foreground">
              Showing {items.length} of {page.total}
            </p>
          )}
        </Command>
      )}
    </div>
  );
}
