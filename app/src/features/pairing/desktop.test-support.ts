import { REMOTE_PAUSED_EVENT } from "@/lib/remote/phoneLink";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act } from "react";
import type {
  PhoneLinkSettings,
  PhoneLinkSettingsView,
} from "./PhoneLinkSettings";
import type { NetworkCheckView } from "./NetworkCheck";
import type { PhoneLinkRoutes, RoutesView } from "./RouteChoice";

/** One desktop command's answer: what the Rust side returns, or throws. */
export type Answer = (args: Record<string, unknown>) => unknown;

/** One native call, as the desktop received it. */
export type Call = { cmd: string; args: Record<string, unknown> };

/** A test's desktop, and what the page sent it. */
export interface PairingDesktop {
  /** Replaces one command's answer from here on. */
  answer: (cmd: string, fn: Answer) => void;
  /** The arguments of every call to `cmd`, oldest first. */
  calls: (cmd: string) => Record<string, unknown>[];
  /** Every call the page made, oldest first, live. */
  sent: Call[];
  /** The desktop tells every window `event`, as `app.emit` does. */
  broadcast: (event: string, payload: unknown) => Promise<void>;
  /** Whether the desktop holds every phone off. */
  held: () => boolean;
  /**
   * Every command the desktop refused for want of an answer, oldest first. A
   * page may catch the refusal and draw its error, so a test that renders a
   * whole screen asserts this is empty.
   */
  refused: () => string[];
}

/**
 * The desktop behind the pairing clients, at the true boundary: Tauri's IPC
 * mock answers each command by the name `src-tauri/src/lib.rs` registers, and
 * Tauri's own event mock carries the desktop's broadcasts. The pairing
 * screens and their real clients run as they do in the app. The hold answers
 * as `remote_set_paused` does: what landed, told to every window. A command
 * the test did not answer is refused, so a screen that starts asking for
 * something new fails loud. `window` is the label the page's own window
 * carries. `answers` is read at each call, so a test may change one after
 * the page mounts; `fallback` answers what `answers` leaves out.
 */
export function pairingDesktop(
  answers: Record<string, Answer> = {},
  {
    window = "main",
    fallback = {},
  }: { window?: string; fallback?: Record<string, Answer> } = {},
): PairingDesktop {
  const sent: Call[] = [];
  const refused: string[] = [];
  let held = false;
  const replaced = new Map<string, Answer>();
  const own: Record<string, Answer> = {
    remote_paused: () => held,
    remote_set_paused: ({ paused }) => {
      held = paused === true;
      void emit(REMOTE_PAUSED_EVENT, held);
      return held;
    },
    remote_connections: () => [],
    remote_pairing_panel: () => null,
    remote_pairing_offering: () => null,
  };
  const find = (cmd: string): Answer | undefined =>
    replaced.get(cmd) ??
    [answers, fallback, own].find((layer) =>
      Object.keys(layer).includes(cmd),
    )?.[cmd];
  mockWindows(window);
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      const answer = find(cmd);
      if (answer === undefined) {
        refused.push(cmd);
        throw `the test's desktop has no ${cmd}`;
      }
      return answer(args);
    },
    { shouldMockEvents: true },
  );
  return {
    answer: (cmd, fn) => {
      replaced.set(cmd, fn);
    },
    calls: (cmd) => sent.filter((s) => s.cmd === cmd).map((s) => s.args),
    sent,
    broadcast: async (event, payload) => {
      await act(async () => {
        await emit(event, payload);
      });
    },
    held: () => held,
    refused: () => [...refused],
  };
}

/** After `cleanup`: each listener's unlisten reaches the mock before it goes. */
export async function clearDesktop(): Promise<void> {
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
}

/** A command that never answers, as a save still in flight. */
export const NEVER: Answer = () => new Promise(() => {});

/** No phone link row saved: the link is off and nothing listens. */
export const LINK_OFF: PhoneLinkSettingsView = {
  settings: null,
  unreadable: null,
  listening: false,
  stopped: false,
  problem: null,
  shipped: { enabled: false, listen: null, commands: [], tuning: {} },
  fullAppCommands: [],
  missingShipped: [],
  suggestedPort: 47823,
  alwaysAllowed: [],
};

/**
 * The pairing reads of a desktop that has never paired: the link off, no
 * phone, no request waiting, no fault and no address found.
 */
export const NEVER_PAIRED: Record<string, Answer> = {
  remote_pairing_show: () => ({ state: "off" }),
  remote_link_settings_show: () => LINK_OFF,
  remote_link_addresses: () => [],
  remote_link_routes_show: () => ROUTES_SHIPPED,
  remote_link_network_check_show: () => NETWORK_CHECK_SHIPPED,
  remote_pair_requests: () => [],
  remote_link_fault: () => null,
};

/** The shipped network check row (`seed/phone_link_network_check.json`). */
export const NETWORK_CHECK_SHIPPED: NetworkCheckView = {
  everyMs: 1000,
  shippedMs: 1000,
  problem: null,
};

/** The shipped routes row (`seed/phone_link_routes.json`), on a computer on both networks. */
export const ROUTES_SHIPPED: RoutesView = {
  routes: { next: ["lan", "tailscale"], devices: {} },
  shipped: { next: ["lan", "tailscale"], devices: {} },
  onThisComputer: ["lan", "tailscale"],
};

/**
 * The routes row as `remote_link_routes_show` and `_save` answer it: the save
 * refuses an empty list as the backend does (`InvalidRoutes::Empty`) and every
 * read answers from what was saved.
 */
export function routesRow(start: RoutesView = ROUTES_SHIPPED): {
  answers: Record<string, Answer>;
  row: () => PhoneLinkRoutes;
} {
  let view = start;
  return {
    answers: {
      remote_link_routes_show: () => view,
      remote_link_routes_save: ({ routes }) => {
        const r = routes as PhoneLinkRoutes;
        const empty = [
          ["next pairing", r.next] as const,
          ...Object.entries(r.devices).map(
            ([id, list]) => [`device ${id}`, list] as const,
          ),
        ].find(([, list]) => list.length === 0);
        if (empty !== undefined) {
          throw { errors: [`${empty[0]}: pick at least one network`] };
        }
        view = { ...view, routes: r };
        return view;
      },
    },
    row: () => view.routes,
  };
}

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
