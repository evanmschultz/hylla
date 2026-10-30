import { cn } from "@/lib/utils";
import ArrowRight01Icon from "@hugeicons/core-free-icons/ArrowRight01Icon";
import Link01Icon from "@hugeicons/core-free-icons/Link01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { memo } from "react";
import { InlineInput } from "./InlineInput";
import { explorerGitTextClass } from "./lib/gitStatusColor";
import type { GitStatusCode } from "./lib/gitStatusUtils";
import { fileIconUrl, folderIconUrl, useIconMode } from "./lib/iconResolver";

/**
 * The phone list's left margin, the same `pl-4` the panel's title and path
 * line take, so all three start on one edge at any text size.
 */
export const DRILL_ROW_INSET = "calc(var(--spacing) * 4)";

export type RowActions = {
  toggle: (path: string) => void;
  /** Learns where the link leads, then opens it as a folder or a file. */
  openLink: (path: string) => void;
  beginRename: (path: string) => void;
  commitRename: (newName: string) => void | Promise<void>;
  cancelRename: () => void;
};

export type EntryRowProps = {
  treeItemId: string;
  path: string;
  name: string;
  isDir: boolean;
  /** A symbolic link, never followed until the person opens it. */
  isLink?: boolean;
  isExpanded: boolean;
  depth: number;
  actions: RowActions;
  renameInProgress: boolean;
  isSelected: boolean;
  isRenaming: boolean;
  isDropTarget?: boolean;
  onOpenFile: (path: string, pin?: boolean) => void;
  onSelectPath: (path: string) => void;
  gitStatusCode?: GitStatusCode | null;
  gitignored?: boolean;
  /**
   * The phone's list: a folder row moves the reader into the folder rather
   * than opening beneath itself, so it never claims to expand, says it is a
   * folder in words, and is as tall as a finger needs.
   */
  drill?: boolean;
};

function EntryRowImpl(props: EntryRowProps) {
  const {
    treeItemId,
    path,
    name,
    isDir,
    isLink = false,
    isExpanded,
    depth,
    actions,
    renameInProgress,
    isSelected,
    isRenaming,
    isDropTarget = false,
    onOpenFile,
    onSelectPath,
    gitStatusCode,
    gitignored = false,
    drill = false,
  } = props;

  const iconMode = useIconMode();
  const iconUrl = isDir
    ? folderIconUrl(name, isExpanded, iconMode)
    : fileIconUrl(name, iconMode);
  // The phone lists one folder, so every row starts at the panel's margin.
  const paddingLeft = drill ? DRILL_ROW_INSET : 6 + depth * 12;
  const expands = isDir && !drill ? isExpanded : undefined;
  const height = drill ? "h-full" : "h-6";

  if (isRenaming) {
    return (
      <div
        id={treeItemId}
        role="treeitem"
        aria-level={depth + 1}
        aria-expanded={expands}
        aria-selected={isSelected}
        tabIndex={-1}
        className={cn(
          "flex w-full min-w-0 items-center gap-2 px-1.5 text-body",
          height,
        )}
        style={{ paddingLeft }}
      >
        {drill ? null : <span className="size-3.5 shrink-0" />}
        {iconUrl ? (
          <img src={iconUrl} alt="" className="size-4 shrink-0" />
        ) : (
          <span className="size-4 shrink-0" />
        )}
        <InlineInput
          initial={name}
          onCommit={actions.commitRename}
          onCancel={actions.cancelRename}
          touch={drill}
        />
      </div>
    );
  }

  const handleClick = () => {
    if (renameInProgress) return;
    onSelectPath(path);
    if (isDir) actions.toggle(path);
    else if (isLink) actions.openLink(path);
    else onOpenFile(path);
  };
  const spokenName =
    drill && isDir ? `${name}, folder` : isLink ? `${name}, link` : undefined;

  return (
    <button
      id={treeItemId}
      type="button"
      role="treeitem"
      aria-level={depth + 1}
      aria-expanded={expands}
      aria-selected={isSelected}
      tabIndex={-1}
      data-fs-path={path}
      // One name for the whole row: iOS reads a row's text pieces as separate
      // stops, and the words that say it is a folder were read alone.
      aria-label={spokenName}
      onClick={handleClick}
      onDoubleClick={() => !isDir && actions.beginRename(path)}
      className={cn(
        "group flex w-full min-w-0 cursor-pointer items-center gap-2 rounded-sm px-1.5 text-left text-body transition-colors hover:bg-accent/70",
        height,
        isSelected
          ? "bg-accent text-foreground"
          : // Ignored rows read as quieter, never as under 4.5:1: a faded
            // colour on the light theme's white fell to 3.2:1.
            gitignored
            ? "text-muted-foreground"
            : "text-foreground",
        isDropTarget && "bg-primary/10 ring-1 ring-inset ring-primary/60",
      )}
      style={{ paddingLeft }}
    >
      {drill ? null : (
        <span className="flex size-3.5 shrink-0 items-center justify-center text-muted-foreground">
          {isDir ? (
            <HugeiconsIcon
              icon={ArrowRight01Icon}
              size={12}
              strokeWidth={2.25}
              className={cn("transition-transform", isExpanded && "rotate-90")}
            />
          ) : null}
        </span>
      )}
      {iconUrl ? (
        <img src={iconUrl} alt="" className="size-4 shrink-0" />
      ) : (
        <span className="size-4 shrink-0" />
      )}
      <span
        className={cn(
          "min-w-0 flex-1 truncate",
          !isSelected &&
            !gitignored &&
            gitStatusCode &&
            explorerGitTextClass(gitStatusCode),
        )}
      >
        {name}
      </span>
      {isLink ? (
        <HugeiconsIcon
          icon={Link01Icon}
          size={12}
          strokeWidth={2}
          aria-hidden="true"
          data-testid="explorer-link-mark"
          className="shrink-0 text-muted-foreground"
        />
      ) : null}
      {drill && isDir ? (
        // At the trailing edge, where a phone marks a row that leads somewhere.
        <HugeiconsIcon
          icon={ArrowRight01Icon}
          size={14}
          strokeWidth={2.25}
          className="shrink-0 text-muted-foreground"
        />
      ) : null}
    </button>
  );
}

export const EntryRow = memo(EntryRowImpl);

export type PendingRowProps = {
  depth: number;
  kind: "file" | "dir";
  onCommit: (name: string) => void | Promise<void>;
  onCancel: () => void;
};

export function PendingRow({
  depth,
  kind,
  onCommit,
  onCancel,
}: PendingRowProps) {
  const iconMode = useIconMode();
  return (
    <div
      role="none"
      className="flex h-6 w-full min-w-0 items-center gap-2 px-1.5 text-body"
      style={{ paddingLeft: 6 + depth * 12 }}
    >
      <span className="size-3.5 shrink-0" />
      <img
        src={
          kind === "dir"
            ? folderIconUrl("", false, iconMode)
            : fileIconUrl("untitled", iconMode)
        }
        alt=""
        className="size-4 shrink-0 opacity-70"
      />
      <InlineInput
        initial=""
        placeholder={kind === "dir" ? "New folder" : "New file"}
        onCommit={onCommit}
        onCancel={onCancel}
      />
    </div>
  );
}

export function StatusRow({
  depth,
  message,
  tone,
}: {
  depth: number;
  message: string;
  tone: "muted" | "error";
}) {
  return (
    <div
      role={tone === "error" ? "alert" : "status"}
      className={cn(
        "h-6 truncate px-2 text-small leading-6",
        tone === "error" ? "text-destructive" : "text-muted-foreground",
      )}
      style={{ paddingLeft: 6 + depth * 12 + 18 }}
    >
      {message}
    </div>
  );
}
