// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

describe("the computer name kept on the phone", () => {
  it.each([
    null,
    "Mac",
    42,
    false,
  ])("treats a non-map store value %j as no names, without a read failure", async (kept) => {
    const calls = mockPhoneShell({
      files: { [PHONE_STORE]: { computer_names: kept } },
    });
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const { loadKeptComputerName } = await import("./computerName");
    const { keepDesktopName, knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    keepDesktopName("Earlier computer");

    // A string has an entry at "0", but that entry is not a computer name.
    expect(await loadKeptComputerName("0")).toBeNull();
    expect(knownDesktopName()).toBeNull();
    expect(error).not.toHaveBeenCalled();
    expect(calls).toContainEqual({
      cmd: "plugin:store|get",
      args: expect.objectContaining({ key: "computer_names" }),
    });
  });

  it("loads the paired computer's trimmed name from the phone store", async () => {
    mockPhoneShell({
      files: {
        [PHONE_STORE]: {
          computer_names: { paired: "  Studio Mac  ", other: "Other Mac" },
        },
      },
    });
    const { loadKeptComputerName } = await import("./computerName");
    const { knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );

    expect(await loadKeptComputerName("paired")).toBe("Studio Mac");
    expect(knownDesktopName()).toBe("Studio Mac");
  });
});
