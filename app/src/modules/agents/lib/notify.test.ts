import { beforeEach, describe, expect, it, vi } from "vitest";

const desktop = vi.hoisted(() => ({ failure: null as unknown }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => {
    if (desktop.failure !== null) throw desktop.failure;
    return null;
  }),
}));

const toast = vi.hoisted(() => ({ error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

const REFUSED = {
  kind: "refused",
  message:
    "macOS does not let Hylla show notices: System Settings > Notifications > Hylla",
};

/** A fresh module, as a new app run loads it. */
async function freshRun() {
  vi.resetModules();
  return (await import("./notify")).osNotify;
}

beforeEach(() => {
  desktop.failure = null;
  toast.error.mockClear();
  vi.spyOn(console, "warn").mockImplementation(() => {});
});

describe("a system notice that did not show", () => {
  it("says a standing refusal once per run, and every other failure each time", async () => {
    const cases: {
      label: string;
      failure: unknown;
      toasts: number;
      words: string;
    }[] = [
      {
        label: "notices turned off in System Settings",
        failure: REFUSED,
        toasts: 1,
        words: REFUSED.message,
      },
      {
        label: "no notification center",
        failure: { kind: "no_centre", message: "not an app bundle" },
        toasts: 1,
        words: "not an app bundle",
      },
      {
        label: "the main thread did not take it in time",
        failure: { kind: "timed_out", message: "not in time" },
        toasts: 3,
        words: "not in time",
      },
      {
        label: "a failure with no kind",
        failure: new Error("the bridge is gone"),
        toasts: 3,
        words: "the bridge is gone",
      },
    ];
    for (const { label, failure, toasts, words } of cases) {
      const osNotify = await freshRun();
      toast.error.mockClear();
      desktop.failure = failure;
      for (let i = 0; i < 3; i++) await osNotify("Claude needs you", "api");
      expect(toast.error, label).toHaveBeenCalledTimes(toasts);
      expect(toast.error, label).toHaveBeenLastCalledWith(
        "This computer's notice did not show.",
        { description: words },
      );
    }
  });

  it("says the refusal again in a new run", async () => {
    desktop.failure = REFUSED;
    await (await freshRun())("one", "");
    await (await freshRun())("two", "");
    expect(toast.error).toHaveBeenCalledTimes(2);
  });

  it("shows nothing when the notice showed", async () => {
    await (await freshRun())("one", "");
    expect(toast.error).not.toHaveBeenCalled();
  });
});
