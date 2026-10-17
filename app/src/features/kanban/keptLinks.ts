/**
 * The links picked into a box's text, kept on the device beside the text
 * itself (`fieldDraft.ts`) until it is sent. A kept text is Markdown whose
 * links name keys in this list: lost while the text is kept, a label would
 * point at nothing, and a later pick could take its key and send the label
 * to the wrong place.
 */

import {
  fieldDraftKey,
  readFieldDraft,
  warnNotKept,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import type { LinkRequest } from "@/lib/hylla";
import {
  type Dispatch,
  type SetStateAction,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";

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
 * The links kept for the text under `textKey`; none where no text is kept,
 * as once it was sent or cleared elsewhere, or what is kept is no list of
 * links, which this code never writes.
 */
export function readKeptLinks(textKey: string): LinkRequest[] {
  if (readFieldDraft(textKey) === "") return [];
  const kept = readFieldDraft(linksKey(textKey));
  if (kept === "") return [];
  try {
    const links: unknown = JSON.parse(kept);
    return Array.isArray(links) && links.every(isLink) ? links : [];
  } catch {
    return [];
  }
}

/**
 * A box's picked links, kept under its text's key on every change. An empty
 * list keeps nothing, as once the text is sent.
 */
export function useKeptLinks(
  textKey: string,
): [LinkRequest[], Dispatch<SetStateAction<LinkRequest[]>>] {
  const [links, setShown] = useState(() => readKeptLinks(textKey));
  const shownKey = useRef(textKey);
  useEffect(() => {
    if (shownKey.current === textKey) return;
    shownKey.current = textKey;
    setShown(readKeptLinks(textKey));
  }, [textKey]);
  const warned = useRef(false);
  const set = useCallback(
    (next: SetStateAction<LinkRequest[]>) =>
      setShown((was) => {
        const now = typeof next === "function" ? next(was) : next;
        try {
          writeFieldDraft(
            linksKey(textKey),
            now.length === 0 ? "" : JSON.stringify(now),
          );
        } catch (e) {
          if (!warned.current) {
            warned.current = true;
            warnNotKept(e);
          }
        }
        return now;
      }),
    [textKey],
  );
  return [links, set];
}
