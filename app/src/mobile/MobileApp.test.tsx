// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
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
import { CLIENT_TAG } from "@/lib/remote/frames";
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import {
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "@/lib/remote/rpcFrames";

// Every invoke any source module attempts, before the phone's routing decides
// where it goes: a refusal further down must not hide an attempt.
const attempted = vi.hoisted(() => [] as string[]);

// Stands in for the mobile-mode Vite redirect, which vitest does not run: the
// same routing the shim (`ipc/core.ts`) applies, behind the real module.
vi.mock("@tauri-apps/api/core", async (importOriginal) => {
  const real = await importOriginal<typeof import("@tauri-apps/api/core")>();
  return {
    ...real,
    invoke: async (
      cmd: string,
      args?: import("@tauri-apps/api/core").InvokeArgs,
      options?: import("@tauri-apps/api/core").InvokeOptions,
    ) => {
      attempted.push(cmd);
      // Resolved per call: a mock outlives `vi.resetModules`, the routes module does not.
      const { route } = await import("./ipc/routes");
      return route(real.invoke, cmd, args, options);
    },
  };
});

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
      case "link_open":
        // A paired app dials the desktop at once; the phone's LAN is not reachable here.
        return new Promise(() => {});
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

// The phone's link is native: nothing may reach for a browser WebSocket.
class NoWebSocket {
  constructor() {
    throw new Error("the phone opened a browser WebSocket");
  }
}

beforeEach(() => {
  vi.stubGlobal("WebSocket", NoWebSocket);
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

  it("pnpm build:mobile emits dist-mobile/mobile.html whose bundle carries the IPC shim", () => {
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
    const bundle = js
      .map((f) => readFileSync(path.join(assets, f), "utf8"))
      .join("\n");
    expect(bundle).toContain("not connected to the desktop");
  }, 240_000);
});

/**
 * The desktop's `/rpc` as the phone sees it through its native sealed link:
 * CALL frames each answered by id, and no AUTH. Like the running desktop today,
 * it answers `get_launch_dir` and refuses the rest as undeclared.
 */
class NativeDesktop {
  readonly link = new FakeNativeLink();
  readonly calls: PhoneFrame[] = [];

  constructor() {
    this.link.onSend = (frame) => {
      if (frame[0] === CLIENT_TAG.AUTH) {
        throw new Error("an AUTH frame crossed the native link");
      }
      const call = decodePhoneFrame(frame);
      this.calls.push(call);
      const reply =
        call.cmd === "get_launch_dir"
          ? encodeDesktopFrame({ kind: "OK_JSON", id: call.id, value: "/work" })
          : encodeDesktopFrame({
              kind: "ERR",
              id: call.id,
              message: `"${call.cmd}" is not declared in remote_terminal.commands`,
            });
      queueMicrotask(() => {
        if (this.link.live) this.link.deliver(reply);
      });
    };
  }
}

let desktop: NativeDesktop;

class MemoryStorage implements Storage {
  readonly #items = new Map<string, string>();
  get length() {
    return this.#items.size;
  }
  clear() {
    this.#items.clear();
  }
  getItem(key: string) {
    return this.#items.get(key) ?? null;
  }
  key(index: number) {
    return [...this.#items.keys()][index] ?? null;
  }
  removeItem(key: string) {
    this.#items.delete(key);
  }
  setItem(key: string, value: string) {
    this.#items.set(key, String(value));
  }
}

/** Plugins the phone answers itself; the store holds the pairing. */
function mockPhoneLocal(disk: Record<string, unknown>): void {
  mockIPC(
    (cmd, args) => {
      const linked = desktop.link.handle(cmd, args);
      if (linked !== undefined) return linked;
      const a = (args ?? {}) as { key?: string };
      switch (cmd) {
        case "plugin:store|load":
          return 1;
        case "plugin:store|get":
          return a.key && a.key in disk ? [disk[a.key], true] : [null, false];
        case "plugin:store|entries":
          return Object.entries(disk);
        case "plugin:store|keys":
          return Object.keys(disk);
        case "plugin:store|values":
          return Object.values(disk);
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
  mockWindows("main");
}

async function bootPaired() {
  mockPhoneLocal({ pairing: { link: LINK } });
  const MobileApp = await freshMobileApp();
  render(<MobileApp />);
  // The status bar is App's own: nothing in the phone shell draws a footer.
  // First mount transforms the whole desktop module graph.
  await screen.findByRole("contentinfo", undefined, { timeout: 60_000 });
  if (desktop.link.opened.length === 0) {
    throw new Error("the paired boot opened no link");
  }
  return desktop;
}

describe("phone boot", () => {
  beforeEach(() => {
    attempted.length = 0;
    desktop = new NativeDesktop();
    // Node's own flag-gated `localStorage` global shadows jsdom's with undefined.
    vi.stubGlobal("localStorage", new MemoryStorage());
    // jsdom implements neither; the desktop shell reads both on mount.
    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent: () => false,
    }));
    Element.prototype.scrollIntoView ??= () => {};
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: {
        ready: Promise.resolve(),
        load: async () => [],
        check: () => true,
        add() {},
        addEventListener() {},
        removeEventListener() {},
      },
    });
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    vi.stubEnv("MODE", "mobile");
  });

  afterEach(async () => {
    // Unmounting App releases listeners asynchronously; they must reach the
    // mocked runtime before the file-level teardown removes it.
    cleanup();
    await new Promise((r) => setTimeout(r, 50));
    vi.unstubAllEnvs();
  });

  it("a paired boot mounts App; its first remote calls include get_launch_dir and never pty_close_all", async () => {
    const socket = await bootPaired();

    expect(socket.link.opened).toEqual(["/rpc"]);
    // App's own first tab opens its shell on the desktop, over the link.
    await waitFor(() =>
      expect(socket.calls.map((c) => c.cmd)).toContain("pty_open"),
    );
    const remote = socket.calls.map((c) => c.cmd);
    expect(remote[0]).toBe("get_launch_dir");
    expect(remote).not.toContain("pty_close_all");
    expect(attempted).not.toContain("pty_close_all");
    expect(screen.queryByText(/insecure: plaintext/i)).toBe(null);
  }, 90_000);

  it("the phone build mounts no AI chat surface and never invokes secrets_* or ai_http_*", async () => {
    const socket = await bootPaired();
    // Let the mount's effects settle before judging what they reached.
    await waitFor(() =>
      expect(socket.calls.map((c) => c.cmd)).toContain("pty_open"),
    );
    await new Promise((r) => setTimeout(r, 200));

    expect(screen.queryByText(/open ai agent/i)).toBe(null);
    expect(screen.queryByTitle(/open ai agent/i)).toBe(null);
    expect(screen.queryByText(/connect any ai provider/i)).toBe(null);
    expect(screen.queryByRole("button", { name: /connect provider/i })).toBe(
      null,
    );
    const forbidden = (c: string) =>
      c.startsWith("secrets_") || c.startsWith("ai_http_");
    expect(attempted.filter(forbidden)).toEqual([]);
    expect(socket.calls.map((c) => c.cmd).filter(forbidden)).toEqual([]);
  }, 90_000);

  it("a dropped link shows a reconnect banner and Reconnect dials the desktop again", async () => {
    const socket = await bootPaired();
    act(() => socket.link.end({ kind: "error", message: "desktop went away" }));

    const again = await screen.findByRole("button", { name: /reconnect/i });
    expect(screen.getByText(/desktop went away/)).toBeTruthy();
    expect(screen.getByRole("contentinfo")).toBeTruthy();
    fireEvent.click(again);

    await waitFor(() => expect(socket.link.opened).toEqual(["/rpc", "/rpc"]));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /reconnect/i })).toBe(null),
    );
  }, 90_000);
});
