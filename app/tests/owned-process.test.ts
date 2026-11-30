// @vitest-environment node
import { ChildProcess, spawn } from "node:child_process";
import path from "node:path";
import type { Readable } from "node:stream";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FixtureBoundExpired } from "./fixture-bound";
import {
  OWNED_CHILD_SETUP_FAILED,
  OWNED_CHILD_START_FAILED,
  type OwnedProcess,
  spawnOwned,
  stopOwnedProcess,
  withinBound,
} from "./owned-process";

const WRAPPER = path.join(import.meta.dirname, "owned-child.mjs");
const FIXTURES = path.join(import.meta.dirname, "fixtures/owned-child");
const STARTED = "OWNED_STARTED";
/** A command that says it runs, then lives a bounded time and ends itself. */
const LIVE = ["-e", `console.log("${STARTED}"); setTimeout(() => {}, 20_000)`];
/** Long enough for every child of these tests to end by itself. */
const SELF_END_MS = 30_000;

// A start includes the wrapper's own Node and its /bin/ps check.
vi.setConfig({ testTimeout: 20_000 });

/** Every process this file started, each ended by itself or by its stop pipe. */
const owned: OwnedProcess[] = [];
const plain: Promise<unknown>[] = [];
let signals: ReturnType<typeof vi.spyOn>[] = [];

function start(...how: Parameters<typeof spawnOwned>): OwnedProcess {
  const run = spawnOwned(...how);
  owned.push(run);
  return run;
}

/** A plain child of this test; its close is awaited after the test. */
function startPlain(...how: Parameters<typeof spawn>): ChildProcess {
  const child = spawn(...how);
  plain.push(
    new Promise((resolve) => {
      child.once("close", resolve);
      child.once("error", resolve);
    }),
  );
  return child;
}

function closeOf(child: ChildProcess) {
  return new Promise<{ code: number | null; signal: NodeJS.Signals | null }>(
    (resolve) =>
      child.once("close", (code, signal) => resolve({ code, signal })),
  );
}

function read(stream: Readable | null): () => string {
  let text = "";
  stream?.setEncoding("utf8");
  stream?.on("data", (chunk: string) => {
    text += chunk;
  });
  return () => text;
}

/** Waits until `stream` has said `words`: proof the command started. */
function said(stream: Readable | null, words: string): Promise<void> {
  const text = read(stream);
  return withinBound(
    new Promise<void>((resolve) => {
      const check = () => {
        if (!text().includes(words)) return;
        stream?.off("data", check);
        resolve();
      };
      stream?.on("data", check);
      check();
    }),
    10_000,
    `waiting for "${words}"`,
  );
}

/** Stands in for a signal from this process: it throws and sends nothing. */
function refuseSignal(): never {
  throw new Error("this test's own process sent a signal");
}

beforeEach(() => {
  // This file's own process signals nothing: the wrapper ends its own group.
  signals = [
    vi.spyOn(process, "kill").mockImplementation(refuseSignal),
    vi.spyOn(ChildProcess.prototype, "kill").mockImplementation(refuseSignal),
  ];
});

afterEach(async () => {
  try {
    await Promise.allSettled(
      owned.splice(0).map((run) => stopOwnedProcess(run, SELF_END_MS)),
    );
    await Promise.all(plain.splice(0));
    for (const spy of signals) expect(spy).not.toHaveBeenCalled();
  } finally {
    vi.restoreAllMocks();
  }
});

it("stops its command by closing the stop pipe, and reports the command's end", async () => {
  const run = start(process.execPath, LIVE, {
    stdio: ["ignore", "pipe", "pipe"],
  });
  await said(run.child.stdout, STARTED);
  await stopOwnedProcess(run);
  await expect(run.ended).resolves.toEqual({ code: null, signal: "SIGTERM" });
});

it("KILLs a command that ignores TERM once the caller's TERM wait is over", async () => {
  const run = start(
    process.execPath,
    [
      "-e",
      `process.on("SIGTERM", () => {}); console.log("${STARTED}"); setTimeout(() => {}, 20_000)`,
    ],
    { stdio: ["ignore", "pipe", "pipe"] },
    { stopWaitMs: 300 },
  );
  await said(run.child.stdout, STARTED);
  const began = Date.now();
  await stopOwnedProcess(run);
  // Well inside the 3 s default wait: the caller's wait was used.
  expect(Date.now() - began).toBeLessThan(2_500);
  await expect(run.ended).rejects.toThrow(
    "without reporting the command's end",
  );
  expect(run.child.signalCode).toBe("SIGKILL");
});

it("refuses a TERM wait that is not a whole number of ms", () => {
  expect(() =>
    spawnOwned(process.execPath, ["-e", ""], {}, { stopWaitMs: -1 }),
  ).toThrow("stopWaitMs must be a whole number");
});

it("refuses a TERM wait longer than a Node timer holds", () => {
  // Node would run a timer this long after 1 ms; nothing is started.
  for (const stopWaitMs of [2_147_483_647, 2_147_483_648]) {
    expect(() =>
      spawnOwned(process.execPath, ["-e", ""], {}, { stopWaitMs }),
    ).toThrow("stopWaitMs must be a whole number of ms from 0 to 2147481647");
  }
});

it("reports the command's own exit, and ends what it left running in its group", async () => {
  // The grandchild keeps the observed pipes and would live 20 s.
  const run = start(
    process.execPath,
    [
      "-e",
      `require("node:child_process").spawn(process.execPath, ["-e", "setTimeout(() => {}, 20000)"], { stdio: "inherit" });
setTimeout(() => process.exit(3), 200);`,
    ],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  await expect(
    withinBound(run.ended, 10_000, "the owned command's end"),
  ).resolves.toEqual({ code: 3, signal: null });
});

it("never hands the stop pipe to its command", async () => {
  const run = start(
    process.execPath,
    [
      "-e",
      `const s = require("node:fs").fstatSync(3);
console.log("FD3=" + (s.isSocket() ? "socket" : s.isCharacterDevice() ? "character device" : "other"));`,
    ],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  const out = read(run.child.stdout);
  await expect(run.ended).resolves.toEqual({ code: 0, signal: null });
  expect(out()).toContain("FD3=character device");
});

it("names a command that could not start", async () => {
  const run = start("/hylla-owned-missing-command", [], { stdio: "pipe" });
  const err = read(run.child.stderr);
  await expect(run.ended).rejects.toThrow(/could not start/);
  expect(run.child.exitCode).toBe(OWNED_CHILD_START_FAILED);
  expect(err()).toContain("/hylla-owned-missing-command");
});

it("starts nothing when it does not lead its own group", async () => {
  // The holder, detached here, leads the group the wrapper is started in.
  const holder = startPlain(
    process.execPath,
    [
      path.join(FIXTURES, "holder.mjs"),
      WRAPPER,
      process.execPath,
      "-e",
      `console.log("${STARTED}")`,
    ],
    { detached: true, stdio: ["ignore", "pipe", "pipe"] },
  );
  const out = read(holder.stdout);
  const err = read(holder.stderr);
  await expect(
    withinBound(closeOf(holder), 10_000, "the holder's end"),
  ).resolves.toEqual({ code: 0, signal: null });
  expect(JSON.parse(out().trim())).toEqual({
    wrapper: { code: OWNED_CHILD_SETUP_FAILED, signal: null },
  });
  expect(out()).not.toContain(STARTED);
  expect(err()).toContain("does not lead its own group");
});

it("starts nothing without a stop pipe", async () => {
  const wrapper = startPlain(
    process.execPath,
    [WRAPPER, process.execPath, "-e", `console.log("${STARTED}")`],
    { detached: true, stdio: ["ignore", "pipe", "pipe"] },
  );
  const out = read(wrapper.stdout);
  const err = read(wrapper.stderr);
  await expect(
    withinBound(closeOf(wrapper), 10_000, "the wrapper's end"),
  ).resolves.toEqual({ code: OWNED_CHILD_SETUP_FAILED, signal: null });
  expect(out()).not.toContain(STARTED);
  expect(err()).toContain("no stop pipe");
});

it("a sibling child of this process does not hold the stop pipe open", async () => {
  const run = start(process.execPath, LIVE, {
    stdio: ["ignore", "pipe", "pipe"],
  });
  await said(run.child.stdout, STARTED);
  // Lives until its stdin ends, or 20 s.
  const sibling = startPlain(
    process.execPath,
    [
      "-e",
      'process.stdin.on("end", () => process.exit(0)).resume(); setTimeout(() => {}, 20000)',
    ],
    { stdio: ["pipe", "ignore", "ignore"] },
  );
  await new Promise((resolve) => sibling.once("spawn", resolve));
  await stopOwnedProcess(run);
  expect([sibling.exitCode, sibling.signalCode]).toEqual([null, null]);
  const ended = closeOf(sibling);
  sibling.stdin?.end();
  await expect(ended).resolves.toEqual({ code: 0, signal: null });
});

it("ends its command when the test parent dies", async () => {
  const parent = startPlain(
    process.execPath,
    [path.join(FIXTURES, "parent.mjs"), WRAPPER, process.execPath, ...LIVE],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  const closed = closeOf(parent);
  await said(parent.stdout, STARTED);
  const since = Date.now();
  // The close waits for the wrapper and its command to let go of stderr;
  // left alone, the command would end itself at 20 s.
  await withinBound(closed, SELF_END_MS, "the orphaned command's end");
  expect(Date.now() - since).toBeLessThan(10_000);
}, 40_000);

it("a wrapper that dies is a reported leak, and nothing signals its command", async () => {
  const run = start(
    process.execPath,
    ["-e", `console.log("${STARTED}"); setTimeout(() => {}, 3000)`],
    { stdio: ["ignore", "pipe", "pipe"] },
    { wrapper: path.join(FIXTURES, "dies.mjs") },
  );
  await said(run.child.stdout, STARTED);
  const stopping = stopOwnedProcess(run, 500);
  await expect(stopping).rejects.toThrow(FixtureBoundExpired);
  await expect(stopping).rejects.toThrow(
    /could not see owned child .* end; it may still run, and nothing was signalled/,
  );
  // The command ends by itself; only then is its stand-in wrapper closed.
  await expect(
    withinBound(run.ended, 10_000, "the command's own end"),
  ).rejects.toThrow(/without reporting the command's end/);
});

it("a report line cut off by a dying wrapper names the wrapper's end, not a JSON error", async () => {
  const run = start(
    process.execPath,
    ["-e", ""],
    { stdio: "ignore" },
    { wrapper: path.join(FIXTURES, "cut-report.mjs") },
  );
  const failure = await run.ended.then(
    () => undefined,
    (error: unknown) => error,
  );
  expect(failure).toBeInstanceOf(Error);
  expect(failure).not.toBeInstanceOf(SyntaxError);
  expect(String(failure)).toContain(
    "its wrapper ended 9/null without reporting the command's end",
  );
  expect(String(failure)).toContain('unreadable report "{\\"ended\\":{\\"co"');
});

it("refuses to stop what spawnOwned did not start", async () => {
  const child = new ChildProcess();
  await expect(
    stopOwnedProcess({
      child,
      label: "a stranger",
      ended: Promise.resolve({ code: 0, signal: null }),
    }),
  ).rejects.toThrow("was not started by spawnOwned");
});
