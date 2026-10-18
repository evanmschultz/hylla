import type { Tab } from "@/modules/tabs";
import {
  ptyIdForLeaf,
  subscribeAnyPtyId,
} from "@/modules/terminal/lib/useTerminalSession";
import { useCallback, useEffect, useRef, useState } from "react";
import { isSerializableTab, serializeTabs } from "./serialize";
import { saveSpacesNow, saveState } from "./store";
import { useSpaces } from "./useSpaces";

const DEBOUNCE_MS = 3000;

type Snapshot = { tabs: Tab[]; activeId: number; activeSpaceId: string };

type Params = Snapshot & {
  /** Gate writes until boot hydration finished, so restore never round-trips. */
  enabled: boolean;
};

type LastWrite = { json: string; activeTabIndex: number };

export function useSpacePersistence({
  tabs,
  activeId,
  activeSpaceId,
  enabled,
}: Params) {
  const last = useRef<Map<string, LastWrite>>(new Map());
  const seeded = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const latest = useRef<Snapshot>({ tabs, activeId, activeSpaceId });
  latest.current = { tabs, activeId, activeSpaceId };

  // Seed each space's last-known active index from disk so the first flush
  // preserves it for spaces the user never opens (empty json forces one write
  // with the correct index rather than clobbering it to 0).
  if (enabled && !seeded.current) {
    seeded.current = true;
    for (const [id, idx] of Object.entries(
      useSpaces.getState().initialActiveIndex,
    )) {
      last.current.set(id, { json: "", activeTabIndex: idx });
    }
  }

  const flush = useCallback((snap: Snapshot): Promise<unknown> => {
    const writes: Promise<void>[] = [];
    const groups = new Map<string, Tab[]>();
    for (const t of snap.tabs) {
      const arr = groups.get(t.spaceId);
      if (arr) arr.push(t);
      else groups.set(t.spaceId, [t]);
    }

    for (const [spaceId, group] of groups) {
      const serialized = serializeTabs(group, ptyIdForLeaf);
      const prev = last.current.get(spaceId);
      let activeTabIndex = prev?.activeTabIndex ?? 0;
      if (spaceId === snap.activeSpaceId) {
        const idx = group
          .filter(isSerializableTab)
          .findIndex((t) => t.id === snap.activeId);
        if (idx >= 0) activeTabIndex = idx;
      }
      const json = JSON.stringify(serialized);
      if (
        prev &&
        prev.json === json &&
        prev.activeTabIndex === activeTabIndex
      ) {
        continue;
      }
      last.current.set(spaceId, { json, activeTabIndex });
      writes.push(saveState(spaceId, { tabs: serialized, activeTabIndex }));
    }

    // A space left with no tab at all is saved as empty. Its saved tabs would
    // otherwise stay in the file for good: the ones the reader closed, and the
    // copies of a terminal that came back once, in another space.
    for (const [spaceId, prev] of last.current) {
      if (groups.has(spaceId) || prev.json === "[]") continue;
      last.current.set(spaceId, { json: "[]", activeTabIndex: 0 });
      writes.push(saveState(spaceId, { tabs: [], activeTabIndex: 0 }));
    }
    return Promise.all(writes);
  }, []);

  // The view the reader moves to is written at once (DL-660 item 3): iOS ends
  // a backgrounded app with no word to the page, so a kill inside the wait
  // would reopen the phone on whatever was saved before.
  const shown = useRef<string | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const now = `${activeSpaceId}:${activeId}`;
    const first = shown.current === null;
    if (shown.current === now) return;
    shown.current = now;
    // Boot hands the view it restored, which the file already holds.
    if (first) return;
    void flush(latest.current)
      .then(saveSpacesNow)
      .catch((e: unknown) => {
        console.error("[hylla] the view on screen was not saved:", e);
      });
  }, [activeId, activeSpaceId, enabled, flush]);

  // A leaf binding a shell changes no tab, yet a reload needs it saved.
  const [bindings, setBindings] = useState(0);
  useEffect(() => subscribeAnyPtyId(() => setBindings((n) => n + 1)), []);

  useEffect(() => {
    if (!enabled) return;
    void bindings;
    const snap: Snapshot = { tabs, activeId, activeSpaceId };
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      timer.current = null;
      void flush(snap);
    }, DEBOUNCE_MS);
    return () => {
      if (timer.current) clearTimeout(timer.current);
    };
  }, [tabs, activeId, activeSpaceId, enabled, flush, bindings]);

  useEffect(() => {
    if (!enabled) return;
    // Leaving writes to disk at once: a suspended app runs no timer, so the
    // store's own delayed save would never come, and a kill loses the tab
    // last shown. A failed write says so, and the next leave tries again.
    const durably = () =>
      flush(latest.current)
        .then(saveSpacesNow)
        .catch((e: unknown) => console.error("couldn't save the tabs:", e));
    const onHidden = () => {
      if (document.visibilityState === "hidden") void durably();
    };
    const onLeave = () => void durably();
    document.addEventListener("visibilitychange", onHidden);
    window.addEventListener("blur", onLeave);
    window.addEventListener("beforeunload", onLeave);
    return () => {
      document.removeEventListener("visibilitychange", onHidden);
      window.removeEventListener("blur", onLeave);
      window.removeEventListener("beforeunload", onLeave);
      void flush(latest.current);
    };
  }, [enabled, flush]);
}
