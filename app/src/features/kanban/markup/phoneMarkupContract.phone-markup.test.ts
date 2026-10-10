// @vitest-environment node

/**
 * The phone's markup client against the REAL markup commands. Run only by
 * `mobile/src-tauri/src/markup_contract.rs`, which builds the phone's shipped
 * composition and names the bridge to its IPC in `HYLLA_PHONE_MARKUP_BRIDGE`.
 */

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { CONTRACT, runContract } from "./phoneMarkupContract.test-support";

// Tauri's IPC mock only needs `window` to be the global object.
(globalThis as { window?: unknown }).window ??= globalThis;

const bridge = process.env.HYLLA_PHONE_MARKUP_BRIDGE;

afterEach(() => {
  clearMocks();
});

/** One webview call carried to the real command, answered as Tauri would. */
async function relay(
  cmd: string,
  args: unknown,
  options?: { headers?: Record<string, string> },
): Promise<unknown> {
  const raw = args instanceof Uint8Array ? args : null;
  const res = await fetch(bridge as string, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      cmd,
      args: raw === null ? (args ?? null) : null,
      bytes: raw === null ? null : Array.from(raw),
      headers: options?.headers ?? {},
    }),
  });
  const said = (await res.json()) as
    | { ok: unknown }
    | { bytes: number[] }
    | { err: unknown };
  if ("err" in said) throw said.err;
  if ("bytes" in said) return new Uint8Array(said.bytes).buffer;
  return said.ok;
}

describe("the real phone commands against the phone's markup contract", () => {
  it("answer the phone's markup client as the contract says", async () => {
    if (bridge === undefined) {
      throw new Error(
        "HYLLA_PHONE_MARKUP_BRIDGE is unset: this spec is run by mobile/src-tauri/src/markup_contract.rs",
      );
    }
    mockIPC(() => {
      throw "every call is relayed to the real commands";
    });
    const internals = (
      window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown, options?: unknown) => unknown;
        };
      }
    ).__TAURI_INTERNALS__;
    internals.invoke = (cmd, args, options) =>
      relay(cmd, args, options as { headers?: Record<string, string> });

    expect(await runContract()).toEqual(CONTRACT);
  });
});
