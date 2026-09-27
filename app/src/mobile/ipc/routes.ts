import type { InvokeArgs, InvokeOptions } from "@tauri-apps/api/core";

export type Invoker = <T>(
  cmd: string,
  args?: InvokeArgs,
  options?: InvokeOptions,
) => Promise<T>;

/** A desktop command issued before a paired link exists; never a silent no-op. */
export class RemoteNotConnected extends Error {
  readonly command: string;

  constructor(command: string) {
    super(`not connected to the desktop: cannot run \`${command}\``);
    this.name = "RemoteNotConnected";
    this.command = command;
  }
}

// Plugins the phone shell registers itself; their state is the phone's, never the desktop's.
const LOCAL_PLUGINS = [
  "store",
  "window",
  "webview",
  "app",
  "os",
  "clipboard-manager",
  // The camera is the phone's; a scan routed to the desktop would pair against nothing.
  "barcode-scanner",
] as const;
const LOCAL_COMMANDS = new Set([
  "plugin:resources|close",
  "plugin:opener|open_url",
  // The phone's own sealed link: routed to the desktop, `link_send` would ride itself.
  "link_pair",
  "link_pair_cancel",
  "link_open",
  "link_send",
  "link_close",
  "link_forget",
  "link_status",
  "link_device_public_key",
  // The phone's own lock: sent to the desktop, an unlock would answer for the wrong device.
  "phone_unlock",
  "phone_lock_state",
  // The link iOS opened THIS app with; the desktop never saw it.
  "question_link_take",
]);
// `emit` and `emit_to` reach phone-side listeners; `listen` rides the desktop.
const LOCAL_PREFIXES = [
  ...LOCAL_PLUGINS.map((p) => `plugin:${p}|`),
  "plugin:event|emit",
];

// Events only the phone emits (its store plugin, its settings writes): a desktop
// listener never hears them, and the desktop's same-named events are not the phone's state.
const PHONE_EMITTED_EVENTS: ReadonlySet<string> = new Set([
  "store://change",
  "terax://prefs-changed",
  "hylla://question-link",
]);
const LISTEN_COMMANDS = new Set([
  "plugin:event|listen",
  "plugin:event|unlisten",
]);

export function isPhoneLocal(cmd: string, args?: InvokeArgs): boolean {
  if (LISTEN_COMMANDS.has(cmd)) {
    const event = (args as { event?: unknown } | undefined)?.event;
    return typeof event === "string" && PHONE_EMITTED_EVENTS.has(event);
  }
  return (
    LOCAL_COMMANDS.has(cmd) || LOCAL_PREFIXES.some((p) => cmd.startsWith(p))
  );
}

const disconnected: Invoker = (cmd) =>
  Promise.reject(new RemoteNotConnected(cmd));

let remote: Invoker = disconnected;

/** Installs the paired-link invoker; `null` returns to refusing every desktop command. */
export function setRemoteInvoker(invoker: Invoker | null): void {
  remote = invoker ?? disconnected;
}

/** A desktop command the phone must never send, whatever reaches for it. */
export class PhoneRefused extends Error {
  readonly command: string;

  constructor(command: string, why: string) {
    super(`the phone never runs \`${command}\`: ${why}`);
    this.name = "PhoneRefused";
    this.command = command;
  }
}

// The desktop page's own reload lifecycle: from the phone each would cut or end
// the desktop's terminals.
const NEVER_SENT = new Map([
  ["pty_close_all", "it closes every terminal on the desktop"],
  ["pty_detach_all", "it cuts every desktop terminal off its window"],
  ["pty_reap_unclaimed", "it closes desktop terminals"],
  ["pty_reattach", "it takes a desktop terminal from its window"],
]);
// Hylla's AI runs as harness agents; the API chat's keys and streams never cross the phone link.
const NEVER_SENT_PREFIXES = [
  ["secrets_", "provider keys never leave the desktop"],
  ["ai_http_", "the API chat is not part of the phone build"],
] as const;

function refusal(cmd: string): string | undefined {
  return (
    NEVER_SENT.get(cmd) ??
    NEVER_SENT_PREFIXES.find(([p]) => cmd.startsWith(p))?.[1]
  );
}

export function route<T>(
  local: Invoker,
  cmd: string,
  args?: InvokeArgs,
  options?: InvokeOptions,
): Promise<T> {
  const why = refusal(cmd);
  if (why !== undefined) return Promise.reject(new PhoneRefused(cmd, why));
  return (isPhoneLocal(cmd, args) ? local : remote)<T>(cmd, args, options);
}
