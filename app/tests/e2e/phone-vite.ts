import type { ChildProcess } from "node:child_process";
import { createServer } from "node:net";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { FixtureBoundExpired, fixtureFailure } from "../fixture-bound";
import { spawnOwned, stopOwnedProcess, withinBound } from "../owned-process";
import { warmPhoneVite } from "../vite-warm-entry";

let owned: ReturnType<typeof launchPhoneVite> | null = null;

// Allocation releases the socket. strictPort makes a lost allocation-to-bind race
// fail loudly; callers must not retry or silently move to another port.
export async function freePort(): Promise<number> {
  return await new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close((error) => {
        if (error) reject(error);
        else if (
          typeof address === "object" &&
          address !== null &&
          address.port > 0
        )
          resolve(address.port);
        else reject(new Error("no positive TCP port allocated"));
      });
    });
  });
}

/** Ownership includes pending startup, so teardown cannot miss a late child. */
export function launchPhoneVite(app: string): {
  origin: Promise<string>;
  stop: () => Promise<void>;
} {
  const controller = new AbortController();
  const { signal } = controller;
  let vite: ChildProcess | undefined;
  let exited: Promise<void> | undefined;
  let cleanup: Promise<void> | undefined;
  const close = () => {
    cleanup ??=
      vite && exited ? stopOwnedProcess(vite, exited) : Promise.resolve();
    return cleanup;
  };
  const origin = (async () => {
    const port = await withinBound(
      freePort(),
      5_000,
      "phone Vite port allocation",
    );
    signal.throwIfAborted();
    const at = `http://localhost:${port}`;
    vite = spawnOwned(
      path.join(app, "node_modules/.bin/vite"),
      ["--mode", "mobile", "--port", String(port), "--strictPort"],
      { cwd: app, stdio: ["ignore", "pipe", "pipe"] },
    );
    const log: string[] = [];
    let spawnError: Error | undefined;
    vite.stdout?.on("data", (bytes) => log.push(String(bytes)));
    vite.stderr?.on("data", (bytes) => log.push(String(bytes)));
    vite.once("error", (error) => {
      spawnError = error;
    });
    const child = vite;
    exited = new Promise<void>((resolve) =>
      child.once("close", () => resolve()),
    );
    try {
      const deadline = Date.now() + 60_000;
      for (;;) {
        signal.throwIfAborted();
        if (spawnError) throw spawnError;
        if (vite.exitCode !== null || vite.signalCode !== null)
          throw new Error(`Vite exited ${vite.exitCode}/${vite.signalCode}`);
        const remaining = deadline - Date.now();
        if (remaining <= 0)
          throw new FixtureBoundExpired(
            `Vite never answered on ${at} within 60000ms`,
          );
        let response: Response | undefined;
        try {
          response = await fetch(`${at}/mobile.html`, {
            signal: AbortSignal.any([signal, AbortSignal.timeout(remaining)]),
          });
        } catch {
          signal.throwIfAborted();
          // Socket readiness only; entry compilation below gets one attempt.
        }
        if (response) {
          if (!response.ok)
            throw new Error(`Vite document HTTP ${response.status}`);
          break;
        }
        try {
          await delay(250, undefined, { signal });
        } catch (error) {
          // Node wraps the owner's reason in AbortError at this timer boundary.
          signal.throwIfAborted();
          throw error;
        }
      }
      await warmPhoneVite(at, signal);
      signal.throwIfAborted();
      return at;
    } catch (cause) {
      let failure = cause;
      try {
        await close();
      } catch (error) {
        failure = new AggregateError(
          [cause, error],
          "phone Vite startup and cleanup failed",
        );
      }
      if (signal.aborted && failure === signal.reason) throw failure;
      throw fixtureFailure(
        `phone Vite (${app}) failed:\n${log.join("")}`,
        failure,
      );
    }
  })();
  // A test timeout can reach teardown before its caller observes startup rejection.
  void origin.catch(() => {});
  let stopping: Promise<void> | undefined;
  return {
    origin,
    stop: () => {
      stopping ??= (async () => {
        controller.abort(new Error("phone Vite startup cancelled by owner"));
        const results = await Promise.allSettled([origin, close()]);
        const failures = results.flatMap((result) =>
          result.status === "rejected" && result.reason !== signal.reason
            ? [result.reason]
            : [],
        );
        if (failures.length)
          throw fixtureFailure(
            "phone Vite startup or teardown failed",
            new AggregateError(failures, "owned startup and cleanup results"),
          );
      })();
      return stopping;
    },
  };
}

/** One mobile-mode server per serial worker; parallel optimizers share its cache. */
export function phoneOrigin(): Promise<string> {
  owned ??= launchPhoneVite(path.resolve(import.meta.dirname, "../.."));
  return owned.origin;
}

/** Ends only this worker's owned process group and joins its warmup. */
export async function stopPhoneVite(): Promise<void> {
  const server = owned;
  if (!server) return;
  try {
    await server.stop();
  } finally {
    if (owned === server) owned = null;
  }
}
