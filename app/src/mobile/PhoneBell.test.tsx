// @vitest-environment jsdom

/**
 * The bell on the phone, through the phone's own link: its native commands are
 * the boundary (`FakeNativeLink`) and the desktop answers behind it
 * (`FakeDesktop`). iOS kills the socket while the app is in the background, so
 * the bell's read on coming back runs over a dead link, or before the new one
 * is up. The banners say the link is coming back; the bell says nothing more,
 * and reads the list once the link is live.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { FakeDesktop } from "@/lib/remote/fakeDesktop.test-support";
import { linkPanel, linkStatus, requestRedial } from "@/lib/remote/linkStatus";
import { openNativeLink } from "@/lib/remote/nativeLink";
import { decodeDesktopFrame, decodePhoneFrame } from "@/lib/remote/rpcFrames";
import { bellSettled, useAgentStore } from "@/modules/agents/store/agentStore";
import { BellBridge } from "@/modules/notices/BellBridge";
import { forgetDesktopName } from "@/modules/terminal/lib/desktopName";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DialOptions } from "./desktopLink";
import { PhoneDesktop } from "./PhoneDesktop";
import { mockPhoneShell, PHONE_STORE } from "./phoneShell.test-support";
import { ALIVE_KEY, RETRY_KEYS } from "./reconnect";

const PINNED = { host: "127.0.0.1:4953", fingerprint: "ab12-cd34" };

/** Small, so a whole redial runs in real time inside one spec. */
const STORE: Record<string, unknown> = {
  [RETRY_KEYS.firstMs]: 20,
  [RETRY_KEYS.maxMs]: 40,
  [RETRY_KEYS.attempts]: 3,
  [ALIVE_KEY]: 150,
};

/** The native link's own words for the socket iOS killed in the background. */
const BROKEN_PIPE = {
  kind: "error",
  message: "websocket failed: IO error: Broken pipe (os error 32)",
} as const;

const NOTICE = {
  id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e001",
  source: "terminal",
  agent: "claude",
  kind: "attention",
  tabId: 2,
  leafId: 5,
  session: 41,
  shellPid: 9001,
  title: null,
  questionId: null,
  origin: "the-desktop-page",
  at: "2026-10-11T11:00:00Z",
  read: false,
};

let desktop: FakeDesktop;
let toastError: ReturnType<typeof vi.spyOn>;
let heldOpen: Promise<void> | null = null;
let openWaiting = false;
let onHeldOpen: (() => void) | null = null;
let omitLinkIdentity = false;
let rejectOpenWithNull = false;
let channel: number | null = null;
let channelEvents: unknown[] = [];

/** The desktop's App, as far as the bell goes: the bridge that keeps it read. */
function Stub() {
  return (
    <div data-testid="desktop-app">
      <BellBridge />
    </div>
  );
}

function boot(dialOptions?: DialOptions) {
  return render(
    <PhoneDesktop
      desktop={PINNED}
      locked={false}
      loadApp={async () => Stub}
      dialOptions={dialOptions}
    />,
  );
}

function setVisibility(state: DocumentVisibilityState): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

const asked = (cmd: string) => desktop.asked.filter((c) => c === cmd).length;
const shown = () => useAgentStore.getState().notifications;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/**
 * How long a wait may take that rides on a redial and a list read in real
 * time: the default second is too short for a busy machine, and a slow pass
 * costs nothing when it passes early.
 */
const BUSY = { timeout: 5000 };

async function live(): Promise<void> {
  await waitFor(() => expect(linkStatus()).toBe("live"), BUSY);
}

/** What the person was told, every toast so far. */
const toldErrors = () =>
  toastError.mock.calls.map((c: unknown[]) => String(c[0]));

beforeEach(() => {
  desktop = new FakeDesktop();
  heldOpen = null;
  openWaiting = false;
  onHeldOpen = null;
  omitLinkIdentity = false;
  rejectOpenWithNull = false;
  channel = null;
  channelEvents = [];
  const deliver = desktop.link.deliver.bind(desktop.link);
  vi.spyOn(desktop.link, "deliver").mockImplementation((bytes) => {
    const reply = decodeDesktopFrame(bytes, desktop.link.maxFrame);
    if (reply.kind === "OK_JSON" && Array.isArray(reply.value)) {
      channelEvents.push({
        kind: "reply",
        channel,
        id: reply.id,
        length: reply.value.length,
        live: desktop.link.live,
      });
    }
    deliver(bytes);
  });
  desktop.bell = [{ ...NOTICE }];
  useAgentStore.setState({ notifications: [], notificationsBarred: false });
  // WKWebView keeps a held bell change in localStorage; jsdom here has none.
  stubDraftStorage();
  toastError = vi.spyOn(toast, "error");
  vi.spyOn(console, "warn").mockImplementation(() => {});
  mockPhoneShell({
    files: { [PHONE_STORE]: { ...STORE } },
    answer: (cmd, args) => {
      if (cmd === "push_device_token") {
        return Promise.reject({
          kind: "unsupported",
          message: "not an iPhone",
        });
      }
      if (cmd === "link_open") {
        channel = (args as { channel: { id: number } }).channel.id;
        channelEvents.push({ kind: "open", channel });
      }
      if (cmd === "link_close") {
        channelEvents.push({ kind: "close", channel, requested: args });
      }
      if (cmd === "link_send") {
        const call = decodePhoneFrame(
          args as Uint8Array,
          desktop.link.maxFrame,
        );
        if (call.cmd === "hylla_bell_list") {
          channelEvents.push({
            kind: "list",
            channel,
            id: call.id,
            live: desktop.link.live,
          });
        }
      }
      if (cmd === "link_open" && rejectOpenWithNull)
        return Promise.reject(null);
      if (cmd === "link_open" && omitLinkIdentity) {
        desktop.link.handle(cmd, args);
        return { max_frame: desktop.link.maxFrame };
      }
      if (cmd === "link_open" && heldOpen !== null) {
        openWaiting = true;
        const pending = heldOpen;
        onHeldOpen?.();
        return pending.then(() => desktop.link.handle(cmd, args));
      }
      return desktop.link.handle(cmd, args);
    },
  });
});

afterEach(async ({ task }) => {
  if (task.result?.state === "fail")
    console.error("phone bell failure diagnostic", {
      link: linkStatus(),
      asked: desktop.asked,
      dials: desktop.dials,
      nativeCalls: desktop.link.calls,
      channelEvents,
      heldCommands: [...desktop.holds],
      keptNotices: desktop.bell.map((notice) => notice.id),
      notices: shown().map((notice) => notice.id),
      told: toldErrors(),
      visible: document.visibilityState,
    });
  cleanup();
  await sleep(20);
  await bellSettled();
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  delete (document as { visibilityState?: unknown }).visibilityState;
});

describe("the phone's bell across a dropped link", { timeout: 20_000 }, () => {
  it("a read the dead link swallowed says nothing, and the list loads once the link is back", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown().map((n) => n.id)).toEqual([NOTICE.id]));

    // Back from the background over the socket iOS killed: the read goes out
    // and nothing answers it.
    desktop.silent = true;
    const before = asked("hylla_bell_list");
    act(() => setVisibility("visible"));
    await waitFor(() =>
      expect(asked("hylla_bell_list")).toBeGreaterThan(before),
    );
    desktop.bell.push({
      ...NOTICE,
      id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e002",
    });
    act(() => desktop.link.end(BROKEN_PIPE));
    desktop.silent = false;

    await live();
    await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
    expect(toldErrors()).toEqual([]);
  });

  it("a read before the new link is up says nothing, and the list loads once it is", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));

    desktop.link.unreachable = true;
    act(() => desktop.link.end(BROKEN_PIPE));
    await waitFor(() => expect(linkStatus()).not.toBe("live"));
    act(() => setVisibility("visible"));
    await sleep(60);
    desktop.link.unreachable = false;
    desktop.bell.push({
      ...NOTICE,
      id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e003",
    });

    // A redial the person asks for, as the band's Try again does once the
    // declared redials are spent.
    act(() => setVisibility("visible"));
    await live();
    await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
    expect(toldErrors()).toEqual([]);
  });

  it("a visibility read during a held reconnect loads the current list when the dial completes", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));

    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    try {
      act(() => desktop.link.end(BROKEN_PIPE));
      await waitFor(() => expect(openWaiting).toBe(true));
      act(() => setVisibility("visible"));
      desktop.bell.push({
        ...NOTICE,
        id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e004",
      });
      heldOpen = null;
      await act(async () => {
        release();
      });
      await live();
      await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
      expect(toldErrors()).toEqual([]);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("a list reply held on the old link cannot hide a new notice after reconnect", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));

    desktop.holds.add("hylla_bell_list");
    const before = asked("hylla_bell_list");
    act(() => setVisibility("visible"));
    await waitFor(() =>
      expect(asked("hylla_bell_list")).toBeGreaterThan(before),
    );
    desktop.bell.push({
      ...NOTICE,
      id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e005",
    });
    desktop.holds.delete("hylla_bell_list");
    act(() => desktop.link.end(BROKEN_PIPE));
    await live();
    await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
    expect(toldErrors()).toEqual([]);
  });

  it("pause cancels the exact pending retry timer", async () => {
    boot();
    await live();
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    const realTimeout = globalThis.setTimeout;
    const schedule = vi.spyOn(globalThis, "setTimeout").mockImplementation(((
      callback: () => void,
      ms?: number,
      ...args: unknown[]
    ) => {
      if (ms === STORE[RETRY_KEYS.firstMs] && retryTimer === undefined) {
        retryTimer = realTimeout(() => {}, 60_000);
        return retryTimer;
      }
      return realTimeout(callback, ms, ...args);
    }) as typeof setTimeout);
    const clear = vi.spyOn(globalThis, "clearTimeout");
    try {
      act(() => desktop.link.end(BROKEN_PIPE));
      await waitFor(() => expect(retryTimer).toBeDefined());
      const pause = linkPanel()?.actions.find((item) => item.label === "Pause");
      if (pause === undefined) throw new Error("Pause action is unavailable");
      act(() => pause.onClick());
      expect(clear).toHaveBeenCalledWith(retryTimer);
    } finally {
      if (retryTimer !== undefined) clearTimeout(retryTimer);
      schedule.mockRestore();
    }
  });

  it("a wake in the retry timer's render gap keeps the new bell link open", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));

    let retry: (() => void) | undefined;
    const realTimeout = globalThis.setTimeout;
    const timers = vi.spyOn(globalThis, "setTimeout").mockImplementation(((
      callback: () => void,
      ms?: number,
      ...args: unknown[]
    ) => {
      if (ms === STORE[RETRY_KEYS.firstMs] && retry === undefined) {
        retry = callback;
        return realTimeout(() => {}, 0);
      }
      return realTimeout(callback, ms, ...args);
    }) as typeof setTimeout);
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    try {
      act(() => desktop.link.end(BROKEN_PIPE));
      await waitFor(() => expect(retry).toBeTypeOf("function"));
      const dials = desktop.dials;
      desktop.bell.push({
        ...NOTICE,
        id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e006",
      });
      act(() => {
        if (retry === undefined)
          throw new Error("retry timer was not captured");
        retry();
        setVisibility("visible");
      });
      await waitFor(() => expect(openWaiting).toBe(true));
      heldOpen = null;
      await act(async () => {
        release();
      });
      await live();
      await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
      expect(desktop.dials - dials).toBe(1);
      expect(desktop.link.live).toBe(true);
    } finally {
      heldOpen = null;
      release();
      timers.mockRestore();
    }
  });

  it("a wake delivered as the held native retry starts preserves its channel", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    let wakes = 0;
    onHeldOpen = () => {
      onHeldOpen = null;
      wakes += 1;
      setVisibility("visible");
      release();
    };
    const dials = desktop.dials;
    desktop.bell.push({
      ...NOTICE,
      id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e007",
    });
    try {
      act(() => desktop.link.end(BROKEN_PIPE));
      await waitFor(() => expect(wakes).toBe(1));
      await live();
      await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
      expect(desktop.dials - dials).toBe(1);
      expect(desktop.link.live).toBe(true);
    } finally {
      onHeldOpen = null;
      heldOpen = null;
      release();
    }
  });

  it("a wake inside the retry socket open cannot close the superseding channel", async () => {
    let opens = 0;
    boot({
      openLink: (path) => {
        const socket = openNativeLink(path);
        opens += 1;
        if (opens === 2) setVisibility("visible");
        return socket;
      },
    });
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    desktop.bell.push({
      ...NOTICE,
      id: "0b6f7a52-3f0e-4d43-9d1c-4c3f6ad7e008",
    });
    try {
      act(() => desktop.link.end(BROKEN_PIPE));
      await waitFor(() => expect(openWaiting).toBe(true));
      heldOpen = null;
      await act(async () => {
        release();
      });
      await live();
      await waitFor(() => expect(shown()).toHaveLength(2), BUSY);
      expect(desktop.link.live).toBe(true);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("terminal Reconnect while a native dial is held does not open another link", async () => {
    let opens = 0;
    boot({
      openLink: (path) => {
        opens += 1;
        return openNativeLink(path);
      },
    });
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    try {
      act(() => desktop.link.end(BROKEN_PIPE));
      await waitFor(() => expect(openWaiting).toBe(true));
      expect(opens).toBe(2);
      await act(async () => {
        requestRedial();
      });
      expect(opens).toBe(2);
    } finally {
      heldOpen = null;
      await act(async () => {
        release();
      });
    }
  });

  it("Reconnect during the last redial cannot restart the spent retry budget", async () => {
    const { phoneStore } = await import("./phoneStore");
    await phoneStore().set(RETRY_KEYS.firstMs, 100);
    await phoneStore().set(RETRY_KEYS.maxMs, 100);
    await phoneStore().set(RETRY_KEYS.attempts, 3);
    let slow = false;
    let opens = 0;
    boot({
      openLink: (path) => {
        opens += 1;
        if (!slow) return openNativeLink(path);
        const socket = openNativeLink(path);
        const listen = socket.addEventListener.bind(socket);
        socket.addEventListener = ((kind, callback) => {
          if (kind !== "close") return listen(kind, callback);
          return listen(kind, (event) => {
            setTimeout(() => callback(event), 150);
          });
        }) as typeof socket.addEventListener;
        return socket;
      },
    });
    await live();
    const initial = opens;
    slow = true;
    desktop.link.unreachable = true;
    act(() => desktop.link.end(BROKEN_PIPE));
    await waitFor(() => expect(opens).toBe(initial + 3), BUSY);
    act(() => requestRedial());
    await waitFor(
      () =>
        expect(linkPanel()?.actions.some((a) => a.label === "Pause")).toBe(
          true,
        ),
      BUSY,
    );
    await sleep(700);
    expect(opens).toBe(initial + 3);
  });

  it("a stale local-network refusal cannot add a warning after Pause", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    desktop.link.refuseOpen = {
      kind: "unreachable",
      hint: "local-network",
      message: "LAN permission denied",
    };
    const view = boot();
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      const pause = linkPanel()?.actions.find((a) => a.label === "Pause");
      if (pause === undefined) throw new Error("Pause action is unavailable");
      act(() => pause.onClick());
      heldOpen = null;
      await act(async () => {
        release();
      });
      await sleep(50);
      expect(linkPanel()?.label).toBe("Paused");
      expect(view.container.textContent).not.toContain("Local Network");
      expect(linkPanel()?.detail.join("\n")).not.toContain("Local Network");
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("a null open rejection leaves connecting and offers recovery", async () => {
    boot({
      openLink: () => {
        throw null;
      },
    });
    await waitFor(
      () => expect(linkPanel()?.detail.join("\n")).toContain("null"),
      BUSY,
    );
    await waitFor(() => expect(linkStatus()).toBe("lost"), BUSY);
  });

  it("a null native rejection leaves connecting and offers recovery", async () => {
    rejectOpenWithNull = true;
    boot();
    await waitFor(
      () => expect(linkPanel()?.detail.join("\n")).toContain("null"),
      BUSY,
    );
    await waitFor(() => expect(linkStatus()).toBe("lost"), BUSY);
  });

  it("a locked first mount dials exactly once after unlock", async () => {
    const phone = (locked: boolean) => (
      <PhoneDesktop
        desktop={PINNED}
        locked={locked}
        loadApp={async () => Stub}
      />
    );
    const view = render(phone(true));
    await waitFor(() => expect(linkPanel()?.label).toBe("Locked"));
    expect(desktop.dials).toBe(0);
    view.rerender(phone(false));
    await live();
    expect(desktop.dials).toBe(1);
  });

  it("a setup rejection releases the dial mark so terminal Reconnect can recover", async () => {
    let loads = 0;
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    render(
      <PhoneDesktop
        desktop={PINNED}
        locked={false}
        loadApp={async () => {
          loads += 1;
          if (loads === 1) throw new Error("held app setup failed");
          return Stub;
        }}
      />,
    );
    await waitFor(() => expect(loads).toBeGreaterThan(1), BUSY);
    await waitFor(() => expect(shown()).toHaveLength(1), BUSY);
    const before = desktop.dials;
    act(() => requestRedial());
    await waitFor(() => expect(desktop.dials).toBe(before + 1), BUSY);
    await live();
    quiet.mockRestore();
  });

  it("unlock after a held dial cleanup can open a replacement", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    const view = boot();
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      heldOpen = null;
      await act(async () => {
        release();
      });
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      await live();
      await waitFor(() => expect(shown()).toHaveLength(1), BUSY);
      expect(desktop.link.live).toBe(true);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("pause cleanup releases the dial mark when Resume runs while locked", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    const view = boot();
    const pick = (label: string) => {
      const action = linkPanel()?.actions.find((item) => item.label === label);
      expect(action, `${label} action is available`).toBeDefined();
      if (action === undefined)
        throw new Error(`${label} action is unavailable`);
      action.onClick();
    };
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      act(() => pick("Pause"));
      await waitFor(() =>
        expect(
          linkPanel()?.actions.some((item) => item.label === "Resume"),
        ).toBe(true),
      );
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      act(() => pick("Resume"));
      heldOpen = null;
      await act(async () => {
        release();
      });
      const before = desktop.dials;
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      await waitFor(() => expect(desktop.dials).toBe(before + 1), BUSY);
      await live();
      await waitFor(() => expect(shown()).toHaveLength(1), BUSY);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("pause cleanup does not lend an earlier unlock to a replacement dial", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    const view = boot();
    const pick = (label: string) => {
      const action = linkPanel()?.actions.find((item) => item.label === label);
      if (action === undefined)
        throw new Error(`${label} action is unavailable`);
      action.onClick();
    };
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      act(() => pick("Pause"));
      await waitFor(() =>
        expect(
          linkPanel()?.actions.some((item) => item.label === "Resume"),
        ).toBe(true),
      );
      heldOpen = null;
      await act(async () => {
        release();
      });
      const before = desktop.dials;
      desktop.link.refuseOpen = {
        kind: "locked",
        message: "replacement refused without a new unlock",
      };
      act(() => pick("Resume"));
      await waitFor(
        () =>
          expect(linkPanel()?.detail.join("\n")).toContain(
            "replacement refused without a new unlock",
          ),
        BUSY,
      );
      await sleep(200);
      expect(desktop.dials).toBe(before + 1);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("unlock during a dial recovers when that old dial reports a late lock refusal", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    desktop.link.refuseOpen = {
      kind: "locked",
      message: "the phone was locked during this dial",
    };
    const view = boot();
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      heldOpen = null;
      await act(async () => {
        release();
      });
      await waitFor(() => expect(desktop.dials).toBe(2), BUSY);
      await live();
      await waitFor(() => expect(shown()).toHaveLength(1), BUSY);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("a missing native identity is refused on the band and in the log without an unscoped close", async () => {
    omitLinkIdentity = true;
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const { phoneStore } = await import("./phoneStore");
    await phoneStore().set(RETRY_KEYS.attempts, null);
    const view = boot();
    await waitFor(
      () =>
        expect(linkPanel()?.detail.join("\n")).toContain(
          "the native link opened without its link identity",
        ),
      BUSY,
    );
    const band = view.container.querySelector(
      '[data-link-band][role="alert"][data-tone="error"]',
    );
    expect(band).not.toBeNull();
    const detail = band?.querySelector<HTMLButtonElement>(
      "button[aria-expanded]",
    );
    if (detail === undefined || detail === null)
      throw new Error("link band detail is unavailable");
    act(() => detail.click());
    expect(band?.textContent).toContain(
      "the native link opened without its link identity",
    );
    expect(log).toHaveBeenCalledWith(
      expect.stringContaining(
        "the native link opened without its link identity",
      ),
    );
    expect(desktop.link.calls).not.toContain("link_close");
  });

  it("a first-name deadline closes its native link when no redial is declared", async () => {
    forgetDesktopName();
    desktop.holdName = true;
    const { phoneStore } = await import("./phoneStore");
    await phoneStore().set(RETRY_KEYS.attempts, null);
    boot();
    await waitFor(
      () =>
        expect(linkPanel()?.detail.join("\n")).toContain(
          "did not say its name within",
        ),
      BUSY,
    );
    expect(desktop.dials).toBe(1);
    expect(desktop.link.live).toBe(false);
    expect(linkStatus()).toBe("lost");
    await sleep(200);
    expect(desktop.dials).toBe(1);
  });

  it("a hung first name lookup releases setup so a later link can recover", async () => {
    forgetDesktopName();
    desktop.holdName = true;
    boot();
    await waitFor(
      () =>
        expect(linkPanel()?.detail.join("\n")).toContain(
          "did not say its name within",
        ),
      BUSY,
    );
    await waitFor(() => expect(desktop.dials).toBeGreaterThan(1), BUSY);
    desktop.holdName = false;
    desktop.sayName();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1), BUSY);
    expect(desktop.link.live).toBe(true);
  });

  it("unlock while the native link remains live does not replace that link", async () => {
    const view = boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));
    const before = desktop.dials;
    view.rerender(
      <PhoneDesktop
        desktop={PINNED}
        locked={true}
        loadApp={async () => Stub}
      />,
    );
    view.rerender(
      <PhoneDesktop
        desktop={PINNED}
        locked={false}
        loadApp={async () => Stub}
      />,
    );
    await act(async () => {});
    expect(desktop.dials).toBe(before);
    expect(desktop.link.live).toBe(true);
  });

  it("an unlock does not retry a late identity refusal as a stale lock fault", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    desktop.link.refuseOpen = {
      kind: "identity",
      message: "device identity unavailable",
    };
    const view = boot();
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      heldOpen = null;
      await act(async () => {
        release();
      });
      await waitFor(
        () =>
          expect(linkPanel()?.detail.join("\n")).toContain(
            "device identity unavailable",
          ),
        BUSY,
      );
      expect(desktop.dials).toBe(1);
      act(() => requestRedial());
      await waitFor(() => expect(desktop.dials).toBe(2), BUSY);
      await live();
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("an unlock followed by an unreachable dial keeps normal retry recovery", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    desktop.link.refuseOpen = {
      kind: "unreachable",
      message: "desktop is away",
    };
    const view = boot();
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      heldOpen = null;
      await act(async () => {
        release();
      });
      await waitFor(() => expect(desktop.dials).toBe(2), BUSY);
      await live();
      await waitFor(() => expect(shown()).toHaveLength(1), BUSY);
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("a remembered unlock is spent when an earlier dial fails for another reason", async () => {
    let release!: () => void;
    heldOpen = new Promise<void>((resolve) => {
      release = resolve;
    });
    desktop.link.refuseOpen = {
      kind: "identity",
      message: "first identity refusal",
    };
    const view = boot();
    try {
      await waitFor(() => expect(openWaiting).toBe(true));
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={true}
          loadApp={async () => Stub}
        />,
      );
      view.rerender(
        <PhoneDesktop
          desktop={PINNED}
          locked={false}
          loadApp={async () => Stub}
        />,
      );
      heldOpen = null;
      await act(async () => {
        release();
      });
      await waitFor(
        () =>
          expect(linkPanel()?.detail.join("\n")).toContain(
            "first identity refusal",
          ),
        BUSY,
      );
      desktop.link.refuseOpen = {
        kind: "locked",
        message: "second lock refusal without an unlock",
      };
      act(() => requestRedial());
      await waitFor(
        () =>
          expect(linkPanel()?.detail.join("\n")).toContain(
            "second lock refusal without an unlock",
          ),
        BUSY,
      );
      expect(desktop.dials).toBe(2);
      act(() => requestRedial());
      await waitFor(() => expect(desktop.dials).toBe(3), BUSY);
      await live();
    } finally {
      heldOpen = null;
      release();
    }
  });

  it("a desktop that refuses the read over a live link is told, in plain words", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));

    desktop.bellListRefusal = "work.db could not be read: database is locked";
    act(() => setVisibility("visible"));
    await waitFor(() =>
      expect(toldErrors()).toEqual(["Your notifications could not be loaded."]),
    );
    // The desktop's own words go to the log, never to the person.
    const [, options] = toastError.mock.calls[0] as [
      string,
      { description: string },
    ];
    expect(options.description).toBe(
      "Something went wrong on your computer. Try again soon.",
    );
    expect(linkStatus()).toBe("live");
  });

  /**
   * Right after pairing, a computer may serve a list that does not let this
   * device read the bell: its "not declared" is the owner's choice, not a
   * fault on the computer, so no toast says something went wrong. The bell
   * says why it is empty, and the list shows once a link grants it.
   */
  it("a list that does not let this device read the bell is no error, and the bell says why", async () => {
    desktop.bellListRefusal =
      '"hylla_bell_list" is not declared in Settings > Pairing > What the phone may start';
    boot();
    await live();
    await waitFor(() => expect(asked("hylla_bell_list")).toBeGreaterThan(0));
    await sleep(60);
    const barredToasts = toldErrors();
    const barred = useAgentStore.getState().notificationsBarred;

    desktop.bellListRefusal = null;
    act(() => desktop.link.end(BROKEN_PIPE));
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1), BUSY);

    expect([barredToasts, barred, toldErrors()]).toEqual([[], true, []]);
    expect(useAgentStore.getState().notificationsBarred).toBe(false);
  });

  it("a mark-read the link dropped under stays read and is sent once more when the link is back", async () => {
    boot();
    await live();
    await waitFor(() => expect(shown()).toHaveLength(1));

    desktop.silent = true;
    act(() => useAgentStore.getState().markAllRead());
    await waitFor(() => expect(asked("hylla_bell_read")).toBe(1));
    act(() => desktop.link.end(BROKEN_PIPE));
    desktop.silent = false;
    expect(shown()[0].read).toBe(true);

    await live();
    await waitFor(() => expect(desktop.bell[0].read).toBe(true), BUSY);
    await bellSettled();
    await sleep(40);
    expect(asked("hylla_bell_read")).toBe(2);
    expect(shown()[0].read).toBe(true);
    expect(toldErrors()).toEqual([]);
  });
});
