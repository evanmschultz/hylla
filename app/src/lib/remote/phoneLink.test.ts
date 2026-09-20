// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(async (_cmd: string, _args?: unknown) => null),
  listen: vi.fn(async (_event: string, _handler?: unknown) => () => {}),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

import {
  REMOTE_CONNECTIONS_EVENT,
  REMOTE_PAUSED_EVENT,
  tauriPhoneLinkClient,
} from "./phoneLink";

afterEach(() => {
  tauri.invoke.mockClear();
  tauri.listen.mockClear();
});

/**
 * The names are the contract with `src-tauri/src/lib.rs`, which asserts the
 * same literals on its own side. Nothing else fails when one end is renamed:
 * a listener on a name nobody emits is silent, which is what a dot showing a
 * stale pause looks like.
 */
describe("the phone-link client's wire names", () => {
  it("subscribes to the exact event names the desktop emits", async () => {
    await tauriPhoneLinkClient.onConnections(() => {});
    await tauriPhoneLinkClient.onPaused(() => {});

    expect(tauri.listen.mock.calls.map((c) => c[0])).toEqual([
      "hylla:remote-connections",
      "hylla:remote-paused",
    ]);
    expect([REMOTE_CONNECTIONS_EVENT, REMOTE_PAUSED_EVENT]).toEqual([
      "hylla:remote-connections",
      "hylla:remote-paused",
    ]);
  });

  it("calls the exact commands the desktop registers", async () => {
    await tauriPhoneLinkClient.connections();
    await tauriPhoneLinkClient.paused();
    await tauriPhoneLinkClient.setPaused(true);

    expect(tauri.invoke.mock.calls).toEqual([
      ["remote_connections"],
      ["remote_paused"],
      ["remote_set_paused", { paused: true }],
    ]);
  });
});
