/**
 * Every terminal this computer is running, from the terminal service that
 * holds them (DL-429): the desktop's own, the ones a phone opened, and the
 * ones a restart brought back. Each can be named or closed here; the phone and
 * MCP see the same list.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  markClosedHere,
  unmarkClosedHere,
} from "@/modules/terminal/lib/closedHere";
import {
  folderName,
  refreshTerminalNames,
  renameTerminal,
  resetTerminalModes,
  startTerminalNames,
  type TerminalSession,
  useTerminalNames,
} from "@/modules/terminal/lib/terminalNames";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";

/** A span a reader takes in at a glance: "40s", "5m", "2h 10m", "3d 4h". */
export function span(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86_400)
    return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return `${Math.floor(s / 86_400)}d ${Math.floor((s % 86_400) / 3600)}h`;
}

/** What runs in it and where, in words: "claude in hylla". */
export function runsLine(s: TerminalSession): string {
  if (s.ended !== null) return `Ended (exit ${s.ended})`;
  const where = s.folder === null ? null : `in ${folderName(s.folder)}`;
  return [s.command ?? "Nothing it can name", where]
    .filter((p) => p !== null)
    .join(" ");
}

/** When it started and when it last printed, from `now`. */
export function timesLine(s: TerminalSession, now: number): string {
  const parts: string[] = [];
  if (s.startedMs !== null)
    parts.push(`started ${span(now - s.startedMs)} ago`);
  if (s.outputMs !== null) parts.push(`quiet for ${span(now - s.outputMs)}`);
  return parts.join(" · ");
}

/** Something said about one terminal. */
type About = { id: number; text: string };

function message(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function TerminalSessionsSection() {
  const sessions = useTerminalNames((s) => s.sessions);
  const names = useTerminalNames((s) => s.names);
  const loadError = useTerminalNames((s) => s.error);
  const loaded = useTerminalNames((s) => s.loaded);
  // What a Rename, Reset or Close said, and the terminal it is about: it goes
  // when that terminal does, so nothing stays on screen about a terminal that
  // is no longer there.
  const [actionError, setActionError] = useState<About | null>(null);
  // The terminal the confirm asks about, and its name as the person saw it,
  // kept once the confirm goes, so its title still names it while it fades
  // out.
  const [closing, setClosing] = useState<{
    session: TerminalSession;
    name: string;
  } | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [renaming, setRenaming] = useState<number | null>(null);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<About | null>(null);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    startTerminalNames();
    void refreshTerminalNames();
  }, []);

  // A terminal that closed or whose shell ended takes what was said of it.
  useEffect(() => {
    const live = (about: About | null) =>
      about !== null &&
      sessions.some((s) => s.id === about.id && s.ended === null);
    setSaid((about) => (live(about) ? about : null));
    setActionError((about) => (live(about) ? about : null));
  }, [sessions]);

  const forget = () => {
    setSaid(null);
    setActionError(null);
  };

  // Ages read "started 5m ago"; a list left open keeps them true.
  useEffect(() => {
    const tick = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(tick);
  }, []);

  const nameOf = (s: TerminalSession) => names.get(s.id) ?? `Terminal ${s.id}`;
  // A finger needs 44 pt; a pointer keeps the row compact.
  const size = isPhoneBuild() ? "touch" : "sm";

  const close = async (s: TerminalSession) => {
    setBusy(true);
    forget();
    // Before the call: the computer's list can drop it before the call returns.
    markClosedHere(s.computer, s.id, s.shellPid);
    try {
      // Ended, not let go: the tab showing it hears the exit and closes.
      await invoke("pty_end", { id: s.id });
      await refreshTerminalNames();
    } catch (err) {
      unmarkClosedHere(s.computer, s.id, s.shellPid);
      setActionError({
        id: s.id,
        text: `Could not close “${nameOf(s)}”: ${message(err)}`,
      });
    } finally {
      setBusy(false);
      setConfirming(false);
    }
  };

  const reset = async (s: TerminalSession) => {
    setBusy(true);
    forget();
    try {
      await resetTerminalModes(s.id);
      setSaid({
        id: s.id,
        text: `Reset “${nameOf(s)}”: mouse reporting and the full-screen mode are off, and the cursor shows.`,
      });
    } catch (err) {
      setActionError({
        id: s.id,
        text: `Could not reset “${nameOf(s)}”: ${message(err)}`,
      });
    } finally {
      setBusy(false);
    }
  };

  const saveName = async (s: TerminalSession) => {
    setBusy(true);
    forget();
    try {
      await renameTerminal(s.id, draft);
      setRenaming(null);
    } catch (err) {
      setActionError({
        id: s.id,
        text: `Could not rename “${nameOf(s)}”: ${message(err)}`,
      });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="terminal-sessions">
      <SectionHeader
        level={2}
        title="Terminal sessions"
        description="They keep running when Hylla quits."
      />

      {/* The service's own words can be an OS error chain; they are in the
          log (`refreshTerminalNames`), and the person reads plain words. */}
      {loadError ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>Could not list the terminals</AlertTitle>
          <AlertDescription>
            The terminal service could not be read. Try Refresh.
          </AlertDescription>
        </Alert>
      ) : null}

      {/* A terminal's name may be one long word: this wraps it anywhere
          rather than run off the page. */}

      {actionError ? (
        <Alert variant="destructive" data-tone="error">
          <AlertTitle>That did not work</AlertTitle>
          <AlertDescription className="[overflow-wrap:anywhere]">
            {actionError.text}
          </AlertDescription>
        </Alert>
      ) : null}

      {!loaded ? (
        <p className="text-body text-muted-foreground" role="status">
          Loading…
        </p>
      ) : null}

      <p
        className="text-body [overflow-wrap:anywhere] empty:hidden"
        role="status"
        data-testid="terminal-sessions-said"
      >
        {said?.text}
      </p>

      {loaded && !loadError && sessions.length === 0 ? (
        <p className="text-body text-muted-foreground">
          No terminals are running.
        </p>
      ) : null}

      {sessions.length > 0 ? (
        <ul
          className="flex flex-col gap-2"
          aria-label="Terminal sessions"
          data-testid="terminal-session-list"
        >
          {sessions.map((s) => (
            <li
              key={s.id}
              data-testid="terminal-session-row"
              data-session={s.id}
              className="flex flex-wrap items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
            >
              {renaming === s.id ? (
                <form
                  className="flex min-w-0 flex-1 flex-wrap items-center gap-2"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void saveName(s);
                  }}
                >
                  <Input
                    // Opened by the Rename button just pressed: the box is
                    // where the reader's next keys belong.
                    autoFocus
                    value={draft}
                    onChange={(e) => setDraft(e.target.value)}
                    aria-label={`New name for ${nameOf(s)}`}
                    placeholder="Leave empty to use its folder and program"
                    className="min-w-0 flex-1"
                  />
                  <Button type="submit" size={size} disabled={busy}>
                    Save
                  </Button>
                  <Button
                    type="button"
                    size={size}
                    variant="ghost"
                    onClick={() => {
                      setRenaming(null);
                      forget();
                    }}
                  >
                    Cancel
                  </Button>
                </form>
              ) : (
                <>
                  {/* One line each, cut with an ellipsis: a long name never
                      pushes the buttons out of reach. The whole of it is in
                      the text, so a screen reader reads it all, and on hover. */}
                  <div className="flex min-w-0 flex-1 basis-48 flex-col gap-1">
                    <span
                      className="truncate text-body"
                      title={nameOf(s)}
                      data-testid="terminal-session-name"
                    >
                      {nameOf(s)}
                    </span>
                    <span className="truncate text-small" title={runsLine(s)}>
                      {runsLine(s)}
                    </span>
                    <span className="text-small text-muted-foreground">
                      {timesLine(s, now)}
                    </span>
                  </div>
                  <div className="flex shrink-0 gap-2">
                    <Button
                      variant="outline"
                      size={size}
                      disabled={busy}
                      aria-label={`Rename ${nameOf(s)}`}
                      onClick={() => {
                        setDraft(s.name ?? "");
                        setRenaming(s.id);
                      }}
                    >
                      Rename
                    </Button>
                    <Button
                      variant="outline"
                      size={size}
                      disabled={busy || s.ended !== null}
                      aria-label={`Reset ${nameOf(s)}`}
                      title="Turns off mouse reporting and the full-screen mode a killed program left on"
                      onClick={() => void reset(s)}
                    >
                      Reset
                    </Button>
                    <Button
                      variant="outline"
                      size={size}
                      disabled={busy}
                      aria-label={`Close ${nameOf(s)}`}
                      onClick={() => {
                        setClosing({ session: s, name: nameOf(s) });
                        setConfirming(true);
                      }}
                    >
                      Close
                    </Button>
                  </div>
                </>
              )}
            </li>
          ))}
        </ul>
      ) : null}

      <div>
        <Button
          variant="outline"
          size={size}
          disabled={busy}
          onClick={() => {
            forget();
            void refreshTerminalNames();
          }}
        >
          Refresh
        </Button>
      </div>

      <AlertDialog
        open={confirming}
        onOpenChange={(open) => {
          if (!open) setConfirming(false);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle className="[overflow-wrap:anywhere]">
              Close “{closing?.name}”?
            </AlertDialogTitle>
            <AlertDialogDescription>
              Its shell ends, and so does everything running in it. Unsaved work
              in it is lost. It closes on every device.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Keep it</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => {
                if (closing) void close(closing.session);
              }}
            >
              Close terminal
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
