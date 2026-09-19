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

export function route<T>(
  local: Invoker,
  cmd: string,
  args?: InvokeArgs,
  options?: InvokeOptions,
): Promise<T> {
  return (isPhoneLocal(cmd) ? local : remote)<T>(cmd, args, options);
}
