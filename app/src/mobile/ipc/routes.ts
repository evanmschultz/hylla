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
] as const;
const LOCAL_COMMANDS = new Set([
  "plugin:resources|close",
  "plugin:opener|open_url",
]);
// `emit` and `emit_to` reach phone-side listeners; `listen` rides the desktop.
const LOCAL_PREFIXES = [
  ...LOCAL_PLUGINS.map((p) => `plugin:${p}|`),
  "plugin:event|emit",
];

export function isPhoneLocal(cmd: string): boolean {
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

// The desktop entry's boot reap: from the phone it would end every desktop terminal.
const NEVER_SENT = new Map([
  ["pty_close_all", "it closes every terminal on the desktop"],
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
  return (isPhoneLocal(cmd) ? local : remote)<T>(cmd, args, options);
}
