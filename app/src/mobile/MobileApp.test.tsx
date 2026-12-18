// @vitest-environment jsdom

import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { foldOpen } from "@/components/ui/fold-bar.test-support";
import { FakeDesktop } from "@/lib/remote/fakeDesktop.test-support";
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  type Mock,
  vi,
} from "vitest";
// Transforms the graph `freshMobileApp` re-imports while collecting, where no
// test timeout runs; cold, it costs seconds under load inside the first spec.
import "./MobileApp";
import type { Purged } from "@/lib/deviceDrafts";
import {
  mockPhoneShell,
  PHONE_STORE,
  type ShellCall,
  stubBrowserGaps,
} from "./phoneShell.test-support";

const KEY = "0123456789abcdef".repeat(4);
const SECRET = "fedcba9876543210".repeat(4);
const LINK = `http://192.168.1.20:4953/#v=2&k=${KEY}&p=${SECRET}`;
const V1_LINK = `http://192.168.1.20:4953/#t=${KEY}`;
const PINNED = { host: "192.168.1.20:4953", fingerprint: "ab12-cd34-ef56" };

type Call = ShellCall;

/**
 * The phone shell with `disk` as its own store file and `link` as its native
 * link, before it has a desktop to reach.
 */
function mockPhone(
  disk: Record<string, unknown>,
  link: FakeNativeLink = new FakeNativeLink(),
  camera?: (args: unknown) => unknown,
): Call[] {
  return mockPhoneShell({
    files: { [PHONE_STORE]: disk },
    link,
    answer: (cmd, args) => {
      // A paired app dials the desktop at once; the phone's LAN is not reachable here.
      if (cmd === "link_open") return new Promise(() => {});
      if (camera && cmd === "plugin:barcode-scanner|scan") return camera(args);
      if (cmd === "plugin:app|name") return "Hylla Test";
      // The phone's markup folder, empty: a sign-out lists it to delete it.
      if (cmd === "markup_pending") return [];
      return undefined;
    },
  });
}

/**
 * Taps Forget computer in the link's detail, then confirms the ask it opens,
 * as a person ending the pairing does.
 */
function forgetComputer(): void {
  fireEvent.click(screen.getByRole("button", { name: /^connecting$/i }));
  fireEvent.click(screen.getByRole("button", { name: /forget computer/i }));
  fireEvent.click(
    within(screen.getByRole("alertdialog")).getByRole("button", {
      name: "Forget computer",
    }),
  );
}

/** Confirms the forget ask that a new pairing from Pair again opens. */
async function confirmForget(): Promise<void> {
  fireEvent.click(
    within(await screen.findByRole("alertdialog")).getByRole("button", {
      name: "Forget computer",
    }),
  );
}

const NOT_DELETED = "Hylla could not delete your unsent text";

/** A purge answer that leaves one file of typed text, with why. */
const PURGE_LEFT: Purged = {
  removed: 0,
  left: [{ file: "a1b2.json", key: "comment/c7", why: "remove: it is locked" }],
};

/**
 * Installs a recovery store holding one typed text into the modules the
 * fresh app reads: call it after `freshMobileApp`.
 */
async function keptDraft() {
  const drafts = await import("@/lib/fieldDraft");
  const { DeviceDrafts } = await import("@/lib/deviceDrafts");
  const { MemoryRecoveryStore } = await import("@/lib/fieldDraft.test-support");
  const recovery = new MemoryRecoveryStore();
  recovery.epoch = 1;
  const page = DeviceDrafts.loaded(recovery, 1);
  drafts.installDeviceDrafts(page);
  drafts.writeFieldDraft("board-comment:c1", "Typed under the old pairing.");
  await page.flush();
  return { recovery, page };
}

/** Taps Forget link and pair again on a damaged pairing, then confirms. */
function forgetDamagedLink(): void {
  fireEvent.click(
    screen.getByRole("button", { name: /forget link and pair again/i }),
  );
  fireEvent.click(
    within(screen.getByRole("alertdialog")).getByRole("button", {
      name: "Forget link and pair again",
    }),
  );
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
  const more = await screen.findByTestId("pair-more");
  if (!foldOpen(more)) fireEvent.click(within(more).getByText("More"));
  const input = await screen.findByLabelText(/pairing link/i);
  fireEvent.change(input, { target: { value } });
  if (label !== undefined) {
    fireEvent.change(screen.getByRole("textbox", { name: /device name/i }), {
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

/**
 * The phone's store apart from its list of saved boards, which the board's
 * store writes as it opens: the board cache's own specs prove that list.
 */
function apartFromSavedBoards(
  disk: Record<string, unknown>,
): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(disk).filter(([k]) => k !== "saved_boards"),
  );
}

/** The web view's storage, every key of it readable by a scan. */
class SeenStorage implements Storage {
  readonly #items = new Map<string, string>();
  get length(): number {
    return this.#items.size;
  }
  names(): string[] {
    return [...this.#items.keys()];
  }
  key(i: number): string | null {
    return this.names()[i] ?? null;
  }
  getItem(name: string): string | null {
    return this.#items.get(name) ?? null;
  }
  setItem(name: string, value: string): void {
    this.#items.set(name, String(value));
  }
  removeItem(name: string): void {
    this.#items.delete(name);
  }
  clear(): void {
    this.#items.clear();
  }
}

/** The web view's storage, refusing to delete one key. */
class RefusingStorage extends SeenStorage {
  constructor(readonly refused: string) {
    super();
  }
  override removeItem(name: string): void {
    if (name === this.refused) throw new Error("the disk is locked");
    super.removeItem(name);
  }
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
    expect(await screen.findByText(/connecting to the computer/i)).toBeTruthy();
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
    expect(await screen.findByText(/connecting to the computer/i)).toBeTruthy();
    expect(screen.queryByLabelText(/pairing link/i)).toBe(null);
  });

  it("a v1 link is refused with an update-the-computer message", async () => {
    const disk: Record<string, unknown> = {};
    const link = new FakeNativeLink();
    const calls = mockPhone(disk, link);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    await pairWith(V1_LINK);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/update hylla on the computer/i);
    expect(alert.textContent).not.toMatch(/desktop/i);
    expect(link.pairs).toEqual([]);
    expect(stored(calls, disk)).not.toContain(KEY);
    expect(screen.getByLabelText(/pairing link/i)).toBeTruthy();
  });

  // One case to a test, so each boot has a whole test's time: cases looped in
  // one test overrun it under load, and the cases left render beside the next
  // test's app.
  it.each<[string, string | object, RegExp]>([
    [
      "no answer to a scan",
      { kind: "approval-timeout", message: "expired" },
      /^The computer did not answer\. Scan again\.$/,
    ],
    [
      "a link that is not one",
      { kind: "bad-link", message: "pairing link has no # fragment" },
      /isn't a Hylla pairing code/,
    ],
    [
      "declined",
      {
        kind: "refused",
        message: "x",
        code: 4009,
        reason: "pairing_declined",
      },
      /^Declined on the computer\.$/,
    ],
    [
      "refused",
      { kind: "refused", message: "x", code: 4000, reason: "rejected" },
      /no longer works/,
    ],
    [
      "unreachable",
      { kind: "unreachable", message: "x" },
      /Can't reach your computer/,
    ],
    // iOS says "No route to host" for a LAN dial its Local Network setting
    // blocks: the line names the fix and this app as Settings lists it.
    [
      "blocked by Local Network",
      {
        kind: "unreachable",
        message: "no desktop address answered: 192.168.1.81:4960: x",
        hint: "local-network",
      },
      /^Can't reach your computer\. On this device, turn on Settings › Privacy & Security › Local Network › Hylla Test\. Then scan again\.$/,
    ],
  ])("says in one line why a pairing did not land (%s), and pins nothing", async (_case, refusal, want) => {
    const link = new FakeNativeLink();
    link.refusePair = refusal as typeof link.refusePair;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await pairWith(LINK);
    expect([
      (await screen.findByRole("alert")).textContent ?? "",
      link.paired,
    ]).toEqual([expect.stringMatching(want), null]);
  });

  it("on an iPad, the Local Network line says iPad and never iPhone", async () => {
    const platform = vi
      .spyOn(Navigator.prototype, "platform", "get")
      .mockReturnValue("iPad");
    try {
      const link = new FakeNativeLink();
      link.refusePair = {
        kind: "unreachable",
        message: "no desktop address answered: 192.168.1.81:4960: x",
        hint: "local-network",
      } as typeof link.refusePair;
      mockPhone({}, link);
      const MobileApp = await freshMobileApp();
      render(<MobileApp />);
      await pairWith(LINK);
      const said = (await screen.findByRole("alert")).textContent ?? "";
      expect(said).toContain(
        "On this iPad, turn on Settings › Privacy & Security › Local Network › Hylla Test.",
      );
      expect(said).not.toMatch(/iPhone/);
    } finally {
      platform.mockRestore();
    }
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
    const more = await screen.findByTestId("pair-more");
    fireEvent.click(within(more).getByText("More"));
    fireEvent.change(screen.getByRole("textbox", { name: /device name/i }), {
      target: { value: "Evan's iPhone" },
    });
    fireEvent.click(screen.getByRole("button", { name: /scan qr code/i }));

    expect(await screen.findByText(/connecting to the computer/i)).toBeTruthy();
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
      await screen.findByText(/connecting to the computer/i);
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

      await screen.findByText(/connecting to the computer/i);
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

    expect(await screen.findByText(/connecting to the computer/i)).toBeTruthy();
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
    await screen.findByText(/connecting to the computer/i);
    const lost = "Typing in desktop 7 was not sent.";
    act(() => notices.sayLinkNotice("pty:7", lost));
    const shownBeforeForget = (await screen.findByText(lost)) !== null;

    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    const afterForget = [notices.linkNotices(), ended];

    // One more line lands late, from the session the forget tore down.
    act(() => notices.sayLinkNotice("pty:7", lost));
    await pairWith(LINK);
    await screen.findByText(/connecting to the computer/i);

    expect([
      shownBeforeForget,
      afterForget,
      notices.linkNotices(),
      ended,
      screen.queryByText(lost),
    ]).toEqual([true, [[], 1], [], 2, null]);
  });

  // The developer's sign-out ruling: text typed and not sent goes with the
  // pairing; what is typed under the next one is kept.
  it("deletes unsent text at Forget computer, and keeps what is typed under the next pairing", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    // After the reset, so they are the modules the fresh app reads.
    const drafts = await import("@/lib/fieldDraft");
    const { DeviceDrafts } = await import("@/lib/deviceDrafts");
    const { MemoryRecoveryStore } = await import(
      "@/lib/fieldDraft.test-support"
    );
    const recovery = new MemoryRecoveryStore();
    recovery.epoch = 1;
    const page = DeviceDrafts.loaded(recovery, 1);
    drafts.installDeviceDrafts(page);
    drafts.writeFieldDraft("board-comment:c1", "Typed under the old pairing.");
    await page.flush();
    const before = [...recovery.records.keys()];

    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);
    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    await page.flush();
    const afterForget = [...recovery.records.keys()];

    await pairWith(LINK);
    await screen.findByText(/connecting to the computer/i);
    drafts.writeFieldDraft("board-comment:c2", "Typed under the new pairing.");
    await page.flush();

    expect([before, afterForget, recovery.body("comment/c2")]).toEqual([
      ["comment/c1"],
      [],
      { text: "Typed under the new pairing." },
    ]);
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
    await screen.findByText(/connecting to the computer/i);
    const lost = "Typing in desktop 7 was not sent.";
    act(() => notices.sayLinkNotice("pty:7", lost));

    forgetComputer();
    await screen.findByText(/didn't work either/i);

    expect([notices.linkNotices(), ended]).toEqual([[lost], 0]);
  });

  // The developer's sign-out ruling: the person is told, before the pairing
  // ends, that what they typed and did not send is deleted.
  it("asks before Forget computer: the tap, Cancel and Escape forget nothing and give focus back", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    const calls = mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);
    const forgets = () => calls.filter((c) => c.cmd === "link_forget").length;
    const dot = screen.getByRole("button", { name: /^connecting$/i });

    fireEvent.click(dot);
    fireEvent.click(screen.getByRole("button", { name: /forget computer/i }));
    const ask = await screen.findByRole("alertdialog");
    const said = {
      title: within(ask).getByRole("heading").textContent,
      body: document.getElementById(ask.getAttribute("aria-describedby") ?? "")
        ?.innerHTML,
      buttons: within(ask)
        .getAllByRole("button")
        .map((b) => b.textContent),
      focused: document.activeElement?.textContent,
      forgets: forgets(),
    };
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    // Radix gives focus back a task after the dialog closes.
    await waitFor(() =>
      expect([
        screen.queryByRole("alertdialog"),
        document.activeElement,
      ]).toEqual([null, dot]),
    );
    const cancelled = {
      forgets: forgets(),
      focus: document.activeElement === dot,
      paired: link.paired !== null,
    };

    fireEvent.click(dot);
    fireEvent.click(screen.getByRole("button", { name: /forget computer/i }));
    fireEvent.keyDown(await screen.findByRole("alertdialog"), {
      key: "Escape",
    });
    await waitFor(() =>
      expect([
        screen.queryByRole("alertdialog"),
        document.activeElement,
      ]).toEqual([null, dot]),
    );
    const escaped = {
      forgets: forgets(),
      focus: document.activeElement === dot,
    };

    expect([said, cancelled, escaped]).toEqual([
      {
        title: "Forget this computer?",
        body: "This device will no longer open this computer's board and terminals.<br>Text you typed here and did not send will be deleted.",
        // Stacked, the action stands above Cancel; Cancel comes first in
        // the page so the column's reverse puts it nearest the thumb.
        buttons: ["Cancel", "Forget computer"],
        focused: "Cancel",
        forgets: 0,
      },
      { forgets: 0, focus: true, paired: true },
      { forgets: 0, focus: true },
    ]);
  });

  it("Forget computer confirmed forgets as the tap did before", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    const calls = mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);
    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    expect([
      calls.filter((c) => c.cmd === "link_forget").length,
      link.paired,
      screen.queryByRole("alertdialog"),
    ]).toEqual([1, null, null]);
  });

  it("on an iPad, the ask names the iPad", async () => {
    const platform = vi
      .spyOn(Navigator.prototype, "platform", "get")
      .mockReturnValue("iPad");
    try {
      const link = new FakeNativeLink();
      link.paired = PINNED;
      mockPhone({}, link);
      const MobileApp = await freshMobileApp();
      render(<MobileApp />);
      await screen.findByText(/connecting to the computer/i);
      fireEvent.click(screen.getByRole("button", { name: /^connecting$/i }));
      fireEvent.click(screen.getByRole("button", { name: /forget computer/i }));
      const ask = await screen.findByRole("alertdialog");
      expect(ask.textContent).toContain(
        "This iPad will no longer open this computer's board and terminals.",
      );
    } finally {
      platform.mockRestore();
    }
  });

  it("asks before Forget link and pair again on a damaged pairing, and Cancel forgets nothing", async () => {
    const link = new FakeNativeLink();
    link.refuseStatus = "stored desktop pin is unreadable; forget the link";
    const calls = mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    const out = await screen.findByRole("button", {
      name: /forget link and pair again/i,
    });
    out.focus();
    fireEvent.click(out);
    const ask = await screen.findByRole("alertdialog");
    const said = {
      title: within(ask).getByRole("heading").textContent,
      body: document.getElementById(ask.getAttribute("aria-describedby") ?? "")
        ?.innerHTML,
      buttons: within(ask)
        .getAllByRole("button")
        .map((b) => b.textContent),
    };
    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect([
        screen.queryByRole("alertdialog"),
        document.activeElement,
      ]).toEqual([null, out]),
    );
    expect([
      said,
      calls.filter((c) => c.cmd === "link_forget").length,
      document.activeElement === out,
    ]).toEqual([
      {
        title: "Forget this computer?",
        body: "The saved link to it is damaged, so this device cannot open its board or terminals.<br>Text you typed here and did not send will be deleted.",
        buttons: ["Cancel", "Forget link and pair again"],
      },
      0,
      true,
    ]);
  });

  // The ruling: nothing of the old computer stays on the device. The marked
  // copies would be offered later, to be sent to that computer's card.
  it("deletes every file from a card and every marked copy at Forget computer", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const { FakePhoneMarkup, answerPhoneMarkup } = await import(
      "@/features/kanban/markup/phoneMarkup.test-support"
    );
    const markups = new FakePhoneMarkup();
    const kept = (id: string, file_name: string) => ({
      id,
      card_id: "hylla.work@main/card/old",
      attachment_id: "hylla.work@main/attachment/old",
      file_name,
      media_type: "image/png",
      folder: "/Users/someone/old-project",
      copies: [],
    });
    markups.leave(kept("11111111-1111-4111-8111-111111111111", "plan.png"), [
      { name: "plan-markup.png", bytes: new Uint8Array([1, 2, 3]) },
    ]);
    // Looked at and not marked, as a kill leaves it.
    markups.leave(kept("22222222-2222-4222-8222-222222222222", "shot.png"), []);
    answerPhoneMarkup(markups);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);
    const before = markups.kept.size;

    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    await waitFor(() => expect(markups.kept.size).toBe(0));
    const { pendingMarkups } = await import(
      "@/features/kanban/markup/phoneMarkup"
    );
    expect([before, await pendingMarkups()]).toEqual([2, []]);
  });

  // Every key of the web view's storage a phone build writes that can hold
  // the computer's board text, its file paths or typed text, seeded as a
  // launch leaves them, with the board never loaded this launch: a sign-out
  // while the computer cannot be reached.
  it("leaves no storage key holding the old computer's text after Forget computer", async () => {
    const MARK = "OLD-COMPUTER-";
    const local = new SeenStorage();
    vi.stubGlobal("localStorage", local);
    const theirs: Record<string, string> = {
      // Board text: the bell's changes waiting for the link.
      "hylla:bell-unsent": JSON.stringify([
        {
          key: "k1",
          change: {
            kind: "add",
            note: { id: "n1", title: `${MARK}a notice title` },
          },
        },
      ]),
      // The old board's card ids, seen and expanded.
      "hylla:board-seen": JSON.stringify([`${MARK}card-1`]),
      "hylla:board-seen-comments-counted": "1",
      [`hylla:sub-card-expanded:${MARK}card-2`]: "true",
      // An older build's typed text and the file paths it named.
      "hylla:field-draft:board-comment:c1": `${MARK}typed`,
      "hylla:editor-draft-notice-closed": JSON.stringify({
        [`/Users/someone/${MARK}notes.md`]: 1,
      }),
    };
    const ours: Record<string, string> = {
      "hylla-ui-theme-shadow": "dark",
      "hylla-ui-theme-id-shadow": "hylla-default",
      "hylla-palette-mru": JSON.stringify({ "settings.open": 1 }),
      "hylla.nerdFontNotice": "dismissed",
    };
    for (const [k, v] of Object.entries({ ...theirs, ...ours })) {
      local.setItem(k, v);
    }
    const disk: Record<string, unknown> = {
      computer_names: { [PINNED.fingerprint]: `${MARK}Mac` },
    };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone(disk, link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);
    const seeded = Object.keys(theirs).filter((k) => local.getItem(k) !== null);

    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    await waitFor(() => expect(disk.computer_names).toBeUndefined());
    const left = local
      .names()
      .filter((k) => `${k}=${local.getItem(k)}`.includes(MARK));

    // What stays is the device's own: its theme, its palette ranking, a
    // notice it put away.
    expect([
      seeded.length,
      left,
      Object.fromEntries(local.names().map((k) => [k, local.getItem(k)])),
    ]).toEqual([Object.keys(theirs).length, [], ours]);
  });

  // The ruling: a phone the computer removed remembers it. A computer with no
  // paired device left may listen nowhere, so after a relaunch the phone says
  // what it was told, at once, rather than "Connecting" for minutes; pairing
  // again, even with the same computer, is a new answer and clears it.
  it("removed, the phone says so at once after a relaunch, dials nothing, and pairing again clears it", async () => {
    const disk: Record<string, unknown> = {};
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    let opens = 0;
    const launch = async (removing: boolean) => {
      cleanup();
      clearMocks();
      opens = 0;
      mockPhoneShell({
        files: { [PHONE_STORE]: disk },
        link,
        answer: (cmd) => {
          if (cmd === "link_open") {
            opens += 1;
            return removing
              ? Promise.reject({
                  kind: "refused",
                  message: 'desktop refused the link: 4011 "device_removed"',
                  code: 4011,
                  reason: "device_removed",
                })
              : new Promise(() => {});
          }
          if (cmd === "plugin:app|name") return "Hylla Test";
          return undefined;
        },
      });
      const App = await freshMobileApp();
      render(<App />);
    };
    const said = () =>
      screen
        .queryAllByRole("alert")
        .map((n) => n.textContent ?? "")
        .join(" ");

    await launch(true);
    await screen.findByRole("button", { name: /^pair again$/i });
    await waitFor(() =>
      expect(apartFromSavedBoards(disk)).toEqual({
        "link.removed_by": PINNED.fingerprint,
      }),
    );

    await launch(false);
    const again = await screen.findByRole("button", { name: /^pair again$/i });
    await new Promise((r) => setTimeout(r, 100));
    const relaunched = {
      removed: said().includes("This computer removed this device"),
      dials: opens,
      connecting: screen.queryByText(/connecting/i),
      elsewhere: screen.queryByRole("button", { name: /different/i }),
    };

    fireEvent.click(again);
    await pairWith(LINK);
    await confirmForget();
    await screen.findByText(/connecting to the computer/i);
    const afterPair = apartFromSavedBoards(structuredClone(disk));

    await launch(false);
    await screen.findByText(/connecting to the computer/i);

    expect([relaunched, afterPair, said().includes("removed")]).toEqual([
      { removed: true, dials: 0, connecting: null, elsewhere: null },
      {},
      false,
    ]);
  });

  // Pair again opens the pair screen with a clearly named way back to the
  // saved board. Nothing is forgotten until a new pairing starts: Back finds
  // the pairing, its removal and its board as they were.
  it("Pair again offers Back to the saved board, forgets nothing until a new pairing starts", async () => {
    const disk: Record<string, unknown> = {
      "link.removed_by": PINNED.fingerprint,
    };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    const calls = mockPhoneShell({
      files: { [PHONE_STORE]: disk },
      link,
      answer: (cmd) => {
        if (cmd === "link_open") return new Promise(() => {});
        if (cmd === "plugin:app|name") return "Hylla Test";
        return undefined;
      },
    });
    const App = await freshMobileApp();
    const board = await import("@/lib/boardReader");
    render(<App />);
    const cmds = () => calls.map((c) => c.cmd);
    const pairAgain = await screen.findByRole("button", {
      name: /^pair again$/i,
    });
    // A board of this computer saved on this device, laid over the store the
    // app opened at launch.
    board.keepBoardCopiesIn({
      load: async () => ({
        copy: {} as never,
        savedAt: "2026-10-12T08:00:00Z",
      }),
      save: async () => {},
    });

    fireEvent.click(pairAgain);
    const back = await screen.findByRole("button", {
      name: /back to saved board/i,
    });
    const onPairScreen = {
      heading:
        screen.queryByRole("heading", { name: /pair with your computer/i }) !==
        null,
      forgot: cmds().includes("link_forget"),
      mark: disk["link.removed_by"],
    };

    fireEvent.click(back);
    await screen.findByRole("button", { name: /^pair again$/i });
    const backHome = {
      removed: screen
        .queryAllByRole("alert")
        .some((n) =>
          n.textContent?.includes("This computer removed this device"),
        ),
      forgot: cmds().includes("link_forget"),
    };

    fireEvent.click(screen.getByRole("button", { name: /^pair again$/i }));
    await screen.findByRole("button", { name: /back to saved board/i });
    await pairWith(LINK);
    await confirmForget();
    await screen.findByText(/connecting to the computer/i);
    const order = cmds().filter(
      (c) => c === "link_forget" || c === "link_pair",
    );

    expect({ onPairScreen, backHome, order }).toEqual({
      onPairScreen: {
        heading: true,
        forgot: false,
        mark: PINNED.fingerprint,
      },
      backHome: { removed: true, forgot: false },
      order: ["link_forget", "link_pair"],
    });
    board.keepBoardCopiesIn(null);
  });

  // The old pairing is dropped before its removal is cleared. A drop that
  // throws leaves that pairing in place, so its mark must stay too: cleared
  // first, the next launch dials a computer that already said no, and the
  // phone says "Connecting" rather than that it was removed. The pairing is
  // whole and readable, so the screen says what did not happen, in plain
  // words, with the cause one tap away, and never calls the link damaged.
  it("a new pairing from Pair again whose drop throws says so plainly, keeps Back, and keeps the phone marked removed", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const disk: Record<string, unknown> = {
      "link.removed_by": PINNED.fingerprint,
    };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    const calls = mockPhoneShell({
      files: { [PHONE_STORE]: disk },
      link,
      answer: (cmd) => {
        if (cmd === "link_open") return new Promise(() => {});
        if (cmd === "plugin:app|name") return "Hylla Test";
        if (cmd === "link_forget") throw new Error("keychain locked");
        return undefined;
      },
    });
    const App = await freshMobileApp();
    const first = render(<App />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^pair again$/i }),
    );
    await screen.findByTestId("pair-back");
    await pairWith(LINK);
    await confirmForget();
    const alert = await screen.findByRole("alert");
    const detail = within(alert).getByTestId("pair-error-detail");
    const folded = {
      line: alert.textContent?.includes(
        "Couldn't let go of the old pairing. Try pairing again.",
      ),
      causeHidden:
        within(alert).getByText("keychain locked").closest("[hidden]") !== null,
    };
    fireEvent.click(within(detail).getByRole("button"));
    const opened =
      within(alert).getByText("keychain locked").closest("[hidden]") === null;
    const afterDrop = {
      damaged: screen.queryByText(/damaged/i),
      stuck: screen.queryByText(/didn't work either/i),
      back: screen.queryByTestId("pair-back") !== null,
      mark: disk["link.removed_by"],
      paired: calls.some((c) => c.cmd === "link_pair"),
      folded,
      opened,
    };

    // The next launch still knows this computer removed the phone.
    first.unmount();
    const Relaunched = await freshMobileApp();
    render(<Relaunched />);
    await screen.findByRole("button", { name: /^pair again$/i });
    const removedSaid = screen
      .queryAllByRole("alert")
      .some((n) =>
        n.textContent?.includes("This computer removed this device"),
      );

    expect({ afterDrop, removedSaid }).toEqual({
      afterDrop: {
        damaged: null,
        stuck: null,
        back: true,
        mark: PINNED.fingerprint,
        paired: false,
        folded: { line: true, causeHidden: true },
        opened: true,
      },
      removedSaid: true,
    });
  });

  // The old pairing is gone but its removal mark would not clear. Nothing is
  // pinned, so the mark is never read: the next launch dials nothing, shows
  // the plain pair screen, and a pairing from it starts clean.
  it("a drop that lands but whose removal mark will not clear relaunches to the plain pair screen, dialling nothing", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const disk: Record<string, unknown> = {
      "link.removed_by": PINNED.fingerprint,
    };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    let opens = 0;
    let markStuck = true;
    const calls = mockPhoneShell({
      files: { [PHONE_STORE]: disk },
      link,
      answer: (cmd, args) => {
        if (cmd === "link_open") {
          opens += 1;
          return new Promise(() => {});
        }
        if (cmd === "plugin:app|name") return "Hylla Test";
        if (
          markStuck &&
          cmd === "plugin:store|delete" &&
          (args as { key?: unknown }).key === "link.removed_by"
        ) {
          throw new Error("store write refused");
        }
        return undefined;
      },
    });
    const App = await freshMobileApp();
    const first = render(<App />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^pair again$/i }),
    );
    await screen.findByTestId("pair-back");
    await pairWith(LINK);
    await confirmForget();
    const alert = (
      await screen.findByText("Couldn't start pairing. Try again.")
    ).closest("[role='alert']");
    const atOnce = {
      line: alert !== null,
      // The drop landed, and the mark it could not delete is said too.
      filesLeft:
        within(await screen.findByTestId("left-files")).queryByText(
          /That it removed this device: store write refused/,
        ) !== null,
      forgot: calls.some((c) => c.cmd === "link_forget"),
      pinned: link.paired,
      paired: calls.some((c) => c.cmd === "link_pair"),
      back: screen.queryByTestId("pair-back") !== null,
      mark: disk["link.removed_by"],
    };

    first.unmount();
    opens = 0;
    const Relaunched = await freshMobileApp();
    render(<Relaunched />);
    await screen.findByRole("heading", { name: /pair with your computer/i });
    await new Promise((r) => setTimeout(r, 100));
    const relaunched = {
      alerts: screen.queryAllByRole("alert").length,
      removed: screen.queryByText(/removed/i),
      connecting: screen.queryByText(/connecting/i),
      back: screen.queryByTestId("pair-back") !== null,
      dials: opens,
    };

    markStuck = false;
    await pairWith(LINK);
    await screen.findByText(/connecting to the computer/i);

    expect({
      atOnce,
      relaunched,
      afterPair: apartFromSavedBoards(disk),
    }).toEqual({
      atOnce: {
        line: true,
        filesLeft: true,
        forgot: true,
        pinned: null,
        paired: false,
        back: false,
        mark: PINNED.fingerprint,
      },
      relaunched: {
        alerts: 0,
        removed: null,
        connecting: null,
        back: false,
        dials: 0,
      },
      afterPair: {},
    });
  });

  // The developer's sign-out ruling: text that could not be deleted is said
  // where he is, the pair screen, even when it is known after that screen
  // shows; no toast, which has no place to draw there.
  it("says on the pair screen what a sign-out could not delete, and keeps it until dismissed", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    const { recovery } = await keptDraft();
    let answer: (p: Purged) => void = () => {};
    recovery.recoveryRemoveUnreadable = () =>
      new Promise<Purged>((r) => {
        answer = r;
      });
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);

    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    const beforeAnswer = screen.queryAllByRole("alert").length;
    await act(async () => answer(PURGE_LEFT));
    const alert = await screen.findByRole("alert");
    const said = {
      title: within(alert).queryByText(NOT_DELETED) !== null,
      why: alert.textContent?.includes("remove: it is locked"),
    };
    // Still there after a while: it waits for him.
    await new Promise((r) => setTimeout(r, 50));
    const stays = screen.queryByText(NOT_DELETED) !== null;
    fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));

    expect({
      beforeAnswer,
      said,
      stays,
      afterDismiss: screen.queryByText(NOT_DELETED),
    }).toEqual({
      beforeAnswer: 0,
      said: { title: true, why: true },
      stays: true,
      afterDismiss: null,
    });
  });

  it("clears what a sign-out could not delete once a new pairing succeeds", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    const { recovery } = await keptDraft();
    recovery.recoveryRemoveUnreadable = async () => PURGE_LEFT;
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);

    forgetComputer();
    const shown = (await screen.findByText(NOT_DELETED)) !== null;
    // The new pairing's own start forgets again, and leaves nothing.
    recovery.recoveryRemoveUnreadable = async () => ({ removed: 0, left: [] });
    await pairWith(LINK);
    await screen.findByText(/connecting to the computer/i);

    expect([shown, screen.queryByText(NOT_DELETED)]).toEqual([true, null]);
  });

  it("keeps saying what stays through a new pairing that still could not delete it, over the paired app", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    const { recovery } = await keptDraft();
    recovery.recoveryRemoveUnreadable = async () => PURGE_LEFT;
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);

    forgetComputer();
    await screen.findByText(NOT_DELETED);
    // The new pairing's own start tries again, and the file still stays.
    await pairWith(LINK);
    await screen.findByText(/connecting to the computer/i);
    await new Promise((r) => setTimeout(r, 50));

    const alert = screen.getByText(NOT_DELETED).closest('[role="alert"]');
    expect(alert).not.toBeNull();
    fireEvent.click(
      within(alert as HTMLElement).getByRole("button", { name: "Dismiss" }),
    );
    expect(screen.queryByText(NOT_DELETED)).toBeNull();
  });

  it("says nothing on the pair screen when a sign-out deleted everything", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    const { recovery } = await keptDraft();
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);

    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    await waitFor(() => expect(recovery.calls).toContain("purge"));
    await new Promise((r) => setTimeout(r, 50));

    expect([recovery.records.size, screen.queryAllByRole("alert")]).toEqual([
      0,
      [],
    ]);
  });

  // The same ruling for the rest a sign-out deletes: each kind that stays is
  // said on the pair screen, with why, and nothing else is.
  it.each([
    {
      what: "the bell's kept changes",
      title: "Hylla could not delete your notification changes",
      why: "the disk is locked",
      refuse: (link: FakeNativeLink) => {
        mockPhone({}, link);
        vi.stubGlobal("localStorage", new RefusingStorage("hylla:bell-unsent"));
      },
    },
    {
      what: "the cards seen",
      title: "Hylla could not forget which cards you opened",
      why: "the disk is locked",
      refuse: (link: FakeNativeLink) => {
        mockPhone({}, link);
        vi.stubGlobal("localStorage", new RefusingStorage("hylla:board-seen"));
      },
    },
    {
      what: "the saved board",
      title: "Hylla could not delete the saved board from that computer",
      why: "the board file is locked",
      refuse: (link: FakeNativeLink) => {
        mockPhoneShell({
          files: { [PHONE_STORE]: {} },
          link,
          answer: (cmd) => {
            if (cmd === "link_open") return new Promise(() => {});
            if (cmd === "plugin:app|name") return "Hylla Test";
            if (cmd === "markup_pending") return [];
            // Only the saved board's file is cleared at a sign-out.
            if (cmd === "plugin:store|clear") {
              throw new Error("the board file is locked");
            }
            return undefined;
          },
        });
      },
    },
  ])("says on the pair screen that $what stays after a sign-out, with why", async ({
    title,
    why,
    refuse,
  }) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const link = new FakeNativeLink();
    link.paired = PINNED;
    refuse(link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await screen.findByText(/connecting to the computer/i);

    forgetComputer();
    await screen.findByLabelText(/pairing link/i);
    const alert = (await screen.findByText(title)).closest('[role="alert"]');
    await new Promise((r) => setTimeout(r, 50));

    expect({
      alert: alert !== null,
      why: alert?.textContent?.includes(why),
      alerts: screen.queryAllByRole("alert").length,
    }).toEqual({ alert: true, why: true, alerts: 1 });
  });

  // The ruling: he is told before he confirms that his unsent text goes. A
  // new pairing from Pair again forgets the old computer, so it asks the same.
  it("a new pairing from Pair again asks first; Cancel deletes nothing and Back still works", async () => {
    const disk: Record<string, unknown> = {
      "link.removed_by": PINNED.fingerprint,
    };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.pairAnswer = PINNED;
    const calls = mockPhoneShell({
      files: { [PHONE_STORE]: disk },
      link,
      answer: (cmd) => {
        if (cmd === "link_open") return new Promise(() => {});
        if (cmd === "plugin:app|name") return "Hylla Test";
        if (cmd === "markup_pending") return [];
        return undefined;
      },
    });
    const App = await freshMobileApp();
    const { recovery } = await keptDraft();
    render(<App />);
    const cmds = () =>
      calls
        .map((c) => c.cmd)
        .filter((c) => c === "link_forget" || c === "link_pair");
    const kept = () => recovery.records.has("comment/c1");

    fireEvent.click(
      await screen.findByRole("button", { name: /^pair again$/i }),
    );
    await screen.findByTestId("pair-back");
    const more = await screen.findByTestId("pair-more");
    fireEvent.click(within(more).getByText("More"));
    fireEvent.change(await screen.findByLabelText(/pairing link/i), {
      target: { value: LINK },
    });
    const pairButton = screen.getByRole("button", { name: /^pair$/i });
    pairButton.focus();
    fireEvent.click(pairButton);
    const ask = await screen.findByRole("alertdialog");
    const asked = {
      title: within(ask).getByRole("heading").textContent,
      drafts: ask.textContent?.includes(
        "Text you typed here and did not send will be deleted.",
      ),
      cmds: cmds(),
      kept: kept(),
    };

    fireEvent.click(within(ask).getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect([
        screen.queryByRole("alertdialog"),
        document.activeElement,
      ]).toEqual([null, pairButton]),
    );
    const cancelled = {
      cmds: cmds(),
      kept: kept(),
      back: screen.queryByTestId("pair-back") !== null,
      // Not spent: the link is still there to pair with.
      link: (screen.getByLabelText(/pairing link/i) as HTMLInputElement).value,
    };
    fireEvent.click(screen.getByTestId("pair-back"));
    await screen.findByRole("button", { name: /^pair again$/i });
    const backHome = { cmds: cmds(), kept: kept() };

    fireEvent.click(screen.getByRole("button", { name: /^pair again$/i }));
    await screen.findByTestId("pair-back");
    await pairWith(LINK);
    await confirmForget();
    await screen.findByText(/connecting to the computer/i);
    await waitFor(() => expect(recovery.calls).toContain("purge"));

    expect({
      asked,
      cancelled,
      backHome,
      confirmed: cmds(),
      kept: kept(),
    }).toEqual({
      asked: {
        title: "Forget this computer?",
        drafts: true,
        cmds: [],
        kept: true,
      },
      cancelled: { cmds: [], kept: true, back: true, link: LINK },
      backHome: { cmds: [], kept: true },
      confirmed: ["link_forget", "link_pair"],
      kept: false,
    });
  });

  it("an invalid replacement link leaves the saved pairing and its draft usable", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    mockPhoneShell({
      link,
      files: { [PHONE_STORE]: { "link.removed_by": PINNED.fingerprint } },
      answer: (cmd) => {
        if (cmd === "link_pair_validate")
          throw { kind: "bad-link", message: "Invalid pairing link" };
        return undefined;
      },
    });
    const App = await freshMobileApp();
    const { recovery } = await keptDraft();
    render(<App />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^pair again$/i }),
    );
    await pairWith("not a pairing link");
    await screen.findByText(/isn't a Hylla pairing code|invalid pairing link/i);
    expect(link.paired).toEqual(PINNED);
    expect(recovery.records.has("comment/c1")).toBe(true);
    fireEvent.click(screen.getByTestId("pair-back"));
    await screen.findByRole("button", { name: /^pair again$/i });
  });

  async function refusedReplacement() {
    const disk: Record<string, unknown> = {
      "link.removed_by": PINNED.fingerprint,
    };
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.refusePair = {
      kind: "refused",
      message: "x",
      code: 4000,
      reason: "rejected",
    } as typeof link.refusePair;
    const calls = mockPhoneShell({
      files: { [PHONE_STORE]: disk },
      link,
      answer: (cmd) => {
        if (cmd === "link_open") return new Promise(() => {});
        if (cmd === "plugin:app|name") return "Hylla Test";
        if (cmd === "markup_pending") return [];
        return undefined;
      },
    });
    const App = await freshMobileApp();
    const { recovery } = await keptDraft();
    render(<App />);
    fireEvent.click(
      await screen.findByRole("button", { name: /^pair again$/i }),
    );
    await screen.findByTestId("pair-back");
    await pairWith(LINK);
    await confirmForget();
    await screen.findByText(/no longer works/);
    return { link, calls, recovery };
  }

  it("a confirmed replacement refused by the desktop reports the refusal after clearing the old text", async () => {
    const { calls, recovery } = await refusedReplacement();
    await waitFor(() => expect(recovery.calls).toContain("purge"));
    expect(calls.some((call) => call.cmd === "link_forget")).toBe(true);
    expect(recovery.records.size).toBe(0);
    expect(screen.queryByText(NOT_DELETED)).toBeNull();
  });

  // Turn back on and fix once atomic identity replacement is built; card 5b81e5c8-5591-4825-a495-3eea5f913ebe.
  it.skip("a refused replacement keeps the old pairing, its draft and the way back", async () => {
    const { link, calls, recovery } = await refusedReplacement();
    expect(link.paired).toEqual(PINNED);
    expect(calls.some((call) => call.cmd === "link_forget")).toBe(false);
    expect(recovery.records.has("comment/c1")).toBe(true);
    fireEvent.click(screen.getByTestId("pair-back"));
    await screen.findByRole("button", { name: /^pair again$/i });
  });

  it("a first pairing, with no computer held, asks nothing", async () => {
    const link = new FakeNativeLink();
    link.pairAnswer = PINNED;
    mockPhone({}, link);
    const MobileApp = await freshMobileApp();
    render(<MobileApp />);
    await pairWith(LINK);
    await screen.findByText(/connecting to the computer/i);
    expect([screen.queryByRole("alertdialog"), link.pairs.length]).toEqual([
      null,
      1,
    ]);
  });

  // The ruling: the lock does not offer to reach a computer that removed this
  // device. It says what happened, and what the unlock is for now.
  it("removed, the lock screen says the computer removed this device and never offers to reach it", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.lock = { locked: true, enabled: true };
    mockPhoneShell({
      files: { [PHONE_STORE]: { "link.removed_by": PINNED.fingerprint } },
      link,
      answer: (cmd) => {
        if (cmd === "plugin:app|name") return "Hylla Test";
        return undefined;
      },
    });
    const App = await freshMobileApp();
    render(<App />);

    await screen.findByRole("heading", { name: /hylla is locked/i });
    // No name kept for it: no second word for the computer either (DL-686
    // item 3), so the line names none.
    expect(document.body.textContent).toContain(
      "This device was removed. Unlock to pair again.",
    );
    expect(document.body.textContent?.toLowerCase()).not.toContain(
      "your computer",
    );
    // A person knows their computer, not its address.
    expect(document.body.textContent).not.toContain(PINNED.host);
    expect(screen.queryByText(/unlock to reach/i)).toBeNull();
  });

  // A person knows their computer, not its address: the lock never shows one.
  // Right after pairing the lock comes before the first link, so no name is
  // known yet, and "your computer" would be a second word for the computer
  // the next screen names (DL-686 item 3, the pairing proof's lock screen).
  it("locked with no name kept, as right after pairing, the lock screen names no computer at all", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.lock = { locked: true, enabled: true };
    mockPhoneShell({
      link,
      answer: (cmd) => {
        if (cmd === "plugin:app|name") return "Hylla Test";
        return undefined;
      },
    });
    const App = await freshMobileApp();
    render(<App />);

    await screen.findByRole("heading", { name: /hylla is locked/i });
    expect(document.body.textContent).toContain("Unlock to reach Hylla.");
    expect(document.body.textContent?.toLowerCase()).not.toContain(
      "your computer",
    );
    expect(document.body.textContent).not.toContain(PINNED.host);
  });

  // DL-686 item 3: a paired computer is named by the name it gave, kept from
  // the first time it said it, on the lock screen too, where no link is up.
  it("locked, the lock screen names a paired computer by its kept name, never your computer", async () => {
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.lock = { locked: true, enabled: true };
    mockPhoneShell({
      files: {
        [PHONE_STORE]: {
          computer_names: { [PINNED.fingerprint]: "Mac-104", other: "Old" },
        },
      },
      link,
      answer: (cmd) => {
        if (cmd === "plugin:app|name") return "Hylla Test";
        return undefined;
      },
    });
    const App = await freshMobileApp();
    render(<App />);

    await screen.findByRole("heading", { name: /hylla is locked/i });
    expect(document.body.textContent).toContain(
      "Unlock to reach Hylla on Mac-104.",
    );
    expect(document.body.textContent?.toLowerCase()).not.toContain(
      "your computer",
    );
  });

  // A kept name is read as the computer's own answer is: blanks around it go,
  // and a name that is only blanks names nothing, never "on " and a gap. A
  // blank or unreadable name kept under another fingerprint never costs this
  // computer its own.
  for (const [names, said] of [
    [
      { [PINNED.fingerprint]: "  Mac-104\t" },
      "Unlock to reach Hylla on Mac-104.",
    ],
    [{ [PINNED.fingerprint]: "   " }, "Unlock to reach Hylla."],
    [
      { blank: "  ", unreadable: 42, [PINNED.fingerprint]: "Mac-104" },
      "Unlock to reach Hylla on Mac-104.",
    ],
  ] as const) {
    it(`locked, kept names ${JSON.stringify(names)} read ${JSON.stringify(said)}`, async () => {
      const link = new FakeNativeLink();
      link.paired = PINNED;
      link.lock = { locked: true, enabled: true };
      mockPhoneShell({
        files: {
          [PHONE_STORE]: { computer_names: names },
        },
        link,
        answer: (cmd) => {
          if (cmd === "plugin:app|name") return "Hylla Test";
          return undefined;
        },
      });
      const App = await freshMobileApp();
      render(<App />);

      await screen.findByRole("heading", { name: /hylla is locked/i });
      expect(screen.getByText(said)).toBeTruthy();
    });
  }

  // The lock screen draws before the app, whose theme follows the device. A
  // switch to light while it shows must reach it: left dark, the status bar
  // turns light and its black clock sits on black.
  it("the lock screen follows a live switch between dark and light", async () => {
    let dark = true;
    // Each listener with the query it asked, and handed the event the
    // webview sends: any module that listens reads `matches` from it.
    type Heard = (e: { matches: boolean; media: string }) => void;
    const heard = new Map<Heard, string>();
    const answer = (query: string) => (query.includes("dark") ? dark : false);
    vi.stubGlobal("matchMedia", (query: string) => ({
      get matches() {
        return answer(query);
      },
      media: query,
      addEventListener: (_: string, fn: Heard) => heard.set(fn, query),
      removeEventListener: (_: string, fn: Heard) => heard.delete(fn),
    }));
    const link = new FakeNativeLink();
    link.paired = PINNED;
    link.lock = { locked: true, enabled: true };
    mockPhone({}, link);
    const App = await freshMobileApp();
    render(<App />);
    await screen.findByRole("heading", { name: /hylla is locked/i });
    const root = document.documentElement;
    const before = root.classList.contains("dark");

    dark = false;
    act(() => {
      for (const [fn, media] of [...heard])
        fn({ matches: answer(media), media });
    });
    expect({
      before,
      light: root.classList.contains("light"),
      dark: root.classList.contains("dark"),
      scheme: root.style.colorScheme,
    }).toEqual({ before: true, light: true, dark: false, scheme: "light" });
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
    expect(shown).toMatch(/your computer is damaged/i);
    expect(shown).not.toMatch(/desktop/i);
    link.refuseStatus = null;
    forgetDamagedLink();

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
    forgetDamagedLink();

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
      /update hylla on the computer/i,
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
      /can't read this device's pairing/i,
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

    expect(await screen.findByText("Checking the lock…")).toHaveProperty(
      "role",
      "status",
    );
  });

  // Proof x11a: about a second after launch the phone showed a blank white
  // screen. Every wait before the app draws says, in words, that Hylla is
  // opening (Rule Zero): from the page itself, before any script has run,
  // and from the app while it reads its pairing.
  it("says Hylla is opening, in words, before the bundle runs and while the pairing is read", async () => {
    const html = readFileSync(
      path.resolve(__dirname, "../../mobile.html"),
      "utf8",
    );
    const page = new DOMParser().parseFromString(html, "text/html");
    const before = page.getElementById("mobile-root");
    mockPhone({});
    hang(["link_status"]);
    const MobileApp = await freshMobileApp();

    render(<MobileApp />);
    const waiting = await screen.findByRole("status");

    expect([
      before?.querySelector('[role="status"]')?.textContent?.trim(),
      waiting.textContent?.trim(),
    ]).toEqual(["Opening Hylla…", "Opening Hylla…"]);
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
    await screen.findByRole("button", {
      name: /forget link and pair again/i,
    });
    forgetDamagedLink();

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
    expect(bundle).toContain("not connected to the computer");
  }, 240_000);
});

let desktop: FakeDesktop;

/**
 * Every command the phone's routing refused, read from where it says so: a
 * refusal rejects its caller, which may swallow it.
 */
let refusals: Mock<(...args: unknown[]) => void>;
const refused = (): string[] =>
  refusals.mock.calls.flatMap(([line]) => {
    const m = /never runs `([^`]+)`/.exec(String(line));
    return m ? [m[1] as string] : [];
  });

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

/**
 * The phone shell under a paired app: its own store holding `disk`, the native
 * link to `desktop`, no Apple push side, and its platform plugins.
 */
function mockPhoneLocal(disk: Record<string, unknown>): void {
  mockPhoneShell({
    files: { [PHONE_STORE]: disk },
    answer: (cmd, args) =>
      cmd === "push_device_token"
        ? Promise.reject({ kind: "unsupported", message: "not an iPhone" })
        : desktop.link.handle(cmd, args),
    platformAnswersNull: true,
    events: true,
  });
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

async function bootPaired(changes: Record<string, unknown> = {}) {
  desktop.link.paired = PINNED;
  mockPhoneLocal({ ...shippedPhoneStore(), ...changes });
  const MobileApp = await freshMobileApp();
  render(<MobileApp />);
  // The tab bar is App's own: nothing in the phone shell draws one. First
  // mount transforms the whole desktop module graph.
  await screen.findByRole("navigation", { name: "Main" }, { timeout: 60_000 });
  // A computer running a terminal: the phone opens on it, and its status
  // bar shows, App's own too.
  if (desktop.sessions.length > 0) {
    await screen.findByRole("contentinfo", undefined, { timeout: 60_000 });
  }
  if (desktop.link.opened.length === 0) {
    throw new Error("the paired boot opened no link");
  }
  return desktop;
}

describe("phone boot", () => {
  beforeEach(() => {
    desktop = new FakeDesktop();
    // A terminal running on the computer, which the phone opens on: the
    // phone starts none of its own (DL-645 item 1).
    desktop.sessions = [{ id: 2, cols: 80, rows: 24, shell_pid: 222 }];
    stubBrowserGaps();
    vi.stubEnv("MODE", "mobile");
    // Spied, not silenced: everything else the app logs still shows.
    refusals = vi.spyOn(console, "error");
  });

  afterEach(async () => {
    // Unmounting App releases listeners asynchronously; they must reach the
    // mocked runtime before the file-level teardown removes it.
    cleanup();
    await new Promise((r) => setTimeout(r, 50));
    refusals.mockRestore();
    vi.unstubAllEnvs();
    // The own properties shadow jsdom's prototype getters; removing them restores those.
    const doc = document as { visibilityState?: unknown; hidden?: unknown };
    delete doc.visibilityState;
    delete doc.hidden;
  });

  it("a paired boot mounts App; its first remote calls include get_launch_dir and never the desktop's reload lifecycle", async () => {
    const socket = await bootPaired();

    expect(socket.link.opened).toEqual(["/rpc"]);
    // The launch reads the desktop's terminals; it starts none of its own.
    await waitFor(() =>
      expect(socket.calls.map((c) => c.cmd)).toContain("remote_sessions"),
    );
    // The computer's name is asked before the app draws (DL-686 item 3).
    const remote = socket.calls.map((c) => c.cmd);
    expect(remote.slice(0, 2)).toEqual(["desktop_name", "get_launch_dir"]);
    for (const cmd of [
      "pty_open",
      "pty_detach_all",
      "pty_reap_unclaimed",
      "pty_reattach",
    ]) {
      expect(remote, cmd).not.toContain(cmd);
      expect(refused(), cmd).not.toContain(cmd);
    }
    expect(screen.queryByText(/insecure: plaintext/i)).toBe(null);
  }, 90_000);

  /**
   * DL-686 item 3: the computer's own name is learned on the first link,
   * before the app draws, and kept by its fingerprint, so the first screen
   * and every later one (the lock screen too) name it.
   */
  it("learns the computer's name before the app draws, and keeps it", async () => {
    desktop.name = "Mac-104";
    const socket = await bootPaired();
    const { knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    expect(knownDesktopName()).toBe("Mac-104");
    expect(socket.calls[0]?.cmd).toBe("desktop_name");
    const { phoneStore } = await import("./phoneStore");
    await waitFor(async () =>
      expect(await phoneStore().get("computer_names")).toEqual({
        [PINNED.fingerprint]: "Mac-104",
      }),
    );
    expect(document.body.textContent?.toLowerCase()).not.toContain(
      "your computer",
    );
  }, 90_000);

  /**
   * The phone has no tab strip, so the app names the terminal on screen at its
   * top, by the computer's name for it (DL-685 item 4) and from the first
   * paint: never a number the computer does not use (proof p01).
   */
  it("names the terminal on screen at the top, by the computer's name, from the first paint", async () => {
    desktop.ptySessions = [
      {
        id: 2,
        shellPid: 222,
        name: null,
        command: "zsh",
        folder: "/Users/me/workspace",
        startedMs: 0,
        outputMs: 0,
        ended: null,
        service: "/data/sessions.sock",
        computer: "mac-1",
      },
    ];
    const shown = new Set<string>();
    const watch = new MutationObserver(() => {
      const title = document.querySelector(
        '[data-testid="phone-terminal-name"]',
      );
      if (title !== null) shown.add(title.textContent ?? "");
    });
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
    });
    // The names come after the title has drawn, as over a real link: answered
    // at once, they would be in before the first paint, and a number drawn
    // in their place could never be seen.
    desktop.holds.add("pty_sessions");
    try {
      await bootPaired();
      const title = await screen.findByTestId(
        "phone-terminal-name",
        {},
        { timeout: 20_000 },
      );
      await waitFor(() => expect(desktop.asked).toContain("pty_sessions"), {
        timeout: 20_000,
      });
      const before = [title.getAttribute("aria-busy"), title.textContent];
      desktop.release("pty_sessions");
      await waitFor(() => expect(title.textContent).toBe("workspace · zsh 2"), {
        timeout: 20_000,
      });
      expect(before).toEqual(["true", "Reading the terminal's name"]);
      expect([...shown].filter((t) => /Terminal \d/.test(t))).toEqual([]);
    } finally {
      watch.disconnect();
    }
  }, 90_000);

  /**
   * DL-686 item 2, proof p18/p19: the terminal on screen closes on the
   * computer while another stays open. The phone lands on that terminal and
   * names it, with one line naming the closed one; a board tab beside the
   * closed tab is no terminal to land on.
   */
  it("lands on another open terminal, named, when the one on screen closes; never on the board beside it", async () => {
    const row = (id: number) => ({
      id,
      shellPid: id * 111,
      name: null,
      command: "zsh",
      folder: "/Users/me/workspace",
      startedMs: 0,
      outputMs: 0,
      ended: null,
      service: "/data/sessions.sock",
      computer: "mac-1",
    });
    desktop.name = "Mac-104";
    desktop.sessions = [
      { id: 2, cols: 80, rows: 24, shell_pid: 222 },
      { id: 3, cols: 80, rows: 24, shell_pid: 333 },
    ];
    desktop.ptySessions = [row(2), row(3)];
    await bootPaired();
    const title = await screen.findByTestId(
      "phone-terminal-name",
      {},
      { timeout: 20_000 },
    );
    // The phone opens on the newest terminal.
    await waitFor(() => expect(title.textContent).toBe("workspace · zsh 3"), {
      timeout: 20_000,
    });
    const bar = screen.getByRole("navigation", { name: "Main" });
    const open = async (name: string) => {
      fireEvent.click(within(bar).getByRole("button", { name: /^Terminals/ }));
      const list = await screen.findByTestId("terminals-list");
      fireEvent.click(
        within(list).getByRole("button", { name: new RegExp(name) }),
      );
      await waitFor(
        () =>
          expect(screen.getByTestId("phone-terminal-name").textContent).toBe(
            name,
          ),
        { timeout: 20_000 },
      );
    };
    // The board is opened beside zsh 3, then zsh 2, then zsh 3 again: the
    // board is the closing tab's nearest neighbour.
    fireEvent.click(within(bar).getByRole("button", { name: /^Board/ }));
    await waitFor(() =>
      expect(screen.queryByTestId("phone-terminal-name")).toBe(null),
    );
    await open("workspace · zsh 2");
    await open("workspace · zsh 3");

    desktop.sessions = desktop.sessions.filter((s) => s.id !== 3);
    desktop.ptySessions = [row(2)];
    desktop.emit("hylla:pty-sessions", { id: 3, closed: true });

    await waitFor(
      () =>
        expect(document.body.textContent).toContain(
          "Closed “workspace · zsh 3”. Now on “workspace · zsh 2”.",
        ),
      { timeout: 20_000 },
    );
    expect(screen.getByTestId("phone-terminal-name").textContent).toBe(
      "workspace · zsh 2",
    );
  }, 90_000);

  /**
   * DL-686 item 2, learned by typing: a keystroke into the terminal on screen
   * that the computer answers as gone closes it there, and the phone lands on
   * the other open terminal, named, never on the board beside the closed tab.
   */
  it("lands on another open terminal when a keystroke finds the one on screen gone", async () => {
    const row = (id: number) => ({
      id,
      shellPid: id * 111,
      name: null,
      command: "zsh",
      folder: "/Users/me/workspace",
      startedMs: 0,
      outputMs: 0,
      ended: null,
      service: "/data/sessions.sock",
      computer: "mac-1",
    });
    desktop.name = "Mac-104";
    // Answers the phone's typing, as a computer that lets it type does.
    desktop.ownShell = 99;
    desktop.sessions = [
      { id: 2, cols: 80, rows: 24, shell_pid: 222 },
      { id: 3, cols: 80, rows: 24, shell_pid: 333 },
    ];
    desktop.ptySessions = [row(2), row(3)];
    await bootPaired();
    const title = await screen.findByTestId(
      "phone-terminal-name",
      {},
      { timeout: 20_000 },
    );
    await waitFor(() => expect(title.textContent).toBe("workspace · zsh 3"), {
      timeout: 20_000,
    });
    const bar = screen.getByRole("navigation", { name: "Main" });
    const open = async (name: string) => {
      fireEvent.click(within(bar).getByRole("button", { name: /^Terminals/ }));
      const list = await screen.findByTestId("terminals-list");
      fireEvent.click(
        within(list).getByRole("button", { name: new RegExp(name) }),
      );
      await waitFor(
        () =>
          expect(screen.getByTestId("phone-terminal-name").textContent).toBe(
            name,
          ),
        { timeout: 20_000 },
      );
    };
    // As above: the board is the closing tab's nearest neighbour.
    fireEvent.click(within(bar).getByRole("button", { name: /^Board/ }));
    await waitFor(() =>
      expect(screen.queryByTestId("phone-terminal-name")).toBe(null),
    );
    await open("workspace · zsh 2");
    await open("workspace · zsh 3");
    const { leafIdForPty, writeToSession } = await import(
      "@/modules/terminal/lib/useTerminalSession"
    );
    const leaf = leafIdForPty(3);
    expect(leaf).not.toBe(null);

    // The computer no longer has it, and nothing lists the close: only the
    // keystroke's answer tells the phone.
    desktop.goneShells.add(3);
    act(() => {
      writeToSession(leaf as number, "x");
    });

    await waitFor(
      () =>
        expect(document.body.textContent).toContain(
          "“workspace · zsh 3” is no longer on Mac-104. Now on “workspace · zsh 2”.",
        ),
      { timeout: 20_000 },
    );
    expect([
      screen.getByTestId("phone-terminal-name").textContent,
      document.body.textContent?.includes("pty-gone"),
    ]).toEqual(["workspace · zsh 2", false]);
  }, 90_000);

  // Before the computer names its terminals, the place is held: a number would
  // be a second name for a terminal the computer calls something else.
  it("holds the title's place, never a number, while the computer has not named the terminal", async () => {
    const socket = await bootPaired();
    const title = await screen.findByTestId(
      "phone-terminal-name",
      {},
      { timeout: 20_000 },
    );
    await waitFor(() => expect(socket.asked).toContain("pty_sessions"), {
      timeout: 20_000,
    });
    expect([
      title.getAttribute("aria-busy"),
      /Terminal \d/.test(title.textContent ?? ""),
    ]).toEqual(["true", false]);
  }, 90_000);

  /**
   * With a name kept, the screen already names the computer, so a newer name
   * is waited for only within the declared time a link check may take: a
   * computer slow to say it never keeps the app from drawing. Past the bound
   * the phone says so in its log and draws by the kept name, and the name,
   * once it comes, is learned and kept as on time.
   */
  it("with a name kept, draws by it past the declared bound, and learns the new one when it comes", async () => {
    desktop.name = "Mac-104";
    desktop.holdName = true;
    const started = Date.now();
    await bootPaired({
      "link.alive_check_ms": 300,
      computer_names: { [PINNED.fingerprint]: "Mac-old" },
    });
    const drewIn = Date.now() - started;
    const { knownDesktopName } = await import(
      "@/modules/terminal/lib/desktopName"
    );
    const before = knownDesktopName();
    const said = refusals.mock.calls.map((c) => c.map(String).join(" "));

    desktop.sayName();

    await waitFor(() => expect(knownDesktopName()).toBe("Mac-104"));
    expect([
      before,
      said.some((s) => s.includes("did not say its name within 300 ms")),
    ]).toEqual(["Mac-old", true]);
    // Drawn on the bound, not on the test's own 60 s wait for the first mount.
    expect(drewIn).toBeLessThan(55_000);
  }, 90_000);

  /**
   * DL-686 item 3, proof p01: the first link after pairing has no name kept.
   * Drawn past the bound, the first screen said "Your computer has control."
   * and later the computer's own name: two words for one computer. With no
   * name kept, the phone says it is connecting until the computer has said
   * its name, however long that takes, and the app's first paint names it.
   */
  it("with no name kept, as after pairing, says it is connecting until the computer says its name, then draws by it", async () => {
    desktop.name = "Mac-104";
    desktop.holdName = true;
    desktop.link.paired = PINNED;
    mockPhoneLocal({ ...shippedPhoneStore(), "link.alive_check_ms": 300 });
    const seen: string[] = [];
    const watch = new MutationObserver(() => {
      seen.push(document.body.textContent ?? "");
    });
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      characterData: true,
    });
    try {
      const MobileApp = await freshMobileApp();
      render(<MobileApp />);
      await waitFor(() => expect(desktop.asked).toContain("desktop_name"), {
        timeout: 60_000,
      });
      // Well past the 300 ms bound a kept name is waited for.
      await new Promise((r) => setTimeout(r, 1_500));
      const waiting = [
        screen.queryByRole("navigation", { name: "Main" }) !== null,
        screen.queryByText(/connecting to the computer/i) !== null,
      ];

      desktop.sayName();
      await screen.findByRole(
        "navigation",
        { name: "Main" },
        { timeout: 60_000 },
      );
      const { knownDesktopName } = await import(
        "@/modules/terminal/lib/desktopName"
      );

      expect(waiting).toEqual([false, true]);
      expect(knownDesktopName()).toBe("Mac-104");
      expect(
        seen.filter((t) => t.toLowerCase().includes("your computer")),
      ).toEqual([]);
    } finally {
      watch.disconnect();
    }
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
    // The terminal mounted: the computer's, which the phone mirrors.
    await waitFor(() =>
      expect(socket.calls.map((c) => c.cmd)).toContain("remote_pty_attach"),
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
      expect(socket.calls.map((c) => c.cmd)).toContain("remote_pty_attach"),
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
    expect(refused().filter(forbidden)).toEqual([]);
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
    // The shipped number of retries, on waits made small: the shipped waits
    // add up to minutes, and their sum is `reconnect.test.ts`'s to hold.
    const socket = await bootPaired({
      "link.retry_first_ms": 5,
      "link.retry_max_ms": 5,
    });
    socket.link.unreachable = true;
    act(() => socket.link.end({ kind: "error", message: "desktop went away" }));

    // The shipped bounds run to their end before the phone asks for a tap.
    const again = await screen.findByRole(
      "button",
      { name: /try again/i },
      { timeout: 60_000 },
    );
    // Read on the band that owns the button: the App's own controls say the
    // same words for why they are held back while the desktop is away.
    expect(again.closest('[role="alert"]')?.textContent).toMatch(
      /can't reach the computer/i,
    );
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
    // Each row says where it runs; no heading splits the list by device.
    expect(list.textContent).not.toMatch(/this phone/i);
    expect(
      within(list)
        .getAllByRole("heading")
        .map((h) => h.textContent),
    ).toEqual(["Terminals"]);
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
  function attached(socket: FakeDesktop): unknown[] {
    return socket.calls
      .filter((c) => c.cmd === "remote_pty_attach")
      .map((c) => (c as { args: { id?: unknown } }).args.id);
  }

  // The boot itself, not the helper: nothing else calls `syncDesktopTabs`,
  // so short-circuiting it is invisible to every other spec.
  it("opens on the desktop's newest terminal rather than a shell of its own", async () => {
    desktop = new FakeDesktop();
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
    desktop = new FakeDesktop();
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
    desktop = new FakeDesktop();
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
          "“Terminal 5” is no longer on your computer.",
        ),
      { timeout: 20_000 },
    );
    const lists = socket.calls.filter((c) => c.cmd === "remote_sessions");
    expect(lists.length).toBeGreaterThanOrEqual(2);
  }, 90_000);

  // DL-660, DL-661 (proof 4 H7): the terminal service restarted and nobody
  // closed anything. The desktop keeps its tab, shell ended, and lists it.
  // The phone stays on that same tab, says what the desktop's tab says, and
  // lists it by the desktop's name: no "Closed", no board, no empty list.
  it("stays on a tab the desktop keeps ended, says so, and lists it by the desktop's name", async () => {
    desktop = new FakeDesktop();
    desktop.sessions = [{ id: 5, cols: 80, rows: 24, shell_pid: 200 }];
    const socket = await bootPaired();
    await waitFor(() => expect(attached(socket)).toEqual([5]), {
      timeout: 20_000,
    });

    desktop.sessions = [
      {
        id: 5,
        cols: 0,
        rows: 0,
        shell_pid: 0,
        kept: { name: "workspace", why: "stopped" },
      } as (typeof desktop.sessions)[number],
    ];
    act(() =>
      socket.link.end({ kind: "error", message: "terminal service restarted" }),
    );

    await waitFor(
      () =>
        expect(document.body.textContent).toContain(
          "This terminal's shell ended when the terminal service stopped.",
        ),
      { timeout: 20_000 },
    );
    const said = document.body.textContent ?? "";
    const bar = await screen.findByRole("navigation", { name: "Main" });
    fireEvent.click(within(bar).getByRole("button", { name: /^Terminals/ }));
    const drawer = await screen.findByRole("dialog", { name: "Sidebar" });
    const rows = await within(drawer).findAllByRole("listitem");
    expect({
      closed: said.includes("Closed"),
      gone: said.includes("no longer on your computer"),
      rows: rows.map((r) => r.textContent ?? ""),
    }).toEqual({
      closed: false,
      gone: false,
      rows: [expect.stringMatching(/^workspace.*On screen.*Shell ended$/)],
    });
  }, 90_000);

  // DL-645 item 1, DL-653 item 1: the phone never owns a terminal. Launch
  // starts none; New starts one on the computer, which the phone's tab then
  // mirrors as it mirrors every desktop terminal: one terminal, one row,
  // through the desktop restarting under it.
  it("starts a terminal on the computer when asked, mirrors it, and lists it once", async () => {
    desktop = new FakeDesktop();
    desktop.ownShell = 77;
    const socket = await bootPaired();
    await waitFor(
      () => expect(socket.calls.map((c) => c.cmd)).toContain("remote_sessions"),
      { timeout: 20_000 },
    );
    expect(socket.calls.map((c) => c.cmd)).not.toContain("pty_open");

    const bar = await screen.findByRole("navigation", { name: "Main" });
    fireEvent.click(within(bar).getByRole("button", { name: /^Terminals/ }));
    const drawer = await screen.findByRole("dialog", { name: "Sidebar" });
    fireEvent.click(
      within(drawer).getByRole("button", { name: "New terminal" }),
    );
    await waitFor(() => expect(attached(socket)).toEqual([77]), {
      timeout: 20_000,
    });
    const opened = socket.calls.filter((c) => c.cmd === "pty_open");
    expect(opened).toHaveLength(1);

    // The desktop restarts; the terminal runs on in its daemon.
    act(() => socket.link.end({ kind: "error", message: "desktop restarted" }));
    await waitFor(() => expect(attached(socket)).toEqual([77, 77]), {
      timeout: 30_000,
    });
    fireEvent.click(within(bar).getByRole("button", { name: /^Terminals/ }));
    const again = await screen.findByRole("dialog", { name: "Sidebar" });
    const rows = await within(again).findAllByRole("listitem");
    expect({
      rows: rows.length,
      opens: socket.calls.filter((c) => c.cmd === "pty_open").length,
      closed: document.body.textContent?.includes(
        "is no longer on your computer",
      ),
    }).toEqual({ rows: 1, opens: 1, closed: false });
  }, 120_000);
});
