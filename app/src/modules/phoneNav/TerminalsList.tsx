import { Button } from "@/components/ui/button";
import {
  linkRemoved,
  linkStatus,
  onLinkRemoved,
  onLinkStatus,
} from "@/lib/remote/linkStatus";
// The store alone: the module's index pulls in the terminal, whose import
// binds a Tauri listener.
import { useAttentionByTab } from "@/modules/agents/store/attention";
import { useDesktopSessions } from "@/modules/sidebar/DesktopSessions";
import { desktopSession } from "@/modules/sidebar/lib/desktopSession";
import {
  PhoneDrawerSection,
  terminalRows,
} from "@/modules/sidebar/PhoneDrawerSection";
import type { HyllaSidebarPanel } from "@/modules/sidebar/panels";
import { sessionName } from "@/modules/tabs/lib/sessionName";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import {
  computerWord,
  runsOn,
  useDesktopName,
} from "@/modules/terminal/lib/desktopName";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import {
  refreshTerminalNames,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import Add01Icon from "@hugeicons/core-free-icons/Add01Icon";
import ComputerTerminal02Icon from "@hugeicons/core-free-icons/ComputerTerminal02Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useSyncExternalStore } from "react";
import { TERMINALS_VIEW } from "./usePhoneDrawer";

export type TerminalsListProps = {
  /** The tabs on this phone that show a terminal, in tab order. */
  terminals: readonly Tab[];
  activeId: number;
  onPick: (id: number) => void;
  /** Starts a terminal on the paired computer. */
  onNew: () => void;
  /** The paired computer, or null where none is paired. */
  desktop: { device: string; onAttach: (target: RemoteTarget) => void } | null;
  /**
   * The shell a pane runs, or null before one starts, and a way to hear that
   * any pane's shell changed. Handed in, so the list stays free of the
   * terminal engine.
   */
  shells: {
    of: (leafId: number) => number | null;
    subscribe: (changed: () => void) => () => void;
  };
};

/**
 * Every running terminal in ONE list. A terminal never runs on the phone: it
 * runs on the paired computer and the phone shows it, so there is no list of
 * "the phone's" terminals beside "the computer's". Each terminal is one row,
 * named by its number there and by the computer it runs on.
 */
export function TerminalsList({
  terminals,
  activeId,
  onPick,
  onNew,
  desktop,
  shells,
}: TerminalsListProps) {
  // Removed: the phone's band says why, once; the list says its effect.
  const { computer, listing, refresh, rows, removed } = useTerminalRows({
    terminals,
    desktop,
    shells,
  });
  const counts = useAttentionByTab();
  const linkDown = useSyncExternalStore(
    onLinkStatus,
    () => linkStatus() === "lost",
  );

  return (
    <section
      aria-labelledby="terminals-title"
      data-testid="terminals-list"
      className="flex h-full min-h-0 flex-col"
    >
      {/* Wraps rather than clips: at a big zoom the button drops under the
          title instead of running off the drawer. */}
      <div className="flex min-h-12 shrink-0 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 pr-1 pl-4">
        <h2 id="terminals-title" className="text-section">
          Terminals
        </h2>
        {/* Removed, no terminal can start: a New that only fails is not offered. */}
        {removed ? null : (
          <Button
            variant="ghost"
            size="touch"
            aria-label="New terminal"
            onClick={onNew}
          >
            <HugeiconsIcon icon={Add01Icon} size={16} strokeWidth={1.75} />
            New
          </Button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto py-1">
        {rows.length > 0 ? (
          <PhoneDrawerSection
            rows={rows}
            activeId={activeId}
            computer={computer}
            counts={counts}
            onPick={onPick}
            onOpen={(s) =>
              desktop?.onAttach({
                ...desktopSession(desktop.device),
                sessionId: s.id,
                shellPid: s.shell_pid,
              })
            }
          />
        ) : removed ||
          (desktop !== null &&
            (listing.kind === "loading" ||
              listing.kind === "waiting")) ? null : (
          <p className="px-4 py-2 text-body text-muted-foreground">
            No terminals yet. New starts one {runsOn(computer)}.
          </p>
        )}
        {desktop === null ? null : removed ? (
          <p
            role="status"
            data-testid="terminals-off"
            className="px-4 py-2 text-body text-muted-foreground"
          >
            Terminals are off.
          </p>
        ) : listing.kind === "loading" ? (
          <p
            role="status"
            className="px-4 py-2 text-body text-muted-foreground"
          >
            Loading...
          </p>
        ) : listing.kind === "waiting" && rows.length === 0 ? (
          // Under rows that show, "will show" is false; the band already says
          // the link is away.
          <p
            role="status"
            className="px-4 py-2 text-body text-muted-foreground"
          >
            The terminals show once {computerWord(false, computer)} connects.
          </p>
        ) : listing.kind === "failed" && !linkDown ? (
          // While the link is down the phone's band says so, once, with its
          // way back; a read that failed for that reason says nothing more.
          <p
            role="alert"
            data-tone="error"
            className="px-4 py-2 text-body text-destructive"
          >
            Could not list the terminals {runsOn(computer)}. Try Refresh.
          </p>
        ) : null}
        {desktop === null || removed ? null : (
          <div className="px-2 pt-1">
            {/* 44 pt: the smallest target a finger hits reliably. */}
            <button
              type="button"
              onClick={refresh}
              className="min-h-(--touch-target) rounded-md px-2 text-label text-muted-foreground hover:text-foreground"
            >
              Refresh
            </button>
          </div>
        )}
      </div>
    </section>
  );
}

/**
 * Every running terminal as rows, for the drawer's list and the picker: the
 * tabs on this phone and the computer's own listing, one row per terminal.
 */
export function useTerminalRows({
  terminals,
  desktop,
  shells,
}: Pick<TerminalsListProps, "terminals" | "desktop" | "shells">) {
  const computer = useDesktopName();
  // A shell gets its number after its tab is drawn, so the rows are made
  // again whenever any pane is bound. A string, so an unchanged read is equal.
  const bound = useSyncExternalStore(shells.subscribe, () =>
    terminals
      .map((t) => (t.kind === "terminal" ? shells.of(t.activeLeafId) : null))
      .join(","),
  );
  const { listing, refresh } = useDesktopSessions(
    desktop !== null,
    `${terminals.length}|${bound}`,
  );
  // The computer removed this device: no listing is coming and no refresh
  // brings one, and each row is only the last screen the phone kept.
  const removed = useSyncExternalStore(onLinkRemoved, linkRemoved);
  // Each row is named as the terminal service names its terminal, the name
  // the desktop's tab shows. That name follows the program running in it, and
  // a telling missed while the link was away is caught by reading the names
  // again with every listing.
  const names = useTerminalNames((s) => s.names);
  useEffect(() => {
    if (listing.kind === "ready") void refreshTerminalNames();
  }, [listing]);
  const rows = terminalRows(
    terminals,
    listing.kind === "ready" ? listing.sessions : null,
    shells.of,
    removed,
    // Read from `names`, so the rows are made again when the names arrive.
    (id) => names.get(id) ?? sessionName(id),
  );
  return { computer, listing, refresh, rows, removed };
}

/**
 * The list as one of the drawer's views, so it sits in the drawer's rail
 * beside the files and source control and opens where they open.
 */
export function terminalsPanel(props: TerminalsListProps): HyllaSidebarPanel {
  return {
    id: TERMINALS_VIEW,
    label: "Terminals",
    icon: ComputerTerminal02Icon,
    group: "primary",
    render: () => <TerminalsList {...props} />,
  };
}
