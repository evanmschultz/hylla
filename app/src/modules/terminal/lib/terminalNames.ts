/**
 * What each terminal is called, on the computer and on every phone paired with
 * it (DL-462, DL-561 item 4). The terminal service is the one source: it keeps
 * the name a person gives a terminal and reports the program in its foreground
 * and that program's folder, so both screens name a terminal the same way.
 * `TerminalSession` in `src-tauri/src/modules/pty/mod.rs` is the twin.
 */

import { onLinkStatus } from "@/lib/remote/linkStatus";
import { isLinkFailure } from "@/mobile/ipc/routes";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { markClosedThere } from "./closedHere";
import { terminalsReadAgain } from "./reattach";

export type TerminalSession = {
  id: number;
  shellPid: number;
  /** The person's own name for it, when they gave one. */
  name: string | null;
  /** The program in its foreground now, as typed: the shell at a prompt. */
  command: string | null;
  /** The folder that program is in now. */
  folder: string | null;
  /** Milliseconds since the Unix epoch. */
  startedMs: number | null;
  /** When it last printed anything, in the same units. */
  outputMs: number | null;
  /** The exit code of a shell that ended and is kept until closed. */
  ended: number | null;
  /** The terminal service holding it: one per data folder. */
  service: string;
  /**
   * The computer's own id, the same on every list it gives: numbers repeat
   * across computers, so a terminal is its computer and its number.
   */
  computer: string;
};

/** `RENAMED_EVENT` in `src-tauri/src/modules/pty/mod.rs`. */
export const RENAMED_EVENT = "hylla:pty-renamed";

/** `SESSIONS_EVENT` in `src-tauri/src/modules/pty/mod.rs`: a terminal opened, ended, closed or runs another program. */
export const SESSIONS_EVENT = "hylla:pty-sessions";

/** The last part of a folder, as a terminal's name shows it. */
export function folderName(folder: string): string {
  const parts = folder.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "/";
}

/**
 * The name the service's report gives a terminal no one has named: its folder
 * and the program running in it. Null when the service can say neither, as
 * for a terminal whose shell has ended.
 */
export function describedName(s: TerminalSession): string | null {
  const parts = [
    s.folder === null ? null : folderName(s.folder),
    s.command,
  ].filter((p): p is string => p !== null && p !== "");
  return parts.length ? parts.join(" · ") : null;
}

/**
 * Every terminal's name: the person's own where they gave one, else its folder
 * and running command and its number. The number is the terminal's own,
 * given once when it opens and never handed out again, so two terminals never
 * read the same and a close elsewhere never renames one (DL-685 item 3). A
 * terminal the service can describe in no way is called by its number.
 */
export function terminalNames(
  sessions: readonly TerminalSession[],
): Map<number, string> {
  const names = new Map<number, string>();
  for (const s of [...sessions].sort((a, b) => a.id - b.id)) {
    if (s.name !== null && s.name.trim() !== "") {
      names.set(s.id, s.name);
      continue;
    }
    const described = describedName(s);
    names.set(
      s.id,
      described !== null
        ? `${described} ${s.id}`
        : s.ended === null
          ? `Terminal ${s.id}`
          : `Ended terminal ${s.id}`,
    );
  }
  return names;
}

type State = {
  sessions: TerminalSession[];
  names: Map<number, string>;
  /** Why the last listing failed, in the service's own words; null once one works. */
  error: string | null;
  loaded: boolean;
};

export const useTerminalNames = create<State>(() => ({
  sessions: [],
  names: new Map(),
  error: null,
  loaded: false,
}));

let computerListed: string | null = null;

/**
 * The id of the computer whose list was read last, or null before any list
 * named one. A list with no terminal names none and changes nothing: the
 * link it came over is the same computer's.
 */
export function listedComputer(): string | null {
  return computerListed;
}

/** A terminal's name now, by its number, or its number where none is known. */
export function terminalName(id: number): string {
  return useTerminalNames.getState().names.get(id) ?? `Terminal ${id}`;
}

let inFlight: Promise<void> | null = null;
let again = false;

/**
 * How long a read of the terminals may take. Past it the read fails loud, so
 * nothing that waits on it (a tab a phone opened) waits for good on a service
 * that never answers. The next read tries again.
 */
export const TERMINAL_LIST_LIMIT_MS = 10_000;

function listTerminals(): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () =>
        reject(
          new Error(
            `the terminal service did not answer within ${TERMINAL_LIST_LIMIT_MS / 1000} s`,
          ),
        ),
      TERMINAL_LIST_LIMIT_MS,
    );
    invoke<unknown>("pty_sessions").then(
      (sessions) => {
        clearTimeout(timer);
        resolve(sessions);
      },
      (e: unknown) => {
        clearTimeout(timer);
        reject(e);
      },
    );
  });
}

/**
 * Reads every terminal from the service. One read at a time; a call made
 * while one runs reads once more after it, so the last change is never missed.
 */
export function refreshTerminalNames(): Promise<void> {
  if (inFlight) {
    again = true;
    return inFlight;
  }
  inFlight = (async () => {
    do {
      again = false;
      try {
        const sessions = await listTerminals();
        // The answer crosses a process boundary: anything but a list is the
        // service's fault, named as such rather than as a crash further in.
        if (!Array.isArray(sessions))
          throw new Error(
            `pty_sessions answered ${JSON.stringify(sessions)}, not a list of terminals`,
          );
        const named = (sessions as Partial<TerminalSession>[]).find(
          (s) => typeof s.computer === "string",
        )?.computer;
        if (named !== undefined) computerListed = named;
        useTerminalNames.setState({
          sessions,
          names: terminalNames(sessions),
          error: null,
          loaded: true,
        });
        // The service answered which terminals run: a banner saying they
        // could not be read is no longer true.
        terminalsReadAgain();
      } catch (e) {
        // The phone's link is away or coming back: its banner says so, the
        // names shown stay, and the list is read again once the link is live.
        if (isLinkFailure(e)) {
          console.warn(
            "[hylla] terminals not listed; listed again when the link is back:",
            String(e),
          );
          continue;
        }
        const error = String(e);
        console.error("[hylla] could not list the terminals:", error);
        useTerminalNames.setState({ error, loaded: true });
      }
    } while (again);
  })().finally(() => {
    inFlight = null;
  });
  return inFlight;
}

let pending: ReturnType<typeof setTimeout> | null = null;

/**
 * After a command starts or ends. The shell reports the start just before it
 * runs the program, so the read waits a moment for the program to be the one
 * in the terminal's foreground.
 */
export function noteTerminalActivity(): void {
  if (pending !== null) clearTimeout(pending);
  pending = setTimeout(() => {
    pending = null;
    void refreshTerminalNames();
  }, 300);
}

/** Gives terminal `id` the person's own name; null or blank takes it away. */
export async function renameTerminal(
  id: number,
  name: string | null,
): Promise<void> {
  const trimmed = name?.trim() ?? "";
  await invoke("pty_rename", { id, name: trimmed === "" ? null : trimmed });
  await refreshTerminalNames();
}

/**
 * Turns off the mouse, focus reports and the alternate screen a killed program
 * left on, and shows the cursor, by writing the shell prompt's own reset into
 * the terminal's output: every screen showing it, and every later replay,
 * agree.
 */
export function resetTerminalModes(id: number): Promise<void> {
  return invoke("pty_reset_modes", { id });
}

/**
 * A terminal the computer says a person closed: anywhere, or with `exit`.
 * Marked before the list that drops it is read, so its tab here goes as a
 * close, in plain words, never as a terminal lost (DL-685 item 2).
 */
export function noteClosed(payload: unknown): void {
  const told = payload as { id?: unknown; closed?: unknown } | null;
  if (told?.closed !== true || !Number.isSafeInteger(told.id)) return;
  if (computerListed === null) return;
  markClosedThere(computerListed, told.id as number);
}

let started = false;

/**
 * Keeps the names current for the life of the page: read now, again whenever
 * a terminal is renamed anywhere or the service says one changed, when the
 * window comes back, and when a phone's link comes back up. The service's word
 * matters most for a terminal no screen shows, whose own output nobody reads.
 */
export function startTerminalNames(): void {
  if (started) return;
  started = true;
  void refreshTerminalNames();
  void listen(RENAMED_EVENT, () => void refreshTerminalNames()).catch(
    (e: unknown) => {
      console.error("[hylla] terminal renames will not be heard:", e);
    },
  );
  void listen<unknown>(SESSIONS_EVENT, (event) => {
    // A word from an older computer may carry nothing.
    noteClosed(event?.payload);
    void refreshTerminalNames();
  }).catch((e: unknown) => {
    console.error("[hylla] terminal changes will not be heard:", e);
  });
  window.addEventListener("focus", () => void refreshTerminalNames());
  onLinkStatus((status) => {
    if (status === "live") void refreshTerminalNames();
  });
}
