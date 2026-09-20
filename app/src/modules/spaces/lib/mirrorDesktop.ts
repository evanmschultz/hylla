import type { DesktopSessionInfo } from "@/modules/sidebar/lib/desktopSession";

/**
 * The phone opens on what the desktop is already doing. Its own shell stays
 * one navigation away rather than being what launch hands it, because a phone
 * that opens a second shell on the same Mac mirrors nothing.
 */
export type Mirror = {
  list: () => Promise<DesktopSessionInfo[]>;
  /** A tab already attached to a desktop session: the boot restored one. */
  mirrors: () => boolean;
  attach: (sessionId: number) => void;
};

/** Ids are handed out in order, so the highest is the session opened last. */
export function newestDesktopSession(
  sessions: DesktopSessionInfo[],
): DesktopSessionInfo | null {
  let newest: DesktopSessionInfo | null = null;
  for (const s of sessions) if (newest === null || s.id > newest.id) newest = s;
  return newest;
}

export async function mirrorDesktopSession(
  mirror: Mirror,
): Promise<number | null> {
  if (mirror.mirrors()) return null;
  const newest = newestDesktopSession(await mirror.list());
  // Re-read: the listing awaited, and a restored tab may have attached meanwhile.
  if (newest === null || mirror.mirrors()) return null;
  mirror.attach(newest.id);
  return newest.id;
}
