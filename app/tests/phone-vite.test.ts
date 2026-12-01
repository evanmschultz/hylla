// @vitest-environment node
import { afterEach, expect, it, vi } from "vitest";

const backoff = vi.hoisted(() => ({
  entered: undefined as ((signal: AbortSignal) => void) | undefined,
}));

vi.mock("node:child_process", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:child_process")>();
  return {
    ...actual,
    // The real wrapper, around a stand-in for Vite that runs until stopped or
    // for 20 s at most. Any other spawn passes through unchanged.
    spawn: (
      file: string,
      args: readonly string[],
      options: import("node:child_process").SpawnOptions,
    ) => {
      const [wrapper] = args;
      if (!wrapper?.endsWith("/owned-child.mjs"))
        return actual.spawn(file, args, options);
      return actual.spawn(
        file,
        [wrapper, process.execPath, "-e", "setTimeout(() => {}, 20_000)"],
        options,
      );
    },
  };
});

vi.mock("node:timers/promises", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:timers/promises")>();
  return {
    ...actual,
    setTimeout: (
      ms: number,
      value: undefined,
      options: { signal: AbortSignal },
    ) => {
      const pending = actual.setTimeout(ms, value, options);
      backoff.entered?.(options.signal);
      return pending;
    },
  };
});

import { launchPhoneVite } from "./e2e/phone-vite";
import { withinBound } from "./owned-process";

afterEach(() => {
  backoff.entered = undefined;
  vi.unstubAllGlobals();
});

it("joins owner cancellation during socket-readiness backoff with the exact reason", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockRejectedValue(new TypeError("socket not ready")),
  );
  const entered = new Promise<AbortSignal>((resolve) => {
    backoff.entered = resolve;
  });
  const server = launchPhoneVite("/controlled-vite-process");
  try {
    const signal = await withinBound(entered, 5_000, "socket backoff entered");
    const stopped = server.stop();
    await expect(server.origin).rejects.toBe(signal.reason);
    await expect(stopped).resolves.toBeUndefined();
    expect(signal.aborted).toBe(true);
    expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1);
  } finally {
    await server.stop();
  }
});
