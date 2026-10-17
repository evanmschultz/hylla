import { CountBubble } from "@/components/ui/count-bubble";
import { linkStatus, onLinkStatus } from "@/lib/remote/linkStatus";
import { cn } from "@/lib/utils";
import { givenTitle, sessionName } from "@/modules/tabs/lib/sessionName";
import { mirrorsShell } from "@/modules/tabs/lib/shellTabs";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab, TerminalTab } from "@/modules/tabs/lib/useTabs";
import { runsOn } from "@/modules/terminal/lib/desktopName";
import { useSyncExternalStore } from "react";
import type { DesktopSessionInfo } from "./lib/desktopSession";
import { SessionWord } from "./SessionWord";

/**
 * One running terminal, as the phone lists it. Every terminal runs on the
 * paired computer; the phone only shows it, so there is one row per terminal
 * whether or not a tab here is showing it yet.
 */
export type TerminalRow = {
  key: string;
  name: string;
  /** The computer's number for it. */
  sessionId: number;
  /** The tab showing it on this phone, or null where none does yet. */
  tabId: number | null;
  /** What to open where no tab shows it: the computer's own listing of it. */
  session: DesktopSessionInfo | null;
  /**
   * The folder its shell is in, where this phone knows it. The tab's own title
   * is that folder, so the row carries it too and the two are matched by eye.
   */
  folder: string | null;
  /**
   * A desktop tab whose shell ended with nobody closing it (DL-661): listed
   * as the desktop shows it, under its name there, and said to have ended.
   */
  ended: boolean;
};

/**
 * Every terminal once, in the computer's own order. A tab and the listed
 * terminal it shows are one row. A listed terminal no tab shows is a row that
 * opens it. A tab whose terminal the computer no longer lists is no row: that
 * terminal was closed, and a closed terminal is on no list (DL-660 item 2).
 * Its number listed for another shell is that shell's row. A tab whose shell
 * never started is no row: no terminal stands behind it.
 */
export function terminalRows(
  terminals: readonly Tab[],
  /** The computer's listing; null while none has been read, so tabs stand. */
  sessions: readonly DesktopSessionInfo[] | null,
  ptyOf: (leafId: number) => number | null,
  /**
   * The computer removed this device: no terminal runs for it any more, so a
   * row is what it now is, the last screen the phone kept of one.
   */
  removed = false,
  /**
   * A terminal's name by its number, as the terminal service names it. Handed
   * in by a caller that re-renders when the names arrive.
   */
  nameOf: (sessionId: number) => string = sessionName,
): TerminalRow[] {
  const named = (name: string): string =>
    removed ? `Last screen of ${name}` : name;
  const rows: TerminalRow[] = [];
  const shown = new Set<DesktopSessionInfo>();
  for (const t of terminals) {
    if (t.kind !== "terminal") continue;
    if (t.remote !== undefined) {
      const sessionId = t.remote.sessionId;
      // A kept tab has no shell, so it is matched by its number alone, which
      // is never handed out again.
      const listed = sessions?.find(
        (s) =>
          !shown.has(s) &&
          (s.kept !== undefined
            ? s.id === sessionId
            : mirrorsShell(t, { sessionId: s.id, shellPid: s.shell_pid })),
      );
      if (listed) shown.add(listed);
      else if (sessions !== null) continue;
      rows.push({
        key: `tab-${t.id}`,
        name: named(
          listed?.kept?.name ??
            givenTitle(t.customTitle, sessionId) ??
            nameOf(sessionId),
        ),
        sessionId,
        tabId: t.id,
        session: null,
        folder: null,
        ended: listed?.kept !== undefined,
      });
      continue;
    }
    const pty = ptyOf(t.activeLeafId);
    // No shell behind it, so no terminal: a row here would name one that the
    // computer never ran. It is listed once its shell has a number.
    if (pty === null) continue;
    rows.push({
      key: `tab-${t.id}`,
      name: named(ownName(t, pty, nameOf)),
      sessionId: pty,
      tabId: t.id,
      session: null,
      folder: t.customTitle || !t.cwd ? null : labelFor(t),
      ended: false,
    });
  }
  for (const s of sessions ?? []) {
    if (shown.has(s)) continue;
    rows.push({
      key: `session-${s.id}-${s.shell_pid}`,
      name: named(s.kept?.name ?? nameOf(s.id)),
      sessionId: s.id,
      tabId: null,
      session: s,
      folder: null,
      ended: s.kept !== undefined,
    });
  }
  // Stable, so two rows carrying one number keep the order they were found in.
  return rows.sort((a, b) => a.sessionId - b.sessionId);
}

/** A terminal this phone started: the reader's name for it, else its number. */
function ownName(
  tab: TerminalTab,
  pty: number,
  nameOf: (sessionId: number) => string,
): string {
  return tab.customTitle || nameOf(pty);
}

type Props = {
  rows: readonly TerminalRow[];
  activeId: number;
  /** The computer's own name, or null where it has not said. */
  computer: string | null;
  onPick: (tabId: number) => void;
  onOpen: (session: DesktopSessionInfo) => void;
  /** What is new in each terminal, by the tab showing it. */
  counts?: ReadonlyMap<number, number>;
};

const NO_COUNTS: ReadonlyMap<number, number> = new Map();

/**
 * The rows of the phone's terminal list. Each says which terminal it is, the
 * computer it runs on, whether it is the one on screen, who is in it, and
 * how much is new in it.
 */
export function PhoneDrawerSection({
  rows,
  activeId,
  computer,
  onPick,
  onOpen,
  counts = NO_COUNTS,
}: Props) {
  const live = useSyncExternalStore(
    onLinkStatus,
    () => linkStatus() === "live",
  );
  return (
    <ul data-testid="terminal-rows">
      {rows.map((row) => {
        const onScreen = row.tabId !== null && row.tabId === activeId;
        const count = row.tabId === null ? 0 : (counts.get(row.tabId) ?? 0);
        return (
          <li key={row.key} className="relative">
            <button
              type="button"
              onClick={() => {
                if (row.tabId !== null) onPick(row.tabId);
                else if (row.session !== null) onOpen(row.session);
              }}
              aria-current={onScreen ? "page" : undefined}
              className={cn(
                // 44 pt at the least: the smallest target a finger hits
                // reliably. It grows with its lines at a big text size.
                "flex min-h-11 w-full flex-col items-start gap-0.5 px-4 py-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
                onScreen ? "bg-foreground/[0.07]" : "",
                // Room for the count at the row's end, so no word runs under it.
                count > 0 ? "pr-12" : "",
              )}
            >
              <span
                className={cn(
                  "min-w-0 break-words text-body",
                  onScreen ? "text-foreground" : "text-foreground/90",
                  // Bold only while its count asks for attention (DL-598).
                  count > 0 && "font-bold",
                )}
              >
                {row.name}
                {count > 0 ? (
                  <span className="sr-only">, {count} new</span>
                ) : null}
              </span>
              <span className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5 text-small text-muted-foreground">
                <span className="min-w-0 break-words">{runsOn(computer)}</span>
                {row.folder !== null ? (
                  <span className="min-w-0 break-words">in {row.folder}</span>
                ) : null}
                {/* Away from the link the pane shows its last screen and says
                    "Not live"; the row says the same, never "On screen". */}
                {onScreen ? (
                  live ? (
                    <span data-testid="on-screen" className="text-foreground">
                      On screen
                    </span>
                  ) : (
                    <span data-testid="shown-not-live">Not live</span>
                  )
                ) : null}
                {/* No shell runs in it, so nobody is in it either. */}
                {row.ended ? (
                  <span data-testid="shell-ended-mark">Shell ended</span>
                ) : (
                  <SessionWord pty={row.sessionId} computer={computer} />
                )}
              </span>
            </button>
            <CountBubble
              count={count}
              className="absolute top-1/2 right-4 -translate-y-1/2"
            />
          </li>
        );
      })}
    </ul>
  );
}
