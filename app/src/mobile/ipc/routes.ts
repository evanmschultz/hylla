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
    super(`not connected to the computer: cannot run \`${command}\``);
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
  "link_pair_cleaned",
  "link_pair_validate",
  "link_open",
  "link_path",
  "link_repin",
  "link_send",
  "link_close",
  // Sent to the desktop, it would ride the very socket it exists to end.
  "link_abandon",
  "link_forget",
  "link_status",
  "link_device_public_key",
  // The phone's own lock: sent to the desktop, an unlock would answer for the wrong device.
  "phone_unlock",
  "phone_lock_state",
  // The link iOS opened THIS app with; the desktop never saw it.
  "question_link_take",
  // Apple's viewer and the marked copies it saved live on the phone until
  // they are sent (DL-585).
  "markup_stage",
  "markup_open",
  "markup_pending",
  "markup_read",
  "markup_discard",
  // THIS phone's Apple push token; the desktop is only told it.
  "push_device_token",
  // The words typed on this phone and not yet sent: kept on this phone, so a
  // link that is down when the app quits loses none of them.
  "hylla_recovery_load",
  "hylla_recovery_write",
  "hylla_recovery_delete",
  "hylla_recovery_remove_unreadable",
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
  "hylla://prefs-changed",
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

/**
 * A desktop listener lives on one connection, and the desktop drops it when
 * that connection ends. The phone's own id stays put, so a caller's `unlisten`
 * still names it after the link is rebuilt under a new desktop id.
 */
type DesktopListener = {
  args: InvokeArgs & { event: string };
  /** The id on the current link; null until that link has answered. */
  remoteId: number | null;
};

const desktopListeners = new Map<number, DesktopListener>();
let nextListenerId = 1;
let linkGeneration = 0;

/**
 * A command that failed because the link is away, not because the desktop
 * answered no: the next link is what answers it.
 */
function isLinkDrop(e: unknown): boolean {
  if (e instanceof RemoteNotConnected) return true;
  const err = e as { name?: unknown; kind?: unknown } | null;
  return err?.name === "RemoteError" && err.kind === "disconnected";
}

/**
 * A command that failed with the link itself: away, or ended because the
 * desktop broke the protocol. Either way the link's own close carries the
 * reason to the link dot, so the command's caller has nothing to add, and the
 * phone redials, so the next link is what answers it.
 */
export function isLinkFailure(e: unknown): boolean {
  if (isLinkDrop(e)) return true;
  const err = e as { name?: unknown; kind?: unknown } | null;
  return err?.name === "RemoteError" && err.kind === "protocol";
}

/**
 * A command that failed before it left the phone, so the desktop never ran
 * it. A link that dropped under a command already sent is NOT this: the
 * desktop may have run it.
 */
export function neverSent(e: unknown): boolean {
  if (e instanceof RemoteNotConnected) return true;
  const err = e as { name?: unknown; unsent?: unknown } | null;
  return err?.name === "RemoteError" && err.unsent === true;
}

function register(id: number, entry: DesktopListener): Promise<void> {
  const via = remote;
  const generation = linkGeneration;
  return via<number>("plugin:event|listen", entry.args).then((remoteId) => {
    if (generation === linkGeneration && desktopListeners.get(id) === entry) {
      entry.remoteId = remoteId;
      return;
    }
    // Unlistened or relinked meanwhile: this desktop listener serves nobody.
    via("plugin:event|unlisten", {
      event: entry.args.event,
      eventId: remoteId,
    }).catch(() => {});
  });
}

function listenOnDesktop(args: DesktopListener["args"]): Promise<number> {
  const id = nextListenerId++;
  const entry: DesktopListener = { args, remoteId: null };
  desktopListeners.set(id, entry);
  if (remote === disconnected) return Promise.resolve(id);
  return register(id, entry).then(
    () => id,
    (e: unknown) => {
      // A link the desktop ended by breaking the protocol is redialled like a
      // dropped one, and the next link's re-registration answers this listen.
      if (isLinkFailure(e)) return id;
      desktopListeners.delete(id);
      throw e;
    },
  );
}

function unlistenOnDesktop(
  cmd: string,
  args: InvokeArgs & { eventId?: unknown },
): Promise<void> {
  const entry =
    typeof args.eventId === "number"
      ? desktopListeners.get(args.eventId)
      : undefined;
  // Every desktop listener is made through `listenOnDesktop`, so an id the
  // phone does not hold was refused or already removed: there is nothing to
  // unlisten, and the id is the phone's own, which the desktop numbers apart.
  if (entry === undefined) return Promise.resolve();
  desktopListeners.delete(args.eventId as number);
  // Not yet on this link: an in-flight registration unlistens itself.
  if (entry.remoteId === null) return Promise.resolve();
  // The desktop drops a connection's listeners with the connection, so a
  // link that ends under the unlisten has removed the listener all the same.
  // Its callers hold Tauri's `UnlistenFn`, typed `() => void`, and cannot hear
  // a rejection.
  return remote<void>(cmd, { ...args, eventId: entry.remoteId }).catch(
    (e: unknown) => {
      if (isLinkFailure(e)) return;
      throw e;
    },
  );
}

/**
 * Installs the paired-link invoker; `null` returns to refusing every desktop
 * command. Every desktop listener is registered again on a new link.
 */
export function setRemoteInvoker(invoker: Invoker | null): void {
  remote = invoker ?? disconnected;
  linkGeneration++;
  for (const entry of desktopListeners.values()) entry.remoteId = null;
  if (invoker === null) return;
  for (const [id, entry] of desktopListeners) {
    register(id, entry).catch((e: unknown) => {
      if (isLinkFailure(e)) return;
      desktopListeners.delete(id);
      console.error(
        `desktop listener for ${entry.args.event} was refused on the new link`,
        e,
      );
    });
  }
}

/** On the phone link the board read is timed one reply part at a time. */
export function boardUsesPhoneLink(): boolean {
  return remote !== disconnected;
}

/** Forgets every desktop listener, as a fresh page starts. */
export function forgetDesktopListeners(): void {
  desktopListeners.clear();
}

/** A desktop command the phone must never send, whatever reaches for it. */
export class PhoneRefused extends Error {
  readonly command: string;

  constructor(command: string, why: string) {
    super(`this device never runs \`${command}\`: ${why}`);
    this.name = "PhoneRefused";
    this.command = command;
  }
}

// The desktop page's own reload lifecycle: from the phone each would cut or end
// the desktop's terminals.
const NEVER_SENT = new Map([
  ["pty_detach_all", "it cuts every terminal on the computer off its window"],
  ["pty_reap_unclaimed", "it closes terminals on the computer"],
  ["pty_reattach", "it takes a terminal on the computer from its window"],
]);
// Hylla's AI runs as harness agents; the API chat's keys and streams never cross the phone link.
const NEVER_SENT_PREFIXES = [
  ["secrets_", "provider keys never leave the computer"],
  ["ai_http_", "the API chat is not part of the mobile build"],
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
  if (why !== undefined) {
    const refused = new PhoneRefused(cmd, why);
    // Code on the phone reached for a command it must never run. Its caller
    // may swallow the rejection, so the defect is also said where a developer
    // reads the phone's console.
    console.error(`hylla: ${refused.message}`);
    return Promise.reject(refused);
  }
  if (isPhoneLocal(cmd, args)) return local<T>(cmd, args, options);
  if (cmd === "plugin:event|listen") {
    return listenOnDesktop(args as DesktopListener["args"]) as Promise<T>;
  }
  if (cmd === "plugin:event|unlisten") {
    return unlistenOnDesktop(cmd, args as InvokeArgs) as Promise<T>;
  }
  return remote<T>(cmd, args, options);
}
