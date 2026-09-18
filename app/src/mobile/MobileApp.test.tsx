// @vitest-environment jsdom

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const LINK = `http://192.168.1.20:4953/#t=${"0123456789abcdef".repeat(4)}`;

type Call = { cmd: string; args: unknown };

/**
 * `disk` survives only what `plugin:store|save` flushes; `set` lands in a
 * per-load memory copy, as the real plugin does with autoSave off.
 */
function mockStore(disk: Record<string, unknown>): Call[] {
  const calls: Call[] = [];
  let memory: Record<string, unknown> = {};
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    const a = (args ?? {}) as { key?: string; value?: unknown };
    switch (cmd) {
      case "plugin:store|load":
        memory = structuredClone(disk);
        return 1;
      case "plugin:store|get":
        return a.key && a.key in memory ? [memory[a.key], true] : [null, false];
      case "plugin:store|set":
        if (a.key) memory[a.key] = a.value;
        return null;
      case "plugin:store|save":
        for (const k of Object.keys(disk)) delete disk[k];
        Object.assign(disk, structuredClone(memory));
        return null;
      default:
        throw new Error(`unanswered IPC command: ${cmd}`);
    }
  });
  return calls;
}

// The store singleton lives at module scope, so a relaunch needs a fresh module.
async function freshMobileApp() {
  vi.resetModules();
  return (await import("./MobileApp")).MobileApp;
}

async function pairWith(value: string): Promise<void> {
  const input = await screen.findByRole("textbox", { name: /pairing code/i });
  fireEvent.change(input, { target: { value } });
  fireEvent.click(screen.getByRole("button", { name: /pair/i }));
}

// A paired app dials the desktop at once; the phone's LAN is not reachable here.
class InertSocket {
  binaryType = "blob";
  constructor(readonly url: string) {}
  addEventListener() {}
  send() {}
  close() {}
}

beforeEach(() => {
  vi.stubGlobal("WebSocket", InertSocket);
});

afterEach(() => {
  vi.unstubAllGlobals();
  cleanup();
  clearMocks();
  vi.resetModules();
  vi.doUnmock("@tauri-apps/plugin-os");
});

describe("mobile entry", () => {
  it("renders the pair screen with no stored pairing and invokes only store commands on mount", async () => {
    const calls = mockStore({});
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect(
      await screen.findByRole("textbox", { name: /pairing code/i }),
    ).toBeTruthy();
    expect(calls.length).toBeGreaterThan(0);
    expect(calls.filter((c) => !c.cmd.startsWith("plugin:store|"))).toEqual([]);
  });

  it("saves a pasted pairing link durably: a relaunch reading only saved state skips the pair screen", async () => {
    const disk: Record<string, unknown> = {};
    const calls = mockStore(disk);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith(`  ${LINK}  `);

    await waitFor(() =>
      expect(screen.queryByRole("textbox", { name: /pairing code/i })).toBe(
        null,
      ),
    );
    const cmds = calls.map((c) => c.cmd);
    expect(cmds.lastIndexOf("plugin:store|save")).toBeGreaterThan(
      cmds.lastIndexOf("plugin:store|set"),
    );
    expect(disk.pairing).toEqual({ link: LINK });

    cleanup();
    clearMocks();
    mockStore(disk);
    const Relaunched = await freshMobileApp();
    render(<Relaunched />);

    expect(await screen.findByText(/connecting to desktop/i)).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: /pairing code/i })).toBe(null);
  });

  it("refuses a code that is not a pairing link with a visible alert and stores nothing", async () => {
    const disk: Record<string, unknown> = {};
    const calls = mockStore(disk);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith("HYL-1234-ABCD");

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/pairing link/i);
    expect(
      calls.filter(
        (c) => c.cmd === "plugin:store|set" || c.cmd === "plugin:store|save",
      ),
    ).toEqual([]);
    expect(disk).toEqual({});
    expect(screen.getByRole("textbox", { name: /pairing code/i })).toBeTruthy();
  });

  it("refuses a link whose token is not 64 hex", async () => {
    const disk: Record<string, unknown> = {};
    mockStore(disk);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith("http://192.168.1.20:4953/#t=abc123");

    expect((await screen.findByRole("alert")).textContent).toMatch(/64-hex/);
    expect(disk).toEqual({});
  });

  it("skips the pair screen when a valid pairing is already stored", async () => {
    mockStore({ pairing: { link: LINK } });
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect(await screen.findByText(/connecting to desktop/i)).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: /pairing code/i })).toBe(null);
  });

  it("surfaces a stored pairing that no longer parses as an alert", async () => {
    mockStore({ pairing: { link: "HYL-1234-ABCD" } });
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect((await screen.findByRole("alert")).textContent).toMatch(
      /pair again/i,
    );
  });

  it("surfaces a store failure as an alert", async () => {
    mockIPC(() => {
      throw new Error("store unavailable");
    });
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/store unavailable/);
  });

  it("does not enable custom window chrome on ios", async () => {
    vi.doMock("@tauri-apps/plugin-os", () => ({ platform: () => "ios" }));
    const p = await import("@/lib/platform");
    expect(p.USE_CUSTOM_WINDOW_CONTROLS).toBe(false);
  });

  it("mobileBundleViolations flags an injected desktop command and a foreign plugin", () => {
    const invokeDef =
      "async function S(e,t={},n){return window.__TAURI_INTERNALS__.invoke(e,t,n)}";
    const clean = `${invokeDef}S(\`plugin:store|save\`,{rid:1});S("plugin:event|listen",{})`;
    expect(mobileBundleViolations([clean])).toEqual([]);
    expect(
      mobileBundleViolations([`${clean};S(\`pty_write\`,{id:1})`]),
    ).toEqual(["invoke of non-allowlisted command `pty_write`"]);
    expect(mobileBundleViolations([`${clean};S(x,{})`])).toEqual([
      "invoke with a non-literal command `S(x,`",
    ]);
    expect(mobileBundleViolations([`${clean};"plugin:fs|read"`])).toEqual([
      "non-allowlisted plugin command `plugin:fs|read`",
    ]);
    expect(mobileBundleViolations(["var a=1"])).toEqual([
      "no invoke definition found: the scan cannot see any command",
    ]);
  });

  it("pnpm build:mobile emits dist-mobile/mobile.html whose bundle invokes only allowlisted commands", () => {
    const appDir = path.resolve(__dirname, "../..");
    const started = Date.now();
    // Vitest exports NODE_ENV=test, which Vite would bake into the bundle.
    const { NODE_ENV: _vitestEnv, ...env } = process.env;
    execFileSync("pnpm", ["build:mobile"], {
      cwd: appDir,
      stdio: "pipe",
      env,
    });

    const outDir = path.join(appDir, "dist-mobile");
    const html = path.join(outDir, "mobile.html");
    expect(statSync(html).mtimeMs).toBeGreaterThanOrEqual(started - 1000);
    expect(readFileSync(html, "utf8")).toMatch(/<div id="mobile-root">/);

    const assets = path.join(outDir, "assets");
    const js = readdirSync(assets).filter((f) => f.endsWith(".js"));
    expect(js.length).toBeGreaterThan(0);
    expect(
      mobileBundleViolations(
        js.map((f) => readFileSync(path.join(assets, f), "utf8")),
      ),
    ).toEqual([]);
  }, 240_000);
});

// The mobile shell registers only these plugins; every other command is one the phone cannot answer.
const ALLOWED_PLUGINS = new Set(["store", "event", "resources"]);
const PLUGIN_CMD = /^plugin:([a-z0-9-]+)\|[a-z0-9_-]+$/;
const INVOKE_DEF =
  /function ([\w$]+)\([\w$]+,[\w$]+=\{\},[\w$]+\)\{return window\.__TAURI_INTERNALS__\.invoke\(/g;

/**
 * Allowlist over built chunks. Locates the minified `invoke` by its body, then
 * requires every call to carry a literal allowlisted plugin command; a dynamic
 * command name or a second route to `__TAURI_INTERNALS__.invoke` is unprovable, so it fails.
 */
function mobileBundleViolations(chunks: string[]): string[] {
  const out: string[] = [];
  let defs = 0;
  for (const src of chunks) {
    for (const m of src.matchAll(
      /`(plugin:[^`]*)`|"(plugin:[^"]*)"|'(plugin:[^']*)'/g,
    )) {
      const lit = m[1] ?? m[2] ?? m[3];
      const p = PLUGIN_CMD.exec(lit);
      if (!p || !ALLOWED_PLUGINS.has(p[1])) {
        out.push(`non-allowlisted plugin command \`${lit}\``);
      }
    }
    const internals = src.match(/__TAURI_INTERNALS__\.invoke\(/g)?.length ?? 0;
    const names = [...src.matchAll(INVOKE_DEF)].map((m) => m[1]);
    defs += names.length;
    if (internals !== names.length) {
      out.push(
        "__TAURI_INTERNALS__.invoke reached outside the invoke definition",
      );
    }
    for (const name of names) {
      if (
        new RegExp(`export\\{[^}]*\\b${name.replace(/\$/g, "\\$")}\\b`).test(
          src,
        )
      ) {
        out.push(
          `invoke \`${name}\` is exported to another chunk the scan cannot follow`,
        );
      }
      const esc = name.replace(/\$/g, "\\$");
      const call = new RegExp(
        `(?<![\\w$.]|function )${esc}\\(([^,)]*)[,)]`,
        "g",
      );
      for (const c of src.matchAll(call)) {
        const lit = /^(?:`([^`$]*)`|"([^"]*)"|'([^']*)')$/.exec(c[1]);
        if (!lit) {
          out.push(`invoke with a non-literal command \`${c[0]}\``);
          continue;
        }
        const cmd = lit[1] ?? lit[2] ?? lit[3];
        const p = PLUGIN_CMD.exec(cmd);
        if (!p || !ALLOWED_PLUGINS.has(p[1])) {
          out.push(`invoke of non-allowlisted command \`${cmd}\``);
        }
      }
    }
  }
  if (defs === 0)
    out.push("no invoke definition found: the scan cannot see any command");
  return out;
}
