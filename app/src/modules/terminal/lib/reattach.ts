import type { Tab } from "@/modules/tabs/lib/useTabs";
import { invoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import { hasLeaf, isLeaf, leafIds, type PaneNode, removeLeaf } from "./panes";

/** The banner that says the terminals could not be read: one, however many reads fail. */
export const UNREAD_BANNER = "terminal-read";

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
  /**
   * `running`: the computer's list says the shell runs, and only joining it
   * failed; without it, whether the shell runs could not be read.
   */
  | { kind: "unread"; error: string; running?: true };

let boot: BootShells = { kind: "unasked" };

/** `Detached` in `src-tauri/src/modules/pty/mod.rs`: what both reads answer. */
type Detached = { live: number[]; closed: number[]; ended: ShellsEnded };

const isShellIds = (v: unknown): v is number[] =>
  Array.isArray(v) && v.every((id) => Number.isInteger(id));

/**
 * Refuses an answer not shaped as the desktop's. A wrong shape
 * read as given could pass as "no shells" and close or keep the wrong tabs; as
 * a failed read, every saved tab stays as saved (DL-661 item 3).
 */
function readDetached(
  cmd: "pty_detach_all" | "pty_shells_read",
  got: unknown,
): Extract<BootShells, { kind: "read" }> {
  const d =
    typeof got === "object" && got !== null && !Array.isArray(got)
      ? (got as Partial<Record<keyof Detached, unknown>>)
      : {};
  const { live, closed, ended } = d;
  if (
    !isShellIds(live) ||
    !isShellIds(closed) ||
    (ended !== "restart" && ended !== "stopped")
  )
    throw new Error(
      `${cmd} answered ${JSON.stringify(got) ?? String(got)}, not {live, closed, ended}`,
    );
  return {
    kind: "read",
    live: new Set(live),
    closed: new Set(closed),
    ended,
  };
}

/**
 * Cuts every desktop shell off the page that just went away, before any tab
 * of this page opens one. The shells keep running; their output waits in the
 * replay ring. A failure is kept for the restore, which then changes nothing,
 * and thrown on for the caller to log.
 */
export async function detachForReload(): Promise<void> {
  try {
    boot = readDetached("pty_detach_all", await invoke("pty_detach_all"));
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
 * Reads which shells live again, as a loading page does, for panes the first
 * read could not. Unlike that read it cuts no shown tab off its shell.
 */
export async function readShellsAgain(): Promise<BootShells> {
  try {
    return readDetached("pty_shells_read", await invoke("pty_shells_read"));
  } catch (e) {
    return { kind: "failed", error: String(e) };
  }
}

/**
 * A phone's Try again on a tab this window could not read, passed on by the
 * computer; `READ_AGAIN_EVENT` in `src-tauri/src/modules/pty/mod.rs` must
 * match.
 */
export const READ_AGAIN_EVENT = "hylla:pty-read-again";

/**
 * Said by the window when a read it was asked for again still fails. A phone
 * hears it through the computer, so the Try again it asked for never ends
 * with no word.
 */
export const READ_AGAIN_FAILED_EVENT = "hylla:pty-read-again-failed";

/** Who reads the shells again: the window, which holds the tabs. */
let readAgain: (() => Promise<void>) | null = null;

/** The window takes "Try again" from every pane; one at a time. */
export function onShellsAgain(fn: () => Promise<void>): () => void {
  readAgain = fn;
  return () => {
    if (readAgain === fn) readAgain = null;
  };
}

/** A pane's "Try again": every pane the first read could not, read again. */
export async function askShellsAgain(): Promise<void> {
  if (readAgain === null) {
    // Nothing is there to read them: said, never a button that does nothing.
    console.error("[hylla] Try again on a terminal: no window reads shells");
    toast.error("Could not read which terminals are running", {
      id: UNREAD_BANNER,
      description: "This window cannot read them. Restart Hylla to try again.",
    });
    return;
  }
  await readAgain();
}

/** What a second read means for the panes the first could not read. */
export type UnreadSettled = {
  /** Leaf id to the live shell it takes back. */
  claims: Map<number, number>;
  /** Panes whose shell a person closed: they go (DL-660 item 2). */
  closed: number[];
  /** Leaf id to what it says now in place of a shell. */
  ended: Map<number, EndedNotice>;
  /** Live shells no pane names, each owed a tab of its own, as at a launch. */
  untabbed: number[];
};

/**
 * The same rules as {@link claimLiveShells}, for only the panes `unread`
 * names; every other pane is as it is. `held` is the shell a pane shows now.
 * A read that fails again changes nothing but the words each pane says.
 */
export function settleUnreadShells(
  tabs: readonly Tab[],
  shells: BootShells,
  unread: (leafId: number) => boolean,
  held: (leafId: number) => number | null,
): UnreadSettled {
  const out: UnreadSettled = {
    claims: new Map(),
    closed: [],
    ended: new Map(),
    untabbed: [],
  };
  const named = new Set<number>();
  const asked: [number, number][] = [];
  for (const t of tabs) {
    if (t.kind !== "terminal" || t.remote) continue;
    const saved = new Map<number, number>();
    const walk = (node: PaneNode) => {
      if (isLeaf(node)) {
        if (node.pty !== undefined) saved.set(node.id, node.pty);
      } else for (const c of node.children) walk(c);
    };
    walk(t.paneTree);
    for (const leafId of leafIds(t.paneTree)) {
      const pty = held(leafId) ?? saved.get(leafId);
      if (pty === undefined) continue;
      named.add(pty);
      if (unread(leafId)) asked.push([leafId, pty]);
    }
  }
  if (shells.kind === "unasked") return out;
  if (shells.kind === "failed") {
    for (const [leafId] of asked)
      out.ended.set(leafId, { kind: "unread", error: shells.error });
    return out;
  }
  const taken = new Set<number>();
  for (const [leafId, pty] of asked) {
    if (shells.live.has(pty) && !taken.has(pty)) {
      taken.add(pty);
      out.claims.set(leafId, pty);
    } else if (shells.closed.has(pty)) out.closed.push(leafId);
    else out.ended.set(leafId, { kind: "ended", why: shells.ended });
  }
  out.untabbed = [...shells.live]
    .filter((pty) => !named.has(pty))
    .sort((a, b) => a - b);
  return out;
}

/**
 * A read of the terminals worked, whichever read it was: the banner saying
 * they could not be read is no longer true. Each pane still unread keeps its
 * own Try again.
 */
export function terminalsReadAgain(): void {
  toast.dismiss(UNREAD_BANNER);
}

/**
 * Tells the person, once, that the desktop could not say which shells are
 * running, so every saved tab was kept as it was. The detail is on each pane.
 */
export function sayShellsUnread(): void {
  if (boot.kind !== "failed") return;
  toast.error("Could not read which terminals are running", {
    id: UNREAD_BANNER,
    description:
      "Every saved tab is kept as it was. Each one shows the detail and can read them again.",
  });
}

/**
 * Tells the person, once, about the terminal service: that their terminals
 * could not move to this version's, say. Nothing to say is the usual case.
 * The title is the desktop's, which knows which of those it is saying.
 * `ServiceNotice` in `src-tauri/src/modules/pty/mod.rs`.
 */
export async function sayTerminalServiceNotice(): Promise<void> {
  const notice = await invoke<{ title: string; words: string } | null>(
    "pty_service_notice",
  );
  if (!notice) return;
  toast.warning(notice.title, {
    id: "terminal-service",
    description: notice.words,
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
