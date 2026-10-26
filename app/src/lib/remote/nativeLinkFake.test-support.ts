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

export class FakeNativeLink {
  readonly opened: string[] = [];
  readonly sent: Uint8Array[] = [];
  readonly calls: string[] = [];
  /** Every `link_pair` argument object, in order. */
  readonly pairs: unknown[] = [];
  closes = 0;
  /** The pinned desktop `link_status` reports; `link_pair` sets it, `link_forget` clears it. */
  paired: FakePaired | null = null;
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
  private index = 0;

  /** The `mockIPC` handler for `link_*` and `phone_*`; `undefined` for any other command. */
  handle(cmd: string, args: unknown): unknown {
    if (cmd.startsWith("phone_")) return this.handlePhone(cmd);
    if (!cmd.startsWith("link_")) return undefined;
    this.calls.push(cmd);
    switch (cmd) {
      case "link_open": {
        // The native gate refuses before any socket, whatever the webview shows.
        if (this.lock.locked) {
          throw {
            kind: "locked",
            message: "the phone is locked; unlock it to reach the desktop",
          } satisfies FakeLinkError;
        }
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
        this.index = 0;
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
        this.sent.push(Uint8Array.from(args));
        this.onSend?.(Uint8Array.from(args));
        return null;
      }
      case "link_close":
        if ((args as { linkId: string }).linkId === this.linkId) {
          this.closes += 1;
          this.channel = null;
          this.linkId = null;
        }
        return null;
      case "link_status":
        if (this.refuseStatus !== null) throw this.refuseStatus;
        return this.paired;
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
        this.paired = this.pairAnswer;
        return this.paired;
      }
      case "link_pair_cancel":
        this.cancelPair?.();
        this.cancelPair = null;
        return null;
      case "link_forget":
        if (this.refuseForget !== null) throw this.refuseForget;
        this.channel = null;
        this.paired = null;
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

  get live(): boolean {
    return this.channel !== null;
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
