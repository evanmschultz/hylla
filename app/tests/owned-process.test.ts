// @vitest-environment node
import { type ChildProcess, spawn } from "node:child_process";
import { afterEach, expect, it, vi } from "vitest";
import { FixtureBoundExpired } from "./fixture-bound";
import {
  OWNED_PROCESS_STOP_BOUND_MS,
  spawnOwned,
  stopOwnedProcess,
} from "./owned-process";

/** A child that lives until it is stopped. */
const IDLE = ["-e", "setInterval(() => {}, 1000)"];

/** Every child this file started, each with its close, ended after each test. */
const started: { child: ChildProcess; closed: Promise<unknown> }[] = [];

function track(child: ChildProcess) {
  const closed = new Promise((resolve) => child.once("close", resolve));
  started.push({ child, closed });
  return closed;
}

afterEach(async () => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  for (const { child, closed } of started.splice(0)) {
    if (child.exitCode === null && child.signalCode === null)
      child.kill("SIGKILL");
    await closed;
  }
});

it("refuses a child it did not spawn as its own group, before any signal", async () => {
  // Detached, so a group signal would reach it if the refusal were missing.
  const child = spawn(process.execPath, IDLE, {
    detached: true,
    stdio: "ignore",
  });
  const closed = track(child);
  await new Promise((resolve) => child.once("spawn", resolve));
  await expect(stopOwnedProcess(child, closed)).rejects.toThrow(
    /not spawned by spawnOwned/,
  );
  await new Promise((resolve) => setTimeout(resolve, 200));
  expect([child.exitCode, child.signalCode]).toEqual([null, null]);
  child.kill();
  await closed;
  expect(child.signalCode).toBe("SIGTERM");
});

it("stops a child spawnOwned started", async () => {
  const child = spawnOwned(process.execPath, IDLE, { stdio: "ignore" });
  const closed = track(child);
  await new Promise((resolve) => child.once("spawn", resolve));
  await stopOwnedProcess(child, closed);
  expect(child.signalCode).toBe("SIGTERM");
});

it("sends nothing to an owned child that has already exited", async () => {
  const child = spawnOwned(process.execPath, ["-e", ""], { stdio: "ignore" });
  const closed = track(child);
  await closed;
  const kill = vi.spyOn(process, "kill");
  await expect(stopOwnedProcess(child, closed)).resolves.toBeUndefined();
  expect(kill).not.toHaveBeenCalled();
});

it("rejects with the bound's expiry when the child's close never comes", async () => {
  const child = spawnOwned(process.execPath, IDLE, { stdio: "ignore" });
  track(child);
  await new Promise((resolve) => child.once("spawn", resolve));
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const stopping = stopOwnedProcess(child, new Promise(() => {}));
  const expired = expect(stopping).rejects.toThrow(FixtureBoundExpired);
  await vi.advanceTimersByTimeAsync(OWNED_PROCESS_STOP_BOUND_MS);
  await expired;
  await expect(stopping).rejects.toThrow(
    `owned child pid=${child.pid} cleanup exceeded ${OWNED_PROCESS_STOP_BOUND_MS}ms`,
  );
});
