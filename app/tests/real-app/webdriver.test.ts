import { afterEach, describe, expect, it, vi } from "vitest";
import { WebDriver } from "./webdriver";

afterEach(() => vi.unstubAllGlobals());

describe("real-app driver request failures", () => {
  it.each([
    "headers",
    "body",
  ] as const)("keeps the route and original error when %s time out", async (stage) => {
    const failure = new DOMException("fixture timeout", "TimeoutError");
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({ value: { sessionId: "fixture-session" } }),
        ),
      );
    if (stage === "headers") fetch.mockRejectedValueOnce(failure);
    else
      fetch.mockResolvedValueOnce({
        status: 200,
        text: () => Promise.reject(failure),
      });
    vi.stubGlobal("fetch", fetch);
    const wd = await WebDriver.open("http://127.0.0.1:1");
    const error: unknown = await wd.run("return true").catch((e) => e);
    expect(error).toBeInstanceOf(Error);
    expect((error as Error).message).toContain(
      "POST /session/fixture-session/execute/sync",
    );
    expect((error as Error).cause).toBe(failure);
    expect(fetch.mock.calls[1][1].signal).toBeInstanceOf(AbortSignal);
  });

  it("returns a successful real wire reply unchanged", async () => {
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({ value: { sessionId: "fixture-session" } }),
        ),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ value: { seen: 7 } })),
      );
    vi.stubGlobal("fetch", fetch);
    const wd = await WebDriver.open("http://127.0.0.1:1");
    expect(await wd.run("return { seen: 7 }")).toEqual({ seen: 7 });
  });
});
