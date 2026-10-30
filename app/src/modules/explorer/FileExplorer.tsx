import { Button } from "@/components/ui/button";
import { ClippedText } from "@/components/ui/clipped-text";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { nextBackOrder, pushBack } from "@/lib/back";
import { linkRemoved, onLinkRemoved } from "@/lib/remote/linkStatus";
import { cn } from "@/lib/utils";
import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import type { GitStatusSnapshot } from "@/modules/ai/lib/native";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useGlobalShortcuts } from "@/modules/shortcuts";
import ArrowLeft01Icon from "@hugeicons/core-free-icons/ArrowLeft01Icon";
import FileAddIcon from "@hugeicons/core-free-icons/FileAddIcon";
import Folder01Icon from "@hugeicons/core-free-icons/Folder01Icon";
import FolderAddIcon from "@hugeicons/core-free-icons/FolderAddIcon";
import Refresh01Icon from "@hugeicons/core-free-icons/Refresh01Icon";
import Search01Icon from "@hugeicons/core-free-icons/Search01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import {
  Fragment,
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { ExplorerSearch, type ExplorerSearchHandle } from "./ExplorerSearch";
import { InlineInput } from "./InlineInput";
import {
  copyToClipboard,
  relativePath,
  revealInFinder,
} from "./lib/contextActions";
import { drillFolder } from "./lib/drill";
import type { GitStatusCode } from "./lib/gitStatusUtils";
import { fileIconUrl, folderIconUrl, useIconMode } from "./lib/iconResolver";
import { COMPACT_CONTENT, COMPACT_ITEM } from "./lib/menuItemClass";
import { useExplorerDnd } from "./lib/useExplorerDnd";
import { useExplorerFileDrop } from "./lib/useExplorerFileDrop";
import { joinPath, useFileTree } from "./lib/useFileTree";
import { useGitStatus } from "./lib/useGitStatus";
import { useConfirmedMove } from "./MoveConfirm";
import {
  DRILL_ROW_INSET,
  EntryRow,
  PendingRow,
  type RowActions,
  StatusRow,
} from "./TreeRow";

export type FileExplorerHandle = {
  focus: () => void;
  isFocused: () => boolean;
  focusSearch: () => void;
};

type Props = {
  rootPath: string | null;
  activeFilePath?: string | null;
  onOpenFile: (path: string, pin?: boolean) => void;
  onPathRenamed?: (from: string, to: string) => void;
  onPathDeleted?: (path: string) => void;
  onRevealInTerminal?: (path: string) => void;
  /** Offered only on a build with the in-app AI chat, which it feeds. */
  onAttachToAgent?: (path: string) => void;
  gitStatus?: GitStatusSnapshot | null;
  /**
   * Told the folder a person choosing a folder here means: the folder row
   * selected, else the folder on screen. Lets the same browser choose a
   * folder, as it does when a project's attachments need one.
   */
  onFolderShown?: (folder: string) => void;
  /**
   * One folder at a time, moved through by a finger, as on the phone. The
   * phone build's own default; a page showing the phone's list elsewhere says
   * so.
   */
  drill?: boolean;
  /**
   * A browser for choosing a folder: nothing in it can be moved, renamed or
   * deleted, so looking for a place never changes one, and nothing in it
   * acts outside it. Making a folder is the one thing it offers.
   */
  browseOnly?: boolean;
  /**
   * A folder below the root to open at, shown as the folder meant: the
   * browser can still go up to the root. Read when the root is set.
   */
  openAt?: string;
};

/** How many folders above the path line names; the rest are in its menu. */
const PATH_NEAREST = 2;

/** The phone's margin, where the title, the path line and each row start. */
const DRILL_INSET_CLASS = "pl-4";

/** One rendered row in the flattened, virtualized explorer tree. */
export type ExplorerRow =
  | {
      kind: "entry";
      key: string;
      path: string;
      name: string;
      isDir: boolean;
      isLink: boolean;
      isExpanded: boolean;
      depth: number;
      gitignored: boolean;
      gitStatusCode: GitStatusCode | null;
    }
  | {
      kind: "rename";
      key: string;
      path: string;
      name: string;
      isDir: boolean;
      isLink: boolean;
      isExpanded: boolean;
      depth: number;
      gitignored: boolean;
      gitStatusCode: GitStatusCode | null;
    }
  | { kind: "pending"; key: string; depth: number; pendingKind: "file" | "dir" }
  | {
      kind: "status";
      key: string;
      depth: number;
      tone: "muted" | "error";
      message: string;
    };

const ROW_HEIGHT = 24;
const OVERSCAN = 8;
/** The phone's list opens no folder beneath itself. */
const NONE_OPEN: ReadonlySet<string> = new Set();
/**
 * How long the phone's list ignores taps after it changes folder. A new list
 * lands under the finger, so the second tap of a double tap would otherwise
 * act on a row the reader never saw.
 */
const MOVE_SETTLE_MS = 300;
/**
 * How far from the tap that moved the list a second tap may land and still be
 * the stray half of a double tap. A finger's second tap of a double tap lands
 * within a few px of its first; an activation elsewhere is a reader's own.
 */
const STRAY_TAP_RADIUS_PX = 24;
/** A click's point is the move's start only if the move follows in this time. */
const TAP_TO_MOVE_MS = 100;

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

function parentOf(path: string, fallback: string): string {
  const i = path.lastIndexOf("/");
  return i > 0 ? path.slice(0, i) : fallback;
}

/** The folders above `folder` up to and including `root`, nearest first. */
function foldersAbove(folder: string, root: string): string[] {
  const out: string[] = [];
  let at = folder;
  while (at !== root && at.startsWith(`${root}/`)) {
    at = parentOf(at, root);
    out.push(at);
  }
  return out;
}

/**
 * The phone's way up: one short line that starts at the folder the reader is
 * in and runs up from there. One chevron leads it, on back; the folders above
 * follow as names, each one tap up to it. Past the nearest few, the rest are
 * in one menu, nearest first.
 */
function PathLine({
  above,
  onGo,
}: {
  above: readonly string[];
  onGo: (folder: string, event: React.MouseEvent) => void;
}) {
  const near = above.slice(0, PATH_NEAREST);
  const far = above.slice(PATH_NEAREST);
  return (
    <nav
      aria-label="Folders above"
      data-testid="explorer-path"
      // Each part's own padding brings its first mark to the rows' inset.
      className="flex shrink-0 items-center border-b border-border/60 pr-1.5 pl-3 text-body"
    >
      {near.map((folder, i) => (
        <Fragment key={folder}>
          {i > 0 ? <PathDot /> : null}
          <Button
            variant="ghost"
            size="touch"
            // Text, not a row of buttons: the parts read as one line. The
            // chevron's own edge is the rows' edge.
            className={cn(
              "min-w-(--touch-target) max-w-[45%] shrink gap-0.5 rounded-md px-1 text-body font-normal",
              // A short name sits in the middle of its touch-size box, so the
              // dots either side of it stay even.
              i === 0
                ? "justify-start text-primary"
                : "justify-center text-muted-foreground",
            )}
            aria-label={`Up to ${basename(folder)}`}
            data-testid={i === 0 ? "explorer-back" : undefined}
            onClick={(event) => onGo(folder, event)}
          >
            {i === 0 ? (
              <HugeiconsIcon icon={ArrowLeft01Icon} strokeWidth={2} />
            ) : null}
            <span className="min-w-0 truncate">{basename(folder)}</span>
          </Button>
        </Fragment>
      ))}
      {far.length > 0 ? <PathDot /> : null}
      {far.length > 0 ? (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="touch"
              className="shrink-0 rounded-md px-2 font-normal text-muted-foreground"
              aria-label="More folders above"
            >
              …
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="min-w-44">
            {far.map((folder) => (
              <DropdownMenuItem
                key={folder}
                // A name too long for the menu wraps; it is never cut.
                className="wrap-anywhere"
                onSelect={() => onGo(folder, NO_TAP)}
              >
                <HugeiconsIcon
                  icon={Folder01Icon}
                  className="size-3.5 text-muted-foreground"
                  strokeWidth={1.75}
                />
                {basename(folder)}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
    </nav>
  );
}

/** Between two parts of the path line; nothing a reader or a finger takes. */
function PathDot() {
  return (
    <span aria-hidden="true" className="shrink-0 px-0.5 text-muted-foreground">
      ·
    </span>
  );
}

/** A browser for choosing a folder renames nothing. */
const NO_RENAME = () => {};

/** A pick from a menu: no tap point that could be the stray half of one. */
const NO_TAP = { detail: 0 } as React.MouseEvent;

/** Stable DOM identity joining the owning tree and exact filesystem path. */
export function explorerTreeItemId(treeId: string, path: string): string {
  return `${treeId}-item-${encodeURIComponent(path)}`;
}

/** Keep the active descendant mounted even when it is outside the viewport. */
export function includeExplorerActiveIndex(
  indexes: number[],
  selectedRowIndex: number | undefined,
): number[] {
  if (selectedRowIndex === undefined || indexes.includes(selectedRowIndex)) {
    return indexes;
  }
  indexes.push(selectedRowIndex);
  indexes.sort((a, b) => a - b);
  return indexes;
}

/** Pure result for one horizontal tree-navigation key. */
export type ExplorerHorizontalNavigation =
  | { type: "select"; path: string }
  | { type: "toggle"; path: string }
  | { type: "none" };

/** Resolve WAI-ARIA left/right navigation against the visible tree only. */
export function resolveExplorerHorizontalNavigation(
  key: "ArrowLeft" | "ArrowRight",
  selectedPath: string | null,
  rootPath: string,
  entryPaths: readonly string[],
  rows: readonly ExplorerRow[],
  entryIndexByPath: ReadonlyMap<string, number>,
): ExplorerHorizontalNavigation {
  if (selectedPath === null) return { type: "none" };
  const currentIdx = entryPaths.indexOf(selectedPath);
  if (currentIdx < 0) return { type: "none" };
  const rowIndex = entryIndexByPath.get(selectedPath);
  const row = rowIndex !== undefined ? rows[rowIndex] : undefined;
  if (row?.kind !== "entry") return { type: "none" };

  if (key === "ArrowRight") {
    if (!row.isDir) return { type: "none" };
    if (!row.isExpanded) return { type: "toggle", path: row.path };

    const nextPath = entryPaths[currentIdx + 1];
    const nextRowIndex =
      nextPath !== undefined ? entryIndexByPath.get(nextPath) : undefined;
    const nextRow = nextRowIndex !== undefined ? rows[nextRowIndex] : undefined;
    if (
      nextRow?.kind === "entry" &&
      nextRow.depth === row.depth + 1 &&
      parentOf(nextRow.path, rootPath) === row.path
    ) {
      return { type: "select", path: nextRow.path };
    }
    return { type: "none" };
  }

  if (row.isDir && row.isExpanded) {
    return { type: "toggle", path: row.path };
  }
  const parent = parentOf(row.path, rootPath);
  if (parent !== rootPath && entryIndexByPath.has(parent)) {
    return { type: "select", path: parent };
  }
  return { type: "none" };
}

/** Whether focus on a tree descendant should return to the composite tree. */
export function shouldReturnExplorerFocusToTree(target: {
  tagName: string;
  isContentEditable: boolean;
}): boolean {
  return (
    target.tagName !== "INPUT" &&
    target.tagName !== "TEXTAREA" &&
    !target.isContentEditable
  );
}

/** Decide whether one active-file transition must republish tree selection. */
export function resolveExplorerActiveSync(
  activePath: string | null | undefined,
  activePathIsVisible: boolean,
  selectedPath: string | null,
  lastSyncedPath: string | null,
): {
  lastSyncedPath: string | null;
  selectPath: string | null;
  revealPath: string | null;
} {
  if (!activePath || !activePathIsVisible) {
    return {
      lastSyncedPath: null,
      selectPath: null,
      revealPath: null,
    };
  }
  if (activePath === lastSyncedPath) {
    return {
      lastSyncedPath,
      selectPath: null,
      revealPath: null,
    };
  }
  return {
    lastSyncedPath: activePath,
    selectPath: selectedPath === activePath ? null : activePath,
    revealPath: activePath,
  };
}

function buildRows(
  rootPath: string,
  nodes: ReturnType<typeof useFileTree>["nodes"],
  expandedPaths: ReadonlySet<string>,
  renaming: ReturnType<typeof useFileTree>["renaming"],
  pendingCreate: ReturnType<typeof useFileTree>["pendingCreate"],
  lookup: (path: string) => GitStatusCode | null,
): { rows: ExplorerRow[]; entryIndexByPath: Map<string, number> } {
  const rows: ExplorerRow[] = [];
  const entryIndexByPath = new Map<string, number>();

  const walk = (parent: string, depth: number, parentIgnored: boolean) => {
    const node = nodes[parent];
    if (node?.status !== "loaded") return;
    for (const entry of node.entries) {
      const path = joinPath(parent, entry.name);
      const isLink = entry.kind === "symlink";
      // A link shows as a folder only once the person has opened it as one.
      const isDir = entry.kind === "dir" || (isLink && expandedPaths.has(path));
      const expanded = isDir && expandedPaths.has(path);
      const isRenaming = renaming === path;
      const gitignored = parentIgnored || entry.gitignored;
      const gitStatusCode = gitignored ? null : lookup(path);
      if (isRenaming) {
        rows.push({
          kind: "rename",
          key: `rename:${path}`,
          path,
          name: entry.name,
          isDir,
          isLink,
          isExpanded: expanded,
          depth,
          gitignored,
          gitStatusCode,
        });
      } else {
        entryIndexByPath.set(path, rows.length);
        rows.push({
          kind: "entry",
          key: path,
          path,
          name: entry.name,
          isDir,
          isLink,
          isExpanded: expanded,
          depth,
          gitignored,
          gitStatusCode,
        });
      }
      if (isDir && expanded) {
        const child = nodes[path];
        if (pendingCreate?.parentPath === path) {
          rows.push({
            kind: "pending",
            key: `pending:${path}`,
            depth: depth + 1,
            pendingKind: pendingCreate.kind,
          });
        }
        if (child?.status === "loading") {
          rows.push({
            kind: "status",
            key: `loading:${path}`,
            depth: depth + 1,
            tone: "muted",
            message: "Loading…",
          });
        } else if (child?.status === "error") {
          rows.push({
            kind: "status",
            key: `error:${path}`,
            depth: depth + 1,
            tone: "error",
            message: child.message,
          });
        } else if (child?.status === "loaded") {
          walk(path, depth + 1, gitignored);
        }
      }
    }
  };

  walk(rootPath, 0, false);
  return { rows, entryIndexByPath };
}

export const FileExplorer = memo(
  forwardRef<FileExplorerHandle, Props>(function FileExplorer(
    {
      rootPath,
      activeFilePath,
      onOpenFile,
      onPathRenamed,
      onPathDeleted,
      onRevealInTerminal,
      onAttachToAgent: attachWhenChatOn,
      gitStatus,
      onFolderShown,
      drill = isPhoneBuild(),
      browseOnly = false,
      openAt,
    },
    ref,
  ) {
    // One gate for both menus: the tree's and the search hits'.
    const onAttachToAgent = AI_CHAT_ON_THIS_BUILD
      ? attachWhenChatOn
      : undefined;
    const tree = useFileTree(rootPath, {
      onPathRenamed,
      onPathDeleted,
      openAt,
    });
    const gitDecorations = usePreferencesStore((s) => s.explorerGitDecorations);
    const iconMode = useIconMode();
    const { lookup: lookupGitStatus } = useGitStatus(
      rootPath,
      gitDecorations ? gitStatus : null,
      gitDecorations,
    );
    const [selectedPath, setSelectedPath] = useState<string | null>(null);
    const [isSearchOpen, setIsSearchOpen] = useState(false);
    const [isSearchActive, setIsSearchActive] = useState(false);
    const searchRef = useRef<ExplorerSearchHandle>(null);
    const containerRef = useRef<HTMLDivElement>(null);
    const scrollRef = useRef<HTMLDivElement>(null);
    const treeId = useId();
    const treeItemId = useCallback(
      (path: string) => explorerTreeItemId(treeId, path),
      [treeId],
    );

    // On the phone a folder is a place you move into: the list is one folder's
    // direct children. `listRoot` is that folder; on the desktop it is the
    // root, and everything below reads the same either way.
    const listRoot = useMemo(
      () =>
        drill && rootPath ? drillFolder(rootPath, tree.expanded) : rootPath,
      [drill, rootPath, tree.expanded],
    );
    const openFolders = drill ? NONE_OPEN : tree.expanded;

    const { rows, entryIndexByPath } = useMemo(() => {
      if (!listRoot)
        return {
          rows: [] as ExplorerRow[],
          entryIndexByPath: new Map<string, number>(),
        };
      return buildRows(
        listRoot,
        tree.nodes,
        openFolders,
        tree.renaming,
        tree.pendingCreate,
        lookupGitStatus,
      );
    }, [
      listRoot,
      tree.nodes,
      openFolders,
      tree.renaming,
      tree.pendingCreate,
      lookupGitStatus,
    ]);

    // True from a move between folders until the new list has been on screen
    // long enough to be read. The ref answers a tap in the same tick; the
    // state puts it in the DOM, where a test waits on it instead of on time.
    const [moving, setMoving] = useState(false);
    const movingRef = useRef(false);
    // Where the last tap on the list landed, and where the move it caused
    // began. A move begun by a key has no point, so no tap is held against it.
    const lastTapRef = useRef<{ x: number; y: number; at: number } | null>(
      null,
    );
    const moveFromRef = useRef<{ x: number; y: number } | null>(null);
    // Going up leaves the back control where it was, under the same finger,
    // and a second tap there is the reader going up again.
    const movedUpRef = useRef(false);
    const noteTap = useCallback((event: React.MouseEvent) => {
      lastTapRef.current =
        event.detail > 0
          ? { x: event.clientX, y: event.clientY, at: performance.now() }
          : null;
    }, []);
    const beginMove = useCallback((up: boolean) => {
      const tap = lastTapRef.current;
      moveFromRef.current =
        tap && performance.now() - tap.at < TAP_TO_MOVE_MS
          ? { x: tap.x, y: tap.y }
          : null;
      lastTapRef.current = null;
      movedUpRef.current = up;
      movingRef.current = true;
      setMoving(true);
    }, []);
    useEffect(() => {
      if (!moving) return;
      const id = window.setTimeout(() => {
        movingRef.current = false;
        setMoving(false);
      }, MOVE_SETTLE_MS);
      return () => window.clearTimeout(id);
    }, [moving]);

    const { expand, refresh, toggle } = tree;
    const openFolder = useCallback(
      (path: string) => {
        if (!drill) {
          toggle(path);
          return;
        }
        beginMove(false);
        // A folder the reader left is no longer watched, so one they come
        // back to is read again rather than shown as it was.
        refresh(path);
        expand(path);
      },
      [beginMove, drill, expand, refresh, toggle],
    );

    const { linkIsDir } = tree;
    const openLink = useCallback(
      (path: string) => {
        void linkIsDir(path).then(
          (isDir) => (isDir ? openFolder(path) : onOpenFile(path)),
          // A link that leads nowhere opens as a file, so the editor shows
          // the OS's own error for it.
          () => onOpenFile(path),
        );
      },
      [linkIsDir, onOpenFile, openFolder],
    );

    const rowActions = useMemo<RowActions>(
      () => ({
        toggle: openFolder,
        openLink,
        beginRename: browseOnly ? NO_RENAME : tree.beginRename,
        commitRename: tree.commitRename,
        cancelRename: tree.cancelRename,
      }),
      [
        browseOnly,
        openFolder,
        openLink,
        tree.beginRename,
        tree.commitRename,
        tree.cancelRename,
      ],
    );
    const renameInProgress =
      tree.renaming !== null || tree.pendingCreate !== null;

    const [menuTarget, setMenuTarget] = useState<{
      path: string;
      name: string;
      isDir: boolean;
    } | null>(null);
    const [deleteConfirm, setDeleteConfirm] = useState(false);
    // Bumped on every right-click so the menu content remounts and the popper
    // re-anchors to the new cursor (floating-ui won't reposition on an anchor
    // change alone, only on scroll/resize).
    const [menuNonce, setMenuNonce] = useState(0);

    const entryPaths = useMemo<string[]>(() => {
      const out: string[] = [];
      for (const row of rows) if (row.kind === "entry") out.push(row.path);
      return out;
    }, [rows]);

    const isDirAt = useCallback(
      (path: string): boolean | undefined => {
        const idx = entryIndexByPath.get(path);
        const row = idx !== undefined ? rows[idx] : undefined;
        return row?.kind === "entry" ? row.isDir : undefined;
      },
      [entryIndexByPath, rows],
    );
    const confirmedMove = useConfirmedMove({
      move: tree.movePath,
      isDir: isDirAt,
      touch: drill,
      root: rootPath,
    });
    const dnd = useExplorerDnd({
      // A drop on the list's empty space lands in the folder on screen.
      rootPath: listRoot ?? "",
      isDir: isDirAt,
      onMove: confirmedMove.request,
    });

    const fileDrop = useExplorerFileDrop({
      // As a move by drag: a drop on the list's empty space lands in the
      // folder on screen.
      rootPath: listRoot,
      isDir: isDirAt,
      onCopied: tree.refresh,
      // Choosing a folder copies nothing into one.
      enabled: !browseOnly,
    });

    const dropTargetDir = dnd.dropTargetDir ?? fileDrop.externalTargetDir;
    const rootIsDropTarget =
      dropTargetDir != null && dropTargetDir === listRoot;
    useEffect(() => {
      // Opening a folder moves the phone's list, which would pull the rows
      // out from under a drag; there a drop on the folder's row is the way in.
      if (drill) return;
      if (!dropTargetDir || dropTargetDir === rootPath) return;
      if (tree.expanded.has(dropTargetDir)) return;
      const id = window.setTimeout(() => tree.expand(dropTargetDir), 700);
      return () => window.clearTimeout(id);
    }, [drill, dropTargetDir, rootPath, tree.expanded, tree.expand]);

    useEffect(() => {
      if (selectedPath && !entryIndexByPath.has(selectedPath)) {
        setSelectedPath(null);
      }
    }, [entryIndexByPath, selectedPath]);

    // The folder opened at is the one meant until the reader picks another.
    // On the phone it is the folder on screen; in the tree it waits for its
    // row to be listed, then is that row.
    const [openAtWaiting, setOpenAtWaiting] = useState(
      drill ? null : (openAt ?? null),
    );

    // The folder a person choosing one means: the folder row they selected,
    // or else the folder opened at, or else the folder on screen.
    const folderShown =
      selectedPath !== null && isDirAt(selectedPath) === true
        ? selectedPath
        : (openAtWaiting ?? listRoot ?? rootPath);
    useEffect(() => {
      if (folderShown !== null) onFolderShown?.(folderShown);
    }, [folderShown, onFolderShown]);

    const selectedRowIndex =
      selectedPath !== null ? entryIndexByPath.get(selectedPath) : undefined;
    const rangeExtractor = useCallback(
      (range: Parameters<typeof defaultRangeExtractor>[0]) => {
        return includeExplorerActiveIndex(
          defaultRangeExtractor(range),
          selectedRowIndex,
        );
      },
      [selectedRowIndex],
    );
    // A phone row is the touch size, which is set in CSS and shrinks in px as
    // the page zooms; the list needs it in px, so it is read off a probe.
    const [rowHeight, setRowHeight] = useState(ROW_HEIGHT);
    const measureRow = useCallback((probe: HTMLDivElement | null) => {
      if (!probe) return;
      const read = () =>
        setRowHeight(probe.getBoundingClientRect().height || ROW_HEIGHT);
      read();
      const observer = new ResizeObserver(read);
      observer.observe(probe);
      return () => observer.disconnect();
    }, []);
    // Stable while the rows are, so the virtualizer lays the list out again
    // only when the rows or the row height change, and the row height reaches
    // it through `measure()` below.
    const itemKey = useCallback(
      (index: number) => rows[index]?.key ?? index,
      [rows],
    );
    const virtualizer = useVirtualizer({
      count: rows.length,
      getScrollElement: () => scrollRef.current,
      estimateSize: () => rowHeight,
      overscan: OVERSCAN,
      getItemKey: itemKey,
      rangeExtractor,
    });
    // biome-ignore lint/correctness/useExhaustiveDependencies: the list is laid out again when the row height changes, and only then
    useLayoutEffect(() => {
      if (drill) virtualizer.measure();
    }, [drill, rowHeight]);

    // Moving between folders: coming back up, the folder just left is in
    // view; going in, the new folder starts at its top.
    // biome-ignore lint/correctness/useExhaustiveDependencies: runs on a move between folders, never on a selection or a re-listing
    useLayoutEffect(() => {
      if (!drill) return;
      const index =
        selectedPath !== null ? entryIndexByPath.get(selectedPath) : undefined;
      if (index !== undefined) {
        virtualizer.scrollToIndex(index, { align: "center" });
      } else {
        const list = scrollRef.current;
        if (list) list.scrollTop = 0;
      }
    }, [drill, listRoot]);

    // Up to a folder above the one on screen. The folder the reader came down
    // through is the one marked, so they keep their place.
    const goTo = useCallback(
      (above: string) => {
        if (!rootPath || !listRoot || listRoot === rootPath) return;
        if (!listRoot.startsWith(`${above}/`)) return;
        const rest = listRoot.slice(above.length + 1);
        const slash = rest.indexOf("/");
        const through = joinPath(
          above,
          slash < 0 ? rest : rest.slice(0, slash),
        );
        beginMove(true);
        setSelectedPath(through);
        tree.collapse(through);
        // At the top folder the path line leaves the screen; the list takes
        // focus rather than the page losing it.
        if (above === rootPath) {
          scrollRef.current?.focus({ preventScroll: true });
        }
      },
      [beginMove, listRoot, rootPath, tree.collapse],
    );
    const goUp = useCallback(() => {
      if (!rootPath || !listRoot || listRoot === rootPath) return;
      goTo(parentOf(listRoot, rootPath));
    }, [goTo, listRoot, rootPath]);

    // Back, and the left-edge swipe that is back, goes up one folder. Taken
    // when the list leaves the top, so it is above the drawer that holds the
    // list, which was drawn first; at the top the list holds no step and back
    // closes the drawer.
    const inAFolder =
      drill && !!rootPath && !!listRoot && listRoot !== rootPath;
    const goUpRef = useRef(goUp);
    goUpRef.current = goUp;
    useEffect(() => {
      if (!inAFolder) return;
      return pushBack(nextBackOrder(), () => goUpRef.current());
    }, [inAFolder]);

    // A folder found by search: the list's one chain of open folders becomes
    // the chain down to it, keeping the part the two share.
    const openFoundFolder = useCallback(
      (target: string) => {
        if (!rootPath || !listRoot || !target.startsWith(`${rootPath}/`)) {
          return;
        }
        const segs = (p: string) =>
          p === rootPath ? [] : p.slice(rootPath.length + 1).split("/");
        const want = segs(target);
        const have = segs(listRoot);
        let shared = 0;
        let at = rootPath;
        while (
          shared < want.length &&
          shared < have.length &&
          want[shared] === have[shared]
        ) {
          at = joinPath(at, want[shared]);
          shared += 1;
        }
        if (shared < have.length) tree.collapse(joinPath(at, have[shared]));
        beginMove(false);
        for (const seg of want.slice(shared)) {
          at = joinPath(at, seg);
          refresh(at);
          expand(at);
        }
        setIsSearchOpen(false);
      },
      [beginMove, expand, listRoot, refresh, rootPath, tree.collapse],
    );

    // Refresh reads the folder on screen. On the phone that folder may be gone,
    // so the folders above are read first, nearest first: the first that
    // still lists the one below it is where the reader stays, and a folder
    // missing from its parent's listing closes, which moves the list up.
    const { isListedDir } = tree;
    const refreshShown = useCallback(async () => {
      if (!rootPath || !listRoot) return;
      if (!drill) {
        await refresh(listRoot);
        return;
      }
      let dir = listRoot;
      while (dir !== rootPath) {
        await refresh(parentOf(dir, rootPath));
        if (isListedDir(dir)) break;
        dir = parentOf(dir, rootPath);
      }
      if (dir === listRoot) await refresh(listRoot);
    }, [drill, isListedDir, listRoot, refresh, rootPath]);

    const scrollEntryIntoView = useCallback(
      (path: string) => {
        const index = entryIndexByPath.get(path);
        if (index === undefined) return;
        virtualizer.scrollToIndex(index, { align: "auto" });
      },
      [entryIndexByPath, virtualizer],
    );

    // In the tree, the folder opened at is marked, and brought into view,
    // once its row is listed.
    // A row the reader picked first is the one meant.
    useEffect(() => {
      const want = openAtWaiting;
      if (want === null) return;
      if (selectedPath !== null) {
        setOpenAtWaiting(null);
        return;
      }
      if (!entryIndexByPath.has(want)) return;
      setOpenAtWaiting(null);
      setSelectedPath(want);
      requestAnimationFrame(() => scrollEntryIntoView(want));
    }, [openAtWaiting, selectedPath, entryIndexByPath, scrollEntryIntoView]);

    const lastSyncedActivePathRef = useRef<string | null>(null);
    const pendingActiveRevealPathRef = useRef<string | null>(null);
    useEffect(() => {
      const decision = resolveExplorerActiveSync(
        activeFilePath,
        activeFilePath ? entryIndexByPath.has(activeFilePath) : false,
        selectedPath,
        lastSyncedActivePathRef.current,
      );
      lastSyncedActivePathRef.current = decision.lastSyncedPath;
      if (decision.lastSyncedPath === null) {
        pendingActiveRevealPathRef.current = null;
      }
      if (decision.revealPath) {
        pendingActiveRevealPathRef.current = decision.revealPath;
      }
      if (decision.selectPath) setSelectedPath(decision.selectPath);
    }, [activeFilePath, entryIndexByPath, selectedPath]);

    useEffect(() => {
      const revealPath = pendingActiveRevealPathRef.current;
      if (
        !revealPath ||
        activeFilePath !== revealPath ||
        selectedPath !== revealPath ||
        !entryIndexByPath.has(revealPath)
      ) {
        return;
      }
      const frame = requestAnimationFrame(() => {
        if (pendingActiveRevealPathRef.current === revealPath) {
          pendingActiveRevealPathRef.current = null;
        }
        scrollEntryIntoView(revealPath);
      });
      return () => cancelAnimationFrame(frame);
    }, [activeFilePath, entryIndexByPath, scrollEntryIntoView, selectedPath]);

    useImperativeHandle(
      ref,
      () => ({
        focus: () => {
          scrollRef.current?.focus();
          if (!selectedPath && entryPaths.length > 0) {
            const first = entryPaths[0];
            setSelectedPath(first);
            requestAnimationFrame(() => scrollEntryIntoView(first));
          }
        },
        isFocused: () => {
          const c = containerRef.current;
          if (!c) return false;
          const active = document.activeElement;
          return active instanceof Node && c.contains(active);
        },
        focusSearch: () => {
          setIsSearchOpen(true);
          searchRef.current?.focus();
        },
      }),
      [entryPaths, scrollEntryIntoView, selectedPath],
    );

    useGlobalShortcuts({
      "explorer.search": () => {
        // A folder browser has no search: the explorer behind it answers.
        if (browseOnly) return;
        if (searchRef.current?.isFocused()) {
          setIsSearchOpen(false);
          return;
        }
        setIsSearchOpen(true);
        searchRef.current?.focus();
      },
    });

    // The computer removed this phone: no listing reaches its files, so "no
    // current directory", an error or an empty folder would give the wrong
    // reason. The phone's band says why, once; this says only its effect.
    const removed = useSyncExternalStore(onLinkRemoved, linkRemoved);
    if (removed) {
      return (
        <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
          <p
            role="status"
            data-testid="explorer-off"
            className="text-body text-muted-foreground"
          >
            Files are off.
          </p>
        </div>
      );
    }

    if (!rootPath) {
      return (
        <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
          <HugeiconsIcon
            icon={Folder01Icon}
            size={24}
            strokeWidth={1.5}
            className="text-muted-foreground"
          />
          <div className="text-body text-muted-foreground">
            No current directory
          </div>
        </div>
      );
    }

    // Hooks above run with no root too; from here on there is one, and the
    // list's folder with it.
    const shownPath = listRoot ?? rootPath;
    const inFolder = shownPath !== rootPath;
    // A watch that failed is reported on the root, wherever the reader is.
    const rootNode = tree.nodes[rootPath];
    const shown =
      inFolder && rootNode?.status === "error"
        ? rootNode
        : tree.nodes[shownPath];
    const pendingAtRoot =
      tree.pendingCreate?.parentPath === shownPath ? tree.pendingCreate : null;

    const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
      if (tree.renaming || tree.pendingCreate || isSearchOpen) return;
      const target = e.target as HTMLElement;
      if (
        target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable
      )
        return;
      // Left is the way out of a folder even when the folder is empty.
      if (inFolder && e.key === "ArrowLeft") {
        e.preventDefault();
        goUp();
        return;
      }
      if (entryPaths.length === 0) return;

      const currentIdx = selectedPath ? entryPaths.indexOf(selectedPath) : -1;
      const selectAndReveal = (path: string) => {
        setSelectedPath(path);
        requestAnimationFrame(() => scrollEntryIntoView(path));
      };
      const move = (next: number) => {
        const clamped = Math.max(0, Math.min(entryPaths.length - 1, next));
        selectAndReveal(entryPaths[clamped]);
      };

      switch (e.key) {
        case "ArrowDown":
          e.preventDefault();
          move(currentIdx < 0 ? 0 : currentIdx + 1);
          break;
        case "ArrowUp":
          e.preventDefault();
          move(currentIdx < 0 ? entryPaths.length - 1 : currentIdx - 1);
          break;
        case "ArrowRight": {
          if (currentIdx < 0) return;
          e.preventDefault();
          const action = resolveExplorerHorizontalNavigation(
            "ArrowRight",
            selectedPath,
            rootPath,
            entryPaths,
            rows,
            entryIndexByPath,
          );
          if (action.type === "toggle") {
            openFolder(action.path);
          } else if (action.type === "select") {
            selectAndReveal(action.path);
          }
          break;
        }
        case "ArrowLeft": {
          if (currentIdx < 0) return;
          e.preventDefault();
          const action = resolveExplorerHorizontalNavigation(
            "ArrowLeft",
            selectedPath,
            rootPath,
            entryPaths,
            rows,
            entryIndexByPath,
          );
          if (action.type === "toggle") {
            tree.toggle(action.path);
          } else if (action.type === "select") {
            selectAndReveal(action.path);
          }
          break;
        }
        case "Enter": {
          if (currentIdx < 0) return;
          e.preventDefault();
          const path = entryPaths[currentIdx];
          const idx = entryIndexByPath.get(path);
          if (idx === undefined) break;
          const row = rows[idx];
          if (row.kind !== "entry") break;
          if (row.isDir) openFolder(row.path);
          else if (row.isLink) openLink(row.path);
          else onOpenFile(row.path);
          break;
        }
      }
    };

    const renderRow = (row: ExplorerRow) => {
      switch (row.kind) {
        case "entry":
        case "rename": {
          return (
            <EntryRow
              treeItemId={treeItemId(row.path)}
              path={row.path}
              name={row.name}
              isDir={row.isDir}
              isLink={row.isLink}
              isExpanded={row.isExpanded}
              depth={row.depth}
              actions={rowActions}
              renameInProgress={renameInProgress}
              isSelected={selectedPath === row.path}
              isRenaming={row.kind === "rename"}
              isDropTarget={dropTargetDir === row.path}
              onOpenFile={onOpenFile}
              onSelectPath={setSelectedPath}
              gitStatusCode={row.gitStatusCode}
              gitignored={gitDecorations && row.gitignored}
              drill={drill}
            />
          );
        }
        case "pending":
          return (
            <PendingRow
              depth={row.depth}
              kind={row.pendingKind}
              onCommit={tree.commitCreate}
              onCancel={tree.cancelCreate}
            />
          );
        case "status":
          return (
            <StatusRow
              depth={row.depth}
              message={row.message}
              tone={row.tone}
            />
          );
      }
    };

    // The back control and the rows are what a new list puts under the
    // finger; the tools above them never move. A key press carries no click
    // count and is never the stray half of a double tap.
    const isStrayTap = (event: React.MouseEvent) => {
      const from = moveFromRef.current;
      return (
        movingRef.current &&
        event.detail > 0 &&
        from !== null &&
        Math.hypot(event.clientX - from.x, event.clientY - from.y) <=
          STRAY_TAP_RADIUS_PX
      );
    };

    // A finger needs the touch size; a pointer keeps the tree's compact tools.
    const tool = drill
      ? ({
          size: "icon-touch",
          className: "text-muted-foreground hover:text-foreground",
        } as const)
      : ({
          size: "icon",
          className: "size-6 text-muted-foreground hover:text-foreground",
        } as const);

    return (
      <div
        ref={containerRef}
        className="flex h-full flex-col outline-none"
        data-moving={moving ? "" : undefined}
      >
        <div
          className={cn(
            "flex shrink-0 items-center border-b border-border/60",
            // The title starts where each row's icon does: one inset down the
            // panel, the phone's own margin.
            drill
              ? `min-h-(--touch-target) flex-wrap ${DRILL_INSET_CLASS}`
              : "h-8 gap-1 px-2",
          )}
          data-testid="explorer-header"
        >
          {drill ? (
            // The screen's title: the folder the list is in, at the size a
            // phone titles a screen, at the normal weight: bold marks what
            // needs the person, never structure. Read whole, never cut: where it and the
            // four touch-size tools do not fit on one line, as in a small
            // phone's drawer, the tools drop to a line under it. The list
            // changes whole on the phone; this says where it went.
            <h2
              className="min-w-0 flex-[1_1_auto] break-words py-2 text-panel leading-tight text-foreground"
              aria-live="polite"
              data-panel-title=""
              data-testid="explorer-folder-name"
            >
              {basename(shownPath)}
            </h2>
          ) : (
            // The panel's title bar names the folder: a panel title, the size
            // of every panel's.
            <span
              className="flex min-w-0 flex-1 items-center text-panel text-foreground"
              data-panel-title=""
              data-testid="explorer-folder-name"
            >
              <img
                src={folderIconUrl(basename(shownPath), false, iconMode)}
                alt=""
                height={15}
                width={15}
                className="mx-1.5 shrink-0"
              />
              {/* Cut with an ellipsis in a narrow sidebar; the full path on
                  hover or focus. */}
              <ClippedText text={basename(shownPath)} full={shownPath} />
            </span>
          )}

          {/* The tools as one group at the line's end, together when they
              drop under the title. */}
          <div className="ml-auto flex shrink-0 items-center gap-1">
            {/* A folder browser offers only what chooses a folder: a found
              file's menu reveals and copies it, and a new file is no
              folder. */}
            {browseOnly ? null : (
              <>
                <Button
                  variant="ghost"
                  {...tool}
                  onClick={() => setIsSearchOpen((v) => !v)}
                  title="Search files"
                  aria-label="Search files"
                >
                  <HugeiconsIcon
                    icon={Search01Icon}
                    size={13}
                    strokeWidth={2}
                  />
                </Button>

                <Button
                  variant="ghost"
                  {...tool}
                  onClick={() => tree.beginCreate(shownPath, "file")}
                  title="New file"
                  aria-label="New file"
                >
                  <HugeiconsIcon icon={FileAddIcon} size={13} strokeWidth={2} />
                </Button>
              </>
            )}
            <Button
              variant="ghost"
              {...tool}
              onClick={() => tree.beginCreate(shownPath, "dir")}
              title="New folder"
              aria-label="New folder"
            >
              <HugeiconsIcon icon={FolderAddIcon} size={13} strokeWidth={2} />
            </Button>
            <Button
              variant="ghost"
              {...tool}
              onClick={() => void refreshShown()}
              title="Refresh"
              aria-label="Refresh"
            >
              <HugeiconsIcon icon={Refresh01Icon} size={12} strokeWidth={2} />
            </Button>
          </div>
        </div>

        {/* Above the path line: the box stays where it opened when the first
            typed letter takes the path line away. */}
        {browseOnly ? null : (
          <ExplorerSearch
            ref={searchRef}
            rootPath={rootPath}
            folder={shownPath}
            onOpenFile={onOpenFile}
            onOpenFolder={drill ? openFoundFolder : undefined}
            open={isSearchOpen}
            onRequestClose={() => setIsSearchOpen(false)}
            onActiveChange={setIsSearchActive}
            onRevealInTerminal={onRevealInTerminal}
            onAttachToAgent={onAttachToAgent}
            touch={drill}
          />
        )}

        {drill && inFolder && !isSearchActive ? (
          <PathLine
            above={foldersAbove(shownPath, rootPath)}
            onGo={(folder, event) => {
              // Going up leaves the line's first control under the finger,
              // and a second tap there is the reader going up again.
              if (isStrayTap(event) && !movedUpRef.current) return;
              noteTap(event);
              goTo(folder);
            }}
          />
        ) : null}
        {drill ? (
          <div
            ref={measureRow}
            aria-hidden="true"
            className="pointer-events-none invisible absolute h-(--touch-target) w-px"
          />
        ) : null}

        {!isSearchActive && shown?.status === "error" && (
          <div role="alert" className="px-3 py-2 text-small text-destructive">
            {shown.message}
          </div>
        )}

        {!isSearchActive ? (
          <ContextMenu
            onOpenChange={(open) => {
              // A finger held still past the lift opens the row's menu; the
              // menu is what it asked for, so the lifted row goes back.
              if (open) dnd.cancel();
              else setDeleteConfirm(false);
            }}
          >
            <ContextMenuTrigger asChild>
              <div
                ref={scrollRef}
                role="tree"
                aria-label={
                  drill ? `Files in ${basename(shownPath)}` : "File explorer"
                }
                aria-activedescendant={
                  selectedRowIndex !== undefined && selectedPath
                    ? treeItemId(selectedPath)
                    : undefined
                }
                tabIndex={0}
                data-explorer-drop=""
                className={cn(
                  "min-h-0 min-w-0 flex-1 overflow-y-auto overflow-x-hidden [scrollbar-gutter:stable]",
                  rootIsDropTarget &&
                    "rounded-sm ring-1 ring-inset ring-primary/50",
                )}
                onPointerDown={browseOnly ? undefined : dnd.onPointerDown}
                onClickCapture={(event) => {
                  if (isStrayTap(event)) {
                    event.preventDefault();
                    event.stopPropagation();
                    return;
                  }
                  noteTap(event);
                  dnd.onClickCapture(event);
                }}
                onKeyDown={handleKeyDown}
                onFocusCapture={(event) => {
                  if (
                    event.target !== event.currentTarget &&
                    shouldReturnExplorerFocusToTree(event.target as HTMLElement)
                  ) {
                    event.currentTarget.focus({ preventScroll: true });
                  }
                }}
                onContextMenuCapture={(e) => {
                  const el = (e.target as HTMLElement).closest<HTMLElement>(
                    "[data-fs-path]",
                  );
                  const path = el?.getAttribute("data-fs-path") ?? null;
                  const idx =
                    path != null ? entryIndexByPath.get(path) : undefined;
                  const row = idx !== undefined ? rows[idx] : undefined;
                  setMenuTarget(
                    row && row.kind === "entry"
                      ? { path: row.path, name: row.name, isDir: row.isDir }
                      : null,
                  );
                  setDeleteConfirm(false);
                  setMenuNonce((n) => n + 1);
                }}
              >
                {pendingAtRoot ? (
                  <div
                    role="none"
                    className={cn(
                      "flex w-full min-w-0 items-center gap-2 px-1.5 text-body",
                      drill ? "py-1" : "h-6",
                    )}
                    style={{ paddingLeft: drill ? DRILL_ROW_INSET : 6 }}
                  >
                    {drill ? null : <span className="size-3.5 shrink-0" />}
                    <img
                      src={
                        pendingAtRoot.kind === "dir"
                          ? folderIconUrl("", false, iconMode)
                          : fileIconUrl("untitled", iconMode)
                      }
                      alt=""
                      className="size-4 shrink-0 opacity-70"
                    />
                    <InlineInput
                      initial=""
                      placeholder={
                        pendingAtRoot.kind === "dir" ? "New folder" : "New file"
                      }
                      onCommit={tree.commitCreate}
                      onCancel={tree.cancelCreate}
                      touch={drill}
                    />
                  </div>
                ) : null}
                {/* A folder just moved into has no listing for a moment; on
                    the phone that moment reads as loading, not as empty. */}
                {(shown?.status === "loading" ||
                  (inFolder && shown === undefined)) && (
                  <div
                    role="status"
                    className="px-3 py-2 text-small text-muted-foreground"
                  >
                    Loading…
                  </div>
                )}
                {(drill || browseOnly) &&
                shown?.status === "loaded" &&
                rows.length === 0 &&
                !pendingAtRoot ? (
                  <div
                    role="status"
                    data-testid="explorer-empty"
                    className="px-3 py-2 text-body text-muted-foreground"
                  >
                    {/* A blank box in a folder browser reads as broken; it
                        says what the person can do instead. */}
                    {browseOnly
                      ? "No folders here yet. Use this one, or make a new folder."
                      : "Empty folder"}
                  </div>
                ) : null}
                {shown?.status === "loaded" ? (
                  <div
                    role="none"
                    style={{
                      height: virtualizer.getTotalSize(),
                      position: "relative",
                      width: "100%",
                    }}
                  >
                    {virtualizer.getVirtualItems().map((virtualRow) => {
                      const row = rows[virtualRow.index];
                      if (!row) return null;
                      return (
                        <div
                          key={virtualRow.key}
                          role="none"
                          data-virtual-row-index={virtualRow.index}
                          style={{
                            position: "absolute",
                            top: 0,
                            left: 0,
                            width: "100%",
                            height: virtualRow.size,
                            transform: `translateY(${virtualRow.start}px)`,
                          }}
                        >
                          {renderRow(row)}
                        </div>
                      );
                    })}
                  </div>
                ) : null}
              </div>
            </ContextMenuTrigger>
            <ContextMenuContent
              key={menuNonce}
              className={COMPACT_CONTENT}
              onCloseAutoFocus={(e) => {
                if (tree.renaming || tree.pendingCreate) e.preventDefault();
              }}
            >
              {browseOnly ? (
                // Choosing a folder: a new one may be made where the person
                // is, and nothing else acts on a file or outside the picker.
                <ContextMenuItem
                  className={COMPACT_ITEM}
                  onSelect={() =>
                    tree.beginCreate(
                      !menuTarget
                        ? shownPath
                        : menuTarget.isDir
                          ? menuTarget.path
                          : parentOf(menuTarget.path, rootPath),
                      "dir",
                    )
                  }
                >
                  New Folder
                </ContextMenuItem>
              ) : menuTarget ? (
                <>
                  {!menuTarget.isDir && (
                    <ContextMenuItem
                      className={COMPACT_ITEM}
                      onSelect={() => onOpenFile(menuTarget.path, true)}
                    >
                      Open
                    </ContextMenuItem>
                  )}
                  {menuTarget.isDir && onRevealInTerminal && (
                    <ContextMenuItem
                      className={COMPACT_ITEM}
                      onSelect={() => onRevealInTerminal(menuTarget.path)}
                    >
                      Open in Terminal
                    </ContextMenuItem>
                  )}
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void revealInFinder(menuTarget.path)}
                  >
                    Reveal in Finder
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() =>
                      tree.beginCreate(
                        menuTarget.isDir
                          ? menuTarget.path
                          : parentOf(menuTarget.path, rootPath),
                        "file",
                      )
                    }
                  >
                    New File
                  </ContextMenuItem>
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() =>
                      tree.beginCreate(
                        menuTarget.isDir
                          ? menuTarget.path
                          : parentOf(menuTarget.path, rootPath),
                        "dir",
                      )
                    }
                  >
                    New Folder
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void copyToClipboard(menuTarget.path)}
                  >
                    Copy Path
                  </ContextMenuItem>
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() =>
                      void copyToClipboard(
                        relativePath(rootPath, menuTarget.path),
                      )
                    }
                  >
                    Copy Relative Path
                  </ContextMenuItem>
                  {onAttachToAgent && (
                    <>
                      <ContextMenuSeparator />
                      <ContextMenuItem
                        className={COMPACT_ITEM}
                        onSelect={() => onAttachToAgent(menuTarget.path)}
                      >
                        Attach to Agent
                      </ContextMenuItem>
                    </>
                  )}
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    variant="destructive"
                    onSelect={(e) => {
                      if (deleteConfirm) {
                        void tree.deletePath(menuTarget.path);
                      } else {
                        // Keep the menu open on the first click so the user
                        // can confirm; let it close normally on the second.
                        e.preventDefault();
                        setDeleteConfirm(true);
                      }
                    }}
                  >
                    {deleteConfirm ? "Click again to confirm" : "Delete"}
                  </ContextMenuItem>
                </>
              ) : (
                <>
                  {onRevealInTerminal && (
                    <ContextMenuItem
                      className={COMPACT_ITEM}
                      onSelect={() => onRevealInTerminal(shownPath)}
                    >
                      Open in Terminal
                    </ContextMenuItem>
                  )}
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void revealInFinder(shownPath)}
                  >
                    Reveal in Finder
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => tree.beginCreate(shownPath, "file")}
                  >
                    New File
                  </ContextMenuItem>
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => tree.beginCreate(shownPath, "dir")}
                  >
                    New Folder
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void copyToClipboard(shownPath)}
                  >
                    Copy Path
                  </ContextMenuItem>
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void refreshShown()}
                  >
                    Refresh
                  </ContextMenuItem>
                </>
              )}
            </ContextMenuContent>
          </ContextMenu>
        ) : null}

        {confirmedMove.notice}

        {dnd.dragLabel ? (
          <div
            ref={dnd.ghostRef}
            data-testid="explorer-drag-ghost"
            className="pointer-events-none fixed left-0 top-0 z-50 flex items-center gap-1.5 rounded-sm border border-border/70 bg-card/95 px-2 py-1 text-body text-foreground shadow-md"
          >
            {dnd.dragLabel}
          </div>
        ) : null}
        {confirmedMove.dialog}
      </div>
    );
  }),
);
