import { Button } from "@/components/ui/button";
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
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { FoldBar } from "@/components/ui/fold-bar";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { PressedTick } from "@/components/ui/tick-toggle";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { currentWorkspaceEnv } from "@/modules/workspace";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import FilterHorizontalIcon from "@hugeicons/core-free-icons/FilterHorizontalIcon";
import Folder01Icon from "@hugeicons/core-free-icons/Folder01Icon";
import Search01Icon from "@hugeicons/core-free-icons/Search01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import {
  forwardRef,
  useEffect,
  useId,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { copyToClipboard, revealInFinder } from "./lib/contextActions";
import { fileIconUrl, useIconMode } from "./lib/iconResolver";
import { COMPACT_CONTENT, COMPACT_ITEM } from "./lib/menuItemClass";
import { searchPattern } from "./lib/searchMatch";

type SearchHit = {
  path: string;
  rel: string;
  name: string;
  is_dir: boolean;
  /** The desktop matcher's score, higher better. */
  score: number;
};

type SearchResult = {
  /** One page of every match, best first. */
  hits: SearchHit[];
  /** Every match, across all pages. */
  total: number;
  /** The walk stopped at `scan_limit` entries; matches past it went unseen. */
  truncated: boolean;
  scan_limit: number;
  /** OS privacy-guarded folders the walk declined to enter. */
  skipped_protected: string[];
};

/**
 * Hits asked of the desktop at a time. A page, never a cap: the rest come a
 * page more at each "Show more".
 */
export const SEARCH_PAGE = 200;

/**
 * A line the search says to the reader. It is read, not glanced at, so it is
 * the explorer's body size, a tree row's, never a caption's.
 */
const SAYS = "px-3 py-2 text-body text-muted-foreground";
const SAYS_ERROR = "px-3 py-2 text-body text-destructive";
const SAYS_WARNING = "px-3 py-2 text-body text-amber-700 dark:text-amber-400";
/**
 * The phone panel's one left edge, the `pl-4` its title, path line and tree
 * rows take: with a finger, the box, the hits and every line said start there.
 */
const TOUCH_EDGE = "pl-4";
/** Short enough that the list follows each letter as it is typed. */
const DEBOUNCE_MS = 150;

/** Which hits show: every one, or only files, or only folders. */
type HitKind = "all" | "files" | "folders";
const HIT_KINDS: readonly { value: HitKind; label: string }[] = [
  { value: "all", label: "All" },
  { value: "files", label: "Files" },
  { value: "folders", label: "Folders" },
];

/** The desktop's own ranking, or by name. */
type HitOrder = "match" | "name";
const HIT_ORDERS: readonly { value: HitOrder; label: string }[] = [
  { value: "match", label: "Best match" },
  { value: "name", label: "A–Z" },
];

/**
 * The hits as the reader asked to see them. Best match is the desktop's
 * order as sent: it ranks every match before paging, ties included, so a
 * sort here could only lose its ranking.
 */
function arrange(
  hits: readonly SearchHit[],
  kind: HitKind,
  order: HitOrder,
): SearchHit[] {
  const kept = hits.filter((h) =>
    kind === "all" ? true : kind === "folders" ? h.is_dir : !h.is_dir,
  );
  if (order === "name") {
    kept.sort((a, b) =>
      a.name.localeCompare(b.name, undefined, {
        sensitivity: "base",
        numeric: true,
      }),
    );
  }
  return kept;
}

/** The folder a hit's path from the search's start ends in, or "". */
function folderOf(rel: string): string {
  const i = Math.max(rel.lastIndexOf("/"), rel.lastIndexOf("\\"));
  return i < 0 ? "" : rel.slice(0, i);
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

type Props = {
  /** The top of what may be searched. */
  rootPath: string;
  /**
   * Where the reader is. The search covers this folder until they widen it;
   * going up is always their choice.
   */
  folder?: string;
  onOpenFile: (path: string) => void;
  /** Where a list moves into folders, a folder hit opens there. */
  onOpenFolder?: (path: string) => void;
  open: boolean;
  onRequestClose: () => void;
  onActiveChange?: (active: boolean) => void;
  onRevealInTerminal?: (path: string) => void;
  onAttachToAgent?: (path: string) => void;
  /**
   * A finger uses it: the box, its clear control and each hit are touch size,
   * and the hits can be filtered and sorted.
   */
  touch?: boolean;
  /** Hits asked of the desktop at a time; omitted, {@link SEARCH_PAGE}. */
  pageSize?: number;
};

export type ExplorerSearchHandle = {
  focus: () => void;
  isFocused: () => boolean;
};

export const ExplorerSearch = forwardRef<ExplorerSearchHandle, Props>(
  function ExplorerSearch(
    {
      rootPath,
      folder = rootPath,
      onOpenFile,
      onOpenFolder,
      open,
      onRequestClose,
      onActiveChange,
      onRevealInTerminal,
      onAttachToAgent,
      touch = false,
      pageSize = SEARCH_PAGE,
    }: Props,
    ref,
  ) {
    const showHidden = usePreferencesStore((s) => s.showHidden);
    const match = usePreferencesStore((s) => s.explorerSearchMatch);
    const iconMode = useIconMode();
    const [query, setQuery] = useState("");
    const [results, setResults] = useState<SearchHit[]>([]);
    const [selectedIndex, setSelectedIndex] = useState(0);
    const [searching, setSearching] = useState(false);
    const [total, setTotal] = useState(0);
    const [loadingMore, setLoadingMore] = useState(false);
    // The desktop refused a page: said, never shown as "No matches".
    const [failed, setFailed] = useState(false);
    // The walk's own bound, when it stopped there: matches past it are unseen.
    const [stoppedAt, setStoppedAt] = useState<number | null>(null);
    const [skippedProtected, setSkippedProtected] = useState<string[]>([]);
    // Bumped by every new search, so a page asked for by an older one is
    // dropped when it lands.
    const generation = useRef(0);
    const [everywhere, setEverywhere] = useState(false);
    const [kind, setKind] = useState<HitKind>("all");
    const [order, setOrder] = useState<HitOrder>("match");
    const inputRef = useRef<HTMLInputElement>(null);
    const scrollRef = useRef<HTMLDivElement>(null);
    const lastKeyboardNavAt = useRef(0);

    const active = query.trim().length > 0;
    // Inside a folder the search starts there; the whole tree is one tap.
    const scoped = folder !== rootPath;
    const searchRoot = scoped && !everywhere ? folder : rootPath;
    const shown = arrange(results, kind, order);

    useEffect(() => {
      onActiveChange?.(active);
    }, [active, onActiveChange]);

    useEffect(() => {
      if (open) {
        inputRef.current?.focus();
      } else {
        setQuery("");
        setResults([]);
        setSelectedIndex(0);
        setSearching(false);
        setTotal(0);
        setStoppedAt(null);
        setSkippedProtected([]);
        setEverywhere(false);
        setKind("all");
        setOrder("match");
      }
    }, [open]);

    /** One page of the current search, from `offset`. */
    const ask = (offset: number) =>
      invoke<SearchResult>("fs_search", {
        root: searchRoot,
        query: searchPattern(query.trim(), match),
        limit: pageSize,
        offset,
        showHidden,
        workspace: currentWorkspaceEnv(),
      });

    // biome-ignore lint/correctness/useExhaustiveDependencies: `ask` reads exactly these
    useEffect(() => {
      generation.current += 1;
      setLoadingMore(false);
      setFailed(false);
      const q = query.trim();
      if (q.length === 0) {
        setResults([]);
        setSelectedIndex(0);
        setSearching(false);
        setTotal(0);
        setStoppedAt(null);
        setSkippedProtected([]);
        return;
      }
      setSearching(true);
      let alive = true;
      const handle = setTimeout(async () => {
        try {
          const res = await ask(0);
          if (alive) {
            setResults(res.hits);
            setTotal(res.total);
            setStoppedAt(res.truncated ? res.scan_limit : null);
            setSkippedProtected(res.skipped_protected);
            setSelectedIndex(0);
          }
        } catch (e) {
          if (alive) {
            console.error("fs_search failed:", e);
            setResults([]);
            setTotal(0);
            setStoppedAt(null);
            setSkippedProtected([]);
            setSelectedIndex(0);
            setFailed(true);
          }
        } finally {
          if (alive) setSearching(false);
        }
      }, DEBOUNCE_MS);

      return () => {
        alive = false;
        clearTimeout(handle);
      };
    }, [query, searchRoot, showHidden, match, pageSize]);

    const showMore = async () => {
      const asked = generation.current;
      setLoadingMore(true);
      // Asking again withdraws the last refusal; a new one says so again.
      setFailed(false);
      try {
        const res = await ask(results.length);
        if (asked !== generation.current) return;
        setResults((was) => [...was, ...res.hits]);
        setTotal(res.total);
        setStoppedAt(res.truncated ? res.scan_limit : null);
      } catch (e) {
        console.error("fs_search failed:", e);
        if (asked === generation.current) setFailed(true);
      } finally {
        if (asked === generation.current) setLoadingMore(false);
      }
    };

    useImperativeHandle(
      ref,
      () => ({
        focus: () => {
          requestAnimationFrame(() => {
            inputRef.current?.focus();
          });
        },
        isFocused: () => document.activeElement === inputRef.current,
      }),
      [],
    );

    useEffect(() => {
      if (active && results.length > 0) {
        const el = scrollRef.current?.querySelector(
          `[data-index="${selectedIndex}"]`,
        );
        el?.scrollIntoView({ block: "nearest" });
      }
    }, [selectedIndex, results, active]);

    // A new filter or order is a new list: the pick starts at its top.
    // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the list's shape changes, never on a pick
    useEffect(() => {
      setSelectedIndex(0);
    }, [kind, order]);

    const handleSelect = (hit: SearchHit | undefined) => {
      if (!hit) return;
      if (!hit.is_dir) onOpenFile(hit.path);
      else onOpenFolder?.(hit.path);
    };

    return (
      // With hits on screen the list takes the panel's rest and scrolls in
      // it, so the box stays put and the last hit and Show more are reached.
      <div className={cn("flex flex-col", active && "min-h-0 flex-1")}>
        {open ? (
          <div
            className={cn(
              "flex shrink-0 items-center gap-1 px-2 py-1.5 animate-in fade-in-0 slide-in-from-top-3 duration-200 ease-out",
              touch && TOUCH_EDGE,
            )}
          >
            <div className="relative min-w-0 flex-1">
              <HugeiconsIcon
                icon={Search01Icon}
                size={13}
                strokeWidth={2}
                className="absolute top-1/2 left-2 -translate-y-1/2 text-muted-foreground"
              />
              <Input
                ref={inputRef}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    onRequestClose();
                    return;
                  }
                  if (shown.length > 0) {
                    if (e.key === "ArrowDown") {
                      e.preventDefault();
                      lastKeyboardNavAt.current = Date.now();
                      setSelectedIndex((prev) => (prev + 1) % shown.length);
                    } else if (e.key === "ArrowUp") {
                      e.preventDefault();
                      lastKeyboardNavAt.current = Date.now();
                      setSelectedIndex(
                        (prev) => (prev - 1 + shown.length) % shown.length,
                      );
                    } else if (e.key === "Enter") {
                      e.preventDefault();
                      handleSelect(shown[selectedIndex]);
                    }
                  }
                }}
                // A placeholder is a hint that goes once typing starts, not a
                // name a screen reader can rely on.
                aria-label="Search files"
                placeholder="Search files…"
                // The search matches case; a phone keyboard would capitalise or
                // correct a file name typed here and then find nothing.
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                className={cn(
                  "rounded-full pl-6.5 text-label",
                  // The clear control sits inside the box's right end.
                  touch ? "h-(--touch-target) pr-(--touch-target)" : "h-7 pr-7",
                )}
              />
              {query ? (
                <button
                  type="button"
                  onClick={() => setQuery("")}
                  className={cn(
                    "absolute top-1/2 -translate-y-1/2 rounded-sm text-muted-foreground hover:bg-accent hover:text-foreground",
                    touch
                      ? "right-0 flex size-(--touch-target) items-center justify-center"
                      : "right-1.5 p-0.5",
                  )}
                  aria-label="Clear search"
                >
                  <HugeiconsIcon
                    icon={Cancel01Icon}
                    size={11}
                    strokeWidth={2}
                  />
                </button>
              ) : null}
            </div>
            {touch ? (
              <FilterAndSort
                kind={kind}
                onKind={setKind}
                order={order}
                onOrder={setOrder}
              />
            ) : null}
          </div>
        ) : null}

        {open && scoped ? (
          // Where the search looks, said and changed in one place. It starts
          // where the reader is; going wider is their choice.
          <ToggleGroup
            type="single"
            variant="outline"
            aria-label="Search in"
            value={everywhere ? "everywhere" : "here"}
            onValueChange={(v) => {
              if (v === "here" || v === "everywhere")
                setEverywhere(v === "everywhere");
            }}
            className={cn("mx-2 mb-1.5 w-auto shrink-0", touch && "ml-4")}
          >
            <ToggleGroupItem
              value="here"
              data-testid="explorer-search-here"
              className="h-(--touch-target) min-w-0 flex-1 gap-1"
            >
              {!everywhere ? <PressedTick /> : null}
              <span className="min-w-0 truncate">{baseName(folder)}</span>
            </ToggleGroupItem>
            <ToggleGroupItem
              value="everywhere"
              data-testid="explorer-search-everywhere"
              className="h-(--touch-target) min-w-0 flex-1 gap-1"
            >
              {everywhere ? <PressedTick /> : null}
              Everywhere
            </ToggleGroupItem>
          </ToggleGroup>
        ) : null}

        {active ? (
          // Radix wraps the hits in a `display: table` box that grows to the
          // widest hit; a block box holds them to the panel, so a long path
          // ends in an ellipsis instead of running off the edge.
          <ScrollArea className="min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]>div]:block!">
            <div className="py-1" ref={scrollRef}>
              {searching && shown.length === 0 ? (
                <div className={cn(SAYS, touch && TOUCH_EDGE)}>Searching…</div>
              ) : failed && shown.length === 0 ? (
                <div
                  role="alert"
                  data-tone="error"
                  className={cn(SAYS_ERROR, touch && TOUCH_EDGE)}
                >
                  Search failed
                </div>
              ) : shown.length === 0 ? (
                <div className={cn(SAYS, touch && TOUCH_EDGE)}>No matches</div>
              ) : (
                shown.map((hit, index) => {
                  const url = hit.is_dir
                    ? null
                    : fileIconUrl(hit.name, iconMode);
                  const isSelected = index === selectedIndex;
                  return (
                    <ContextMenu key={hit.path}>
                      <ContextMenuTrigger asChild>
                        <button
                          type="button"
                          data-index={index}
                          data-search-hit={hit.rel}
                          onClick={() => handleSelect(hit)}
                          onMouseEnter={() => {
                            if (Date.now() - lastKeyboardNavAt.current > 250) {
                              setSelectedIndex(index);
                            }
                          }}
                          className={cn(
                            // Body size, as a tree row's name: the name searched
                            // for is never smaller than the path beside it.
                            "flex w-full items-center gap-1.5 px-2 py-1 text-left text-body transition-colors",
                            touch && ["min-h-(--touch-target)", TOUCH_EDGE],
                            isSelected
                              ? "bg-accent text-foreground"
                              : "hover:bg-accent/50 text-foreground/80",
                          )}
                          title={hit.path}
                        >
                          {url ? (
                            <img
                              src={url}
                              alt=""
                              className="size-3.5 shrink-0"
                            />
                          ) : (
                            <HugeiconsIcon
                              icon={Folder01Icon}
                              size={13}
                              strokeWidth={1.75}
                              className="shrink-0 text-muted-foreground"
                            />
                          )}
                          {/* The name is what was searched for: the path
                              gives way first. */}
                          <span className="max-w-[75%] shrink-0 truncate">
                            {hit.name}
                          </span>
                          {/* Where it is, never its name a second time: a
                              hit right where the search began has none. */}
                          {folderOf(hit.rel) ? (
                            <span className="ml-auto min-w-0 truncate text-body text-muted-foreground">
                              {folderOf(hit.rel)}
                            </span>
                          ) : null}
                        </button>
                      </ContextMenuTrigger>
                      <ContextMenuContent className={COMPACT_CONTENT}>
                        {!hit.is_dir && (
                          <ContextMenuItem
                            className={COMPACT_ITEM}
                            onSelect={() => onOpenFile(hit.path)}
                          >
                            Open
                          </ContextMenuItem>
                        )}
                        {hit.is_dir && onRevealInTerminal && (
                          <ContextMenuItem
                            className={COMPACT_ITEM}
                            onSelect={() => onRevealInTerminal(hit.path)}
                          >
                            Open in Terminal
                          </ContextMenuItem>
                        )}
                        <ContextMenuItem
                          className={COMPACT_ITEM}
                          onSelect={() => void revealInFinder(hit.path)}
                        >
                          Reveal in Finder
                        </ContextMenuItem>
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          className={COMPACT_ITEM}
                          onSelect={() => void copyToClipboard(hit.path)}
                        >
                          Copy Path
                        </ContextMenuItem>
                        {onAttachToAgent && (
                          <>
                            <ContextMenuSeparator />
                            <ContextMenuItem
                              className={COMPACT_ITEM}
                              onSelect={() => onAttachToAgent(hit.path)}
                            >
                              Attach to Agent
                            </ContextMenuItem>
                          </>
                        )}
                      </ContextMenuContent>
                    </ContextMenu>
                  );
                })
              )}
              {results.length < total ? (
                <div
                  className="flex items-center justify-between gap-2 pr-2"
                  data-testid="explorer-search-more"
                >
                  <span className={cn(SAYS, touch && TOUCH_EDGE)}>
                    {`${results.length.toLocaleString()} of ${total.toLocaleString()}`}
                  </span>
                  <Button
                    variant="outline"
                    size={touch ? "touch" : "sm"}
                    disabled={loadingMore}
                    onClick={() => void showMore()}
                  >
                    Show more
                  </Button>
                </div>
              ) : null}
              {failed && shown.length > 0 ? (
                <div
                  role="alert"
                  data-tone="error"
                  className={cn(SAYS_ERROR, touch && TOUCH_EDGE)}
                >
                  More not loaded
                </div>
              ) : null}
              {stoppedAt !== null ? (
                <div
                  role="status"
                  data-tone="warning"
                  className={cn(SAYS_WARNING, touch && TOUCH_EDGE)}
                  data-testid="explorer-search-stopped"
                >
                  {`Stopped after ${stoppedAt.toLocaleString()} items. Search a smaller folder.`}
                </div>
              ) : null}
              {skippedProtected.length > 0 ? (
                <SkippedProtected folders={skippedProtected} touch={touch} />
              ) : null}
            </div>
          </ScrollArea>
        ) : null}
      </div>
    );
  },
);

/** LEFT-TO-RIGHT MARK: holds a path's edge slashes to its own direction. */
const LRM = "‎";

/**
 * The guarded folders a search did not enter: a count, and on a tap, which.
 * Each is named, with where it is, so the reader can open it on purpose.
 */
function SkippedProtected({
  folders,
  touch,
}: {
  folders: readonly string[];
  touch: boolean;
}) {
  const [open, setOpen] = useState(false);
  const listId = useId();
  const listRef = useRef<HTMLUListElement>(null);
  const n = folders.length;
  // The names open under the last hit, below the fold of a long list: they
  // come into view as they open.
  useEffect(() => {
    if (open) listRef.current?.scrollIntoView?.({ block: "nearest" });
  }, [open]);
  const said = `${n} protected folder${n === 1 ? "" : "s"} skipped`;
  return (
    <div>
      <FoldBar
        folded={!open}
        onToggle={() => setOpen((o) => !o)}
        what={said}
        bodyId={listId}
        data-testid="explorer-search-skipped-protected"
        // A whole row of the list, its words set in by the list's own edge.
        bleed={false}
        className={cn(SAYS, "py-0 pr-1", touch && TOUCH_EDGE)}
      >
        <span className="min-w-0 flex-1">{said}</span>
      </FoldBar>
      <ul id={listId} ref={listRef} hidden={!open} className="pb-1">
        {folders.map((f) => (
          <li
            key={f}
            title={f}
            // Set in under the line's words, as what it holds.
            className={cn(
              "flex min-w-0 items-center gap-1.5 px-3 py-1 pl-7 text-body",
              touch && "pl-8",
            )}
          >
            {/* The end of a guarded folder's path is what tells it from the
                next, and their starts are alike: the path gives way at its
                start. Right-to-left puts the cut there; a left-to-right mark
                at each end keeps the path's own slashes in place. */}
            <span dir="rtl" className="min-w-0 flex-1 truncate text-left">
              {`${LRM}${f}${LRM}`}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * Which hits show and in what order, behind one finger-sized button beside
 * the box. A mark on the button says when either is not the usual.
 */
function FilterAndSort({
  kind,
  onKind,
  order,
  onOrder,
}: {
  kind: HitKind;
  onKind: (kind: HitKind) => void;
  order: HitOrder;
  onOrder: (order: HitOrder) => void;
}) {
  const changed = kind !== "all" || order !== "match";
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant={changed ? "secondary" : "ghost"}
          size="icon-touch"
          aria-label={changed ? "Filter and sort, changed" : "Filter and sort"}
          title="Filter and sort"
          data-testid="explorer-search-filter"
          className="relative shrink-0 text-muted-foreground"
        >
          <HugeiconsIcon
            icon={FilterHorizontalIcon}
            size={16}
            strokeWidth={2}
          />
          {changed ? (
            <span
              aria-hidden="true"
              className="absolute top-2 right-2 size-2 rounded-full bg-primary"
            />
          ) : null}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="min-w-44">
        <DropdownMenuLabel>Show</DropdownMenuLabel>
        <DropdownMenuRadioGroup
          value={kind}
          onValueChange={(v) => {
            const next = HIT_KINDS.find((k) => k.value === v);
            if (next) onKind(next.value);
          }}
        >
          {HIT_KINDS.map((k) => (
            <DropdownMenuRadioItem key={k.value} value={k.value}>
              {k.label}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        <DropdownMenuSeparator />
        <DropdownMenuLabel>Sort</DropdownMenuLabel>
        <DropdownMenuRadioGroup
          value={order}
          onValueChange={(v) => {
            const next = HIT_ORDERS.find((o) => o.value === v);
            if (next) onOrder(next.value);
          }}
        >
          {HIT_ORDERS.map((o) => (
            <DropdownMenuRadioItem key={o.value} value={o.value}>
              {o.label}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
