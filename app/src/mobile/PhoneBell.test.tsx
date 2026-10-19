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
import { linkStatus } from "@/lib/remote/linkStatus";
import { bellSettled, useAgentStore } from "@/modules/agents/store/agentStore";
import { BellBridge } from "@/modules/notices/BellBridge";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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

/** The desktop's App, as far as the bell goes: the bridge that keeps it read. */
function Stub() {
  return (
    <div data-testid="desktop-app">
      <BellBridge />
    </div>
  );
}

function boot() {
  return render(
    <PhoneDesktop desktop={PINNED} locked={false} loadApp={async () => Stub} />,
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
      return desktop.link.handle(cmd, args);
    },
  });
});

afterEach(async ({ task }) => {
  if (task.result?.state === "fail")
    console.error("phone bell failure diagnostic", {
      link: linkStatus(),
      asked: desktop.asked,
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
