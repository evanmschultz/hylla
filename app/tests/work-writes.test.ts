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
import { workWrites } from "./e2e/work-writes";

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
});
