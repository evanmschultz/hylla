// @vitest-environment jsdom

import { desktopSocket as socketPair } from "@/lib/remote/desktopSocket.test-support";
import { SHIPPED_MAX_FRAME } from "@/lib/remote/frameBound.test-support";
import { linkStatus } from "@/lib/remote/linkStatus";
import { openNativeLink } from "@/lib/remote/nativeLink";
import {
  BAD_PACE,
  FakeNativeLink,
  LINK_PACE_HEADER,
  watchLinkIdHeaders,
} from "@/lib/remote/nativeLinkFake.test-support";
import { createRpcClient, RemoteError } from "@/lib/remote/rpcClient";
import { decodePhoneFrame, type PhoneFrame } from "@/lib/remote/rpcFrames";
import type { InvokeArgs, InvokeOptions } from "@tauri-apps/api/core";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as shim from "./core";
import { installRpcLink } from "./link";
import {
  forgetDesktopListeners,
  isLinkFailure,
  neverSent,
  RemoteNotConnected,
  setRemoteInvoker,
} from "./routes";

/** The bound a real link's ADMIT declares, as the desktop ships it. */
const BOUND = { maxFrame: SHIPPED_MAX_FRAME };

afterEach(() => {
  setRemoteInvoker(null);
  forgetDesktopListeners();
  clearMocks();
});

describe("mobile rpc link", () => {
  it("routes the shim's desktop commands over the link and refuses them once it closes", async () => {
    // The OS plugin is the phone's own, answered at the IPC boundary.
    mockIPC((cmd) => {
      if (cmd === "plugin:os|platform") return "ios";
      throw new Error(`the phone's IPC was asked for ${cmd}`);
    });
    const { socket, sent, fire, answer } = socketPair();
    installRpcLink(createRpcClient(socket, BOUND));

    const dir = shim.invoke<string>("get_launch_dir");
    expect(await shim.invoke("plugin:os|platform")).toBe("ios");
    expect(sent.map((f) => f.cmd)).toEqual(["get_launch_dir"]);
    answer("/home");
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
          ...BOUND,
          runCallback: (id, data) => heard.push([id, data]),
        }),
      );
      return heard;
    }

    function answer(pair: ReturnType<typeof socketPair>, value: unknown) {
      pair.answer(value);
    }

    function emit(pair: ReturnType<typeof socketPair>) {
      pair.deliver({
        kind: "EVENT",
        handler: HANDLER,
        event: OWNER,
        id: 1,
        payload: { pty: 1 },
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
      first.deliver({ kind: "OK_JSON", id: 999, value: null });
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
      second.deliver({ kind: "OK_JSON", id: 999, value: null });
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

    /**
     * The desktop drops a connection's listeners with the connection, so an
     * unlisten the link dropped under has done what it was for. Rejected, it
     * reaches a caller that cannot hear it: Tauri's `UnlistenFn` is typed
     * `() => void`, and its promise goes unhandled.
     */
    it("an unlisten in flight when the link drops resolves, and the next link does not listen again", async () => {
      const first = socketPair();
      linked(first);
      const listening = shim.invoke<number>("plugin:event|listen", {
        event: OWNER,
        handler: HANDLER,
      });
      answer(first, 41);
      const id = await listening;
      const off = shim
        .invoke("plugin:event|unlisten", { event: OWNER, eventId: id })
        .then(
          () => "resolved",
          (e: unknown) => e,
        );
      first.fire("error", new Error("the phone slept"));
      expect(await off).toBe("resolved");

      const second = socketPair();
      linked(second);
      expect(listens(second)).toEqual([]);
    });

    /**
     * A listener the desktop refused on a new link is gone from the phone, so
     * its caller's later unlisten has nothing to remove. Sent on, it would
     * name the phone's own id to a desktop that numbers its listeners apart —
     * possibly removing another of this connection's — or, with the link
     * down, reject a caller that only meant to stop listening.
     */
    it("an unlisten of a listener the desktop refused sends nothing and resolves", async () => {
      const id = await shim.invoke<number>("plugin:event|listen", {
        event: OWNER,
        handler: HANDLER,
      });
      const pair = socketPair();
      const logged = vi.spyOn(console, "error").mockImplementation(() => {});
      linked(pair);
      pair.refuse(`event name ${OWNER} is not one this desktop serves`);
      await new Promise((r) => setTimeout(r, 0));
      logged.mockRestore();

      const up = await shim
        .invoke("plugin:event|unlisten", { event: OWNER, eventId: id })
        .then(
          () => "resolved",
          (e: unknown) => e,
        );
      pair.fire("close", { code: 1006, reason: "" });
      const down = await shim
        .invoke("plugin:event|unlisten", { event: OWNER, eventId: id })
        .then(
          () => "resolved",
          (e: unknown) => e,
        );

      expect([up, down]).toEqual(["resolved", "resolved"]);
      expect(pair.sent.map((f) => f.cmd)).toEqual(["plugin:event|listen"]);
    });
  });

  it("a closing old link never clears a newer link's invoker", async () => {
    // The runtime the clients answer through; no command reaches it.
    mockIPC((cmd) => {
      throw new Error(`the phone's IPC was asked for ${cmd}`);
    });
    const old = socketPair();
    const fresh = socketPair();
    installRpcLink(createRpcClient(old.socket, BOUND));
    installRpcLink(createRpcClient(fresh.socket, BOUND));

    old.fire("close", { code: 1006, reason: "" });
    void shim.invoke("get_launch_dir").catch(() => {});
    expect(fresh.sent.map((f) => f.cmd)).toEqual(["get_launch_dir"]);
  });

  // The native side keeps its cover beat going after any frame not marked
  // quiet, so a timer's call left unmarked keeps it going for ever.
  it("a call no key press makes reaches the native link marked quiet, and a typed one does not", async () => {
    const native = new FakeNativeLink();
    mockIPC((cmd, args) => {
      const answered = native.handle(cmd, args);
      if (answered === undefined) throw `unexpected IPC command: ${cmd}`;
      return answered;
    });
    watchLinkIdHeaders();
    const socket = openNativeLink("/rpc");
    await new Promise((r) => setTimeout(r, 0));
    const client = createRpcClient(socket, BOUND);
    installRpcLink(client);

    const calls: [string, InvokeArgs?, InvokeOptions?][] = [
      ["hylla_kanban_board_mark"],
      ["hylla_kanban_board_since", { request: { at: 0 } }],
      ["hylla_workflow_events", { after: "0" }],
      ["pty_pause", { id: 1 }],
      ["pty_resume", { id: 1 }],
      ["remote_sessions"],
      ["hylla_graph_head", { scope: null }],
      [
        "pty_write",
        Uint8Array.from([104, 105]),
        { headers: { "x-pty-id": "1" } },
      ],
      ["hylla_draft_save", { request: { text: "hi" } }],
      ["hylla_card_comment", { request: { text: "hi" } }],
      ["hylla_kanban_card", { cardId: "c1" }],
    ];
    for (const [cmd, args, options] of calls)
      void shim.invoke(cmd, args, options).catch(() => {});
    await new Promise((r) => setTimeout(r, 0));

    const paced = native.sent.map((frame, i) => [
      decodePhoneFrame(frame, SHIPPED_MAX_FRAME).cmd,
      native.sendPaces[i],
    ]);
    expect(paced).toEqual([
      ["hylla_kanban_board_mark", "quiet"],
      ["hylla_kanban_board_since", "quiet"],
      ["hylla_workflow_events", "quiet"],
      ["pty_pause", "quiet"],
      ["pty_resume", "quiet"],
      ["remote_sessions", "quiet"],
      ["hylla_graph_head", "quiet"],
      ["pty_write", null],
      ["hylla_draft_save", null],
      ["hylla_card_comment", null],
      ["hylla_kanban_card", null],
    ]);
    client.close();
    await new Promise((r) => setTimeout(r, 0));
  });

  // Pins what the page sees today when the native side refuses a send's pace.
  // The webview only ever sends `quiet`, so the header is rewritten on its way
  // to the fake, as a native side that knows another value would read it.
  it("a send the native side refuses as bad-pace fails its call as a dropped link and ends the link", async () => {
    const native = new FakeNativeLink();
    mockIPC((cmd, args) => {
      const answered = native.handle(cmd, args);
      if (answered === undefined) throw `unexpected IPC command: ${cmd}`;
      return answered;
    });
    watchLinkIdHeaders();
    type Invoke = (
      cmd: string,
      args: unknown,
      options?: { headers?: HeadersInit },
    ) => Promise<unknown>;
    const internals = (
      window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
    ).__TAURI_INTERNALS__;
    const watched = internals.invoke;
    internals.invoke = (cmd, args, options) => {
      if (cmd !== "link_send") return watched(cmd, args, options);
      const headers = new Headers(options?.headers);
      if (headers.has(LINK_PACE_HEADER)) headers.set(LINK_PACE_HEADER, "loud");
      return watched(cmd, args, { ...options, headers });
    };
    const socket = openNativeLink("/rpc");
    await new Promise((r) => setTimeout(r, 0));
    const client = createRpcClient(socket, BOUND);
    installRpcLink(client);

    let outcome: unknown = "pending";
    shim.invoke("hylla_kanban_board_mark").then(
      (v: unknown) => {
        outcome = { resolved: v };
      },
      (e: unknown) => {
        outcome = e;
      },
    );
    await new Promise((r) => setTimeout(r, 0));

    expect(native.sendPaces).toEqual(["loud"]);
    expect(native.sent, "a refused send writes nothing").toEqual([]);
    expect(outcome).toBeInstanceOf(RemoteError);
    const err = outcome as RemoteError;
    // The native kind does not reach the caller: it reads as a dropped link.
    expect({
      kind: err.kind,
      unsent: err.unsent,
      close: err.close,
    }).toEqual({ kind: "disconnected", unsent: false, close: undefined });
    expect(err.message).toBe(
      `link to the computer failed: send failed: ${BAD_PACE.message}`,
    );
    expect(isLinkFailure(err)).toBe(true);
    expect(neverSent(err)).toBe(false);

    // The page's link is gone; the native link it held is left open.
    expect(client.closed).toBe(true);
    expect(linkStatus()).toBe("lost");
    expect(native.live).toBe(true);
    expect(native.closes).toBe(0);
    const next = await shim
      .invoke("hylla_kanban_card", { cardId: "c1" })
      .catch((e: unknown) => e);
    expect(next).toBeInstanceOf(RemoteNotConnected);
  });
});
