import type { Tab } from "@/modules/tabs/lib/useTabs";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { hasLeaf, isLeaf, leafIds, type PaneNode, removeLeaf } from "./panes";

/**
 * Desktop shells still running when this page loaded: those kept across a
 * page reload, and on a launch those the terminal service kept from the last
 * one, ended shells included.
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
 * half of it. A leaf whose shell is no longer live goes, and a tab left with
 * no leaf goes with it: that terminal was closed, and a closed terminal never
 * comes back as a new shell (DL-660 item 2).
 */
export function claimLiveShells(
  tabs: Tab[],
  liveIds: ReadonlySet<number>,
): Claimed {
  const claims = new Map<number, number>();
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
        const { pty, ...rest } = node;
        if (!liveIds.has(pty)) {
          closed.push(node.id);
          return rest;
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
  return { tabs: out, claims };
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
