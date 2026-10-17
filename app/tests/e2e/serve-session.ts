import { spawn } from "node:child_process";

/**
 * One `hylla serve` session for `work-writes.ts`, run as its own process so
 * the helper can stay synchronous for its many callers.
 *
 * WHY not `spawnSync` with `input`: that closes serve's input the moment the
 * calls are written, and rmcp then waits only a bounded time for replies still
 * in flight before dropping them, so a loaded machine lost answers. Here the
 * input stays open until every expected id has answered, and only then closes.
 *
 * Reads `{ bin, args, input, ids }` as JSON on stdin; passes serve's stdout
 * through unchanged and exits with serve's code.
 */

interface Session {
  bin: string;
  args: string[];
  input: string;
  ids: number[];
}

const chunks: Buffer[] = [];
for await (const chunk of process.stdin) chunks.push(chunk as Buffer);
const session = JSON.parse(Buffer.concat(chunks).toString("utf8")) as Session;

const waiting = new Set(session.ids);
const serve = spawn(session.bin, session.args, {
  stdio: ["pipe", "pipe", "inherit"],
});

// The helper's own timeout ends this process; serve must go with it, and the
// helper's error should say which answers never came.
process.once("SIGTERM", () => {
  process.stderr.write(
    `serve-session: stopped with no answer yet to ids ${[...waiting].join(", ")}\n`,
  );
  serve.kill("SIGTERM");
  process.exit(1);
});

serve.on("error", (error) => {
  process.stderr.write(
    `serve-session: ${session.bin} failed: ${error.message}\n`,
  );
  process.exit(1);
});

// A serve that exits early leaves its input closed under us; that exit, and
// the answers it never gave, are what the helper reports.
serve.stdin.on("error", (error) => {
  process.stderr.write(`serve-session: writing to serve: ${error.message}\n`);
});

let partial = "";
serve.stdout.setEncoding("utf8");
serve.stdout.on("data", (chunk: string) => {
  process.stdout.write(chunk);
  partial += chunk;
  const lines = partial.split("\n");
  partial = lines.pop() ?? "";
  for (const line of lines) {
    if (!line.startsWith("{")) continue;
    let id: unknown;
    try {
      id = (JSON.parse(line) as { id?: unknown }).id;
    } catch {
      // The helper parses every line again and fails loud on this one.
      continue;
    }
    if (typeof id === "number") waiting.delete(id);
  }
  if (waiting.size === 0 && !serve.stdin.writableEnded) serve.stdin.end();
});

serve.on("close", (code, signal) => {
  if (signal !== null)
    process.stderr.write(`serve-session: serve ended on ${signal}\n`);
  process.exitCode = code ?? 1;
});

serve.stdin.write(session.input);
