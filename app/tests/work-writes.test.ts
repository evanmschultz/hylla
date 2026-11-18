import { spawnSync } from "node:child_process";
import {
  chmodSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { E2E_RUNS } from "./checkout-own";
import {
  SLOW_SESSION_MS,
  sessionTimes,
  slowSessionLine,
  workWrites,
} from "./e2e/work-writes";

/**
 * A server that answers slower than it drains. rmcp's stdio service, once its
 * input closes, waits a bounded time for replies still in flight and then
 * drops them; on a loaded machine a real `hylla serve` answers past that
 * bound. This stand-in keeps the same shape at a scale a test can afford:
 * each call answers after `ANSWER_MS`, and closed input leaves `DRAIN_MS`.
 *
 * It also refuses a call that arrives while an earlier one is unanswered.
 * rmcp runs the requests it has read concurrently, so a later call naming what
 * an earlier one creates could run first; `serve-session.ts` must send each
 * call only once the one before it has answered, and this refusal is what
 * makes a session that sends them all at once fail here. Each answer carries
 * the call's place in the run, so a test sees the order they ran in.
 */
const ANSWER_MS = 400;
const DRAIN_MS = 50;

const SLOW_SERVE = `#!/usr/bin/env node
let buffered = "";
let pending = 0;
let ran = 0;
let closed = false;
const answer = (id, result) => {
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
};
const refuse = (id, message) => {
  process.stdout.write(
    JSON.stringify({ jsonrpc: "2.0", id, error: { code: -32600, message } }) + "\\n",
  );
};
const settle = () => {
  if (closed && pending === 0) process.exit(0);
};
process.stdin.on("data", (chunk) => {
  buffered += chunk;
  let at;
  while ((at = buffered.indexOf("\\n")) >= 0) {
    const line = buffered.slice(0, at);
    buffered = buffered.slice(at + 1);
    if (line.trim() === "") continue;
    const msg = JSON.parse(line);
    if (typeof msg.id !== "number") continue;
    if (msg.method === "initialize") {
      answer(msg.id, { protocolVersion: "2025-11-25", capabilities: {} });
      continue;
    }
    if (pending > 0) {
      refuse(msg.id, "overlap: " + msg.params.name + " arrived before the call before it answered");
      continue;
    }
    pending += 1;
    ran += 1;
    const order = ran;
    setTimeout(() => {
      answer(msg.id, { structuredContent: { called: msg.params.name, order } });
      pending -= 1;
      settle();
    }, ${ANSWER_MS});
  }
});
process.stdin.on("end", () => {
  closed = true;
  setTimeout(() => process.exit(0), ${DRAIN_MS});
  settle();
});
`;

describe("work-writes against a server slower than its drain", () => {
  const own = realpathSync(
    mkdtempSync(path.join(tmpdir(), "hylla-slow-serve-")),
  );
  const saved = {
    bin: process.env.HYLLA_E2E_HYLLA_BIN,
    workDb: process.env.HYLLA_WORK_DB,
  };
  beforeAll(() => {
    const bin = path.join(own, "slow-serve");
    writeFileSync(bin, SLOW_SERVE);
    chmodSync(bin, 0o755);
    process.env.HYLLA_E2E_HYLLA_BIN = bin;
    process.env.HYLLA_WORK_DB = path.join(
      E2E_RUNS,
      "run-1",
      "hylla-data",
      "work.db",
    );
  });
  afterAll(() => {
    for (const [key, value] of [
      ["HYLLA_E2E_HYLLA_BIN", saved.bin],
      ["HYLLA_WORK_DB", saved.workDb],
    ] as const) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    rmSync(own, { recursive: true, force: true });
  });

  it("gets every answer before it closes serve's input", () => {
    const results = workWrites(
      [
        ["hylla_card_create", {}],
        ["hylla_card_edit", {}],
        ["hylla_card_move", {}],
      ],
      undefined,
      own,
    );
    expect(results).toEqual([
      { called: "hylla_card_create", order: 1 },
      { called: "hylla_card_edit", order: 2 },
      { called: "hylla_card_move", order: 3 },
    ]);
  });

  it("sends each call only once the one before it has answered", () => {
    const tools = [
      "hylla_card_create",
      "hylla_card_comment",
      "hylla_card_edit",
      "hylla_card_move",
    ];
    const results = workWrites(
      tools.map((tool) => [tool, {}] as const),
      undefined,
      own,
    );
    expect(results).toEqual(
      tools.map((called, i) => ({ called, order: i + 1 })),
    );
  });

  it("writes its own times as one line on stderr", () => {
    const lines = [
      { jsonrpc: "2.0", id: 1, method: "initialize", params: {} },
      { jsonrpc: "2.0", method: "notifications/initialized" },
      {
        jsonrpc: "2.0",
        id: 2,
        method: "tools/call",
        params: { name: "hylla_card_create", arguments: {} },
      },
    ].map((l) => JSON.stringify(l));
    const run = spawnSync(
      process.execPath,
      [path.join(import.meta.dirname, "e2e", "serve-session.ts")],
      {
        input: JSON.stringify({
          bin: path.join(own, "slow-serve"),
          args: [],
          lines,
        }),
        encoding: "utf8",
        timeout: 30_000,
        cwd: own,
      },
    );
    expect(run.status).toBe(0);
    // Its stdout stays serve's alone.
    expect(run.stdout.trim().split("\n")).toHaveLength(2);
    const times = sessionTimes(run.stderr);
    expect(times).not.toBeNull();
    if (times === null) return;
    expect(times.firstAnswerMs).not.toBeNull();
    expect(times.scriptMs).toBeLessThanOrEqual(times.spawnMs);
    expect(times.spawnMs).toBeLessThanOrEqual(times.firstAnswerMs ?? 0);
    // The call answers `ANSWER_MS` after the first answer.
    expect(times.closeMs - (times.firstAnswerMs ?? 0)).toBeGreaterThanOrEqual(
      ANSWER_MS - 50,
    );
  });
});

describe("slowSessionLine", () => {
  const times = JSON.stringify({
    scriptMs: 30,
    spawnMs: 35,
    firstAnswerMs: 6300,
    closeMs: 6380,
  });

  it("says nothing for a session under the threshold", () => {
    expect(
      slowSessionLine(
        SLOW_SESSION_MS - 1,
        `serve-session: times ${times}\n`,
        1,
      ),
    ).toBeNull();
  });

  it("splits a slow session into its parts", () => {
    const line = slowSessionLine(6420, `serve-session: times ${times}\n`, 1);
    expect(line).not.toBeNull();
    // 6420 in all; (6420 - 6380) + 30 before the script ran; 6300 - 35 from
    // spawn to the first answer; 6380 - 6300 for the calls after it.
    for (const part of ["6420 ms", "70 ms", "6265 ms", "80 ms", "1 call"])
      expect(line).toContain(part);
    expect(line).toContain("waited on this test helper");
    expect(line?.endsWith("\n")).toBe(true);
    expect(line?.trimEnd()).not.toContain("\n");
  });

  it("finds the times line after other stderr lines", () => {
    const line = slowSessionLine(
      6420,
      `some serve log\nanother line\nserve-session: times ${times}\n`,
      2,
    );
    expect(line).toContain("6265 ms");
    expect(line).toContain("2 calls");
  });

  it("still gives the whole time when the session gave no times", () => {
    for (const stderr of ["", "serve-session: times {not json\n"]) {
      const line = slowSessionLine(6420, stderr, 1);
      expect(line).toContain("6420 ms");
      expect(line).toContain("gave no times");
      expect(line).toContain("waited on this test helper");
    }
  });

  it("says when serve never answered", () => {
    const silent = JSON.stringify({
      scriptMs: 30,
      spawnMs: 35,
      firstAnswerMs: null,
      closeMs: 6380,
    });
    const line = slowSessionLine(6420, `serve-session: times ${silent}\n`, 1);
    expect(line).toContain("6345 ms from spawning serve to its close");
    expect(line).toContain("no answer");
  });
});
