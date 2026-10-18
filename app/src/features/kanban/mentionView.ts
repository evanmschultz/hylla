/**
 * The composer's box shows a picked "@" mention as the name a person reads,
 * never as the Markdown link the item stores (DL-681 item 1). The text a
 * caller holds, and sends, keeps the link: its key names the person link
 * that travels beside the text, so nothing is read out of the words.
 *
 * Only a link the item holds as a person, written exactly as a pick writes
 * it, is shown as its name. Any other text, a typed "@name" among it, shows
 * as written.
 */

import type { LinkRequest } from "@/lib/hylla";
import { linkMarkdown } from "./LinkPicker";

/** One mention: where its link sits in the text, and its name in the box. */
export interface MentionSpan {
  key: string;
  /** Its link in the stored text, `at` to `end`. */
  at: number;
  end: number;
  /** Its name in the box, `shownAt` to `shownEnd`. */
  shownAt: number;
  shownEnd: number;
}

/** The box's text for a stored text, and where each mention is in both. */
export interface MentionView {
  shown: string;
  spans: MentionSpan[];
}

/** The words the box shows for the mention of `name`. */
export function mentionWords(name: string): string {
  return `@${name}`;
}

/** `text` as the box shows it: each picked mention as its name. */
export function viewMentions(
  text: string,
  links: readonly LinkRequest[],
): MentionView {
  const found: { key: string; at: number; end: number; words: string }[] = [];
  for (const link of links) {
    if (link.target.kind !== "person") continue;
    const words = mentionWords(link.target.name);
    const markdown = linkMarkdown(words, link.key);
    const at = text.indexOf(markdown);
    if (at < 0) continue;
    found.push({ key: link.key, at, end: at + markdown.length, words });
  }
  found.sort((a, b) => a.at - b.at);
  let shown = "";
  let from = 0;
  const spans: MentionSpan[] = [];
  for (const f of found) {
    if (f.at < from) continue;
    shown += text.slice(from, f.at);
    const shownAt = shown.length;
    shown += f.words;
    spans.push({
      key: f.key,
      at: f.at,
      end: f.end,
      shownAt,
      shownEnd: shown.length,
    });
    from = f.end;
  }
  shown += text.slice(from);
  return { shown, spans };
}

/**
 * Where `pos` in the box falls in the stored text. A place inside a
 * mention's name has no place of its own in the text, and is never asked.
 */
function toText(spans: readonly MentionSpan[], pos: number): number {
  let extra = 0;
  for (const s of spans) {
    if (s.shownEnd <= pos) extra += s.end - s.at - (s.shownEnd - s.shownAt);
  }
  return pos + extra;
}

/**
 * `text` with each mention `touched` holds put back to the plain words the
 * box shows for it: an edit inside a name ends that mention.
 */
function plainAgain(
  text: string,
  view: MentionView,
  touched: (s: MentionSpan) => boolean,
): { text: string; spans: MentionSpan[] } {
  let out = text;
  for (const s of [...view.spans].reverse()) {
    if (!touched(s)) continue;
    out =
      out.slice(0, s.at) +
      view.shown.slice(s.shownAt, s.shownEnd) +
      out.slice(s.end);
  }
  let shift = 0;
  const spans: MentionSpan[] = [];
  for (const s of view.spans) {
    if (touched(s)) {
      shift += s.end - s.at - (s.shownEnd - s.shownAt);
      continue;
    }
    spans.push({ ...s, at: s.at - shift, end: s.end - shift });
  }
  return { text: out, spans };
}

/**
 * The stored text once the box went from `view.shown` to `next`, as one
 * edit: what changed is the run between the text both share at the start
 * and at the end. A mention the edit reaches into goes back to plain words;
 * every other mention keeps its link.
 */
export function fromShown(
  text: string,
  view: MentionView,
  next: string,
): string {
  const was = view.shown;
  if (next === was) return text;
  const most = Math.min(was.length, next.length);
  let start = 0;
  while (start < most && was[start] === next[start]) start++;
  let tail = 0;
  while (
    tail < most - start &&
    was[was.length - 1 - tail] === next[next.length - 1 - tail]
  )
    tail++;
  const end = was.length - tail;
  const put = next.slice(start, next.length - tail);
  const touched = (s: MentionSpan): boolean =>
    start === end
      ? start > s.shownAt && start < s.shownEnd
      : start < s.shownEnd && end > s.shownAt;
  const plain = plainAgain(text, view, touched);
  return (
    plain.text.slice(0, toText(plain.spans, start)) +
    put +
    plain.text.slice(toText(plain.spans, end))
  );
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
  const touched = (s: MentionSpan): boolean =>
    from < s.shownEnd && to > s.shownAt;
  const plain = plainAgain(text, view, touched);
  return (
    plain.text.slice(0, toText(plain.spans, from)) +
    markdown +
    after +
    plain.text.slice(toText(plain.spans, to))
  );
}
