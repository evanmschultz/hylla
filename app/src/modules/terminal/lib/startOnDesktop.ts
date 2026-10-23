import {
  clearLinkNotice,
  onLinkStatus,
  sayLinkNotice,
} from "@/lib/remote/linkStatus";
import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { thisDevice } from "@/modules/sidebar/lib/desktopSession";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import { computerWord } from "./desktopName";
import type { OpenedElsewhere } from "./openedElsewhere";

/**
 * Why a terminal did not start, in words the pane says as they are: no error
 * name and no command name in front of them.
 */
export class StartRefused extends Error {}

/** The device could not reach the computer, so nothing started there. */
export const UNREACHABLE_WORDS =
  "No terminal started: this device can't reach Hylla on your computer. If Hylla is closed there, open it, then press New again.";

/** The ask never left the device, so no terminal exists anywhere for it. */
export class StartUnreachable extends StartRefused {
  constructor() {
    super(UNREACHABLE_WORDS);
  }
}

// One source for every reason a start failed, so the line says the latest
// start's state and never two that disagree.
const NOTHING_STARTED = "nothing-started";
let offLive: (() => void) | null = null;

/**
 * Says why New started nothing where the link is said, not in a terminal: no
 * terminal on this device holds the words, and a terminal's wrap and its
 * not-live cover would hide them. Out of reach stops being true once the link
 * is back, so it goes then; any other reason stays until the reader takes it
 * down or a later start says its own.
 */
export function sayNothingStarted(words: string = UNREACHABLE_WORDS): void {
  sayLinkNotice(NOTHING_STARTED, words);
  offLive?.();
  offLive = null;
  if (words !== UNREACHABLE_WORDS) return;
  offLive = onLinkStatus((status) => {
    if (status !== "live") return;
    clearLinkNotice(NOTHING_STARTED);
    offLive?.();
    offLive = null;
  });
}

/** The link dropped after the ask left, so a terminal may have started. */
export const DROPPED_WORDS =
  "The link to your computer dropped while the terminal was starting. If it started, it is in Terminals.";

/**
 * The heading the computer's Settings shows the list under, word for word
 * (`COMMANDS_PLACE` in `src-tauri/src/modules/remote/rpc.rs`).
 */
const COMMANDS_PLACE = "What the phone may start";

/**
 * The computer has not let this device start terminals, named as every other
 * line on this device names it, so one computer is never two names.
 */
export function notAllowedWords(): string {
  return `${computerWord(true)} does not let this device start terminals. To allow it, open Hylla on ${computerWord()}, then Settings > Pairing > ${COMMANDS_PLACE}.`;
}

export type StartRequest = {
  cols: number;
  rows: number;
  cwd: string | undefined;
  blocks: boolean;
  shell: string | undefined;
  replayRingBytes: number;
  /**
   * The kept tab this shell starts in place of (DL-661): the computer puts it
   * in that tab rather than a new one.
   */
  replaces?: number;
};

/**
 * Starts a terminal on the paired computer. The phone never owns a terminal
 * (DL-645 item 1): what starts is a desktop terminal like any other, which the
 * desktop shows as a tab at once and the phone then attaches.
 */
export async function startOnDesktop(
  request: StartRequest,
): Promise<OpenedElsewhere> {
  let got: unknown;
  try {
    got = await invoke<unknown>("pty_open", {
      cols: request.cols,
      rows: request.rows,
      cwd: request.cwd ?? null,
      workspace: currentWorkspaceEnv(),
      blocks: request.blocks,
      shell: request.shell ?? null,
      replayRingBytes: request.replayRingBytes,
      replaces: request.replaces ?? null,
      // This device holds what it opens from the open itself, so the
      // computer names it as every attach does (DL-686 item 1).
      device: thisDevice(),
    });
  } catch (e) {
    throw refusal(e);
  }
  const opened = got as Partial<OpenedElsewhere> | null;
  if (
    opened === null ||
    typeof opened !== "object" ||
    !Number.isInteger(opened.id) ||
    !Number.isInteger(opened.shellPid)
  ) {
    throw new Error(
      `pty_open answered ${JSON.stringify(got)}, not a terminal and its shell`,
    );
  }
  return { id: opened.id as number, shellPid: opened.shellPid as number };
}

/** What the person is told when the computer did not start a terminal. */
function refusal(e: unknown): unknown {
  if (isLinkFailure(e)) {
    console.warn("[hylla] starting a terminal on the computer:", String(e));
    return neverSent(e)
      ? new StartUnreachable()
      : new StartRefused(DROPPED_WORDS);
  }
  if (String(e).includes('"pty_open" is not declared')) {
    console.warn("[hylla] starting a terminal on the computer:", String(e));
    return new StartRefused(notAllowedWords());
  }
  return e;
}
