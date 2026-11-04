import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const STDERR_BYTES = 16_384;

export function supervise({
  command,
  args,
  ownerPid,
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
        try {
          writeFileSync(failureFile, JSON.stringify(cause));
          console.error(`[page-server] ${cause.message}`);
        } catch (failure) {
          console.error("[page-server] could not save server failure:", failure);
        }
        // The runner owns this supervisor. Its normal interrupt drains workers and reports.
        try {
          process.kill(ownerPid, "SIGINT");
        } catch (failure) {
          if (failure.code !== "ESRCH")
            console.error("[page-server] runner interrupt failed:", failure);
        }
      }
      resolve(stopping ? 0 : 1);
    };
    child.once("error", (error) => finish(null, null, error));
    child.once("exit", (code, signal) => finish(code, signal));
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const ownerPid = Number(process.env.XTASK_E2E_RUNNER_PID);
  const failureFile = process.env.XTASK_E2E_PAGE_SERVER_FAILURE;
  if (!Number.isSafeInteger(ownerPid) || ownerPid <= 1 || !failureFile) {
    throw new Error("page server requires its owning runner PID and failure file");
  }
  const [command, ...args] = process.argv.slice(2);
  if (command !== process.execPath) {
    throw new Error(
      "page server must use the supervisor's recorded Node executable",
    );
  }
  process.exitCode = await supervise({ command, args, ownerPid, failureFile });
}
