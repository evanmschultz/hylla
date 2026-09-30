import { cn } from "@/lib/utils";
import {
  ComputerTerminal02Icon,
  HierarchyCircle01Icon,
  KanbanIcon,
  SidebarLeftIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";

/** The phone's main areas, in the order the bar shows them. */
export type PhoneArea = "board" | "terminals" | "graph";

type Props = {
  /** The area the open tab belongs to, or null when it is none of them. */
  current: PhoneArea | null;
  sidebarOpen: boolean;
  onBoard: () => void;
  onTerminals: () => void;
  onGraph: () => void;
  onSidebar: () => void;
};

type Item = {
  id: PhoneArea | "sidebar";
  label: string;
  icon: typeof KanbanIcon;
  run: () => void;
  /** What a tap does here that the label alone does not say. */
  hint?: string;
};

/**
 * The phone's way around, at the bottom where a thumb already is, as every
 * iPhone app puts it. Each main area is one tap and one plain word; nothing is
 * behind a drawer or a menu first. The board leads: it is where the developer
 * and the orchestrator talk.
 *
 * The sidebar sits here too rather than behind an icon-only button in the
 * header: it is where the files and source control live, and it earns the same
 * one tap and the same word under its icon.
 */
export function PhoneTabBar({
  current,
  sidebarOpen,
  onBoard,
  onTerminals,
  onGraph,
  onSidebar,
}: Props) {
  const items: Item[] = [
    { id: "board", label: "Board", icon: KanbanIcon, run: onBoard },
    {
      id: "terminals",
      label: "Terminals",
      icon: ComputerTerminal02Icon,
      run: onTerminals,
      hint:
        current === "terminals"
          ? "Lists every terminal."
          : "Opens the terminal you used last.",
    },
    { id: "graph", label: "Graph", icon: HierarchyCircle01Icon, run: onGraph },
    { id: "sidebar", label: "Sidebar", icon: SidebarLeftIcon, run: onSidebar },
  ];

  return (
    <nav
      aria-label="Main"
      data-testid="phone-tab-bar"
      // The keyboard covers this bar on every iPhone app; here the page
      // shrinks above the keyboard instead, so the bar steps aside rather than
      // take rows from what is being typed into.
      className="flex shrink-0 justify-center border-t border-border/60 bg-card select-none [[data-keyboard=open]_&]:hidden"
    >
      {items.map((item) => {
        const here = item.id === "sidebar" ? sidebarOpen : item.id === current;
        return (
          <button
            key={item.id}
            type="button"
            onClick={item.run}
            // A page for the areas; the sidebar is a panel that opens over it.
            aria-current={item.id !== "sidebar" && here ? "page" : undefined}
            aria-expanded={item.id === "sidebar" ? sidebarOpen : undefined}
            aria-describedby={
              item.hint ? `phone-tab-hint-${item.id}` : undefined
            }
            className={cn(
              // 49 pt is the iPhone tab bar; 44 pt is the smallest target a
              // finger hits reliably, and the label may wrap under a big zoom.
              // Capped so an iPad's bar keeps its items together in the middle,
              // as its own tab bar does, rather than at the far edges.
              "flex min-h-[49px] max-w-32 min-w-11 flex-1 flex-col items-center justify-center gap-0.5 px-0.5 py-1 text-xs leading-tight font-medium outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
              here ? "text-primary" : "text-muted-foreground",
            )}
          >
            <HugeiconsIcon
              icon={item.icon}
              size={22}
              strokeWidth={here ? 2 : 1.75}
              aria-hidden="true"
            />
            <span className="text-center break-words">{item.label}</span>
          </button>
        );
      })}
      {/* Outside the buttons: inside one, a hint joins its name and is read
          twice, once as the name and once as the description. */}
      {items.map((item) =>
        item.hint ? (
          <span
            key={item.id}
            id={`phone-tab-hint-${item.id}`}
            className="sr-only"
          >
            {item.hint}
          </span>
        ) : null,
      )}
    </nav>
  );
}
