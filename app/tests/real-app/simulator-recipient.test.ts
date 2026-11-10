import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, test } from "vitest";
import { recipientConfig } from "./simulator-recipient.ts";

const home = "/owned/hylla-lanetest-mentions/home";
const env = {
  PATH: "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin",
  LANG: "en_US.UTF-8",
  HOME: home,
  ZDOTDIR: home,
  XDG_CONFIG_HOME: `${home}/.config`,
  XDG_CACHE_HOME: `${home}/.cache`,
  XDG_DATA_HOME: `${home}/.local/share`,
  XDG_STATE_HOME: `${home}/.local/state`,
  HISTFILE: `${home}/.zsh_history`,
  HYLLA_DATA_DIR: "/owned/hylla-lanetest-mentions/data",
  HYLLA_TEST_NO_REAL_DATA_DIR: "1",
};
function source(overrides: Record<string, unknown> = {}): NodeJS.ProcessEnv {
  return {
    HYLLA_SIM_RECIPIENT_CLI: "/owned/hylla-gate-lane-mentions/debug/hylla",
    HYLLA_SIM_RECIPIENT_CWD: `${home}/workspace`,
    HYLLA_SIM_RECIPIENT_ENV: JSON.stringify({ ...env, ...overrides }),
  };
}

let fixtureRoot: string;
let base: string;
let workspace: string;
let ownedSource: NodeJS.ProcessEnv;

beforeEach(() => {
  fixtureRoot = realpathSync(
    mkdtempSync(path.join(tmpdir(), "recipient-config-")),
  );
  base = path.join(fixtureRoot, "hylla-lanetest-mentions");
  const ownedHome = path.join(base, "home");
  workspace = path.join(ownedHome, "workspace");
  mkdirSync(workspace, { recursive: true });
  mkdirSync(path.join(base, "data"));
  writeFileSync(path.join(base, ".hylla-lanetest"), "mentions\n");
  const ownedEnv = Object.fromEntries(
    Object.entries(env).map(([key, value]) => [
      key,
      value.replace("/owned/hylla-lanetest-mentions", base),
    ]),
  );
  ownedSource = {
    ...source(),
    HYLLA_SIM_RECIPIENT_CWD: workspace,
    HYLLA_SIM_RECIPIENT_ENV: JSON.stringify(ownedEnv),
  };
});

afterEach(() => {
  rmSync(fixtureRoot, { recursive: true, force: true });
});

// The import above goes through vitest's transform, so only a real node launch
// sees the syntax the recipient's own launch path refuses.
test("plain node loads the recipient and reaches its own refusal", () => {
  const result = spawnSync(
    process.execPath,
    [fileURLToPath(new URL("./simulator-recipient.ts", import.meta.url))],
    {
      cwd: fixtureRoot,
      env: { PATH: env.PATH, LANG: env.LANG },
      encoding: "utf8",
      timeout: 30_000,
    },
  );
  assert.ifError(result.error);
  assert.equal(
    result.stdout.trim(),
    JSON.stringify({
      kind: "recipient-error",
      message: "launch through simulator-recipient.py",
    }),
    result.stderr,
  );
  assert.equal(result.status, 1, result.stderr);
}, 30_000);

test("accepts the internal child's owned filesystem configuration", () => {
  const config = recipientConfig(ownedSource);
  assert.equal(config.cwd, workspace);
  assert.equal(config.env.HOME, path.dirname(workspace));
  assert.equal(config.env.HYLLA_DATA_DIR, path.join(base, "data"));
  assert.equal(config.cli, ownedSource.HYLLA_SIM_RECIPIENT_CLI);
});

test("refuses a missing ownership marker", () => {
  rmSync(path.join(base, ".hylla-lanetest"));
  assert.throws(() => recipientConfig(ownedSource), /ENOENT/);
});

test("refuses a marker naming another job", () => {
  writeFileSync(path.join(base, ".hylla-lanetest"), "other-job\n");
  assert.throws(
    () => recipientConfig(ownedSource),
    /marker does not name mentions/,
  );
});

test("refuses a symlinked marker", () => {
  const marker = path.join(base, ".hylla-lanetest");
  const target = path.join(fixtureRoot, "marker");
  writeFileSync(target, "mentions\n");
  rmSync(marker);
  symlinkSync(target, marker);
  assert.throws(
    () => recipientConfig(ownedSource),
    /marker does not name mentions/,
  );
});

test.each(["workspace", "data"])("refuses a symlinked %s", (entry) => {
  const linked = entry === "workspace" ? workspace : path.join(base, "data");
  const target = path.join(fixtureRoot, "outside");
  mkdirSync(target);
  rmSync(linked, { recursive: true });
  symlinkSync(target, linked);
  assert.throws(() => recipientConfig(ownedSource), /must not follow symlinks/);
});

test.each(["file", "directory"])("refuses a repository .git %s", (kind) => {
  const git = path.join(workspace, ".git");
  if (kind === "file") writeFileSync(git, "gitdir: not-a-real-repository\n");
  else mkdirSync(git);
  assert.throws(() => recipientConfig(ownedSource), /must not be a repository/);
});

test("refuses arbitrary environment entries before any recipient launch", () => {
  for (const key of ["NODE_OPTIONS", "SECRET_TOKEN", "DYLD_INSERT_LIBRARIES"])
    assert.throws(
      () => recipientConfig(source({ [key]: "unsafe" })),
      /unsafe recipient/,
    );
});

test("refuses caller HOME, data redirection and unsafe executable search path", () => {
  for (const overrides of [
    { HOME: "/real-home" },
    { HYLLA_DATA_DIR: "/real-data" },
    { PATH: ".:/usr/bin" },
    { HYLLA_TEST_NO_REAL_DATA_DIR: "0" },
    { XDG_CONFIG_HOME: "/real-config" },
  ])
    assert.throws(() => recipientConfig(source(overrides)), /unsafe recipient/);
});

test("refuses missing or malformed launch configuration", () => {
  assert.throws(() => recipientConfig({}), /launch through/);
  for (const raw of ["null", "[]", "42", "not-json"])
    assert.throws(() =>
      recipientConfig({ ...source(), HYLLA_SIM_RECIPIENT_ENV: raw }),
    );
});
