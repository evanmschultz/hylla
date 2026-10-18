import type {
  DesktopSessionInfo,
  KeptWhy,
} from "@/modules/sidebar/lib/desktopSession";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { computerWord } from "./desktopName";
import { leafIds, leafPtys } from "./panes";
import type { EndedNotice } from "./reattach";

/*
 * A desktop tab whose shell ended with nobody closing it stays (DL-661). Only
 * the desktop window knows its tabs, so it hands them to the computer, which
 * lists them to every paired phone: both devices show the same tab, under the
 * same name, saying the same thing.
 */

/** One kept tab as the desktop hands it over: `KeptTab` in `pty/mod.rs`. */
export type KeptTab = { id: number; name: string; why: KeptWhy };

/**
 * Every desktop pane whose shell is gone and that still names it, by its
 * tab's name as the tab strip shows it. A phone's mirror tab is never one: it
 * shows a desktop tab, it is not one.
 */
export function keptTabsOf(
  tabs: readonly Tab[],
  noticeOf: (leafId: number) => EndedNotice | null,
): KeptTab[] {
  const out: KeptTab[] = [];
  for (const t of tabs) {
    if (t.kind !== "terminal" || t.remote !== undefined) continue;
    const ptys = leafPtys(t.paneTree);
    for (const leafId of leafIds(t.paneTree)) {
      const notice = noticeOf(leafId);
      const id = ptys.get(leafId);
      if (notice === null || id === undefined) continue;
      out.push({
        id,
        name: labelFor(t),
        why: notice.kind === "ended" ? notice.why : "unread",
      });
    }
  }
  return out;
}

/** The terminal each desktop pane's saved tab names, by leaf. */
export function savedPtys(tabs: readonly Tab[]): Map<number, number> {
  const out = new Map<number, number>();
  for (const t of tabs) {
    if (t.kind !== "terminal" || t.remote !== undefined) continue;
    for (const [leafId, pty] of leafPtys(t.paneTree)) out.set(leafId, pty);
  }
  return out;
}

/**
 * The kept pane that terminal `replaces` named, which a shell started in its
 * place fills; null where no pane keeps it now.
 */
export function keptLeafFor(
  tabs: readonly Tab[],
  replaces: number,
  noticeOf: (leafId: number) => EndedNotice | null,
): number | null {
  for (const t of tabs) {
    if (t.kind !== "terminal" || t.remote !== undefined) continue;
    for (const [leafId, pty] of leafPtys(t.paneTree)) {
      if (pty === replaces && noticeOf(leafId) !== null) return leafId;
    }
  }
  return null;
}

/** What a phone's view of a kept tab says: what the desktop's tab says. */
export function keptNoticeOf(session: DesktopSessionInfo): EndedNotice | null {
  const kept = session.kept;
  if (kept === undefined) return null;
  if (kept.why !== "unread") return { kind: "ended", why: kept.why };
  return {
    kind: "unread",
    error: "Hylla on your computer could not read which shells are running.",
  };
}

/**
 * Said of a phone tab whose terminal left the computer's list. Nothing says
 * who or what ended it, so it is never said to be closed: "Closed" is only
 * for a terminal a person closed (DL-660).
 */
export function goneWords(name: string): string {
  return `“${name}” is no longer on ${computerWord()}.`;
}
