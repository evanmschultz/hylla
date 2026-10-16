import { isLinkFailure, neverSent } from "@/mobile/ipc/routes";
import { currentWorkspaceEnv } from "@/modules/workspace";
import { invoke } from "@tauri-apps/api/core";
import type { OpenedElsewhere } from "./openedElsewhere";

/**
 * Why a terminal did not start, in words the pane says as they are: no error
 * name and no command name in front of them.
 */
export class StartRefused extends Error {}

/** The device could not reach the computer, so nothing started there. */
export const UNREACHABLE_WORDS =
  "This device can't reach Hylla on your computer, so no terminal started. If Hylla is closed there, open it. Then press Enter to try again.";

/** The link dropped after the ask left, so a terminal may have started. */
export const DROPPED_WORDS =
  "The link to your computer dropped while the terminal was starting. If it started, it is in Terminals.";

/**
 * The heading the computer's Settings shows the list under, word for word
 * (`COMMANDS_PLACE` in `src-tauri/src/modules/remote/rpc.rs`).
 */
const COMMANDS_PLACE = "What the phone may start";

/** The computer has not let this device start terminals. */
export const NOT_ALLOWED_WORDS = `Your computer does not let this device start terminals. To allow it, open Hylla on your computer, then Settings > Pairing > ${COMMANDS_PLACE}.`;

export type StartRequest = {
  cols: number;
  rows: number;
  cwd: string | undefined;
  blocks: boolean;
  shell: string | undefined;
  replayRingBytes: number;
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
    return new StartRefused(neverSent(e) ? UNREACHABLE_WORDS : DROPPED_WORDS);
  }
  if (String(e).includes('"pty_open" is not declared')) {
    console.warn("[hylla] starting a terminal on the computer:", String(e));
    return new StartRefused(NOT_ALLOWED_WORDS);
  }
  return e;
}
