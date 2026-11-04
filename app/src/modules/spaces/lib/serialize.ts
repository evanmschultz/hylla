import type { KanbanAttachment } from "@/lib/hylla";
import { VIEW_NAME } from "@/lib/viewNames";
import {
  relinkCardFile,
  savedAttachment,
} from "@/modules/editor/lib/cardFileLink";
import { linkedFile } from "@/modules/editor/lib/linkedFiles";
import { givenTitle, sessionName } from "@/modules/tabs/lib/sessionName";
import { tabMirroring } from "@/modules/tabs/lib/shellTabs";
import {
  type EditorTab,
  type FeatureKind,
  type FeatureTab,
  HOME_TITLE,
  type HomeTab,
  type MarkdownTab,
  type PreviewTab,
  type Tab,
  type TerminalTab,
} from "@/modules/tabs/lib/useTabs";
import {
  isLeaf,
  type PaneNode,
  type SplitDir,
} from "@/modules/terminal/lib/panes";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";

/** Opens a fresh link to a desktop session; absent where no desktop is paired. */
export type ReattachDesktopSession = (
  sessionId: number,
  shellPid?: number,
) => RemoteTarget | null;

const FEATURE_TITLE: Record<FeatureKind, string> = VIEW_NAME;

/** The shell a leaf is bound to now, or null. */
export type PtyOf = (leafId: number) => number | null;

export type SerializedNode =
  /**
   * `pty` lets a reload find the leaf's running shell; a relaunch finds none.
   * `launch` is the user's command for the new shell a relaunch gives it.
   */
  | {
      kind: "leaf";
      cwd?: string;
      active?: boolean;
      pty?: number;
      launch?: string;
    }
  | {
      kind: "split";
      dir: SplitDir;
      children: SerializedNode[];
      /** The person's sizes, percent per child (DL-606). */
      sizes?: number[];
    };

export type SerializedTab =
  | {
      kind: "terminal";
      tree: SerializedNode;
      blocks?: boolean;
      customTitle?: string;
      /**
       * The terminal service's name for it when last shown. A shell gone by
       * the next launch is named by nothing else, and its tab stays (DL-661).
       */
      sessionTitle?: string;
    }
  /**
   * `attachment`: the card's file it was read by, read by that id again.
   * `cardId`: the card it was opened from, opened again under it.
   */
  | {
      kind: "editor";
      path: string;
      attachment?: KanbanAttachment;
      cardId?: string;
    }
  | { kind: "preview"; url: string }
  | {
      kind: "markdown";
      path: string;
      attachment?: KanbanAttachment;
      cardId?: string;
    }
  | { kind: "feature"; feature: FeatureKind }
  /** The Welcome screen: a relaunch shows it again where it was, never a shell. */
  | { kind: "home" }
  /**
   * The session id and the shell behind it: the link it rode is gone after a
   * relaunch, and the desktop reuses ids across its own relaunches.
   */
  | {
      kind: "desktop-session";
      sessionId: number;
      shellPid?: number;
      customTitle?: string;
    };

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

function titleFromUrl(url: string): string {
  try {
    return new URL(url).host || url;
  } catch {
    return url || "preview";
  }
}

function serializeNode(
  node: PaneNode,
  activeLeafId: number,
  ptyOf: PtyOf,
): SerializedNode {
  if (isLeaf(node)) {
    // A leaf not yet shown still holds the shell it was restored with.
    const pty = ptyOf(node.id) ?? node.pty;
    return {
      kind: "leaf",
      ...(node.cwd !== undefined && { cwd: node.cwd }),
      ...(node.id === activeLeafId && { active: true }),
      ...(pty !== undefined && { pty }),
      ...(node.launch !== undefined && { launch: node.launch }),
    };
  }
  return {
    kind: "split",
    dir: node.dir,
    children: node.children.map((c) => serializeNode(c, activeLeafId, ptyOf)),
    ...(node.sizes !== undefined && { sizes: [...node.sizes] }),
  };
}

/** Stored sizes, when they are one finite share per pane. */
function fittingSizes(sizes: unknown, panes: number): number[] | undefined {
  return Array.isArray(sizes) &&
    sizes.length === panes &&
    sizes.every((s) => typeof s === "number" && Number.isFinite(s) && s > 0)
    ? (sizes as number[])
    : undefined;
}

export function isSerializableTab(tab: Tab): boolean {
  switch (tab.kind) {
    case "terminal":
      return !tab.private;
    case "editor":
    case "preview":
    case "markdown":
    case "graph":
    case "kanban":
    case "home":
      return true;
    default:
      return false;
  }
}

function serializeTab(tab: Tab, ptyOf: PtyOf): SerializedTab | null {
  if (!isSerializableTab(tab)) return null;
  switch (tab.kind) {
    case "terminal":
      // A mirrored session saved as a pane tree would restore as a local shell.
      if (tab.remote) {
        // Only a name the reader typed is saved. The terminal's own name is
        // made again from its number, in whatever words this build uses.
        const given = givenTitle(tab.customTitle, tab.remote.sessionId);
        return {
          kind: "desktop-session",
          sessionId: tab.remote.sessionId,
          ...(tab.remote.shellPid !== undefined && {
            shellPid: tab.remote.shellPid,
          }),
          ...(given !== undefined && { customTitle: given }),
        };
      }
      return {
        kind: "terminal",
        tree: serializeNode(tab.paneTree, tab.activeLeafId, ptyOf),
        ...(tab.blocks && { blocks: true }),
        ...(tab.customTitle !== undefined && { customTitle: tab.customTitle }),
        ...(tab.sessionTitle && { sessionTitle: tab.sessionTitle }),
      };
    case "editor":
    case "markdown": {
      const link = linkedFile(tab.path);
      const attachment = link?.attachment;
      const cardId = link?.cardId;
      return {
        kind: tab.kind,
        path: tab.path,
        ...(attachment !== undefined && { attachment }),
        ...(attachment !== undefined && cardId !== undefined && { cardId }),
      };
    }
    case "preview":
      return { kind: "preview", url: tab.url };
    case "graph":
    case "kanban":
      return { kind: "feature", feature: tab.kind };
    case "home":
      return { kind: "home" };
    default:
      return null;
  }
}

export function serializeTabs(
  tabs: Tab[],
  ptyOf: PtyOf = () => null,
): SerializedTab[] {
  const out: SerializedTab[] = [];
  for (const tab of tabs) {
    const s = serializeTab(tab, ptyOf);
    if (s) out.push(s);
  }
  return out;
}

type HydratedTree = {
  tree: PaneNode;
  activeLeafId: number;
  firstLeafCwd?: string;
};

function hydrateNode(
  node: SerializedNode,
  allocId: () => number,
  acc: { activeLeafId: number | null },
): PaneNode {
  if (node.kind === "leaf") {
    const id = allocId();
    if (node.active && acc.activeLeafId === null) acc.activeLeafId = id;
    return {
      kind: "leaf",
      id,
      ...(node.cwd !== undefined && { cwd: node.cwd }),
      ...(typeof node.pty === "number" && { pty: node.pty }),
      // Kept as stored, whatever it holds: the shell refuses a bad one out loud
      // (useTerminalSession), where dropping it here would lose it silently.
      ...(node.launch !== undefined && { launch: node.launch }),
    };
  }
  const children = node.children.map((c) => hydrateNode(c, allocId, acc));
  if (children.length === 0) return { kind: "leaf", id: allocId() };
  if (children.length === 1) return children[0];
  // Only what fits the panes as stored: a pane dropped as it was restored
  // lays the split out anew.
  const sizes =
    children.length === node.children.length
      ? fittingSizes(node.sizes, children.length)
      : undefined;
  return {
    kind: "split",
    id: allocId(),
    dir: node.dir,
    children,
    ...(sizes !== undefined && { sizes }),
  };
}

function hydrateTree(
  tree: SerializedNode,
  allocId: () => number,
): HydratedTree {
  const acc: { activeLeafId: number | null } = { activeLeafId: null };
  const paneTree = hydrateNode(tree, allocId, acc);
  const leaves = collectLeaves(paneTree);
  const activeLeafId = acc.activeLeafId ?? leaves[0]?.id ?? allocId();
  const firstLeafCwd =
    leaves.find((l) => l.id === activeLeafId)?.cwd ?? leaves[0]?.cwd;
  return { tree: paneTree, activeLeafId, firstLeafCwd };
}

function collectLeaves(node: PaneNode): Array<{ id: number; cwd?: string }> {
  if (isLeaf(node)) return [{ id: node.id, cwd: node.cwd }];
  return node.children.flatMap(collectLeaves);
}

/**
 * The shell a saved pane tree was on: its active pane's, else the first one
 * saved with one.
 */
function savedShell(tree: SerializedNode): number | undefined {
  const leaves: { active?: boolean; pty?: number }[] = [];
  const walk = (node: SerializedNode) => {
    if (node.kind === "leaf") leaves.push(node);
    else for (const c of node.children) walk(c);
  };
  walk(tree);
  const withShell = leaves.filter((l) => typeof l.pty === "number");
  return (withShell.find((l) => l.active) ?? withShell[0])?.pty;
}

/** A phone tab mirroring desktop terminal `sessionId`. */
function mirrorTab(
  sessionId: number,
  shellPid: number | undefined,
  customTitle: string | undefined,
  spaceId: string,
  allocId: () => number,
  reattach: ReattachDesktopSession | undefined,
): TerminalTab | null {
  const remote = reattach?.(sessionId, shellPid);
  if (!remote) return null;
  const leafId = allocId();
  const given = givenTitle(customTitle, sessionId);
  // Cold: the attach runs on activation, and a session the desktop has since
  // closed reports its failure inside the tab. Only a name the reader typed is
  // the tab's own; the terminal's name comes from the terminal service, which
  // may have changed it meanwhile.
  return {
    id: allocId(),
    kind: "terminal",
    spaceId,
    cold: true,
    title: given ?? sessionName(sessionId),
    ...(given !== undefined && { customTitle: given }),
    paneTree: { kind: "leaf", id: leafId },
    activeLeafId: leafId,
    remote,
  };
}

/**
 * A card's file is read again by the attachment id it was read by; a saved
 * record that is no attachment leaves the file to be read as any other.
 */
function relink(path: string, saved: unknown, cardId: unknown): void {
  const a = savedAttachment(saved);
  if (a === null) return;
  relinkCardFile(path, a, typeof cardId === "string" ? cardId : undefined);
}

function hydrateTab(
  s: SerializedTab,
  spaceId: string,
  allocId: () => number,
  reattach: ReattachDesktopSession | undefined,
): Tab | null {
  switch (s.kind) {
    case "desktop-session": {
      if (typeof s.sessionId !== "number") return null;
      return mirrorTab(
        s.sessionId,
        typeof s.shellPid === "number" ? s.shellPid : undefined,
        s.customTitle,
        spaceId,
        allocId,
        reattach,
      );
    }
    case "feature":
      if (s.feature !== "graph" && s.feature !== "kanban") return null;
      return {
        id: allocId(),
        kind: s.feature,
        spaceId,
        cold: true,
        title: FEATURE_TITLE[s.feature],
      } satisfies FeatureTab;
    case "home":
      return {
        id: allocId(),
        kind: "home",
        spaceId,
        cold: true,
        title: HOME_TITLE,
      } satisfies HomeTab;
    case "terminal": {
      // Where desktop terminals are mirrored, the phone: it never owns a
      // terminal (DL-645 item 1). A tab an older build saved on a shell the
      // phone opened mirrors that shell, which the desktop now holds as its
      // own; one saved with no shell started none, and is not restored.
      if (reattach !== undefined) {
        const pty = savedShell(s.tree);
        return pty === undefined
          ? null
          : mirrorTab(
              pty,
              undefined,
              s.customTitle,
              spaceId,
              allocId,
              reattach,
            );
      }
      const { tree, activeLeafId, firstLeafCwd } = hydrateTree(s.tree, allocId);
      const title =
        s.customTitle ??
        (firstLeafCwd ? basename(firstLeafCwd) : s.blocks ? "blocks" : "shell");
      return {
        id: allocId(),
        kind: "terminal",
        spaceId,
        cold: true,
        title,
        cwd: firstLeafCwd,
        paneTree: tree,
        activeLeafId,
        ...(s.blocks && { blocks: true }),
        ...(s.customTitle !== undefined && { customTitle: s.customTitle }),
        // The service's name for a live shell replaces it once listed.
        ...(typeof s.sessionTitle === "string" &&
          s.sessionTitle !== "" && { sessionTitle: s.sessionTitle }),
      } satisfies TerminalTab;
    }
    case "editor":
      relink(s.path, s.attachment, s.cardId);
      return {
        id: allocId(),
        kind: "editor",
        spaceId,
        cold: true,
        title: basename(s.path),
        path: s.path,
        dirty: false,
        preview: false,
      } satisfies EditorTab;
    case "preview":
      return {
        id: allocId(),
        kind: "preview",
        spaceId,
        cold: true,
        title: titleFromUrl(s.url),
        url: s.url,
      } satisfies PreviewTab;
    case "markdown":
      relink(s.path, s.attachment, s.cardId);
      return {
        id: allocId(),
        kind: "markdown",
        spaceId,
        cold: true,
        title: basename(s.path),
        path: s.path,
      } satisfies MarkdownTab;
    default:
      return null;
  }
}

export function freshTerminalTab(
  spaceId: string,
  cwd: string | null,
  allocId: () => number,
): TerminalTab {
  const leafId = allocId();
  return {
    id: allocId(),
    kind: "terminal",
    spaceId,
    cold: true,
    title: cwd ? basename(cwd) : "shell",
    cwd: cwd ?? undefined,
    paneTree: { kind: "leaf", id: leafId, ...(cwd && { cwd }) },
    activeLeafId: leafId,
  };
}

/**
 * `restored` is every tab already brought back for other spaces. One desktop
 * shell is one terminal whichever space it was saved in: opening it looks
 * across all of them, so restoring it must too.
 */
export function hydrateTabs(
  serialized: SerializedTab[],
  spaceId: string,
  allocId: () => number,
  reattach?: ReattachDesktopSession,
  restored: readonly Tab[] = [],
): Tab[] {
  if (!Array.isArray(serialized)) return [];
  const out: Tab[] = [];
  for (const s of serialized) {
    try {
      const tab = hydrateTab(s, spaceId, allocId, reattach);
      if (!tab) continue;
      // A saved list can hold one desktop shell several times; it comes back
      // as one tab, since each copy would open the same terminal.
      if (
        tab.kind === "terminal" &&
        tab.remote !== undefined &&
        (tabMirroring(out, tab.remote) !== null ||
          tabMirroring(restored, tab.remote) !== null)
      ) {
        continue;
      }
      out.push(tab);
    } catch {
      // Skip corrupted entries rather than failing the whole restore.
    }
  }
  return out;
}
