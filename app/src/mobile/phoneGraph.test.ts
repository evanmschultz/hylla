// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { RemoteNotConnected } from "./ipc/routes";

afterEach(() => clearMocks());

/**
 * The phone's specs are only evidence about the phone if they run the graph the
 * phone build ships, where every import of Tauri's core — the app's own and the
 * Tauri packages' — lands on the IPC shim.
 */
describe("the phone specs' module graph", () => {
  it("routes the app's invoke and the event package's through the shim", async () => {
    const reached: string[] = [];
    mockIPC((cmd) => {
      reached.push(cmd);
      return 1;
    });

    // Control: a command that is the phone's own reaches its runtime.
    await invoke("plugin:store|load", { path: "x.json" });
    // A desktop command with no link is refused by name, never sent locally.
    const refused = await invoke("get_launch_dir").catch((e: unknown) => e);
    // `listen` imports core itself; a desktop event waits for the link.
    await listen("pty://output", () => {});

    expect(refused).toBeInstanceOf(RemoteNotConnected);
    expect(reached).toEqual(["plugin:store|load"]);
  });
});
