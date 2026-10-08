// @vitest-environment jsdom

import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import {
  type DesktopFrame,
  decodePhoneFrame,
  encodeDesktopFrame,
  type PhoneFrame,
} from "@/lib/remote/rpcFrames";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// Transforms the graph `freshMobileApp` re-imports while collecting, where no
// test timeout runs; cold, it costs seconds under load inside the first spec.
import "./MobileApp";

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

const KEY = "0123456789abcdef".repeat(4);
const SECRET = "fedcba9876543210".repeat(4);
const LINK = `http://192.168.1.20:4953/#v=2&k=${KEY}&p=${SECRET}`;
const V1_LINK = `http://192.168.1.20:4953/#t=${KEY}`;
const PINNED = { host: "192.168.1.20:4953", fingerprint: "ab12-cd34-ef56" };

type Call = { cmd: string; args: unknown };

/**
 * The phone's own commands: its native link (`link`) and its store plugin.
 * `disk` survives only what `plugin:store|save` flushes; `set` lands in a
 * per-load memory copy, as the real plugin does with autoSave off.
 */
function mockPhone(
  disk: Record<string, unknown>,
  link: FakeNativeLink = new FakeNativeLink(),
  camera?: (args: unknown) => unknown,
): Call[] {
  const calls: Call[] = [];
  let memory: Record<string, unknown> = {};
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    // A paired app dials the desktop at once; the phone's LAN is not reachable here.
    if (cmd === "link_open") return new Promise(() => {});
    if (camera && cmd === "plugin:barcode-scanner|scan") return camera(args);
    const linked = link.handle(cmd, args);
    if (linked !== undefined) return linked;
    const a = (args ?? {}) as { key?: string; value?: unknown };
    switch (cmd) {
      case "plugin:store|load":
        memory = structuredClone(disk);
        return 1;
      case "plugin:store|get":
        return a.key && a.key in memory ? [memory[a.key], true] : [null, false];
      case "plugin:store|has":
        return Boolean(a.key && a.key in memory);
      case "plugin:store|set":
        if (a.key) memory[a.key] = a.value;
        return null;
      case "plugin:store|delete": {
        const had = Boolean(a.key && a.key in memory);
        if (a.key) delete memory[a.key];
        return had;
      }
      case "plugin:store|save":
        for (const k of Object.keys(disk)) delete disk[k];
        Object.assign(disk, structuredClone(memory));
        return null;
      case "plugin:app|name":
        return "Hylla Dev";
      default:
        throw new Error(`unanswered IPC command: ${cmd}`);
    }
  });
  return calls;
}

/**
 * Leaves the named commands unanswered on top of the installed mock: a native
 * round trip that is still running is a state the screen owes something for,
 * and a mock that answers within a tick can never reach it.
 */
function hang(cmds: string[]): string[] {
  const held: string[] = [];
  const internals = (
    window as unknown as {
      __TAURI_INTERNALS__: { invoke: (...args: unknown[]) => unknown };
    }
  ).__TAURI_INTERNALS__;
  const answered = internals.invoke.bind(internals);
  internals.invoke = (...args: unknown[]) => {
    const cmd = args[0] as string;
    if (!cmds.includes(cmd)) return answered(...args);
    held.push(cmd);
    return new Promise(() => {});
  };
  return held;
}

// The store singleton lives at module scope, so a relaunch needs a fresh module.
async function freshMobileApp() {
  vi.resetModules();
  return (await import("./MobileApp")).MobileApp;
}

/**
 * What the link says in the sidebar now, read from the same fresh module the
 * app just loaded.
 */
async function linkLabel(): Promise<string | undefined> {
  return (await import("@/lib/remote/linkStatus")).linkPanel()?.label;
}

/** Pastes under More, as a phone with no camera does. */
async function pairWith(value: string, label?: string): Promise<void> {
  const more = (await screen.findByText("More")).closest("details");
  if (more && !more.open) more.open = true;
  const input = await screen.findByLabelText(/pairing link/i);
  fireEvent.change(input, { target: { value } });
  if (label !== undefined) {
    fireEvent.change(screen.getByRole("textbox", { name: /phone name/i }), {
      target: { value: label },
    });
  }
  fireEvent.click(screen.getByRole("button", { name: /^pair$/i }));
}

/** Every byte the phone asked its store to hold, as one string to search. */
function stored(calls: Call[], disk: Record<string, unknown>): string {
  const writes = calls.filter(
    (c) => c.cmd === "plugin:store|set" || c.cmd === "plugin:store|save",
  );
  return JSON.stringify([writes, disk]);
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
  // A own property shadows jsdom's prototype getter, so a spec that leaves one
  // behind decides what every later spec thinks the app is doing — including
  // one that failed before its own cleanup line.
  const doc = document as { visibilityState?: unknown; hidden?: unknown };
  delete doc.visibilityState;
  delete doc.hidden;
});

describe("mobile entry", () => {
  it("renders the pair screen when no desktop is pinned, asking only link_status and the store", async () => {
    const calls = mockPhone({});
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect(await screen.findByLabelText(/pairing link/i)).toBeTruthy();
    expect(calls.map((c) => c.cmd)).toContain("link_status");
    expect(
      calls.filter(
        (c) => c.cmd !== "link_status" && !c.cmd.startsWith("plugin:store|"),
      ),
    ).toEqual([]);
  });

  it("pairing hands the link to link_pair and persists no pairing secret in the store", async () => {
    const disk: Record<string, unknown> = {};
    const link = new FakeNativeLink();
    link.pairAnswer = PINNED;
    const calls = mockPhone(disk, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith(`  ${LINK}  `, "Evan's iPhone");

    // The computer's owner allowing it is the check: the app opens at once.
    expect(await screen.findByText(/connecting to desktop/i)).toBeTruthy();
    expect(link.pairs).toEqual([
      { link: LINK, label: "Evan's iPhone", path: "/rpc" },
    ]);

    const held = stored(calls, disk);
    expect(held).not.toContain(SECRET);
    expect(held).not.toContain(KEY);
    expect(held).not.toContain("#v=2");
    expect(disk).toEqual({});

    // A relaunch learns the pin from the native side alone.
    cleanup();
    clearMocks();
    mockPhone(disk, link);
    const Relaunched = await freshMobileApp();
    render(<Relaunched />);
    expect(await screen.findByText(/connecting to desktop/i)).toBeTruthy();
    expect(screen.queryByLabelText(/pairing link/i)).toBe(null);
  });

  it("a v1 link is refused with an update-the-desktop message", async () => {
    const disk: Record<string, unknown> = {};
    const link = new FakeNativeLink();
    const calls = mockPhone(disk, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith(V1_LINK);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/update hylla on the desktop/i);
    expect(link.pairs).toEqual([]);
    expect(stored(calls, disk)).not.toContain(KEY);
    expect(screen.getByLabelText(/pairing link/i)).toBeTruthy();
  });

  it("says in one line why a pairing did not land, and pins nothing", async () => {
    const cases: [string | object, RegExp][] = [
      [
        { kind: "bad-link", message: "pairing link has no # fragment" },
        /isn't a Hylla pairing code/,
      ],
      [
        {
          kind: "refused",
          message: "x",
          code: 4009,
          reason: "pairing_declined",
        },
        /^Declined on the computer\.$/,
      ],
      [
        { kind: "refused", message: "x", code: 4000, reason: "rejected" },
        /no longer works/,
      ],
      [{ kind: "unreachable", message: "x" }, /Can't reach your computer/],
      // iOS says "No route to host" for a LAN dial its Local Network setting
      // blocks: the line names the fix and this app as Settings lists it.
      [
        {
          kind: "unreachable",
          message: "no desktop address answered: 192.168.1.81:4960: x",
          hint: "local-network",
        },
        /^Can't reach your computer\. Turn on Local Network for Hylla Dev in iPhone Settings, then scan again\.$/,
      ],
    ];
    const said: boolean[] = [];
    for (const [refusal, want] of cases) {
      cleanup();
      clearMocks();
      const link = new FakeNativeLink();
      link.refusePair = refusal as typeof link.refusePair;
      mockPhone({}, link);
      const MobileApp = await freshMobileApp();
      render(<MobileApp />);
      await pairWith(LINK);
      said.push(
        want.test((await screen.findByRole("alert")).textContent ?? "") &&
          link.paired === null,
      );
    }

    expect(said).toEqual([true, true, true, true, true]);
  });

  it("waits on 'Approve on your computer' with the native side's match code, and Cancel returns to the first screen with no error", async () => {
    const link = new FakeNativeLink();
    link.holdPair = true;
    link.matchCode = "305 118";
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith(LINK);
    const code = (await screen.findByTestId("pair-match-code")).textContent;
    const waiting = screen.getByRole("status");
    fireEvent.click(screen.getByRole("button", { name: /^cancel$/i }));

    expect([waiting.textContent, code]).toEqual([
      "Approve on your computer",
      "305 118",
    ]);
    expect(
      await screen.findByRole("button", { name: /scan qr code/i }),
    ).toBeTruthy();
    expect([link.calls.includes("link_pair_cancel"), link.paired]).toEqual([
      true,
      null,
    ]);
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a scanned QR reaches link_pair byte-for-byte; a cancelled scan is silent and a failed one says so, leaving paste", async () => {
    // The camera answers through the plugin's own binding, so the default scanner is what runs.
    let camera: () => unknown = () => ({ content: LINK, format: "QR_CODE" });
    const disk: Record<string, unknown> = {};
    const link = new FakeNativeLink();
    link.pairAnswer = PINNED;
    const calls = mockPhone(disk, link, () => camera());
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    const more = (await screen.findByText("More")).closest("details");
    if (more) more.open = true;
    fireEvent.change(screen.getByRole("textbox", { name: /phone name/i }), {
      target: { value: "Evan's iPhone" },
    });
    fireEvent.click(screen.getByRole("button", { name: /scan qr code/i }));

    expect(await screen.findByText(/connecting to desktop/i)).toBeTruthy();
    expect(link.pairs).toEqual([
      { link: LINK, label: "Evan's iPhone", path: "/rpc" },
    ]);
    const scans = calls.filter((c) => c.cmd === "plugin:barcode-scanner|scan");
    expect(scans).toHaveLength(1);
    expect((scans[0].args as { formats?: unknown }).formats).toEqual([
      "QR_CODE",
    ]);
    expect(stored(calls, disk)).not.toContain(SECRET);

    const shown: (string | null)[] = [];
    for (const refusal of ["cancelled", "Camera failed"]) {
      cleanup();
      clearMocks();
      camera = () => {
        throw new Error(refusal);
      };
      const refused = new FakeNativeLink();
      mockPhone({}, refused, () => camera());
      const Again = await freshMobileApp();
      render(<Again />);

      fireEvent.click(
        await screen.findByRole("button", { name: /scan qr code/i }),
      );
      await new Promise((r) => setTimeout(r, 50));
      shown.push(screen.queryByRole("alert")?.textContent ?? null);

      expect(refused.pairs).toEqual([]);
      await pairWith(LINK);
      await screen.findByText(/connecting to desktop/i);
      expect(refused.pairs).toEqual([
        { link: LINK, label: expect.any(String), path: "/rpc" },
      ]);
    }
    expect(shown).toEqual([
      null,
      "Couldn't scan. Try again, or paste the link under More.",
    ]);
  });

  it("the device name defaults from the platform and is sent as the label", async () => {
    Object.defineProperty(navigator, "platform", {
      configurable: true,
      value: "iPhone",
    });
    try {
      const link = new FakeNativeLink();
      mockPhone({}, link);
      const MobileApp = await freshMobileApp();

      render(<MobileApp />);
      await pairWith(LINK);

      await screen.findByText(/connecting to desktop/i);
      expect(link.pairs).toEqual([
        { link: LINK, label: "iPhone", path: "/rpc" },
      ]);
    } finally {
      // The own property shadows jsdom's prototype getter; removing it restores that.
      delete (navigator as { platform?: string }).platform;
    }
  });

  it("a pinned desktop skips the pair screen and shows its fingerprint as the secure indicator", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect(await screen.findByText(/connecting to desktop/i)).toBeTruthy();
    // The dot is what shows; the fingerprint is one tap in, not chrome.
    const secure = screen.getByRole("status", { name: /encrypted link/i });
    expect(secure.querySelector("[data-testid='link-dot']")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /^connecting$/i }));
    expect(screen.getByRole("dialog").textContent).toContain(
      PINNED.fingerprint,
    );
    expect(screen.queryByText(/insecure/i)).toBe(null);
    expect(screen.queryByLabelText(/pairing link/i)).toBe(null);
  });

  // Typing the old link lost belongs to the old pairing: under a new desktop it
  // would read as that desktop's.
  it("clears the typing band when the desktop is forgotten and when a phone pairs again", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    // After the reset, so it is the same module the fresh app reads.
    const notices = await import("@/lib/remote/linkStatus");

    // Every session attached under a pairing ends through this signal.
    let ended = 0;
    notices.onPairingEnd(() => {
      ended += 1;
    });

    render(<MobileApp />);
    await screen.findByText(/connecting to desktop/i);
    const lost = "Typing in desktop 7 was not sent.";
    act(() => notices.sayLinkNotice("pty:7", lost));
    const shownBeforeForget = screen.queryByText(lost) !== null;

    fireEvent.click(screen.getByRole("button", { name: /^connecting$/i }));
    fireEvent.click(screen.getByRole("button", { name: /forget desktop/i }));
    await screen.findByLabelText(/pairing link/i);
    const afterForget = [notices.linkNotices(), ended];

    // One more line lands late, from the session the forget tore down.
    act(() => notices.sayLinkNotice("pty:7", lost));
    await pairWith(LINK);
    await screen.findByText(/connecting to desktop/i);

    expect([
      shownBeforeForget,
      afterForget,
      notices.linkNotices(),
      ended,
      screen.queryByText(lost),
    ]).toEqual([true, [[], 1], [], 2, null]);
  });

  // The pairing is still there when the forget fails, so what it lost is still
  // the reader's to see, and nothing attached under it may end.
  it("keeps the typing band and every session when the forget fails", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.refuseForget = "the phone's keystore is unreachable";
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    const notices = await import("@/lib/remote/linkStatus");
    let ended = 0;
    notices.onPairingEnd(() => {
      ended += 1;
    });

    render(<MobileApp />);
    await screen.findByText(/connecting to desktop/i);
    const lost = "Typing in desktop 7 was not sent.";
    act(() => notices.sayLinkNotice("pty:7", lost));

    fireEvent.click(screen.getByRole("button", { name: /^connecting$/i }));
    fireEvent.click(screen.getByRole("button", { name: /forget desktop/i }));
    await screen.findByText(/didn't work either/i);

    expect([notices.linkNotices(), ended]).toEqual([[lost], 0]);
  });

  it("removes a pairing link an older build left in the store", async () => {
    const disk: Record<string, unknown> = { pairing: { link: V1_LINK } };
    mockPhone(disk);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    await screen.findByLabelText(/pairing link/i);
    await waitFor(() => expect(disk).toEqual({}));
  });

  it("surfaces a link_status failure as an alert", async () => {
    mockIPC(() => {
      throw new Error("store unavailable");
    });
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/pair again/i);
  });

  // The only act that can clear an unreadable pairing is forgetting the link,
  // so that act belongs on the screen that reports it.
  it("offers a way out of unreadable pairing state instead of a dead-end alert", async () => {
    const link = new FakeNativeLink();
    link.refuseStatus =
      "stored desktop pin is 46 bytes and unreadable; forget the link to reset";
    const calls = mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    const alert = await screen.findByRole("alert");
    const shown = alert.textContent ?? "";
    link.refuseStatus = null;
    fireEvent.click(
      screen.getByRole("button", { name: /forget link and pair again/i }),
    );

    expect(await screen.findByLabelText(/pairing link/i)).toBeTruthy();
    expect(calls.map((c) => c.cmd)).toContain("link_forget");
    expect(shown).not.toMatch(/bytes/);
  });

  it("says so when the way out does not land either, instead of repainting the same screen", async () => {
    const link = new FakeNativeLink();
    link.refuseStatus =
      "stored desktop pin is 46 bytes and unreadable; forget the link to reset";
    link.refuseForget = "the phone's keystore is unreachable";
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    const before = (await screen.findAllByRole("alert"))
      .map((a) => a.textContent ?? "")
      .join(" ");
    fireEvent.click(
      screen.getByRole("button", { name: /forget link and pair again/i }),
    );

    const said = await screen.findByText(/didn't work either/i);
    expect([before, said.getAttribute("role")]).toEqual([
      expect.not.stringMatching(/didn't work either/i),
      "alert",
    ]);
  });

  // Nothing else reads the fragment, so a v1 link the shape test misses reaches
  // the native parser, which can only answer "pair again" — the one message
  // that does not tell the user their DESKTOP is what needs updating.
  it("a v1 link whose token carries no value is refused the same way", async () => {
    const link = new FakeNativeLink();
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith(`http://192.168.1.20:4953/#v=2&k=${KEY}&t`);

    expect((await screen.findByRole("alert")).textContent).toMatch(
      /update hylla on the desktop/i,
    );
    expect(link.pairs).toEqual([]);
  });

  // The fingerprint is the user's only check that the link reached their own
  // desktop. A pin missing one would be shown as `undefined` on the screen that
  // asks them to compare it, which reads as "nothing to check" rather than "do
  // not trust this".
  it("a pinned desktop with no fingerprint is unreadable, not a desktop to confirm", async () => {
    const link = new FakeNativeLink();
    link.paired = { host: "192.168.1.20:4953" } as typeof link.paired;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect((await screen.findByRole("alert")).textContent).toMatch(
      /can't read this phone's pairing/i,
    );
  });

  // Any lock-state failure reads as locked. A half-answer that slips through
  // instead reports `enabled: undefined`, which is the lock silently deciding
  // it is off.
  it("a lock state missing a field is refused rather than half-believed", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.lock = { locked: true } as typeof link.lock;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect((await screen.findByRole("alert")).textContent).toMatch(
      /answered no lock state/i,
    );
    expect(screen.getByRole("button", { name: /^unlock$/i })).toBeTruthy();
  });

  // autoSave is off, so every launch would otherwise write the store to clear a
  // key that has not been there since the build that wrote it.
  it("a store with no legacy pairing is read and not rewritten", async () => {
    const calls = mockPhone({ "link.retry_attempts": 3 });
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    await screen.findByLabelText(/pairing link/i);
    expect(calls.map((c) => c.cmd)).not.toContain("plugin:store|save");
  });

  // The app switcher snapshots the phone on its way out, so a launch that is
  // already in the background must paint the cover first, not on the way back.
  // `hidden` alone is not enough to put the terminal out of reach: the frame
  // carries its own `display`, so `inert` is what stops a touch or a screen
  // reader landing on the desktop behind the cover.
  it("a phone launched in the background covers the terminal and puts it out of reach", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    setVisibility("hidden");

    render(<MobileApp />);

    expect(await screen.findByTestId("privacy-cover")).toBeTruthy();
    const frame = await screen.findByLabelText("Encrypted link");
    expect(frame.closest("[inert]")).not.toBe(null);

    act(() => setVisibility("visible"));
    expect(screen.queryByTestId("privacy-cover")).toBe(null);
    expect(frame.closest("[inert]")).toBe(null);
  });

  // Reading the lock takes a native round trip. Rendering nothing meanwhile is
  // a blank screen a person cannot tell from a hung app.
  it("says it is checking the lock rather than painting nothing", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    hang(["phone_lock_state"]);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);

    expect(
      await screen.findByRole("status", { name: /checking lock/i }),
    ).toBeTruthy();
  });

  // The only act that clears an unreadable pairing is slow and native. A second
  // tap on a button that looks untouched sends a second forget, and the screen
  // never says the first was heard.
  it("the way out of an unreadable pairing says it is running and takes one tap", async () => {
    const link = new FakeNativeLink();
    link.refuseStatus = "stored desktop pin is unreadable; forget the link";
    mockPhone({}, link);
    const forgets = hang(["link_forget"]);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    const out = await screen.findByRole("button", {
      name: /forget link and pair again/i,
    });
    fireEvent.click(out);

    const busy = await screen.findByRole("button", { name: /forgetting/i });
    fireEvent.click(busy);
    expect([busy.hasAttribute("disabled"), forgets]).toEqual([
      true,
      ["link_forget"],
    ]);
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
 * CALL frames each answered by id; any other frame fails its decode. Like the running desktop today,
 * it answers `get_launch_dir` and refuses the rest as undeclared.
 */
class NativeDesktop {
  readonly link = new FakeNativeLink();
  readonly calls: PhoneFrame[] = [];
  /**
   * What `remote_sessions` reports. Empty by default, so only a spec that is
   * about mirroring pays for a desktop terminal to mirror.
   */
  sessions: { id: number; cols: number; rows: number; shell_pid: number }[] =
    [];
  /**
   * The id `pty_open` hands the phone's own shell; null refuses it, so only a
   * spec about the phone's own terminal pays for one.
   */
  ownShell: number | null = null;
  /** Terminals this desktop no longer has, as a restart leaves them. */
  readonly goneShells = new Set<number>();

  constructor() {
    this.link.onSend = (frame) => {
      const call = decodePhoneFrame(frame);
      this.calls.push(call);
      const reply = encodeDesktopFrame(this.answer(call));
      queueMicrotask(() => {
        if (this.link.live) this.link.deliver(reply);
      });
    };
  }

  private answer(call: PhoneFrame): DesktopFrame {
    const { id } = call;
    switch (call.cmd) {
      case "get_launch_dir":
        return { kind: "OK_JSON", id, value: "/work" };
      case "remote_sessions":
        return { kind: "OK_JSON", id, value: this.sessions };
      case "remote_pty_attach":
        // The desktop's size and its declared resend bound, as `attach` in
        // `src-tauri/src/modules/remote/rpc/pty.rs` answers.
        return {
          kind: "OK_JSON",
          id,
          value: { cols: 80, rows: 24, typingWaitLimitMs: 10_000 },
        };
      case "pty_open":
        if (this.ownShell === null) break;
        return { kind: "OK_JSON", id, value: this.ownShell };
      // A close of a terminal already gone answers Ok, as `remote_close` does.
      case "pty_resize":
      case "pty_close":
        if (this.ownShell === null) break;
        return { kind: "OK_JSON", id, value: null };
      case "pty_write": {
        if (this.ownShell === null || call.kind !== "CALL_RAW") break;
        const pty = Number(call.headers.find(([k]) => k === "x-pty-id")?.[1]);
        // `gone` in `src-tauri/src/modules/pty/mod.rs`.
        return this.goneShells.has(pty)
          ? {
              kind: "ERR",
              id,
              message: `pty-gone: pty_write: terminal ${pty} is gone; the desktop no longer has it`,
            }
          : { kind: "OK_JSON", id, value: null };
      }
      case "remote_pty_reattach": {
        if (this.ownShell === null || call.kind !== "CALL") break;
        const pty = Number(call.args.id);
        // `remote_reattach` and `gone` in `src-tauri/src/modules/pty/mod.rs`.
        return this.goneShells.has(pty)
          ? {
              kind: "ERR",
              id,
              message: `pty-gone: remote_pty_reattach: terminal ${pty} is gone; the desktop no longer has it`,
            }
          : {
              kind: "OK_JSON",
              id,
              value: {
                cols: 80,
                rows: 24,
                replayed: "full",
                replayBytes: 0,
                exited: null,
                lost: null,
              },
            };
      }
    }
    return {
      kind: "ERR",
      id,
      message: `"${call.cmd}" is not declared in Settings > Pairing > What the phone may start`,
    };
  }
}

let desktop: NativeDesktop;

/** What WKWebView reports as the app leaves and re-enters the foreground. */
function setVisibility(state: DocumentVisibilityState): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
  Object.defineProperty(document, "hidden", {
    configurable: true,
    get: () => state === "hidden",
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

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

/** Plugins the phone answers itself; the native link holds the pin. */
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

/** The declarations the phone shell seeds into an empty store at launch. */
function shippedPhoneStore(): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      path.resolve(
        __dirname,
        "../../../mobile/src-tauri/defaults/phone-link.json",
      ),
      "utf8",
    ),
  );
}

/** A redial waits out the shipped first backoff step before it dials. */
const REDIAL = { timeout: 10_000 };

async function bootPaired() {
  desktop.link.paired = PINNED;
  mockPhoneLocal(shippedPhoneStore());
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
    // The own properties shadow jsdom's prototype getters; removing them restores those.
    const doc = document as { visibilityState?: unknown; hidden?: unknown };
    delete doc.visibilityState;
    delete doc.hidden;
  });

  it("a paired boot mounts App; its first remote calls include get_launch_dir and never the desktop's reload lifecycle", async () => {
    const socket = await bootPaired();

    expect(socket.link.opened).toEqual(["/rpc"]);
    // App's own first tab opens its shell on the desktop, over the link.
    await waitFor(() =>
      expect(socket.calls.map((c) => c.cmd)).toContain("pty_open"),
    );
    const remote = socket.calls.map((c) => c.cmd);
    expect(remote[0]).toBe("get_launch_dir");
    for (const cmd of [
      "pty_detach_all",
      "pty_reap_unclaimed",
      "pty_reattach",
    ]) {
      expect(remote, cmd).not.toContain(cmd);
      expect(attempted, cmd).not.toContain(cmd);
    }
    expect(screen.queryByText(/insecure: plaintext/i)).toBe(null);
  }, 90_000);

  /**
   * End to end only: the mode `applyMobileTheme` painted is still on the
   * document once the desktop App and its terminal have mounted over it.
   *
   * The FIRST-RUN seat of that agreement is NOT observable here — the desktop's
   * stored preference lands through `loadPreferences` within a tick and
   * overwrites the seed long before this assertion runs. `ThemeProviderFirstRun`
   * is what locks the seed itself.
   */
  it("keeps one mode from the boot paint through the mounted terminal", async () => {
    const { applyMobileTheme } = await import("./mobileTheme");
    applyMobileTheme(document.documentElement);
    const booted = document.documentElement.classList.contains("dark")
      ? "dark"
      : "light";
    // matchMedia is stubbed light here, so a hardcoded dark boot paint diverges.
    expect(booted).toBe("light");

    const socket = await bootPaired();
    await waitFor(() =>
      expect(socket.calls.map((c) => c.cmd)).toContain("pty_open"),
    );
    await new Promise((r) => setTimeout(r, 200));

    expect(document.documentElement.classList.contains(booted)).toBe(true);
    expect(
      document.documentElement.classList.contains(
        booted === "dark" ? "light" : "dark",
      ),
    ).toBe(false);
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

  it("the_lock_screen_hides_the_terminal_and_unlock_invokes_phone_unlock", async () => {
    desktop.link.paired = PINNED;
    desktop.link.lock = { locked: true, enabled: true };
    desktop.link.refuseUnlock = {
      kind: "cancelled",
      message: "unlock cancelled",
    };
    mockPhoneLocal({});
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    const unlocks = () =>
      desktop.link.calls.filter((c) => c === "phone_unlock").length;

    // Cold start is locked: no terminal, and the desktop is never dialled.
    fireEvent.click(await screen.findByRole("button", { name: /^unlock$/i }));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "unlock cancelled",
    );
    expect(unlocks()).toBe(1);
    expect(desktop.link.opened).toEqual([]);
    expect(document.querySelector("[data-phone-frame]")).toBe(null);
    expect(screen.queryByRole("contentinfo")).toBe(null);

    desktop.link.refuseUnlock = {
      kind: "auth-failed",
      message: "not recognised; the phone stays locked",
    };
    fireEvent.click(screen.getByRole("button", { name: /^unlock$/i }));
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain("not recognised"),
    );
    expect(unlocks()).toBe(2);
    expect(desktop.link.opened).toEqual([]);

    // A granted unlock dials the desktop and shows the terminal.
    fireEvent.click(screen.getByRole("button", { name: /^unlock$/i }));
    await screen.findByRole("contentinfo", undefined, { timeout: 60_000 });
    expect(unlocks()).toBe(3);
    expect(desktop.link.opened).toEqual(["/rpc"]);
    expect(screen.queryByRole("button", { name: /^unlock$/i })).toBe(null);
    const frame = document.querySelector("[data-phone-frame]");
    expect(frame).not.toBe(null);

    // Backgrounded: the cover hides the terminal before the app switcher snapshots it.
    act(() => setVisibility("hidden"));
    expect(screen.getByTestId("privacy-cover")).toBeTruthy();
    expect(frame?.closest("[hidden]")).not.toBe(null);
    expect(screen.queryByRole("contentinfo")).toBe(null);

    // Back in front is the same terminal, unlocked: being away is not a lock.
    act(() => setVisibility("visible"));
    expect(screen.queryByTestId("privacy-cover")).toBe(null);
    expect(screen.queryByRole("button", { name: /^unlock$/i })).toBe(null);
    expect(document.querySelector("[data-phone-frame]")).toBe(frame);
    expect(frame?.closest("[hidden]")).toBe(null);
    expect(unlocks()).toBe(3);
  }, 90_000);

  it("an unusable lock declaration keeps the phone locked and names the setting in plain words", async () => {
    desktop.link.paired = PINNED;
    desktop.link.lock = { locked: true, enabled: true };
    // The native text for a missing `lock.enabled`, as phone_lock.rs writes it.
    const native =
      "The phone lock is not set up: its on/off setting is missing. The phone stays locked.";
    desktop.link.refuseLockState = native;
    mockPhoneLocal({});
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);

    const shown = (await screen.findByRole("alert")).textContent ?? "";
    expect(shown).toContain(native);
    expect(shown).not.toMatch(/`|lock\.enabled/);
    expect(screen.getByRole("button", { name: /^unlock$/i })).toBeTruthy();
    expect(desktop.link.opened).toEqual([]);
    expect(document.querySelector("[data-phone-frame]")).toBe(null);
  });

  /**
   * The link as the sidebar shows it (DL-578 item 2): the bar's Sidebar item
   * opens the drawer, whose foot holds the link's dot.
   */
  async function sidebarLink(): Promise<HTMLElement> {
    const bar = await screen.findByRole("navigation", { name: "Main" });
    if (screen.queryByRole("dialog", { name: "Sidebar" }) === null) {
      fireEvent.click(within(bar).getByRole("button", { name: /^Sidebar/ }));
    }
    const drawer = await screen.findByRole("dialog", { name: "Sidebar" });
    return within(drawer).getByTestId("phone-drawer-link");
  }

  it("shows nothing over the screen while connected, and names the link in the sidebar with the fingerprint one tap in", async () => {
    const socket = await bootPaired();
    // B3: no Connected strip while the link is up.
    expect(document.querySelector("[data-link-row]")).toBe(null);
    const link = await sidebarLink();
    expect(link.textContent).toContain("Connected");
    // The address belongs in the detail, not in the line the dot is for.
    expect(link.textContent).not.toContain(PINNED.host);

    fireEvent.click(within(link).getByRole("button", { name: /^connected$/i }));
    const detail =
      within(link).getByRole("dialog", { name: /detail/ }).textContent ?? "";
    expect(detail).toContain(PINNED.fingerprint);
    expect(detail).toContain(PINNED.host);

    act(() => socket.link.end({ kind: "error", message: "desktop went away" }));
    await waitFor(
      () => expect(socket.link.opened).toEqual(["/rpc", "/rpc"]),
      REDIAL,
    );
    await waitFor(async () => expect(await linkLabel()).toBe("Connected"));
    expect(document.querySelector("[data-link-row]")).toBe(null);
  }, 90_000);

  // The link's own controls, in the sidebar: hold the link now, and let it
  // back from the same place.
  it("pauses the link from the sidebar and resumes it from the same place", async () => {
    const socket = await bootPaired();
    const link = await sidebarLink();
    fireEvent.click(within(link).getByRole("button", { name: /^connected$/i }));
    fireEvent.click(within(link).getByRole("button", { name: /^pause$/i }));

    await waitFor(() => expect(link.textContent).toContain("Paused"));

    fireEvent.click(within(link).getByRole("button", { name: /^paused$/i }));
    fireEvent.click(within(link).getByRole("button", { name: /^resume$/i }));

    await waitFor(() => expect(socket.link.opened).toEqual(["/rpc", "/rpc"]));
  }, 90_000);

  it("a desktop that stays away is retried, then named with a Try again that dials it", async () => {
    const socket = await bootPaired();
    socket.link.unreachable = true;
    act(() => socket.link.end({ kind: "error", message: "desktop went away" }));

    // The shipped bounds run to their end before the phone asks for a tap.
    const again = await screen.findByRole(
      "button",
      { name: /try again/i },
      { timeout: 60_000 },
    );
    expect(screen.getByText(/can't reach the desktop/i)).toBeTruthy();
    // The tabs stay: a drop never unmounts the desktop's App.
    expect(screen.getByRole("contentinfo")).toBeTruthy();
    socket.link.unreachable = false;
    fireEvent.click(again);

    await waitFor(() => expect(socket.link.opened).toEqual(["/rpc", "/rpc"]));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /try again/i })).toBe(null),
    );
  }, 120_000);

  // iOS freezes the process, so the native side reports the socket it lost
  // while suspended only once the app is already back in front. Opening the app
  // is the whole request to be connected; nothing here waits for a tap.
  it("brings the link back by itself when the app returns to the foreground", async () => {
    const socket = await bootPaired();

    act(() => setVisibility("hidden"));
    act(() => setVisibility("visible"));
    act(() => socket.link.end({ kind: "error", message: "the phone slept" }));

    await waitFor(
      () => expect(socket.link.opened).toEqual(["/rpc", "/rpc"]),
      REDIAL,
    );
    await waitFor(async () => expect(await linkLabel()).toBe("Connected"));
    expect(screen.queryByRole("button", { name: /try again/i })).toBe(null);
  }, 90_000);

  // PhoneNav's own spec proves what each button asks for; only the real App
  // can prove it hands over the right action for each ask, so this taps the
  // bar App draws and reads the area App then says is open.
  it("the tab bar App draws opens the board, the graph, and the sidebar on the terminals", async () => {
    await bootPaired();
    const bar = await screen.findByRole("navigation", { name: "Main" });
    expect(
      within(bar)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual(["Sidebar", "Terminals", "Graph", "Board"]);
    const tab = (name: string) =>
      within(bar).getByRole("button", { name: new RegExp(`^${name}$`) });
    const open = () =>
      within(bar)
        .getAllByRole("button")
        .filter((b) => b.getAttribute("aria-current") === "page")
        .map((b) => b.textContent);
    await waitFor(() => expect(open()).toEqual(["Terminals"]));

    fireEvent.click(tab("Board"));
    await waitFor(() => expect(open()).toEqual(["Board"]));
    fireEvent.click(tab("Graph"));
    await waitFor(() => expect(open()).toEqual(["Graph"]));

    // Terminals opens App's own drawer on the list, and a pick goes there.
    fireEvent.click(tab("Terminals"));
    const drawer = await screen.findByRole("dialog", { name: "Sidebar" });
    const list = within(drawer).getByTestId("terminals-list");
    const here = await within(list).findByTestId("terminal-rows");
    const rows = within(here).getAllByRole("button");
    expect(rows.length).toBeGreaterThan(0);
    // One list: nothing splits the terminals between a phone and a computer.
    expect(list.textContent).not.toMatch(/this phone|your computer/i);
    fireEvent.click(rows[0] as HTMLElement);
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Sidebar" })).toBe(null),
    );
    await waitFor(() => expect(open()).toEqual(["Terminals"]));

    // Sidebar opens the same drawer on its panels, not on the list.
    fireEvent.click(tab("Sidebar"));
    const panels = await screen.findByRole("dialog", { name: "Sidebar" });
    expect(within(panels).queryByTestId("terminals-list")).toBe(null);
    // The open drawer hides the page behind it from the accessibility tree.
    expect(
      within(bar)
        .getByRole("button", { name: "Sidebar", hidden: true })
        .getAttribute("aria-expanded"),
    ).toBe("true");
  }, 90_000);

  /** Every attach the phone made, oldest first. */
  function attached(socket: NativeDesktop): unknown[] {
    return socket.calls
      .filter((c) => c.cmd === "remote_pty_attach")
      .map((c) => (c as { args: { id?: unknown } }).args.id);
  }

  // The boot itself, not the helper: nothing else calls `syncDesktopTabs`,
  // so short-circuiting it is invisible to every other spec.
  it("opens on the desktop's newest terminal rather than a shell of its own", async () => {
    desktop = new NativeDesktop();
    desktop.sessions = [
      { id: 3, cols: 80, rows: 24, shell_pid: 101 },
      { id: 11, cols: 80, rows: 24, shell_pid: 102 },
      { id: 7, cols: 80, rows: 24, shell_pid: 103 },
    ];
    const socket = await bootPaired();

    await waitFor(() => expect(attached(socket)).toEqual([11]), {
      timeout: 20_000,
    });
    expect(socket.calls.map((c) => c.cmd)).toContain("remote_sessions");
    // The terminal list names it, on screen, by the one name it has.
    const bar = await screen.findByRole("navigation", { name: "Main" });
    fireEvent.click(within(bar).getByRole("button", { name: /^Terminals/ }));
    const drawer = await screen.findByRole("dialog", { name: "Sidebar" });
    const onScreen = await within(drawer).findByRole("button", {
      current: "page",
    });
    expect(onScreen.textContent).toMatch(/Terminal 11/);
  }, 90_000);

  // A drop and its redial through a REAL RpcClient: its close is what marks
  // the link lost, and only that lets the attached session reattach.
  it("reattaches the mirrored session after the link drops, with no tap anywhere", async () => {
    desktop = new NativeDesktop();
    desktop.sessions = [{ id: 5, cols: 80, rows: 24, shell_pid: 200 }];
    const socket = await bootPaired();
    await waitFor(() => expect(attached(socket)).toEqual([5]), {
      timeout: 20_000,
    });

    act(() => socket.link.end({ kind: "error", message: "wifi dropped" }));

    await waitFor(
      () => expect(socket.link.opened).toEqual(["/rpc", "/rpc"]),
      REDIAL,
    );
    await waitFor(() => expect(attached(socket)).toEqual([5, 5]), {
      timeout: 20_000,
    });
  }, 90_000);

  // The desktop numbers its terminals afresh each launch: after a restart the
  // same number is another shell, and the phone's tab for the old one is dead.
  it("closes a tab whose desktop terminal is gone, says so, and mirrors the live one", async () => {
    desktop = new NativeDesktop();
    desktop.sessions = [{ id: 5, cols: 80, rows: 24, shell_pid: 200 }];
    const socket = await bootPaired();
    await waitFor(() => expect(attached(socket)).toEqual([5]), {
      timeout: 20_000,
    });

    desktop.sessions = [{ id: 5, cols: 80, rows: 24, shell_pid: 900 }];
    act(() => socket.link.end({ kind: "error", message: "desktop restarted" }));

    await waitFor(
      () =>
        expect(document.body.textContent).toContain(
          "Closed “Terminal 5”: the desktop no longer has that terminal.",
        ),
      { timeout: 20_000 },
    );
    const lists = socket.calls.filter((c) => c.cmd === "remote_sessions");
    expect(lists.length).toBeGreaterThanOrEqual(2);
  }, 90_000);

  // A shell the phone opened itself ends with the desktop; its number is never
  // handed out again, so the tab can only ask, be told, and close as a
  // mirrored one does.
  it("closes a tab of the phone's own shell the desktop no longer has, and says so", async () => {
    desktop = new NativeDesktop();
    desktop.ownShell = 77;
    const socket = await bootPaired();
    await waitFor(
      () => expect(socket.calls.map((c) => c.cmd)).toContain("pty_open"),
      { timeout: 20_000 },
    );

    socket.goneShells.add(77);
    act(() => socket.link.end({ kind: "error", message: "desktop restarted" }));

    await waitFor(
      () =>
        expect(document.body.textContent).toMatch(
          /Closed “[^”]+”: the desktop no longer has that terminal\./,
        ),
      { timeout: 20_000 },
    );
    // Asked by taking its output back onto the new link, which a gone
    // terminal refuses by name.
    const asked = socket.calls.filter(
      (c) =>
        c.cmd === "remote_pty_reattach" &&
        c.kind === "CALL" &&
        c.args.id === 77,
    );
    expect(asked.length).toBeGreaterThanOrEqual(1);
  }, 90_000);
});
