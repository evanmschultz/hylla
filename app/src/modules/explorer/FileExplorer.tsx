import { Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { cn } from "@/lib/utils";
import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import type { GitStatusSnapshot } from "@/modules/ai/lib/native";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useGlobalShortcuts } from "@/modules/shortcuts";
import {
  FileAddIcon,
  Folder01Icon,
  FolderAddIcon,
  Refresh01Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useId,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import { ExplorerSearch, type ExplorerSearchHandle } from "./ExplorerSearch";
import { InlineInput } from "./InlineInput";
import {
  copyToClipboard,
  relativePath,
  revealInFinder,
} from "./lib/contextActions";
import type { GitStatusCode } from "./lib/gitStatusUtils";
import { fileIconUrl, folderIconUrl } from "./lib/iconResolver";
import { COMPACT_CONTENT, COMPACT_ITEM } from "./lib/menuItemClass";
import { useExplorerDnd } from "./lib/useExplorerDnd";
import { useExplorerFileDrop } from "./lib/useExplorerFileDrop";
import { joinPath, useFileTree } from "./lib/useFileTree";
import { useGitStatus } from "./lib/useGitStatus";
import { EntryRow, PendingRow, type RowActions, StatusRow } from "./TreeRow";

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
};

/** One rendered row in the flattened, virtualized explorer tree. */
export type ExplorerRow =
  | {
      kind: "entry";
      key: string;
      path: string;
      name: string;
      isDir: boolean;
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

function basename(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

function parentOf(path: string, fallback: string): string {
  const i = path.lastIndexOf("/");
  return i > 0 ? path.slice(0, i) : fallback;
}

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
  expandedPaths: ReturnType<typeof useFileTree>["expanded"],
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
      const isDir = entry.kind === "dir";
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
    },
    ref,
  ) {
    // One gate for both menus: the tree's and the search hits'.
    const onAttachToAgent = AI_CHAT_ON_THIS_BUILD
      ? attachWhenChatOn
      : undefined;
    const tree = useFileTree(rootPath, { onPathRenamed, onPathDeleted });
    const gitDecorations = usePreferencesStore((s) => s.explorerGitDecorations);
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

    const { rows, entryIndexByPath } = useMemo(() => {
      if (!rootPath)
        return {
          rows: [] as ExplorerRow[],
          entryIndexByPath: new Map<string, number>(),
        };
      return buildRows(
        rootPath,
        tree.nodes,
        tree.expanded,
        tree.renaming,
        tree.pendingCreate,
        lookupGitStatus,
      );
    }, [
      rootPath,
      tree.nodes,
      tree.expanded,
      tree.renaming,
      tree.pendingCreate,
      lookupGitStatus,
    ]);

    const rowActions = useMemo<RowActions>(
      () => ({
        toggle: tree.toggle,
        beginRename: tree.beginRename,
        commitRename: tree.commitRename,
        cancelRename: tree.cancelRename,
      }),
      [tree.toggle, tree.beginRename, tree.commitRename, tree.cancelRename],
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
    const dnd = useExplorerDnd({
      rootPath: rootPath ?? "",
      isDir: isDirAt,
      onMove: tree.movePath,
    });

    const fileDrop = useExplorerFileDrop({
      rootPath,
      isDir: isDirAt,
      onCopied: tree.refresh,
    });

    const dropTargetDir = dnd.dropTargetDir ?? fileDrop.externalTargetDir;
    const rootIsDropTarget =
      dropTargetDir != null && dropTargetDir === rootPath;
    useEffect(() => {
      if (!dropTargetDir || dropTargetDir === rootPath) return;
      if (tree.expanded.has(dropTargetDir)) return;
      const id = window.setTimeout(() => tree.expand(dropTargetDir), 700);
      return () => window.clearTimeout(id);
    }, [dropTargetDir, rootPath, tree.expanded, tree.expand]);

    useEffect(() => {
      if (selectedPath && !entryIndexByPath.has(selectedPath)) {
        setSelectedPath(null);
      }
    }, [entryIndexByPath, selectedPath]);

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
    const virtualizer = useVirtualizer({
      count: rows.length,
      getScrollElement: () => scrollRef.current,
      estimateSize: () => ROW_HEIGHT,
      overscan: OVERSCAN,
      getItemKey: (index) => rows[index]?.key ?? index,
      rangeExtractor,
    });

    const scrollEntryIntoView = useCallback(
      (path: string) => {
        const index = entryIndexByPath.get(path);
        if (index === undefined) return;
        virtualizer.scrollToIndex(index, { align: "auto" });
      },
      [entryIndexByPath, virtualizer],
    );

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
        if (searchRef.current?.isFocused()) {
          setIsSearchOpen(false);
          return;
        }
        setIsSearchOpen(true);
        searchRef.current?.focus();
      },
    });

    if (!rootPath) {
      return (
        <div className="flex h-full flex-col items-center justify-center gap-2 p-6 text-center">
          <HugeiconsIcon
            icon={Folder01Icon}
            size={24}
            strokeWidth={1.5}
            className="text-muted-foreground"
          />
          <div className="text-xs text-muted-foreground">
            No current directory
          </div>
        </div>
      );
    }

    const root = tree.nodes[rootPath];
    const pendingAtRoot =
      tree.pendingCreate?.parentPath === rootPath ? tree.pendingCreate : null;

    const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
      if (tree.renaming || tree.pendingCreate || isSearchOpen) return;
      const target = e.target as HTMLElement;
      if (
        target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable
      )
        return;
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
            tree.toggle(action.path);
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
          if (row.isDir) tree.toggle(row.path);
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

    return (
      <div ref={containerRef} className="flex h-full flex-col outline-none">
        <div className="flex h-8 shrink-0 items-center gap-1 border-b border-border/60 px-2">
          <span
            className="flex flex-1 items-center truncate text-xs font-medium text-foreground/80"
            title={rootPath}
          >
            <img
              src={folderIconUrl(basename(rootPath), false)}
              alt=""
              height={15}
              width={15}
              className="mx-1.5"
            />
            {basename(rootPath)}
          </span>

          <Button
            variant="ghost"
            size="icon"
            className="size-6 text-muted-foreground hover:text-foreground"
            onClick={() => setIsSearchOpen((v) => !v)}
            title="Search files"
            aria-label="Search files"
          >
            <HugeiconsIcon icon={Search01Icon} size={13} strokeWidth={2} />
          </Button>

          <Button
            variant="ghost"
            size="icon"
            className="size-6 text-muted-foreground hover:text-foreground"
            onClick={() => tree.beginCreate(rootPath, "file")}
            title="New file"
          >
            <HugeiconsIcon icon={FileAddIcon} size={13} strokeWidth={2} />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="size-6 text-muted-foreground hover:text-foreground"
            onClick={() => tree.beginCreate(rootPath, "dir")}
            title="New folder"
          >
            <HugeiconsIcon icon={FolderAddIcon} size={13} strokeWidth={2} />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="size-6 text-muted-foreground hover:text-foreground"
            onClick={() => tree.refresh(rootPath)}
            title="Refresh"
          >
            <HugeiconsIcon icon={Refresh01Icon} size={12} strokeWidth={2} />
          </Button>
        </div>

        <ExplorerSearch
          ref={searchRef}
          rootPath={rootPath}
          onOpenFile={onOpenFile}
          open={isSearchOpen}
          onRequestClose={() => setIsSearchOpen(false)}
          onActiveChange={setIsSearchActive}
          onRevealInTerminal={onRevealInTerminal}
          onAttachToAgent={onAttachToAgent}
        />

        {!isSearchActive ? (
          <ContextMenu
            onOpenChange={(open) => {
              if (!open) setDeleteConfirm(false);
            }}
          >
            <ContextMenuTrigger asChild>
              <div
                ref={scrollRef}
                role="tree"
                aria-label="File explorer"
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
                onPointerDown={dnd.onPointerDown}
                onClickCapture={dnd.onClickCapture}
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
                    className="flex h-6 w-full min-w-0 items-center gap-2 px-1.5 text-[0.8125rem]"
                    style={{ paddingLeft: 6 }}
                  >
                    <span className="size-3.5 shrink-0" />
                    <img
                      src={
                        pendingAtRoot.kind === "dir"
                          ? folderIconUrl("", false)
                          : fileIconUrl("untitled")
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
                    />
                  </div>
                ) : null}
                {root?.status === "loading" && (
                  <div
                    role="status"
                    className="px-3 py-2 text-[0.6875rem] text-muted-foreground"
                  >
                    Loading…
                  </div>
                )}
                {root?.status === "error" && (
                  <div
                    role="alert"
                    className="px-3 py-2 text-[0.6875rem] text-destructive"
                  >
                    {root.message}
                  </div>
                )}
                {root?.status === "loaded" ? (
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
              {menuTarget ? (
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
                  <ContextMenuSeparator />
                  {onAttachToAgent && (
                    <>
                      <ContextMenuItem
                        className={COMPACT_ITEM}
                        onSelect={() => onAttachToAgent(menuTarget.path)}
                      >
                        Attach to Agent
                      </ContextMenuItem>
                      <ContextMenuSeparator />
                    </>
                  )}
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
                      onSelect={() => onRevealInTerminal(rootPath)}
                    >
                      Open in Terminal
                    </ContextMenuItem>
                  )}
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void revealInFinder(rootPath)}
                  >
                    Reveal in Finder
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => tree.beginCreate(rootPath, "file")}
                  >
                    New File
                  </ContextMenuItem>
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => tree.beginCreate(rootPath, "dir")}
                  >
                    New Folder
                  </ContextMenuItem>
                  <ContextMenuSeparator />
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => void copyToClipboard(rootPath)}
                  >
                    Copy Path
                  </ContextMenuItem>
                  <ContextMenuItem
                    className={COMPACT_ITEM}
                    onSelect={() => tree.refresh(rootPath)}
                  >
                    Refresh
                  </ContextMenuItem>
                </>
              )}
            </ContextMenuContent>
          </ContextMenu>
        ) : null}

        {dnd.dragLabel ? (
          <div
            ref={dnd.ghostRef}
            className="pointer-events-none fixed left-0 top-0 z-50 flex items-center gap-1.5 rounded-sm border border-border/70 bg-card/95 px-2 py-1 text-[0.75rem] text-foreground shadow-md"
          >
            {dnd.dragLabel}
          </div>
        ) : null}
      </div>
    );
  }),
);
