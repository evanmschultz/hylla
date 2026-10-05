import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { NotificationBell } from "@/modules/agents";
import { labelFor, type Tab } from "@/modules/tabs";
import {
  Add01Icon,
  CommandIcon,
  InformationCircleIcon,
  Menu01Icon,
  MoreHorizontalIcon,
  Settings01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  type ComponentProps,
  type ReactNode,
  type RefObject,
  useRef,
  useState,
} from "react";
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
  onOpenCommandPalette: () => void;
  onActivateAgent: (tabId: number, leafId: number) => void;
  onActivateLocalAgent: () => void;
  onOpenSettings: () => void;
  searchTarget: SearchTarget;
  searchRef: RefObject<SearchInlineHandle | null>;
  /** What the desktop is doing, shown from More's Status. */
  status?: ReactNode;
};

type Entry = { label: string; icon: typeof Add01Icon; run: () => void };

/**
 * The phone's header. A desktop row of eight icon buttons plus a tab strip
 * reads as noise at 393 pt and leaves no room for the one thing that tells you
 * where you are, so the row carries the name of the open tab and three
 * targets, and everything else moves one tap away into a labelled sheet:
 * words, one per line, rather than icons a reader has to decode.
 *
 * The way between the main areas and to the sidebar is the tab bar at the
 * bottom, so nothing here duplicates it.
 */
export function PhoneHeader({
  tabs,
  activeId,
  onSelect,
  onNew,
  onClose,
  onOpenCommandPalette,
  onActivateAgent,
  onActivateLocalAgent,
  onOpenSettings,
  searchTarget,
  searchRef,
  status,
}: Props) {
  const [more, setMore] = useState(false);
  const [showingStatus, setShowingStatus] = useState(false);
  const moreButton = useRef<HTMLButtonElement>(null);
  /** What a More entry opens once More has closed. */
  const then = useRef<(() => void) | null>(null);
  // An open search takes the tab name's room: a fixed-width field overran the
  // row at a big zoom, and a wider one shows more of what is being typed.
  const [searching, setSearching] = useState(false);
  const active = tabs.find((t) => t.id === activeId);

  const entries: Entry[] = [
    { label: "New tab", icon: Add01Icon, run: onNew },
    { label: "Commands", icon: CommandIcon, run: onOpenCommandPalette },
    ...(status === undefined
      ? []
      : [
          {
            label: "Status",
            icon: InformationCircleIcon,
            run: () => {
              then.current = () => setShowingStatus(true);
            },
          },
        ]),
    { label: "Settings", icon: Settings01Icon, run: onOpenSettings },
  ];

  return (
    // Wraps rather than squeezes: under a big zoom the buttons drop to a row
    // of their own, so the name of the open tab keeps room to be read whole.
    <div
      data-phone-header
      className="flex min-h-11 shrink-0 flex-wrap items-center justify-end gap-0.5 border-b border-border/60 bg-card px-0.5 select-none"
    >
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
            className={`${searching ? "hidden" : "flex"} h-11 min-w-0 flex-[1_1_8rem] items-center gap-1.5 rounded-md px-2 text-left text-sm font-medium`}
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
        touch
      />

      <Button
        ref={moreButton}
        variant="ghost"
        size="icon-touch"
        className="rounded-md text-muted-foreground"
        onClick={() => setMore(true)}
        aria-label="More"
        title="More"
      >
        <HugeiconsIcon icon={MoreHorizontalIcon} size={20} strokeWidth={1.75} />
      </Button>

      <TitledSheet
        title="More"
        open={more}
        onOpenChange={setMore}
        onCloseAutoFocus={(e) => {
          // A sheet opened from here takes focus once this one has handed
          // it back, or the hand-back would pull it out of the new sheet.
          const run = then.current;
          then.current = null;
          if (run === null) return;
          e.preventDefault();
          run();
        }}
      >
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
      </TitledSheet>

      {status === undefined ? null : (
        <TitledSheet
          title="Status"
          open={showingStatus}
          onOpenChange={setShowingStatus}
          onCloseAutoFocus={(e) => {
            // Back to More, where Status was asked for.
            e.preventDefault();
            moreButton.current?.focus();
          }}
        >
          <div className="px-2 pb-2">{status}</div>
        </TitledSheet>
      )}
    </div>
  );
}

/** A sheet from the bottom with its name on a row of its own. */
function TitledSheet({
  title,
  open,
  onOpenChange,
  onCloseAutoFocus,
  children,
}: {
  title: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCloseAutoFocus: ComponentProps<typeof SheetContent>["onCloseAutoFocus"];
  children: ReactNode;
}) {
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="bottom"
        showCloseButton={false}
        aria-describedby={undefined}
        className="gap-0"
        onCloseAutoFocus={onCloseAutoFocus}
      >
        <SheetTitle className="flex h-12 shrink-0 items-center border-b border-border/60 px-4 text-sm">
          {title}
        </SheetTitle>
        {children}
      </SheetContent>
    </Sheet>
  );
}
