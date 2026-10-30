import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import {
  ARMED_LINE,
  ARMED_VAR,
  armDeclaredCapture,
  armingProblem,
  armProtocolCapture,
  CAPTURE_BOUND,
  type CaptureHost,
  captureDeclared,
  clip,
  DECLARE_VAR,
  describeParseFailure,
  installProtocolCapture,
  isProtocolLine,
  ProtocolCapture,
} from "./e2e-failure-evidence";

const SPEC_DIR = join(import.meta.dirname, "e2e");

/** The names a statement imports as values from `@playwright/test`. */
function playwrightValueImports(source: string): string[] {
  const names: string[] = [];
  const statement =
    /import\s+(type\s+)?\{([^}]*)\}\s*from\s*"@playwright\/test"/g;
  for (const match of source.matchAll(statement)) {
    if (match[1]) continue;
    for (const raw of match[2].split(",")) {
      const name = raw.trim();
      if (name === "" || name.startsWith("type ")) continue;
      names.push(name.split(/\s+as\s+/)[0]);
    }
  }
  return names;
}

/** A worker's stderr and its uncaught-error hook, with what reached each. */
function fakeHost(env: NodeJS.ProcessEnv) {
  const written: unknown[] = [];
  const monitors: ((error: Error) => void)[] = [];
  const events: string[] = [];
  const host: CaptureHost = {
    env,
    stderr: {
      write: ((chunk: unknown) => {
        written.push(chunk);
        return true;
      }) as CaptureHost["stderr"]["write"],
    },
    on: (event, listener) => {
      events.push(event);
      monitors.push(listener);
    },
  };
  const write = (chunk: unknown, done?: () => void): boolean =>
    (host.stderr.write as (c: unknown, d?: () => void) => boolean)(chunk, done);
  return { host, written, monitors, events, write };
}

/** A JSON whose parse is the real one, wrapped only for this test. */
function ownJson(): { parse: typeof JSON.parse } {
  return { parse: JSON.parse };
}

const LINE = "2026-10-27T20:30:30.430Z pw:protocol ◀ RECV {}";

describe("arming the capture", () => {
  it("turns the namespace on and marks the run armed", () => {
    const env: NodeJS.ProcessEnv = {};
    armProtocolCapture(env);
    // The variables' names are read across processes and by the gate, so they are pinned here.
    expect(env).toEqual({
      DEBUG: "pw:protocol",
      E2E_PROTOCOL_CAPTURE_ARMED: "1",
    });
    expect(ARMED_VAR).toBe("E2E_PROTOCOL_CAPTURE_ARMED");
    expect(DECLARE_VAR).toBe("E2E_PROTOCOL_CAPTURE");
  });

  it("keeps the person's own namespaces beside it, and one that already names it", () => {
    const env: NodeJS.ProcessEnv = { DEBUG: "vite:*, pw:api" };
    armProtocolCapture(env);
    expect(env.DEBUG).toBe("vite:*,pw:api,pw:protocol");
    expect(env[ARMED_VAR]).toBe("1");
    const own: NodeJS.ProcessEnv = { DEBUG: "pw:protocol" };
    armProtocolCapture(own);
    expect(own).toEqual({ DEBUG: "pw:protocol", [ARMED_VAR]: "1" });
  });

  it("arms once: a worker re-loading the config changes nothing", () => {
    const env: NodeJS.ProcessEnv = { DEBUG: "x" };
    armProtocolCapture(env);
    const armed = { ...env };
    armProtocolCapture(env);
    expect(env).toEqual(armed);
  });

  it("reads the declaration as 1 on, 0 or unset off, and refuses any other value", () => {
    expect(captureDeclared({})).toBe(false);
    expect(captureDeclared({ [DECLARE_VAR]: "" })).toBe(false);
    expect(captureDeclared({ [DECLARE_VAR]: "0" })).toBe(false);
    expect(captureDeclared({ [DECLARE_VAR]: "1" })).toBe(true);
    for (const value of ["yes", "true", " 1", "2"])
      expect(() => captureDeclared({ [DECLARE_VAR]: value })).toThrow(
        `${DECLARE_VAR}=${JSON.stringify(value)}: declare 1 to keep a failed test's protocol capture, or 0 for none`,
      );
  });

  it("undeclared, arms nothing and says nothing", () => {
    const said: string[] = [];
    for (const env of [{}, { [DECLARE_VAR]: "0" }] as NodeJS.ProcessEnv[]) {
      const before = { ...env };
      expect(armDeclaredCapture(env, (l) => said.push(l))).toBe(false);
      expect(env).toEqual(before);
    }
    expect(said).toEqual([]);
  });

  it("declared, arms and says so once; a worker re-loading the config says nothing", () => {
    const said: string[] = [];
    const env: NodeJS.ProcessEnv = { [DECLARE_VAR]: "1" };
    expect(armDeclaredCapture(env, (l) => said.push(l))).toBe(true);
    expect(env).toEqual({
      [DECLARE_VAR]: "1",
      [ARMED_VAR]: "1",
      DEBUG: "pw:protocol",
    });
    expect(armDeclaredCapture(env, (l) => said.push(l))).toBe(true);
    expect(said).toEqual([ARMED_LINE]);
    expect(ARMED_LINE).toBe(
      "[hylla-e2e] PROTOCOL CAPTURE ARMED (E2E_PROTOCOL_CAPTURE=1): every worker records Playwright's protocol log, and a failed test keeps it as pw-protocol.log beside its trace.",
    );
  });

  it("says by default on stdout", () => {
    const log = vi.spyOn(console, "log").mockImplementation(() => {});
    try {
      armDeclaredCapture({ [DECLARE_VAR]: "1" });
      expect(log).toHaveBeenCalledWith(ARMED_LINE);
    } finally {
      log.mockRestore();
    }
  });

  it("names each way a worker's arming can miss its declaration", () => {
    const armed = { DEBUG: "x,pw:protocol", [ARMED_VAR]: "1" };
    expect(armingProblem({})).toBeUndefined();
    expect(armingProblem({ ...armed, [DECLARE_VAR]: "1" })).toBeUndefined();
    expect(armingProblem({ [DECLARE_VAR]: "1" })).toBe(
      "E2E_PROTOCOL_CAPTURE=1 is declared, but this run's config never armed the capture: it must call armDeclaredCapture (tests/e2e-failure-evidence.ts)",
    );
    expect(armingProblem(armed)).toBe(
      "E2E_PROTOCOL_CAPTURE_ARMED=1 is set, but E2E_PROTOCOL_CAPTURE does not declare the capture: unset E2E_PROTOCOL_CAPTURE_ARMED, or declare E2E_PROTOCOL_CAPTURE=1",
    );
    expect(
      armingProblem({ [DECLARE_VAR]: "1", [ARMED_VAR]: "1", DEBUG: "pw:api" }),
    ).toBe(
      'the capture is armed, but DEBUG="pw:api" does not name pw:protocol, so no line would reach it',
    );
    expect(armingProblem({ [DECLARE_VAR]: "1", [ARMED_VAR]: "1" })).toBe(
      'the capture is armed, but DEBUG="" does not name pw:protocol, so no line would reach it',
    );
  });
});

describe("the capture's bound", () => {
  it("is the bound the e2e README states", () => {
    expect(CAPTURE_BOUND).toEqual({
      totalChars: 4 * 1024 * 1024,
      lineChars: 16 * 1024,
      parseFailures: 8,
      edgeChars: 1024,
    });
  });

  it("writes a header, then failures, then lines, one per line", () => {
    const capture = new ProtocolCapture({
      totalChars: 100,
      lineChars: 50,
      parseFailures: 2,
      edgeChars: 3,
    });
    expect(capture.text()).toBe(
      "protocol capture: newest 0 lines; 0 older lines dropped; " +
        "bound 100 chars, 50 per line, 2 parse failures\n",
    );
    capture.line("one");
    capture.line("two");
    expect(capture.text()).toBe(
      "protocol capture: newest 2 lines; 0 older lines dropped; " +
        "bound 100 chars, 50 per line, 2 parse failures\none\ntwo\n",
    );
  });

  it("keeps lines that exactly fill the total", () => {
    const capture = new ProtocolCapture({
      ...CAPTURE_BOUND,
      totalChars: 8,
      lineChars: 4,
    });
    capture.line("aaaa");
    capture.line("bbbb");
    expect(capture.text()).toContain("newest 2 lines; 0 older lines dropped");
  });

  it("keeps a line that fits whole and cuts a longer one to its head and tail", () => {
    expect(clip("abcdef", 6)).toBe("abcdef");
    expect(clip("abcdefgh", 4)).toBe(
      "ab <<< 4 chars left out of the capture >>> gh",
    );
  });

  it("knows a protocol line with or without colour, and nothing else", () => {
    expect(isProtocolLine(LINE)).toBe(true);
    expect(isProtocolLine("  \u001b[34;1mpw:protocol \u001b[0mSEND {}")).toBe(
      true,
    );
    expect(isProtocolLine("pw:api => page.goto")).toBe(false);
    expect(isProtocolLine(`${"x".repeat(81)}pw:protocol `)).toBe(false);
  });

  it("drops the oldest lines past the total and says how many", () => {
    const capture = new ProtocolCapture({
      ...CAPTURE_BOUND,
      totalChars: 12,
      lineChars: 6,
    });
    for (const line of ["aaaa", "bbbb", "cccc", "dddddd"]) capture.line(line);
    const text = capture.text();
    expect(text).toContain("newest 2 lines; 2 older lines dropped");
    expect(text).not.toContain("aaaa");
    expect(text).not.toContain("bbbb");
    expect(text).toContain("cccc\ndddddd");
  });

  it("cuts one long line to its head and tail", () => {
    const capture = new ProtocolCapture({ ...CAPTURE_BOUND, lineChars: 4 });
    capture.line("abcdefgh");
    expect(capture.text()).toContain(
      "ab <<< 4 chars left out of the capture >>> gh",
    );
  });

  it("keeps one line even when it alone passes the total", () => {
    const capture = new ProtocolCapture({
      ...CAPTURE_BOUND,
      totalChars: 2,
      lineChars: 100,
    });
    capture.line("abc");
    capture.line("defg");
    expect(capture.text()).toContain("newest 1 lines; 1 older lines dropped");
    expect(capture.text()).toContain("defg");
  });

  it("keeps the newest parse failures within their own count", () => {
    const capture = new ProtocolCapture({ ...CAPTURE_BOUND, parseFailures: 2 });
    for (const input of ["first!", "second!", "third!"])
      capture.parseFailure(input, new SyntaxError(input));
    const text = capture.text();
    expect(text).not.toContain("first!");
    expect(text).toContain("second!");
    expect(text).toContain("third!");
  });

  it("starts each test empty", () => {
    const capture = new ProtocolCapture({
      totalChars: 10,
      lineChars: 10,
      parseFailures: 2,
      edgeChars: 3,
    });
    capture.line("old line");
    capture.line("old line");
    capture.parseFailure("old input", new SyntaxError("old"));
    capture.clear();
    capture.line("new line");
    expect(capture.text()).toBe(
      "protocol capture: newest 1 lines; 0 older lines dropped; " +
        "bound 10 chars, 10 per line, 2 parse failures\nnew line\n",
    );
  });

  it("describes a cut message by length, bytes, head and tail", () => {
    const input = `{"a":"${"é".repeat(3)}${"x".repeat(10)}`;
    const error = new SyntaxError("cut");
    const text = describeParseFailure(input, error, 4);
    expect(text).toBe(
      [
        "uncaught JSON.parse failure: SyntaxError: cut",
        `length ${input.length} characters, ${input.length + 3} bytes as UTF-8, ASCII only: no`,
        'first 4: {"a"',
        "last 4: xxxx",
        `stack: ${error.stack}`,
      ].join("\n"),
    );
    const bare = new SyntaxError("x");
    bare.stack = undefined;
    const plain = describeParseFailure("{", bare);
    expect(plain).toContain("1 bytes as UTF-8, ASCII only: yes");
    expect(plain).toContain("stack: (none)");
  });
});

describe("installing the capture in a worker", () => {
  it("does nothing in a worker no config armed", () => {
    const { host, written, write } = fakeHost({ DEBUG: "pw:protocol" });
    const json = ownJson();
    const parse = json.parse;
    expect(installProtocolCapture(host, json)).toBeUndefined();
    write(LINE);
    expect(written).toEqual([LINE]);
    expect(json.parse).toBe(parse);
  });

  it("refuses a worker whose arming misses its declaration, before it touches anything", () => {
    for (const env of [
      { [DECLARE_VAR]: "1" },
      { [ARMED_VAR]: "1", DEBUG: "pw:protocol" },
      { [DECLARE_VAR]: "yes" },
    ] as NodeJS.ProcessEnv[]) {
      const { host, written, write, events } = fakeHost(env);
      const json = ownJson();
      const parse = json.parse;
      expect(() => installProtocolCapture(host, json)).toThrow(
        /^\[hylla-e2e\] protocol capture: |E2E_PROTOCOL_CAPTURE="yes"/,
      );
      write(LINE);
      expect(written).toEqual([LINE]);
      expect(json.parse).toBe(parse);
      expect(events).toEqual([]);
    }
  });

  it("takes protocol lines off stderr and leaves the environment armed", () => {
    const env: NodeJS.ProcessEnv = { DEBUG: "vite:*", [DECLARE_VAR]: "1" };
    armProtocolCapture(env);
    const armed = { ...env };
    const { host, written, write } = fakeHost(env);
    const capture = installProtocolCapture(host, ownJson());
    expect(env).toEqual(armed);
    let done = false;
    expect(
      write(`${LINE}\n`, () => {
        done = true;
      }),
    ).toBe(true);
    write("an ordinary line\n");
    write(Buffer.from("bytes"));
    expect(written).toEqual(["an ordinary line\n", Buffer.from("bytes")]);
    expect(capture?.text()).toContain(LINE);
    return new Promise<void>((resolve) =>
      process.nextTick(() => {
        expect(done).toBe(true);
        resolve();
      }),
    );
  });

  it("records the input of a parse failure that went uncaught, and only that", () => {
    const env: NodeJS.ProcessEnv = { [DECLARE_VAR]: "1" };
    armProtocolCapture(env);
    const { host, monitors, events } = fakeHost(env);
    const json = ownJson();
    const capture = installProtocolCapture(host, json);
    // Node calls this hook before any uncaught-exception handler, the worker's included.
    expect(events).toEqual(["uncaughtExceptionMonitor"]);
    expect(json.parse('{"ok":1}')).toEqual({ ok: 1 });
    expect(json.parse('{"n":2}', (_k, v) => (v === 2 ? 3 : v))).toEqual({
      n: 3,
    });
    let caught: unknown;
    try {
      json.parse('{"caught":"');
    } catch (error) {
      caught = error;
    }
    let uncaught: unknown;
    try {
      json.parse('{"cut":"xyz');
    } catch (error) {
      uncaught = error;
    }
    expect(caught).toBeInstanceOf(SyntaxError);
    for (const monitor of monitors) {
      monitor(uncaught as Error);
      monitor(new Error("not a parse failure"));
    }
    const text = capture?.text() ?? "";
    expect(text).toContain('first 1024: {"cut":"xyz');
    expect(text).not.toContain('{"caught"');
    expect(text).not.toContain("not a parse failure");
  });
});

describe("e2e failure evidence", () => {
  it("every e2e spec takes its test from the capture module, so a failure leaves its capture", () => {
    const bare = readdirSync(SPEC_DIR)
      .filter((file) => file.endsWith(".spec.ts"))
      .filter((file) =>
        playwrightValueImports(
          readFileSync(join(SPEC_DIR, file), "utf8"),
        ).includes("test"),
      );
    expect(bare).toEqual([]);
  });

  it("the import reader sees a value import and skips a type-only one", () => {
    expect(
      playwrightValueImports(
        'import {\n  expect,\n  type Page,\n  test,\n} from "@playwright/test";',
      ),
    ).toEqual(["expect", "test"]);
    expect(
      playwrightValueImports('import type { test } from "@playwright/test";'),
    ).toEqual([]);
    expect(
      playwrightValueImports(
        'import { test as base } from "@playwright/test";',
      ),
    ).toEqual(["test"]);
  });
});
