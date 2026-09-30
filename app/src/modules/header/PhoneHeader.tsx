import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { NotificationBell } from "@/modules/agents";
import { type Tab, labelFor } from "@/modules/tabs";
import {
  Add01Icon,
  CommandIcon,
  HierarchyCircle01Icon,
  Menu01Icon,
  MoreHorizontalIcon,
  Settings01Icon,
  SidebarLeftIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { type RefObject, useState } from "react";
import {
  SearchInline,
  type SearchInlineHandle,
  type SearchTarget,
} from "./SearchInline";
import { TabSheet } from "./TabSheet";

type Props = {
  tabs: Tab[];
  activeId: number;
  onSelect: (id: number) => void;
  onNew: () => void;
  onClose: (id: number) => void;
  onToggleSidebar: () => void;
  onOpenCommandPalette: () => void;
  onOpenGraph: () => void;
  onActivateAgent: (tabId: number, leafId: number) => void;
  onActivateLocalAgent: () => void;
  onOpenSettings: () => void;
  searchTarget: SearchTarget;
  searchRef: RefObject<SearchInlineHandle | null>;
};

type Entry = { label: string; icon: typeof Add01Icon; run: () => void };

/**
 * The phone's header. A desktop row of eight icon buttons plus a tab strip
 * reads as noise at 393 pt and leaves no room for the one thing that tells you
 * where you are, so the row carries four targets and the name of the open tab,
 * and everything else moves one tap away into a labelled sheet: words, one per
 * line, rather than icons a reader has to decode.
 */
export function PhoneHeader({
  tabs,
  activeId,
  onSelect,
  onNew,
  onClose,
  onToggleSidebar,
  onOpenCommandPalette,
  onOpenGraph,
  onActivateAgent,
  onActivateLocalAgent,
  onOpenSettings,
  searchTarget,
  searchRef,
}: Props) {
  const [more, setMore] = useState(false);
  // An open search takes the tab name's room: a fixed-width field overran the
  // row at a big zoom, and a wider one shows more of what is being typed.
  const [searching, setSearching] = useState(false);
  const active = tabs.find((t) => t.id === activeId);

  const entries: Entry[] = [
    { label: "New tab", icon: Add01Icon, run: onNew },
    { label: "Commands", icon: CommandIcon, run: onOpenCommandPalette },
    // Same words as the desktop button and the command: the drawer rail's
    // "Graph" switches a panel, so this action cannot share that name.
    { label: "Open the graph", icon: HierarchyCircle01Icon, run: onOpenGraph },
    { label: "Settings", icon: Settings01Icon, run: onOpenSettings },
  ];

  return (
    <div className="flex h-11 shrink-0 items-center gap-0.5 border-b border-border/60 bg-card px-0.5 select-none">
      <Button
        variant="ghost"
        size="icon"
        className="size-11 shrink-0 rounded-md text-muted-foreground"
        onClick={onToggleSidebar}
        aria-label="Menu"
        title="Menu"
      >
        <HugeiconsIcon icon={SidebarLeftIcon} size={20} strokeWidth={1.75} />
      </Button>

      <TabSheet
        tabs={tabs}
        activeId={activeId}
        onSelect={onSelect}
        onClose={onClose}
        onNew={onNew}
        trigger={(open) => (
          <button
            type="button"
            onClick={open}
            aria-label={`Tabs (${tabs.length})`}
            className={`${searching ? "hidden" : "flex"} h-11 min-w-0 flex-1 items-center gap-1.5 rounded-md px-2 text-left text-sm font-medium`}
          >
            <span className="truncate">
              {active ? labelFor(active) : "No tab"}
            </span>
            <HugeiconsIcon
              icon={Menu01Icon}
              size={14}
              strokeWidth={2}
              className="shrink-0 text-muted-foreground"
            />
          </button>
        )}
      />

      <SearchInline
        ref={searchRef}
        target={searchTarget}
        compact
        touch
        fill
        onExpandedChange={setSearching}
      />

      <NotificationBell
        onActivate={onActivateAgent}
        onActivateLocal={onActivateLocalAgent}
      />

      <Button
        variant="ghost"
        size="icon"
        className="size-11 shrink-0 rounded-md text-muted-foreground"
        onClick={() => setMore(true)}
        aria-label="More"
        title="More"
      >
        <HugeiconsIcon icon={MoreHorizontalIcon} size={20} strokeWidth={1.75} />
      </Button>

      <Sheet open={more} onOpenChange={setMore}>
        <SheetContent
          side="bottom"
          showCloseButton={false}
          aria-describedby={undefined}
          className="gap-0 rounded-t-xl pr-[var(--safe-right)] pb-[var(--safe-bottom)] pl-[var(--safe-left)]"
        >
          <SheetTitle className="flex h-12 shrink-0 items-center border-b border-border/60 px-4 text-sm">
            More
          </SheetTitle>
          <ul className="py-1">
            {entries.map((e) => (
              <li key={e.label}>
                <button
                  type="button"
                  onClick={() => {
                    setMore(false);
                    e.run();
                  }}
                  className="flex h-12 w-full items-center gap-3 px-4 text-left text-sm"
                >
                  <HugeiconsIcon icon={e.icon} size={18} strokeWidth={1.75} />
                  {e.label}
                </button>
              </li>
            ))}
          </ul>
        </SheetContent>
      </Sheet>
    </div>
  );
}
