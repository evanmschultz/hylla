import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import { leafIds } from "@/modules/terminal/lib/panes";
import { Add01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useSyncExternalStore } from "react";

export type TerminalsPanelProps = {
  /** Every tab; the panel lists the terminals among them, in tab order. */
  tabs: readonly Tab[];
  activeId: number;
  onPick: (tabId: number) => void;
  onNew: () => void;
  /**
   * The shell a pane runs, or null before one starts, and a way to hear that
   * any pane's shell changed. Handed in, so the panel list stays free of the
   * terminal engine.
   */
  shells: {
    of: (leafId: number) => number | null;
    subscribe: (changed: () => void) => () => void;
  };
};

/**
 * The names a paired phone lists `tab` under: one per running shell, since the
 * phone lists shells and a split tab holds several. Empty before a shell runs.
 */
export function phoneNames(
  tab: TerminalTab,
  ptyOf: (leafId: number) => number | null,
): string[] {
  return leafIds(tab.paneTree).flatMap((leaf) => {
    const pty = ptyOf(leaf);
    return pty === null ? [] : [`desktop ${pty}`];
  });
}

/**
 * The computer's running terminals as one list in the sidebar. Each row
 * carries the name its tab has here and the name the phone lists it under, so
 * a terminal seen on the phone can be found on the computer.
 */
export function TerminalsPanel({
  tabs,
  activeId,
  onPick,
  onNew,
  shells,
}: TerminalsPanelProps) {
  const terminals = tabs.filter((t): t is TerminalTab => t.kind === "terminal");
  // A shell gets its number after its tab is drawn, so the names are read
  // again whenever any pane is bound. A string, so an unchanged read is equal.
  const names = useSyncExternalStore(shells.subscribe, () =>
    terminals.map((t) => phoneNames(t, shells.of).join(", ")).join("\n"),
  ).split("\n");

  return (
    <section
      aria-labelledby="sidebar-terminals-title"
      data-testid="sidebar-terminals"
      className="flex h-full min-h-0 flex-col"
    >
      <div className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 pr-1 pl-3">
        <h2 id="sidebar-terminals-title" className="text-sm font-semibold">
          Terminals
        </h2>
        <Button
          variant="ghost"
          size="sm"
          className="gap-1.5"
          aria-label="New terminal"
          onClick={onNew}
        >
          <HugeiconsIcon icon={Add01Icon} size={14} strokeWidth={1.75} />
          New
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {terminals.length === 0 ? (
          <p className="px-3 py-2 text-sm text-muted-foreground">None yet.</p>
        ) : (
          <ul>
            {terminals.map((t, i) => (
              <li key={t.id}>
                <button
                  type="button"
                  onClick={() => onPick(t.id)}
                  aria-current={t.id === activeId ? "page" : undefined}
                  className={cn(
                    "flex min-h-9 w-full flex-wrap items-baseline gap-x-2 px-3 py-1.5 text-left text-sm outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
                    t.id === activeId
                      ? "bg-foreground/[0.07] font-medium text-foreground"
                      : "text-foreground/90 hover:bg-foreground/[0.045]",
                  )}
                >
                  <span className="min-w-0 break-words">{labelFor(t)}</span>
                  {names[i] ? (
                    <span className="text-xs font-normal text-muted-foreground">
                      {names[i]}
                    </span>
                  ) : null}
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="px-3 pt-2 pb-1 text-xs text-muted-foreground">
          The grey name is what your phone calls it.
        </p>
      </div>
    </section>
  );
}
