import { Button } from "@/components/ui/button";
import { CountBubble } from "@/components/ui/count-bubble";
import { WindowControls } from "@/components/WindowControls";
import { BackArrow } from "@/devOptions/UiOptionParts";
import {
  useSampleNotices,
  useScreenTitle,
  useUiOptions,
} from "@/devOptions/uiOptions";
import { IS_MAC, USE_CUSTOM_WINDOW_CONTROLS } from "@/lib/platform";
import { NotificationBell } from "@/modules/agents";
import type { Tab } from "@/modules/tabs";
import { TabBar } from "@/modules/tabs";
import {
  CommandIcon,
  HierarchyCircle01Icon,
  Settings01Icon,
  SidebarLeftIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ReactNode,
  type RefObject,
  useEffect,
  useRef,
  useState,
} from "react";
import { HeaderMore } from "./HeaderMore";
import { PhoneHeader } from "./PhoneHeader";
import {
  SearchInline,
  type SearchInlineHandle,
  type SearchTarget,
} from "./SearchInline";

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
  /** Promote a preview (transient) tab to persistent. */
  onPin: (id: number) => void;
  /** Set a terminal tab's custom label; empty string resets to default. */
  onRename: (id: number, title: string) => void;
  /** Set or clear the command a terminal tab runs after a restart. */
  onSetLaunch?: (id: number, command: string | undefined) => void;
  /** Move a dragged tab to a new position (insertion gap index). */
  onReorder: (fromId: number, toGapIndex: number) => void;
  onOverrideLanguage?: (id: number, lang: string | null) => void;
  onToggleSidebar: () => void;
  onOpenCommandPalette: () => void;
  /** The graph's one always-visible route: the sidebar rail disappears with a
   * collapsed sidebar, and a palette entry is not an affordance anyone can see. */
  onOpenGraph: () => void;
  onActivateAgent: (tabId: number, leafId: number) => void;
  onActivateLocalAgent: () => void;
  onOpenSettings: () => void;
  /** Opens the spaces list, as its key does. */
  onOpenSpaces: () => void;
  spaceSwitcher: (slot: SpaceSwitcherSlot) => ReactNode;
  searchTarget: SearchTarget;
  searchRef: RefObject<SearchInlineHandle | null>;
  /** Phone layout: 44 pt targets, a tab switcher sheet, no space switcher. */
  touch?: boolean;
};

const COMPACT_WIDTH = 720;

/**
 * How much of the header fits, from the CSS px its controls have (a small
 * window, a big zoom, or both). Whatever does not fit moves into the More
 * menu; nothing is clipped out of reach.
 *
 * - `full`: every control in the row.
 * - `tight`: the command palette and search move into More.
 * - `minimal`: spaces, tabs and New tab move too. What stays is what the
 *   smallest window at 200% still fits: sidebar, graph, More, notifications
 *   and Settings.
 */
export type HeaderRoom = "full" | "tight" | "minimal";
export const TIGHT_WIDTH = 420;
export const MINIMAL_WIDTH = 340;

/**
 * Below this the space's name gives way to its avatar: the name never
 * shrinks, so it must leave the tab strip room to show a tab.
 */
export const SPACE_NAME_WIDTH = 560;

/**
 * Below this New tab moves into More, so the tab strip keeps room for a whole
 * tab with a readable label. It sits inside the `tight` tier, where More is.
 */
export const NEW_TAB_WIDTH = 400;

export function headerRoom(width: number): HeaderRoom {
  if (width < MINIMAL_WIDTH) return "minimal";
  if (width < TIGHT_WIDTH) return "tight";
  return "full";
}

/** Where the header hands the spaces list its button, or none. */
export type SpaceSwitcherSlot = {
  triggerHidden: boolean;
  returnFocus?: () => void;
  /** Too little room for the space's name: its avatar instead. */
  compact?: boolean;
};

/** Two headers, never one row bending: a phone is not a narrow desktop. */
export function Header(props: Props) {
  // THROWAWAY (dev options build): the phone has no top bar; E picks the desktop's.
  const opt = useUiOptions();
  if (opt !== null && props.touch) return null;
  if (opt !== null && opt.E === 2) {
    return (
      <DesktopTitleStrip
        onToggleSidebar={props.onToggleSidebar}
        onOpenSettings={props.onOpenSettings}
      />
    );
  }
  return props.touch ? (
    <PhoneHeader
      tabs={props.tabs}
      activeId={props.activeId}
      onSelect={props.onSelect}
      onNew={props.onNew}
      onClose={props.onClose}
      onOpenCommandPalette={props.onOpenCommandPalette}
      onActivateAgent={props.onActivateAgent}
      onActivateLocalAgent={props.onActivateLocalAgent}
      onOpenSettings={props.onOpenSettings}
      searchTarget={props.searchTarget}
      searchRef={props.searchRef}
    />
  ) : (
    <DesktopHeader {...props} />
  );
}

function DesktopHeader({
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
  onToggleSidebar,
  onOpenCommandPalette,
  onOpenGraph,
  onActivateAgent,
  onActivateLocalAgent,
  onOpenSettings,
  onOpenSpaces,
  spaceSwitcher,
  searchTarget,
  searchRef,
}: Props) {
  const rootRef = useRef<HTMLDivElement>(null);
  const controlsRef = useRef<HTMLDivElement>(null);
  const moreRef = useRef<HTMLButtonElement>(null);
  const [compact, setCompact] = useState(false);
  const [room, setRoom] = useState<HeaderRoom>("full");
  const [spaceCompact, setSpaceCompact] = useState(false);
  const [newTabInMore, setNewTabInMore] = useState(false);
  const [searching, setSearching] = useState(false);

  useEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      // The content box: the macOS window-button gap is padding and changes
      // with the zoom, so it is already out of this.
      const w = entries[0]?.contentRect.width ?? 0;
      setCompact(w < COMPACT_WIDTH);
      const controls = controlsRef.current?.getBoundingClientRect().width ?? 0;
      setRoom(headerRoom(w - controls));
      setSpaceCompact(w - controls < SPACE_NAME_WIDTH);
      setNewTabInMore(w - controls < NEW_TAB_WIDTH);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // THROWAWAY (dev options build): E1 keeps the row but drops what moved
  // elsewhere — search (the board has its own), the graph and palette icons,
  // and the bell, whose count rides the sidebar button instead.
  const slim = useUiOptions()?.E === 1;
  const notices = useSampleNotices();
  const sampleCount =
    notices.board + notices.terminals.reduce((a, b) => a + b, 0);
  const tight = room !== "full";
  const minimal = room === "minimal";
  // The open search field takes the whole row until it closes.
  const searchOnly = tight && searching;
  const focusMore = () => moreRef.current?.focus();
  // The smallest window at 200% fits five 28px buttons and no more.
  const leftSize = minimal ? "size-7" : "";

  const settingsButton = (
    <Button
      variant="ghost"
      size="icon"
      className="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
      onClick={onOpenSettings}
      title="Settings"
    >
      <HugeiconsIcon icon={Settings01Icon} size={15} strokeWidth={1.75} />
    </Button>
  );

  return (
    <div
      ref={rootRef}
      data-tauri-drag-region
      data-room={room}
      className={`flex h-10 shrink-0 items-center border-b border-border/60 bg-card select-none ${
        minimal ? "gap-1" : "gap-2"
      } ${IS_MAC ? "mac-window-buttons-gap pr-2" : "pr-0 pl-2"}`}
    >
      {!searchOnly && (
        <>
          <div className="flex shrink-0 items-center gap-0.5">
            <Button
              onClick={onToggleSidebar}
              title="Toggle sidebar"
              variant="ghost"
              size="icon-sm"
              className={`relative shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground ${leftSize}`}
            >
              <HugeiconsIcon
                icon={SidebarLeftIcon}
                size={18}
                strokeWidth={1.75}
              />
              {slim ? (
                <>
                  <CountBubble
                    count={sampleCount}
                    className="absolute -top-1 -right-1.5"
                  />
                  <span className="sr-only">{sampleCount} new</span>
                </>
              ) : null}
            </Button>

            {!tight && !slim && (
              <Button
                size="icon-sm"
                variant="ghost"
                onClick={onOpenCommandPalette}
                title="Command palette"
                className="shrink-0 gap-1.5 rounded-md px-1.5 text-muted-foreground hover:bg-accent hover:text-foreground"
              >
                <HugeiconsIcon
                  icon={CommandIcon}
                  size={14}
                  strokeWidth={1.75}
                />
              </Button>
            )}

            {!slim && (
              <Button
                size="icon-sm"
                variant="ghost"
                onClick={onOpenGraph}
                title="Open the graph"
                aria-label="Open the graph"
                data-testid="open-graph"
                className={`shrink-0 gap-1.5 rounded-md px-1.5 text-muted-foreground hover:bg-accent hover:text-foreground ${leftSize}`}
              >
                <HugeiconsIcon
                  icon={HierarchyCircle01Icon}
                  size={14}
                  strokeWidth={1.75}
                />
              </Button>
            )}

            {!IS_MAC && !slim && (
              <NotificationBell
                onActivate={onActivateAgent}
                onActivateLocal={onActivateLocalAgent}
              />
            )}
          </div>

          {!minimal && (
            <span
              className={`${IS_MAC ? "mr-1" : "mx-1"} h-full w-px shrink-0 bg-border/70`}
            />
          )}

          {/* A last guard only: the room tiers keep this from ever clipping
              a whole control. */}
          <div
            className="flex min-w-0 flex-1 items-center gap-2 overflow-x-clip"
            data-tauri-drag-region
          >
            {!minimal && (
              <>
                {spaceSwitcher({
                  triggerHidden: false,
                  compact: spaceCompact,
                })}
                <TabBar
                  tabs={tabs}
                  activeId={activeId}
                  onSelect={onSelect}
                  onNew={onNew}
                  onNewBlock={onNewBlock}
                  onNewPrivate={onNewPrivate}
                  onNewPreview={onNewPreview}
                  onNewEditor={onNewEditor}
                  onNewGitGraph={onNewGitGraph}
                  onClose={onClose}
                  onPin={onPin}
                  onRename={onRename}
                  onSetLaunch={onSetLaunch}
                  onReorder={onReorder}
                  onOverrideLanguage={onOverrideLanguage}
                  compact={compact}
                  pinNewTab
                  newTab={!newTabInMore}
                />
              </>
            )}
            {/* Where tabs show, their own room drags the window. */}
            {minimal && (
              <div data-tauri-drag-region className="h-full min-w-2 flex-1" />
            )}
          </div>
        </>
      )}

      {!slim && (
        <SearchInline
          ref={searchRef}
          target={searchTarget}
          compact={compact}
          triggerHidden={tight}
          fill={tight}
          onExpandedChange={setSearching}
        />
      )}

      {!searchOnly && (
        <>
          {minimal &&
            spaceSwitcher({ triggerHidden: true, returnFocus: focusMore })}
          {(tight || slim) && (
            <HeaderMore
              triggerRef={moreRef}
              palette
              search={!slim}
              // E1: the graph's icon left the row, so its way in is here.
              onOpenGraph={slim ? onOpenGraph : undefined}
              spaces={minimal}
              newTab={minimal || newTabInMore}
              onOpenCommandPalette={onOpenCommandPalette}
              onSearch={() => searchRef.current?.focus()}
              onOpenSpaces={onOpenSpaces}
              onNew={onNew}
              onNewBlock={onNewBlock}
              onNewPrivate={onNewPrivate}
              onNewPreview={onNewPreview}
              onNewEditor={onNewEditor}
              onNewGitGraph={onNewGitGraph}
            />
          )}
          {IS_MAC && !slim && (
            <NotificationBell
              onActivate={onActivateAgent}
              onActivateLocal={onActivateLocalAgent}
            />
          )}
          {settingsButton}
        </>
      )}

      {USE_CUSTOM_WINDOW_CONTROLS && (
        <div ref={controlsRef} className="flex shrink-0 items-center">
          <span className="ml-1 h-5 w-px shrink-0 bg-border/60" />
          <WindowControls />
        </div>
      )}
    </div>
  );
}

/**
 * THROWAWAY (dev options build), E2: no tab row. The window's own title strip
 * carries the sidebar button (with the notice count), the back arrow and the
 * screen's name; tabs are reached from the sidebar's terminal list.
 */
function DesktopTitleStrip({
  onToggleSidebar,
  onOpenSettings,
}: {
  onToggleSidebar: () => void;
  onOpenSettings: () => void;
}) {
  const title = useScreenTitle();
  const notices = useSampleNotices();
  const count = notices.board + notices.terminals.reduce((a, b) => a + b, 0);
  return (
    <div
      data-tauri-drag-region
      className={`relative flex h-10 shrink-0 items-center gap-1 border-b border-border/60 bg-card select-none ${
        IS_MAC ? "mac-window-buttons-gap pr-2" : "pr-0 pl-2"
      }`}
    >
      <Button
        onClick={onToggleSidebar}
        title="Toggle sidebar"
        variant="ghost"
        size="icon-sm"
        className="relative shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
      >
        <HugeiconsIcon icon={SidebarLeftIcon} size={18} strokeWidth={1.75} />
        <CountBubble count={count} className="absolute -top-1 -right-1.5" />
        <span className="sr-only">{count} new</span>
      </Button>
      <BackArrow className="ml-0 size-8" />
      <span
        data-tauri-drag-region
        className="pointer-events-none absolute inset-x-40 truncate text-center text-sm font-semibold"
      >
        {title}
      </span>
      <div data-tauri-drag-region className="h-full min-w-2 flex-1" />
      <Button
        variant="ghost"
        size="icon"
        className="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        onClick={onOpenSettings}
        title="Settings"
      >
        <HugeiconsIcon icon={Settings01Icon} size={15} strokeWidth={1.75} />
      </Button>
      {USE_CUSTOM_WINDOW_CONTROLS && <WindowControls />}
    </div>
  );
}
