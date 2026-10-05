import { Badge } from "@/components/ui/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { currentWorkspaceEnv } from "@/modules/workspace";
import {
  ArrowDown01Icon,
  Folder01Icon,
  Home03Icon,
  MoreHorizontalIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { segmentsFromCwd } from "./lib/pathUtils";

type Props = {
  cwd: string | null;
  filePath?: string | null;
  home: string | null;
  onCd: (path: string) => void;
  /**
   * What to name instead when there is no cwd yet. A mirrored desktop session
   * learns its folder from the shell's next OSC 7, and until then "no
   * directory" reads as a session that has none.
   */
  fallbackLabel?: string | null;
};

/**
 * A finger needs 44 pt where a pointer needs the badge. On the phone each
 * folder's tap area reaches 44 pt while what it draws stays small; the strip
 * already stands that tall for its Save and More.
 */
function phoneTap(): string {
  return isPhoneBuild()
    ? "flex min-h-(--touch-target) min-w-(--touch-target) items-center justify-center"
    : "";
}

/**
 * Which folders sit in the strip and which fold into the path menu. On the
 * phone each folder is a 44 pt control, and the strip shares its width with
 * Keys, Compose and More: a top folder left beside the menu pushed the current
 * folder under them, so every folder above it folds away there.
 */
function splitParents<T>(parents: T[]): { lead: T | undefined; rest: T[] } {
  if (isPhoneBuild()) return { lead: undefined, rest: parents };
  return { lead: parents[0], rest: parents.slice(1) };
}

function dirname(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (i <= 0) return "/";
  return path.slice(0, i);
}

function basename(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i === -1 ? path : path.slice(i + 1);
}

export function CwdBreadcrumb({
  cwd,
  filePath,
  home,
  onCd,
  fallbackLabel,
}: Props) {
  // File mode: dir segments navigate; filename is the terminal leaf.
  if (filePath) {
    const dir = dirname(filePath);
    const name = basename(filePath);
    const { lead: first, rest: middle } = splitParents(
      segmentsFromCwd(dir, home),
    );
    return (
      <Breadcrumb>
        {/* Clipped, not scrolled: a scroller takes the overflow and cut the
            name mid-letter where it met the Save beside it. The name gives
            way instead, ending in an ellipsis; the folders ahead stay whole. */}
        <BreadcrumbList className="gap-1 overflow-hidden text-xs sm:gap-1.5">
          {first ? (
            <BreadcrumbSegment
              label={first.label}
              isHome={first.isHome}
              onClick={() => onCd(first.fullPath)}
            />
          ) : null}
          {middle.length > 0 ? (
            <CollapsedSegments segments={middle} onCd={onCd} />
          ) : null}
          {middle.map((s) => (
            <span key={s.fullPath} className="contents max-md:hidden">
              <BreadcrumbSegment
                label={s.label}
                isHome={s.isHome}
                onClick={() => onCd(s.fullPath)}
              />
            </span>
          ))}
          <BreadcrumbItem className="min-w-0">
            <BreadcrumbPage className="min-w-0 truncate text-foreground">
              {name}
            </BreadcrumbPage>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>
    );
  }

  if (!cwd) {
    return (
      <span className="truncate text-xs text-muted-foreground">
        {fallbackLabel || "no directory"}
      </span>
    );
  }

  const segments = segmentsFromCwd(cwd, home);
  const current = segments[segments.length - 1];
  const { lead: firstParent, rest: middleParents } = splitParents(
    segments.slice(0, -1),
  );
  return (
    <Breadcrumb>
      <BreadcrumbList className="gap-1 text-xs sm:gap-1.5">
        {firstParent ? (
          <BreadcrumbSegment
            label={firstParent.label}
            isHome={firstParent.isHome}
            onClick={() => onCd(firstParent.fullPath)}
          />
        ) : null}
        {middleParents.length > 0 ? (
          <CollapsedSegments segments={middleParents} onCd={onCd} />
        ) : null}
        {middleParents.map((s) => (
          <span key={s.fullPath} className="contents max-md:hidden">
            <BreadcrumbSegment
              label={s.label}
              isHome={s.isHome}
              onClick={() => onCd(s.fullPath)}
            />
          </span>
        ))}
        <BreadcrumbItem className="min-w-0">
          <CurrentSegmentDropdown
            label={current.label}
            path={current.fullPath}
            onCd={onCd}
          />
        </BreadcrumbItem>
      </BreadcrumbList>
    </Breadcrumb>
  );
}

function BreadcrumbSegment({
  label,
  isHome,
  onClick,
}: {
  label: string;
  isHome: boolean;
  onClick: () => void;
}) {
  return (
    <>
      <BreadcrumbItem className="shrink-0">
        <BreadcrumbLink asChild>
          <button
            type="button"
            onClick={onClick}
            className={`cursor-pointer ${phoneTap()}`}
          >
            <Badge
              variant="outline"
              className="gap-1 text-muted-foreground hover:text-foreground"
            >
              {isHome ? (
                <HugeiconsIcon
                  icon={Home03Icon}
                  className="size-3"
                  strokeWidth={1.75}
                />
              ) : null}
              {isHome ? "Home" : label}
            </Badge>
          </button>
        </BreadcrumbLink>
      </BreadcrumbItem>
      <BreadcrumbSeparator className="shrink-0 [&>svg]:size-3" />
    </>
  );
}

function CurrentSegmentDropdown({
  label,
  path,
  onCd,
}: {
  label: string;
  path: string;
  onCd: (p: string) => void;
}) {
  const showHidden = usePreferencesStore((s) => s.showHidden);
  const [open, setOpen] = useState(false);
  const [children, setChildren] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setError(null);
    try {
      const dirs = await invoke<string[]>("list_subdirs", {
        path,
        showHidden,
        workspace: currentWorkspaceEnv(),
      });
      setChildren(dirs);
    } catch (e) {
      setError(String(e));
      setChildren([]);
    }
  }, [path, showHidden]);

  useEffect(() => {
    if (open) load();
  }, [open, load]);

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-current="page"
          className={`flex max-w-full cursor-pointer items-center gap-1 rounded-sm px-1 py-0.5 text-foreground hover:bg-accent focus-visible:ring-1 focus-visible:ring-ring focus-visible:outline-none ${phoneTap()}`}
        >
          {label === "~" ? (
            <HugeiconsIcon
              icon={Home03Icon}
              className="size-3 shrink-0"
              strokeWidth={1.75}
            />
          ) : null}
          {/* A name too long for the strip ends in an ellipsis: cut mid-letter
              by whatever sits beside it, it reads as a different word. */}
          <span data-crumb-name className="min-w-0 truncate">
            {label === "~" ? "Home" : label}
          </span>
          <HugeiconsIcon
            icon={ArrowDown01Icon}
            className="size-3 shrink-0 opacity-70"
            strokeWidth={2}
          />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="max-h-72 overflow-y-auto">
        {children === null ? (
          <div className="px-2 py-1.5 text-xs text-muted-foreground">
            Loading…
          </div>
        ) : children.length === 0 ? (
          <div className="px-2 py-1.5 text-xs text-muted-foreground">
            {error ?? "No subfolders"}
          </div>
        ) : (
          children.map((name) => (
            <DropdownMenuItem
              key={name}
              onSelect={() =>
                onCd(path.endsWith("/") ? `${path}${name}` : `${path}/${name}`)
              }
            >
              <HugeiconsIcon
                icon={Folder01Icon}
                className="size-3.5 text-muted-foreground"
                strokeWidth={1.75}
              />
              {name}
            </DropdownMenuItem>
          ))
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function CollapsedSegments({
  segments,
  onCd,
}: {
  segments: { fullPath: string; label: string; isHome: boolean }[];
  onCd: (p: string) => void;
}) {
  return (
    <span className="contents md:hidden">
      <BreadcrumbItem className="shrink-0">
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              aria-label="Go to a folder in this path"
              title="Go to a folder in this path"
              className={`flex items-center justify-center rounded-sm px-1 text-muted-foreground hover:bg-accent hover:text-foreground ${phoneTap()}`}
            >
              <HugeiconsIcon
                icon={MoreHorizontalIcon}
                className="size-3"
                strokeWidth={1.75}
              />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="min-w-44">
            {segments.map((s) => (
              // The name is the row's own text, wrapping where it is long: a
              // box that clipped it made VoiceOver read each row as reaching
              // far below the menu.
              <DropdownMenuItem
                key={s.fullPath}
                className="wrap-anywhere"
                onSelect={() => onCd(s.fullPath)}
              >
                <HugeiconsIcon
                  icon={s.isHome ? Home03Icon : Folder01Icon}
                  className="size-3.5 text-muted-foreground"
                  strokeWidth={1.75}
                />
                {s.isHome ? "Home" : s.label}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      </BreadcrumbItem>
      <BreadcrumbSeparator className="shrink-0 [&>svg]:size-3" />
    </span>
  );
}
