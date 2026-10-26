/**
 * The phone's native `link_*` commands, for `mockIPC`, carried to a real sealed
 * link. The gated Rust tier holds the phone's sealed client to the real
 * desktop and relays its app frames over a loopback WebSocket at `url`; text
 * messages carry what the native side reports: `{kind: "open", max_frame}`
 * once the handshake is done, a `LinkCommandError` if it failed, then the
 * link's end.
 */

type Internals = { runCallback(id: number, data: unknown): void };

function internals(): Internals {
  return (window as unknown as { __TAURI_INTERNALS__: Internals })
    .__TAURI_INTERNALS__;
}

async function bytes(data: unknown): Promise<ArrayBuffer> {
  if (data instanceof Blob) return data.arrayBuffer();
  // Copied into this realm, so the native link's `instanceof` holds.
  return new Uint8Array(data as ArrayBuffer).slice().buffer;
}

export class BridgedNativeLink {
  private socket: WebSocket | null = null;
  private linkId: string | null = null;
  private nextLinkId = 0;

  constructor(private readonly url: string) {}

  /** The `mockIPC` handler for `link_*`; anything else is refused. */
  handle(cmd: string, args: unknown): unknown {
    switch (cmd) {
      case "link_open":
        return this.open(args as { path: string; channel: { id: number } });
      case "link_send":
        if (!(args instanceof Uint8Array)) {
          throw "link_send takes the frame as a raw byte body";
        }
        if (this.socket === null) throw "no link is open";
        this.socket.send(Uint8Array.from(args));
        return null;
      case "link_close":
        if ((args as { linkId: string }).linkId === this.linkId) {
          this.socket?.close();
          this.socket = null;
          this.linkId = null;
        }
        return null;
      default:
        throw `unanswered command: ${cmd}`;
    }
  }

  private open({
    path,
    channel,
  }: {
    path: string;
    channel: { id: number };
  }): Promise<{ link_id: string; max_frame: unknown }> {
    this.socket?.close();
    this.socket = null;
    this.linkId = null;
    const linkId = String(this.nextLinkId++);
    const socket = new WebSocket(`${this.url}${path}`);
    socket.binaryType = "arraybuffer";
    let index = 0;
    // One chain, so frames reach the channel in the order they arrived.
    let delivered: Promise<void> = Promise.resolve();
    const post = (message: unknown) =>
      internals().runCallback(channel.id, { message, index: index++ });
    return new Promise((resolve, reject) => {
      socket.addEventListener("message", (ev: MessageEvent) => {
        if (typeof ev.data !== "string") {
          delivered = delivered.then(async () => post(await bytes(ev.data)));
          return;
        }
        const said = JSON.parse(ev.data) as {
          kind: string;
          max_frame?: unknown;
        };
        if (said.kind === "open") {
          this.socket?.close();
          this.socket = socket;
          this.linkId = linkId;
          // What `link_open` answers: the bound the desktop sealed in ADMIT.
          resolve({ link_id: linkId, max_frame: said.max_frame });
        } else if (this.socket !== socket) {
          reject(said);
        } else {
          delivered = delivered.then(() => post(said));
        }
      });
      socket.addEventListener("error", () =>
        reject({
          kind: "unreachable",
          message: `the bridge at ${this.url} did not answer`,
        }),
      );
    });
  }
}
