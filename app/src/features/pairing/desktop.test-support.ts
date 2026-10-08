import { REMOTE_PAUSED_EVENT } from "@/lib/remote/phoneLink";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act } from "react";
import type {
  PhoneLinkSettings,
  PhoneLinkSettingsView,
} from "./PhoneLinkSettings";

/** One desktop command's answer: what the Rust side returns, or throws. */
export type Answer = (args: Record<string, unknown>) => unknown;

/** A test's desktop, and what the page sent it. */
export interface PairingDesktop {
  /** Replaces one command's answer from here on. */
  answer: (cmd: string, fn: Answer) => void;
  /** The arguments of every call to `cmd`, oldest first. */
  calls: (cmd: string) => Record<string, unknown>[];
  /** The desktop tells every window `event`, as `app.emit` does. */
  broadcast: (event: string, payload: unknown) => Promise<void>;
  /** Whether the desktop holds every phone off. */
  held: () => boolean;
}

/**
 * The desktop behind the pairing clients, at the true boundary: Tauri's IPC
 * mock answers each command by the name `src-tauri/src/lib.rs` registers, and
 * Tauri's own event mock carries the desktop's broadcasts. The pairing
 * screens and their real clients run as they do in the app. The hold answers
 * as `remote_set_paused` does: what landed, told to every window. A command
 * the test did not answer is refused, so a screen that starts asking for
 * something new fails loud.
 */
export function pairingDesktop(
  answers: Record<string, Answer> = {},
): PairingDesktop {
  const sent: { cmd: string; args: Record<string, unknown> }[] = [];
  let held = false;
  const all = new Map<string, Answer>(
    Object.entries({
      remote_paused: () => held,
      remote_set_paused: ({ paused }) => {
        held = paused === true;
        void emit(REMOTE_PAUSED_EVENT, held);
        return held;
      },
      remote_connections: () => [],
      remote_pairing_panel: () => null,
      ...answers,
    }),
  );
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      const answer = all.get(cmd);
      if (answer === undefined) throw `the test's desktop has no ${cmd}`;
      return answer(args);
    },
    { shouldMockEvents: true },
  );
  return {
    answer: (cmd, fn) => {
      all.set(cmd, fn);
    },
    calls: (cmd) => sent.filter((s) => s.cmd === cmd).map((s) => s.args),
    broadcast: async (event, payload) => {
      await act(async () => {
        await emit(event, payload);
      });
    },
    held: () => held,
  };
}

/** After `cleanup`: each listener's unlisten reaches the mock before it goes. */
export async function clearDesktop(): Promise<void> {
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
}

/** A command that never answers, as a save still in flight. */
export const NEVER: Answer = () => new Promise(() => {});

/**
 * The phone link row as `remote_link_settings_show` and `_save` answer it:
 * the save keeps the row and refuses on-without-address as the backend does
 * (`InvalidPhoneLink::ListenRequired`), and every read answers from what was
 * saved, so a reopened panel reads the row.
 */
export function phoneLinkRow(
  start: PhoneLinkSettings | null,
  view: (row: PhoneLinkSettings | null) => PhoneLinkSettingsView,
): {
  answers: Record<string, Answer>;
  row: () => PhoneLinkSettings | null;
  set: (row: PhoneLinkSettings | null) => void;
} {
  let row = start;
  return {
    answers: {
      remote_link_settings_show: () => view(row),
      remote_link_settings_save: ({ settings }) => {
        const s = settings as PhoneLinkSettings;
        if (s.enabled && s.listen === null) {
          throw {
            errors: ["listen: set an address before turning the link on"],
          };
        }
        row = s;
        return view(s);
      },
    },
    row: () => row,
    set: (next) => {
      row = next;
    },
  };
}
