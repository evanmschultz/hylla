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
  it("a first name lookup that hangs fails within the declared link check bound", async () => {
    mockPhoneShell();
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(() => new Promise(() => {}));
    const { keepDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    keepDesktopName(null);
    const { learnComputerNameWithin } = await import("./computerName");
    const result = learnComputerNameWithin("paired", { ok: true, ms: 20 }).then(
      () => "resolved",
      (error: unknown) => error,
    );
    const observed = await Promise.race([
      result,
      new Promise<string>((resolve) =>
        setTimeout(() => resolve("still waiting"), 100),
      ),
    ]);
    expect(observed).toBeInstanceOf(Error);
    expect((observed as Error).message).toBe(
      "The computer did not say its name within 20 ms (the time a link check may take).",
    );
  });

  it("a missing name-wait declaration does not hold setup on an unanswered name", async () => {
    mockPhoneShell();
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(() => new Promise(() => {}));
    const { forgetDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    forgetDesktopName();
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const { learnComputerNameWithin } = await import("./computerName");
    expect(
      await learnComputerNameWithin("paired", {
        ok: false,
        problem: "the time a link check may take is not set",
      }),
    ).toBe(false);
    expect(log).toHaveBeenCalledWith(
      expect.stringContaining("the time a link check may take is not set"),
    );
  });

  it("an answered name clears its deadline and does not report a late answer", async () => {
    mockPhoneShell();
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(async () => "Studio Mac" as never);
    const { forgetDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    forgetDesktopName();
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const clear = vi.spyOn(globalThis, "clearTimeout");
    const schedule = vi.spyOn(globalThis, "setTimeout");
    const { learnComputerNameWithin } = await import("./computerName");
    expect(await learnComputerNameWithin("paired", { ok: true, ms: 20 })).toBe(
      true,
    );
    const deadline = schedule.mock.calls.findIndex(([, ms]) => ms === 20);
    expect(deadline).toBeGreaterThanOrEqual(0);
    expect(clear).toHaveBeenCalledWith(schedule.mock.results[deadline].value);
    expect(log).not.toHaveBeenCalled();
  });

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
