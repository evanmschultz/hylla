/**
 * The links picked into a box's text, kept on the device beside the text
 * itself (`fieldDraft.ts`) until it is sent. A kept text is Markdown whose
 * links name keys in this list: lost while the text is kept, a label would
 * point at nothing, and a later pick could take its key and send the label
 * to the wrong place.
 */

import { type FieldSet, fieldDraftKey, readFieldDraft } from "@/lib/fieldDraft";
import type { LinkRequest } from "@/lib/hylla";
import type { SetStateAction } from "react";
import { type PickKind, useKeptPick } from "./keptPick";

/** Where the links of the text kept under `textKey` are kept. */
export function linksKey(textKey: string): string {
  return fieldDraftKey("board-links", textKey);
}

function isLink(l: unknown): l is LinkRequest {
  if (typeof l !== "object" || l === null) return false;
  const { key, target } = l as { key?: unknown; target?: unknown };
  return (
    typeof key === "string" &&
    typeof target === "object" &&
    target !== null &&
    typeof (target as { kind?: unknown }).kind === "string"
  );
}

/**
 * Links as kept; none where what is kept is no list of links, which this
 * code never writes. Picked while the box was shut, they join the ones kept
 * from before, which the person never saw and so never took out; a key both
 * use is the newer pick's, as the text on screen names it.
 */
const LINKS: PickKind<LinkRequest[]> = {
  parse: (text) => {
    try {
      const links: unknown = JSON.parse(text);
      return Array.isArray(links) && links.every(isLink) ? links : null;
    } catch {
      return null;
    }
  },
  text: (links) =>
    links === null || links.length === 0 ? "" : JSON.stringify(links),
  over: (kept, held) => {
    const picked = held ?? [];
    const keys = new Set(picked.map((l) => l.key));
    const both = [...(kept ?? []).filter((l) => !keys.has(l.key)), ...picked];
    return both.length === 0 ? null : both;
  },
};

const NONE: LinkRequest[] = [];

/**
 * A box's picked links, kept under its text's key on every change. An empty
 * list keeps nothing, as once the text is sent; while the box is shut it
 * takes nothing kept from before away (`keptPick.ts`). None are kept where
 * no text is, as once it was sent or cleared elsewhere.
 */
export function useKeptLinks(
  textKey: string,
): [
  LinkRequest[],
  (next: SetStateAction<LinkRequest[]>, how?: FieldSet) => void,
] {
  const [links, set] = useKeptPick(
    linksKey(textKey),
    LINKS,
    () => readFieldDraft(textKey) !== "",
  );
  return [
    links ?? NONE,
    (next, how) =>
      set((was) => (typeof next === "function" ? next(was ?? []) : next), how),
  ];
}
