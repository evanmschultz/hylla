/**
 * Which sub-cards the reader left expanded, kept per card in the web view's
 * storage. The keys name the paired computer's cards, so they go with the
 * pairing. Light on purpose: the phone's entry deletes them at sign-out
 * without loading the board.
 */

const PREFIX = "hylla:sub-card-expanded:";

export function subCardExpandedKey(cardId: string): string {
  return `${PREFIX}${encodeURIComponent(cardId)}`;
}

/**
 * Deletes every card's expanded mark. Answers why they stay, or `null` once
 * none is left.
 */
export function forgetExpandedSubCards(): string | null {
  try {
    if (typeof localStorage === "undefined") return null;
    const names: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const name = localStorage.key(i);
      if (name?.startsWith(PREFIX)) names.push(name);
    }
    for (const name of names) localStorage.removeItem(name);
    return null;
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}
