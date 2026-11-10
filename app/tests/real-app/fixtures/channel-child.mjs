#!/usr/bin/env node
import { writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const mode = process.env.CHANNEL_FIXTURE_MODE;
let timer;
let finished = false;
let initialized = false;
let initializeReplySent = false;
const input = createInterface({ input: process.stdin });
const send = (value) => process.stdout.write(`${JSON.stringify(value)}\n`);
const finish = () => {
  if (finished) return;
  finished = true;
  clearTimeout(timer);
  input.close();
  process.stdin.destroy();
  if (process.env.CHANNEL_FIXTURE_MARKER)
    writeFileSync(process.env.CHANNEL_FIXTURE_MARKER, "cleanup complete");
};
const refuse = (reason) => {
  process.stderr.write(`fixture protocol rejected: ${reason}\n`);
  process.exitCode = 23;
  finish();
};
const object = (value) =>
  value !== null && typeof value === "object" && !Array.isArray(value);
const channelEvent = (content, meta) => ({
  jsonrpc: "2.0", method: "notifications/claude/channel",
  params: { content, meta },
});
// Every fixture owns a finite lifetime, including a failed parent assertion.
timer = setTimeout(finish, 8_000);
if (JSON.stringify(process.argv.slice(2)) !== JSON.stringify(["serve", "--board-channel", "fixture"]))
  refuse("argv");
if (mode === "early-exit") finish();
input.on("line", (line) => {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    refuse("JSON");
    return;
  }
  if (!object(message) || message.jsonrpc !== "2.0") {
    refuse("JSON-RPC envelope");
    return;
  }
  if (message.method === "initialize" && !initialized) {
    const params = message.params;
    if (typeof message.id !== "number" || !object(params) ||
      params.protocolVersion !== "2025-11-25" || !object(params.capabilities) ||
      !object(params.clientInfo) || typeof params.clientInfo.name !== "string" ||
      typeof params.clientInfo.version !== "string") {
      refuse("initialize shape");
      return;
    }
    initialized = true;
    if (mode === "no-reply-eof") {
      process.stdout.end();
      return;
    }
    if (mode === "rpc-error" || mode === "init-cleanup") {
      send({ jsonrpc: "2.0", id: message.id, error: { code: -32603, message: "fixture initialize refused" } });
      return;
    }
    if (mode === "invalid-initialize") {
      send({ jsonrpc: "2.0", id: message.id, result: {} });
      return;
    }
    const result = {
      protocolVersion: "2025-11-25", capabilities: {},
      serverInfo: { name: "channel-fixture", version: "1" },
    };
    const invalid = {
      "capabilities-null": ["capabilities", null],
      "capabilities-array": ["capabilities", []],
      "capabilities-primitive": ["capabilities", true],
      "serverInfo-null": ["serverInfo", null],
      "serverInfo-array": ["serverInfo", []],
      "serverInfo-primitive": ["serverInfo", "not an object"],
      "protocolVersion-number": ["protocolVersion", 42],
      "protocolVersion-null": ["protocolVersion", null],
    }[mode];
    if (invalid) result[invalid[0]] = invalid[1];
    if (mode === "initialize-wrong-jsonrpc") {
      send({ jsonrpc: "1.0", id: message.id, result });
      return;
    }
    if (mode === "initialize-missing-jsonrpc") {
      send({ id: message.id, result });
      return;
    }
    if (mode === "initialize-id-server-request") {
      send({ jsonrpc: "2.0", id: message.id, method: "fixture/server-request", result });
      setTimeout(() => {
        if (finished) return;
        initializeReplySent = true;
        send({ jsonrpc: "2.0", id: message.id, result });
      }, 100);
      return;
    }
    if (mode === "log-lines") process.stdout.write("\nfixture log before reply\n");
    send({ jsonrpc: "2.0", id: message.id, result });
    return;
  }
  if (!initialized || message.method !== "notifications/initialized" ||
    "id" in message || "params" in message) {
    refuse("initialized notification shape or order");
    return;
  }
  if (mode === "initialize-id-server-request" && !initializeReplySent) {
    refuse("initialized before real initialize response");
    return;
  }
  if (mode === "death-after-ready") {
    setTimeout(finish, 100);
  } else if (mode === "malformed-json") {
    process.stdout.write("{broken\n");
  } else if (mode === "invalid-event") {
    send(channelEvent(3, {}));
  } else if (mode === "truncated-json") {
    process.stdout.end('{"jsonrpc":"2.0","method":');
  } else if (mode === "whitespace-truncated-json") {
    process.stdout.end(' \t {"jsonrpc":"2.0","method":');
  } else if (mode === "mixed-meta-number" || mode === "mixed-meta-boolean") {
    send(channelEvent("valid metadata", { card_id: "fixture-card", extra: "allowed" }));
    send(channelEvent("invalid metadata", {
      card_id: "fixture-card", extra: mode === "mixed-meta-number" ? 7 : false,
    }));
  } else if (mode === "multibyte") {
    const bytes = Buffer.from(`${JSON.stringify(channelEvent("café 雪", { card_id: "fixture-card" }))}\n`);
    const split = bytes.indexOf(Buffer.from("雪")) + 1;
    process.stdout.write(bytes.subarray(0, split));
    setTimeout(() => process.stdout.write(bytes.subarray(split)), 30);
  } else {
    send({ jsonrpc: "2.0", method: "notifications/unrelated", params: {} });
    send(channelEvent("initialized received", { card_id: "fixture-card" }));
    if (mode === "two-cards") {
      send(channelEvent("second card", { card_id: "other-card", extra: "allowed" }));
      send(channelEvent("no card", {}));
    }
  }
});
input.on("close", () => {
  process.stdin.pause();
  clearTimeout(timer);
  if (finished) return;
  if (mode === "nonzero-eof") process.exitCode = 17;
  timer = setTimeout(finish, mode === "timeout" ? 5_400 : 100);
});
