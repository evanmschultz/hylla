import { spawn, spawnSync } from "node:child_process";
import {
  chmodSync,
  closeSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const harness = join(here, "self-pair.sh");
const declare = join(here, "declare.sh");
const seed = join(
  here,
  "../../../crates/hylla-settings/seed/phone_link_full_app.json",
);
const shippedFullApp: string[] = JSON.parse(readFileSync(seed, "utf8"));

const roots: string[] = [];
const fds: number[] = [];
const servers: Server[] = [];
afterEach(async () => {
  for (const fd of fds.splice(0)) closeSync(fd);
  for (const server of servers.splice(0))
    await new Promise((done) => server.close(done));
  for (const root of roots.splice(0))
    rmSync(root, { recursive: true, force: true });
});

/** The scratch-root declaration, never the developer's real one. */
function scratchEnv(root: string): NodeJS.ProcessEnv {
  const env = { ...process.env, CASCADE_SCRATCH_ROOT: root };
  delete env.CASCADE_SCRATCH_REQUIRE_MOUNT;
  return env;
}

/**
 * The harness only reaches a device after the two builds, so the phone-build
 * step is observable with the tools it shells out to stubbed: `pnpm` succeeds
 * for the desktop bundle and fails for the signed phone build, `cargo` leaves
 * the binary the next line demands and records the config it was built with.
 */
function stubbedRoot(): { root: string; bin: string } {
  const root = mkdtempSync(join(tmpdir(), "self-pair-"));
  roots.push(root);
  const bin = join(root, "bin");
  mkdirSync(bin, { recursive: true });
  const stub = (name: string, body: string) => {
    const path = join(bin, name);
    writeFileSync(path, `#!/usr/bin/env bash\n${body}\n`);
    chmodSync(path, 0o755);
  };
  stub(
    "pnpm",
    `echo "pnpm $*" >> "${root}/calls"; case "$1" in ios:build:sim:dev:signed) exit 2 ;; *) exit 0 ;; esac`,
  );
  stub(
    "cargo",
    `echo "cargo $*" >> "${root}/calls"; printf '%s' "\${TAURI_CONFIG-}" > "${root}/tauri-config"; mkdir -p "$CARGO_TARGET_DIR/debug" && : > "$CARGO_TARGET_DIR/debug/hylla-app" && chmod +x "$CARGO_TARGET_DIR/debug/hylla-app"`,
  );
  return { root, bin };
}

function runHarness(args: string[]) {
  const { root, bin } = stubbedRoot();
  const run = spawnSync("bash", [harness, ...args], {
    encoding: "utf8",
    env: {
      ...scratchEnv(root),
      PATH: `${bin}:${process.env.PATH}`,
      SELFPAIR_ROOT: join(root, "work"),
      SELFPAIR_TARGET: join(root, "target"),
    },
  });
  const calls = existsSync(join(root, "calls"))
    ? readFileSync(join(root, "calls"), "utf8")
    : "";
  return { run, root, calls };
}

describe("self-pair.sh", () => {
  it("parses, including the steps past the phone build no stub reaches", () => {
    for (const script of [harness, declare]) {
      const run = spawnSync("bash", ["-n", script], { encoding: "utf8" });
      expect({ script, status: run.status, stderr: run.stderr }).toEqual({
        script,
        status: 0,
        stderr: "",
      });
    }
  });

  it("stops when the signed phone build fails, rather than pairing a previous build", () => {
    const { run } = runHarness(["stub"]);
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    expect(run.stdout).not.toContain("turning the phone link on");
    // Spawns real processes — bash and three stubs. Their launch time scales
    // with machine load, not with this code, so 5 s is too tight to bound it.
  }, 30_000);

  // Built as `app.hylla`, the desktop would read and write the installed
  // app's own state outside HYLLA_DATA_DIR, which macOS keys by identifier.
  it("builds the desktop as a lane test app named after the tag, never app.hylla", () => {
    const { run, root } = runHarness(["stub"]);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    const config = JSON.parse(readFileSync(join(root, "tauri-config"), "utf8"));
    expect(config.identifier).toBe("app.hylla.test.stub");
  }, 30_000);

  it("refuses a tag a test identifier cannot carry, before building anything", () => {
    const { run, calls } = runHarness(["Not_A_Job"]);
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("lowercase");
    expect(calls).toBe("");
  }, 30_000);

  it("refuses a list that does not ship, before building anything", () => {
    for (const list of ["board", "files", ""]) {
      const { run, calls } = runHarness(["--declare", list, "stub"]);
      expect({ list, status: run.status }).toEqual({ list, status: 3 });
      expect(run.stderr).toContain("the one that ships is full-app");
      expect(calls).toBe("");
    }
  }, 30_000);

  it("takes --declare full-app and goes on to build", () => {
    const { run, calls } = runHarness(["--declare", "full-app", "stub"]);
    expect(run.stderr).toContain("the signed phone build failed or refused");
    expect(calls).toContain("cargo build");
  }, 30_000);
});

type Invoked = { cmd: string; args: Record<string, unknown> };

/**
 * A desktop answering on a WebDriver port the way the wdio build does. It runs
 * in THIS process, so the real `lsof` finds this process listening on the
 * port and sees the settings.db the test holds open: only the app's answers
 * are stood in for, never the check that reads the process.
 */
async function fakeDesktop(opts: {
  identifier: string | { error: string };
  fullApp?: string[];
}): Promise<{ port: number; invoked: Invoked[] }> {
  const invoked: Invoked[] = [];
  const current = {
    enabled: true,
    listen: "127.0.0.1:4973",
    commands: [] as string[],
    tuning: { settings_recheck_ms: 1000 },
  };
  const view = () => ({
    settings: current,
    shipped: { ...current, enabled: false, listen: null },
    full_app_commands: opts.fullApp ?? shippedFullApp,
    listening: true,
  });
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => {
      body += chunk;
    });
    req.on("end", () => {
      const [cmd, args] = JSON.parse(body).args as [string, never];
      invoked.push({ cmd, args });
      let value: unknown;
      if (cmd === "plugin:app|identifier") {
        value =
          typeof opts.identifier === "string"
            ? { view: opts.identifier }
            : opts.identifier;
      } else if (cmd === "remote_link_settings_show") {
        value = { view: view() };
      } else if (cmd === "remote_link_settings_save") {
        Object.assign(current, (args as { settings: object }).settings);
        value = { view: view() };
      } else {
        value = { error: `unknown command ${cmd}` };
      }
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ value }));
    });
  });
  servers.push(server);
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return { port: (server.address() as AddressInfo).port, invoked };
}

/**
 * A scratch root holding `hylla-lanetest-<job>` as lanetest mints it, with a
 * settings.db this process holds open — in its data dir, or elsewhere.
 */
function laneScratch(
  job: string,
  opts: { marker?: string; dbElsewhere?: boolean } = {},
): string {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "declare-")));
  roots.push(root);
  writeFileSync(join(root, ".hylla-scratch-root"), `${root}\n`);
  const testdir = join(root, `hylla-lanetest-${job}`);
  mkdirSync(join(testdir, "data"), { recursive: true });
  writeFileSync(join(testdir, ".hylla-lanetest"), `${opts.marker ?? job}\n`);
  const db = opts.dbElsewhere
    ? join(root, "elsewhere", "settings.db")
    : join(testdir, "data", "settings.db");
  mkdirSync(dirname(db), { recursive: true });
  writeFileSync(db, "");
  fds.push(openSync(db, "r"));
  return root;
}

/** Runs declare.sh WITHOUT blocking, so the fake desktop above can answer. */
function runDeclare(
  args: string[],
  env: NodeJS.ProcessEnv,
): Promise<{ status: number | null; stdout: string; stderr: string }> {
  return new Promise((done) => {
    const child = spawn("bash", [declare, ...args], { env });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => {
      stdout += d;
    });
    child.stderr.on("data", (d) => {
      stderr += d;
    });
    child.on("close", (status) => done({ status, stdout, stderr }));
  });
}

const saves = (invoked: Invoked[]) =>
  invoked.filter((i) => i.cmd === "remote_link_settings_save");

describe("declare.sh", () => {
  it.each([
    ["the installed app", "app.hylla"],
    ["the dev app", "app.hylla.dev"],
    ["a phone test app", "io.hylla.mobile.test.x"],
    ["a lookalike", "app.hylla.test.x.extra"],
    ["an empty answer", ""],
  ])("refuses %s (%s) and saves nothing", async (_, identifier) => {
    const desktop = await fakeDesktop({ identifier });
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(laneScratch("x")),
    );
    expect(run.status).toBe(3);
    expect(run.stderr).toContain("not a lane test app");
    expect(saves(desktop.invoked)).toEqual([]);
  }, 30_000);

  it("refuses a desktop that cannot say who it is, and saves nothing", async () => {
    const desktop = await fakeDesktop({ identifier: { error: "denied" } });
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(laneScratch("x")),
    );
    expect(run.status).toBe(3);
    expect(run.stderr).toContain("'unknown'");
    expect(saves(desktop.invoked)).toEqual([]);
  }, 30_000);

  it("refuses a lane identifier whose app holds a settings.db outside its lane test dir", async () => {
    const desktop = await fakeDesktop({ identifier: "app.hylla.test.x" });
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(laneScratch("x", { dbElsewhere: true })),
    );
    expect(run.status).toBe(3);
    expect(run.stderr).toContain("outside");
    expect(saves(desktop.invoked)).toEqual([]);
  }, 30_000);

  it("refuses a lane test dir lanetest did not mint for that job", async () => {
    const desktop = await fakeDesktop({ identifier: "app.hylla.test.x" });
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(laneScratch("x", { marker: "y" })),
    );
    expect(run.status).toBe(3);
    expect(run.stderr).toContain("names 'y'");
    expect(saves(desktop.invoked)).toEqual([]);
  }, 30_000);

  it("refuses when nothing on the port is the app holding the lane's data", async () => {
    const root = laneScratch("x");
    const desktop = await fakeDesktop({ identifier: "app.hylla.test.x" });
    await new Promise((done) => servers.pop()?.close(done));
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(root),
    );
    expect(run.status).not.toBe(0);
    expect(saves(desktop.invoked)).toEqual([]);
  }, 30_000);

  it("refuses a desktop whose whole-app list is not this checkout's seed", async () => {
    const desktop = await fakeDesktop({
      identifier: "app.hylla.test.x",
      fullApp: shippedFullApp.slice(1),
    });
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(laneScratch("x")),
    );
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain("phone_link_full_app.json");
    expect(saves(desktop.invoked)).toEqual([]);
  }, 30_000);

  it("declares the shipped whole-app list on a lane test app, and prints every command", async () => {
    const desktop = await fakeDesktop({ identifier: "app.hylla.test.x" });
    const run = await runDeclare(
      ["apply", "full-app", String(desktop.port), "s"],
      scratchEnv(laneScratch("x")),
    );
    expect({ status: run.status, stderr: run.stderr }).toEqual({
      status: 0,
      stderr: "",
    });
    const saved = saves(desktop.invoked).map(
      (s) => (s.args as { settings: Record<string, unknown> }).settings,
    );
    expect(saved).toHaveLength(1);
    expect(saved[0].commands).toEqual(shippedFullApp);
    expect([saved[0].enabled, saved[0].listen]).toEqual([
      true,
      "127.0.0.1:4973",
    ]);
    expect(run.stdout).toContain(
      `declared full-app on app.hylla.test.x: ${shippedFullApp.length} commands`,
    );
    const printed = run.stdout
      .split("\n")
      .filter((l) => l.startsWith("self-pair:   "))
      .map((l) => l.slice("self-pair:   ".length));
    expect(printed).toEqual(shippedFullApp);
  }, 30_000);
});
