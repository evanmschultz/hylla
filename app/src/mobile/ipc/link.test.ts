// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import type { SocketEventMap, WebSocketLike } from "@/lib/remote/connection";
import { createRpcClient } from "@/lib/remote/rpcClient";
import {
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "@/lib/remote/rpcFrames";
import * as shim from "./core";
import { installRpcLink } from "./link";
import { RemoteNotConnected, setRemoteInvoker } from "./routes";

afterEach(() => {
  setRemoteInvoker(null);
  clearMocks();
});

function socketPair() {
  const sent: PhoneFrame[] = [];
  const on: Partial<Record<keyof SocketEventMap, (ev: never) => void>> = {};
  const socket: WebSocketLike = {
    url: "ws://desktop.test/rpc",
    binaryType: "blob",
    addEventListener(type, fn) {
      on[type] = fn as (ev: never) => void;
    },
    send: (data) => sent.push(decodePhoneFrame(data)),
    close() {},
  };
  const fire = <K extends keyof SocketEventMap>(k: K, ev: SocketEventMap[K]) =>
    (on[k] as ((e: SocketEventMap[K]) => void) | undefined)?.(ev);
  return { socket, sent, fire };
}

describe("mobile rpc link", () => {
  it("routes the shim's desktop commands over the link and refuses them once it closes", async () => {
    mockIPC(() => "local");
    const { socket, sent, fire } = socketPair();
    installRpcLink(createRpcClient(socket));

    const dir = shim.invoke<string>("get_launch_dir");
    expect(await shim.invoke("plugin:os|platform")).toBe("local");
    expect(sent.map((f) => f.cmd)).toEqual(["get_launch_dir"]);
    fire("message", {
      data: encodeDesktopFrame({
        kind: "OK_JSON",
        id: sent[0].id,
        value: "/home",
      }).buffer,
    });
    expect(await dir).toBe("/home");

    fire("close", { code: 1006, reason: "" });
    const err = await shim.invoke("pty_open").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(RemoteNotConnected);
  });

  it("a closing old link never clears a newer link's invoker", async () => {
    mockIPC(() => "local");
    const old = socketPair();
    const fresh = socketPair();
    installRpcLink(createRpcClient(old.socket));
    installRpcLink(createRpcClient(fresh.socket));

    old.fire("close", { code: 1006, reason: "" });
    void shim.invoke("get_launch_dir").catch(() => {});
    expect(fresh.sent.map((f) => f.cmd)).toEqual(["get_launch_dir"]);
  });
});
