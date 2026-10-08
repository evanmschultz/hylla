// @vitest-environment node

/**
 * The phone's link client against the REAL desktop `/rpc`. Run only by
 * `app/src-tauri/src/modules/remote/link_contract.rs`, which starts the desktop, pairs a
 * phone and names the bridge to it in `HYLLA_DESKTOP_RPC_BRIDGE`.
 */

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { BridgedNativeLink } from "./bridgedNativeLink.test-support";
import { CONTRACT, openRpc, runContract } from "./desktopContract.test-support";

// Node's own WebSocket reaches the bridge, and jsdom's `Event` breaks its
// dispatch; Tauri's IPC mock only needs `window` to be the global object.
(globalThis as { window?: unknown }).window ??= globalThis;

const bridge = process.env.HYLLA_DESKTOP_RPC_BRIDGE;

afterEach(() => {
  clearMocks();
});

describe("the real desktop against the desktop's contract", () => {
  it("answers the phone's link client as the contract says", async () => {
    if (bridge === undefined) {
      throw new Error(
        "HYLLA_DESKTOP_RPC_BRIDGE is unset: this spec is run by app/src-tauri/src/modules/remote/link_contract.rs",
      );
    }
    const link = new BridgedNativeLink(bridge);
    mockIPC((cmd, args) => link.handle(cmd, args));

    const rpc = await openRpc();
    const got = await runContract(rpc);
    rpc.close();

    expect(got).toEqual(CONTRACT);
  });
});
