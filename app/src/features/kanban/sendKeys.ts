/**
 * Which key a composer sends under. A key names one set of words, people and
 * files: the desktop refuses a key it has seen, so a send that got no reply can
 * be tried again unchanged and is saved once, and changed content needs a key
 * of its own or the refusal would hide that it was never saved.
 *
 * Held only while the composer is mounted: nothing here survives a relaunch, or
 * leaving the card.
 */

import type { LinkRequest } from "@/lib/hylla";
import { useRef, useState } from "react";
import { newKey, sendFailure } from "./Composer";

/** What a send holds, as it goes to the desktop. */
export interface SendContent {
  /** The text byte for byte: a changed space is a changed comment. */
  text: string;
  /** Compared as a set: the same people in another order are the same send. */
  to: readonly string[];
  /** The saved files' paths, compared as a set. */
  files: readonly string[];
  /** Compared as well as the text, whose `./ref/<key>` hides what they target. */
  links: readonly LinkRequest[];
  /** A new card's title as sent. */
  title?: string;
  /** A new card's column as sent, which Save draft names apart from the pick. */
  column?: string;
}

/**
 * What is known about a key. `no reply` is the only one a refusal as saved can
 * be believed for. `not ours` stays, whatever a later try says: the key held
 * something else before this composer got any reply, so the refusal says
 * nothing about this content, and clearing the box would lose it.
 */
type Standing = "tried" | "no reply" | "not ours";

interface Tried {
  key: string;
  standing: Standing;
}

/** Field order is the sender's, and never makes two links differ. */
function fieldsInOrder(_: string, value: unknown): unknown {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? Object.fromEntries(
        Object.entries(value).sort(([a], [b]) => (a < b ? -1 : 1)),
      )
    : value;
}

function asSet(names: readonly string[]): string[] {
  return [...new Set(names)].sort();
}

/** One string for each different content, and the same one for the same. */
function identity(c: SendContent): string {
  return JSON.stringify([
    c.title ?? null,
    c.column ?? null,
    c.text,
    asSet(c.to),
    asSet(c.files),
    asSet(c.links.map((l) => JSON.stringify(l, fieldsInOrder))),
  ]);
}

export function sameSendContent(
  left: SendContent,
  right: SendContent,
): boolean {
  return identity(left) === identity(right);
}

export interface SendKeys {
  /** Forget only a confirmed uncertain attempt; keep the current upload key alive. */
  confirm: (content: SendContent, key: string) => boolean;
  /**
   * The key files are saved under. It moves only once a send lands, so typing
   * never mints a key no send uses. A file saved under it still goes with a
   * send under a later key, which attaches by path.
   */
  filesKey: string;
  /**
   * Runs `call` under the key for `content`, and answers the node it saved.
   * A refusal as saved answers too, where this content got no reply under this
   * key, since that try is what saved it. Every other failure is thrown.
   */
  send: (
    content: SendContent,
    call: (key: string) => Promise<string>,
  ) => Promise<string>;
}

/**
 * @param first the first send's key, where something saved already names it;
 *   otherwise one is minted
 */
export function useSendKeys(first?: string): SendKeys {
  const [start, setStart] = useState(() => first ?? newKey());
  const tried = useRef(new Map<string, Tried>());
  const startUsed = useRef(false);
  // Landed, the same words again are a new thing to say, never "saved already".
  // Only that content is forgotten: other words that got no reply may be saved,
  // and sent again they must still find their own key, or they save twice.
  const landed = (held: string): void => {
    tried.current.delete(held);
    startUsed.current = false;
    setStart(newKey());
  };
  const send: SendKeys["send"] = async (content, call) => {
    const held = identity(content);
    let entry = tried.current.get(held);
    if (entry === undefined) {
      entry = {
        key: startUsed.current ? newKey() : start,
        standing: "tried",
      };
      startUsed.current = true;
      tried.current.set(held, entry);
    }
    try {
      const nodeId = await call(entry.key);
      landed(held);
      return nodeId;
    } catch (err) {
      const failure = sendFailure(err);
      if (failure.savedAs !== undefined) {
        if (entry.standing === "no reply") {
          landed(held);
          return failure.savedAs;
        }
        entry.standing = "not ours";
      } else if (failure.unsure && entry.standing === "tried") {
        entry.standing = "no reply";
      }
      throw err;
    }
  };
  const confirm: SendKeys["confirm"] = (content, key) => {
    const held = identity(content);
    const entry = tried.current.get(held);
    if (entry?.key !== key || entry.standing !== "no reply") return false;
    // A newer editor may already have uploaded under start. Keep that upload
    // lifetime and reserve start so the next attempt cannot reuse the saved key.
    tried.current.delete(held);
    if (entry.key === start) startUsed.current = true;
    return true;
  };
  return { filesKey: start, send, confirm };
}
