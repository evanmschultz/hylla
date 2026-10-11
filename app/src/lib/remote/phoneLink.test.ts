// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  REMOTE_CONNECTIONS_EVENT,
  REMOTE_PAUSED_EVENT,
  tauriPhoneLinkClient,
} from "./phoneLink";

/** Every command the webview sent over Tauri IPC, with its arguments. */
let calls: [string, unknown][] = [];

beforeEach(() => {
  calls = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "remote_connections") return [];
      if (cmd === "remote_paused") return false;
      if (cmd === "remote_set_paused") return true;
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
});

afterEach(() => {
  clearMocks();
});

/**
 * The names are the contract with `src-tauri/src/lib.rs`, which asserts the
 * same literals on its own side. Nothing else fails when one end is renamed:
 * a listener on a name nobody emits is silent, which is what a dot showing a
 * stale pause looks like.
 */
describe("the phone-link client's wire names", () => {
  it("hears the exact event names the desktop emits", async () => {
    const connections: unknown[] = [];
    const paused: boolean[] = [];
    const stops = [
      await tauriPhoneLinkClient.onConnections((live) =>
        connections.push(live),
      ),
      await tauriPhoneLinkClient.onPaused((now) => paused.push(now)),
    ];
    const row = { connection: 7, deviceId: "d-1", label: "phone" };

    await emit("hylla:remote-connections", [row]);
    await emit("hylla:remote-paused", true);
    for (const stop of stops) stop();
    // Heard nothing once stopped: the handle is the real unlisten.
    await emit("hylla:remote-paused", false);

    expect({ connections, paused }).toEqual({
      connections: [[row]],
      paused: [true],
    });
    expect([REMOTE_CONNECTIONS_EVENT, REMOTE_PAUSED_EVENT]).toEqual([
      "hylla:remote-connections",
      "hylla:remote-paused",
    ]);
  });

  it("calls the exact commands the desktop registers and returns their answers", async () => {
    const answers = [
      await tauriPhoneLinkClient.connections(),
      await tauriPhoneLinkClient.paused(),
      await tauriPhoneLinkClient.setPaused(true),
    ];

    expect({ calls, answers }).toEqual({
      calls: [
        ["remote_connections", {}],
        ["remote_paused", {}],
        ["remote_set_paused", { paused: true }],
      ],
      answers: [[], false, true],
    });
  });
});
