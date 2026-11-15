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
    boardText = boardText.split(`](./ref/${link.key})`).join(`](./ref/${key})`);
  }
  const text = [boardText.replace(/\s+$/, ""), box.text.replace(/^\s*\n/, "")]
    .filter((t) => t.trim() !== "")
    .join("\n\n");
  return { text, to: box.to, links: [...boardLinks, ...box.links] };
};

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
