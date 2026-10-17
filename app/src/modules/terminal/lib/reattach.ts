import type { Tab } from "@/modules/tabs/lib/useTabs";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { hasLeaf, isLeaf, leafIds, type PaneNode, removeLeaf } from "./panes";

/** Why a saved shell is gone when no person closed it; the desktop's word. */
export type ShellsEnded = "restart" | "stopped";

/**
 * What this page learned of the desktop's shells as it loaded. `unasked`: it
 * did not ask, as on the phone, which holds no desktop shell. `failed`: the
 * desktop could not say, so no saved tab may change (DL-661 item 3).
 */
export type BootShells =
  | { kind: "unasked" }
  | {
      kind: "read";
      /**
       * Shells still running: those kept across a page reload, and on a
       * launch those the terminal service kept from the last one, ended
       * shells included.
       */
      live: ReadonlySet<number>;
      /** Shells a person closed: their panes go (DL-660 item 2). */
      closed: ReadonlySet<number>;
      ended: ShellsEnded;
    }
  | { kind: "failed"; error: string };

/** What a restored pane whose shell is not here says instead of starting one. */
export type EndedNotice =
  | { kind: "ended"; why: ShellsEnded }
  | { kind: "unread"; error: string };

let boot: BootShells = { kind: "unasked" };

/**
 * Cuts every desktop shell off the page that just went away, before any tab
 * of this page opens one. The shells keep running; their output waits in the
 * replay ring. A failure is kept for the restore, which then changes nothing,
 * and thrown on for the caller to log.
 */
export async function detachForReload(): Promise<void> {
  try {
    const got = await invoke<{
      live: number[];
      closed: number[];
      ended: ShellsEnded;
    }>("pty_detach_all");
    boot = {
      kind: "read",
      live: new Set(got.live),
      closed: new Set(got.closed),
      ended: got.ended,
    };
  } catch (e) {
    boot = { kind: "failed", error: String(e) };
    throw e;
  }
}

export function bootShells(): BootShells {
  return boot;
}

export function liveAtBoot(): ReadonlySet<number> {
  return boot.kind === "read" ? boot.live : new Set();
}

export type Claimed = {
  tabs: Tab[];
  /** Leaf id to the live shell it takes over. */
  claims: Map<number, number>;
  /** Leaf id to what it says in place of the shell it named. */
  ended: Map<number, EndedNotice>;
};

/**
 * Keeps a restored leaf's binding only where its shell is still live, and
 * only for the first leaf naming it: two leaves on one shell would each draw
 * half of it. A leaf whose shell a person closed goes, and a tab left with no
 * leaf goes with it: a closed terminal never comes back (DL-660 item 2). A
 * leaf whose shell is gone any other way stays, naming it, and says why; one
 * whose shell could not be read stays exactly as saved. Neither starts a
 * shell until the person asks (DL-661).
 */
export function claimLiveShells(tabs: Tab[], shells: BootShells): Claimed {
  const claims = new Map<number, number>();
  const ended = new Map<number, EndedNotice>();
  if (shells.kind === "unasked") return { tabs, claims, ended };
  const taken = new Set<number>();
  const out: Tab[] = [];
  for (const t of tabs) {
    if (t.kind !== "terminal" || t.remote) {
      out.push(t);
      continue;
    }
    const closed: number[] = [];
    const walk = (node: PaneNode): PaneNode => {
      if (isLeaf(node)) {
        if (node.pty === undefined) return node;
        if (shells.kind === "failed") {
          ended.set(node.id, { kind: "unread", error: shells.error });
          return node;
        }
        const { pty, ...rest } = node;
        if (!shells.live.has(pty)) {
          if (shells.closed.has(pty)) closed.push(node.id);
          else ended.set(node.id, { kind: "ended", why: shells.ended });
          return node;
        }
        if (taken.has(pty)) return rest;
        taken.add(pty);
        claims.set(node.id, pty);
        return node;
      }
      return { ...node, children: node.children.map(walk) };
    };
    let tree: PaneNode | null = walk(t.paneTree);
    for (const leafId of closed) tree = tree && removeLeaf(tree, leafId);
    if (tree === null) continue;
    const activeLeafId = hasLeaf(tree, t.activeLeafId)
      ? t.activeLeafId
      : leafIds(tree)[0];
    out.push({ ...t, paneTree: tree, activeLeafId });
  }
  return { tabs: out, claims, ended };
}

/**
 * Tells the person, once, that the desktop could not say which shells are
 * running, so every saved tab was kept as it was. The detail is on each pane.
 */
export function sayShellsUnread(): void {
  if (boot.kind !== "failed") return;
  toast.error("Could not read which terminals are running", {
    id: "terminal-read",
    description:
      "Every saved tab is kept as it was. Each one shows the detail and can start a new shell.",
  });
}

/**
 * Tells the person, once, about the terminal service: that their terminals
 * could not move to this version's, say. Nothing to say is the usual case.
 */
export async function sayTerminalServiceNotice(): Promise<void> {
  const notice = await invoke<string | null>("pty_service_notice");
  if (!notice) return;
  toast.warning("Terminal service not updated", {
    id: "terminal-service",
    description: notice,
  });
}

/**
 * Leaf id to its declared launch command, for every restored desktop leaf that
 * has one. A leaf that takes its live shell back never runs it: the command
 * already ran in that shell.
 */
export function restoredLaunches(tabs: Tab[]): Map<number, string> {
  const out = new Map<number, string>();
  const walk = (node: PaneNode) => {
    if (isLeaf(node)) {
      if (node.launch !== undefined) out.set(node.id, node.launch);
      return;
    }
    for (const c of node.children) walk(c);
  };
  for (const t of tabs) {
    if (t.kind === "terminal" && !t.remote) walk(t.paneTree);
  }
  return out;
}
