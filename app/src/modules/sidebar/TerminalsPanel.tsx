import { Button } from "@/components/ui/button";
import { tauriPhoneLinkClient, usePhoneLink } from "@/lib/remote/phoneLink";
import { cn } from "@/lib/utils";
import { sessionName } from "@/modules/tabs/lib/sessionName";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import { isLeaf, type PaneNode } from "@/modules/terminal/lib/panes";
import Add01Icon from "@hugeicons/core-free-icons/Add01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { useSyncExternalStore } from "react";
import { SessionWord } from "./SessionWord";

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

/** The terminals `tab` runs: one per pane with a running shell. */
export function sessionsOf(
  tab: TerminalTab,
  ptyOf: (leafId: number) => number | null,
): number[] {
  const out: number[] = [];
  const walk = (node: PaneNode): void => {
    if (!isLeaf(node)) {
      for (const child of node.children) walk(child);
      return;
    }
    // A restored tab not yet shown still holds the live shell it came back
    // with. A paired phone already lists that shell, so this list names it too.
    const pty = ptyOf(node.id) ?? node.pty ?? null;
    if (pty !== null) out.push(pty);
  };
  walk(tab.paneTree);
  return out;
}

/**
 * The names a paired phone lists `tab` under: one per running shell, since the
 * phone lists terminals and a split tab holds several. Empty before a shell
 * runs.
 */
export function phoneNames(
  tab: TerminalTab,
  ptyOf: (leafId: number) => number | null,
): string[] {
  return sessionsOf(tab, ptyOf).map(sessionName);
}

/**
 * The computer's running terminals as one list in the sidebar. Each row
 * carries the name its tab has here and the name every paired phone lists it
 * under, so a terminal seen on the phone is found on the computer by the same
 * words. While a phone is on the link a row also says who is in the terminal,
 * as the phone's own list does.
 */
export function TerminalsPanel({
  tabs,
  activeId,
  onPick,
  onNew,
  shells,
}: TerminalsPanelProps) {
  const terminals = tabs.filter((t): t is TerminalTab => t.kind === "terminal");
  // A shell gets its number after its tab is drawn, so the numbers are read
  // again whenever any pane is bound. A string, so an unchanged read is equal.
  const numbers = useSyncExternalStore(shells.subscribe, () =>
    terminals.map((t) => sessionsOf(t, shells.of).join(",")).join("\n"),
  )
    .split("\n")
    .map((line) => (line === "" ? [] : line.split(",").map(Number)));
  const link = usePhoneLink(tauriPhoneLinkClient);
  // Who holds a terminal nobody else can reach is not a question.
  const shared = link.live.length > 0;
  // The name a paired device lists each row under, drawn grey beside the
  // tab's own; null where it is the same words, which are said once.
  const grey = terminals.map((t, i) => {
    const sessions = numbers[i] ?? [];
    if (sessions.length === 0) return null;
    const named = sessions.map(sessionName).join(", ");
    return named === labelFor(t) ? null : named;
  });

  return (
    <section
      aria-labelledby="sidebar-terminals-title"
      data-testid="sidebar-terminals"
      className="flex h-full min-h-0 flex-col"
    >
      <div className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 pr-1 pl-3">
        <h2
          id="sidebar-terminals-title"
          data-panel-title=""
          className="text-panel"
        >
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
          <p className="px-3 py-2 text-body text-muted-foreground">None yet.</p>
        ) : (
          <ul>
            {terminals.map((t, i) => {
              const sessions = numbers[i] ?? [];
              const onScreen = t.id === activeId;
              return (
                <li key={t.id}>
                  <button
                    type="button"
                    onClick={() => onPick(t.id)}
                    aria-current={onScreen ? "page" : undefined}
                    className={cn(
                      "flex min-h-9 w-full flex-col items-start gap-0.5 px-3 py-1.5 text-left text-body outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
                      onScreen
                        ? "bg-foreground/[0.07] text-foreground"
                        : "text-foreground/90 hover:bg-foreground/[0.045]",
                    )}
                  >
                    <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                      <span className="min-w-0 break-words">{labelFor(t)}</span>
                      {grey[i] !== null ? (
                        <span className="text-small font-normal text-muted-foreground">
                          {grey[i]}
                        </span>
                      ) : null}
                    </span>
                    {onScreen || (shared && sessions.length > 0) ? (
                      <span className="flex min-w-0 flex-wrap items-center gap-x-3 text-small font-normal text-muted-foreground">
                        {onScreen ? (
                          <span className="text-foreground">On screen</span>
                        ) : null}
                        {shared
                          ? sessions.map((pty) => (
                              <SessionWord
                                key={pty}
                                pty={pty}
                                computer={null}
                              />
                            ))
                          : null}
                      </span>
                    ) : null}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
        {/* Only beside a grey name: with none on screen it explains nothing. */}
        {grey.some((g) => g !== null) ? (
          <p className="px-3 pt-2 pb-1 text-small text-muted-foreground">
            The grey name is what a paired device calls it.
          </p>
        ) : null}
      </div>
    </section>
  );
}
