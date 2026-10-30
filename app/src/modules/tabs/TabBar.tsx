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
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { fmtShortcut, MOD_KEY, SHIFT_KEY } from "@/lib/platform";
import { cn } from "@/lib/utils";
import {
  ALL_LANGUAGES,
  EXPOSED_LANGUAGES,
} from "@/modules/editor/lib/languageDefinitions";
import { resolveDisplayName } from "@/modules/editor/lib/languageResolver";
import { fileIconUrl, useIconMode } from "@/modules/explorer/lib/iconResolver";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { findLeafLaunch, isLeaf } from "@/modules/terminal/lib/panes";
import ArrowLeft01Icon from "@hugeicons/core-free-icons/ArrowLeft01Icon";
import ArrowRight01Icon from "@hugeicons/core-free-icons/ArrowRight01Icon";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import Clock01Icon from "@hugeicons/core-free-icons/Clock01Icon";
import ComputerDesk01Icon from "@hugeicons/core-free-icons/ComputerDesk01Icon";
import ComputerTerminal02Icon from "@hugeicons/core-free-icons/ComputerTerminal02Icon";
import GitBranchIcon from "@hugeicons/core-free-icons/GitBranchIcon";
import GitCompareIcon from "@hugeicons/core-free-icons/GitCompareIcon";
import Globe02Icon from "@hugeicons/core-free-icons/Globe02Icon";
import HierarchyCircle01Icon from "@hugeicons/core-free-icons/HierarchyCircle01Icon";
import Home01Icon from "@hugeicons/core-free-icons/Home01Icon";
import IncognitoIcon from "@hugeicons/core-free-icons/IncognitoIcon";
import KanbanIcon from "@hugeicons/core-free-icons/KanbanIcon";
import PencilEdit02Icon from "@hugeicons/core-free-icons/PencilEdit02Icon";
import PlusSignIcon from "@hugeicons/core-free-icons/PlusSignIcon";
import ReloadIcon from "@hugeicons/core-free-icons/ReloadIcon";
import Tick02Icon from "@hugeicons/core-free-icons/Tick02Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  Fragment,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { LaunchCommandDialog } from "./LaunchCommandDialog";
import { labelFor } from "./lib/tabLabel";
import type { EditorTab, Tab, TerminalTab } from "./lib/useTabs";

type Props = {
  tabs: Tab[];
  activeId: number;
  onSelect: (id: number) => void;
  onNew: () => void;
  onNewBlock: () => void;
  onNewPrivate: () => void;
  onNewPreview: () => void;
  onNewEditor: () => void;
  onNewGitGraph: () => void;
  onClose: (id: number) => void;
  /** Pin (promote) a preview tab to persistent on double-click. */
  onPin: (id: number) => void;
  /** Set a terminal tab's custom label; empty string resets to default. */
  onRename: (id: number, title: string) => void;
  /** Set or clear the command a terminal tab runs after a restart. */
  onSetLaunch?: (id: number, command: string | undefined) => void;
  /** Move a dragged tab to a new position (insertion gap index 0..tabs.length). */
  onReorder: (fromId: number, toGapIndex: number) => void;
  onOverrideLanguage?: (id: number, lang: string | null) => void;
  compact?: boolean;
  /**
   * New tab sits beside the strip, never in it, so tabs that overflow scroll
   * under it instead of pushing it out of reach. The phone always pins it.
   */
  pinNewTab?: boolean;
  /** False where the header offers New tab in its More menu instead. */
  newTab?: boolean;
};

/**
 * Where tabs continue past an edge, an arrow sits there (ARROW px) and the
 * tabs fade out before reaching it (FADE px), so a label never runs into the
 * arrow and reads as one word with it. The arrow is 24px wide, the smallest
 * pointer target WCAG 2.5.8 allows.
 */
const ARROW = 24;
const FADE = 12;
const EDGE = ARROW + FADE;
const SNAP = "x mandatory";
/** How long a wheel is still before the strip settles on a tab. */
const WHEEL_SETTLE_MS = 150;

export function TabBar({
  tabs,
  activeId,
  onSelect,
  onNew,
  onNewBlock,
  onNewPrivate,
  onNewPreview,
  onNewEditor,
  onNewGitGraph,
  onClose,
  onPin,
  onRename,
  onSetLaunch,
  onReorder,
  onOverrideLanguage,
  compact,
  pinNewTab = false,
  newTab = true,
}: Props) {
  // `compact` is the narrow-header sizing; the leading marker is phone chrome
  // and never reaches a narrow desktop window.
  const phoneStrip = Boolean(compact) && isPhoneBuild();
  const pinned = phoneStrip || pinNewTab;
  const iconMode = useIconMode();
  const scrollRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLFieldSetElement>(null);
  const roomRef = useRef<HTMLDivElement>(null);
  const stripRef = useRef<HTMLDivElement>(null);
  const [editingId, setEditingId] = useState<number | null>(null);
  const [launchTabId, setLaunchTabId] = useState<number | null>(null);
  const launchTab = tabs.filter(launchable).find((t) => t.id === launchTabId);
  const [draggingId, setDraggingId] = useState<number | null>(null);
  const [dropGap, setDropGap] = useState<number | null>(null);
  const [showAllLanguages, setShowAllLanguages] = useState(false);
  const dropGapRef = useRef<number | null>(null);
  const suppressClickRef = useRef<number | null>(null);
  const drag = useRef<{
    pointerId: number;
    startX: number;
    fromId: number;
    active: boolean;
    previousUserSelect: string;
  } | null>(null);

  // Play the enter animation only for tabs opened after the first paint, never
  // the restored set and never on switch/reorder (triggers are keyed, so they
  // don't remount then). The ref is seeded with the initial ids on first render.
  const seenRef = useRef<Set<number> | null>(null);
  const firstRender = seenRef.current === null;
  let seen = seenRef.current;
  if (seen === null) {
    seen = new Set(tabs.map((t) => t.id));
    seenRef.current = seen;
  }
  useEffect(() => {
    seenRef.current = new Set(tabs.map((t) => t.id));
  }, [tabs]);

  // Single shared pill slides to the active tab instead of each tab toggling
  // its own background. Measured relative to the list (its offsetParent) so it
  // scrolls with the strip for free; transform/width only, no layout on siblings.
  const [pill, setPill] = useState<{ left: number; width: number } | null>(
    null,
  );
  const [pillReady, setPillReady] = useState(false);

  const measurePill = useCallback(
    (activeIndex?: number, layoutHasDropIndicator = false) => {
      const list = listRef.current;
      const tabElements = list?.querySelectorAll<HTMLElement>("[data-tab-id]");
      const el =
        activeIndex === undefined
          ? list?.querySelector<HTMLElement>('[data-tab-active="true"]')
          : tabElements?.[activeIndex];
      if (!el) {
        setPill(null);
        return;
      }
      if (layoutHasDropIndicator && list) {
        const listRect = list.getBoundingClientRect();
        const tabRect = el.getBoundingClientRect();
        setPill({
          left: tabRect.left - listRect.left + list.scrollLeft,
          width: tabRect.width,
        });
        return;
      }
      setPill({ left: el.offsetLeft, width: el.offsetWidth });
    },
    [],
  );

  useLayoutEffect(() => {
    const sourceIndex = tabs.findIndex((tab) => tab.id === draggingId);
    const layoutHasDropIndicator =
      draggingId !== null &&
      dropGap !== null &&
      dropGap !== sourceIndex &&
      dropGap !== sourceIndex + 1;
    measurePill(
      tabs.findIndex((tab) => tab.id === activeId),
      layoutHasDropIndicator,
    );
  }, [measurePill, activeId, tabs, draggingId, dropGap]);

  useEffect(() => {
    const list = listRef.current;
    if (!list) return;
    const ro = new ResizeObserver(() => measurePill());
    ro.observe(list);
    return () => ro.disconnect();
  }, [measurePill]);

  const endDrag = useCallback(
    (pointerId?: number, captureTarget?: HTMLElement) => {
      const st = drag.current;
      if (!st || (pointerId !== undefined && st.pointerId !== pointerId)) {
        return false;
      }
      // Clear ownership before release: releasePointerCapture synchronously
      // dispatches lostpointercapture in some engines, which must be a no-op.
      drag.current = null;
      dropGapRef.current = null;
      setDraggingId(null);
      setDropGap(null);
      document.body.style.userSelect = st.previousUserSelect;
      if (
        captureTarget?.hasPointerCapture?.(st.pointerId) &&
        captureTarget.releasePointerCapture
      ) {
        captureTarget.releasePointerCapture(st.pointerId);
      }
      return true;
    },
    [],
  );

  useEffect(() => {
    const st = drag.current;
    if (st && !tabs.some((tab) => tab.id === st.fromId)) endDrag();
  }, [tabs, endDrag]);

  useEffect(
    () => () => {
      endDrag();
    },
    [endDrag],
  );

  const setLatestDropGap = (gap: number) => {
    dropGapRef.current = gap;
    setDropGap(gap);
  };

  const moveActivationFocus = (
    current: HTMLButtonElement,
    direction: "first" | "last" | "next" | "previous",
  ) => {
    const tabElements = listRef.current?.querySelectorAll<HTMLButtonElement>(
      "[data-tab-activation]",
    );
    if (!tabElements?.length) return;
    const currentIndex = Array.from(tabElements).indexOf(current);
    const targetIndex =
      direction === "first"
        ? 0
        : direction === "last"
          ? tabElements.length - 1
          : direction === "next"
            ? (currentIndex + 1) % tabElements.length
            : (currentIndex - 1 + tabElements.length) % tabElements.length;
    const target = tabElements[targetIndex];
    const id = Number(target.dataset.tabActivation);
    onSelect(id);
    target.focus();
  };

  // Hold the transition off until the pill is first placed, so it never slides
  // in from the origin on mount.
  useEffect(() => {
    if (pill && !pillReady) {
      const id = requestAnimationFrame(() => setPillReady(true));
      return () => cancelAnimationFrame(id);
    }
  }, [pill, pillReady]);

  const gapAtX = (clientX: number) => {
    const els = Array.from(
      scrollRef.current?.querySelectorAll<HTMLElement>("[data-tab-id]") ?? [],
    );
    for (let i = 0; i < els.length; i++) {
      const r = els[i].getBoundingClientRect();
      if (clientX < r.left + r.width / 2) return i;
    }
    return els.length;
  };

  // Horizontal wheel scroll without holding shift.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    // Snapping holds off while the wheel turns: each small step alone would
    // snap straight back to the tab it left. It comes back once the wheel
    // stops, and the strip settles on the nearest tab.
    let settle: ReturnType<typeof setTimeout> | undefined;
    const onWheel = (e: WheelEvent) => {
      if (Math.abs(e.deltaY) <= Math.abs(e.deltaX)) return;
      if (el.scrollWidth <= el.clientWidth) return;
      e.preventDefault();
      el.style.scrollSnapType = "none";
      el.scrollLeft += e.deltaY;
      clearTimeout(settle);
      settle = setTimeout(() => {
        el.style.scrollSnapType = SNAP;
      }, WHEEL_SETTLE_MS);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      clearTimeout(settle);
      el.removeEventListener("wheel", onWheel);
    };
  }, []);

  // Which edges have tabs past them, and the widest a tab may be. A tab cut at
  // a hard edge reads as a different, shorter word; a faded edge reads as
  // "more this way".
  const [overflow, setOverflow] = useState({
    before: false,
    after: false,
    cap: 0,
    end: 0,
  });
  const endRef = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const el = scrollRef.current;
    const list = listRef.current;
    const room = roomRef.current;
    if (!el) return;
    const measure = () => {
      const before = el.scrollLeft > 1;
      const after = el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
      const cap = room ? tabCap(room, stripRef.current) : 0;
      const starts = Array.from(
        list?.querySelectorAll<HTMLElement>("[data-tab-id]") ?? [],
        (t) => t.offsetLeft,
      );
      const end = endRoom(
        starts,
        el.scrollWidth - (endRef.current?.offsetWidth ?? 0),
        el.clientWidth,
      );
      setOverflow((o) =>
        o.before === before &&
        o.after === after &&
        o.cap === cap &&
        o.end === end
          ? o
          : { before, after, cap, end },
      );
    };
    measure();
    el.addEventListener("scroll", measure, { passive: true });
    // A tab easing in or to a new width changes what overflows without
    // resizing any box observed here, so its end is measured too.
    el.addEventListener("transitionend", measure);
    el.addEventListener("animationend", measure);
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    if (list) ro.observe(list);
    if (room) ro.observe(room);
    return () => {
      el.removeEventListener("scroll", measure);
      el.removeEventListener("transitionend", measure);
      el.removeEventListener("animationend", measure);
      ro.disconnect();
    };
  }, []);
  const fade = edgeFade(overflow.before, overflow.after);
  const scrollStrip = (direction: 1 | -1) => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollBy({ left: direction * el.clientWidth * 0.8, behavior: "smooth" });
  };

  // Keep the active tab visible after selection / open, and when the strip
  // narrows under it: a zoom or a smaller window changes no tab, yet can
  // leave the active one scrolled out of sight.
  const activeIdRef = useRef(activeId);
  activeIdRef.current = activeId;
  const revealActive = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const active = el.querySelector<HTMLElement>(
      `[data-tab-id="${activeIdRef.current}"]`,
    );
    active?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, []);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new active tab is what this reveals
  useEffect(revealActive, [activeId, revealActive]);
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const ro = new ResizeObserver(revealActive);
    ro.observe(el);
    return () => ro.disconnect();
  }, [revealActive]);

  // The menu opens on a pointer's press. A click with no press before it, as
  // a screen reader's press or WebDriver sends, would otherwise do nothing.
  const [newTabOpen, setNewTabOpen] = useState(false);
  const newTabPressed = useRef(false);
  const newTabMenu = (
    <DropdownMenu open={newTabOpen} onOpenChange={setNewTabOpen}>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="icon"
          className="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
          title="New tab"
          aria-label="New tab"
          onPointerDown={() => {
            newTabPressed.current = true;
          }}
          onClick={() => {
            if (!newTabPressed.current) setNewTabOpen((open) => !open);
            newTabPressed.current = false;
          }}
        >
          <HugeiconsIcon icon={PlusSignIcon} size={14} strokeWidth={2} />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        className="min-w-44"
        onCloseAutoFocus={(e) => e.preventDefault()}
      >
        <NewTabMenuItems
          onNew={onNew}
          onNewBlock={onNewBlock}
          onNewPrivate={onNewPrivate}
          onNewPreview={onNewPreview}
          onNewEditor={onNewEditor}
          onNewGitGraph={onNewGitGraph}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  );

  // A phone-width strip shows about one tab, so a long label would scroll the
  // button out of reach; the phone pins it beside the strip instead.
  const scroller = (
    <div
      ref={scrollRef}
      data-tauri-drag-region
      data-more-before={overflow.before ? "" : undefined}
      data-more-after={overflow.after ? "" : undefined}
      className="min-w-0 shrink overflow-x-auto [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
      // Scrolling a tab into view stops it clear of the fades, and the strip
      // only ever rests with a whole tab starting there: a tab cut at that
      // edge reads as a shorter, different word.
      style={{
        scrollPaddingInline: EDGE,
        scrollSnapType: SNAP,
        maskImage: fade,
        WebkitMaskImage: fade,
      }}
    >
      {/* The end pixel keeps a fractional last tab inside the scroll range
          under a fractional zoom. */}
      <div className="flex w-max items-center gap-0.5 pe-px">
        <fieldset
          ref={listRef}
          aria-label="Open tabs"
          className="relative m-0 flex h-7 min-w-0 w-max items-center gap-0.5 border-0 bg-transparent p-0"
        >
          <span
            aria-hidden
            className="pointer-events-none absolute left-0 top-1/2 h-7 rounded-md bg-foreground/[0.07] shadow-sm ring-1 ring-inset ring-foreground/[0.05]"
            style={
              pill
                ? {
                    width: pill.width,
                    transform: `translate(${pill.left}px, -50%)`,
                    transitionProperty: pillReady ? "transform, width" : "none",
                    transitionDuration: "var(--dur-base)",
                    transitionTimingFunction: "var(--ease-premium)",
                  }
                : { opacity: 0 }
            }
          />
          {tabs.map((t, i) => {
            const isPreview = t.kind === "editor" && (t as EditorTab).preview;
            const isActive = t.id === activeId;
            const isNew = !firstRender && !seen.has(t.id);

            const srcIndex = tabs.findIndex((x) => x.id === draggingId);
            const showGap = (gap: number) =>
              draggingId !== null &&
              dropGap === gap &&
              gap !== srcIndex &&
              gap !== srcIndex + 1;

            // While renaming, render a non-button cell so the <input> is not
            // nested inside the trigger <button> (invalid HTML, and WebKit
            // blocks focus/selection on inputs inside buttons).
            if (editingId === t.id && t.kind === "terminal") {
              return (
                <Fragment key={t.id}>
                  {showGap(i) && <DropIndicator />}
                  <div
                    data-tab-id={t.id}
                    style={{ scrollSnapAlign: "start" }}
                    className={cn(
                      "flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-accent text-label text-foreground",
                      compact ? "px-1.5" : "px-2",
                    )}
                  >
                    <TabIcon tab={t} />
                    <TabRenameInput
                      initial={labelFor(t)}
                      onCommit={(value) => {
                        onRename(t.id, value);
                        setEditingId(null);
                      }}
                      onCancel={() => setEditingId(null)}
                    />
                  </div>
                  {i === tabs.length - 1 && showGap(tabs.length) && (
                    <DropIndicator />
                  )}
                </Fragment>
              );
            }

            const languageMenu =
              t.kind === "editor" ? (
                <DropdownMenu
                  onOpenChange={(open) => {
                    if (!open) setShowAllLanguages(false);
                  }}
                >
                  <DropdownMenuTrigger asChild>
                    <button
                      type="button"
                      aria-label={`Select language for ${labelFor(t)}`}
                      data-no-drag
                      className="-m-1 inline-flex shrink-0 cursor-pointer items-center justify-center rounded-sm p-1 transition-all hover:bg-accent hover:text-accent-foreground hover:shadow-[0_0_4px_var(--color-popover-foreground)] hover:ring-1 hover:ring-primary/30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <TabIcon tab={t} />
                    </button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent
                    align="start"
                    side="bottom"
                    sideOffset={6}
                    alignOffset={-4}
                    className="max-h-75 w-48 overflow-y-auto rounded-xl border border-border/40 bg-popover/90 p-1 backdrop-blur-md shadow-lg"
                    onClick={(e) => e.stopPropagation()}
                    onPointerDown={(e) => e.stopPropagation()}
                    onPointerUp={(e) => e.stopPropagation()}
                  >
                    <DropdownMenuItem
                      onSelect={() => {
                        onOverrideLanguage?.(t.id, null);
                      }}
                      className="flex items-center gap-2 px-2.5 py-1.5 text-label rounded-lg cursor-default focus:bg-accent focus:text-accent-foreground"
                    >
                      <img
                        src={fileIconUrl(t.title, iconMode)}
                        className="size-3.5 shrink-0 object-contain"
                        alt=""
                      />
                      <div className="flex flex-1 flex-col">
                        <span>Auto Detect</span>
                        <span className="text-small text-muted-foreground italic">
                          Mode: {resolveDisplayName(t.title)}
                        </span>
                      </div>
                      {!(t as EditorTab).overrideLanguage && (
                        <HugeiconsIcon
                          icon={Tick02Icon}
                          className="size-3.5 text-primary"
                        />
                      )}
                    </DropdownMenuItem>
                    <DropdownMenuItem
                      onSelect={(e) => {
                        e.preventDefault();
                        setShowAllLanguages((v) => !v);
                      }}
                      className="w-full px-2.5 py-1.5 text-left text-label text-primary/60 hover:text-primary rounded-lg transition-colors hover:bg-accent"
                    >
                      {showAllLanguages
                        ? "↑ Fewer languages"
                        : "↓ All languages"}
                    </DropdownMenuItem>
                    <DropdownMenuSeparator className="my-1 border-t border-border/30" />
                    {(showAllLanguages ? ALL_LANGUAGES : EXPOSED_LANGUAGES).map(
                      (lang) => {
                        const isSelected =
                          (t as EditorTab).overrideLanguage === lang.ext;
                        return (
                          <DropdownMenuItem
                            key={lang.ext}
                            onSelect={() =>
                              onOverrideLanguage?.(t.id, lang.ext)
                            }
                            className="flex items-center gap-2 px-2.5 py-1.5 text-label rounded-lg cursor-default focus:bg-accent focus:text-accent-foreground"
                          >
                            <img
                              src={fileIconUrl(`dummy.${lang.ext}`, iconMode)}
                              className="size-3.5 shrink-0 object-contain"
                              alt=""
                            />
                            <span className="flex-1">{lang.name}</span>
                            {isSelected && (
                              <HugeiconsIcon
                                icon={Tick02Icon}
                                className="size-3.5 text-primary"
                              />
                            )}
                          </DropdownMenuItem>
                        );
                      },
                    )}
                  </DropdownMenuContent>
                </DropdownMenu>
              ) : null;

            const trigger = (
              <div
                data-tab-id={t.id}
                data-tab-active={isActive ? "true" : undefined}
                // The strip is shared chrome: a view's own size stays in the
                // view, so every label here is the window's size.
                data-tab-kind={t.kind}
                onAuxClick={(e) => {
                  if (e.button === 1 && tabs.length > 1) {
                    e.preventDefault();
                    e.stopPropagation();
                    onClose(t.id);
                  }
                }}
                className={cn(
                  "group relative z-[1] flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-transparent text-label transition-colors",
                  isNew && "hylla-tab-in",
                  isActive
                    ? "text-foreground dark:text-foreground"
                    : "text-muted-foreground hover:text-foreground/80 dark:text-muted-foreground",
                  draggingId === t.id && "opacity-50",
                  compact
                    ? "px-1.5!"
                    : tabs.length === 1
                      ? "px-2!"
                      : "ps-2! pe-1!",
                )}
                // Never wider than the strip can be, so the active tab is
                // always whole and a long label ends in an ellipsis, not a cut.
                style={{
                  maxWidth: overflow.cap || undefined,
                  scrollSnapAlign: "start",
                }}
              >
                {languageMenu}
                <button
                  type="button"
                  data-tab-activation={t.id}
                  // A long label ends in an ellipsis; the whole of it shows on
                  // hover, and the text a screen reader reads is never cut.
                  title={labelFor(t)}
                  aria-pressed={isActive}
                  tabIndex={isActive ? 0 : -1}
                  onClick={(e) => {
                    if (suppressClickRef.current === t.id) {
                      suppressClickRef.current = null;
                      e.preventDefault();
                      return;
                    }
                    onSelect(t.id);
                  }}
                  onKeyDown={(e) => {
                    const direction =
                      e.key === "ArrowLeft"
                        ? "previous"
                        : e.key === "ArrowRight"
                          ? "next"
                          : e.key === "Home"
                            ? "first"
                            : e.key === "End"
                              ? "last"
                              : null;
                    if (!direction) return;
                    e.preventDefault();
                    moveActivationFocus(e.currentTarget, direction);
                  }}
                  onPointerDown={(e) => {
                    if (e.button !== 0) return;
                    if (drag.current) {
                      e.preventDefault();
                      return;
                    }
                    e.currentTarget.setPointerCapture(e.pointerId);
                    drag.current = {
                      pointerId: e.pointerId,
                      startX: e.clientX,
                      fromId: t.id,
                      active: false,
                      previousUserSelect: document.body.style.userSelect,
                    };
                  }}
                  onPointerMove={(e) => {
                    const st = drag.current;
                    if (!st || st.pointerId !== e.pointerId) return;
                    if (!st.active) {
                      if (Math.abs(e.clientX - st.startX) < 4) return;
                      st.active = true;
                      setDraggingId(st.fromId);
                      document.body.style.userSelect = "none";
                    }
                    e.preventDefault();
                    setLatestDropGap(gapAtX(e.clientX));
                  }}
                  onPointerUp={(e) => {
                    const st = drag.current;
                    if (!st || st.pointerId !== e.pointerId) {
                      e.preventDefault();
                      return;
                    }
                    if (st.active) {
                      const latestGap = gapAtX(e.clientX);
                      if (dropGapRef.current !== latestGap) {
                        setLatestDropGap(latestGap);
                      }
                      suppressClickRef.current = t.id;
                      window.setTimeout(() => {
                        if (suppressClickRef.current === t.id) {
                          suppressClickRef.current = null;
                        }
                      }, 0);
                      onReorder(st.fromId, latestGap);
                    }
                    endDrag(e.pointerId, e.currentTarget);
                  }}
                  onPointerCancel={(e) => {
                    endDrag(e.pointerId, e.currentTarget);
                  }}
                  onLostPointerCapture={(e) => {
                    endDrag(e.pointerId);
                  }}
                  onDoubleClick={() => isPreview && onPin(t.id)}
                  onMouseDown={(e) => {
                    if (e.button === 1) e.preventDefault();
                  }}
                  className={cn(
                    "inline-flex h-full min-w-0 flex-initial items-center justify-center gap-1.5 rounded-md bg-transparent px-0 py-0 text-label whitespace-nowrap text-inherit transition-all hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                    compact ? "max-w-48" : "max-w-80",
                  )}
                >
                  {t.kind !== "editor" && <TabIcon tab={t} />}
                  {/* The phone strip clips a long label, so there the marker
                      leads or it is cut off with the text it follows. */}
                  {phoneStrip ? unsavedMarker(t) : null}
                  {/* Preview tabs use italic to signal the transient state,
                        matching the visual convention from VSCode. */}
                  <span className={cn("truncate", isPreview && "italic")}>
                    {labelFor(t)}
                  </span>
                  {phoneStrip ? null : unsavedMarker(t)}
                </button>
                {tabs.length > 1 && (
                  <button
                    type="button"
                    aria-label="Close tab"
                    data-no-drag
                    onClick={(e) => {
                      e.stopPropagation();
                      onClose(t.id);
                    }}
                    // Shown on the active tab and wherever focus is, never
                    // only under a pointer.
                    className={cn(
                      "shrink-0 rounded-sm p-0.5 transition-opacity hover:bg-accent hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      isActive
                        ? "opacity-100"
                        : "opacity-0 group-hover:opacity-60 group-focus-within:opacity-100",
                    )}
                  >
                    <HugeiconsIcon
                      icon={Cancel01Icon}
                      size={11}
                      strokeWidth={2}
                    />
                  </button>
                )}
              </div>
            );

            const tabNode =
              t.kind === "terminal" ? (
                <ContextMenu>
                  <ContextMenuTrigger asChild>{trigger}</ContextMenuTrigger>
                  <ContextMenuContent
                    className="min-w-32 p-1"
                    onCloseAutoFocus={(e) => e.preventDefault()}
                  >
                    <ContextMenuItem
                      className="gap-2 rounded-sm px-2.5 py-1.5 text-label"
                      onSelect={() => setEditingId(t.id)}
                    >
                      <HugeiconsIcon
                        icon={PencilEdit02Icon}
                        size={13}
                        strokeWidth={1.75}
                      />
                      <span className="flex-1">Rename</span>
                    </ContextMenuItem>
                    {onSetLaunch && launchable(t) && (
                      <ContextMenuItem
                        className="gap-2 rounded-sm px-2.5 py-1.5 text-label"
                        onSelect={() => setLaunchTabId(t.id)}
                      >
                        <HugeiconsIcon
                          icon={ReloadIcon}
                          size={13}
                          strokeWidth={1.75}
                        />
                        <span className="flex-1">Run on restart…</span>
                      </ContextMenuItem>
                    )}
                    {tabs.length > 1 && (
                      <>
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          className="gap-2 rounded-sm px-2.5 py-1.5 text-label"
                          onSelect={() => onClose(t.id)}
                        >
                          <HugeiconsIcon
                            icon={Cancel01Icon}
                            size={13}
                            strokeWidth={1.75}
                          />
                          <span className="flex-1">Close</span>
                        </ContextMenuItem>
                      </>
                    )}
                  </ContextMenuContent>
                </ContextMenu>
              ) : (
                trigger
              );

            return (
              <Fragment key={t.id}>
                {showGap(i) && <DropIndicator />}
                {tabNode}
                {i === tabs.length - 1 && showGap(tabs.length) && (
                  <DropIndicator />
                )}
              </Fragment>
            );
          })}
        </fieldset>
        {pinned || !newTab ? null : newTabMenu}
        <span
          ref={endRef}
          aria-hidden
          className="shrink-0 self-stretch"
          style={{ width: overflow.end }}
        />
      </div>
      {launchTab && onSetLaunch && (
        <LaunchCommandDialog
          open
          onOpenChange={(open) => {
            if (!open) setLaunchTabId(null);
          }}
          current={findLeafLaunch(launchTab.paneTree, launchTab.activeLeafId)}
          split={!isLeaf(launchTab.paneTree)}
          onSave={(command) => onSetLaunch(launchTab.id, command)}
        />
      )}
    </div>
  );

  // The arrows sit outside the masked scroller, so the fade never hides them.
  const strip = (
    <div
      ref={stripRef}
      className={cn(
        "relative flex min-w-0 shrink",
        // Room for at least part of the active tab, which it scrolls to.
        pinNewTab && "min-w-12",
      )}
    >
      {scroller}
      {overflow.before && (
        <MoreTabsButton side="before" onClick={() => scrollStrip(-1)} />
      )}
      {overflow.after && (
        <MoreTabsButton side="after" onClick={() => scrollStrip(1)} />
      )}
    </div>
  );

  // Takes all the room the header leaves, whatever the tabs need, so the cap
  // read off it never follows the tabs themselves. Its empty end drags the
  // window.
  return (
    <div
      ref={roomRef}
      data-tab-room
      data-tauri-drag-region
      className="flex h-full min-w-0 flex-1 items-center gap-2"
    >
      {strip}
      {pinned && newTab ? newTabMenu : null}
    </div>
  );
}

/** The `gap-2` between the strip and New tab. */
const ROOM_GAP = 8;

/**
 * The widest a tab may be: the room less everything else in it. The strip is
 * as wide as its tabs, so a cap read off the strip could only ever shrink.
 */
function tabCap(room: HTMLElement, strip: HTMLElement | null): number {
  let cap = room.clientWidth;
  for (const child of Array.from(room.children)) {
    if (child !== strip) cap -= (child as HTMLElement).offsetWidth + ROOM_GAP;
  }
  return Math.max(0, cap);
}

/**
 * Room past the last tab so the strip's far end is also a place where a tab
 * starts just past the near edge's fade. Without it the far end is wherever
 * the tabs happen to stop, and a tab sits cut under the near edge there.
 * `starts` are the tabs' left edges in the content, `content` its width
 * without this room.
 */
export function endRoom(
  starts: number[],
  content: number,
  client: number,
): number {
  const end = content - client;
  if (end <= 0) return 0;
  const rest = starts.map((s) => s - EDGE).find((at) => at >= end);
  return rest === undefined ? 0 : Math.ceil(rest - end);
}

/** A mask that fades each edge the strip's tabs continue past, or none. */
export function edgeFade(before: boolean, after: boolean): string | undefined {
  if (!before && !after) return undefined;
  const start = before
    ? `transparent ${ARROW}px, #000 ${EDGE}px`
    : "#000, #000";
  const end = after
    ? `#000 calc(100% - ${EDGE}px), transparent calc(100% - ${ARROW}px)`
    : "#000, #000";
  return `linear-gradient(to right, ${start}, ${end})`;
}

export type NewTabHandlers = {
  onNew: () => void;
  onNewBlock: () => void;
  onNewPrivate: () => void;
  onNewPreview: () => void;
  onNewEditor: () => void;
  onNewGitGraph: () => void;
};

/** Every kind of new tab, for any menu that offers them. */
export function NewTabMenuItems({
  onNew,
  onNewBlock,
  onNewPrivate,
  onNewPreview,
  onNewEditor,
  onNewGitGraph,
}: NewTabHandlers) {
  return (
    <>
      <DropdownMenuItem onSelect={() => onNew()}>
        <HugeiconsIcon
          icon={ComputerTerminal02Icon}
          size={14}
          strokeWidth={1.75}
        />
        <span className="flex-1">Terminal</span>
        <span className="text-small text-muted-foreground">
          {fmtShortcut(MOD_KEY, "T")}
        </span>
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onNewBlock()}>
        <HugeiconsIcon
          icon={ComputerTerminal02Icon}
          size={14}
          strokeWidth={1.75}
        />
        <span className="flex-1">Blocks</span>
        <span className="text-small text-muted-foreground">
          {fmtShortcut(MOD_KEY, SHIFT_KEY, "T")}
        </span>
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onNewPrivate()}>
        <HugeiconsIcon icon={IncognitoIcon} size={14} strokeWidth={1.75} />
        <span className="flex-1">Privacy</span>
        <span className="text-small text-muted-foreground">
          {fmtShortcut(MOD_KEY, "R")}
        </span>
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onNewEditor()}>
        <HugeiconsIcon icon={PencilEdit02Icon} size={14} strokeWidth={1.75} />
        <span className="flex-1">Editor</span>
        <span className="text-small text-muted-foreground">
          {fmtShortcut(MOD_KEY, "E")}
        </span>
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onNewPreview()}>
        <HugeiconsIcon icon={Globe02Icon} size={14} strokeWidth={1.75} />
        <span className="flex-1">Preview</span>
        <span className="text-small text-muted-foreground">
          {fmtShortcut(MOD_KEY, "P")}
        </span>
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => onNewGitGraph()}>
        <HugeiconsIcon icon={GitBranchIcon} size={14} strokeWidth={1.75} />
        <span className="flex-1">Git Graph</span>
      </DropdownMenuItem>
    </>
  );
}

// Only a desktop shell that is saved can come back after a restart: a private
// tab is never saved, a mirrored one is the desktop's, and the phone holds none.
function launchable(tab: Tab): tab is TerminalTab {
  return (
    tab.kind === "terminal" && !tab.private && !tab.remote && !isPhoneBuild()
  );
}

function unsavedMarker(tab: Tab) {
  if (tab.kind !== "editor" || !tab.dirty) return null;
  return (
    <>
      <span
        aria-hidden
        className="size-1.5 shrink-0 rounded-full bg-foreground/70"
      />
      <span className="sr-only">Unsaved changes</span>
    </>
  );
}

/**
 * A fade alone can land on a tab's empty end and show nothing, so an arrow
 * says "more tabs this way" and scrolls there. Keyboard users move with the
 * arrow keys inside the strip, so it takes no tab stop.
 */
function MoreTabsButton({
  side,
  onClick,
}: {
  side: "before" | "after";
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      tabIndex={-1}
      data-more-tabs={side}
      aria-label={side === "before" ? "Earlier tabs" : "More tabs"}
      title={side === "before" ? "Earlier tabs" : "More tabs"}
      onClick={onClick}
      className={cn(
        "absolute inset-y-0 z-[2] flex items-center justify-center text-muted-foreground hover:text-foreground",
        side === "before" ? "left-0" : "right-0",
      )}
      style={{ width: ARROW }}
    >
      <HugeiconsIcon
        icon={side === "before" ? ArrowLeft01Icon : ArrowRight01Icon}
        size={12}
        strokeWidth={2.25}
      />
    </button>
  );
}

function DropIndicator() {
  return (
    <span
      aria-hidden
      data-drop-indicator
      className="my-0.5 w-0.5 shrink-0 self-stretch bg-primary"
    />
  );
}

export function TabIcon({ tab }: { tab: Tab }) {
  const iconMode = useIconMode();
  if (tab.kind === "editor" || tab.kind === "markdown") {
    const url =
      tab.kind === "editor" && tab.overrideLanguage
        ? fileIconUrl(`dummy.${tab.overrideLanguage}`, iconMode)
        : fileIconUrl(tab.title, iconMode);
    return url ? (
      <img
        src={url}
        alt=""
        className="size-3.5 shrink-0 object-contain"
        onError={(e) => {
          const img = e.currentTarget;
          if (img.dataset.fallback) return;
          img.dataset.fallback = "1";
          img.src = fileIconUrl("dummy.txt", iconMode);
        }}
      />
    ) : null;
  }
  if (tab.kind === "preview") {
    return (
      <HugeiconsIcon
        icon={Globe02Icon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "ai-diff") {
    return (
      <HugeiconsIcon
        icon={GitCompareIcon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "terminal" && tab.private) {
    return (
      <HugeiconsIcon
        icon={IncognitoIcon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "git-diff" || tab.kind === "git-commit-file") {
    return (
      <HugeiconsIcon
        icon={GitCompareIcon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "git-history") {
    return (
      <HugeiconsIcon
        icon={Clock01Icon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "home") {
    return (
      <HugeiconsIcon
        icon={Home01Icon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "graph" || tab.kind === "kanban") {
    return (
      <HugeiconsIcon
        icon={tab.kind === "graph" ? HierarchyCircle01Icon : KanbanIcon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  if (tab.kind === "terminal" && tab.remote) {
    return (
      <HugeiconsIcon
        icon={ComputerDesk01Icon}
        size={14}
        strokeWidth={2}
        className="shrink-0"
      />
    );
  }
  return (
    <HugeiconsIcon
      icon={ComputerTerminal02Icon}
      size={14}
      strokeWidth={2}
      className="shrink-0"
    />
  );
}

function TabRenameInput({
  initial,
  onCommit,
  onCancel,
}: {
  initial: string;
  onCommit: (value: string) => void;
  onCancel: () => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  // Guards against a trailing blur re-resolving an edit that Enter/Escape
  // already finished (Escape must never commit).
  const done = useRef(false);

  useEffect(() => {
    // Focus on the next frame so it runs after the context menu restores focus
    // to its trigger when closing; a synchronous focus would be stolen.
    const raf = requestAnimationFrame(() => {
      ref.current?.focus();
      ref.current?.select();
    });
    return () => cancelAnimationFrame(raf);
  }, []);

  const finish = (fn: () => void) => {
    if (done.current) return;
    done.current = true;
    fn();
  };

  // explicit = the user pressed Enter, which pins even the unchanged label. A
  // plain blur with no change must not freeze the cwd-derived default into a
  // custom title.
  const commit = (value: string, explicit: boolean) => {
    if (!explicit && value.trim() === initial.trim()) finish(onCancel);
    else finish(() => onCommit(value));
  };

  return (
    <input
      ref={ref}
      defaultValue={initial}
      aria-label="Rename tab"
      className={cn(
        "w-28 min-w-0 rounded-sm bg-background px-1 text-label text-foreground",
        "outline-none ring-1 ring-border focus:ring-ring",
      )}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Enter") commit(e.currentTarget.value, true);
        else if (e.key === "Escape") finish(onCancel);
      }}
      onBlur={(e) => {
        // Switching windows/apps blurs the input; keep the edit open instead
        // of resolving it on the way out.
        if (!document.hasFocus()) return;
        commit(e.currentTarget.value, false);
      }}
    />
  );
}
