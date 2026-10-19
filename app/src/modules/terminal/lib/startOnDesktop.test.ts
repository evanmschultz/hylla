// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";

// The Tauri bridge is the boundary: the computer's own refusal of `pty_open`
// is held to its words by `desktopContract`.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd) => {
    if (cmd === "pty_open") {
      throw '"pty_open" is not declared in Settings > Pairing > What the phone may start';
    }
    throw new Error(`the start asked for ${cmd}`);
  });
});

import { forgetDesktopName, keepDesktopName } from "./desktopName";
import { StartRefused, startOnDesktop } from "./startOnDesktop";

const request = {
  cols: 80,
  rows: 24,
  cwd: undefined,
  blocks: false,
  shell: undefined,
  replayRingBytes: 0,
};

afterEach(() => {
  forgetDesktopName();
  vi.restoreAllMocks();
});

describe("a start the computer does not allow", () => {
  it("names the paired computer as every other line does", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    keepDesktopName("Evan's MacBook");

    const refused = await startOnDesktop(request).catch((e: unknown) => e);

    expect(refused).toBeInstanceOf(StartRefused);
    expect((refused as Error).message).toBe(
      "Evan's MacBook does not let this device start terminals. To allow it, open Hylla on Evan's MacBook, then Settings > Pairing > What the phone may start.",
    );
  });

  it("says your computer for a computer that never said its name", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});

    const refused = await startOnDesktop(request).catch((e: unknown) => e);

    expect((refused as Error).message).toBe(
      "Your computer does not let this device start terminals. To allow it, open Hylla on your computer, then Settings > Pairing > What the phone may start.",
    );
  });
});
