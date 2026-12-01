import { spawn } from "node:child_process";
import { mkdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const STDERR_BYTES = 16_384;

/**
 * Writes beside `file`, then renames into place, so a reader never sees half of it.
 * Its folder is made first: Playwright empties its output folder before the web
 * servers start, and the runner stops only on this file.
 */
function saveWhole(file, text) {
  const partial = `${file}.${process.pid}.partial`;
  try {
    mkdirSync(path.dirname(file), { recursive: true });
    writeFileSync(partial, text);
    renameSync(partial, file);
  } catch (failure) {
    rmSync(partial, { force: true });
    console.error("[page-server] could not save server failure:", failure);
  }
}

export function supervise({
  command,
  args,
  failureFile,
  spawnChild = spawn,
}) {
  const runtime = { executable: process.execPath, version: process.version };
  console.log(
    `[page-server] Node ${runtime.version}: ${runtime.executable}; stderr tail ${STDERR_BYTES} bytes`,
  );
  // The run's own log is where a reader checks which flags a page server had.
  console.log(`[page-server] runs: ${[command, ...args].join(" ")}`);
  const child = spawnChild(command, args, {
    stdio: ["ignore", "pipe", "pipe"],
  });
  let stopping = false;
  let finished = false;
  let abort;
  let stderr = Buffer.alloc(0);
  child.stdout.pipe(process.stdout);
  child.stderr.on("data", (chunk) => {
    process.stderr.write(chunk);
    const combined = Buffer.concat([stderr, chunk]);
    const lines = combined.toString("utf8").split("\n");
    abort ??= lines.slice(0, -1).find((line) => /abort:|FATAL ERROR/.test(line));
    // Keep the tail for diagnosis; forward the complete stream above.
    stderr = Buffer.from(combined.subarray(-STDERR_BYTES));
  });
  const stop = (signal) => {
    stopping = true;
    child.kill(signal);
  };
  const onTerm = () => stop("SIGTERM");
  const onInt = () => stop("SIGINT");
  process.once("SIGTERM", onTerm);
  process.once("SIGINT", onInt);
  return new Promise((resolve) => {
    const finish = (code, signal, error) => {
      if (finished) return;
      finished = true;
      process.off("SIGTERM", onTerm);
      process.off("SIGINT", onInt);
      if (!stopping) {
        const tail = stderr.toString("utf8");
        const cause = {
          runtime,
          code,
          signal,
          stderr: tail,
          stderrTailBytes: STDERR_BYTES,
          message: `page server aborted: ${abort ?? error?.message ?? `exit ${code}, signal ${signal}`}`,
        };
        console.error(`[page-server] ${cause.message}`);
        // The runner watches for this file and interrupts itself; a supervisor
        // signals no process it did not start.
        saveWhole(failureFile, JSON.stringify(cause));
      }
      resolve(stopping ? 0 : 1);
    };
    child.once("error", (error) => finish(null, null, error));
    child.once("exit", (code, signal) => finish(code, signal));
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const failureFile = process.env.XTASK_E2E_PAGE_SERVER_FAILURE;
  if (!failureFile) {
    throw new Error("page server requires its failure file");
  }
  const [command, ...args] = process.argv.slice(2);
  if (command !== process.execPath) {
    throw new Error(
      "page server must use the supervisor's recorded Node executable",
    );
  }
  process.exitCode = await supervise({ command, args, failureFile });
}
