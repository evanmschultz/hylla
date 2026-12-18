import { errors } from "@playwright/test";
import { describe, expect, it } from "vitest";
import {
  FIXTURE_BOUND_PROTOCOL,
  FixtureBoundExpired,
  fixtureFailure,
  isFixtureBoundExpiry,
  joinFixtureStops,
  ownedPlaywrightFailure,
} from "./fixture-bound";
import { withinBound } from "./owned-process";
import { WarmTiming } from "./warm-timing";

it("keeps each warm step and the stalled close in the failure message", () => {
  let now = 100;
  const timing = new WarmTiming(() => now);
  now += 765;
  timing.mark("document");
  now += 9652;
  timing.mark("entry response finished");
  now += 4385;
  timing.mark("shell visible");
  now += 1;
  timing.mark("caller ready");
  timing.request({});
  now += 1;
  timing.closing(1);
  now += 5261;
  timing.failed(1);
  const error = fixtureFailure(
    timing.failureReport("phone-desktop ready"),
    new FixtureBoundExpired("context close exceeded 5000ms"),
    { cleanup: true },
  );
  timing.finish(false, () => {});
  expect(error.message.split("\n")).toEqual([
    "HYLLA_FIXTURE_BOUND_EXPIRED: cleanup failed: fixture bound expiry: context close exceeded 5000ms",
    "phone-desktop ready",
    "document: +765ms",
    "entry response finished: +9652ms",
    "shell visible: +4385ms",
    "caller ready: +1ms",
    "close requested: +1ms pages=1 requests=1 routes=0",
    "failure: +5261ms pages=1 requests=1 routes=0",
    "operationPeakDelay=14754ms closePeakDelay=5211ms",
  ]);
});

it("reports both clocks and resource counts only on failure or request", async () => {
  let now = 0;
  const lines: string[] = [];
  const timing = new WarmTiming(() => now);
  const request = {};
  timing.request(request);
  timing.mark("caller ready");
  now = 70;
  timing.closing(1);
  const failure = new FixtureBoundExpired("context close exceeded 5000ms");
  await expect(
    timing.route(async () => {
      now = 5150;
      timing.failed(1);
      throw failure;
    }),
  ).rejects.toBe(failure);
  timing.finish(false, (line) => lines.push(line));
  expect(lines.join("\n")).toContain("caller ready=0ms");
  expect(lines.join("\n")).toContain(
    "close requested=70ms pages=1 requests=1 routes=0",
  );
  expect(lines.join("\n")).toContain(
    "failure=5150ms pages=1 requests=1 routes=1",
  );
  expect(lines.join("\n")).toContain(
    "operationPeakDelay=20ms closePeakDelay=5030ms",
  );
  timing.mark("context closed");
  expect(lines.at(-1)).toBe("context closed=5150ms");
  for (const enabled of [false, true]) {
    const green = new WarmTiming(() => now);
    const output: string[] = [];
    green.finish(enabled, (line) => output.push(line));
    expect(output.length > 0).toBe(enabled);
  }
});

it("reports both clocks without charging later teardown to a settled close", async () => {
  let now = 300;
  const lines: string[] = [];
  const timing = new WarmTiming(() => now);
  const request = {};
  timing.request(request);
  await timing.route(async () => timing.ended(request));
  timing.closing(1);
  now = 390;
  timing.mark("close promise settled");
  now = 700;
  timing.failed(0);
  timing.finish(false, (line) => lines.push(line));
  expect(lines).toEqual([
    "close requested=0ms pages=1 requests=0 routes=0; close promise settled=90ms; failure=400ms pages=0 requests=0 routes=0; operationPeakDelay=0ms closePeakDelay=40ms",
  ]);
});

const marker = "HYLLA_FIXTURE_BOUND_EXPIRED";

describe("fixture bound protocol producers", () => {
  it("declares the exact wire marker and emits it for an owned timer", async () => {
    expect(FIXTURE_BOUND_PROTOCOL.timeout).toBe(marker);
    await expect(
      withinBound(new Promise(() => {}), 1, "owned wait"),
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof FixtureBoundExpired &&
        error.message.startsWith(`${marker}: owned wait exceeded 1ms`),
    );
  });

  it("preserves foreign operation rejection by identity", async () => {
    const foreign = new Error("foreign cleanup exceeded 5000ms");
    await expect(
      withinBound(Promise.reject(foreign), 100, "owned wait"),
    ).rejects.toBe(foreign);
    expect(isFixtureBoundExpiry(foreign)).toBe(false);
  });

  it("converts only the actual Playwright timeout type at an owned seam", () => {
    const timeout = new errors.TimeoutError("response wait");
    expect(isFixtureBoundExpiry(ownedPlaywrightFailure(timeout, "entry"))).toBe(
      true,
    );
    for (const foreign of [
      new Error("Timeout 30000ms exceeded"),
      Object.assign(new Error("expired"), { name: "TimeoutError" }),
      new DOMException("request timed out", "TimeoutError"),
      new Error("entry HTTP 503"),
      new Error("owner cancelled"),
    ]) {
      expect(ownedPlaywrightFailure(foreign, "entry")).toBe(foreign);
      expect(isFixtureBoundExpiry(foreign)).toBe(false);
    }
  });

  it("renders wrapped and all-expiry aggregates with one leading marker", () => {
    const expiry = new FixtureBoundExpired("entry exceeded 30ms");
    const wrapped = fixtureFailure("warm entry failed", expiry);
    const aggregate = new AggregateError(
      [wrapped, new FixtureBoundExpired("cleanup exceeded 5ms")],
      "both failed",
    );
    const rendered = fixtureFailure("phone startup failed", aggregate);
    expect(isFixtureBoundExpiry(rendered)).toBe(true);
    expect(rendered.message.startsWith(`${marker}: phone startup failed`)).toBe(
      true,
    );
    expect(rendered.message.split(marker)).toHaveLength(2);
    expect(rendered.cause).toBe(aggregate);
  });

  it("heads a cleanup expiry with its own deadline, not the ready entry", () => {
    const ready =
      "[vite-warm-entry] phone-desktop http://localhost:1420: ready; stage=caller readiness; duration=23427ms; bound=30000ms";
    for (const detail of [
      "warm-entry context close exceeded 5000ms",
      "warm-entry cleanup exceeded 40000ms",
    ]) {
      const expiry = new FixtureBoundExpired(detail);
      const result = fixtureFailure(ready, expiry, { cleanup: true });
      expect(result.message.split("\n")[0]).toBe(
        `${marker}: cleanup failed: fixture bound expiry: ${detail}`,
      );
      expect(result.message).toContain(ready);
      expect(result.message.split(marker)).toHaveLength(2);
      expect(result.cause).toBe(expiry);
    }
  });

  it("joins the actual phone teardown producer without losing an all-expiry declaration", async () => {
    const expiry = fixtureFailure(
      "phone startup failed",
      new FixtureBoundExpired("shell readiness"),
    );
    await expect(
      joinFixtureStops("phone Vite teardown failed", [
        Promise.reject(expiry),
        Promise.resolve(),
      ]),
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof FixtureBoundExpired &&
        error.message.startsWith(`${marker}: phone Vite teardown failed`),
    );
    for (const failures of [
      [expiry, new Error("entry HTTP 503")],
      [new Error("cleanup failed"), expiry],
      [new Error(`${marker}: diagnostic text only`)],
    ]) {
      await expect(
        joinFixtureStops(
          "phone Vite teardown failed",
          failures.map((failure) => Promise.reject(failure)),
        ),
      ).rejects.toSatisfy(
        (error: unknown) =>
          error instanceof Error &&
          !isFixtureBoundExpiry(error) &&
          !error.message.includes(marker),
      );
    }
    await expect(
      joinFixtureStops("phone Vite teardown failed", [Promise.resolve()]),
    ).resolves.toBeUndefined();
  });

  it("keeps mixed, nested, empty and cyclic failures real without diagnostic marker leaks", () => {
    const expiry = new FixtureBoundExpired("entry expired");
    const cycle = new Error("cycle");
    cycle.cause = cycle;
    for (const failure of [
      new AggregateError(
        [expiry, new Error("foreign cleanup failed")],
        "mixed",
      ),
      new AggregateError(
        [fixtureFailure("warm", expiry), new Error("entry HTTP 503")],
        "mixed wrapped",
      ),
      new AggregateError([], "empty"),
      new Error("ordinary wrapper is not a declaration", { cause: expiry }),
      cycle,
      new Error(`diagnostic quotes ${marker}: not a typed expiry`),
    ]) {
      const rendered = fixtureFailure("phone failed", failure);
      expect(isFixtureBoundExpiry(rendered)).toBe(false);
      expect(rendered.message).not.toContain(marker);
      expect(rendered.cause).toBe(failure);
    }
  });
});
