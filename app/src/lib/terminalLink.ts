/**
 * The desktop terminal a tapped push asked the phone to open, held until the
 * link to the desktop is up. The phone shell writes it
 * (`app/src/mobile/QuestionLinks.tsx`); the App opens that mirrored terminal.
 * One slot: a newer tap replaces an older one nobody opened yet.
 */

import { linkStatus, onLinkStatus } from "@/lib/remote/linkStatus";
import * as React from "react";

export type LinkedTerminal = {
  /** The desktop's terminal session id. */
  id: number;
  /**
   * The shell process that id ran when the push was sent. The shell outlives
   * a desktop app restart or handover, so it names the terminal where a
   * process-local id alone might not.
   */
  pid: number;
  /** Distinguishes two taps on the same terminal. */
  seq: number;
};

let pending: LinkedTerminal | null = null;
let seq = 0;
/** The tap being opened, so a remount does not open it twice. */
let taken = 0;
const listeners = new Set<() => void>();

function changed(): void {
  for (const l of listeners) l();
}

export function requestTerminal(id: number, pid: number): void {
  seq += 1;
  pending = { id, pid, seq };
  changed();
}

export function settleTerminal(which: LinkedTerminal): void {
  if (pending?.seq !== which.seq) return;
  pending = null;
  changed();
}

export function pendingTerminal(): LinkedTerminal | null {
  return pending;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useLinkedTerminal(): LinkedTerminal | null {
  return React.useSyncExternalStore(subscribe, pendingTerminal);
}

/** A phone tab already mirroring a desktop session. */
export type MirrorTab = { id: number; sessionId: number | null };

/** The phone's tabs as mirrors: a terminal tab's desktop session, if any. */
export function mirrorTabs(
  tabs: { id: number; kind: string; remote?: { sessionId: number } }[],
): MirrorTab[] {
  return tabs.map((t) => ({
    id: t.id,
    sessionId: t.kind === "terminal" ? (t.remote?.sessionId ?? null) : null,
  }));
}

/**
 * Whether launch leaves the desktop's newest terminal unmirrored: a tab
 * mirrors one already, or a tapped push is waiting to open its own, which
 * mirroring the newest too would bury.
 */
export function skipLaunchMirror(tabs: MirrorTab[]): boolean {
  return pendingTerminal() !== null || tabs.some((t) => t.sessionId !== null);
}

export type OpenTerminalDeps = {
  tabs: MirrorTab[];
  /** The desktop's sessions and their shells, read over the link. */
  list: () => Promise<{ id: number; shell_pid: number; kept?: unknown }[]>;
  show: (tabId: number) => void;
  /** Mirrors session `sessionId`, on shell `shellPid`: 0 for a kept tab. */
  attach: (sessionId: number, shellPid: number) => void;
};

/**
 * Opens desktop session `id` running shell `pid`: the tab already mirroring
 * it, else a new mirror when the desktop still has it. `stale` when another
 * shell holds that id now; `gone` when the desktop closed it. A tab the
 * desktop keeps with its shell ended is that terminal still, since its number
 * is never handed out again: it opens, ended, on no shell (DL-661).
 */
export async function openLinkedTerminal(
  id: number,
  pid: number,
  deps: OpenTerminalDeps,
): Promise<"shown" | "attached" | "gone" | "stale"> {
  const session = (await deps.list()).find((s) => s.id === id);
  if (session === undefined) return "gone";
  const kept = session.kept !== undefined;
  if (!kept && session.shell_pid !== pid) return "stale";
  const mirror = deps.tabs.find((t) => t.sessionId === id);
  if (mirror) {
    deps.show(mirror.id);
    return "shown";
  }
  deps.attach(id, kept ? session.shell_pid : pid);
  return "attached";
}

/**
 * Runs `open` for each tapped terminal once the link to the desktop is up,
 * so a cold start's tap waits for the connection instead of failing.
 */
export function useOpenLinkedTerminal(
  enabled: boolean,
  open: (linked: LinkedTerminal) => Promise<void>,
): void {
  const linked = useLinkedTerminal();
  const run = React.useRef(open);
  run.current = open;
  React.useEffect(() => {
    if (!enabled || linked === null) return;
    const go = () => {
      // Once per tap, however often this effect mounts.
      if (taken === linked.seq || linkStatus() !== "live") return;
      taken = linked.seq;
      void run.current(linked).finally(() => settleTerminal(linked));
    };
    const off = onLinkStatus(go);
    go();
    return off;
  }, [enabled, linked]);
}
