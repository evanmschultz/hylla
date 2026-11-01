/**
 * The composer's box shows a picked "@" mention as the name a person reads,
 * and a picked `[[` link as its words, never as the Markdown link the item
 * stores (DL-681 item 1, Rule Zero). The text a caller holds, and sends,
 * keeps the link: its key names the link that travels beside the text, so
 * nothing is read out of the words.
 *
 * Only a link the item holds, written as a pick writes it, is shown as its
 * words: a person's exactly as "@name", any other by the words in its
 * brackets. Any other text, a typed "@name" or a typed link among it, shows
 * as written.
 *
 * Link syntax a person writes must never become a link: a key names a link
 * that travels with the item, and the words would send it. So however it comes
 * in, written `](./ref/` is stored as `]\(./ref/`, which no matcher of a link's
 * syntax reads and Markdown shows as written, and the box shows it unescaped.
 */

import type { LinkRequest } from "@/lib/hylla";
import { linkMarkdown } from "./LinkPicker";

/** What makes written words a link, as the box shows it. */
const WRITTEN_SYNTAX = "](./ref/";
/** The same words as they are stored, so they stay words. */
const STORED_SYNTAX = "]\\(./ref/";

/** A run that differs between the stored text and the box. */
interface Placed {
  /** In the stored text, `at` to `end`. */
  at: number;
  end: number;
  /** In the box, `shownAt` to `shownEnd`. */
  shownAt: number;
  shownEnd: number;
}

/**
 * One picked mention or link: where its Markdown sits in the text, and its
 * words in the box.
 */
export interface MentionSpan extends Placed {
  key: string;
  /** A `[[` link to a file, card or comment; else an "@" mention. */
  link: boolean;
}

/** The box's text for a stored text, and where each mention is in both. */
export interface MentionView {
  shown: string;
  spans: MentionSpan[];
  /** Written link syntax: apart from `spans`, as it is neither link nor mark. */
  literals: Placed[];
}

/** The words the box shows for the mention of `name`. */
export function mentionWords(name: string): string {
  return `@${name}`;
}

/**
 * Where the link keyed `key` sits in `text`, and its words: what its brackets
 * hold, with the marks a pick escapes them by taken off. A pick escapes every
 * bracket in its words, so the link starts at the last bare `[` before them.
 */
function linkIn(
  text: string,
  key: string,
): { at: number; end: number; words: string } | null {
  const found = new RegExp(
    `\\[((?:\\\\.|[^\\\\\\[\\]])*)\\]\\(\\./ref/${key.replace(/[^A-Za-z0-9]/g, "\\$&")}\\)`,
  ).exec(text);
  if (found === null) return null;
  const words = (found[1] ?? "").replace(/\\(.)/g, "$1");
  return { at: found.index, end: found.index + found[0].length, words };
}

/** `text` as the box shows it: each picked mention and link as its words. */
export function viewMentions(
  text: string,
  links: readonly LinkRequest[],
): MentionView {
  const found: {
    key: string;
    link: boolean;
    at: number;
    end: number;
    words: string;
  }[] = [];
  for (const link of links) {
    if (link.target.kind === "person") {
      const words = mentionWords(link.target.name);
      const markdown = linkMarkdown(words, link.key);
      const at = text.indexOf(markdown);
      if (at < 0) continue;
      found.push({
        key: link.key,
        link: false,
        at,
        end: at + markdown.length,
        words,
      });
      continue;
    }
    const placed = linkIn(text, link.key);
    // Words of none would leave nothing in the box to edit: shown as written.
    if (placed === null || placed.words === "") continue;
    found.push({ key: link.key, link: true, ...placed });
  }
  found.sort((a, b) => a.at - b.at);
  let shown = "";
  let from = 0;
  const spans: MentionSpan[] = [];
  const literals: Placed[] = [];
  // Only between links: a picked label may hold these very bytes as its words.
  const showGap = (to: number): void => {
    let copied = from;
    for (
      let at = text.indexOf(STORED_SYNTAX, copied);
      at >= 0 && at + STORED_SYNTAX.length <= to;
      at = text.indexOf(STORED_SYNTAX, copied)
    ) {
      shown += text.slice(copied, at);
      const shownAt = shown.length;
      shown += WRITTEN_SYNTAX;
      copied = at + STORED_SYNTAX.length;
      literals.push({ at, end: copied, shownAt, shownEnd: shown.length });
    }
    shown += text.slice(copied, to);
  };
  for (const f of found) {
    if (f.at < from) continue;
    showGap(f.at);
    const shownAt = shown.length;
    shown += f.words;
    spans.push({
      key: f.key,
      link: f.link,
      at: f.at,
      end: f.end,
      shownAt,
      shownEnd: shown.length,
    });
    from = f.end;
  }
  showGap(text.length);
  return { shown, spans, literals };
}

/**
 * Where `pos` in the box falls in the stored text. A place inside a
 * mention's name or written syntax has no place of its own in the text, and is
 * never asked.
 */
function toText(placed: readonly Placed[], pos: number): number {
  let extra = 0;
  for (const s of placed) {
    if (s.shownEnd <= pos) extra += s.end - s.at - (s.shownEnd - s.shownAt);
  }
  return pos + extra;
}

/**
 * What one edit from `was` to `next` changed: the run between the text both
 * share at the start and at the end, from `start` to `wasEnd` in `was` and to
 * `nextEnd` in `next`. The shared start is taken first, so an edit that
 * could lie in more than one place is read at its latest.
 */
function changedRun(
  was: string,
  next: string,
): { start: number; wasEnd: number; nextEnd: number } {
  const most = Math.min(was.length, next.length);
  let start = 0;
  while (start < most && was[start] === next[start]) start++;
  let tail = 0;
  while (
    tail < most - start &&
    was[was.length - 1 - tail] === next[next.length - 1 - tail]
  )
    tail++;
  return { start, wasEnd: was.length - tail, nextEnd: next.length - tail };
}

/**
 * `text` with each mention or written syntax `touched` holds put back to the
 * plain words the box shows for it: an edit inside a name ends that mention.
 * Answers it with what stayed, in the text's order.
 */
function plainAgain(
  text: string,
  view: MentionView,
  touched: (s: Placed) => boolean,
): { text: string; placed: Placed[] } {
  const all: Placed[] = [...view.spans, ...view.literals].sort(
    (a, b) => a.at - b.at,
  );
  let out = text;
  for (const s of [...all].reverse()) {
    if (!touched(s)) continue;
    out =
      out.slice(0, s.at) +
      view.shown.slice(s.shownAt, s.shownEnd) +
      out.slice(s.end);
  }
  let shift = 0;
  const placed: Placed[] = [];
  for (const s of all) {
    if (touched(s)) {
      shift += s.end - s.at - (s.shownEnd - s.shownAt);
      continue;
    }
    placed.push({ ...s, at: s.at - shift, end: s.end - shift });
  }
  return { text: out, placed };
}

/**
 * `text` with every piece of written link syntax that overlaps `from` to `to`
 * stored so it stays words. The run may be empty: taking out what stood
 * between `]` and `(./ref/` forms the syntax across the join.
 */
function keepWritten(text: string, from: number, to: number): string {
  let out = "";
  let copied = 0;
  for (
    let at = text.indexOf(WRITTEN_SYNTAX);
    at >= 0 && at < to;
    at = text.indexOf(WRITTEN_SYNTAX, at + 1)
  ) {
    if (at + WRITTEN_SYNTAX.length <= from) continue;
    out += text.slice(copied, at) + STORED_SYNTAX;
    copied = at + WRITTEN_SYNTAX.length;
  }
  return out + text.slice(copied);
}

/**
 * The stored text once the box went from `view.shown` to `next`, as one
 * edit: what changed is the run between the text both share at the start
 * and at the end. A mention the edit reaches into goes back to plain words;
 * every other mention keeps its link, and link syntax the edit formed stays
 * words.
 */
export function fromShown(
  text: string,
  view: MentionView,
  next: string,
): string {
  const was = view.shown;
  if (next === was) return text;
  const { start, wasEnd: end, nextEnd } = changedRun(was, next);
  const put = next.slice(start, nextEnd);
  const touched = (s: Placed): boolean =>
    start === end
      ? start > s.shownAt && start < s.shownEnd
      : start < s.shownEnd && end > s.shownAt;
  const plain = plainAgain(text, view, touched);
  const at = toText(plain.placed, start);
  return keepWritten(
    plain.text.slice(0, at) + put + plain.text.slice(toText(plain.placed, end)),
    at,
    at + put.length,
  );
}

/**
 * The stored text once an Undo or Redo took the box from `was` to `next`,
 * `text` being that step read as any edit (`fromShown`): each person link
 * `links` holds whose key the text lost, and whose exact "@name" the step
 * wrote back, is linked there again. Answers the text and the names linked
 * again. A link is held only while its name was taken off by no one's hand
 * (`unmention`), so a step back never undoes the person's own choice.
 */
export function relinkRestored(
  text: string,
  links: readonly LinkRequest[],
  was: string,
  next: string,
): { text: string; names: string[] } {
  // Read as `fromShown` reads an edit.
  const { start, nextEnd: end } = changedRun(was, next);
  let out = text;
  const names: string[] = [];
  for (const link of links) {
    if (link.target.kind !== "person" || out.includes(`](./ref/${link.key})`))
      continue;
    const words = mentionWords(link.target.name);
    const view = viewMentions(out, links);
    for (
      let at = view.shown.indexOf(words);
      at >= 0;
      at = view.shown.indexOf(words, at + 1)
    ) {
      const to = at + words.length;
      // The name overlaps the run the step wrote. A step that writes nothing
      // reaches only a name it lies strictly inside: a letter typed against
      // a name's edge never ended its mention (`fromShown`).
      const reached = at < end && to > start;
      if (!reached || view.spans.some((s) => at < s.shownEnd && to > s.shownAt))
        continue;
      out = putMention(out, view, at, to, linkMarkdown(words, link.key), "");
      names.push(link.target.name);
      break;
    }
  }
  return { text: out, names };
}

/**
 * The stored text with `from` to `to` in the box replaced by `markdown`,
 * then `after`: the link a pick writes, where the box shows only its name.
 */
export function putMention(
  text: string,
  view: MentionView,
  from: number,
  to: number,
  markdown: string,
  after: string,
): string {
  const touched = (s: Placed): boolean => from < s.shownEnd && to > s.shownAt;
  const plain = plainAgain(text, view, touched);
  return (
    plain.text.slice(0, toText(plain.placed, from)) +
    markdown +
    after +
    plain.text.slice(toText(plain.placed, to))
  );
}
