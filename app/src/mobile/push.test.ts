import { afterEach, describe, expect, it, vi } from "vitest";
import { PUSH_REGISTER, PUSH_TOKEN, registerPush } from "./push";

const REGISTRATION = {
  token: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
  environment: "sandbox",
} as const;

/** The desktop end of the link: records every call it is sent. */
function desktop(answer: () => Promise<unknown> = () => Promise.resolve(null)) {
  const calls: [string, unknown][] = [];
  return {
    calls,
    invoke: <T>(cmd: string, args?: unknown): Promise<T> => {
      calls.push([cmd, args]);
      return answer() as Promise<T>;
    },
  };
}

afterEach(() => vi.restoreAllMocks());

describe("registering this phone for Apple push", () => {
  it("hands the desktop exactly what the phone shell returned", async () => {
    const asked: string[] = [];
    const link = desktop();
    await registerPush(link, (async (cmd: string) => {
      asked.push(cmd);
      return REGISTRATION;
    }) as never);
    expect(asked).toEqual([PUSH_TOKEN]);
    expect(link.calls).toEqual([[PUSH_REGISTER, REGISTRATION]]);
  });

  it("stays quiet for the person's own no, and sends the desktop nothing", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const link = desktop();
    for (const kind of ["denied", "unsupported"]) {
      await registerPush(link, (() =>
        Promise.reject({ kind, message: "no" })) as never);
    }
    expect(link.calls).toEqual([]);
    expect(logged).not.toHaveBeenCalled();
  });

  it("logs a refusal from the phone or the desktop, and never throws", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    await registerPush(desktop(), (() =>
      Promise.reject({ kind: "refused", message: "Apple said no" })) as never);
    await registerPush(
      desktop(() => Promise.reject(new Error("not declared"))),
      (async () => REGISTRATION) as never,
    );
    expect(logged).toHaveBeenCalledTimes(2);
  });
});
