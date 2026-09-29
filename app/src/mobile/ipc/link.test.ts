// @vitest-environment jsdom

import type { SocketEventMap, WebSocketLike } from "@/lib/remote/connection";
import { createRpcClient } from "@/lib/remote/rpcClient";
import {
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "@/lib/remote/rpcFrames";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import * as shim from "./core";
import { installRpcLink } from "./link";
import {
  forgetDesktopListeners,
  RemoteNotConnected,
  setRemoteInvoker,
} from "./routes";

afterEach(() => {
  setRemoteInvoker(null);
  forgetDesktopListeners();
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

  describe("a desktop listener outlives the link it was made on", () => {
    const OWNER = "hylla:terminal-owner";
    const HANDLER = 7;

    function linked(pair: ReturnType<typeof socketPair>) {
      const heard: [number, unknown][] = [];
      installRpcLink(
        createRpcClient(pair.socket, {
          runCallback: (id, data) => heard.push([id, data]),
        }),
      );
      return heard;
    }

    function answer(pair: ReturnType<typeof socketPair>, value: unknown) {
      const call = pair.sent[pair.sent.length - 1];
      pair.fire("message", {
        data: encodeDesktopFrame({ kind: "OK_JSON", id: call.id, value })
          .buffer,
      });
    }

    function emit(pair: ReturnType<typeof socketPair>) {
      pair.fire("message", {
        data: encodeDesktopFrame({
          kind: "EVENT",
          handler: HANDLER,
          event: OWNER,
          id: 1,
          payload: { pty: 1 },
        }).buffer,
      });
    }

    const argsOf = (f: PhoneFrame | undefined) =>
      f?.kind === "CALL" ? f.args : undefined;
    const listens = (pair: ReturnType<typeof socketPair>) =>
      pair.sent.filter((f) => f.cmd === "plugin:event|listen").map(argsOf);

    it("hears the owner event again after the link drops and comes back", async () => {
      const first = socketPair();
      linked(first);
      const id = shim.invoke<number>("plugin:event|listen", {
        event: OWNER,
        handler: HANDLER,
      });
      answer(first, 41);
      await id;
      first.fire("close", { code: 1006, reason: "" });

      const second = socketPair();
      const heard = linked(second);
      expect(listens(second)).toEqual([{ event: OWNER, handler: HANDLER }]);
      answer(second, 42);
      emit(second);
      expect(heard.map(([h]) => h)).toEqual([HANDLER]);
    });

    /**
     * A desktop that breaks the protocol ends the link exactly as a drop does,
     * and the phone redials the same way; the next link's re-registration
     * answers a listen that link ended, as it does for a drop. Counted as the
     * desktop refusing the listen instead, the listener is forgotten and no
     * later link ever hears that event again.
     */
    it("a listen in flight when the desktop breaks the protocol is heard on the next link", async () => {
      const first = socketPair();
      linked(first);
      const listening = shim
        .invoke<number>("plugin:event|listen", {
          event: OWNER,
          handler: HANDLER,
        })
        .catch((e: unknown) => e);
      first.fire("message", {
        data: encodeDesktopFrame({ kind: "OK_JSON", id: 999, value: null })
          .buffer,
      });
      await listening;

      const second = socketPair();
      const heard = linked(second);
      expect(listens(second)).toEqual([{ event: OWNER, handler: HANDLER }]);
      answer(second, 42);
      emit(second);
      expect(heard.map(([h]) => h)).toEqual([HANDLER]);
    });

    // The same for a listen the new link is still re-registering when the
    // desktop breaks the protocol on it.
    it("a re-registration the desktop's protocol break ended is made again on the link after", async () => {
      const first = socketPair();
      linked(first);
      const listening = shim.invoke<number>("plugin:event|listen", {
        event: OWNER,
        handler: HANDLER,
      });
      answer(first, 41);
      await listening;
      first.fire("close", { code: 1006, reason: "" });

      const second = socketPair();
      linked(second);
      expect(listens(second)).toEqual([{ event: OWNER, handler: HANDLER }]);
      second.fire("message", {
        data: encodeDesktopFrame({ kind: "OK_JSON", id: 999, value: null })
          .buffer,
      });
      await new Promise((r) => setTimeout(r, 0));

      const third = socketPair();
      const heard = linked(third);
      expect(listens(third)).toEqual([{ event: OWNER, handler: HANDLER }]);
      answer(third, 43);
      emit(third);
      expect(heard.map(([h]) => h)).toEqual([HANDLER]);
    });

    it("a listen made while the link is down reaches the desktop once it is up", async () => {
      const id = await shim.invoke<number>("plugin:event|listen", {
        event: OWNER,
        handler: HANDLER,
      });
      expect(typeof id).toBe("number");

      const pair = socketPair();
      const heard = linked(pair);
      expect(listens(pair)).toEqual([{ event: OWNER, handler: HANDLER }]);
      answer(pair, 5);
      emit(pair);
      expect(heard.map(([h]) => h)).toEqual([HANDLER]);
    });

    it("an unlisten after a reconnect removes the listener on the new link", async () => {
      const first = socketPair();
      linked(first);
      const listening = shim.invoke<number>("plugin:event|listen", {
        event: OWNER,
        handler: HANDLER,
      });
      answer(first, 41);
      const id = await listening;
      first.fire("close", { code: 1006, reason: "" });

      const second = socketPair();
      linked(second);
      answer(second, 42);
      await new Promise((r) => setTimeout(r, 0));
      const off = shim.invoke("plugin:event|unlisten", {
        event: OWNER,
        eventId: id,
      });
      const unlisten = second.sent.find(
        (f) => f.cmd === "plugin:event|unlisten",
      );
      expect(argsOf(unlisten)).toEqual({ event: OWNER, eventId: 42 });
      answer(second, null);
      await off;

      const third = socketPair();
      linked(third);
      expect(listens(third)).toEqual([]);
    });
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
