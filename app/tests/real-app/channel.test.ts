// @vitest-environment node
import {
  chmodSync,
  copyFileSync,
  mkdtempSync,
  readFileSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { Channel } from "./channel";

let root: string;
let cli: string;
beforeAll(() => {
  root = mkdtempSync(path.join(tmpdir(), "hylla-channel-"));
  cli = path.join(root, "channel-child.mjs");
  copyFileSync(
    fileURLToPath(new URL("./fixtures/channel-child.mjs", import.meta.url)),
    cli,
  );
  chmodSync(cli, 0o700);
});
afterAll(() => rmSync(root, { recursive: true, force: true }));

const start = (mode: string, env: NodeJS.ProcessEnv = {}) =>
  Channel.start(
    "fixture",
    cli,
    {
      PATH: `${path.dirname(process.execPath)}${path.delimiter}${process.env.PATH ?? ""}`,
      CHANNEL_FIXTURE_MODE: mode,
      ...env,
    },
    root,
  );

async function event(channel: Channel, count = 1): Promise<void> {
  const deadline = Date.now() + 2_000;
  while (channel.events.length < count) {
    channel.assertRunning();
    if (Date.now() >= deadline) throw new Error("fixture notification missing");
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

describe("Channel real-child lifecycle", () => {
  it("initializes, sends initialized and filters unrelated notifications", async () => {
    const channel = await start("normal");
    try {
      await event(channel);
      expect(channel.about("fixture-card")).toEqual([
        { content: "initialized received", meta: { card_id: "fixture-card" } },
      ]);
    } finally {
      await channel.stop();
    }
  });

  it.each([
    ["early-exit", /recipient/],
    ["rpc-error", /fixture initialize refused/],
    ["invalid-initialize", /initialize: invalid result/],
    ["no-reply-eof", /stdout ended unexpectedly/],
  ])("awaits controlled initialize failure cleanup: %s", async (mode, error) => {
    await expect(start(mode)).rejects.toThrow(error);
  });

  it("reports spawn failure rather than an unhandled error", async () => {
    await expect(
      Channel.start("fixture", path.join(root, "absent"), {}, root),
    ).rejects.toThrow(/ENOENT/);
  });

  it.each([
    ["death-after-ready", /recipient/],
    ["malformed-json", /JSON|position|property/i],
    ["invalid-event", /invalid channel event/],
  ])("preserves the first post-ready failure: %s", async (mode, error) => {
    const channel = await start(mode);
    const outcome = await channel.closed;
    expect(outcome.error).toBeInstanceOf(Error);
    expect(() => channel.assertRunning()).toThrow(error);
    expect(() => channel.about("fixture-card")).toThrow(error);
    await expect(channel.stop()).rejects.toBe(outcome.error);
  });

  it("stop is idempotent and waits for delayed clean EOF exit", async () => {
    const channel = await start("normal");
    await event(channel);
    let closed = false;
    void channel.closed.then(() => {
      closed = true;
    });
    const stopping = channel.stop();
    expect(channel.stop()).toBe(stopping);
    expect(closed).toBe(false);
    expect(() => channel.assertRunning()).toThrow("recipient is stopping");
    expect(() => channel.about("fixture-card")).toThrow(
      "recipient is stopping",
    );
    await stopping;
    expect(closed).toBe(true);
    expect(await channel.closed).toEqual({
      code: 0,
      signal: null,
      error: undefined,
    });
    expect(() => channel.assertRunning()).toThrow("recipient exited: 0");
    expect(() => channel.about("fixture-card")).toThrow("recipient exited: 0");
  });

  it("filters two distinct cards and an absent card while healthy", async () => {
    const channel = await start("two-cards");
    try {
      await event(channel, 3);
      expect(channel.events).toEqual([
        { content: "initialized received", meta: { card_id: "fixture-card" } },
        {
          content: "second card",
          meta: { card_id: "other-card", extra: "allowed" },
        },
        { content: "no card", meta: {} },
      ]);
      expect(channel.about("fixture-card")).toEqual([channel.events[0]]);
      expect(channel.about("other-card")).toEqual([channel.events[1]]);
      expect(channel.about("absent-card")).toEqual([]);
      expect(() => channel.assertRunning()).not.toThrow();
    } finally {
      await channel.stop();
    }
  });

  it.each([
    ["log-lines", "initialized received"],
    ["multibyte", "café 雪"],
  ])("accepts valid protocol after transport framing: %s", async (mode, content) => {
    const channel = await start(mode);
    try {
      await event(channel);
      expect(channel.about("fixture-card")).toEqual([
        { content, meta: { card_id: "fixture-card" } },
      ]);
      expect(() => channel.assertRunning()).not.toThrow();
    } finally {
      await channel.stop();
    }
  });

  it.each([
    "capabilities-null",
    "capabilities-array",
    "serverInfo-null",
    "serverInfo-array",
    "protocolVersion-number",
    "protocolVersion-null",
  ])("rejects an independently malformed initialize field: %s", async (mode) => {
    await expect(start(mode)).rejects.toThrow("initialize: invalid result");
  });

  it.each([
    "initialize-wrong-jsonrpc",
    "initialize-missing-jsonrpc",
  ])("rejects an invalid initialize JSON-RPC envelope: %s", async (mode) => {
    await expect(start(mode)).rejects.toEqual(
      new Error("recipient protocol: invalid JSON-RPC message"),
    );
  });

  it.each([
    "capabilities-primitive",
    "serverInfo-primitive",
  ])("rejects an independently primitive initialize field: %s", async (mode) => {
    await expect(start(mode)).rejects.toEqual(
      new Error("initialize: invalid result"),
    );
  });

  it("ignores a same-ID server request until the real initialize response", async () => {
    const channel = await start("initialize-id-server-request");
    try {
      await event(channel);
      expect(channel.events).toEqual([
        { content: "initialized received", meta: { card_id: "fixture-card" } },
      ]);
      expect(channel.about("fixture-card")).toEqual(channel.events);
      expect(() => channel.assertRunning()).not.toThrow();
    } finally {
      await channel.stop();
    }
  });

  it("preserves the exact whitespace-prefixed incomplete-line error through close", async () => {
    const channel = await start("whitespace-truncated-json");
    const outcome = await channel.closed;
    expect(outcome.error).toEqual(
      new Error("recipient protocol: incomplete JSON line"),
    );
    expect(() => channel.assertRunning()).toThrow(
      /^recipient protocol: incomplete JSON line$/,
    );
    expect(() => channel.about("fixture-card")).toThrow(
      /^recipient protocol: incomplete JSON line$/,
    );
    await expect(channel.stop()).rejects.toBe(outcome.error);
  });

  it("finishes initialize-failure cleanup before start rejects", async () => {
    const marker = path.join(root, "initialize-cleanup-marker");
    await expect(
      start("init-cleanup", { CHANNEL_FIXTURE_MARKER: marker }),
    ).rejects.toThrow(/fixture initialize refused/);
    expect(readFileSync(marker, "utf8")).toBe("cleanup complete");
  });

  it.each([
    ["truncated-json", /incomplete JSON line/],
    ["mixed-meta-number", /invalid channel event/],
    ["mixed-meta-boolean", /invalid channel event/],
  ])("preserves framing or mixed-metadata failure through close: %s", async (mode, error) => {
    const channel = await start(mode);
    const outcome = await channel.closed;
    expect(outcome.error).toBeInstanceOf(Error);
    expect(outcome.error?.message).toMatch(error);
    expect(() => channel.assertRunning()).toThrow(outcome.error);
    expect(() => channel.about("fixture-card")).toThrow(outcome.error);
    await expect(channel.stop()).rejects.toBe(outcome.error);
    if (mode.startsWith("mixed-meta")) {
      expect(channel.events).toEqual([
        {
          content: "valid metadata",
          meta: { card_id: "fixture-card", extra: "allowed" },
        },
      ]);
    }
  });

  it("preserves nonzero EOF exit failure across health, closed and stop", async () => {
    const channel = await start("nonzero-eof");
    await event(channel);
    const stopping = channel.stop();
    const rejected = expect(stopping).rejects.toThrow("recipient exited: 17");
    await rejected;
    const outcome = await channel.closed;
    expect(outcome).toEqual({
      code: 17,
      signal: null,
      error: expect.any(Error),
    });
    expect(outcome.error?.message).toBe("recipient exited: 17");
    for (const health of [
      () => channel.assertRunning(),
      () => channel.about("fixture-card"),
    ]) {
      let failure: unknown;
      try {
        health();
      } catch (error) {
        failure = error;
      }
      expect(failure).toBe(outcome.error);
    }
    expect(channel.stop()).toBe(stopping);
    await expect(channel.stop()).rejects.toBe(outcome.error);
  });

  it("reports exit-unconfirmed with PID without hiding a live child", async () => {
    const channel = await start("timeout");
    await event(channel);
    try {
      await expect(channel.stop()).rejects.toThrow(/exit-unconfirmed.*PID \d+/);
    } finally {
      // The fixture exits on its own; no signal or detached handle masks it.
      await channel.closed;
    }
    expect(await channel.closed).toEqual({
      code: 0,
      signal: null,
      error: undefined,
    });
  }, 10_000);
});
