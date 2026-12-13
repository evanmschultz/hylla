// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { usePhoneLaunchMirror } from "@/app/hooks/useTerminalTargets";
import { useKanbanBoard } from "@/features/kanban/useKanbanBoard";
import {
  answerBoardRead,
  NOT_A_BOARD_READ,
} from "@/lib/boardSync.test-support";
import {
  createHyllaClient,
  type KanbanBoard,
  type KanbanFreeCard,
} from "@/lib/hylla";
import { desktopSocket } from "@/lib/remote/desktopSocket.test-support";
import { FakeDesktop } from "@/lib/remote/fakeDesktop.test-support";
import { CLOSE } from "@/lib/remote/frames";
import {
  clearLinkInfos,
  clearLinkNotices,
  linkBandShown,
  linkInfos,
  linkNotices,
  linkPanel,
  linkStatus,
  onLinkStatus,
  requestRedial,
  sayLinkInfo,
  sayLinkNotice,
  setLinkStatus,
} from "@/lib/remote/linkStatus";
import { openNativeLink } from "@/lib/remote/nativeLink";
import {
  BAD_LINK_ID,
  LINK_ID_HEADER,
  LOCKED,
  NOT_OPEN,
  watchLinkIdHeaders,
} from "@/lib/remote/nativeLinkFake.test-support";
import { PhoneLinkSection } from "@/lib/remote/PhoneLinkSection";
import { encodeDesktopFrame } from "@/lib/remote/rpcFrames";
import { SESSIONS_UNREADABLE } from "@/modules/sidebar/lib/desktopSession";
import { markLeafScreen } from "@/modules/terminal/lib/leafScreen";
import {
  LinkLiveCover,
  NOT_LIVE_AFTER_MS,
} from "@/modules/terminal/MirrorNotLive";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { useEffect, useLayoutEffect, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as desktopLink from "./desktopLink";
import { Channel, invoke as phoneInvoke } from "./ipc/core";
import { PhoneDesktop, resetPushDismissal } from "./PhoneDesktop";
import {
  mockPhoneShell,
  PHONE_STORE,
  type ShellCall,
} from "./phoneShell.test-support";
import { ALIVE_KEY, PATH_KEY, RETRY_KEYS, type RetryPolicy } from "./reconnect";

const PINNED = { host: "127.0.0.1:4953", fingerprint: "ab12-cd34" };

/** `link_open` as the native side reports the desktop's uniform pre-admission no. */
const REFUSED = {
  kind: "refused",
  message: 'desktop refused the link: 4000 "rejected"',
  code: CLOSE.REJECTED,
  reason: "rejected",
};

/**
 * `link_open` as the native side reports a paused desktop: it held the proven
 * dial, then said it is still paused (`park` in
 * `src-tauri/src/modules/remote/server.rs`).
 */
const PAUSED = {
  kind: "refused",
  message: 'desktop refused the link: 4006 "desktop_paused"',
  code: CLOSE.PAUSED,
  reason: "desktop_paused",
};

/**
 * `link_open` as the native side reports a desktop that unpaired this phone:
 * the phone proved its key, and was told so.
 */
const REMOVED = {
  kind: "refused",
  message: 'desktop refused the link: 4011 "device_removed"',
  code: CLOSE.REMOVED,
  reason: "device_removed",
};

/** Small, so a whole backoff runs in real time inside one spec. */
const POLICY: RetryPolicy = { firstMs: 20, maxMs: 40, attempts: 3 };
const ALIVE_MS = 150;
const PATH_MS = 25;

/** The phone's own store holding every part of the link declaration. */
const WHOLE_STORE: Record<string, unknown> = {
  [RETRY_KEYS.firstMs]: POLICY.firstMs,
  [RETRY_KEYS.maxMs]: POLICY.maxMs,
  [RETRY_KEYS.attempts]: POLICY.attempts,
  [ALIVE_KEY]: ALIVE_MS,
  [PATH_KEY]: PATH_MS,
};

/** `WHOLE_STORE` with `changes` laid over it; a key set to undefined is not held. */
function stored(
  changes: Record<string, unknown> = {},
): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries({ ...WHOLE_STORE, ...changes }).filter(
      ([, v]) => v !== undefined,
    ),
  );
}

/** No alive-check bound held, and no retry count held. */
const NO_ALIVE = { [ALIVE_KEY]: undefined };
const NO_RETRY = { [RETRY_KEYS.attempts]: undefined };

/** The store the phone reads its declaration from in this spec. */
const phoneFile: Record<string, unknown> = {};
/** Every read of the phone's store fails, as an unreadable store does. */
let storeDown = false;
const STORE_DOWN =
  "this device's settings could not be read: store unavailable";

/** A dotted identifier (`link.retry_attempts`) or a code quote: a key, not words. */
const RAW_KEY = /[A-Za-z0-9_]\.[A-Za-z_]|`/;

/** Every run of text on every band, one at a time so two lines never join into a false dot. */
function bandTexts(): string[] {
  return screen.queryAllByRole("alert").flatMap((band) => {
    const walker = document.createTreeWalker(band, NodeFilter.SHOW_TEXT);
    const out: string[] = [];
    for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
      out.push(n.textContent ?? "");
    }
    return out;
  });
}

let desktop: FakeDesktop;

/**
 * Stands in for the mounted App so these specs count only the link's own
 * frames; the real App through this screen is `MobileApp.test.tsx`'s "phone
 * boot". The one part of it these specs read is the link's own section,
 * which its sidebar draws and which is where the link is shown while it is
 * up.
 */
function Stub() {
  return (
    <div data-testid="desktop-app">
      <PhoneLinkSection />
    </div>
  );
}

/** The phone's store holds `values` (default: both halves declared). */
function declare(values: Record<string, unknown> = stored()): void {
  for (const k of Object.keys(phoneFile)) delete phoneFile[k];
  Object.assign(phoneFile, values);
}

const phone = (locked: boolean) => (
  <PhoneDesktop desktop={PINNED} locked={locked} loadApp={async () => Stub} />
);

/** Mounts the screen over a store holding `values`. */
function boot(values: Record<string, unknown> = stored()) {
  declare(values);
  return render(phone(false));
}

/**
 * Where the link is shown now, first on the screen: the row over the app
 * while the link is not up, the band once it has stopped, and while it is
 * up, nothing over the screen and only the sidebar's section.
 */
const place = (): HTMLElement => {
  const at = document.querySelector<HTMLElement>("[data-link-place]");
  if (at === null) throw new Error("the link is shown nowhere");
  return at;
};
const dot = () => place().textContent ?? "";
const dotTone = () =>
  within(place()).getByTestId("link-dot").getAttribute("data-tone");
const button = (name: RegExp) => screen.queryByRole("button", { name });

/**
 * The link has stopped and the phone is not dialling: said once, by the
 * band, whose dot is at rest. No row over it says it a second time.
 */
function expectStopped(): void {
  expect(place().closest("[data-link-band]")).not.toBeNull();
  expect(dotTone()).toBe("off");
  expect(document.querySelector("[data-link-row]")).toBeNull();
}
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Every band on screen at once: a second one must not contradict the first. */
const bands = () =>
  screen
    .queryAllByRole("alert")
    .map((n) => n.textContent ?? "")
    .join(" ");

/** Reads the one size that keeps 44 pt on the glass at every page zoom. */
const touchSized = (el: Element) =>
  (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => /^(?:min-)?(?:h|size)-\(--touch-target\)$/.test(c));

/** The status detail, as a tap on the dot opens it. */
function detail(): string {
  if (screen.queryByRole("dialog") === null) {
    fireEvent.click(within(place()).getAllByRole("button")[0]);
  }
  return screen.getByRole("dialog").textContent ?? "";
}

/**
 * How long a handshake takes to settle, as a native dial over a radio does.
 * Raised so the blips a flapping network fires land while a dial is still in
 * flight, which an instant fake can never reproduce. Set through the one
 * installed handler: re-installing `mockIPC` mints fresh Tauri internals and
 * loses the channel a live link is already reading.
 */
let dialMs = 0;

/**
 * While set, every dial waits on it before the desktop answers. A spec that
 * reads the screen DURING a dial holds it: a clock-bounded dial can end first
 * on a loaded machine, and the spec then reads the screen after the dial.
 */
let dialHold: Promise<void> | null = null;

/** Holds every dial from now on; the returned call lets them all answer. */
function holdDials(): () => void {
  let release: () => void = () => {};
  dialHold = new Promise<void>((r) => {
    release = r;
  });
  return () => {
    dialHold = null;
    release();
  };
}

/**
 * What the phone shell answers for its Apple push token. By default a shell
 * with no native push side, which the phone stays quiet about.
 */
let pushToken: () => Promise<unknown> = () =>
  Promise.reject({ kind: "unsupported", message: "not an iPhone" });

/**
 * Every command the phone sent its shell, as it was sent: a dial shows here
 * the moment it starts, before `dialMs` or a hold lets the desktop count it.
 */
let shellCalls: ShellCall[] = [];
const dialsAsked = () => shellCalls.filter((c) => c.cmd === "link_open").length;

function setVisibility(state: DocumentVisibilityState): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

async function live(): Promise<void> {
  await waitFor(() => expect(dot()).toContain("Connected"));
}

/** Open, with no bound to check it inside: the dot owes that, not "Connected". */
async function unverified(): Promise<void> {
  await waitFor(() => expect(dot()).toContain("Unverified"));
}

/** The dot's own panel, where Pause and Resume live. */
function tapDot(): void {
  fireEvent.click(within(place()).getAllByRole("button")[0]);
}

beforeEach(() => {
  // Module scope outlives a spec: one that ended lost would hand the next a
  // "lost" it never said, and a spec reading it would pass on that alone.
  setLinkStatus("connecting");
  resetPushDismissal();
  desktop = new FakeDesktop();
  dialMs = 0;
  dialHold = null;
  storeDown = false;
  declare();
  pushToken = () =>
    Promise.reject({ kind: "unsupported", message: "not an iPhone" });
  shellCalls = mockPhoneShell({
    files: { [PHONE_STORE]: phoneFile },
    delayMs: (cmd) => (cmd === "link_open" ? dialMs : 0),
    answer: (cmd, args) => {
      if (cmd === "push_device_token") return pushToken();
      if (cmd === "link_open" && dialHold !== null) {
        return dialHold.then(() => desktop.link.handle(cmd, args));
      }
      if (storeDown && cmd === "plugin:store|get") {
        throw new Error("store unavailable");
      }
      // Read per call: a spec may swap the desktop under the installed shell.
      return desktop.link.handle(cmd, args);
    },
  });
  watchLinkIdHeaders();
});

afterEach(async () => {
  cleanup();
  clearLinkNotices();
  clearLinkInfos();
  await sleep(20);
  clearMocks();
  delete (document as { visibilityState?: unknown }).visibilityState;
});

describe("Apple push registration", () => {
  it("every link the phone opens carries this phone's token to the desktop, as the shell gave it", async () => {
    const registration = {
      token: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
      environment: "production",
      topic: "io.hylla.mobile",
    };
    pushToken = async () => registration;
    boot();
    await live();
    await waitFor(() =>
      expect(desktop.args).toContainEqual([
        "phone_push_register",
        registration,
      ]),
    );

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();

    await waitFor(() =>
      expect(
        desktop.args.filter(([cmd]) => cmd === "phone_push_register"),
      ).toEqual([
        ["phone_push_register", registration],
        ["phone_push_register", registration],
      ]),
    );
  });

  it("a registration that fails says so in plain words, keeps the link up, and can be dismissed", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    pushToken = () =>
      Promise.reject({
        kind: "refused",
        message: "the app's delegate could not be reached",
      });
    boot();
    await live();

    const band = await screen.findByRole("alert");
    expect(band.getAttribute("data-tone")).toBe("error");
    expect(band.textContent).toContain("Notifications are off");
    expect(band.textContent).toContain(
      "Why: the app's delegate could not be reached",
    );
    expect(dot()).toContain("Connected");
    expect(desktop.asked).not.toContain("phone_push_register");

    fireEvent.click(within(band).getByRole("button", { name: /dismiss/i }));
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a registration that works on the next link takes the notice down", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    pushToken = () => Promise.reject({ kind: "refused", message: "not yet" });
    boot();
    await live();
    await screen.findByRole("alert");

    pushToken = async () => ({
      token: "aa",
      environment: "sandbox",
      topic: "io.hylla.mobile",
    });
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();
    await waitFor(() => expect(screen.queryByRole("alert")).toBe(null));
  });

  it("the person's own no is a quiet hint where to turn alerts on, never an error", async () => {
    pushToken = () => Promise.reject({ kind: "denied", message: "no" });
    boot();
    await live();

    const hint = await screen.findByRole("status", { name: "Notifications" });
    expect(hint.textContent).toContain("Notifications are off");
    expect(hint.textContent).toContain("Settings > Notifications > Hylla");
    expect(hint.getAttribute("data-tone")).not.toBe("error");
    expect(screen.queryByRole("alert")).toBe(null);
    expect(touchSized(within(hint).getByRole("button"))).toBe(true);
  });

  // Every link registers again, and pairing again mounts a new screen: a
  // notice the person put away stays away through both. A different notice
  // is new news, and shows.
  it("a dismissed notice stays away through a relink and a new screen, and a new one still shows", async () => {
    pushToken = () => Promise.reject({ kind: "denied", message: "no" });
    const first = boot();
    await live();
    const hint = await screen.findByRole("status", { name: "Notifications" });
    fireEvent.click(within(hint).getByRole("button", { name: /dismiss/i }));

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();
    await sleep(20);
    const afterRelink = screen.queryByRole("status", { name: "Notifications" });

    first.unmount();
    render(phone(false));
    await live();
    await sleep(20);
    const afterRepair = screen.queryByRole("status", { name: "Notifications" });

    vi.spyOn(console, "error").mockImplementation(() => {});
    pushToken = () => Promise.reject({ kind: "refused", message: "new news" });
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    const failed = await screen.findByRole("alert", { name: "Notifications" });
    expect({
      afterRelink,
      afterRepair,
      failed: failed.textContent?.includes("Why: new news"),
    }).toEqual({ afterRelink: null, afterRepair: null, failed: true });
  });

  // A person who said no to alerts and put the hint away has answered it: a
  // hint back on every launch nags about a choice already made.
  it("a dismissed notice stays away after the app is launched again", async () => {
    pushToken = () => Promise.reject({ kind: "denied", message: "no" });
    const first = boot();
    await live();
    const hint = await screen.findByRole("status", { name: "Notifications" });
    fireEvent.click(within(hint).getByRole("button", { name: /dismiss/i }));
    await waitFor(() => expect(Object.values(phoneFile)).toContain("denied"));

    first.unmount();
    resetPushDismissal();
    render(phone(false));
    await live();
    await sleep(20);
    expect(screen.queryByRole("status", { name: "Notifications" })).toBe(null);
  });

  it("a shell with no push side sends the desktop nothing and leaves the link up", async () => {
    boot();
    await live();
    await sleep(20);
    expect(desktop.asked).not.toContain("phone_push_register");
    expect(screen.queryByRole("alert")).toBe(null);
  });
});

describe("link settlement belongs to its current attempt", () => {
  it("a loader resolving after its acquired link closes keeps the panel disconnected and skips route refresh", async () => {
    declare(stored(NO_RETRY));
    let resolveApp!: (app: typeof Stub) => void;
    const pending = new Promise<typeof Stub>((resolve) => {
      resolveApp = resolve;
    });
    const loadApp = vi.fn(() => pending);
    const refresh = vi.spyOn(desktopLink, "refreshRoutes");
    try {
      render(<PhoneDesktop desktop={PINNED} loadApp={loadApp} />);
      await waitFor(() => expect(loadApp).toHaveBeenCalledTimes(1));
      expect(desktop.link.live).toBe(true);
      act(() =>
        desktop.link.end({ kind: "error", message: "lost during load" }),
      );
      await waitFor(() => expect(linkPanel()?.label).toBe("Disconnected"));
      expect(refresh).not.toHaveBeenCalled();

      await act(async () => resolveApp(Stub));

      expect(linkStatus()).toBe("lost");
      expect(linkPanel()).toMatchObject({ label: "Disconnected", tone: "off" });
      expect(refresh).not.toHaveBeenCalled();
      expect(desktop.linkCalls.map((call) => call.cmd)).not.toContain(
        "rpc_routes",
      );
      expect(dialsAsked()).toBe(1);
    } finally {
      refresh.mockRestore();
    }
  });

  it("an obsolete acquired loader rejection cannot mark the replacement link lost", async () => {
    let rejectApp!: (reason: Error) => void;
    const pending = new Promise<typeof Stub>((_, reject) => {
      rejectApp = reject;
    });
    const loadApp = vi
      .fn(async () => Stub)
      .mockImplementationOnce(() => pending);
    const view = render(<PhoneDesktop desktop={PINNED} loadApp={loadApp} />);
    await waitFor(() => expect(loadApp).toHaveBeenCalledTimes(1));
    expect(desktop.link.live).toBe(true);

    view.rerender(
      <PhoneDesktop
        desktop={{ ...PINNED, host: "127.0.0.1:4954" }}
        loadApp={loadApp}
      />,
    );
    await live();
    expect(loadApp).toHaveBeenCalledTimes(2);
    expect(linkStatus()).toBe("live");
    const seen: string[] = [];
    const off = onLinkStatus((status) => seen.push(status));
    try {
      await act(async () => rejectApp(new Error("obsolete loader")));
      expect(linkStatus()).toBe("live");
      expect(seen).toEqual([]);
      expect(linkPanel()?.tone).toBe("live");
    } finally {
      off();
    }
  });

  it("an obsolete unacquired dial rejection cannot mark the replacement link lost", async () => {
    // A socket held before admission keeps dialled null without blocking the
    // native command queue that the replacement needs to establish its link.
    const old = desktopSocket();
    const openLink = vi
      .fn(openNativeLink)
      .mockImplementationOnce(() => old.socket);
    const dialOptions = { openLink };
    const loadApp = vi.fn(async () => Stub);
    const view = render(
      <PhoneDesktop
        desktop={PINNED}
        dialOptions={dialOptions}
        loadApp={loadApp}
      />,
    );
    expect(openLink).toHaveBeenCalledTimes(1);
    expect(loadApp).not.toHaveBeenCalled();
    view.rerender(
      <PhoneDesktop
        desktop={{ ...PINNED, host: "127.0.0.1:4954" }}
        dialOptions={dialOptions}
        loadApp={loadApp}
      />,
    );
    await live();
    expect(openLink).toHaveBeenCalledTimes(2);
    expect(linkStatus()).toBe("live");
    const seen: string[] = [];
    const off = onLinkStatus((status) => seen.push(status));
    try {
      await act(async () =>
        old.fire("close", { code: 1006, reason: "obsolete dial" }),
      );
      expect(linkStatus()).toBe("live");
      expect(seen).toEqual([]);
      expect(linkPanel()?.tone).toBe("live");
      expect(loadApp).toHaveBeenCalledTimes(1);
    } finally {
      off();
    }
  });

  it("online and visibility hints cannot advance the paused computer backoff deadline", async () => {
    vi.useFakeTimers();
    let view: ReturnType<typeof render> | undefined;
    let release: (() => void) | undefined;
    try {
      declare();
      view = render(phone(false));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(linkPanel()?.tone).toBe("live");
      expect(dialsAsked()).toBe(1);
      const dialStart = Date.now();
      act(() =>
        desktop.link.end({
          kind: "close",
          code: CLOSE.PAUSED,
          reason: "desktop_paused",
        }),
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(linkPanel()?.label).toContain("Paused");
      release = holdDials();
      act(() => {
        window.dispatchEvent(new Event("online"));
        setVisibility("hidden");
        setVisibility("visible");
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(dialsAsked()).toBe(1);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(POLICY.firstMs - 1);
      });
      expect(Date.now() - dialStart).toBe(POLICY.firstMs - 1);
      expect(dialsAsked()).toBe(1);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1);
      });
      expect(dialsAsked()).toBe(2);
      await act(async () => {
        release?.();
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(linkPanel()?.tone).toBe("live");
    } finally {
      view?.unmount();
      await act(async () => {
        release?.();
        await vi.advanceTimersByTimeAsync(0);
      });
      vi.useRealTimers();
    }
  });

  it("a mounted paused app retains the top link row above its sidebar", async () => {
    boot();
    await live();
    const app = screen.getByTestId("desktop-app");
    expect(document.querySelector("[data-link-row]")).toBeNull();
    tapDot();
    fireEvent.click(screen.getByRole("button", { name: /^pause$/i }));
    await waitFor(() => expect(linkPanel()?.label).toBe("Paused"));
    expect(screen.queryByRole("dialog")).toBeNull();

    const row = document.querySelector<HTMLElement>("[data-link-row]");
    expect(row).not.toBeNull();
    expect(row?.textContent).toContain("Paused");
    expect(row?.getAttribute("data-link-tone")).toBe("off");
    expect(row?.closest('[data-testid="desktop-app"]')).toBeNull();
    expect(screen.getByTestId("desktop-app")).toBe(app);
    expect(
      screen
        .getByTestId("phone-drawer-link")
        .closest('[data-testid="desktop-app"]'),
    ).toBe(app);
    expect(
      (row as HTMLElement).compareDocumentPosition(app) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).not.toBe(0);
  });
});

describe("the phone reconnects by itself", () => {
  it("a link dropped with the app in front comes back with no tap, and the drop is seen as lost then live", async () => {
    boot();
    await live();
    const seen: string[] = [];
    const off = onLinkStatus((s) => seen.push(s));

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );

    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();
    off();
    // Lost then live again is what reattaches every mirrored session.
    expect(seen).toEqual(["lost", "live"]);
    expect(linkStatus()).toBe("live");
    expect(button(/try again/i)).toBe(null);
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a desktop that stays away is redialled only the declared number of times, then says so", async () => {
    boot();
    await live();
    desktop.link.unreachable = true;

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );

    // The first dial, then one per declared attempt, then nothing more.
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1 + POLICY.attempts);

    desktop.link.unreachable = false;
    const again = button(/try again/i);
    expect(again).not.toBe(null);
    fireEvent.click(again as HTMLElement);
    await live();
    expect(screen.queryByRole("alert")).toBe(null);
  });

  /**
   * The shipped count, on waits made small so it runs in real time. Ten
   * redials is a count a desktop restart outlasted on a real phone: past it,
   * the desktop came back and the phone sat on "Can't reach the computer".
   */
  it("a desktop away for longer than ten redials is relinked with no tap when it comes back", async () => {
    const shippedAttempts = JSON.parse(
      readFileSync(
        path.resolve(
          __dirname,
          "../../../mobile/src-tauri/defaults/phone-link.json",
        ),
        "utf8",
      ),
    )[RETRY_KEYS.attempts];
    boot(
      stored({
        [RETRY_KEYS.firstMs]: 2,
        [RETRY_KEYS.maxMs]: 2,
        [RETRY_KEYS.attempts]: shippedAttempts,
      }),
    );
    await live();
    desktop.link.unreachable = true;

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );

    // The first dial, then eleven redials: one past the count it outlasted.
    await waitFor(() => expect(desktop.dials).toBeGreaterThanOrEqual(12), {
      timeout: 3_000,
    });
    desktop.link.unreachable = false;

    await live();
    expect(button(/try again/i)).toBe(null);
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a remembered desktop iOS blocks on the LAN says which setting to turn on", async () => {
    const platform = vi
      .spyOn(Navigator.prototype, "platform", "get")
      .mockReturnValue("iPad");
    try {
      boot();
      await live();
      desktop.link.unreachable = true;
      desktop.link.unreachableHint = "local-network";

      act(() =>
        desktop.link.end({ kind: "error", message: "desktop went away" }),
      );

      await waitFor(() =>
        expect(screen.getByRole("alert").textContent).toContain(
          "On this iPad, turn on Settings › Privacy & Security › Local Network › Hylla.",
        ),
      );
      const said = screen.getByRole("alert").textContent ?? "";
      expect(said).toContain("Can't reach the computer");
      expect(said).not.toMatch(/iPhone/);
    } finally {
      platform.mockRestore();
    }
  });

  it("while redialling within the bounds there is no button to press", async () => {
    boot(stored({ [RETRY_KEYS.firstMs]: 400, [RETRY_KEYS.maxMs]: 400 }));
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));

    await waitFor(() => expect(dot()).toContain("Reconnecting"));
    expect(button(/try again/i)).toBe(null);
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a desktop that paused the link is waited on, and its Resume brings the link back with nothing tapped", async () => {
    boot();
    await live();
    desktop.link.refusing = PAUSED;

    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );

    await waitFor(() => expect(dot()).toContain("Paused on computer"));
    expect(screen.queryByRole("alert")).toBe(null);
    expect(button(/try again/i)).toBe(null);
    // A dial goes back to wait on the paused computer.
    await waitFor(() => expect(desktop.dials).toBeGreaterThanOrEqual(3));

    desktop.link.refusing = null;
    await live();
    expect(screen.queryByRole("alert")).toBe(null);
  });

  // The computer holds each dial while it is paused, so a dial is in flight
  // almost all of the time: the phone must go on saying it is paused through
  // each one, never "Reconnecting", which would promise a link that is not coming.
  it("paused on the computer, the phone says so through every held dial, never Reconnecting", async () => {
    boot();
    await live();
    desktop.link.refusing = PAUSED;
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    await waitFor(() => expect(dot()).toContain("Paused on computer"));
    dialMs = 120;
    const said = new Set<string>();
    const start = desktop.dials;
    while (desktop.dials < start + 3) {
      said.add(dot());
      await sleep(10);
    }
    expect([...said]).toEqual(["Paused on computer"]);
    dialMs = 0;
    desktop.link.refusing = null;
    await live();
  });

  // The ruling: a phone unpaired on the computer is told so, stops dialling at
  // once, and says plainly what happened and the one way back.
  it("unpaired on the computer while live, the phone stops dialling, says it was removed, and offers Pair again", async () => {
    const forget = vi.fn();
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        onForget={forget}
        loadApp={async () => Stub}
      />,
    );
    await live();
    desktop.link.refusing = REMOVED;

    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.REMOVED,
        reason: "device_removed",
      }),
    );

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "This computer removed this device",
      ),
    );
    expectStopped();
    expect(button(/try again/i)).toBe(null);
    expect(screen.queryByText(/refused/i)).toBe(null);
    // A hint that the app came back to the front dials nothing either.
    setVisibility("visible");
    window.dispatchEvent(new Event("online"));
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
    expect(detail()).toContain(
      "Why: this computer removed this device. Pair again.",
    );

    const again = button(/^pair again$/i);
    expect(again).not.toBe(null);
    expect(touchSized(again as HTMLElement)).toBe(true);
    // Kept on the phone, saved, for the relaunch that follows.
    await waitFor(() =>
      expect(phoneFile["link.removed_by"]).toBe(PINNED.fingerprint),
    );
    expect(bandTexts().join(" ")).not.toMatch(/desktop/i);
    fireEvent.click(again as HTMLElement);
    expect(forget).toHaveBeenCalledTimes(1);
  });

  // Pair again opens the pair screen with a way back; only Forget forgets.
  it("given a Pair again of its own, the band's Pair again calls it and forgets nothing", async () => {
    const forget = vi.fn();
    const pairAgain = vi.fn();
    render(
      <PhoneDesktop
        desktop={PINNED}
        onForget={forget}
        onPairAgain={pairAgain}
        removed
        loadApp={async () => Stub}
      />,
    );
    fireEvent.click(
      (await waitFor(() => {
        const again = button(/^pair again$/i);
        expect(again).not.toBe(null);
        return again;
      })) as HTMLElement,
    );
    expect({
      pairAgain: pairAgain.mock.calls.length,
      forget: forget.mock.calls.length,
    }).toEqual({ pairAgain: 1, forget: 0 });
  });

  // Told while live, the answer holds for the life of this pairing. An unlock
  // and a terminal's Reconnect are both a person's word, and neither may dial:
  // the computer would answer the same, or, if it accepts, a removed phone is
  // back on a link it was taken off. The computer here would accept, so a dial
  // that slipped through would show as live.
  it("removed while live, a later unlock and a Reconnect request dial nothing and the band stays", async () => {
    declare();
    const view = render(
      <PhoneDesktop
        desktop={PINNED}
        onForget={() => {}}
        locked={false}
        loadApp={async () => Stub}
      />,
    );
    await live();
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.REMOVED,
        reason: "device_removed",
      }),
    );
    await waitFor(() =>
      expect(bands()).toContain("This computer removed this device"),
    );
    expect(desktop.dials).toBe(1);

    for (const locked of [true, false]) {
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          onForget={() => {}}
          locked={locked}
          loadApp={async () => Stub}
        />,
      );
    }
    act(() => requestRedial());
    await sleep(POLICY.maxMs * 4);

    expect({
      dials: desktop.dials,
      band: bands().includes("This computer removed this device"),
      pairAgain: button(/^pair again$/i) !== null,
      tryAgain: button(/try again/i),
    }).toEqual({ dials: 1, band: true, pairAgain: true, tryAgain: null });
    expectStopped();
  });

  // Told on an earlier launch, the phone starts on the removed screen. Nothing
  // dials it: not the unlock, not the app coming to the front, not the network.
  it("removed on an earlier launch, the phone says so at once and no unlock or hint dials", async () => {
    const view = render(
      <PhoneDesktop
        desktop={PINNED}
        onForget={() => {}}
        locked
        removed
        loadApp={async () => Stub}
      />,
    );
    view.rerender(
      <PhoneDesktop
        desktop={PINNED}
        onForget={() => {}}
        locked={false}
        removed
        loadApp={async () => Stub}
      />,
    );
    setVisibility("visible");
    window.dispatchEvent(new Event("online"));
    act(() => requestRedial());
    await sleep(POLICY.maxMs * 4);

    expect({
      title: bands().includes("This computer removed this device"),
      why: detail().includes("Why: this computer removed this device."),
      pairAgain: button(/^pair again$/i) !== null,
      tryAgain: button(/try again/i),
      connecting: screen.queryByText(/connecting/i),
      dials: desktop.dials,
    }).toEqual({
      title: true,
      why: true,
      pairAgain: true,
      tryAgain: null,
      connecting: null,
      dials: 0,
    });
    // No link exists, nor will one: what reads through it does not wait.
    expect(linkStatus()).toBe("lost");
  });

  // The rulings: once removed, nothing on the screen promises the link comes
  // back, and the cause is said once, on the band with Pair again. A
  // terminal's cover says only that it is not live, holds no Reconnect, and
  // leaves the cause and the way back to the band; the sidebar's link row
  // names the removal, never a link that dropped.
  it("removed, a terminal's cover says only it is not live, and the sidebar row names the removal", async () => {
    // A terminal with a screen in it, so the cover speaks of the link alone.
    markLeafScreen(780);
    const Terminal = () => (
      <div data-testid="desktop-app">
        <PhoneLinkSection />
        <LinkLiveCover leafId={780}>
          <span>terminal</span>
        </LinkLiveCover>
      </div>
    );
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        onForget={() => {}}
        loadApp={async () => Terminal}
      />,
    );
    await live();
    desktop.link.refusing = REMOVED;
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.REMOVED,
        reason: "device_removed",
      }),
    );

    const cover = await screen.findByTestId(
      "mirror-not-live",
      {},
      { timeout: NOT_LIVE_AFTER_MS * 4 },
    );
    const said = cover.textContent ?? "";
    const row = screen.getByTestId("phone-drawer-link").textContent ?? "";
    expect({
      notLive: said.startsWith("Not live."),
      cause: /removed|pair again/i.test(said),
      promise: /once it is back|until it is back|reconnect/i.test(said),
      buttons: within(cover).queryAllByRole("button").length,
      pairAgain: button(/^pair again$/i) !== null,
      row: row.includes("Removed"),
      dropped: /disconnected/i.test(row),
    }).toEqual({
      notLive: true,
      cause: false,
      promise: false,
      buttons: 0,
      pairAgain: true,
      row: true,
      dropped: false,
    });
  });

  // A paused computer answers each dial with "paused" (after holding it, on
  // the real desktop), and the phone dials again no sooner than its declared
  // first wait. Unpaired meanwhile, the computer tells the held dial so, and
  // the redials stop at once.
  it("paused, the phone redials once per first wait; unpaired meanwhile, the redials stop", async () => {
    boot();
    await live();
    desktop.link.refusing = PAUSED;
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    const started = Date.now();
    await waitFor(() => expect(desktop.dials).toBeGreaterThanOrEqual(6));
    const waited = (Date.now() - started) / (desktop.dials - 2);
    console.info(
      `MEASURED phone paused redial interval: ${waited.toFixed(1)} ms (first wait ${POLICY.firstMs} ms, instant desktop)`,
    );

    desktop.link.refusing = REMOVED;
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "This computer removed this device",
      ),
    );
    const stopped = desktop.dials;
    await sleep(POLICY.maxMs * 4);
    expect({
      notSooner: waited >= POLICY.firstMs,
      after: desktop.dials,
    }).toEqual({ notSooner: true, after: stopped });
  });

  it("with no redial budget declared, a desktop pause stops and waits for a person", async () => {
    boot(stored(NO_RETRY));
    await live();
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    await waitFor(() =>
      expect(
        screen
          .getAllByRole("alert")
          .some((b) =>
            b.textContent?.includes("The computer paused this link"),
          ),
      ).toBe(true),
    );
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  // Saving the phone settings on the desktop restarts its listener under a
  // phone that is still paired: that is a drop to dial back from, not a no.
  it("a desktop restarting its link is redialled by itself and never called a refusal", async () => {
    boot();
    await live();

    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.RESTARTING,
        reason: "desktop_restarting",
      }),
    );

    await waitFor(() => expect(desktop.dials).toBe(2), { timeout: 2000 });
    await live();
    expect(screen.queryByText(/refused/i)).toBe(null);
  });

  // The desktop answers every failed admission with the same 4000, a busy
  // handshake gate or a handshake slower than its bound included, so one
  // refusal after a drop is no evidence the phone was turned away.
  it("a dial the desktop refuses once after a drop is redialled by itself, and never called a refusal", async () => {
    boot();
    await live();
    desktop.link.refuseOpen = REFUSED;

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );

    await waitFor(() => expect(desktop.dials).toBe(3));
    await live();
    expect(screen.queryByText(/refused/i)).toBe(null);
    expect(button(/try again/i)).toBe(null);
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a desktop that keeps refusing is redialled only the declared number of times, then says it refused", async () => {
    desktop.link.refusing = REFUSED;
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onPairAgain={() => {}}
      />,
    );

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "The computer refused this device; it may no longer be paired",
      ),
    );
    expect(screen.getByRole("button", { name: "Pair again" })).toBeTruthy();
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    // Coming back to the front is a hint, and a settled refusal does not change on one.
    setVisibility("hidden");
    act(() => setVisibility("visible"));
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    // The tap is the person asking, and its button is always there.
    desktop.link.refusing = null;
    fireEvent.click(button(/try again/i) as HTMLElement);
    await live();
  });

  // One no at the end of a run of drops is still mostly drops: the stop names
  // the run, never only its last dial.
  it("a run of drops that ends in one refusal says it cannot reach the desktop, never that it refused", async () => {
    boot(stored({ [RETRY_KEYS.firstMs]: 300, [RETRY_KEYS.maxMs]: 300 }));
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));

    // The drop and two redials have failed unreachable; the last redial is refused.
    await waitFor(() => expect(desktop.dials).toBe(1 + POLICY.attempts - 1), {
      timeout: 2000,
    });
    desktop.link.refuseOpen = REFUSED;

    await waitFor(
      () =>
        expect(screen.getByRole("alert").textContent).toContain(
          "Can't reach the computer",
        ),
      { timeout: 2000 },
    );
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    expect(bands()).not.toMatch(/refused/i);
    expect(detail()).not.toMatch(/refused/i);
    // A run that was not all refusals is not settled: a hint may still dial it.
    setVisibility("hidden");
    act(() => setVisibility("visible"));
    await waitFor(() => expect(desktop.dials).toBe(2 + POLICY.attempts));
  });

  it("a run of refusals that ends in one unreachable dial says it cannot reach the desktop", async () => {
    boot(stored({ [RETRY_KEYS.firstMs]: 300, [RETRY_KEYS.maxMs]: 300 }));
    await live();
    desktop.link.refusing = REFUSED;
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.REJECTED,
        reason: "rejected",
      }),
    );

    await waitFor(() => expect(desktop.dials).toBe(1 + POLICY.attempts - 1), {
      timeout: 2000,
    });
    desktop.link.refusing = null;
    desktop.link.unreachable = true;

    await waitFor(
      () =>
        expect(screen.getByRole("alert").textContent).toContain(
          "Can't reach the computer",
        ),
      { timeout: 2000 },
    );
    expect(bands()).not.toMatch(/refused/i);
  });

  // The same 4000 closes a live link when the desktop's listener goes down
  // without a restart, so it is retried like any other no before it is believed.
  it("a live link the desktop closes with its no is redialled, and comes back once the desktop admits", async () => {
    boot();
    await live();
    desktop.link.refuseOpen = REFUSED;

    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.REJECTED,
        reason: "rejected",
      }),
    );

    await waitFor(() => expect(desktop.dials).toBe(3));
    await live();
    expect(screen.queryByText(/refused/i)).toBe(null);
  });

  it("PROBE the network coming back does not redial a desktop that kept refusing", async () => {
    desktop.link.refusing = REFUSED;
    boot();
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "The computer refused this device",
      ),
    );
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1 + POLICY.attempts);
  });

  it("while a refusal is being redialled the phone says it is reconnecting, not that it was refused", async () => {
    boot(stored({ [RETRY_KEYS.firstMs]: 400, [RETRY_KEYS.maxMs]: 400 }));
    await live();
    desktop.link.refusing = REFUSED;
    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));

    await waitFor(() => expect(desktop.dials).toBe(2));
    await waitFor(() => expect(dot()).toContain("Reconnecting"));
    expect(screen.queryByRole("alert")).toBe(null);
    expect(detail()).not.toMatch(/refused this device/);
  });

  it("PROBE a computer that answers paused at once is asked at most once per declared first wait, whatever hints fire", async () => {
    boot();
    await live();
    desktop.link.refusing = PAUSED;
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    await waitFor(() => expect(dot()).toContain("Paused on computer"));
    const before = desktop.dials;
    const started = Date.now();
    for (let i = 0; i < 10; i++) {
      act(() => {
        window.dispatchEvent(new Event("online"));
        setVisibility("visible");
      });
      await sleep(POLICY.firstMs);
    }
    const window_ = Date.now() - started;
    expect(desktop.dials - before).toBeLessThanOrEqual(
      Math.ceil(window_ / POLICY.firstMs) + 1,
    );
  });

  it("coming back to the front redials a link that looks up but no longer answers", async () => {
    boot();
    await live();
    setVisibility("hidden");
    desktop.silent = true;

    act(() => setVisibility("visible"));

    await waitFor(() => expect(desktop.dials).toBe(2), { timeout: 2000 });
    desktop.silent = false;
    await live();
  });

  it("coming back to the front leaves a link that answers alone", async () => {
    boot();
    await live();
    setVisibility("hidden");
    act(() => setVisibility("visible"));
    await sleep(ALIVE_MS * 2);
    // The check ran: without this, a check that never happened passes too.
    expect(desktop.asked).toContain("remote_sessions");
    expect(desktop.dials).toBe(1);
    expect(dot()).toContain("Connected");
  });

  // The native gate can lock under a link that is already up. A hint reading
  // the link state and not the lock probes a phone whose gate will refuse it,
  // misses the bound, and redials — and that redial's cleanup closes the live
  // link, which is the opposite of what a lock asks for.
  it("a phone locked under a live link is left alone by a hint", async () => {
    const view = boot();
    await live();
    const probes = () =>
      desktop.asked.filter((c) => c === "remote_sessions").length;
    const before = probes();
    act(() => view.rerender(phone(true)));
    setVisibility("hidden");
    // The iOS suspend case: a socket that looks up and answers nothing, so an
    // unguarded probe reaches the redial rather than stopping at the ask.
    desktop.silent = true;

    act(() => setVisibility("visible"));

    await sleep(ALIVE_MS * 4);
    expect(probes()).toBe(before);
    expect(desktop.dials).toBe(1);
    expect(desktop.link.live).toBe(true);
  });

  const aliveChecks = () =>
    desktop.asked.filter((c) => c === "remote_sessions").length;

  /** Waking fires both hints in one tick, so neither can wait for the other. */
  function wakeBothHints(): void {
    act(() => {
      setVisibility("visible");
      window.dispatchEvent(new Event("online"));
    });
  }

  function onlineHint(): void {
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
  }

  /** Longer than any debounce a hint could plausibly sit behind. */
  const PAST_DEBOUNCE_MS = 400;
  const SECOND_CHECK =
    "a hint sent a second alive check while one was unanswered";

  // One question is already out, and only its answer can say more. A second
  // copy costs the desktop a round trip on every wake and tells the phone
  // nothing, and the dial guard never sees it because no dial is involved.
  it("visibility and online hints in one tick send one alive check while its reply is held", async () => {
    // Long enough that only the held reply can settle the check, through every wait below.
    boot(stored({ [ALIVE_KEY]: 5000 }));
    await live();
    const before = aliveChecks();
    setVisibility("hidden");
    desktop.holds.add("remote_sessions");

    wakeBothHints();

    await waitFor(() => expect(aliveChecks()).toBeGreaterThan(before));
    // Past a debounce, so a trailing one has fired its copy, and a leading one
    // has closed its window and cannot swallow the next hint.
    await sleep(PAST_DEBOUNCE_MS);
    expect(aliveChecks() - before, SECOND_CHECK).toBe(1);

    // Still unanswered, so a later hint has no new question to ask. A guard
    // lasting one tick, a debounce or a fixed time sends a second check here.
    onlineHint();
    await sleep(PAST_DEBOUNCE_MS);
    expect(aliveChecks() - before, SECOND_CHECK).toBe(1);
    expect(desktop.dials).toBe(1);

    // The answer settles the question the dropped hint would have asked, so
    // nothing owes a check for it afterwards.
    await act(async () => {
      desktop.release("remote_sessions");
      await sleep(0);
    });
    await sleep(PAST_DEBOUNCE_MS);
    expect(
      aliveChecks() - before,
      "a hint dropped while a check was out was replayed after its answer",
    ).toBe(1);
    expect(desktop.dials).toBe(1);
  });

  // The guard against a second check must end with the check. One left set
  // after the reply would leave a phone that never checks its link again, and
  // would still send exactly one check per wake.
  it("a hint after the held reply settled checks the link again", async () => {
    boot(stored({ [ALIVE_KEY]: 2000 }));
    await live();
    const before = aliveChecks();
    setVisibility("hidden");
    desktop.holds.add("remote_sessions");
    wakeBothHints();
    await waitFor(() => expect(aliveChecks()).toBeGreaterThan(before));

    await act(async () => {
      desktop.release("remote_sessions");
      await sleep(0);
    });
    const settled = aliveChecks();

    // Online alone: a guard that dropped this hint on a live link fails here.
    onlineHint();

    await waitFor(() => expect(aliveChecks()).toBe(settled + 1));
    await sleep(50);
    expect(aliveChecks()).toBe(settled + 1);
    expect(desktop.dials).toBe(1);
    expect(dot()).toContain("Connected");
  });

  /** How many links have come up: `rpc_routes` is asked once a link is live. */
  const linksUp = () =>
    desktop.linkCalls.filter((c) => c.cmd === "rpc_routes").length;

  // A link replaced with its check still out never gets that check's answer, and
  // no miss lands on the current link. A guard cleared only by an answer or only
  // on the miss branch stays set on the new link and silences every later check.
  it("a hint after a network change replaced a link with its check held checks the new link", async () => {
    boot(stored({ [ALIVE_KEY]: 2000 }));
    await live();
    const before = aliveChecks();
    setVisibility("hidden");
    desktop.holds.add("remote_sessions");
    wakeBothHints();
    await waitFor(() => expect(aliveChecks()).toBeGreaterThan(before));
    // The watcher needs one look at the old path before it can see a change.
    await sleep(PATH_MS * 3);

    desktop.link.path = "192.168.1.20:4953 from 10.20.30.40";

    await waitFor(() => expect(desktop.dials).toBe(2));
    // Delete, not `release`: release delivers the old link's reply on the new
    // link, and that answer would clear the guard this spec is about.
    desktop.holds.delete("remote_sessions");
    // The dot alone can still be reading the old link's Connected here.
    await waitFor(() => expect(linksUp()).toBe(2));
    await live();
    const settled = aliveChecks();

    onlineHint();

    await waitFor(() => expect(aliveChecks()).toBe(settled + 1));
    await sleep(50);
    expect(aliveChecks()).toBe(settled + 1);
    expect(desktop.dials).toBe(2);
    expect(dot()).toContain("Connected");
  });

  /** Moves the held clock by `ms` and lets React settle what that set off. */
  async function tick(ms = 0): Promise<void> {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  }

  /** How far the app's next commit moves the held clock; 0 moves it not at all. */
  const commit = { takes: 0 };

  /**
   * The app under the link, whose next commit takes `commit.takes`, as a render
   * on a loaded phone does: a timer due meanwhile fires before that commit's
   * effects run.
   */
  function SlowCommit() {
    useLayoutEffect(() => {
      const ms = commit.takes;
      if (ms === 0) return;
      commit.takes = 0;
      vi.advanceTimersByTime(ms);
    });
    return <Stub />;
  }

  /**
   * A held check misses its bound, the redial is held while the old link's
   * drop lands, and the redial's commit takes `slowBy`. One dial, then a hint
   * on the new link checks it: a guard cleared only by a reply would stay set
   * on the new link and silence every later check.
   */
  async function heldCheckMisses(slowBy: number): Promise<void> {
    vi.useFakeTimers();
    let view: ReturnType<typeof render> | undefined;
    let release: (() => void) | undefined;
    try {
      declare();
      view = render(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => SlowCommit}
        />,
      );
      await tick();
      expect(dot()).toContain("Connected");
      setVisibility("hidden");
      desktop.silent = true;
      const asked = dialsAsked();
      release = holdDials();

      wakeBothHints();
      await tick();
      expect(dialsAsked()).toBe(asked);
      commit.takes = slowBy;
      await tick(ALIVE_MS);
      expect(dialsAsked()).toBe(asked + 1);
      await tick(ALIVE_MS * 2);
      expect(dialsAsked()).toBe(asked + 1);

      release();
      release = undefined;
      desktop.silent = false;
      await tick();
      expect(dot()).toContain("Connected");
      expect(dialsAsked()).toBe(asked + 1);
      const settled = aliveChecks();

      onlineHint();
      await tick();

      expect(aliveChecks()).toBe(settled + 1);
      expect(dialsAsked()).toBe(asked + 1);
      expect(dot()).toContain("Connected");
    } finally {
      commit.takes = 0;
      view?.unmount();
      await act(async () => {
        release?.();
        await vi.advanceTimersByTimeAsync(0);
      });
      vi.useRealTimers();
    }
  }

  it("a hint after a held check missed its bound checks the new link, after one redial", async () => {
    await heldCheckMisses(0);
  });

  // The replaced link's drop lands before the redial's commit and arms the
  // retry a drop arms. A commit slower than the first retry wait fires that
  // retry before the replaced link's effect is gone, and a drop that cleared
  // the in-flight mark lets it dial a second time beside the first.
  it("a held check's miss redials once when the redial's commit outlasts the first retry wait", async () => {
    await heldCheckMisses(POLICY.firstMs);
  });

  const NEW_PATH = "192.168.1.20:4953 from 10.20.30.40";

  /**
   * Ends a spec that holds a native call. The webview's native queue is
   * module-wide, so a call left stuck would hang every later spec in this file,
   * and a red must fail alone.
   */
  async function letHeldCallsGo(): Promise<void> {
    await act(async () => {
      desktop.link.releaseHeld();
      await sleep(20);
    });
  }

  // A stuck send holds the one native queue, so the close and the replacement
  // dial queued behind it can never run. Only a call off that queue can free it.
  it("an alive-check miss abandons a link whose send is stuck, before the replacement opens", async () => {
    boot();
    await live();
    const id = desktop.link.liveId;
    const asked = dialsAsked();
    setVisibility("hidden");
    desktop.link.holdCalls.add("link_send");
    try {
      act(() => setVisibility("visible"));

      await waitFor(
        () =>
          expect(
            desktop.link.abandons,
            "an alive-check miss must call link_abandon naming the stuck link while its send is held",
          ).toEqual([{ linkId: id, stuck: 1 }]),
        { timeout: 2000 },
      );
      const order = shellCalls.map((c) => c.cmd);
      const beforeAbandon = order.slice(0, order.indexOf("link_abandon"));
      expect(beforeAbandon.filter((c) => c === "link_open")).toHaveLength(
        asked,
      );

      await waitFor(() => expect(linksUp()).toBe(2));
      await live();
      expect(dialsAsked()).toBe(asked + 1);
      expect(desktop.link.closes).toBe(0);
    } finally {
      await letHeldCallsGo();
    }
  });

  // Nothing is stuck here, so a close that settles at once gives no later reason
  // to abandon: only a call made on the miss itself can pass.
  it("an alive-check miss abandons its link with nothing held", async () => {
    boot();
    await live();
    const id = desktop.link.liveId;
    setVisibility("hidden");
    desktop.silent = true;

    act(() => setVisibility("visible"));

    await waitFor(
      () =>
        expect(
          desktop.link.abandons.map((a) => a.linkId),
          "an alive-check miss must call link_abandon naming its link",
        ).toEqual([id]),
      { timeout: 2000 },
    );
    desktop.silent = false;
    await waitFor(() => expect(desktop.dials).toBe(2));
  });

  it("a close not settled within the declared alive-check bound abandons its link, and the replacement opens", async () => {
    boot();
    await live();
    await sleep(PATH_MS * 3);
    const id = desktop.link.liveId;
    desktop.link.holdCalls.add("link_close");
    try {
      desktop.link.path = NEW_PATH;
      await waitFor(() => expect(desktop.link.calls).toContain("link_close"));

      await waitFor(
        () =>
          expect(
            desktop.link.abandons,
            "a close unsettled after link.alive_check_ms must call link_abandon naming its link",
          ).toEqual([{ linkId: id, stuck: 1 }]),
        { timeout: 2000 },
      );

      await waitFor(() => expect(linksUp()).toBe(2));
      await live();
      expect(desktop.dials).toBe(2);
      expect(desktop.link.closes).toBe(0);
    } finally {
      await letHeldCallsGo();
    }
  });

  // The close never reaches native here, so a timer started inside the queued
  // call never starts, and with no alive check out nothing else can free it.
  it("a close queued behind a stuck send abandons its link within the bound with no alive-check miss, then one replacement opens", async () => {
    boot();
    await live();
    await waitFor(() => expect(linksUp()).toBe(1));
    await sleep(PATH_MS * 3);
    const id = desktop.link.liveId;
    const sends = () =>
      desktop.link.calls.filter((c) => c === "link_send").length;
    const sendsBefore = sends();
    desktop.link.holdCalls.add("link_send");
    try {
      void phoneInvoke("get_launch_dir").catch(() => undefined);
      await waitFor(() =>
        expect(sends(), "setup: no send reached native to hold").toBe(
          sendsBefore + 1,
        ),
      );

      desktop.link.path = NEW_PATH;

      await waitFor(
        () =>
          expect(
            desktop.link.abandons,
            "a close queued behind a stuck send must start its timer when it is asked for and call link_abandon naming its link",
          ).toEqual([{ linkId: id, stuck: 1 }]),
        { timeout: 2000 },
      );
      const order = shellCalls.map((c) => c.cmd);
      const beforeAbandon = order.slice(0, order.indexOf("link_abandon"));
      expect(beforeAbandon).not.toContain("link_close");

      await waitFor(() => expect(linksUp()).toBe(2));
      await live();
      // Past where a second timer or a late miss would act.
      await sleep(ALIVE_MS * 2);
      expect(desktop.dials).toBe(2);
      expect(desktop.link.abandons).toHaveLength(1);
      expect(desktop.link.closes).toBe(0);
      expect(desktop.asked).not.toContain("remote_sessions");
    } finally {
      await letHeldCallsGo();
    }
  }, 15_000);

  // The pair leaves no hardcoded timer room: one under CLOSE_WATCH_MS abandons
  // during the large bound's watch, and one at or over SMALL_WAIT_MS misses the
  // small bound's wait, which ends sooner.
  const CLOSE_WATCH_MS = 3000;
  const SMALL_WAIT_MS = 2500;

  it("a close unsettled well before a large declared bound abandons nothing", async () => {
    boot(stored({ [ALIVE_KEY]: 20_000 }));
    await live();
    await sleep(PATH_MS * 3);
    desktop.link.holdCalls.add("link_close");
    try {
      desktop.link.path = NEW_PATH;
      await waitFor(() => expect(desktop.link.calls).toContain("link_close"));

      await sleep(CLOSE_WATCH_MS);
      expect(
        desktop.link.abandons,
        "a close inside link.alive_check_ms must not call link_abandon: the timer must follow the declared value",
      ).toEqual([]);
      expect(desktop.dials).toBe(1);

      await letHeldCallsGo();
      await waitFor(() => expect(linksUp()).toBe(2));
      expect(desktop.link.closes).toBe(1);
    } finally {
      await letHeldCallsGo();
    }
  }, 15_000);

  it("a close unsettled past a small declared bound abandons its link", async () => {
    boot(stored({ [ALIVE_KEY]: 50 }));
    await live();
    await sleep(PATH_MS * 3);
    const id = desktop.link.liveId;
    desktop.link.holdCalls.add("link_close");
    try {
      desktop.link.path = NEW_PATH;
      await waitFor(() => expect(desktop.link.calls).toContain("link_close"));

      await waitFor(
        () =>
          expect(
            desktop.link.abandons,
            "a close unsettled past a small link.alive_check_ms must call link_abandon: the timer must follow the declared value",
          ).toEqual([{ linkId: id, stuck: 1 }]),
        { timeout: SMALL_WAIT_MS },
      );
    } finally {
      await letHeldCallsGo();
    }
  }, 15_000);

  // A send naming no link, or the first link's id for good, reaches the wrong
  // link or none, so the second link's sends are read as well as the first's.
  it("every link_send names the live link, and the replacement's name the replacement", async () => {
    boot();
    await live();
    await waitFor(() => expect(linksUp()).toBe(1));
    const first = desktop.link.liveId;
    expect(
      desktop.link.sendLinkIds.length,
      "setup: the phone sent nothing to read",
    ).toBeGreaterThan(0);
    expect(
      [...new Set(desktop.link.sendLinkIds)],
      "every link_send must name the live link in header x-hylla-link-id",
    ).toEqual([first]);

    act(() => desktop.link.end({ kind: "error", message: "drop" }));
    await waitFor(() => expect(linksUp()).toBe(2));
    await live();

    const second = desktop.link.liveId;
    expect(second).not.toBe(first);
    expect(
      desktop.link.sendLinkIds[desktop.link.sendLinkIds.length - 1],
      "the replacement's sends must name the replacement",
    ).toBe(second);
    expect([...new Set(desktop.link.sendLinkIds)]).toEqual([first, second]);
  }, 15_000);

  // Reading "the live link" when the miss lands would end the healthy link that
  // replaced the one that missed, and abandoning the replaced link would cost it
  // its sealed close. Its client ends the check as disconnected once it closes;
  // the watch runs past the bound too, so a miss from the timer is also read. The
  // bound is long so the replacement, not the timer, is what ends the old link.
  it("an alive check missing after its link was replaced leaves the live link alone and abandons none of it", async () => {
    const BOUND = 3000;
    boot(stored({ [ALIVE_KEY]: BOUND }));
    await live();
    await waitFor(() => expect(linksUp()).toBe(1));
    await sleep(PATH_MS * 3);
    const replaced = desktop.link.liveId;
    const before = aliveChecks();
    setVisibility("hidden");
    desktop.holds.add("remote_sessions");
    act(() => setVisibility("visible"));
    await waitFor(() =>
      expect(aliveChecks(), "setup: no alive check went out").toBe(before + 1),
    );

    desktop.link.path = NEW_PATH;
    await waitFor(() => expect(linksUp()).toBe(2));
    // Delete, not `release`: release delivers the old link's reply on the new
    // link, and the check must miss.
    desktop.holds.delete("remote_sessions");
    await live();
    const current = desktop.link.liveId;
    expect(current).not.toBe(replaced);

    await sleep(BOUND + 300);

    expect(
      desktop.link.abandons.filter((a) => a.linkId === current),
      "a miss on a replaced link must not call link_abandon naming the live link",
    ).toEqual([]);
    expect(desktop.link.liveId).toBe(current);
    expect(desktop.dials).toBe(2);
    // The replaced link was healthy, so it kept its sealed close.
    expect(desktop.link.closes).toBe(1);
    await expect(phoneInvoke("get_launch_dir")).resolves.toBe("/work");
  }, 15_000);

  it("a close that settles inside the declared bound abandons nothing, then or later", async () => {
    // Far over the short wait below, so load cannot fire a correct timer.
    const BOUND = 5000;
    boot(stored({ [ALIVE_KEY]: BOUND }));
    await live();
    await sleep(PATH_MS * 3);
    desktop.link.holdCalls.add("link_close");
    try {
      desktop.link.path = NEW_PATH;
      await waitFor(() => expect(desktop.link.calls).toContain("link_close"));
      await sleep(50);
      await letHeldCallsGo();

      await waitFor(() => expect(linksUp()).toBe(2));
      await live();
      expect(desktop.link.closes).toBe(1);
      // Past where a timer left running after the close settled would fire.
      await sleep(BOUND + 200);
      expect(desktop.link.abandons).toEqual([]);
      expect(desktop.link.calls).not.toContain("link_abandon");
      expect(desktop.dials).toBe(2);
    } finally {
      await letHeldCallsGo();
    }
  }, 20_000);

  // With no bound there is nothing to miss, so a slow link and a
  // slow close are both left standing, whatever that costs.
  it.each([
    ["not set", NO_ALIVE],
    ["not a whole number", { [ALIVE_KEY]: "soon" }],
  ])("with the alive-check bound %s, no check and no link_abandon happen", async (_why, unusable) => {
    boot(stored(unusable));
    await unverified();
    await sleep(PATH_MS * 3);
    const before = aliveChecks();
    setVisibility("hidden");
    desktop.silent = true;
    act(() => setVisibility("visible"));
    await sleep(ALIVE_MS * 3);
    expect(aliveChecks()).toBe(before);
    expect(desktop.link.abandons).toEqual([]);

    desktop.link.holdCalls.add("link_close");
    try {
      desktop.link.path = NEW_PATH;
      await waitFor(() => expect(desktop.link.calls).toContain("link_close"));
      await sleep(ALIVE_MS * 3);
      expect(desktop.link.calls).not.toContain("link_abandon");
      expect(desktop.link.live).toBe(true);
      expect(desktop.dials).toBe(1);
    } finally {
      await letHeldCallsGo();
    }
  });

  it("the network coming back dials at once after the phone gave up", async () => {
    boot();
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    const before = desktop.dials;

    desktop.link.unreachable = false;
    act(() => {
      window.dispatchEvent(new Event("online"));
    });

    await live();
    expect(desktop.dials).toBe(before + 1);
  });

  // `navigator.onLine` fires once per blip on a radio the platform itself calls
  // unreliable, and a screen-off or a cell handoff flaps it. A blip may dial; it
  // may not hand the phone a whole fresh budget, or the declared ceiling bounds
  // nothing and the button flickers away and back through a real outage.
  it("a flapping network gets no fresh redial budget per blip", async () => {
    boot();
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    const spent = desktop.dials;
    expect(spent).toBe(1 + POLICY.attempts);

    const blips = 5;
    for (let i = 0; i < blips; i += 1) {
      act(() => {
        window.dispatchEvent(new Event("online"));
      });
      await sleep(POLICY.maxMs * 4);
    }

    // One dial per blip, with no backoff scheduled behind any of them.
    expect(desktop.dials).toBe(spent + blips);
    expect(button(/try again/i)).not.toBe(null);
  });

  // iOS fires `visibilitychange` on every app switch, not on a deliberate open,
  // and a person checking a message switches apps dozens of times an hour. Read
  // as the person asking it hands the phone a whole fresh budget per switch and
  // `link.retry_attempts` bounds nothing at all.
  it("app switching gets no fresh redial budget per switch", async () => {
    boot();
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    const spent = desktop.dials;
    expect(spent).toBe(1 + POLICY.attempts);

    const switches = 5;
    for (let i = 0; i < switches; i += 1) {
      setVisibility("hidden");
      act(() => setVisibility("visible"));
      await sleep(POLICY.maxMs * 4);
    }

    // One dial per switch, with no backoff scheduled behind any of them.
    expect(desktop.dials).toBe(spent + switches);
    expect(button(/try again/i)).not.toBe(null);
  });

  /**
   * A spent budget that is never handed back is a phone that redials `attempts`
   * times per install and then never again. A link coming back and a resume
   * are the only acts that may hand it back, and each is observable the same
   * way: with the desktop still away, a fresh budget is a whole backoff and a
   * spent one is a single dial. The band's Try again is one dial, not a budget.
   */
  async function spendTheBudget(): Promise<number> {
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    return desktop.dials;
  }

  /** `dialled` dials have been counted; the declared redials run behind them. */
  async function expectDeclaredRedials(dialled: number): Promise<void> {
    await waitFor(() =>
      expect(desktop.dials).toBeGreaterThanOrEqual(dialled + POLICY.attempts),
    );
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(dialled + POLICY.attempts);
    expect(button(/try again/i)).not.toBe(null);
  }

  // The ruling: a tap is one bounded try, then the band again. Handing back
  // the declared redials took the band down for minutes, with nothing on the
  // screen saying a try was running or how to pair elsewhere meanwhile.
  it("one Try again is one dial, then the band again, with no redials behind it", async () => {
    boot();
    const spent = await spendTheBudget();

    // Still away, so what follows is the tap's own dial and nothing else.
    fireEvent.click(button(/^try again$/i) as HTMLElement);

    await waitFor(() => expect(desktop.dials).toBe(spent + 1));
    await waitFor(() => expect(button(/^try again$/i)).not.toBe(null));
    await sleep(POLICY.maxMs * 4);
    expect({
      dials: desktop.dials,
      title: bands().includes("Can't reach the computer"),
      tryAgain: button(/^try again$/i) !== null,
    }).toEqual({ dials: spent + 1, title: true, tryAgain: true });
    expectStopped();
  });

  it("while the tapped try runs, the band stays, says it is trying, keeps Pair again, and a second tap adds no dial", async () => {
    desktop.link.unreachable = true;
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        savedBoard={async () => true}
        onForget={() => {}}
      />,
    );
    await waitFor(expectStopped, { timeout: 2000 });
    const spent = desktop.dials;
    const release = holdDials();

    fireEvent.click(button(/^try again$/i) as HTMLElement);
    const trying = await screen.findByRole("button", {
      name: /^trying again…$/i,
    });
    // Sampled right through the dial, not only once it has settled.
    for (let i = 0; i < 4; i += 1) {
      expect({
        title: bands().includes("Can't reach the computer"),
        trying: button(/^trying again…$/i)?.getAttribute("aria-disabled"),
        pairAgain: button(/^pair again$/i) !== null,
      }).toEqual({ title: true, trying: "true", pairAgain: true });
      fireEvent.click(trying);
      await sleep(40);
    }
    release();

    await waitFor(() => expect(button(/^try again$/i)).not.toBe(null));
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(spent + 1);
    expect(button(/^pair again$/i)).not.toBe(null);
    expectStopped();
  });

  // The window the tap's own mark closes: the first tap has rendered and its
  // dial has started, but the render saying the dial runs is still queued.
  // The screen read then shows no dial, so only the mark stops a second.
  it("a double tap whose second lands after the dial starts, before the screen says so, adds no dial", async () => {
    desktop.link.unreachable = true;
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onForget={() => {}}
      />,
    );
    await waitFor(expectStopped, { timeout: 2000 });
    const spent = desktop.dials;
    const asked = dialsAsked();
    dialMs = 100;

    const again = button(/^try again$/i) as HTMLElement;
    // Outside act, as a real tap is: React renders it in a microtask and
    // queues the effect's own update behind a task.
    again.click();
    // Microtasks only: the queued render is a task, so it cannot run here.
    for (let i = 0; i < 500 && dialsAsked() === asked; i += 1) {
      await new Promise<void>((r) => queueMicrotask(r));
    }
    const between = {
      dialStarted: dialsAsked() === asked + 1,
      screenSaysRunning: button(/^trying again…$/i) !== null,
    };
    again.click();

    await waitFor(() => expect(button(/^try again$/i)).not.toBe(null), {
      timeout: 2000,
    });
    await sleep(POLICY.maxMs * 4);
    expect({ between, asked: dialsAsked(), dials: desktop.dials }).toEqual({
      between: { dialStarted: true, screenSaysRunning: false },
      asked: asked + 1,
      dials: spent + 1,
    });
  });

  // A stop that spent no redials, here a cause the native side could not
  // place, still gets one try for a tap: the redials it never ran are not
  // the tap's to start.
  it("a Try again after a stop that spent no redials is still one dial", async () => {
    desktop.link.refuseOpen = {
      kind: "unknown",
      message: "sealed record failed: record failed to open",
    };
    boot();
    await waitFor(() => expect(bands()).toContain("The link stopped"));
    expect(desktop.dials).toBe(1);
    desktop.link.refuseOpen = null;
    desktop.link.unreachable = true;

    fireEvent.click(button(/^try again$/i) as HTMLElement);

    await waitFor(() => expect(desktop.dials).toBe(2));
    await waitFor(() => expect(button(/^try again$/i)).not.toBe(null));
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(2);
    expect(bands()).toContain("Can't reach the computer");
    expectStopped();
  });

  // A link that came back proves the desktop is there, so the next outage is a
  // new one rather than more of the one the phone already gave up on. The hint
  // below only dials — it is the reconnect that may reset the count.
  it("a link that came back brings the whole declared budget with it", async () => {
    boot();
    const spent = await spendTheBudget();

    desktop.link.unreachable = false;
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await live();
    expect(desktop.dials).toBe(spent + 1);

    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "gone again" }));

    await expectDeclaredRedials(spent + 1);
  });

  // Holding the link is the user's own act and so is letting it go; a resume is
  // the person asking exactly as the banner's button is.
  it("resuming a link the user held hands back the whole declared budget", async () => {
    boot();
    const spent = await spendTheBudget();

    tapDot();
    fireEvent.click(screen.getByRole("button", { name: /^pause$/i }));
    await waitFor(() => expect(dot()).toContain("Paused"));
    expect(desktop.dials).toBe(spent);

    tapDot();
    fireEvent.click(screen.getByRole("button", { name: /^resume$/i }));

    await expectDeclaredRedials(spent + 1);
  });

  // The blips above are slower than a dial, so each one settles before the next
  // arrives. A real flap is faster than a handshake: the dial a blip abandons is
  // closed before it can fail, so it never reaches the failure count and the
  // declared ceiling bounds nothing at all.
  it("blips arriving faster than a dial settles stop at the declared ceiling", async () => {
    const policy = { firstMs: 100, maxMs: 100, attempts: 3 };
    boot(
      stored({
        [RETRY_KEYS.firstMs]: policy.firstMs,
        [RETRY_KEYS.maxMs]: policy.maxMs,
        [RETRY_KEYS.attempts]: policy.attempts,
      }),
    );
    await live();
    const booted = desktop.dials;
    desktop.link.unreachable = true;
    const release = holdDials();

    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    for (let i = 0; i < 8; i += 1) {
      act(() => {
        window.dispatchEvent(new Event("online"));
      });
      await sleep(40);
    }
    release();

    await waitFor(
      () =>
        expect(screen.getByRole("alert").textContent).toContain(
          "Can't reach the computer",
        ),
      { timeout: 6000 },
    );
    expect(desktop.dials).toBe(booted + policy.attempts);
  }, 15_000);

  // The screen-off case this whole leg exists for. On a flapping radio the one
  // certain route back must not blink away under the user's thumb and return.
  it("a blip on a spent budget leaves the lost banner and its button in place", async () => {
    boot();
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    expectStopped();
    dialMs = 200;

    act(() => {
      window.dispatchEvent(new Event("online"));
    });

    // The band's dot alone says a try is running; the banner is not its to
    // take.
    expect(dotTone()).toBe("waiting");
    // Sampled right through the dial, not only once it has settled.
    for (let i = 0; i < 5; i += 1) {
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      );
      expect(button(/try again/i)).not.toBe(null);
      await sleep(50);
    }
    // And the try that ran behind it hands the dot back, banner still in place.
    await waitFor(expectStopped);
    expect(button(/try again/i)).not.toBe(null);
  });

  // A restarted desktop answers nothing for several whole backoff steps and
  // then answers again on the same pin. Nobody is holding the phone at that
  // moment, so no tap may be part of getting back.
  it("comes back by itself after the desktop was restarted", async () => {
    boot(stored({ [RETRY_KEYS.attempts]: 8 }));
    await live();
    desktop.link.unreachable = true;

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );

    // Well past the first scheduled try, and still trying with nothing to press.
    await waitFor(() => expect(desktop.dials).toBeGreaterThanOrEqual(4));
    expect(button(/try again/i)).toBe(null);
    expect(dot()).toContain("Reconnecting");

    desktop.link.unreachable = false;
    await live();
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("names why its own last connection failed, in the desktop's own terms", async () => {
    boot();
    await live();
    // A link that is up owes no reason, the way the desktop clears its row.
    expect(detail()).not.toContain("Why:");

    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    expect(detail()).toContain(
      "Why: this device could not reach the computer. If this computer removed this device, pair again.",
    );

    // And it goes the moment the phone proves itself again.
    desktop.link.unreachable = false;
    fireEvent.click(button(/try again/i) as HTMLElement);
    await live();
    expect(detail()).not.toContain("Why:");
  });

  it("says the desktop paused every phone rather than that it lost the network", async () => {
    boot();
    await live();
    desktop.link.refusing = PAUSED;
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    await waitFor(() => expect(dot()).toContain("Paused on computer"));
    expect(dotTone()).toBe("off");
    const said = detail();
    expect(said).toContain("holding every device off");
    expect(said).toContain("comes back by itself when you resume it there");
    expect(said).not.toMatch(/network/i);
  });

  it("says the desktop refused this device, and points at the screen that knows why", async () => {
    desktop.link.refusing = REFUSED;
    boot();
    await waitFor(expectStopped);
    expect(detail()).toContain(
      "Why: the computer refused this device. Check its settings.",
    );
  });

  // The native gate can lock between a dial starting and the `locked` prop
  // catching up, so this arrives as a refused `link_open` rather than a held link.
  it("a locked phone says to unlock it, not that it lost the network, and is not redialled", async () => {
    desktop.link.lock = { locked: true, enabled: true };
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Unlock this device to connect",
      ),
    );
    expect(detail()).toContain("Why: this device is locked.");
    expect(detail()).not.toContain("could not reach the computer");
    // No network event unlocks a phone, so none may redial it.
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  it("an unpaired phone says so rather than blaming the network", async () => {
    desktop.link.refuseOpen = {
      kind: "not-paired",
      message: "no desktop is paired",
    };
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "This device is not paired",
      ),
    );
    expect(detail()).toContain(
      "Why: this device is not paired with a computer.",
    );
    expect(detail()).toContain("The link said: no desktop is paired");
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  // The native vocabulary grows on its own schedule; an unnamed kind must still
  // never be reported as a network this phone never touched.
  it("a native failure this side does not name still blames the phone, with the native words under it", async () => {
    desktop.link.refuseOpen = {
      kind: "corrupt-pin",
      message:
        "stored desktop pin is 3 bytes and unreadable; forget the link to reset",
    };
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "This device can't start the link",
      ),
    );
    expect(detail()).toContain("Why: this device could not start the link.");
    expect(detail()).not.toContain("could not reach the computer");
    expect(detail()).toContain("stored desktop pin is 3 bytes");
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  // A desktop nobody can reach is still the network, and still retried.
  it("a desktop that cannot be reached is still reported as the network and still retried", async () => {
    desktop.link.unreachable = true;
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    expect(detail()).toContain(
      "Why: this device could not reach the computer. If this computer removed this device, pair again.",
    );
    expect(desktop.dials).toBe(1 + POLICY.attempts);
  });

  // Found on the phone: started with the desktop away, it sat on "Connecting
  // to desktop..." with a saved board it could have shown.
  it("started with the desktop away and a board saved, mounts the app at once and comes up to date when the link does", async () => {
    desktop.link.unreachable = true;
    declare(stored(NO_RETRY));
    let mounts = 0;
    function Counted() {
      useEffect(() => {
        mounts += 1;
      }, []);
      return <Stub />;
    }
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Counted}
        savedBoard={async () => true}
      />,
    );
    expect(await screen.findByTestId("desktop-app")).toBeTruthy();
    expect(linkStatus()).toBe("lost");
    expect(screen.queryByText("Connecting to the computer…")).toBeNull();

    const seen: string[] = [];
    const off = onLinkStatus((s) => seen.push(s));
    desktop.link.unreachable = false;
    fireEvent.click(await screen.findByRole("button", { name: /try again/i }));
    await waitFor(() => expect(linkStatus()).toBe("live"));
    off();
    expect(seen).toEqual(["live"]);
    expect(mounts).toBe(1);
  });

  // A computer that removed this phone while it was away listens nowhere, so
  // the phone can only find it out of reach. The Why line then names pairing
  // again; with a saved board on screen the button must say the same, since
  // nothing live sits under the band for it to be the wrong reach.
  it("started with the computer away and a board saved, the unreachable band offers Pair again beside Try again", async () => {
    desktop.link.unreachable = true;
    declare();
    const forget = vi.fn();
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        savedBoard={async () => true}
        onForget={forget}
      />,
    );
    expect(await screen.findByTestId("desktop-app")).toBeTruthy();
    await waitFor(expectStopped, { timeout: 2000 });
    expect(desktop.dials).toBe(1 + POLICY.attempts);

    const again = button(/^pair again$/i);
    expect({
      title: bands().includes("Can't reach the computer"),
      pairAgain: again !== null,
      tryAgain: button(/try again/i) !== null,
      app: screen.queryByTestId("desktop-app") !== null,
      why: detail().includes(
        "If this computer removed this device, pair again.",
      ),
    }).toEqual({
      title: true,
      pairAgain: true,
      tryAgain: true,
      app: true,
      why: true,
    });
    expect(touchSized(again as HTMLElement)).toBe(true);
    fireEvent.click(again as HTMLElement);
    expect(forget).toHaveBeenCalledTimes(1);
  });

  /**
   * The first link waits for the computer's name before the
   * app draws. A link that drops during that wait has drawn nothing, and
   * draws nothing over a link that is gone: the phone says where the link
   * stands instead.
   */
  it("a link that drops while the computer's name is asked draws no app", async () => {
    desktop.name = "Mac-104";
    desktop.holdName = true;
    boot(stored(NO_RETRY));
    await waitFor(() => expect(desktop.asked).toContain("desktop_name"));
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    // Room for a draw that should not come.
    await sleep(200);
    expect(screen.queryByTestId("desktop-app")).toBeNull();
  });

  it("started with the desktop away and no board saved, waits for the desktop", async () => {
    desktop.link.unreachable = true;
    const asked = vi.fn(async () => false);
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        savedBoard={asked}
      />,
    );
    await waitFor(() => expect(asked).toHaveBeenCalled());
    await sleep(POLICY.maxMs * 2);
    expect(screen.queryByTestId("desktop-app")).toBeNull();
  });

  // The suspend this check exists to catch is the case where no answer ever
  // comes, so an unbounded ask would never settle: the phone would read
  // "Connected" forever with a check hung behind it. With no bound it asks
  // nothing — and tears nothing down either: a redial on every app switch costs
  // every mirrored session a reattach to escape a link that may be perfectly
  // fine, so the phone labels what it cannot verify instead.
  it("with no alive-check bound it asks nothing, leaves the link up, and says it cannot check", async () => {
    boot(stored(NO_ALIVE));
    await unverified();
    setVisibility("hidden");
    // The iOS suspend case: the socket looks up and answers nothing.
    desktop.silent = true;

    act(() => setVisibility("visible"));

    await sleep(ALIVE_MS * 4);
    expect(desktop.asked).not.toContain("remote_sessions");
    expect(desktop.dials).toBe(1);
    expect(screen.getByRole("alert").textContent).toContain(
      "Link checks are off: the time a link check may take is not set.",
    );
    expect(button(/reconnect/i)).not.toBe(null);
    // The band's way out is pressed by a finger.
    expect(touchSized(button(/reconnect/i) as HTMLElement)).toBe(true);
  });

  // A dot reading Connected over a socket the phone has just said it cannot
  // check is the screen contradicting itself two lines apart.
  it("a live link nobody can check is labelled on the dot, not called connected", async () => {
    boot(stored(NO_ALIVE));

    await unverified();
    expect(dot()).not.toContain("Connected");
    expect(dotTone()).toBe("waiting");
  });

  // Nothing is wrong with a link the user stopped on purpose, and a band under
  // it saying the phone cannot tell has no next action behind it.
  it("a paused link carries no alive-check band", async () => {
    boot(stored(NO_ALIVE));
    await unverified();

    tapDot();
    fireEvent.click(screen.getByRole("button", { name: /^pause$/i }));

    await waitFor(() => expect(dot()).toContain("Paused"));
    expect(bands()).toBe("");
  });

  // The first screen after pairing, and the one a person judges the app on: a
  // dial in flight is not a link, so a line about checking one sits over
  // nothing, and its button's only act is the dial already running.
  it("a dial still in flight carries no alive-check band and no reconnect button", async () => {
    const release = holdDials();
    boot(stored(NO_ALIVE));
    // Long enough for the declaration to land; the dial waits on the hold.
    await sleep(60);

    expect(dot()).toContain("Connecting");
    expect(bands()).toBe("");
    // Anchored: the dot's own button is named "Reconnecting".
    expect(button(/^reconnect$/i)).toBe(null);
    release();

    // The same declaration does raise the band once there is a link to check,
    // so the absence above is the gate and not an unread declaration.
    await unverified();
    expect(bands()).toContain("Link checks are off:");
    expect(button(/^reconnect$/i)).not.toBe(null);
  });

  // A redial already scheduled is the phone acting; a band offering a redial
  // beside a dot reading Reconnecting is the screen asking for what it is
  // already doing.
  it("a scheduled redial carries no alive-check band and no reconnect button", async () => {
    boot(
      stored({
        [RETRY_KEYS.firstMs]: 400,
        [RETRY_KEYS.maxMs]: 400,
        ...NO_ALIVE,
      }),
    );
    await unverified();
    expect(bands()).toContain("Link checks are off:");

    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));

    await waitFor(() => expect(dot()).toContain("Reconnecting"));
    expect(bands()).toBe("");
    expect(button(/^reconnect$/i)).toBe(null);
  });

  // The band above has already declared the link lost; a second one hedging
  // about checks on a link that is gone is red the user cannot act on.
  it("a lost link names the setting that stopped the redials and hedges nothing", async () => {
    const problem = STORE_DOWN;
    storeDown = true;
    boot();
    await unverified();

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));

    expect(bands()).toContain(`Auto-reconnect is off: ${problem}.`);
    expect(bands()).not.toContain("Link checks");
    expect(bands()).not.toContain("link checks");
  });

  // Two red bands stacked, each carrying a button on the same dial, is the
  // screen asking the user to choose between one thing and itself.
  it("a lost link under a settings band offers one way back, not two", async () => {
    boot(stored(NO_RETRY));
    await live();
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));

    const [lost, settings] = screen.getAllByRole("alert");
    expect(settings.textContent).toContain(
      "Auto-reconnect is off: the number of retries is not set.",
    );
    expect(within(settings).queryAllByRole("button")).toEqual([]);
    // Its one way back; the band's other control is its dot, which opens
    // the detail and dials nothing.
    expect(
      within(lost).getAllByRole("button", { name: /try again|reconnect/i }),
    ).toHaveLength(1);
  });

  // A terminal keeps a link failure out of its grid because this screen says
  // it; a desktop that breaks the protocol has to land here like a drop does.
  it("a desktop that breaks the protocol is said on the link, with its words", async () => {
    boot(stored(NO_RETRY));
    await live();

    act(() =>
      desktop.link.deliver(
        encodeDesktopFrame(
          { kind: "OK_JSON", id: 999, value: null },
          desktop.link.maxFrame,
        ),
      ),
    );

    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    expectStopped();
    expect(bands()).toContain("Lost the computer");
    expect(detail()).toContain(
      "The link said: desktop sent OK_JSON for id 999, which has no call in flight",
    );
  });

  // The reader cannot act on a key name, and the phone has no screen that sets
  // one, so the band says what stopped in plain words for every failure the
  // phone's own readers can produce.
  const keys = [...Object.values(RETRY_KEYS), ALIVE_KEY];
  const unusable: [string, Record<string, unknown>][] = [
    ...keys.flatMap((key): [string, Record<string, unknown>][] => [
      [`${key} missing`, { ...WHOLE_STORE, [key]: undefined }],
      [`${key} not a bound`, { ...WHOLE_STORE, [key]: -1 }],
    ]),
    [
      "longest wait below the first",
      { ...WHOLE_STORE, [RETRY_KEYS.firstMs]: 90, [RETRY_KEYS.maxMs]: 30 },
    ],
  ];
  it.each(
    unusable,
  )("names no raw setting key on the band: %s", async (_, values) => {
    expect([
      RAW_KEY.test("`link.retry_attempts` is not set"),
      RAW_KEY.test("link.alive_check_ms is not set"),
    ]).toEqual([true, true]);
    boot(stored(values));
    await waitFor(() => expect(dot()).toMatch(/Connected|Unverified/));
    await waitFor(() => expect(bands()).toMatch(/ are off: | is off: /));

    const texts = bandTexts();
    expect(texts.filter((t) => RAW_KEY.test(t))).toEqual([]);
    expect(texts.filter((t) => keys.some((k) => t.includes(k)))).toEqual([]);
  });

  // Typing the link held too long is said here, not in the terminal's grid,
  // and it outlasts the link coming back: that is when the reader looks for it.
  it("says typing the link dropped in a band that stays until dismissed", async () => {
    boot();
    await live();
    expect(bands()).toBe("");

    const text =
      "Typing in desktop 7 was not sent: the link was away longer than the 10s the desktop holds typing for.";
    act(() => sayLinkNotice("pty:7", text));
    const band = screen
      .getAllByRole("alert")
      .find((n) => n.textContent?.includes(text));
    expect(band?.getAttribute("data-tone")).toBe("error");
    expect(dot()).toContain("Connected");

    fireEvent.click(
      within(band as HTMLElement).getByRole("button", { name: "Dismiss" }),
    );
    expect(bands()).toBe("");
    expect(linkNotices()).toEqual([]);
  });

  // The link coming back is exactly when the reader looks for what they typed,
  // so the band must still be there after a real drop and redial.
  it("keeps the typing band up through the link dropping and coming back", async () => {
    boot();
    await live();
    const text =
      "Typing in desktop 7 was not sent: the link was away longer than the 10s the desktop holds typing for.";
    act(() => sayLinkNotice("pty:7", text));

    const seen: string[] = [];
    const off = onLinkStatus((s) => seen.push(s));
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();
    off();

    expect([seen, bands().includes(text), linkNotices()]).toEqual([
      ["lost", "live"],
      true,
      [text],
    ]);
  });

  // A finger needs 44 pt, and one Dismiss takes down every terminal's line.
  it("offers one 44 pt Dismiss for every terminal's dropped typing", async () => {
    boot();
    await live();
    act(() => {
      sayLinkNotice("pty:3", "Typing in desktop 3 was not sent.");
      sayLinkNotice("pty:11", "Typing in desktop 11 was not sent.");
    });
    const band = screen
      .getAllByRole("alert")
      .find((n) => n.textContent?.includes("desktop 3")) as HTMLElement;
    const dismiss = within(band).getByRole("button", { name: "Dismiss" });

    expect([
      band.textContent?.includes("desktop 11"),
      within(band).getAllByRole("button").length,
      dismiss.getAttribute("data-size"),
    ]).toEqual([true, 1, "touch"]);
  });

  // A terminal the person closed is what they asked for, not a fault: it was
  // said in the red band, beside an unrelated error under one Dismiss, in
  // words that read like a loss. It is a plain report of its own.
  it("says a terminal the person closed as plain information, apart from errors", async () => {
    boot();
    await live();
    const closed = "Closed “workspace · zsh 1”.";
    const failed = "No terminal started: this device can't reach Hylla.";
    act(() => {
      sayLinkInfo("closed:4", closed);
      sayLinkNotice("nothing-started", failed);
    });

    const info = screen
      .getAllByRole("status")
      .find((n) => n.textContent?.includes(closed)) as HTMLElement;
    const error = screen
      .getAllByRole("alert")
      .find((n) => n.textContent?.includes(failed)) as HTMLElement;
    expect({
      info: info !== undefined,
      infoTone: info?.getAttribute("data-tone"),
      infoRed: /destructive/.test(info?.className ?? ""),
      inAlert: bands().includes(closed),
      errorHasIt: error?.textContent?.includes(closed),
    }).toEqual({
      info: true,
      infoTone: "info",
      infoRed: false,
      inAlert: false,
      errorHasIt: false,
    });

    // Its own Dismiss takes down only it.
    fireEvent.click(within(info).getByRole("button", { name: "Dismiss" }));
    expect([linkInfos(), linkNotices()]).toEqual([[], [failed]]);
    expect(bands()).toContain(failed);
  });

  // The whole road: the app's real launch mirror asks the computer for its
  // terminals over the real link, the answer is not a list, and the person
  // sees it said on this screen's band, never only in the console.
  it("says a terminal list it cannot read, at launch, in an alert on screen", async () => {
    desktop.sessions = { not: "a list" } as unknown as typeof desktop.sessions;
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    function MirroringApp() {
      usePhoneLaunchMirror(
        true,
        { current: [] },
        () => {},
        () => {},
        () => {},
      );
      return <Stub />;
    }
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        locked={false}
        loadApp={async () => MirroringApp}
      />,
    );
    await live();
    const band = await waitFor(() => {
      const found = screen
        .getAllByRole("alert")
        .find((n) => n.textContent?.includes(SESSIONS_UNREADABLE));
      if (found === undefined) throw new Error("no band says it");
      return found;
    });
    logged.mockRestore();
    expect({
      asked: desktop.asked.includes("remote_sessions"),
      tone: band.getAttribute("data-tone"),
      developerText: /remote_sessions|not a list/.test(band.textContent ?? ""),
    }).toEqual({ asked: true, tone: "error", developerText: false });
  });

  // The state this leg must not have: a dot reading Connected over a socket
  // that answers nothing, with no banner, no button, and every call the mounted
  // app makes hanging silently behind it. The band names it and its button is
  // the route out, standing the whole time the phone cannot check.
  it("with no alive-check bound the reconnect action recovers a desktop that went silent", async () => {
    boot(stored(NO_ALIVE));
    await unverified();
    setVisibility("hidden");
    // Suspended with the socket up, and the desktop gone behind it.
    desktop.silent = true;
    desktop.link.unreachable = true;

    act(() => setVisibility("visible"));
    await sleep(ALIVE_MS * 4);
    expect(desktop.dials).toBe(1);

    desktop.link.unreachable = false;
    desktop.silent = false;
    fireEvent.click(button(/reconnect/i) as HTMLElement);
    await waitFor(() => expect(desktop.dials).toBe(2));
    await unverified();
  });

  // `loadLinkDeclaration`'s catch produces exactly this pair, and it is the
  // worst case for a redial the phone cannot justify: a healthy link torn down
  // on one foreground, landing on Disconnected with no budget to come back.
  it("with neither bound declared a hint leaves a healthy link connected", async () => {
    const problem = STORE_DOWN;
    storeDown = true;
    boot();
    await unverified();
    const seen: string[] = [];
    const off = onLinkStatus((s) => seen.push(s));

    setVisibility("hidden");
    act(() => setVisibility("visible"));
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(ALIVE_MS * 4);

    off();
    expect(seen).toEqual([]);
    expect(desktop.dials).toBe(1);
    expect(dot()).toContain("Unverified");
    expect(button(/reconnect/i)).not.toBe(null);
    // One store failure is one cause: printing it once per half is the wall of
    // text a phone banner can least afford.
    const band = screen.getByRole("alert").textContent ?? "";
    expect(band).toContain("Auto-reconnect and link checks are both off.");
    expect(band.split(problem).length - 1).toBe(1);
  });

  // The two halves are declared apart because they fail apart: one unusable
  // redial key must not also stop the phone noticing a link that went silent.
  it("an unusable redial key does not disarm a declared alive check", async () => {
    boot(stored(NO_RETRY));
    await live();
    setVisibility("hidden");
    desktop.silent = true;

    act(() => setVisibility("visible"));

    await waitFor(() => expect(desktop.dials).toBe(2), { timeout: 2000 });
    desktop.silent = false;
    await live();
  });

  // The native side saying it could not place the cause must not become this
  // phone's fault or the network's; both would be invented.
  it("a cause the native side could not place is named as unplaced, not as the network or the phone", async () => {
    desktop.link.refuseOpen = {
      kind: "unknown",
      message: "sealed record failed: record failed to open",
    };
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "The link stopped",
      ),
    );
    expect(detail()).toContain(
      "Why: this device could not tell what went wrong.",
    );
    expect(detail()).not.toContain("could not reach the computer");
    expect(detail()).not.toContain("could not start the link");
    expect(detail()).toContain("sealed record failed");
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  it("with no declared bounds it says so up front and redials only when asked", async () => {
    boot(stored(NO_RETRY));
    await live();
    expect(screen.getByRole("alert").textContent).toContain(
      "Auto-reconnect is off: the number of retries is not set.",
    );

    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    const again = await screen.findByRole("button", { name: /try again/i });
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
    fireEvent.click(again);
    await live();
    expect(desktop.dials).toBe(2);
  });

  // Dialling here would be the phone doing the one thing the banner beside it
  // says it is not doing, on a key the user is the only one who may set.
  it("with auto-reconnect declared off, the network coming back does not dial", async () => {
    boot(stored(NO_RETRY));
    await live();
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    const banners = screen
      .getAllByRole("alert")
      .map((n) => n.textContent ?? "")
      .join(" ");
    expect(banners).toContain(
      "Auto-reconnect is off: the number of retries is not set.",
    );

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(POLICY.maxMs * 4);

    expect(desktop.dials).toBe(1);
    expect(button(/try again/i)).not.toBe(null);
  });

  // `UnsealedClose { code: 1006 }` — the radio dropping mid-handshake, which is
  // the screen-off case this leg exists for — is native `unknown`, and no state
  // the phone lands in then records what the user declared. Reading the state
  // instead of the declaration dials under the banner saying it will not.
  it("with auto-reconnect declared off, a blip after an unplaced cause does not dial either", async () => {
    desktop.link.refuseOpen = {
      kind: "unknown",
      message: "sealed record failed: record failed to open",
    };
    boot(stored(NO_RETRY));
    const banners = () =>
      screen
        .getAllByRole("alert")
        .map((n) => n.textContent ?? "")
        .join(" ");
    await waitFor(() => expect(banners()).toContain("The link stopped"));
    expect(banners()).toContain(
      "Auto-reconnect is off: the number of retries is not set.",
    );
    expect(desktop.dials).toBe(1);

    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(POLICY.maxMs * 4);

    expect(desktop.dials).toBe(1);
    expect(button(/try again/i)).not.toBe(null);
  });

  // Coming back to the front would be the phone doing the one thing the banner
  // beside it says it is not doing, on a key the user is the only one who may
  // set. The tap is the person asking, and it is one tap away.
  it("with auto-reconnect declared off, coming back to the front does not dial either", async () => {
    boot(stored(NO_RETRY));
    await live();
    act(() =>
      desktop.link.end({ kind: "error", message: "desktop went away" }),
    );
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));

    setVisibility("hidden");
    act(() => setVisibility("visible"));
    await sleep(POLICY.maxMs * 4);

    expect(desktop.dials).toBe(1);
    fireEvent.click(button(/try again/i) as HTMLElement);
    await live();
    expect(desktop.dials).toBe(2);
  });

  // A radio flaps faster than a dial settles, so the blips after the first land
  // on a dial already running behind the lost banner. Restarting it on each one
  // buys native `link_open`s that can never complete, and the certain route back
  // sits under the user's thumb the whole time.
  it("blips landing on a dial the phone is already running do not restart it", async () => {
    boot();
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Can't reach the computer",
      ),
    );
    const spent = desktop.dials;
    expect(spent).toBe(1 + POLICY.attempts);

    desktop.link.unreachable = false;
    dialMs = 300;
    for (let i = 0; i < 5; i += 1) {
      act(() => {
        window.dispatchEvent(new Event("online"));
      });
      await sleep(40);
    }

    await waitFor(() => expect(dot()).toContain("Connected"), {
      timeout: 4000,
    });
    expect(desktop.dials).toBe(spent + 1);
  });

  // The desktop's App is a whole module graph mounted inside the phone; one
  // throw in it takes the screen with it. A blank frame behind a Connected dot
  // is the worst reading of that: the link is fine and the phone says nothing.
  it("a desktop app that throws on the phone says so instead of going blank", async () => {
    function Exploding(): never {
      throw new Error("the graph view needs WebGL");
    }
    // React logs the caught error through console.error; the boundary is what
    // this asserts, not the console.
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    render(<PhoneDesktop desktop={PINNED} loadApp={async () => Exploding} />);

    const alert = await screen.findByText(/failed on this device/i);
    expect(alert.closest('[data-tone="error"]')).not.toBe(null);
    expect(bands()).toContain("the graph view needs WebGL");
    quiet.mockRestore();
  });

  // Pairing elsewhere is the way out of a desktop that will never answer. It
  // stays off the banner once a live link brought the App up this launch: the
  // banner then sits over live tabs, and a destructive button beside "Try
  // again" is the wrong one to reach for.
  it("offers pairing elsewhere only while no live link has brought the app up", async () => {
    declare(stored(NO_RETRY));
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onForget={() => {}}
      />,
    );
    await live();
    expect(await screen.findByTestId("desktop-app")).toBeTruthy();

    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));

    await waitFor(() => expect(button(/try again/i)).not.toBe(null));
    expect(button(/^pair again$/i)).toBe(null);
  });

  // The dot's panel is the only place a paired phone can unpair from. Dropping
  // it strands the user on one desktop with no screen that says otherwise.
  it("carries the way to forget the desktop in the dot's own panel", async () => {
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onForget={() => {}}
      />,
    );
    await live();

    expect(detail()).toMatch(/forget computer/i);
  });

  // A finger needs 44 pt on the glass. The dot, its panel's actions and the
  // lost band's buttons are what a dropped link leaves to tap.
  it("sizes the dot, Pause, Forget computer and the lost band's Try again for a finger", async () => {
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onForget={() => {}}
      />,
    );
    await live();
    const trigger = within(place()).getAllByRole("button")[0];
    tapDot();
    const pause = screen.getByRole("button", { name: /^pause$/i });
    const forget = screen.getByRole("button", { name: /forget computer/i });
    const sized = {
      dot: touchSized(trigger),
      pause: touchSized(pause),
      forget: touchSized(forget),
    };
    tapDot();

    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() => expect(button(/try again/i)).not.toBe(null), {
      timeout: 2000,
    });
    expect({
      ...sized,
      again: touchSized(button(/try again/i) as HTMLElement),
    }).toEqual({ dot: true, pause: true, forget: true, again: true });
  });

  it("sizes the stopped band's Pair again for a finger", async () => {
    desktop.link.unreachable = true;
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onForget={() => {}}
      />,
    );
    await waitFor(() => expect(button(/^pair again$/i)).not.toBe(null), {
      timeout: 2000,
    });
    expect(touchSized(button(/^pair again$/i) as HTMLElement)).toBe(true);
  });

  // A check belongs to the link it was asked about. The app returning to the
  // front starts one; the link can drop and be replaced while it is still
  // outstanding, and answering for the link that is gone would tear down the
  // fresh one that is working.
  // A check belongs to the link it was asked about. A drop settles every call
  // outstanding on that link, so the check answers "no" about a link that is
  // already gone — and redialling on that answer skips the backoff the user
  // declared, which is the one thing standing between a flapping radio and a
  // dial per blip.
  it("a drop does not let the check it cancelled redial ahead of the declared wait", async () => {
    const SLOW = { firstMs: 400, maxMs: 400, attempts: 3 };
    boot(
      stored({
        [RETRY_KEYS.firstMs]: SLOW.firstMs,
        [RETRY_KEYS.maxMs]: SLOW.maxMs,
        [RETRY_KEYS.attempts]: SLOW.attempts,
        // Long enough that only the drop can settle the check.
        [ALIVE_KEY]: 2000,
      }),
    );
    await live();
    const first = desktop.dials;
    const checks = () =>
      desktop.asked.filter((c) => c === "remote_sessions").length;

    // The check rides link A and is never answered.
    desktop.silent = true;
    act(() => setVisibility("visible"));
    await waitFor(() => expect(checks()).toBe(1));

    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));
    desktop.silent = false;

    // Well inside the declared wait: the cancelled check must not have dialled.
    await sleep(150);
    expect(desktop.dials).toBe(first);

    await waitFor(() => expect(desktop.dials).toBe(first + 1), {
      timeout: 2000,
    });
    await live();
  });
});

// A status word is a claim about what the phone is doing right now. "Connecting"
// and "Reconnecting" claim a dial or a scheduled redial; a held link has
// neither, and a screen that reports a reconnection nobody is running leaves the
// user waiting on work that will never finish.
describe("a held link says what is true, and what to do about it", () => {
  const UNLOCK = "Unlock this device to connect.";
  const DIALLING = "Connecting to the computer…";

  it("offers both exits while waiting for a saved computer to answer", async () => {
    const release = holdDials();
    const pair = vi.fn();
    const forget = vi.fn();
    try {
      render(
        <PhoneDesktop
          desktop={PINNED}
          onPairAgain={pair}
          onForget={forget}
          loadApp={async () => Stub}
        />,
      );
      await screen.findByText(DIALLING);
      fireEvent.click(screen.getByRole("button", { name: "Pair again" }));
      expect(pair).toHaveBeenCalled();
      expect(forget).not.toHaveBeenCalled();
      fireEvent.click(
        screen.getByRole("button", { name: "Forget this computer" }),
      );
      expect(forget).toHaveBeenCalled();
    } finally {
      release();
    }
  });

  it("does not blame an admitted computer while its app is loading", async () => {
    vi.useFakeTimers();
    const view = render(
      <PhoneDesktop desktop={PINNED} loadApp={() => new Promise(() => {})} />,
    );
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(4000);
      });
      expect(desktop.link.live).toBe(true);
      expect(screen.queryByText(/may have removed this device/i)).toBeNull();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  });

  it("explains a slow reply without claiming the saved pairing is invalid", async () => {
    vi.useFakeTimers();
    const release = holdDials();
    const view = render(phone(false));
    const hint = /may not be listening, or it may have removed this device/i;
    try {
      expect(screen.queryByText(hint)).toBeNull();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(4000);
      });
      expect(screen.getByText(hint)).toBeTruthy();
    } finally {
      view.unmount();
      await act(async () => {
        release();
        await vi.advanceTimersByTimeAsync(0);
      });
      vi.useRealTimers();
    }
  });

  it("a phone held by its lock says it is locked, not that it is connecting", async () => {
    render(phone(true));

    await waitFor(() => expect(dot()).toContain("Locked"));
    expect(dot()).not.toContain("Connecting");
    expect(dotTone()).toBe("off");
    // The lock is the way out and the screen names it, since no button here
    // can turn one.
    expect(screen.getByText(UNLOCK)).toBeTruthy();
    expect(screen.queryByText(DIALLING)).toBe(null);
    expect(desktop.dials).toBe(0);
    expect(detail()).toContain(UNLOCK);
  });

  // The lock lands on a phone that has been connected, so the old shape reached
  // for "Reconnecting" — the word for a dial in flight or one on a timer.
  it("a lock landing under a live link claims no reconnection", async () => {
    const view = boot();
    await live();
    act(() => view.rerender(phone(true)));
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));

    await waitFor(() => expect(dot()).toContain("Locked"));
    expect(dot()).not.toContain("Reconnecting");
    expect(dotTone()).toBe("off");
    // Past every declared attempt: nothing dialled, which is what the word owes.
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
    expect(dot()).toContain("Locked");
    expect(detail()).toContain(UNLOCK);
  });

  // The same shape one state over: the user's own hold runs no dial either.
  it("a link the user held says it is on hold, not that it is connecting", async () => {
    const release = holdDials();
    boot();
    await waitFor(() => expect(screen.getByText(DIALLING)).toBeTruthy());

    tapDot();
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));

    await waitFor(() => expect(dot()).toContain("Paused"));
    expect(screen.queryByText(DIALLING)).toBe(null);
    expect(screen.getByText(/on hold/i)).toBeTruthy();
    release();
  });
});

/**
 * A terminal that says it is not live offers Reconnect (`MirrorNotLive`),
 * which asks this screen to dial. It is a person's word, as the band's own
 * button is, so it dials at once and hands back the declared budget. On a link
 * the user holds it lifts the hold, as Resume does. It never dials a phone that
 * is locked: a dial does not get a phone out of its lock.
 */
describe("cold locked startup", () => {
  it("starts exactly one dial when the mounted phone unlocks", async () => {
    declare();
    const view = render(phone(true));
    await sleep(POLICY.maxMs * 2);
    expect(desktop.dials).toBe(0);
    view.rerender(phone(false));
    await live();
    expect(desktop.dials).toBe(1);
    view.rerender(phone(false));
    await sleep(POLICY.maxMs * 2);
    expect(desktop.dials).toBe(1);
  });
});

describe("a terminal's Reconnect", () => {
  // The spec above leaves a slow dial in flight, and the one IPC handler
  // answers it from whichever desktop is current: it would open, then close,
  // a link on this spec's desktop. It is let land first, on one thrown away.
  beforeEach(async () => {
    await sleep(250);
    desktop = new FakeDesktop();
  });

  /** A link the phone has given up on: every declared attempt spent. */
  async function givenUp(): Promise<number> {
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(expectStopped, {
      timeout: 2000,
    });
    expect(desktop.dials).toBe(1 + POLICY.attempts);
    // Reachable again: a dial that is made now gets through.
    desktop.link.unreachable = false;
    return desktop.dials;
  }

  it("dials a link the phone gave up on", async () => {
    boot();
    const spent = await givenUp();
    act(() => requestRedial());
    await waitFor(() => expect(desktop.dials).toBe(spent + 1));
    await live();
  });

  // The tap is the person lifting their own hold: a Reconnect that did
  // nothing while the dot said Paused left them no way to tell why.
  it("resumes a link the user holds, and dials it", async () => {
    boot();
    const spent = await givenUp();
    tapDot();
    fireEvent.click(screen.getByRole("button", { name: /^pause$/i }));
    await waitFor(() => expect(dot()).toContain("Paused"));

    act(() => requestRedial());
    await waitFor(() => expect(desktop.dials).toBe(spent + 1));
    await live();
    expect(dot()).not.toContain("Paused");
  });

  it("dials nothing while the phone is locked", async () => {
    const view = boot();
    const spent = await givenUp();
    act(() => view.rerender(phone(true)));
    const before = [dot(), bands()];

    act(() => requestRedial());
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(spent);
    // Nothing on screen moved either: the ask was not taken up at all.
    expect([dot(), bands()]).toEqual(before);
  });
});

// A connected phone shows no Connected strip; the link,
// its key, Pause and Forget are in the sidebar; a drop is one band with Try
// again, said once.
describe("nothing over the screen while connected (B3)", () => {
  it("shows no strip over the app while the link is up; the sidebar holds its key, Pause and Forget", async () => {
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        loadApp={async () => Stub}
        onForget={() => {}}
      />,
    );
    await live();
    expect(await screen.findByTestId("desktop-app")).toBeTruthy();
    expect(document.querySelector("[data-link-row]")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    // The one place that says it is the sidebar's section, inside the app.
    const section = screen.getByTestId("phone-drawer-link");
    expect(section.closest('[data-testid="desktop-app"]')).not.toBeNull();
    expect(section.textContent).toContain("Connected");
    const panel = detail();
    expect(panel).toContain(PINNED.fingerprint);
    expect(screen.getByRole("button", { name: /^pause$/i })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: /forget computer/i }),
    ).toBeTruthy();
  });

  it("says a drop once, in one band that carries the dot and Try again, and the terminal stays quiet meanwhile", async () => {
    boot();
    await live();
    expect(linkBandShown()).toBe(false);
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "no signal" }));
    await waitFor(() => expect(button(/try again/i)).not.toBe(null));

    const alerts = screen.getAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0].textContent).toContain("Can't reach the computer");
    // Said once: no row over the band saying Disconnected as well.
    expect(document.querySelector("[data-link-row]")).toBeNull();
    // A terminal's own Reconnect stands down while the band shows.
    expect(linkBandShown()).toBe(true);
    // The band's words are its dot: a tap opens the same detail in place.
    expect(detail()).toContain(
      "Why: this device could not reach the computer. If this computer removed this device, pair again.",
    );

    desktop.link.unreachable = false;
    fireEvent.click(button(/try again/i) as HTMLElement);
    await live();
    expect(linkBandShown()).toBe(false);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(document.querySelector("[data-link-row]")).toBeNull();
  });
});

// The specs above read these answers, so a stand-in that answered a bug as the
// routine `not-open` would hide a webview that stopped naming real links.
describe("the native stand-in answers a send's link id as link_commands.rs does", () => {
  const open = async () =>
    (
      await phoneInvoke<{ link_id: string }>("link_open", {
        path: "/rpc",
        channel: new Channel<unknown>(() => {}),
      })
    ).link_id;
  const sendNaming = (id: string) =>
    phoneInvoke("link_send", Uint8Array.from([1]), {
      headers: { [LINK_ID_HEADER]: id },
    });

  beforeEach(() => {
    // These frames are not the desktop's protocol, and no desktop reads them.
    desktop.link.onSend = null;
  });

  it("with no link open, an id never minted is a bad link id", async () => {
    for (const id of ["not-a-link", "0"]) {
      await expect(sendNaming(id), id).rejects.toEqual(BAD_LINK_ID);
    }
  });

  it("a malformed or never-opened id is a bad link id and never reaches the live link", async () => {
    await open();
    const live = await open();
    expect(live, "setup: the cases below name this id").toBe("1");

    for (const id of ["", "not-a-link", "-1", "+1", "01", "2", "999"]) {
      await expect(sendNaming(id), `id ${id}`).rejects.toEqual(BAD_LINK_ID);
    }
    expect(desktop.link.sent).toEqual([]);

    await sendNaming(live);
    expect(desktop.link.sent).toHaveLength(1);
  });

  it("a replaced link and an abandoned link are not open, not a bad link id", async () => {
    const replaced = await open();
    const abandoned = await open();

    await expect(sendNaming(replaced)).rejects.toEqual(NOT_OPEN);

    // Direct, since the shim's routing of `link_abandon` is its own spec.
    desktop.link.handle("link_abandon", { linkId: abandoned });
    await expect(sendNaming(abandoned)).rejects.toEqual(NOT_OPEN);
    expect(desktop.link.sent).toEqual([]);
  });

  it("the lock answers before the id is read", async () => {
    await open();
    desktop.link.lock = { locked: true, enabled: true };
    for (const id of ["0", "999", "not-a-link"]) {
      await expect(sendNaming(id), id).rejects.toEqual(LOCKED);
    }
  });
});

describe("the fastest network wins, and a change of network switches", () => {
  it("the dot says which network the link runs over, in plain words", async () => {
    desktop.link.route = "lan";
    boot();
    await waitFor(() => expect(dot()).toContain("Connected · Wi-Fi"));
    expect(detail()).toContain("On your home Wi-Fi.");

    desktop.link.route = "tailscale";
    act(() => desktop.link.end({ kind: "error", message: "left home" }));
    await waitFor(() => expect(dot()).toContain("Connected · Tailscale"));
  });

  it("each link pins where the desktop now lists this device, and a desktop that lists nothing changes nothing", async () => {
    desktop.routes = ["192.168.1.20:4953", "100.64.0.9:4953"];
    boot();
    await live();
    await waitFor(() =>
      expect(desktop.link.repins).toEqual([
        ["192.168.1.20:4953", "100.64.0.9:4953"],
      ]),
    );
    expect(desktop.linkCalls.map((c) => c.cmd)).toContain("rpc_routes");

    desktop.routes = [];
    act(() => desktop.link.end({ kind: "error", message: "drop" }));
    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();
    await sleep(20);
    expect(desktop.link.repins).toHaveLength(1);
  });

  it("leaving Wi-Fi redials at once, with no tap and no band", async () => {
    boot();
    await live();
    await sleep(PATH_MS * 3);
    expect(desktop.dials).toBe(1);

    desktop.link.path = "192.168.1.20:4953 from 10.20.30.40";
    await waitFor(() => expect(desktop.dials).toBe(2));
    await live();
    expect(screen.queryByRole("alert")).toBe(null);
    // Settled on the new network: no further redial while it stays.
    await sleep(PATH_MS * 4);
    expect(desktop.dials).toBe(2);
  });

  it("a network change while redialling dials at once, without waiting out the backoff", async () => {
    boot(stored({ [RETRY_KEYS.firstMs]: 5_000, [RETRY_KEYS.maxMs]: 5_000 }));
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));
    await waitFor(() => expect(dot()).toContain("Reconnecting"));
    const waiting = desktop.dials;

    desktop.link.unreachable = false;
    desktop.link.path = "100.64.0.9:4953 from 100.101.102.103";
    await live();
    expect(desktop.dials).toBe(waiting + 1);
  });

  it("a phone that cannot read its networks says switching is off, in words", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    desktop.link.refusePath = {
      kind: "not-paired",
      message: "no desktop is paired",
    };
    boot();
    await live();
    await waitFor(() =>
      expect(bandTexts().join(" ")).toContain(
        "Switching between Wi-Fi and Tailscale is off: no desktop is paired.",
      ),
    );
  });

  it("an undeclared network check says so in words, never by its key", async () => {
    boot(stored({ [PATH_KEY]: undefined }));
    await live();
    const said = bandTexts().join(" ");
    expect(said).toContain(
      "Switching between Wi-Fi and Tailscale is off: the time between network checks is not set.",
    );
    expect(RAW_KEY.test(said)).toBe(false);
  });
});

/**
 * The device's own light/dark switch, as the webview reports it: `flip` is
 * the person switching in Control Centre, heard by every listener.
 */
function switchableSystem(dark: boolean) {
  const state = { dark };
  // Each listener with its query, handed the event the webview sends.
  type Heard = (e: { matches: boolean; media: string }) => void;
  const heard = new Map<Heard, string>();
  const answer = (query: string) =>
    query.includes("dark") ? state.dark : false;
  vi.stubGlobal("matchMedia", (query: string) => ({
    get matches() {
      return answer(query);
    },
    media: query,
    addEventListener: (_: string, fn: Heard) => heard.set(fn, query),
    removeEventListener: (_: string, fn: Heard) => heard.delete(fn),
  }));
  const kept = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => kept.get(k) ?? null,
    setItem: (k: string, v: string) => void kept.set(k, v),
    removeItem: (k: string) => void kept.delete(k),
    clear: () => kept.clear(),
  });
  return (next: boolean) => {
    state.dark = next;
    for (const [fn, media] of [...heard]) fn({ matches: answer(media), media });
  };
}

const painted = () =>
  ["dark", "light"].filter((m) =>
    document.documentElement.classList.contains(m),
  );

// The screens before the app draw with nothing else following the device:
// painted once, a lock or pair screen stays dark under a light status bar,
// whose black clock then sits on black.
describe("the screen before the app follows the device's light and dark", () => {
  beforeEach(() => {
    document.documentElement.className = "";
    document.documentElement.removeAttribute("style");
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    document.documentElement.className = "";
    document.documentElement.removeAttribute("style");
  });

  it("repaints on a switch while no app is up, both ways", async () => {
    const flip = switchableSystem(true);
    declare();
    // The app never arrives: this is the screen before it.
    render(
      <PhoneDesktop
        desktop={PINNED}
        removed
        loadApp={() => new Promise(() => {})}
      />,
    );
    await waitFor(() => expect(painted()).toEqual(["dark"]));
    expect(screen.queryByTestId("desktop-app")).toBeNull();

    act(() => flip(false));
    const toLight = painted();
    act(() => flip(true));
    expect({ toLight, back: painted() }).toEqual({
      toLight: ["light"],
      back: ["dark"],
    });
  });

  it("leaves a switch to the app once the app is up", async () => {
    const flip = switchableSystem(true);
    boot();
    await live();
    await screen.findByTestId("desktop-app");
    expect(painted()).toEqual(["dark"]);
    // The stand-in app follows nothing, so a repaint here is the screen's own.
    act(() => flip(false));
    expect(painted()).toEqual(["dark"]);
  });
});

describe("a board change on a live link", () => {
  /** A board of one card, as the desktop's light list carries it. */
  function boardOf(title: string, touched: number): KanbanBoard {
    const card: KanbanFreeCard = {
      id: "hylla.work@main/card/k",
      title,
      column: "todo",
      branch: null,
      body: "",
      attachments: [],
      version: `v${touched}`,
      author: "orchestrator",
      created_seq: 1,
      topped_seq: 1,
      updated_seq: touched,
      touched_seq: touched,
      comments: [],
      questions: [],
      outcomes: [],
      thread_held: false,
    };
    return {
      columns: [{ name: "todo", position: 0 }],
      runs: [],
      cards: [],
      free_cards: [card],
    } as KanbanBoard;
  }

  /** The app as far as the board goes: one reader polling over the link. */
  function BoardApp() {
    const [client] = useState(() =>
      createHyllaClient({ transport: { kind: "tauri" } }),
    );
    const read = useKanbanBoard(client, PATH_MS);
    return (
      <div data-testid="desktop-app">
        <PhoneLinkSection />
        <p data-testid="board">
          {read.board?.free_cards.map((c) => c.title).join(",")}
        </p>
      </div>
    );
  }

  it("polls and reads a change over the same link, and dials nothing", async () => {
    let mark = 1;
    let board = boardOf("First", 1);
    desktop.board = (cmd, args) => {
      if (cmd === "hylla_kanban_board_mark") return { mark: String(mark) };
      const answer = answerBoardRead(cmd, args, board);
      return answer === NOT_A_BOARD_READ ? undefined : answer;
    };
    declare();
    render(
      <PhoneDesktop
        desktop={PINNED}
        locked={false}
        loadApp={async () => BoardApp}
      />,
    );
    await live();
    await waitFor(() =>
      expect(screen.getByTestId("board").textContent).toBe("First"),
    );
    const dials = dialsAsked();
    const marks = () =>
      desktop.asked.filter((c) => c === "hylla_kanban_board_mark").length;
    const polled = marks();

    board = boardOf("Second", 2);
    mark = 2;
    await waitFor(() =>
      expect(screen.getByTestId("board").textContent).toBe("Second"),
    );
    await sleep(PATH_MS * 6);

    expect(marks()).toBeGreaterThan(polled);
    expect(dialsAsked()).toBe(dials);
    expect(desktop.dials).toBe(1);
    expect(
      desktop.linkCalls.filter((c) => c.cmd === "rpc_routes").length,
      "a second link came up",
    ).toBe(1);
    expect(desktop.link.abandons).toEqual([]);
    expect(linkStatus()).toBe("live");
    expect(dot()).toContain("Connected");
  });
});
