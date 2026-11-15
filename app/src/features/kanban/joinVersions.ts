import type { KanbanDraft, LinkRequest } from "@/lib/hylla";
import { type Content, signature } from "./boardDraftMeta";
import { nextKey } from "./LinkPicker";

/** Makes the one draft a clash choice puts in the box from the two versions. */
export type Join = (board: Content, box: Content) => Content;

/**
 * What a choice that saves the box over the board's version `current` sets
 * aside (`drop`), and puts in the box first (`put`). The board's version is
 * set aside unless the box holds just it; with `join`, both go in the box as
 * one draft, so nothing is set aside.
 */
export function keepChoice(
  current: KanbanDraft | null,
  box: Content,
  join?: Join,
): { drop: Content | null; put: Content | null } {
  if (current === null) return { drop: null, put: null };
  const theirs: Content = {
    text: current.text,
    to: current.to,
    links: current.links ?? [],
  };
  if (join !== undefined) return { drop: null, put: join(theirs, box) };
  const same = signature(theirs) === signature(box);
  return { drop: same ? null : theirs, put: null };
}

/**
 * The same JSON whatever order an object's fields came in: a board copy's
 * links come back from the desktop, the box's are built here.
 */
function canonical(value: unknown): string {
  return JSON.stringify(value, (_, v: unknown) =>
    v !== null && typeof v === "object" && !Array.isArray(v)
      ? Object.fromEntries(
          Object.entries(v).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
        )
      : v,
  );
}

/**
 * "Put both in this box": the board's version, one blank line, then the
 * box's text, sent to the box's own recipients. Every link of both is kept.
 * A key both use for the same target is one link; a key they use for
 * different targets is renamed in the board's text and entry, so each label
 * still points where it did.
 */
export const joinVersions: Join = (board, box) => {
  let boardText = board.text;
  const boardLinks: LinkRequest[] = [];
  const taken = [...board.links, ...box.links];
  for (const link of board.links) {
    const twin = box.links.find((l) => l.key === link.key);
    if (twin === undefined) {
      boardLinks.push(link);
      continue;
    }
    if (canonical(twin.target) === canonical(link.target)) continue;
    const key = nextKey(taken, `${boardText}\n${box.text}`);
    const renamed = { ...link, key };
    taken.push(renamed);
    boardLinks.push(renamed);
    boardText = boardText.split(plain(link.key)).join(plain(key));
  }
  // Each version stays as it was typed, byte for byte; only a side with no
  // words at all adds nothing.
  const text = [boardText, box.text]
    .filter((t) => t.trim() !== "")
    .join("\n\n");
  return { text, to: box.to, links: [...boardLinks, ...box.links] };
};

/** The end of a link to `key`, as the box writes one. */
const plain = (key: string) => `](./ref/${key})`;

/**
 * What takes a text out of plain prose: a character that can open code
 * (a backtick, a tilde), raw HTML (`<`), an escape (`\`) or math (`$`);
 * what can indent code (a tab, four spaces in a row, anywhere, as a list
 * marker may come first); a line that starts with a space or `>`; a
 * definition (`]:`). Without any of these, Markdown has no code, no raw
 * HTML, no escape and no named link.
 */
const NOT_PLAIN_PROSE = /[`~<\\$\t]| {4}|\]:|^[ >]/m;

/**
 * A link as the box writes one: at the start of a line or after a space, a
 * label of one line with no brackets, then `](./ref/<key>)` and nothing more
 * in the address.
 */
const BOX_LINK = /(?<=^|[ \n])\[[^[\]\n]*\]\(\.\/ref\/[A-Za-z0-9_-]+\)/gm;

const count = (text: string, part: string) => text.split(part).length - 1;

/**
 * Whether the join may rename a link key in `text` by its bytes: the text is
 * plain prose (`NOT_PLAIN_PROSE`), and every `](` and every `./ref/` in it
 * belongs to a link as the box writes one (`BOX_LINK`). So no link has a
 * title or another address that could hold a key as plain words, and each
 * `](./ref/<key>)` is a link. This reads no Markdown: it accepts one small
 * form and refuses the rest.
 */
function plainLinksOnly(text: string): boolean {
  if (NOT_PLAIN_PROSE.test(text)) return false;
  const links = text.match(BOX_LINK)?.length ?? 0;
  return count(text, "](") === links && count(text, "./ref/") === links;
}

/**
 * Whether "Put both in this box" may be offered for the board's version: a
 * link key of its can be renamed safely, should the box use the same key for
 * another target. A version with no links has nothing to rename.
 *
 * A product limit: a version with a link and also code, a quote, an indented
 * line, HTML or an ordinary web link is not offered it (card
 * edge-put-both-is-hidden-for-a-board-version-with-a-link-and-code-2026-11-15).
 * This is about the rename only: two texts joined may read differently across
 * the seam, as any two Markdown texts put together may.
 */
export function joinable(board: {
  text: string;
  links?: readonly LinkRequest[];
}): boolean {
  return (board.links ?? []).length === 0 || plainLinksOnly(board.text);
}

/**
 * Puts `content` in the box: its words and links on screen, and in `held`,
 * the box's copy a save reads before the next render.
 */
export function fillBox(
  content: Content,
  held: { current: Content },
  set: {
    setText: (text: string) => void;
    setLinks: (links: LinkRequest[]) => void;
  },
): void {
  held.current = content;
  set.setText(content.text);
  set.setLinks([...content.links]);
}
