import type { Tab } from "@/modules/tabs/lib/useTabs";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { isLeaf, type PaneNode } from "./panes";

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
  /** Leaves whose saved shell is gone: each starts a new one, and says so. */
  gone: number[];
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
  const gone: number[] = [];
  const taken = new Set<number>();
  const walk = (node: PaneNode): PaneNode => {
    if (isLeaf(node)) {
      if (node.pty === undefined) return node;
      const { pty, ...rest } = node;
      if (!liveIds.has(pty)) {
        gone.push(node.id);
        return rest;
      }
      if (taken.has(pty)) return rest;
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
  return { tabs: out, claims, gone };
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
