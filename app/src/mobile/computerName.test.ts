// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";

// Each case imports these afresh after `resetModules`; the first, cold
// transform is paid here, never inside a case's own timeout. A case given its
// `signal` stops once it times out, so its late body never sets a timer or
// spies inside the next case.
beforeAll(async () => {
  await import("./ipc/routes");
  await import("@/modules/terminal/lib/desktopName");
  await import("./computerName");
}, 60_000);

beforeEach(() => {
  vi.resetModules();
});

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

describe("the computer name kept on the phone", () => {
  it("a first name lookup that hangs fails within the declared link check bound", async ({
    signal,
  }) => {
    mockPhoneShell();
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(() => new Promise(() => {}));
    const { keepDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    keepDesktopName(null);
    const { learnComputerNameWithin } = await import("./computerName");
    signal.throwIfAborted();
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

  it("a missing name-wait declaration does not hold setup on an unanswered name", async ({
    signal,
  }) => {
    mockPhoneShell();
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(() => new Promise(() => {}));
    const { forgetDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    forgetDesktopName();
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const { learnComputerNameWithin } = await import("./computerName");
    signal.throwIfAborted();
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

  it("an answered name clears its deadline and does not report a late answer", async ({
    signal,
  }) => {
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
    signal.throwIfAborted();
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

  it.each([
    null,
    "   ",
  ])("keeps the saved name when the computer answers %j", async (answer) => {
    const files = {
      [PHONE_STORE]: { computer_names: { paired: "Studio Mac" } },
    };
    mockPhoneShell({ files });
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(async () => answer as never);
    const { loadKeptComputerName, learnComputerName } = await import(
      "./computerName"
    );
    const { knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    expect(await loadKeptComputerName("paired")).toBe("Studio Mac");

    await learnComputerName("paired");

    expect(files[PHONE_STORE]).toEqual({
      computer_names: { paired: "Studio Mac" },
    });
    expect(knownDesktopName()).toBe("Studio Mac");
  });

  it.each([
    "paired",
    "new-fingerprint",
  ])("saves the distinct answer under exactly %s and drops earlier pairing names", async (fingerprint) => {
    const files = {
      [PHONE_STORE]: {
        computer_names: { paired: "Studio Mac", earlier: "Other Mac" },
        unrelated_setting: "keep this",
      },
    };
    const calls = mockPhoneShell({ files });
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(async () => "  Travel Mac  " as never);
    const { loadKeptComputerName, learnComputerName } = await import(
      "./computerName"
    );
    expect(await loadKeptComputerName("paired")).toBe("Studio Mac");

    await learnComputerName(fingerprint);

    expect(files[PHONE_STORE]).toEqual({
      computer_names: { [fingerprint]: "Travel Mac" },
      unrelated_setting: "keep this",
    });
    expect(calls).toContainEqual({
      cmd: "plugin:store|save",
      args: expect.objectContaining({ rid: expect.any(Number) }),
    });
  });

  it("retains the saved name when the computer repeats it", async () => {
    const files = {
      [PHONE_STORE]: { computer_names: { paired: "Studio Mac" } },
    };
    mockPhoneShell({ files });
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(async () => "Studio Mac" as never);
    const { loadKeptComputerName, learnComputerName } = await import(
      "./computerName"
    );
    expect(await loadKeptComputerName("paired")).toBe("Studio Mac");

    await learnComputerName("paired");

    expect(files[PHONE_STORE]).toEqual({
      computer_names: { paired: "Studio Mac" },
    });
  });

  it.each([
    "plugin:store|load",
    "plugin:store|get",
  ])("reports a rejected %s and clears a stale displayed name", async (rejected) => {
    const failure = new Error("phone name store is unreadable");
    const calls = mockPhoneShell({
      answer: (cmd) => {
        if (cmd === rejected) throw failure;
      },
    });
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const { keepDesktopName, knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    keepDesktopName("Earlier computer");
    const { loadKeptComputerName } = await import("./computerName");

    expect(await loadKeptComputerName("paired")).toBeNull();

    expect(knownDesktopName()).toBeNull();
    expect(log).toHaveBeenCalledExactlyOnceWith(
      "hylla: the paired computer's name could not be read:",
      failure,
    );
    expect(calls.map(({ cmd }) => cmd)).toContain(rejected);
  });

  it.each([
    "plugin:store|set",
    "plugin:store|save",
  ])("reports a rejected %s without claiming the new name was saved", async (rejected) => {
    const files = {
      [PHONE_STORE]: { computer_names: { paired: "Studio Mac" } },
    };
    const failure = new Error("phone name store is not writable");
    const calls = mockPhoneShell({
      files,
      answer: (cmd) => {
        if (cmd === rejected) throw failure;
      },
    });
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const { setRemoteInvoker } = await import("./ipc/routes");
    setRemoteInvoker(async () => "Travel Mac" as never);
    const { loadKeptComputerName, learnComputerName } = await import(
      "./computerName"
    );
    const { knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    expect(await loadKeptComputerName("paired")).toBe("Studio Mac");

    await expect(learnComputerName("paired")).resolves.toBeUndefined();

    expect(log).toHaveBeenCalledExactlyOnceWith(
      "hylla: the paired computer's name could not be kept:",
      failure,
    );
    expect(calls.map(({ cmd }) => cmd)).toContain(rejected);
    expect(files[PHONE_STORE]).toEqual({
      computer_names: { paired: "Studio Mac" },
    });
    expect(knownDesktopName()).toBe("Travel Mac");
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
