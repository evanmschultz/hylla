import { afterEach, describe, expect, it, vi } from "vitest";
import {
  FIXTURE_BOUND_PROTOCOL,
  FixtureBoundExpired,
  isFixtureBoundExpiry,
} from "../fixture-bound";
import { WebDriver, WebDriverProtocolError } from "./webdriver";

const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";
const BASE = "http://127.0.0.1:1";
const SESSION = "/session/fixture-session";

function reply(value: unknown, status = 200): Response {
  return new Response(JSON.stringify({ value }), { status });
}

function protocol(code: string, status = 404): Response {
  return reply({ error: code, message: `fixture ${code}` }, status);
}

function wire(...responses: Response[]) {
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(reply({ sessionId: "fixture-session" }));
  for (const response of responses) fetch.mockResolvedValueOnce(response);
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("real-app driver request failures", () => {
  it.each([
    "headers",
    "body",
  ] as const)("keeps the route and original error when %s time out", async (stage) => {
    const failure = new DOMException("fixture timeout", "TimeoutError");
    const fetch = wire();
    if (stage === "headers") fetch.mockRejectedValueOnce(failure);
    else
      fetch.mockResolvedValueOnce({
        status: 200,
        text: () => Promise.reject(failure),
      });
    const wd = await WebDriver.open(BASE);
    const error: unknown = await wd.run("return true").catch((e) => e);
    expect(error).toBeInstanceOf(Error);
    expect((error as Error).message).toContain(`POST ${SESSION}/execute/sync`);
    expect((error as Error).cause).toBe(failure);
    expect(fetch.mock.calls[1][1].signal).toBeInstanceOf(AbortSignal);
  });

  it("fails immediately when a lookup returns an invalid session", async () => {
    const fetch = wire(protocol("invalid session id"));
    const wd = await WebDriver.open(BASE);
    await expect(wd.find("button")).rejects.toMatchObject({
      code: "invalid session id",
    });
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("sends the exact CSS lookup payload and an absent close body", async () => {
    const css = '[role="button"][data-id="fixture"]';
    const fetch = wire(reply({ [ELEMENT]: "target" }), reply(null));
    const wd = await WebDriver.open(BASE);
    expect(await wd.find(css)).toBe("target");
    await wd.close();
    expect(fetch.mock.calls).toEqual([
      [
        `${BASE}/session`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            capabilities: { alwaysMatch: {}, firstMatch: [{}] },
          }),
          signal: expect.any(AbortSignal),
        },
      ],
      [
        `${BASE}${SESSION}/element`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ using: "css selector", value: css }),
          signal: expect.any(AbortSignal),
        },
      ],
      [
        `${BASE}${SESSION}`,
        {
          method: "DELETE",
          headers: { "content-type": "application/json" },
          body: undefined,
          signal: expect.any(AbortSignal),
        },
      ],
    ]);
  });

  it("returns a successful real wire reply unchanged", async () => {
    wire(reply({ seen: 7 }));
    const wd = await WebDriver.open(BASE);
    expect(await wd.run("return { seen: 7 }")).toEqual({ seen: 7 });
  });

  it.each([
    { page: true, column: true, cards: 3, sidebars: [], error: null },
    { error: "stale element reference", message: "application data" },
  ])("preserves successful script data with an error field %#", async (value) => {
    const fetch = wire(reply(value));
    const wd = await WebDriver.open(BASE);
    expect(await wd.run("return arguments[0]", value)).toEqual(value);
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("retains the typed stale error's wire fields", async () => {
    const fetch = wire(protocol("stale element reference"));
    const wd = await WebDriver.open(BASE);
    const error = await wd.click("old").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WebDriverProtocolError);
    expect(error).toMatchObject({
      name: "WebDriverProtocolError",
      code: "stale element reference",
      status: 404,
      method: "POST",
      route: `${SESSION}/element/old/click`,
      protocolMessage: "fixture stale element reference",
    });
    expect((error as Error).message).toContain(
      "fixture stale element reference",
    );
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("returns null only for no such element", async () => {
    const fetch = wire(protocol("no such element"));
    const wd = await WebDriver.open(BASE);
    expect(await wd.find("button")).toBeNull();
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    "invalid selector",
    "unknown command",
    "stale element reference",
  ])("throws for another 404: %s", async (code) => {
    const fetch = wire(protocol(code));
    const wd = await WebDriver.open(BASE);
    await expect(wd.find("button")).rejects.toMatchObject({
      code,
      status: 404,
    });
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    reply(null),
    reply(false),
    reply(7),
    reply("fixture"),
    reply({}),
    reply({ [ELEMENT]: 7 }),
    reply({ [ELEMENT]: "" }),
    reply({ error: "invalid session id" }, 404),
    reply({}, 404),
    new Response("null"),
    new Response("{}"),
  ])("fails loud on a malformed lookup reply %#", async (response) => {
    const fetch = wire(response);
    const wd = await WebDriver.open(BASE);
    await expect(wd.find("button")).rejects.toThrow(/malformed WebDriver/);
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    false,
    7,
    "fixture",
  ])("rejects a primitive wire envelope %# as malformed", async (value) => {
    const fetch = wire(new Response(JSON.stringify(value)));
    const wd = await WebDriver.open(BASE);
    await expect(wd.find("button")).rejects.toThrow(
      `POST ${SESSION}/element: malformed WebDriver reply (200)`,
    );
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    null,
    false,
    7,
    "fixture",
    { message: "fixture missing error" },
    { error: null, message: "fixture null error" },
    { error: 7, message: "fixture numeric error" },
    { error: "invalid selector" },
    { error: "invalid selector", message: null },
    { error: "invalid selector", message: 7 },
  ])("rejects a malformed HTTP error value %#", async (value) => {
    const fetch = wire(reply(value, 404));
    const wd = await WebDriver.open(BASE);
    const error = await wd.find("button").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(Error);
    expect(error).not.toBeInstanceOf(WebDriverProtocolError);
    expect((error as Error).message).toBe(
      `POST ${SESSION}/element: malformed WebDriver error (404)`,
    );
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    "no such element",
    "stale element reference",
  ])("keeps a plain transport error bearing code %s as its cause", async (code) => {
    const failure = Object.assign(new Error("fixture transport failure"), {
      code,
    });
    const fetch = wire();
    fetch.mockRejectedValueOnce(failure);
    const wd = await WebDriver.open(BASE);
    const error = await wd.find("button").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(Error);
    expect(error).not.toBeInstanceOf(WebDriverProtocolError);
    expect((error as Error).message).toBe(
      `POST ${SESSION}/element: WebDriver request failed`,
    );
    expect((error as Error).cause).toBe(failure);
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("types only its own request deadline as a bound expiry", async () => {
    const deadline = new DOMException("fixture timeout", "TimeoutError");
    const refused = new TypeError("fetch failed");
    const fetch = wire();
    fetch.mockRejectedValueOnce(deadline).mockRejectedValueOnce(refused);
    const wd = await WebDriver.open(BASE);
    const expired = await wd.run("return true").catch((e: unknown) => e);
    expect(isFixtureBoundExpiry(expired)).toBe(true);
    expect((expired as Error).message).toBe(
      `${FIXTURE_BOUND_PROTOCOL.timeout}: POST ${SESSION}/execute/sync: WebDriver request failed`,
    );
    expect((expired as Error).cause).toBe(deadline);
    // A dead app refuses the connection: that is no deadline, and stays real.
    const gone = await wd.run("return true").catch((e: unknown) => e);
    expect(isFixtureBoundExpiry(gone)).toBe(false);
    expect((gone as Error).message).toBe(
      `POST ${SESSION}/execute/sync: WebDriver request failed`,
    );
  });

  it.each([
    ["an abort that is no deadline", new DOMException("aborted", "AbortError")],
    [
      "an error only named like one",
      Object.assign(new Error("x"), { name: "TimeoutError" }),
    ],
  ])("keeps %s real", async (_, failure) => {
    const fetch = wire();
    fetch.mockRejectedValueOnce(failure);
    const wd = await WebDriver.open(BASE);
    const error = await wd.run("return true").catch((e: unknown) => e);
    expect(isFixtureBoundExpiry(error)).toBe(false);
    expect((error as Error).cause).toBe(failure);
  });

  it("retains the JSON parse cause", async () => {
    wire(new Response("not JSON", { status: 404 }));
    const wd = await WebDriver.open(BASE);
    const error = await wd.find("button").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(Error);
    expect((error as Error).cause).toBeInstanceOf(SyntaxError);
    expect((error as Error).message).toContain(
      `POST ${SESSION}/element: not JSON`,
    );
  });
});

describe("navigation reacquisition", () => {
  it("waits for absence, then reacquires after stale, with preparation once", async () => {
    vi.useFakeTimers();
    const fetch = wire(
      protocol("no such element"),
      reply({ [ELEMENT]: "old" }),
      protocol("stale element reference"),
      reply({ [ELEMENT]: "fresh" }),
      reply(null),
    );
    const wd = await WebDriver.open(BASE);
    const prepare = vi.fn().mockResolvedValue(undefined);
    const done = wd.findAndClick("card", () => wd.find("button"), prepare);
    await vi.advanceTimersByTimeAsync(500);
    await done;
    expect(prepare).toHaveBeenCalledExactlyOnceWith("old");
    expect(fetch.mock.calls.map(([url]) => url)).toEqual([
      `${BASE}/session`,
      `${BASE}${SESSION}/element`,
      `${BASE}${SESSION}/element`,
      `${BASE}${SESSION}/element/old/click`,
      `${BASE}${SESSION}/element`,
      `${BASE}${SESSION}/element/fresh/click`,
    ]);
  });

  it.each([
    "invalid session id",
    "invalid selector",
  ])("does not wait or retry a lookup's %s", async (code) => {
    const fetch = wire(protocol(code));
    const wd = await WebDriver.open(BASE);
    await expect(
      wd.findAndClick("card", () => wd.find("button")),
    ).rejects.toMatchObject({ code });
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("retries a typed stale lookup with a fresh lookup", async () => {
    vi.useFakeTimers();
    const fetch = wire(
      protocol("stale element reference"),
      reply({ [ELEMENT]: "fresh" }),
      reply(null),
    );
    const wd = await WebDriver.open(BASE);
    const done = wd.findAndClick("card", () => wd.find("button"));
    await vi.advanceTimersByTimeAsync(250);
    await done;
    expect(fetch).toHaveBeenCalledTimes(4);
    expect(fetch.mock.calls[3][0]).toBe(
      `${BASE}${SESSION}/element/fresh/click`,
    );
  });

  it.each([
    "no such element",
    "stale element reference",
  ])("preserves a plain lookup failure bearing code %s without retry", async (code) => {
    const fetch = wire();
    const wd = await WebDriver.open(BASE);
    const failure = Object.assign(new Error("fixture lookup failure"), {
      code,
    });
    const find = vi.fn().mockRejectedValue(failure);
    await expect(wd.findAndClick("card", find)).rejects.toBe(failure);
    expect(find).toHaveBeenCalledTimes(1);
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("does not retry an unrelated click failure", async () => {
    const fetch = wire(
      reply({ [ELEMENT]: "target" }),
      protocol("element click intercepted", 400),
    );
    const wd = await WebDriver.open(BASE);
    await expect(
      wd.findAndClick("card", () => wd.find("button")),
    ).rejects.toMatchObject({ code: "element click intercepted" });
    expect(fetch).toHaveBeenCalledTimes(3);
  });

  it("does not swallow or retry a callback's stale precondition failure", async () => {
    const fetch = wire(reply({ [ELEMENT]: "target" }));
    const wd = await WebDriver.open(BASE);
    const failure = new WebDriverProtocolError(
      "stale element reference",
      404,
      "POST",
      "/precondition",
      "precondition failed",
    );
    const prepare = vi.fn().mockRejectedValue(failure);
    await expect(
      wd.findAndClick("card", () => wd.find("button"), prepare),
    ).rejects.toBe(failure);
    expect(prepare).toHaveBeenCalledTimes(1);
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it.each([
    "transport",
    "JSON",
  ])("does not retry a navigation lookup's %s failure", async (stage) => {
    const failure = new Error("wire failed");
    const fetch = wire();
    if (stage === "transport") fetch.mockRejectedValueOnce(failure);
    else fetch.mockResolvedValueOnce(new Response("not JSON"));
    const wd = await WebDriver.open(BASE);
    await expect(
      wd.findAndClick("card", () => wd.find("button")),
    ).rejects.toThrow(stage === "transport" ? /request failed/ : /not JSON/);
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("bounds absence at the existing 30 second budget", async () => {
    vi.useFakeTimers();
    const fetch = wire();
    fetch.mockImplementation(async () => protocol("no such element"));
    const wd = await WebDriver.open(BASE);
    const rejected = expect(
      wd.findAndClick("card", () => wd.find("button")),
    ).rejects.toThrow("card: not within 30000 ms");
    let settled = false;
    void rejected.then(() => {
      settled = true;
    });
    await vi.advanceTimersByTimeAsync(30_000);
    expect(settled).toBe(false);
    await vi.advanceTimersByTimeAsync(250);
    await rejected;
  });

  it("types an absence past the budget as a bound expiry", async () => {
    vi.useFakeTimers();
    const fetch = wire();
    fetch.mockImplementation(async () => protocol("no such element"));
    const wd = await WebDriver.open(BASE);
    const error = wd
      .findAndClick("card", () => wd.find("button"))
      .catch((e: unknown) => e);
    await vi.advanceTimersByTimeAsync(30_250);
    const expired = await error;
    expect(isFixtureBoundExpiry(expired)).toBe(true);
    expect((expired as Error).message).toBe(
      `${FIXTURE_BOUND_PROTOCOL.timeout}: card: not within 30000 ms`,
    );
  });

  it.each([
    "click",
    "type",
  ] as const)("does not retry a direct %s write after stale", async (action) => {
    const fetch = wire(protocol("stale element reference"));
    const wd = await WebDriver.open(BASE);
    const result =
      action === "click" ? wd.click("send") : wd.type("box", "text");
    await expect(result).rejects.toMatchObject({
      code: "stale element reference",
    });
    expect(fetch).toHaveBeenCalledTimes(2);
  });
});

// A window WebKit counts hidden paints no frame: its pixels show an earlier
// page than the one the test just asserted on, a Settings window's as much as
// the main one's.
describe("a screenshot", () => {
  const routes = (fetch: ReturnType<typeof wire>) =>
    fetch.mock.calls.map(([url]) => String(url).slice(BASE.length));

  it.each([
    [{ visibility: "hidden" }, "hidden"],
    [{ visibility: "visible", painted: false }, "no frame"],
  ])("is refused, and never taken, while the page is not painting (%#: %s)", async (seen, _why) => {
    const fetch = wire(reply(seen), reply("iVBORw0KGgo="));
    const wd = await WebDriver.open(BASE);
    const refused = await wd.screenshot().catch((e: unknown) => e);
    expect((refused as Error).message).toBe(
      `the window is not painting (${JSON.stringify(seen)}); a screenshot now would show a ` +
        "stale frame. Uncover some of its window and re-run; never bring it to the front.",
    );
    expect(routes(fetch)).toEqual(["/session", `${SESSION}/execute/async`]);
  });

  it("is taken once the page has painted a frame", async () => {
    const png = Buffer.from("fixture png");
    const fetch = wire(
      reply({ visibility: "visible" }),
      reply(png.toString("base64")),
    );
    const wd = await WebDriver.open(BASE);
    expect(await wd.screenshot()).toEqual(png);
    // The page answers after its next frame, or says it painted none.
    const { script } = JSON.parse(fetch.mock.calls[1][1].body);
    expect(script).toMatch(
      /requestAnimationFrame\(\(\) => done\(\{ visibility: document\.visibilityState \}\)\)/,
    );
    expect(script).toMatch(
      /setTimeout\(\(\) => done\(\{ visibility: document\.visibilityState, painted: false \}\), 2000\)/,
    );
    expect(routes(fetch)).toEqual([
      "/session",
      `${SESSION}/execute/async`,
      `${SESSION}/screenshot`,
    ]);
  });
});

describe("a poll's deadline", () => {
  async function expiry(check: () => Promise<null>): Promise<unknown> {
    vi.useFakeTimers();
    wire();
    const wd = await WebDriver.open(BASE);
    const error = wd.until("the card", check, 1000).catch((e: unknown) => e);
    await vi.advanceTimersByTimeAsync(1250);
    return error;
  }

  it("is a bound expiry when nothing but the clock failed it", async () => {
    const expired = await expiry(async () => null);
    expect(isFixtureBoundExpiry(expired)).toBe(true);
    expect((expired as Error).message).toBe(
      `${FIXTURE_BOUND_PROTOCOL.timeout}: the card: not within 1000 ms`,
    );
  });

  it("is a bound expiry when its last error was one", async () => {
    const stalled = new FixtureBoundExpired(
      "POST /x: WebDriver request failed",
    );
    const expired = await expiry(() => Promise.reject(stalled));
    expect(isFixtureBoundExpiry(expired)).toBe(true);
    expect((expired as Error).cause).toBe(stalled);
  });

  it("stays real when its last error was a wrong value", async () => {
    const wrong = new Error("expected 2 cards, saw 3");
    const failed = await expiry(() => Promise.reject(wrong));
    expect(isFixtureBoundExpiry(failed)).toBe(false);
    expect((failed as Error).message).toBe(
      "the card: not within 1000 ms (last error: Error: expected 2 cards, saw 3)",
    );
  });
});
