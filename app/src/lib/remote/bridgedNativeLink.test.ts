// @vitest-environment jsdom

import { afterEach, expect, it, vi } from "vitest";
import { BridgedNativeLink } from "./bridgedNativeLink.test-support";

class BridgeSocket extends EventTarget {
  static opened: BridgeSocket[] = [];
  binaryType = "";
  closed = false;
  constructor(_url: string) {
    super();
    BridgeSocket.opened.push(this);
  }
  close() {
    this.closed = true;
  }
  sent: Uint8Array[] = [];
  send(frame: Uint8Array) {
    this.sent.push(frame);
  }
  say(data: unknown) {
    this.dispatchEvent(
      new MessageEvent("message", { data: JSON.stringify(data) }),
    );
  }
}

afterEach(() => {
  vi.unstubAllGlobals();
  BridgeSocket.opened = [];
});

it("the desktop bridge sends on a successful replacement and ignores the old close", async () => {
  vi.stubGlobal("WebSocket", BridgeSocket);
  const bridge = new BridgedNativeLink("ws://127.0.0.1:1234");
  const first = bridge.handle("link_open", {
    path: "/rpc",
    channel: { id: 1 },
  });
  BridgeSocket.opened[0].say({ kind: "open", max_frame: 1024 });
  const old = (await first) as { link_id: string };
  const second = bridge.handle("link_open", {
    path: "/rpc",
    channel: { id: 2 },
  });
  expect(BridgeSocket.opened[0].closed).toBe(true);
  BridgeSocket.opened[1].say({ kind: "open", max_frame: 1024 });
  const current = (await second) as { link_id: string };
  expect(current.link_id).not.toBe(old.link_id);
  bridge.handle("link_close", { linkId: old.link_id });
  const frame = Uint8Array.from([1, 2, 3]);
  bridge.handle("link_send", frame);
  expect(BridgeSocket.opened[1].sent).toEqual([frame]);
  expect(BridgeSocket.opened[1].closed).toBe(false);
  bridge.handle("link_close", { linkId: current.link_id });
  expect(BridgeSocket.opened[1].closed).toBe(true);
});

it("the desktop bridge drops its old socket before an admitted replacement fails", async () => {
  vi.stubGlobal("WebSocket", BridgeSocket);
  const bridge = new BridgedNativeLink("ws://127.0.0.1:1234");
  const first = bridge.handle("link_open", {
    path: "/rpc",
    channel: { id: 1 },
  });
  BridgeSocket.opened[0].say({ kind: "open", max_frame: 1024 });
  await first;
  const second = Promise.resolve(
    bridge.handle("link_open", { path: "/rpc", channel: { id: 2 } }),
  );
  expect(BridgeSocket.opened[0].closed).toBe(true);
  expect(() => bridge.handle("link_send", Uint8Array.from([1]))).toThrow(
    "no link is open",
  );
  const refused = expect(second).rejects.toEqual({
    kind: "unreachable",
    message: "replacement failed",
  });
  BridgeSocket.opened[1].say({
    kind: "unreachable",
    message: "replacement failed",
  });
  await refused;
  expect(BridgeSocket.opened[0].closed).toBe(true);
  expect(() => bridge.handle("link_send", Uint8Array.from([1]))).toThrow(
    "no link is open",
  );
});
