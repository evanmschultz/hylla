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

/** Opens or closes fenced code: up to three spaces, then the fence. */
const FENCE = /^ {0,3}(`{3,}|~{3,})/;

/**
 * Whether every use of `key` in `text` is the plain link the box writes, in a
 * place Markdown cannot read as code. The join renames a key by its bytes, so
 * a use that may be literal (in a fence, an indented block, or after a
 * backtick in its paragraph) or that is a link in another form (a title, an
 * address in angle brackets, a reference definition, the bare address) must
 * not be there. This reads no Markdown: it only refuses what it cannot tell.
 */
function renamable(text: string, key: string): boolean {
  const address = `./ref/${key}`;
  // The character of the fence that is open; only its own kind closes it.
  let open: string | null = null;
  // Backticks seen since the last blank line: a span may run across lines.
  let ticks = false;
  for (const line of text.split("\n")) {
    const mark = FENCE.exec(line)?.[1].charAt(0) ?? null;
    const fence = mark !== null && (open === null || open === mark);
    const fenced = open !== null;
    if (fence) open = open === null ? mark : null;
    if (line.trim() === "") ticks = false;
    let from = line.indexOf(address);
    while (from !== -1) {
      const end = from + address.length;
      const whole = !/[A-Za-z0-9_-]/.test(line.charAt(end));
      if (whole) {
        if (fenced || fence || /^(?: {4}|\t)/.test(line)) return false;
        if (ticks || line.slice(0, from).includes("`")) return false;
        if (line.slice(from - 2, from) !== "](" || line.charAt(end) !== ")")
          return false;
      }
      from = line.indexOf(address, end);
    }
    if (line.includes("`")) ticks = true;
  }
  return true;
}

/**
 * Whether "Put both in this box" may be offered for the board's version: its
 * every link key can be renamed safely, should the box use the same key for
 * another target.
 */
export function joinable(board: {
  text: string;
  links?: readonly LinkRequest[];
}): boolean {
  return (board.links ?? []).every((l) => renamable(board.text, l.key));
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
