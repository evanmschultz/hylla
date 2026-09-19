/**
 * The phone's native `link_*` commands as the webview sees them, for `mockIPC`:
 * `link_open` hands back a channel that carries raw frames then one end
 * message, and `link_send` takes one raw frame. What reaches `sent` is exactly
 * what the native side would seal.
 */

import type { LinkEnd } from "./nativeLink";

type Internals = { runCallback(id: number, data: unknown): void };

/** `Paired` in `mobile/src-tauri/src/link_commands.rs`. */
export type FakePaired = { host: string; fingerprint: string };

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
  /** Set to make the next `link_pair` reject with this message. */
  refusePair: string | null = null;
  /** Set to make the next `link_open` reject with this message. */
  refuseOpen: string | null = null;
  /** Runs on every `link_send`, after it is recorded. */
  onSend: ((frame: Uint8Array) => void) | null = null;
  private channel: number | null = null;
  private index = 0;

  /** The `mockIPC` handler for `link_*`; `undefined` for any other command. */
  handle(cmd: string, args: unknown): unknown {
    if (!cmd.startsWith("link_")) return undefined;
    this.calls.push(cmd);
    switch (cmd) {
      case "link_open": {
        if (this.refuseOpen !== null) {
          const why = this.refuseOpen;
          this.refuseOpen = null;
          throw why;
        }
        const a = args as { path: string; channel: { id: number } };
        this.opened.push(a.path);
        this.channel = a.channel.id;
        this.index = 0;
        return null;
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
        this.closes += 1;
        this.channel = null;
        return null;
      case "link_status":
        return this.paired;
      case "link_pair": {
        this.pairs.push(args);
        if (this.refusePair !== null) {
          const why = this.refusePair;
          this.refusePair = null;
          throw why;
        }
        this.paired = this.pairAnswer;
        return this.paired;
      }
      case "link_forget":
        this.channel = null;
        this.paired = null;
        return null;
      default:
        throw `unanswered link command: ${cmd}`;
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

  private post(message: unknown): void {
    if (this.channel === null) throw new Error("no link is open");
    const internals = (window as unknown as { __TAURI_INTERNALS__: Internals })
      .__TAURI_INTERNALS__;
    internals.runCallback(this.channel, { message, index: this.index++ });
  }
}
