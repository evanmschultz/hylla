// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { expect, it } from "vitest";

/**
 * Keeps signals in the test folder to the sites below, each with its reason.
 * A test process stops what it owns through `spawnOwned` and
 * `stopOwnedProcess` (`owned-process.ts`), which send no signal.
 *
 * Two kinds of site are seen, by their text alone:
 * - "kill": a `.kill(` call, as `process.kill(` or `child.kill(`.
 * - "limit": a bare `spawn`, `spawnSync`, `execFileSync`, `execSync`,
 *   `execFile`, `exec` or `fork` call whose arguments name `timeout`, `maxBuffer`,
 *   `killSignal` or `signal`: past them Node signals that child itself.
 */
type Kind = "kill" | "limit";

/** What is known of a site: "unreviewed" is not "safe by leaving it out". */
type Verdict = "safe" | "unverified" | "unreviewed";

type Allowed = {
  file: string;
  kind: Kind;
  count: number;
  verdict: Verdict;
  reason: string;
};

const HANDLE =
  "its own child, through Node's handle; with several children, one reaped while another's exit is still being handled leaves a handle open on a freed pid; moves under the wrapper in a later piece";
const LIMIT =
  "Node signals its own direct child at the limit, from inside the call; whether that child can be reaped first is not read (orch's ruling on the card unsafe-browser-test-scripts-signal-a-process-they-do-not-hold-2026-11-15)";
const REAL_APP = "a real-app helper; nobody has reviewed its signals yet";

const ALLOWED: Allowed[] = [
  {
    file: "owned-child.mjs",
    kind: "kill",
    count: 2,
    verdict: "safe",
    reason:
      "TERM, then KILL, to the group the wrapper is in (pid 0); sent only after /bin/ps showed it leads that group",
  },
  {
    file: "e2e-open-root.ts",
    kind: "kill",
    count: 1,
    verdict: "safe",
    reason:
      "signal 0, which sends nothing, to a runner pid read from its marker; only a single pid above 1 is probed, never a group",
  },
  {
    file: "page-server-watch.ts",
    kind: "kill",
    count: 1,
    verdict: "safe",
    reason: "the runner interrupts itself",
  },
  {
    file: "fixtures/page-server-exit/owner.mjs",
    kind: "kill",
    count: 1,
    verdict: "safe",
    reason: "the fixture signals itself",
  },
  {
    file: "page-server.mjs",
    kind: "kill",
    count: 1,
    verdict: "safe",
    reason:
      "the supervisor's one child, through Node's handle; with one child the handle is closed in the same step that reaps it",
  },
  {
    file: "vite-warm-entry.ts",
    kind: "kill",
    count: 1,
    verdict: "unverified",
    reason: "Playwright's own browser server, ended by Playwright",
  },
  {
    file: "e2e/board-search-dock.spec.ts",
    kind: "kill",
    count: 2,
    verdict: "unverified",
    reason: HANDLE,
  },
  {
    file: "e2e/board-send.spec.ts",
    kind: "kill",
    count: 4,
    verdict: "unverified",
    reason: HANDLE,
  },
  {
    file: "e2e/serve-session.ts",
    kind: "kill",
    count: 1,
    verdict: "unverified",
    reason: HANDLE,
  },
  {
    file: "e2e/settings-models.spec.ts",
    kind: "kill",
    count: 2,
    verdict: "unverified",
    reason: HANDLE,
  },
  {
    file: "e2e/work-writes.ts",
    kind: "kill",
    count: 1,
    verdict: "unverified",
    reason: HANDLE,
  },
  {
    file: "real-app/atpicker.test.ts",
    kind: "kill",
    count: 1,
    verdict: "unreviewed",
    reason: REAL_APP,
  },
  {
    file: "real-app/board-send.test.ts",
    kind: "kill",
    count: 1,
    verdict: "unreviewed",
    reason: REAL_APP,
  },
  {
    file: "real-app/update-waits.test.ts",
    kind: "kill",
    count: 1,
    verdict: "unreviewed",
    reason: `signal 0 sends nothing, but the pid comes from the app; ${REAL_APP}`,
  },
  {
    file: "e2e-bins.ts",
    kind: "limit",
    count: 1,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "e2e-forbid-only.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "e2e/board-send.spec.ts",
    kind: "limit",
    count: 3,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "e2e/work-writes.ts",
    kind: "limit",
    count: 2,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "global-setup.ts",
    kind: "limit",
    count: 1,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "page-server-leaves-nothing.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "page-server-watch.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "page-server.test.ts",
    kind: "limit",
    count: 4,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "work-writes.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unverified",
    reason: LIMIT,
  },
  {
    file: "real-app/atpicker.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unreviewed",
    reason: REAL_APP,
  },
  {
    file: "real-app/board-send.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unreviewed",
    reason: REAL_APP,
  },
  {
    file: "real-app/drafts.test.ts",
    kind: "limit",
    count: 1,
    verdict: "unreviewed",
    reason: REAL_APP,
  },
  {
    file: "real-app/links.test.ts",
    kind: "limit",
    count: 2,
    verdict: "unreviewed",
    reason: REAL_APP,
  },
];

/** The text inside the parentheses that open at `open`; parentheses in strings are counted too. */
function argumentsAt(source: string, open: number): string {
  let depth = 1;
  let at = open;
  for (; at < source.length && depth > 0; at++) {
    if (source[at] === "(") depth++;
    else if (source[at] === ")") depth--;
  }
  return source.slice(open, at - 1);
}

/** The signal sites in one file's text, by kind. */
function signalSites(source: string): Kind[] {
  const found: Kind[] = [];
  for (const _ of source.matchAll(/\.\s*kill\s*\(/g)) found.push("kill");
  for (const call of source.matchAll(
    /\b(?:spawn|spawnSync|execFileSync|execSync|execFile|exec|fork)\s*\(/g,
  )) {
    // A method such as `pattern.exec(` or a namespaced call is not seen.
    if (/[.\w$]/.test(source[call.index - 1] ?? "")) continue;
    const args = argumentsAt(source, call.index + call[0].length);
    if (/\b(?:timeout|maxBuffer|killSignal|signal)\s*:/.test(args))
      found.push("limit");
  }
  return found;
}

const TESTS = import.meta.dirname;
const SELF = path.relative(TESTS, import.meta.filename);

function sourceFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory())
      return entry.name === "node_modules" ? [] : sourceFiles(full);
    return /\.(?:[cm]?js|tsx?)$/.test(entry.name) ? [full] : [];
  });
}

it.each([
  ["a child's kill", "child.kill();", ["kill"]],
  ["a signal by number", 'process.kill(pid, "SIGTERM");', ["kill"]],
  ["a spaced kill", "server . kill ( )", ["kill"]],
  ["a time limit", 'spawnSync("x", [], { timeout: 5 });', ["limit"]],
  ["an output bound", 'execFileSync("x", [], { maxBuffer: 1 });', ["limit"]],
  ["an abort signal", 'spawn("x", [], { signal: stop.signal });', ["limit"]],
  ["a fork's time limit", 'fork("x", [], { timeout: 5 });', ["limit"]],
  [
    "a limit past a nested call",
    "spawnSync(bin(a), [f(b)], { cwd: g(), timeout: 5 });",
    ["limit"],
  ],
])("sees %s", (_, source, sites) => {
  expect(signalSites(source)).toEqual(sites);
});

it.each([
  ["a word that holds kill", "const killed = skill(x);"],
  ["a pattern's exec", "const hit = /a/.exec(text);"],
  ["a spawn with no limit", 'spawnSync("x", [], { encoding: "utf8" });'],
  ["an owned child", 'spawnOwned("x", [], { stdio: "pipe" });'],
])("passes %s", (_, source) => {
  expect(signalSites(source)).toEqual([]);
});

/**
 * What the check cannot see; each still needs a reader. It also reads no file
 * outside app/tests: in app/playwright.config.ts each web server's `timeout`
 * lets Playwright KILL that server's group, as its own teardown does.
 */
it.each([
  ["a kill taken off its object", "const { kill } = process; kill(pid);"],
  ["a kill by its key", 'process["kill"](pid);'],
  ["a kill held in a variable", "const end = process.kill; end(pid);"],
  ["a kill command run by a shell", 'execSync("kill 123");'],
  ["a namespaced spawn", 'cp.spawnSync("x", [], { timeout: 5 });'],
  ["the default output bound", 'spawnSync("x", []);'],
  ["options held in a variable", 'spawnSync("x", [], opts);'],
  ["options spread in", 'spawnSync("x", [], { ...rest });'],
])("does not see %s", (_, source) => {
  expect(signalSites(source)).toEqual([]);
});

it("finds no signal site under app/tests that is not on its list, and none listed that is gone", () => {
  const found: string[] = [];
  for (const full of sourceFiles(TESTS)) {
    const file = path.relative(TESTS, full);
    if (file === SELF) continue;
    const sites = signalSites(readFileSync(full, "utf8"));
    for (const kind of ["kill", "limit"] as const) {
      const count = sites.filter((site) => site === kind).length;
      if (count) found.push(`${file} ${kind} ${count}`);
    }
  }
  const listed = ALLOWED.map((a) => `${a.file} ${a.kind} ${a.count}`);
  expect(found.sort()).toEqual(listed.sort());
  for (const allowed of ALLOWED) expect(allowed.reason).not.toBe("");
});
