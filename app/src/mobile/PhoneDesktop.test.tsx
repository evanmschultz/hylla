// @vitest-environment jsdom

import { CLOSE } from "@/lib/remote/frames";
import { linkStatus, onLinkStatus } from "@/lib/remote/linkStatus";
import { FakeNativeLink } from "@/lib/remote/nativeLinkFake.test-support";
import {
  type DesktopFrame,
  decodePhoneFrame,
  encodeDesktopFrame,
} from "@/lib/remote/rpcFrames";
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
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { PhoneDesktop } from "./PhoneDesktop";
import type { RetryDeclaration, RetryPolicy } from "./reconnect";

const PINNED = { host: "127.0.0.1:4953", fingerprint: "ab12-cd34" };

/** Small, so a whole backoff runs in real time inside one spec. */
const POLICY: RetryPolicy = {
  firstMs: 20,
  maxMs: 40,
  attempts: 3,
  aliveCheckMs: 150,
};

/** The desktop's `/rpc` behind the fake native link. `silent` is a link that looks up and answers nothing. */
class Desktop {
  readonly link = new FakeNativeLink();
  silent = false;

  constructor() {
    this.link.onSend = (frame) => {
      if (this.silent) return;
      const call = decodePhoneFrame(frame);
      const reply: DesktopFrame =
        call.cmd === "remote_sessions"
          ? { kind: "OK_JSON", id: call.id, value: [] }
          : { kind: "ERR", id: call.id, message: `${call.cmd} undeclared` };
      queueMicrotask(() => {
        if (this.link.live) this.link.deliver(encodeDesktopFrame(reply));
      });
    };
  }

  /** Every `link_open`, answered or refused. */
  get dials(): number {
    return this.link.calls.filter((c) => c === "link_open").length;
  }
}

let desktop: Desktop;

function Stub() {
  return <div data-testid="desktop-app" />;
}

function boot(retry: RetryDeclaration = { ok: true, policy: POLICY }) {
  render(
    <PhoneDesktop
      desktop={PINNED}
      loadRetry={async () => retry}
      loadApp={async () => Stub}
    />,
  );
}

const dot = () => screen.getByLabelText("Encrypted link").textContent ?? "";
const button = (name: RegExp) => screen.queryByRole("button", { name });
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** The status detail, as a tap on the dot opens it. */
function detail(): string {
  if (screen.queryByRole("dialog") === null) {
    fireEvent.click(
      within(screen.getByLabelText("Encrypted link")).getAllByRole("button")[0],
    );
  }
  return screen.getByRole("dialog").textContent ?? "";
}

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

beforeEach(() => {
  desktop = new Desktop();
  mockIPC((cmd, args) => {
    const answered = desktop.link.handle(cmd, args);
    if (answered === undefined) throw `unexpected IPC command: ${cmd}`;
    return answered;
  });
});

afterEach(async () => {
  cleanup();
  await sleep(20);
  clearMocks();
  delete (document as { visibilityState?: unknown }).visibilityState;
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
        "Can't reach the desktop",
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

  it("while redialling within the bounds there is no button to press", async () => {
    boot({
      ok: true,
      policy: { ...POLICY, firstMs: 400, maxMs: 400 },
    });
    await live();
    desktop.link.unreachable = true;
    act(() => desktop.link.end({ kind: "error", message: "wifi dropped" }));

    await waitFor(() => expect(dot()).toContain("Reconnecting"));
    expect(button(/try again/i)).toBe(null);
    expect(screen.queryByRole("alert")).toBe(null);
  });

  it("a desktop that paused the link is not redialled until someone asks", async () => {
    boot();
    await live();

    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "The desktop paused this link",
      ),
    );
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  it("a handshake the desktop refused is not redialled either", async () => {
    desktop.link.refuseOpen = {
      kind: "refused",
      message: 'desktop refused the link: 4000 "rejected"',
      code: CLOSE.REJECTED,
      reason: "rejected",
    };
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "The desktop refused this phone",
      ),
    );
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
    // Opening the app again is a person asking.
    setVisibility("hidden");
    setVisibility("visible");
    await live();
  });

  it("PROBE the network coming back does not redial a desktop that refused", async () => {
    desktop.link.refuseOpen = {
      kind: "refused",
      message: 'desktop refused the link: 4000 "rejected"',
      code: CLOSE.REJECTED,
      reason: "rejected",
    };
    boot();
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "The desktop refused this phone",
      ),
    );
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
  });

  it("PROBE the network coming back does not redial a desktop that paused", async () => {
    boot();
    await live();
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain("paused"),
    );
    act(() => {
      window.dispatchEvent(new Event("online"));
    });
    await sleep(POLICY.maxMs * 4);
    expect(desktop.dials).toBe(1);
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
    await sleep(POLICY.aliveCheckMs * 2);
    expect(desktop.dials).toBe(1);
    expect(dot()).toContain("Connected");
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

  // A restarted desktop answers nothing for several whole backoff steps and
  // then answers again on the same pin. Nobody is holding the phone at that
  // moment, so no tap may be part of getting back.
  it("comes back by itself after the desktop was restarted", async () => {
    boot({ ok: true, policy: { ...POLICY, attempts: 8 } });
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
    expect(detail()).toContain("Why: this phone could not reach the desktop.");

    // And it goes the moment the phone proves itself again.
    desktop.link.unreachable = false;
    fireEvent.click(button(/try again/i) as HTMLElement);
    await live();
    expect(detail()).not.toContain("Why:");
  });

  it("says the desktop paused every phone rather than that it lost the network", async () => {
    boot();
    await live();
    act(() =>
      desktop.link.end({
        kind: "close",
        code: CLOSE.PAUSED,
        reason: "desktop_paused",
      }),
    );
    await waitFor(() => expect(dot()).toContain("Disconnected"));
    expect(detail()).toContain("holding every phone off");
  });

  it("says the desktop refused this phone, and points at the screen that knows why", async () => {
    desktop.link.refuseOpen = {
      kind: "refused",
      message: 'desktop refused the link: 4000 "rejected"',
      code: CLOSE.REJECTED,
      reason: "rejected",
    };
    boot();
    await waitFor(() => expect(dot()).toContain("Disconnected"));
    expect(detail()).toContain(
      "Why: the desktop refused this phone. Check its settings.",
    );
  });

  // The native gate can lock between a dial starting and the `locked` prop
  // catching up, so this arrives as a refused `link_open` rather than a held link.
  it("a locked phone says to unlock it, not that it lost the network, and is not redialled", async () => {
    desktop.link.lock = { locked: true, enabled: true };
    boot();

    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toContain(
        "Unlock this phone to connect",
      ),
    );
    expect(detail()).toContain("Why: this phone is locked.");
    expect(detail()).not.toContain("could not reach the desktop");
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
        "This phone is not paired",
      ),
    );
    expect(detail()).toContain("Why: this phone is not paired with a desktop.");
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
        "This phone can't start the link",
      ),
    );
    expect(detail()).toContain("Why: this phone could not start the link.");
    expect(detail()).not.toContain("could not reach the desktop");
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
        "Can't reach the desktop",
      ),
    );
    expect(detail()).toContain("Why: this phone could not reach the desktop.");
    expect(desktop.dials).toBe(1 + POLICY.attempts);
  });

  it("with no declared bounds a link it cannot check is redialled, never reported connected", async () => {
    boot({ ok: false, problem: "`link.alive_check_ms` is not set" });
    await live();
    setVisibility("hidden");
    // The iOS suspend case: the socket looks up and answers nothing.
    desktop.silent = true;

    act(() => setVisibility("visible"));

    await waitFor(() => expect(desktop.dials).toBe(2), { timeout: 2000 });
  });

  it("with no declared bounds it says so up front and redials only when asked", async () => {
    boot({ ok: false, problem: "`link.retry_attempts` is not set" });
    await live();
    expect(screen.getByRole("alert").textContent).toContain(
      "Auto-reconnect is off: `link.retry_attempts` is not set.",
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
});
