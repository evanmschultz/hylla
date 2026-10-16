// @vitest-environment jsdom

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
import {
  DesktopIpc,
  DesktopMirror,
  mirroredSession,
} from "./terminalBoundary.test-support";

const ipc = new DesktopIpc().install();
const desktopName = (cmd: string) =>
  cmd === "desktop_name" ? "Evans-MacBook-Pro" : null;
ipc.answer = desktopName;

const { forgetDesktopName } = await import("./lib/desktopName");
const { LinkLiveCover, MirrorLiveCover, NOT_LIVE_AFTER_MS } = await import(
  "./MirrorNotLive"
);

/**
 * A mirrored view of desktop terminal 7. Its stream is up once the desktop
 * answers the attach over a live link, and goes while the link is away.
 */
async function view(answerAttach = true) {
  const session = await mirroredSession(ipc, 7, {
    answerAttach,
    other: desktopName,
  });
  return {
    connection: session.connection,
    /** The stream coming back or going away, with the link it rides. */
    stream: (next: boolean) =>
      act(async () => {
        session.link(next);
        // The attach over the link that came back answers; no time passes.
        await vi.advanceTimersByTimeAsync(0);
      }),
    end: () => act(() => session.end()),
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
  setLinkStatus("live");
});

const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });

describe("a mirrored terminal whose stream is away", () => {
  it("says it is not live, names what is on screen and what typing does, and offers the way back", async () => {
    const v = await view();
    await v.stream(true);
    expect(v.connection.streaming).toBe(true);
    render(
      <MirrorLiveCover connection={v.connection}>
        <span>who has control</span>
      </MirrorLiveCover>,
    );
    expect([cover(), owner() !== null]).toEqual([null, true]);

    // The stream goes: the link dropped, or its attach has not answered yet.
    await v.stream(false);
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
    await v.stream(true);
    expect([cover(), owner() !== null]).toEqual([null, true]);
  });

  it("never covers a stream that came back inside the wait", async () => {
    const v = await view();
    await v.stream(true);
    render(<MirrorLiveCover connection={v.connection} />);
    await v.stream(false);
    await pass(NOT_LIVE_AFTER_MS - 100);
    await v.stream(true);
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(cover()).toBeNull();
  });

  it("covers a view that never got its stream, as a tab opened on a dead link", async () => {
    const v = await view(false);
    render(<MirrorLiveCover connection={v.connection} />);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(cover()).not.toBeNull();
  });

  // A tab draws its cover before its view attaches, so the attach itself is
  // the first the cover hears of the view; an answer that never comes must
  // still be said.
  it("covers a view drawn before its attach, whose stream never came", async () => {
    const desktop = new DesktopMirror(ipc, desktopName);
    desktop.attachReply = () => new Promise(() => {});
    setLinkStatus("live");
    const connection = await desktop.connection();
    render(<MirrorLiveCover connection={connection} />);
    act(() => connection.attach(7));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(cover()).not.toBeNull();
  });

  it("leaves an ended view uncovered: its end is said in the grid", async () => {
    const v = await view();
    await v.stream(true);
    render(<MirrorLiveCover connection={v.connection} />);
    await v.stream(false);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(cover()).not.toBeNull();
    v.end();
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
    // A view that never got its stream: the cover is up after the wait.
    const v = await view(false);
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
