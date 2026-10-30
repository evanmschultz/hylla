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
import { NOT_THERE } from "@/lib/osRefusal";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { currentWorkspaceEnv } from "@/modules/workspace";
import ArrowDown01Icon from "@hugeicons/core-free-icons/ArrowDown01Icon";
import Folder01Icon from "@hugeicons/core-free-icons/Folder01Icon";
import Home03Icon from "@hugeicons/core-free-icons/Home03Icon";
import MoreHorizontalIcon from "@hugeicons/core-free-icons/MoreHorizontalIcon";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { segmentsFromCwd } from "./lib/pathUtils";

type Segment = ReturnType<typeof segmentsFromCwd>[number];

/**
 * How much of the path sits in the "…" menu: nothing, the folders between the
 * top one and the last, or every folder above the last.
 */
type Fold = 0 | 1 | 2;

/**
 * The width the path may take: its own, plus whatever its row leaves empty.
 * The path is sized to what it draws, so a folded path is only as wide as the
 * fold, and only the row knows how much more room there is.
 */
function room(list: HTMLElement): number {
  const row = list.parentElement?.parentElement;
  if (!row) return list.clientWidth;
  const style = getComputedStyle(row);
  if (!style.display.endsWith("flex")) return list.clientWidth;
  // Every box the row lays out takes its margins and a gap, an empty one too:
  // room counted without them is room the path never gets, so it unfolds
  // into a cut name, folds again, and never settles.
  const laid = [...row.children].filter((c) => {
    if (c.getClientRects().length === 0) return false;
    const at = getComputedStyle(c).position;
    return at !== "absolute" && at !== "fixed";
  });
  const used =
    laid.reduce((sum, c) => {
      const s = getComputedStyle(c);
      return (
        sum +
        c.getBoundingClientRect().width +
        (Number.parseFloat(s.marginLeft) || 0) +
        (Number.parseFloat(s.marginRight) || 0)
      );
    }, 0) +
    (Number.parseFloat(style.columnGap) || 0) * Math.max(0, laid.length - 1);
  const inner =
    row.clientWidth -
    (Number.parseFloat(style.paddingLeft) || 0) -
    (Number.parseFloat(style.paddingRight) || 0);
  return list.clientWidth + Math.max(0, inner - used);
}

/**
 * Folds the path until it fits the strip, and unfolds it once there is room
 * again. Measured, never guessed from the window: the strip's room depends on
 * what sits beside it, and a path that did not fit pushed the current folder,
 * and the menu it opens, past the window's edge.
 */
function useFold(path: string): [Fold, RefObject<HTMLOListElement | null>] {
  const list = useRef<HTMLOListElement>(null);
  const [fold, setFold] = useState<Fold>(0);
  /** The width the path took at each fold, so unfolding never overflows. */
  const needed = useRef<number[]>([]);

  // A new path starts whole and folds only as far as it must.
  // biome-ignore lint/correctness/useExhaustiveDependencies(path): a new path is the trigger
  useLayoutEffect(() => {
    needed.current = [];
    setFold(0);
  }, [path]);

  // biome-ignore lint/correctness/useExhaustiveDependencies(path): a new path draws new entries to measure
  useLayoutEffect(() => {
    const el = list.current;
    if (!el) return;
    const measure = () => {
      // The last name shrinks before the path overflows, so its own cut
      // counts: folders give way first and the name only once all are folded.
      const name = el.querySelector<HTMLElement>("[data-crumb-name]");
      const cut = name ? Math.max(0, name.scrollWidth - name.clientWidth) : 0;
      needed.current[fold] = el.scrollWidth + cut;
      if (fold < 2 && (el.scrollWidth > el.clientWidth + 1 || cut > 1)) {
        setFold((fold + 1) as Fold);
        // Widths read as whole pixels, so a path that fits only to the pixel
        // would fold and unfold forever; it unfolds with a pixel to spare.
      } else if (fold > 0 && (needed.current[fold - 1] ?? 0) + 1 < room(el)) {
        setFold((fold - 1) as Fold);
      }
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    // The row: a wider window widens it, not the folded path inside it.
    const row = el.parentElement?.parentElement;
    if (row) watch.observe(row);
    // Each entry too: a font that loads late widens the path while the strip
    // keeps its size.
    for (const entry of el.querySelectorAll("li")) watch.observe(entry);
    return () => watch.disconnect();
  }, [fold, path]);

  return [fold, list];
}

/** The folders above the last one, split into what the strip draws and what the menu holds. */
function placed(parents: Segment[], fold: Fold) {
  const [first, ...middle] = parents;
  if (first === undefined) return { first: null, menu: [], middle: [] };
  if (fold === 2) return { first: null, menu: parents, middle: [] };
  if (fold === 1) return { first, menu: middle, middle: [] };
  return { first, menu: [], middle };
}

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
  if (!filePath && !cwd) {
    return (
      <span className="truncate text-small text-muted-foreground">
        {fallbackLabel || "no directory"}
      </span>
    );
  }
  return (
    <FoldingPath
      cwd={cwd ?? ""}
      filePath={filePath ?? null}
      home={home}
      onCd={onCd}
    />
  );
}

function FoldingPath({
  cwd,
  filePath,
  home,
  onCd,
}: {
  cwd: string;
  filePath: string | null;
  home: string | null;
  onCd: (path: string) => void;
}) {
  // File mode: dir segments navigate; the file name is the last, a leaf.
  const segments = filePath
    ? segmentsFromCwd(dirname(filePath), home)
    : segmentsFromCwd(cwd, home);
  const parents = filePath ? segments : segments.slice(0, -1);
  const current = segments[segments.length - 1];
  const [fold, list] = useFold(filePath ?? cwd);
  const { first, menu, middle } = placed(parents, fold);
  return (
    <Breadcrumb>
      {/* Clipped, not scrolled: a scroller hid the current folder past the
          strip's edge. The path folds into the menu instead, and the last
          name gives way only after that, ending in an ellipsis. */}
      <BreadcrumbList
        ref={list}
        data-fold={fold}
        className="gap-1 overflow-hidden text-small sm:gap-1.5"
      >
        {first ? (
          <BreadcrumbSegment
            label={first.label}
            isHome={first.isHome}
            onClick={() => onCd(first.fullPath)}
          />
        ) : null}
        {menu.length > 0 ? (
          <CollapsedSegments segments={menu} onCd={onCd} />
        ) : null}
        {middle.map((s) => (
          <BreadcrumbSegment
            key={s.fullPath}
            label={s.label}
            isHome={s.isHome}
            onClick={() => onCd(s.fullPath)}
          />
        ))}
        <BreadcrumbItem className="min-w-0">
          {filePath ? (
            <BreadcrumbPage
              data-crumb-name
              className="min-w-0 truncate text-foreground"
            >
              {basename(filePath)}
            </BreadcrumbPage>
          ) : (
            <CurrentSegmentDropdown
              label={current.label}
              path={current.fullPath}
              onCd={onCd}
            />
          )}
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
          <button type="button" onClick={onClick} className="cursor-pointer">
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
          className="flex max-w-full cursor-pointer items-center gap-1 rounded-sm px-1 py-0.5 text-foreground hover:bg-accent focus-visible:ring-1 focus-visible:ring-ring focus-visible:outline-none"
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
      <DropdownMenuContent align="start" className={MENU_HEIGHT}>
        {children === null ? (
          <MenuNote>Loading…</MenuNote>
        ) : error !== null ? (
          <MenuNote>
            <FolderRefused reason={error} />
          </MenuNote>
        ) : children.length === 0 ? (
          <MenuNote>No subfolders</MenuNote>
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

/**
 * Both path menus stop at this height and scroll: a deep path or a busy folder
 * otherwise draws a menu taller than a short window.
 */
const MENU_HEIGHT = "max-h-72 overflow-y-auto";

/**
 * A line in a menu that is not a choice. A menu must own at least one item and
 * nothing but items, so the line is a disabled one: as a bare line it fails
 * axe's required-children rule, and a screen reader hears a broken menu. Drawn
 * at full strength, since dimming an error's red hides it.
 */
function MenuNote({ children }: { children: ReactNode }) {
  return (
    <DropdownMenuItem
      disabled
      className="h-auto max-w-64 px-2 py-1.5 text-body font-normal data-disabled:opacity-100"
    >
      {typeof children === "string" ? (
        <span className="text-muted-foreground">{children}</span>
      ) : (
        children
      )}
    </DropdownMenuItem>
  );
}

/**
 * The system's words for each refusal `list_subdirs` passes up, macOS, Linux
 * and Windows alike. The desktop sends the OS text, not a kind, so the text is
 * all there is to read.
 */
const REFUSALS: { said: string; when: RegExp }[] = [
  {
    said: "you don't have permission",
    when: /^(permission denied|operation not permitted|access is denied)\b/i,
  },
  {
    said: "it isn't there any more",
    when: NOT_THERE,
  },
  {
    said: "it isn't a folder",
    when: /^(not a directory|the directory name is invalid)\b/i,
  },
];

const OS_CODE = /\s*(\(os error -?\d+\))$/;

/**
 * Announced, in the error tone: as quiet text a refusal passed for a menu with
 * nothing in it. A reason with no plain words is kept whole under the line, its
 * code never wrapped away from it.
 */
function FolderRefused({ reason }: { reason: string }) {
  const known = REFUSALS.find((r) => r.when.test(reason.trim()));
  const code = reason.match(OS_CODE)?.[1] ?? null;
  const text = code === null ? reason : reason.replace(OS_CODE, "");
  return (
    <p
      role="alert"
      data-tone="error"
      className="flex flex-col gap-0.5 text-pretty text-destructive"
    >
      {known ? (
        `Hylla can't open this folder: ${known.said}.`
      ) : (
        <>
          <span>Hylla can't open this folder.</span>
          <span className="text-small">
            {text}
            {code === null ? null : (
              <>
                {" "}
                <span className="whitespace-nowrap">{code}</span>
              </>
            )}
          </span>
        </>
      )}
    </p>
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
    <span className="contents">
      <BreadcrumbItem className="shrink-0">
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              aria-label="Go to a folder in this path"
              title="Go to a folder in this path"
              className="flex items-center justify-center rounded-sm px-1 text-muted-foreground hover:bg-accent hover:text-foreground"
            >
              <HugeiconsIcon
                icon={MoreHorizontalIcon}
                className="size-3"
                strokeWidth={1.75}
              />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent
            align="start"
            className={`min-w-44 ${MENU_HEIGHT}`}
          >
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
