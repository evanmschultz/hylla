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
    boardText = renameRef(boardText, link.key, key);
  }
  // Each version stays as it was typed, byte for byte; only a side with no
  // words at all adds nothing.
  const text = [boardText, box.text]
    .filter((t) => t.trim() !== "")
    .join("\n\n");
  return { text, to: box.to, links: [...boardLinks, ...box.links] };
};

/** Fenced code, then a code span: text a link is never read from. */
const CODE =
  /(^|\n)(```|~~~)[^\n]*\n[\s\S]*?(\n\2[^\n]*(?=\n|$)|$)|(`+)[\s\S]*?\4/g;

/**
 * `text` with every link to `./ref/<from>` pointing at `./ref/<to>`: the
 * plain form the box writes, and the forms Markdown also reads as that link
 * (the address in angle brackets, a title after it). Code is left as typed:
 * an example there is the person's words, not a link.
 */
export function renameRef(text: string, from: string, to: string): string {
  const key = from.replace(/[^A-Za-z0-9]/g, "\\$&");
  const link = new RegExp(
    `(\\]\\(\\s*<?\\./ref/)${key}(>?(?:\\s+(?:"[^"]*"|'[^']*'|\\([^)]*\\)))?\\s*\\))`,
    "g",
  );
  const outside = (part: string) =>
    part.replace(
      link,
      (_, before: string, after: string) => before + to + after,
    );
  let out = "";
  let at = 0;
  for (const code of text.matchAll(CODE)) {
    out += outside(text.slice(at, code.index)) + code[0];
    at = code.index + code[0].length;
  }
  return out + outside(text.slice(at));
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
