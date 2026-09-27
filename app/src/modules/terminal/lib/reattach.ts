import type { Tab } from "@/modules/tabs/lib/useTabs";
import { invoke } from "@tauri-apps/api/core";
import { isLeaf, type PaneNode } from "./panes";

/**
 * Shells this process kept running across a page reload. Empty after a
 * relaunch: a new process has no shells, so a saved binding matches nothing.
 */
let live: ReadonlySet<number> = new Set();

/**
 * Cuts every desktop shell off the page that just went away, before any tab
 * of this page opens one. The shells keep running; their output waits in the
 * replay ring.
 */
export async function detachForReload(): Promise<void> {
  live = new Set(await invoke<number[]>("pty_detach_all"));
}

export function liveAtBoot(): ReadonlySet<number> {
  return live;
}

export type Claimed = {
  tabs: Tab[];
  /** Leaf id to the live shell it takes over. */
  claims: Map<number, number>;
};

/**
 * Keeps a restored leaf's binding only where its shell is still live, and
 * only for the first leaf naming it: two leaves on one shell would each draw
 * half of it.
 */
export function claimLiveShells(
  tabs: Tab[],
  liveIds: ReadonlySet<number>,
): Claimed {
  const claims = new Map<number, number>();
  const taken = new Set<number>();
  const walk = (node: PaneNode): PaneNode => {
    if (isLeaf(node)) {
      if (node.pty === undefined) return node;
      const { pty, ...rest } = node;
      if (!liveIds.has(pty) || taken.has(pty)) return rest;
      taken.add(pty);
      claims.set(node.id, pty);
      return node;
    }
    return { ...node, children: node.children.map(walk) };
  };
  const out = tabs.map((t) =>
    t.kind === "terminal" && !t.remote
      ? { ...t, paneTree: walk(t.paneTree) }
      : t,
  );
  return { tabs: out, claims };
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

/** Ends every desktop shell no restored leaf took, so none runs unseen. */
export async function reapUnclaimed(keep: Iterable<number>): Promise<void> {
  const closed = await invoke<number>("pty_reap_unclaimed", {
    keep: [...keep],
  });
  if (closed > 0) console.info(`[hylla] closed ${closed} unclaimed shell(s)`);
}
