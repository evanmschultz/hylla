import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { currentWorkspaceEnv } from "@/modules/workspace";
import {
  Cancel01Icon,
  Folder01Icon,
  Search01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { copyToClipboard, revealInFinder } from "./lib/contextActions";
import { fileIconUrl, useIconMode } from "./lib/iconResolver";
import { COMPACT_CONTENT, COMPACT_ITEM } from "./lib/menuItemClass";

type SearchHit = {
  path: string;
  rel: string;
  name: string;
  is_dir: boolean;
};

type SearchResult = {
  hits: SearchHit[];
  truncated: boolean;
  /** OS privacy-guarded folders the walk declined to enter. */
  skipped_protected: string[];
};

const MIN_QUERY_LEN = 2;

/**
 * A line the search says to the reader. It is read, not glanced at, so it is
 * the explorer's body size, a tree row's, never a caption's.
 */
const SAYS = "px-3 py-2 text-[0.8125rem] text-muted-foreground";
const DEBOUNCE_MS = 300;

type Props = {
  rootPath: string;
  onOpenFile: (path: string) => void;
  open: boolean;
  onRequestClose: () => void;
  onActiveChange?: (active: boolean) => void;
  onRevealInTerminal?: (path: string) => void;
  onAttachToAgent?: (path: string) => void;
  /** A finger uses it: the box, its clear control and each hit are touch size. */
  touch?: boolean;
};

export type ExplorerSearchHandle = {
  focus: () => void;
  isFocused: () => boolean;
};

export const ExplorerSearch = forwardRef<ExplorerSearchHandle, Props>(
  function ExplorerSearch(
    {
      rootPath,
      onOpenFile,
      open,
      onRequestClose,
      onActiveChange,
      onRevealInTerminal,
      onAttachToAgent,
      touch = false,
    }: Props,
    ref,
  ) {
    const showHidden = usePreferencesStore((s) => s.showHidden);
    const iconMode = useIconMode();
    const [query, setQuery] = useState("");
    const [results, setResults] = useState<SearchHit[]>([]);
    const [selectedIndex, setSelectedIndex] = useState(0);
    const [searching, setSearching] = useState(false);
    const [truncated, setTruncated] = useState(false);
    const [skippedProtected, setSkippedProtected] = useState<string[]>([]);
    const inputRef = useRef<HTMLInputElement>(null);
    const scrollRef = useRef<HTMLDivElement>(null);
    const lastKeyboardNavAt = useRef(0);

    const active = query.trim().length > 0;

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
        setTruncated(false);
        setSkippedProtected([]);
      }
    }, [open]);

    useEffect(() => {
      const q = query.trim();
      if (q.length < MIN_QUERY_LEN) {
        setResults([]);
        setSelectedIndex(0);
        setSearching(false);
        setTruncated(false);
        setSkippedProtected([]);
        return;
      }
      setSearching(true);
      let alive = true;
      const handle = setTimeout(async () => {
        try {
          const res = await invoke<SearchResult>("fs_search", {
            root: rootPath,
            query: q,
            limit: 200,
            showHidden,
            workspace: currentWorkspaceEnv(),
          });
          if (alive) {
            setResults(res.hits);
            setTruncated(res.truncated);
            setSkippedProtected(res.skipped_protected);
            setSelectedIndex(0);
          }
        } catch (e) {
          if (alive) {
            console.error("fs_search failed:", e);
            setResults([]);
            setTruncated(false);
            setSkippedProtected([]);
            setSelectedIndex(0);
          }
        } finally {
          if (alive) setSearching(false);
        }
      }, DEBOUNCE_MS);

      return () => {
        alive = false;
        clearTimeout(handle);
      };
    }, [query, rootPath, showHidden]);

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

    const handleSelect = (hit: SearchHit) => {
      if (!hit.is_dir) {
        onOpenFile(hit.path);
      }
    };

    return (
      <div className="flex flex-col">
        {open ? (
          <div className="relative shrink-0 px-2 py-1.5 animate-in fade-in-0 slide-in-from-top-3 duration-200 ease-out">
            <HugeiconsIcon
              icon={Search01Icon}
              size={13}
              strokeWidth={2}
              className="absolute top-1/2 left-4 -translate-y-1/2 text-muted-foreground"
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
                if (results.length > 0) {
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    lastKeyboardNavAt.current = Date.now();
                    setSelectedIndex((prev) => (prev + 1) % results.length);
                  } else if (e.key === "ArrowUp") {
                    e.preventDefault();
                    lastKeyboardNavAt.current = Date.now();
                    setSelectedIndex(
                      (prev) => (prev - 1 + results.length) % results.length,
                    );
                  } else if (e.key === "Enter") {
                    e.preventDefault();
                    handleSelect(results[selectedIndex]);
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
                "pl-6.5 text-xs",
                // The clear control sits inside the box's right end.
                touch ? "h-(--touch-target) pr-(--touch-target)" : "h-7 pr-7",
              )}
            />
            {query ? (
              <button
                type="button"
                onClick={() => setQuery("")}
                className={cn(
                  "absolute top-1/2 -translate-y-1/2 rounded text-muted-foreground hover:bg-accent hover:text-foreground",
                  touch
                    ? "right-2 flex size-(--touch-target) items-center justify-center"
                    : "right-3.5 p-0.5",
                )}
                aria-label="Clear search"
              >
                <HugeiconsIcon icon={Cancel01Icon} size={11} strokeWidth={2} />
              </button>
            ) : null}
          </div>
        ) : null}

        {active ? (
          // Radix wraps the hits in a `display: table` box that grows to the
          // widest hit; a block box holds them to the panel, so a long path
          // ends in an ellipsis instead of running off the edge.
          <ScrollArea className="min-h-0 flex-1 [&_[data-slot=scroll-area-viewport]>div]:block!">
            <div className="py-1" ref={scrollRef}>
              {query.trim().length < MIN_QUERY_LEN ? (
                // Too short to search; "No matches" would claim a search ran.
                <div className={SAYS}>
                  Type {MIN_QUERY_LEN} or more letters to search.
                </div>
              ) : searching && results.length === 0 ? (
                <div className={SAYS}>Searching…</div>
              ) : results.length === 0 ? (
                <div className={SAYS}>No matches</div>
              ) : (
                results.map((hit, index) => {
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
                          onClick={() => handleSelect(hit)}
                          onMouseEnter={() => {
                            if (Date.now() - lastKeyboardNavAt.current > 250) {
                              setSelectedIndex(index);
                            }
                          }}
                          className={cn(
                            // Body size, as a tree row's name: the name searched
                            // for is never smaller than the path beside it.
                            "flex w-full items-center gap-1.5 px-2 py-1 text-left text-[0.8125rem] transition-colors",
                            touch && "min-h-(--touch-target)",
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
                          <span className="ml-auto min-w-0 truncate text-[0.8125rem] text-muted-foreground">
                            {hit.rel}
                          </span>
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
              {truncated && results.length > 0 ? (
                <div className={SAYS}>
                  Showing partial results — refine your query.
                </div>
              ) : null}
              {skippedProtected.length > 0 ? (
                <div
                  className={SAYS}
                  title={skippedProtected.join("\n")}
                  data-testid="explorer-search-skipped-protected"
                >
                  Skipped {skippedProtected.length} protected folder
                  {skippedProtected.length === 1 ? "" : "s"} — open one to
                  search inside it.
                </div>
              ) : null}
            </div>
          </ScrollArea>
        ) : null}
      </div>
    );
  },
);
