import { type ChildProcess, spawn } from "node:child_process";
import { createServer } from "node:net";
import path from "node:path";

/**
 * The phone build, served by its own Vite in `--mode mobile`: the mode the iOS
 * app is built in, so the phone's IPC redirect and phone-only wording are what
 * a spec sees. The desktop dev server would serve the same page with the
 * desktop's module graph.
 *
 * ONE server per worker, started on first use. Every Vite in mobile mode shares
 * the phone's dependency cache, and two starting at once re-optimize it out
 * from under each other, so a spec using this runs serially.
 */

let vite: ChildProcess | null = null;
let started: Promise<string> | null = null;

async function freePort(): Promise<number> {
  return await new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() =>
        typeof address === "object" && address !== null
          ? resolve(address.port)
          : reject(new Error("no port")),
      );
    });
  });
}

async function startVite(): Promise<string> {
  const port = await freePort();
  const origin = `http://localhost:${port}`;
  const app = path.resolve(import.meta.dirname, "../..");
  // Detached, so the whole group — Vite and its esbuild children — goes on kill.
  vite = spawn(
    path.join(app, "node_modules/.bin/vite"),
    ["--mode", "mobile", "--port", String(port), "--strictPort"],
    { cwd: app, detached: true, stdio: ["ignore", "pipe", "pipe"] },
  );
  const log: string[] = [];
  vite.stdout?.on("data", (d) => log.push(String(d)));
  vite.stderr?.on("data", (d) => log.push(String(d)));
  const deadline = Date.now() + 60_000;
  for (;;) {
    if (vite.exitCode !== null) {
      throw new Error(`phone Vite exited ${vite.exitCode}:\n${log.join("")}`);
    }
    try {
      if ((await fetch(`${origin}/mobile.html`)).ok) return origin;
    } catch {
      // Not bound yet.
    }
    if (Date.now() > deadline) {
      throw new Error(
        `phone Vite never answered on ${origin}:\n${log.join("")}`,
      );
    }
    await new Promise((r) => setTimeout(r, 250));
  }
}

/** The phone build's origin, starting its Vite on first use. */
export function phoneOrigin(): Promise<string> {
  started ??= startVite();
  return started;
}

/** Ends the phone Vite this worker started; for a spec's `afterAll`. */
export function stopPhoneVite(): void {
  if (vite?.pid !== undefined && vite.exitCode === null) {
    process.kill(-vite.pid, "SIGTERM");
  }
  vite = null;
  started = null;
}
