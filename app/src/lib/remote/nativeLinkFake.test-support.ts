/**
 * The phone's native `link_*` commands as the webview sees them, for `mockIPC`:
 * `link_open` hands back a channel that carries raw frames then one end
 * message, and `link_send` takes one raw frame. What reaches `sent` is exactly
 * what the native side would seal.
 */

import { SHIPPED_MAX_FRAME } from "./frameBound.test-support";
import type { LinkEnd } from "./nativeLink";

type Internals = { runCallback(id: number, data: unknown): void };

/** `Paired` in `mobile/src-tauri/src/link_commands.rs`. */
export type FakePaired = { host: string; fingerprint: string };
export type FakeLockState = { locked: boolean; enabled: boolean };
/** `UnlockError`'s serialized form: `{kind, message}`. */
export type FakeUnlockError = { kind: string; message: string };
/** `LinkCommandError`'s serialized form; a refusal also carries the desktop's close. */
export type FakeLinkError = {
  kind: string;
  message: string;
  code?: number;
  reason?: string;
  hint?: string;
};

/** `LinkCommandError::NotOpen`'s serialized form. */
export const NOT_OPEN: FakeLinkError = {
  kind: "not-open",
  message: "no link is open",
};

/**
 * A call the link's cancel freed. Its own kind, because `not-open` is also what
 * a pump that merely stopped would give.
 */
export const ABANDONED: FakeLinkError = {
  kind: "abandoned",
  message: "the link was abandoned",
};

/**
 * A send naming no link this phone ever opened: a webview bug, which must not
 * read as the routine `not-open` of a replaced link. The ruled design fixes the
 * kind; its wording is the native side's, and nothing pins it here.
 */
export const BAD_LINK_ID: FakeLinkError = {
  kind: "bad-link-id",
  message: "this send names no link this phone opened",
};

/** The native gate's refusal; on `link_send` it answers before any link id check. */
export const LOCKED: FakeLinkError = {
  kind: "locked",
  message: "the phone is locked; unlock it to reach the desktop",
};

/**
 * The native side's refusal of a send whose pace header it does not know. Its
 * wording is the native side's, and nothing pins it here.
 */
export const BAD_PACE: FakeLinkError = {
  kind: "bad-pace",
  message: "this send names a pace the phone does not know",
};

/** The one pace value the native side knows. */
const QUIET_PACE = "quiet";

/** `link_send`'s body is the raw frame, so the link it names travels in a header. */
export const LINK_ID_HEADER = "x-hylla-link-id";

/** A frame no key press caused says so here, and the native side does not lengthen its beat. */
export const LINK_PACE_HEADER = "x-hylla-link-pace";

/** The native commands a spec can leave stuck, as a link that stopped answering does. */
type Holdable = "link_send" | "link_close";

type Invoke = (
  cmd: string,
  args: unknown,
  options?: { headers?: HeadersInit },
) => Promise<unknown>;

/** The link each frame's `link_send` named, by the frame object `invoke` carried. */
const namedLinks = new WeakMap<Uint8Array, string>();
/** The pace each frame's `link_send` named, by the same frame object. */
const namedPaces = new WeakMap<Uint8Array, string>();

/**
 * Lets the fake read `link_send`'s link id and pace. `mockIPC`'s own `invoke` takes the
 * options argument and passes the handler only the command and its body, so the
 * headers are read here, on the real `invoke` path, one step before they are
 * dropped. Call it after `mockIPC`, which replaces `invoke`. A send with no
 * header reaches the fake as naming nothing and is not refused here: most specs
 * install no watcher, so every send they make arrives that way whatever the
 * webview sent. The native refusal is its own tier in
 * `mobile/src-tauri/src/link_commands.rs`.
 */
export function watchLinkIdHeaders(): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const installed = internals.invoke;
  internals.invoke = (cmd, args, options) => {
    if (cmd === "link_send" && args instanceof Uint8Array) {
      const headers = new Headers(options?.headers);
      const named = headers.get(LINK_ID_HEADER);
      if (named !== null) namedLinks.set(args, named);
      const pace = headers.get(LINK_PACE_HEADER);
      if (pace !== null) namedPaces.set(args, pace);
    }
    return installed(cmd, args, options);
  };
}

export class FakeNativeLink {
  readonly opened: string[] = [];
  readonly sent: Uint8Array[] = [];
  readonly calls: string[] = [];
  /** Every `link_pair` argument object, in order. */
  readonly pairs: unknown[] = [];
  closes = 0;
  /** The link id each `link_send` named, in order; `null` is a send naming none. */
  readonly sendLinkIds: (string | null)[] = [];
  /** The pace each `link_send` named, in order; `null` is a send naming none. */
  readonly sendPaces: (string | null)[] = [];
  /** Commands that do not return, until `link_abandon` or {@link releaseHeld}. */
  readonly holdCalls = new Set<Holdable>();
  /** Every `link_abandon`: the link it named and how many calls were stuck on that link. */
  readonly abandons: { linkId: string; stuck: number }[] = [];
  private held: {
    linkId: string | null;
    finish: () => void;
    refuse: () => void;
  }[] = [];
  /** The pinned desktop `link_status` reports; `link_pair` sets it, `link_forget` clears it. */
  paired: FakePaired | null = null;
  previous: FakePaired | null = null;
  /** What a successful `link_pair` pins. */
  pairAnswer: FakePaired = {
    host: "192.168.1.20:4953",
    fingerprint: "ab12-cd34",
  };
  /** What `link_pair` sends on `onCode` once the phone waits; `null` sends nothing. */
  matchCode: string | null = "482 913";
  /** Set to make the next `link_pair` reject with this. */
  refusePair: string | FakeLinkError | null = null;
  /** While set, `link_pair` waits for the computer's owner until `link_pair_cancel`. */
  holdPair = false;
  private cancelPair: (() => void) | null = null;
  /** Set to make `link_status` reject, as unreadable stored pairing state does. */
  refuseStatus: string | null = null;
  /** Set to make `link_forget` reject, as an unreachable keystore does. */
  refuseForget: string | null = null;
  /** Set to make the next `link_open` reject with this `LinkCommandError`. */
  refuseOpen: FakeLinkError | null = null;
  /** While set, every `link_open` is refused with this, as a desktop that keeps saying no. */
  refusing: FakeLinkError | null = null;
  /** While set, every `link_open` fails as a desktop nobody can reach. */
  unreachable = false;
  /** The `hint` an unreachable `link_open` carries, as a blocked LAN dial does. */
  unreachableHint: string | null = null;
  /** Runs on every `link_send`, after it is recorded. */
  onSend: ((frame: Uint8Array) => void) | null = null;
  /** The frame bound `link_open` reports, as the desktop's ADMIT declares it. */
  maxFrame: number = SHIPPED_MAX_FRAME;
  /** Which network `link_open` says it reached; unset says none. */
  route: "lan" | "tailscale" | "other" | null = null;
  /** What `link_path` answers: where the phone would leave from, per pinned address. */
  path = "192.168.1.20:4953 from 192.168.1.33";
  /** Set to make `link_path` reject with this. */
  refusePath: FakeLinkError | null = null;
  /** Every `link_repin` address list, in order. */
  readonly repins: string[][] = [];
  /**
   * `LockState` in `mobile/src-tauri/src/phone_lock.rs`. Defaults to a lock the
   * user declared off, which never gates the link.
   */
  lock: FakeLockState = { locked: false, enabled: false };
  /** Set to make the next `phone_unlock` reject with this `UnlockError`. */
  refuseUnlock: FakeUnlockError | null = null;
  /** Set to make `phone_lock_state` reject with this declaration error. */
  refuseLockState: string | null = null;
  private channel: number | null = null;
  private linkId: string | null = null;
  private nextLinkId = 0;
  /** Only these are ids, so `01` or `+1` never reads as the live link's number. */
  private readonly minted = new Set<string>();
  private index = 0;

  /** The `mockIPC` handler for `link_*` and `phone_*`; `undefined` for any other command. */
  handle(cmd: string, args: unknown): unknown {
    if (cmd.startsWith("phone_")) return this.handlePhone(cmd);
    if (!cmd.startsWith("link_")) return undefined;
    this.calls.push(cmd);
    switch (cmd) {
      case "link_open": {
        // The native gate refuses before any socket, whatever the webview shows.
        if (this.lock.locked) throw LOCKED;
        this.channel = null;
        this.linkId = null;
        if (this.refuseOpen !== null) {
          const why = this.refuseOpen;
          this.refuseOpen = null;
          throw why;
        }
        if (this.refusing !== null) throw this.refusing;
        if (this.unreachable) {
          // A dial no address took: `ClientError::Unreachable` in
          // `crates/hylla-remote-link/src/client.rs`, every address and why.
          throw {
            kind: "unreachable",
            message: `no desktop address answered: ${(this.paired ?? this.pairAnswer).host}: Connection refused (os error 61)`,
            ...(this.unreachableHint === null
              ? {}
              : { hint: this.unreachableHint }),
          } satisfies FakeLinkError;
        }
        const a = args as { path: string; channel: { id: number } };
        this.opened.push(a.path);
        this.channel = a.channel.id;
        this.linkId = String(this.nextLinkId++);
        this.minted.add(this.linkId);
        this.index = 0;
        // What is stuck is one socket; the link replacing it is a new one.
        this.holdCalls.clear();
        // `LinkOpened` in `mobile/src-tauri/src/link_commands.rs`.
        return this.route === null
          ? { link_id: this.linkId, max_frame: this.maxFrame }
          : {
              link_id: this.linkId,
              max_frame: this.maxFrame,
              via: (this.paired ?? this.pairAnswer).host,
              route: this.route,
            };
      }
      case "link_path":
        if (this.refusePath !== null) throw this.refusePath;
        return this.path;
      case "link_repin": {
        const { addrs } = args as { addrs: string[] };
        this.repins.push(addrs);
        return this.paired ?? this.pairAnswer;
      }
      case "link_send": {
        if (!(args instanceof Uint8Array)) {
          throw "link_send takes the frame as a raw byte body";
        }
        const named = namedLinks.get(args) ?? null;
        const pace = namedPaces.get(args) ?? null;
        this.sendLinkIds.push(named);
        this.sendPaces.push(pace);
        if (this.lock.locked) throw LOCKED;
        // Ahead of the link id, as the phone shell's `link_send` reads it.
        if (pace !== null && pace !== QUIET_PACE) throw BAD_PACE;
        // Ahead of the live-link check: with nothing open, a bug must still read as
        // a bug. An id once minted stays an id, so a replaced or abandoned link
        // answers `not-open`, as `link_commands.rs` pins after an abandon.
        if (named !== null && !this.minted.has(named)) throw BAD_LINK_ID;
        if (
          this.channel === null ||
          (named !== null && named !== this.linkId)
        ) {
          throw NOT_OPEN;
        }
        const frame = Uint8Array.from(args);
        const finish = () => {
          this.sent.push(frame);
          this.onSend?.(Uint8Array.from(frame));
          return null;
        };
        return this.holdCalls.has("link_send")
          ? this.hold(named ?? this.linkId, finish)
          : finish();
      }
      case "link_close": {
        const { linkId } = args as { linkId: string };
        if (linkId !== this.linkId) return null;
        const finish = () => {
          this.closes += 1;
          this.channel = null;
          this.linkId = null;
          return null;
        };
        return this.holdCalls.has("link_close")
          ? this.hold(linkId, finish)
          : finish();
      }
      // Off the webview's queue, so it runs while that queue is stuck. The stuck
      // calls return first; the link then ends with no sealed close, and
      // `closes` does not count it.
      case "link_abandon": {
        const { linkId } = args as { linkId: string };
        const stuck = this.held.filter((h) => h.linkId === linkId);
        this.held = this.held.filter((h) => h.linkId !== linkId);
        this.abandons.push({ linkId, stuck: stuck.length });
        for (const h of stuck) h.refuse();
        if (linkId === this.linkId) {
          if (this.channel !== null) {
            this.end({ kind: "error", message: "this link was abandoned" });
          }
          this.linkId = null;
        }
        return null;
      }
      case "link_pair_validate":
        return null;
      case "link_status":
        if (this.refuseStatus !== null) throw this.refuseStatus;
        return this.previous
          ? { ...this.paired, previous: this.previous }
          : this.paired;
      case "link_pair_cleaned":
        this.previous = null;
        return null;
      case "link_pair": {
        // The channel is plumbing; `pairs` holds what the phone asked for.
        const { onCode, ...asked } = args as { onCode?: { id: number } };
        this.pairs.push(asked);
        if (this.refusePair !== null) {
          const why = this.refusePair;
          this.refusePair = null;
          throw why;
        }
        // Sent once sealed in, before the owner answers.
        if (this.matchCode !== null && onCode !== undefined) {
          this.internals().runCallback(onCode.id, {
            message: this.matchCode,
            index: 0,
          });
        }
        if (this.holdPair) {
          return new Promise((_, reject) => {
            this.cancelPair = () =>
              reject({
                kind: "cancelled",
                message: "pairing cancelled on this phone",
              } satisfies FakeLinkError);
          });
        }
        this.previous = this.paired;
        this.paired = this.pairAnswer;
        return this.previous
          ? { ...this.paired, previous: this.previous }
          : this.paired;
      }
      case "link_pair_cancel":
        this.cancelPair?.();
        this.cancelPair = null;
        return null;
      case "link_forget":
        if (this.refuseForget !== null) throw this.refuseForget;
        // The same cancel as `link_abandon`: forgetting must not wait on a stuck link.
        for (const h of this.held.splice(0)) h.refuse();
        this.channel = null;
        this.paired = null;
        this.previous = null;
        return null;
      default:
        throw `unanswered link command: ${cmd}`;
    }
  }

  private handlePhone(cmd: string): unknown {
    this.calls.push(cmd);
    switch (cmd) {
      case "phone_lock_state":
        if (this.refuseLockState !== null) throw this.refuseLockState;
        return { ...this.lock };
      case "phone_unlock": {
        if (this.refuseUnlock !== null) {
          const why = this.refuseUnlock;
          this.refuseUnlock = null;
          throw why;
        }
        this.lock = { ...this.lock, locked: false };
        return { ...this.lock };
      }
      default:
        throw `unanswered phone command: ${cmd}`;
    }
  }

  private hold(linkId: string | null, finish: () => unknown): Promise<unknown> {
    return new Promise((resolve, reject) => {
      this.held.push({
        linkId,
        finish: () => resolve(finish()),
        refuse: () => reject(ABANDONED),
      });
    });
  }

  /**
   * Lets every held call finish as if the link had only been slow, and stops
   * holding. The webview's native queue is module-wide, so a spec must not leave
   * a call stuck when it ends, passing or failing.
   */
  releaseHeld(): void {
    this.holdCalls.clear();
    for (const h of this.held.splice(0)) h.finish();
  }

  get live(): boolean {
    return this.channel !== null;
  }

  /** The id `link_open` handed out for the link now open; `null` with none open. */
  get liveId(): string | null {
    return this.linkId;
  }

  /** One app frame from the desktop, as the channel delivers a raw body. */
  deliver(frame: Uint8Array): void {
    this.post(frame.slice().buffer);
  }

  /** The channel's last message; nothing follows it. */
  end(last: LinkEnd): void {
    this.post(last);
    this.channel = null;
  }

  private internals(): Internals {
    return (window as unknown as { __TAURI_INTERNALS__: Internals })
      .__TAURI_INTERNALS__;
  }

  private post(message: unknown): void {
    if (this.channel === null) throw new Error("no link is open");
    this.internals().runCallback(this.channel, {
      message,
      index: this.index++,
    });
  }
}
