// @vitest-environment jsdom

import type { RemoteConnection } from "@/lib/remote/connection";
import {
  onRedialRequest,
  setLinkBandShown,
  setLinkStatus,
} from "@/lib/remote/linkStatus";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) =>
    cmd === "desktop_name" ? "Evans-MacBook-Pro" : null,
}));

import { forgetDesktopName } from "./lib/desktopName";
import {
  LinkLiveCover,
  MirrorLiveCover,
  NOT_LIVE_AFTER_MS,
} from "./MirrorNotLive";

/** A mirrored view whose stream the test turns on and off. */
function view() {
  let streaming = false;
  let state: RemoteConnection["state"] = "attached";
  const heard = new Set<(s: boolean) => void>();
  const closed = new Set<() => void>();
  const connection = {
    get state() {
      return state;
    },
    get streaming() {
      return streaming;
    },
    onStreaming(fn: (s: boolean) => void) {
      heard.add(fn);
      return () => heard.delete(fn);
    },
    on(type: string, fn: () => void) {
      if (type === "close") closed.add(fn);
      return () => closed.delete(fn);
    },
  } as unknown as RemoteConnection;
  return {
    connection,
    stream(next: boolean) {
      streaming = next;
      for (const fn of heard) fn(next);
    },
    end() {
      state = "closed";
      streaming = false;
      for (const fn of heard) fn(false);
      for (const fn of closed) fn();
    },
  };
}

const cover = () => screen.queryByTestId("mirror-not-live");
const owner = () => screen.queryByText("who has control");

beforeEach(() => {
  vi.useFakeTimers();
  forgetDesktopName();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });

describe("a mirrored terminal whose stream is away", () => {
  it("says it is not live, names what is on screen and what typing does, and offers the way back", async () => {
    const v = view();
    v.stream(true);
    render(
      <MirrorLiveCover connection={v.connection}>
        <span>who has control</span>
      </MirrorLiveCover>,
    );
    expect([cover(), owner() !== null]).toEqual([null, true]);

    // The stream goes: the link dropped, or its attach has not answered yet.
    act(() => v.stream(false));
    // A moment without a stream is every tab opening and every link changing
    // hands; a screen a moment old is not a stale one.
    await pass(NOT_LIVE_AFTER_MS - 1);
    expect(cover()).toBeNull();
    await pass(2);

    const shown = cover() as HTMLElement;
    expect(shown.getAttribute("role")).toBe("status");
    expect(
      [...shown.querySelectorAll("span")].map((s) => s.textContent),
    ).toEqual([
      "Not live.",
      "This is the last screen from Evans-MacBook-Pro.",
      "Typing waits until it is back.",
    ]);
    // Never both notices over one grid: a screen that is not the terminal now
    // has no control to take.
    expect(owner()).toBeNull();

    const asked = vi.fn();
    const off = onRedialRequest(asked);
    const reconnect = screen.getByRole("button", { name: "Reconnect" });
    // 44 pt: the smallest target a finger hits reliably.
    expect(reconnect.getAttribute("data-size")).toBe("touch");
    fireEvent.click(reconnect);
    off();
    expect(asked).toHaveBeenCalledTimes(1);

    // Back the moment the stream is, with no wait.
    act(() => v.stream(true));
    expect([cover(), owner() !== null]).toEqual([null, true]);
  });

  it("never covers a stream that came back inside the wait", async () => {
    const v = view();
    v.stream(true);
    render(<MirrorLiveCover connection={v.connection} />);
    act(() => v.stream(false));
    await pass(NOT_LIVE_AFTER_MS - 100);
    act(() => v.stream(true));
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(cover()).toBeNull();
  });

  it("covers a view that never got its stream, as a tab opened on a dead link", async () => {
    const v = view();
    render(<MirrorLiveCover connection={v.connection} />);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(cover()).not.toBeNull();
  });

  it("leaves an ended view uncovered: its end is said in the grid", async () => {
    const v = view();
    v.stream(true);
    render(<MirrorLiveCover connection={v.connection} />);
    act(() => v.stream(false));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(cover()).not.toBeNull();
    act(() => v.end());
    expect(cover()).toBeNull();
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(cover()).toBeNull();
  });
});

// DL-578 item 2: a drop is said once. While the phone's band says the link
// stopped, with its Try again, the cover says what this screen is and offers
// no second button for the same dial.
describe("the cover under the phone's lost-link band", () => {
  afterEach(() => setLinkBandShown(false));

  it("leaves the way back to the band while the band shows, and offers it again once the band goes", async () => {
    const v = view();
    render(<MirrorLiveCover connection={v.connection} />);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(screen.getByRole("button", { name: "Reconnect" })).toBeTruthy();

    act(() => setLinkBandShown(true));
    expect(cover()).not.toBeNull();
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();
    expect(cover()?.textContent).toContain("Not live.");

    act(() => setLinkBandShown(false));
    expect(screen.getByRole("button", { name: "Reconnect" })).toBeTruthy();
  });
});

describe("a terminal this phone started, which rides the link itself", () => {
  it("is covered while the link is away and uncovered when it is back", async () => {
    setLinkStatus("connecting");
    setLinkStatus("live");
    render(
      <LinkLiveCover>
        <span>who has control</span>
      </LinkLiveCover>,
    );
    expect([cover(), owner() !== null]).toEqual([null, true]);
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect([cover() !== null, owner()]).toEqual([true, null]);
    act(() => setLinkStatus("live"));
    expect([cover(), owner() !== null]).toEqual([null, true]);
  });

  // Its typing is not held: a write while the link is away fails and the
  // terminal says "not sent". The cover must say the same, never "waits".
  it("says what its terminal says: typing is not sent, type it again", async () => {
    setLinkStatus("live");
    render(<LinkLiveCover />);
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS + 1);
    const lines = [...(cover() as HTMLElement).querySelectorAll("span")].map(
      (s) => s.textContent,
    );
    expect(lines).toContain(
      "Typing is not sent. Type it again once it is back.",
    );
    expect(lines.join(" ")).not.toContain("waits");
  });
});
