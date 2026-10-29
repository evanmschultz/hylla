import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer, type ViteDevServer } from "vite";
import { FixtureBoundExpired } from "../fixture-bound";
import { nestedEnv, nestedRunFailure } from "../nested-runner";
import { stopOwnedProcess, withinBound } from "../owned-process";
import { freePort } from "./phone-vite";
import { expect, test } from "./protocol-capture";

/**
 * One nested runner on `config`, its setup failing as `probe` says, read through
 * its own JSON report. The nested run owns no Vite: its setup fails at once.
 */
async function nestedProbe(
  info: { outputPath: (name: string) => string },
  probe: "expiry" | "real",
): Promise<Error | null> {
  const app = path.resolve(import.meta.dirname, "../..");
  const report = info.outputPath(`nested-${probe}-report.json`);
  // The gate names its own JSON report in this variable; a nested run must
  // write neither there nor anywhere but its own path.
  const outer = info.outputPath(`outer-${probe}-report.json`);
  const output: string[] = [];
  const cli = fileURLToPath(import.meta.resolve("@playwright/test/cli"));
  const child = spawn(
    process.execPath,
    [
      cli,
      "test",
      "-c",
      "tests/fixtures/vite-warm-entry/nested-failure.config.ts",
    ],
    {
      cwd: app,
      env: nestedEnv({
        ...process.env,
        PLAYWRIGHT_JSON_OUTPUT_FILE: outer,
        HYLLA_NESTED_PROBE: probe,
        HYLLA_WARM_PROBE_REPORT: report,
        HYLLA_WARM_PROBE_OUTPUT: info.outputPath(`nested-${probe}-output`),
      }),
      detached: true,
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  child.stdout?.on("data", (bytes) => output.push(String(bytes)));
  child.stderr?.on("data", (bytes) => output.push(String(bytes)));
  const exited = new Promise<{
    code: number | null;
    signal: NodeJS.Signals | null;
  }>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) => resolve({ code, signal }));
  });
  try {
    const result = await withinBound(exited, 20_000, `nested ${probe} probe`);
    expect(
      existsSync(outer),
      "the nested run wrote the outer run's report",
    ).toBe(false);
    return nestedRunFailure(result, report, output.join(""));
  } finally {
    await stopOwnedProcess(child, exited);
  }
}

// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this probe needs no fixtures.
test("a nested setup's bound expiry is raised as that expiry", async ({}, info) => {
  test.skip(info.project.name !== "desktop-1280x800", "one runner probe");
  const failure = await nestedProbe(info, "expiry");
  expect(failure).toBeInstanceOf(FixtureBoundExpired);
  expect(failure?.message).toMatch(
    /^HYLLA_FIXTURE_BOUND_EXPIRED: nested runner: .*shell readiness exceeded 30000ms/,
  );
});

// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this probe needs no fixtures.
test("any other nested failure stays real", async ({}, info) => {
  test.skip(info.project.name !== "desktop-1280x800", "one runner probe");
  const failure = await nestedProbe(info, "real");
  expect(failure).toBeInstanceOf(Error);
  expect(failure).not.toBeInstanceOf(FixtureBoundExpired);
  expect(failure?.message).not.toMatch(/^HYLLA_FIXTURE_BOUND_EXPIRED/);
  expect(failure?.message).toContain("the shell never rendered");
});

// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this probe needs no fixtures.
test("an expiry beside a real error, or a failure with no error, stays real", async ({}, info) => {
  test.skip(info.project.name !== "desktop-1280x800", "one runner probe");
  const failed = { code: 1, signal: null };
  const expiry = { message: "Error: HYLLA_FIXTURE_BOUND_EXPIRED: setup bound" };
  for (const [name, report] of [
    [
      "mixed",
      {
        errors: [expiry],
        suites: [
          {
            specs: [
              {
                tests: [
                  {
                    results: [
                      { errors: [{ message: "Error: expected 2 to be 3" }] },
                    ],
                  },
                ],
              },
            ],
          },
        ],
      },
    ],
    ["empty", { errors: [], suites: [] }],
  ] as const) {
    const at = info.outputPath(`${name}-report.json`);
    await writeFile(at, JSON.stringify(report));
    const failure = nestedRunFailure(failed, at, `${name} output`);
    expect(failure, name).toBeInstanceOf(Error);
    expect(failure, name).not.toBeInstanceOf(FixtureBoundExpired);
  }
});

// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this probe needs no fixtures.
test("two live Vite servers bind distinct positive requested addresses without hopping", async ({}, info) => {
  test.skip(
    info.project.name !== "desktop-1280x800",
    "one allocation regression, no browser",
  );
  const app = path.resolve(import.meta.dirname, "../..");
  const servers: ViteDevServer[] = [];
  const addresses: { address: string; port: number }[] = [];
  let failure: unknown;
  try {
    for (let index = 0; index < 2; index++) {
      const port = await withinBound(
        freePort(),
        5_000,
        "probe port allocation",
      );
      expect(port).toBeGreaterThan(0);
      const vite = await createServer({
        configFile: path.join(app, "vite.config.ts"),
        root: app,
        mode: "development",
        server: { host: "127.0.0.1", port, strictPort: true, open: false },
      });
      servers.push(vite);
      expect(vite.config.server.port).toBe(port);
      expect(vite.config.server.strictPort).toBe(true);
      await withinBound(vite.listen(), 5_000, "allocation probe Vite listen");
      const address = vite.httpServer?.address();
      if (!address || typeof address === "string")
        throw new Error("probe Vite has no TCP address");
      expect({ address: address.address, port: address.port }).toEqual({
        address: "127.0.0.1",
        port,
      });
      addresses.push(address);
    }
    expect(addresses[0].port).not.toBe(addresses[1].port);
    // Both owners stay live while each requested address answers.
    for (const address of addresses) {
      expect(
        (
          await fetch(`http://${address.address}:${address.port}/`, {
            signal: AbortSignal.timeout(5_000),
          })
        ).ok,
      ).toBe(true);
    }
  } catch (error) {
    failure = error;
  } finally {
    const cleanup = await Promise.allSettled(
      servers.map((vite) =>
        withinBound(vite.close(), 5_000, "allocation probe Vite cleanup"),
      ),
    );
    const errors = cleanup.flatMap((result) =>
      result.status === "rejected" ? [result.reason] : [],
    );
    if (errors.length)
      failure = new AggregateError(
        failure === undefined ? errors : [failure, ...errors],
        "allocation probe or cleanup failed",
      );
  }
  if (failure !== undefined) throw failure;
});

// This owns another runner and Vite, not another Rust build or data directory.
// biome-ignore lint/correctness/noEmptyPattern: Playwright requires destructuring; this probe needs no fixtures.
test("setup holds workers behind the real Vite entry response", async ({}, info) => {
  test.skip(
    info.project.name !== "desktop-1280x800",
    "one setup probe, desktop width",
  );
  const app = path.resolve(import.meta.dirname, "../..");
  const events: string[] = [];
  let markHeld!: () => void;
  const held = new Promise<void>((resolve) => {
    markHeld = resolve;
  });
  let releaseEntry!: () => void;
  const release = new Promise<void>((resolve) => {
    releaseEntry = resolve;
  });
  const port = await withinBound(
    freePort(),
    5_000,
    "ordering probe port allocation",
  );
  const vite = await createServer({
    configFile: path.join(app, "vite.config.ts"),
    root: app,
    mode: "development",
    server: { host: "127.0.0.1", port, strictPort: true, open: false },
    plugins: [
      {
        name: "hold-real-main-entry",
        configureServer(server) {
          // Before Vite's transform middleware; next() still serves the real module.
          server.middlewares.use((req, res, next) => {
            const pathname = new URL(req.url ?? "/", "http://localhost")
              .pathname;
            if (pathname === "/__warm_probe_worker") {
              events.push("worker");
              res.end("recorded");
              return;
            }
            if (pathname === "/src/main.tsx" && !events.includes("held")) {
              events.push("held");
              markHeld();
              void release.then(() => next());
              return;
            }
            next();
          });
        },
      },
    ],
  });
  let child: ReturnType<typeof spawn> | undefined;
  let exited:
    | Promise<{ code: number | null; signal: NodeJS.Signals | null }>
    | undefined;
  const output: string[] = [];
  const report = info.outputPath("nested-report.json");
  let failure: unknown;
  try {
    await vite.listen();
    const address = vite.httpServer?.address();
    if (!address || typeof address === "string")
      throw new Error("probe Vite has no TCP address");
    expect({ address: address.address, port: address.port }).toEqual({
      address: "127.0.0.1",
      port,
    });
    const origin = `http://127.0.0.1:${port}`;
    const env = nestedEnv({ ...process.env });
    // Exercise the no-DB early-return path without letting nested teardown
    // remove the outer runner's pinned binaries or touch its seeded databases.
    for (const key of [
      "HYLLA_SETTINGS_DB",
      "HYLLA_WORK_DB",
      "HYLLA_E2E_BIN_DIR",
    ])
      delete env[key];
    env.HYLLA_WARM_PROBE_ORIGIN = origin;
    env.HYLLA_E2E_VITE_ORIGIN = origin;
    env.HYLLA_WARM_PROBE_OUTPUT = info.outputPath("nested-output");
    env.HYLLA_WARM_PROBE_REPORT = report;
    const cli = fileURLToPath(import.meta.resolve("@playwright/test/cli"));
    child = spawn(
      process.execPath,
      [
        cli,
        "test",
        "-c",
        "tests/fixtures/vite-warm-entry/playwright.config.ts",
      ],
      {
        cwd: app,
        env,
        detached: true,
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
    child.stdout?.on("data", (bytes) => output.push(String(bytes)));
    child.stderr?.on("data", (bytes) => output.push(String(bytes)));
    const runner = child;
    exited = new Promise((resolve, reject) => {
      runner.once("error", reject);
      runner.once("close", (code, signal) => resolve({ code, signal }));
    });
    // No timed sleep: either an actual main.tsx request arrives or the child
    // ends with its complete output. Release only after observing that request.
    await Promise.race([
      held,
      exited.then((result) => {
        throw new Error(
          `nested runner ended before entry hold: ${JSON.stringify(result)}\n${output.join("")}`,
        );
      }),
    ]);
    events.push("released");
    releaseEntry();
    const nested = nestedRunFailure(await exited, report, output.join(""));
    if (nested) throw nested;
    expect(
      events,
      `worker must follow release of actual /src/main.tsx\n${output.join("")}`,
    ).toEqual(["held", "released", "worker"]);
  } catch (error) {
    failure = error;
  } finally {
    releaseEntry();
    const cleanup = await Promise.allSettled([
      child && exited ? stopOwnedProcess(child, exited) : Promise.resolve(),
      withinBound(vite.close(), 5_000, "probe Vite cleanup"),
    ]);
    const errors = cleanup.flatMap((result) =>
      result.status === "rejected" ? [result.reason] : [],
    );
    if (errors.length)
      failure = new AggregateError(
        failure === undefined ? errors : [failure, ...errors],
        "ordering probe or cleanup failed",
      );
    await info.attach("nested-runner-output", {
      body: output.join(""),
      contentType: "text/plain",
    });
    await info.attach("entry-order", {
      body: JSON.stringify(events),
      contentType: "application/json",
    });
  }
  if (failure !== undefined) throw failure;
});
