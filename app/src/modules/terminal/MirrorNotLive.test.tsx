// @vitest-environment jsdom

import {
  onRedialRequest,
  setLinkBandShown,
  setLinkRemoved,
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
const { markLeafScreen } = await import("./lib/leafScreen");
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
    /** The desktop sends a screen, which the grid draws. */
    draw: () =>
      act(() =>
        session.desktop.send({
          kind: "output",
          data: new TextEncoder().encode("$ "),
        }),
      ),
  };
}

const cover = () => screen.queryByTestId("mirror-not-live");
const owner = () => screen.queryByText("who has control");
const lines = () =>
  [...(cover() as HTMLElement).querySelectorAll("span")].map(
    (s) => s.textContent,
  );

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
    await v.draw();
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
    await v.draw();
    await v.stream(false);
    await pass(NOT_LIVE_AFTER_MS - 100);
    await v.stream(true);
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(cover()).toBeNull();
  });

  // No screen ever came, so the grid is empty: nothing may call it the last
  // screen. While the link is up the view is still on its way, and says that;
  // only a link that went says Not live.
  it("says a view whose stream never came is connecting, and Not live only once the link is gone", async () => {
    const v = await view(false);
    render(<MirrorLiveCover connection={v.connection} />);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(lines()).toEqual([
      "Connecting to Evans-MacBook-Pro…",
      "Typing waits until it connects.",
    ]);
    expect(screen.getByRole("button", { name: "Reconnect" })).toBeTruthy();

    // Typing before the first answer is dropped when the link goes, and the
    // band says so; the cover must not promise to hold it.
    await v.stream(false);
    expect(lines()).toEqual([
      "Not live.",
      "Nothing has come from Evans-MacBook-Pro yet.",
      "Typing is not sent. Type it again once it is back.",
    ]);
    expect(screen.getByRole("button", { name: "Reconnect" })).toBeTruthy();

    // A link that is dialling again is a view on its way again.
    act(() => setLinkStatus("connecting"));
    expect(lines()[0]).toBe("Connecting to Evans-MacBook-Pro…");
  });

  // An answered attach is not a screen: the grid stays empty until a frame
  // is drawn, so a link lost after the answer still has no last screen. The
  // answer did declare the desktop's hold, so typing waits.
  it("says nothing came when its attach answered but no frame was drawn", async () => {
    const v = await view();
    render(<MirrorLiveCover connection={v.connection} />);
    await v.stream(true);
    expect(v.connection.streaming).toBe(true);
    await v.stream(false);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(lines()).toEqual([
      "Not live.",
      "Nothing has come from Evans-MacBook-Pro yet.",
      "Typing waits until it is back.",
    ]);
  });

  /**
   * Seen on a simulator: a terminal the phone had just opened was a blank
   * grid with nothing over it. Its attach had answered, so the view counted as
   * live, but the new shell had not drawn its first screen yet.
   */
  it("says it is connecting while an answered view has drawn no screen, and goes when one comes", async () => {
    const v = await view();
    render(
      <MirrorLiveCover connection={v.connection}>
        <span>who has control</span>
      </MirrorLiveCover>,
    );
    // From the first paint: an empty grid is no screen a moment old, and a
    // wait here is a blank pane with nothing said over it (DL-661 item 4).
    expect([cover()?.getAttribute("data-connecting"), owner()]).toEqual([
      "true",
      null,
    ]);
    await v.stream(true);
    expect(lines()).toEqual([
      "Connecting to Evans-MacBook-Pro…",
      "Its first screen is on its way.",
    ]);

    await v.draw();

    expect(cover()).toBeNull();
  });

  // Proof 5 h3: the frame reaching the view is not the screen on the grid;
  // xterm draws it a frame later, and lifting the cover at the frame showed
  // that blank frame between "Connecting…" and the first screen.
  it("keeps 'Connecting…' over its leaf until the grid has drawn the first screen", async () => {
    const v = await view();
    render(
      <MirrorLiveCover connection={v.connection} leafId={501}>
        <span>who has control</span>
      </MirrorLiveCover>,
    );
    await v.stream(true);
    await v.draw();
    const atFrame = [cover()?.getAttribute("data-connecting"), owner()];
    act(() => markLeafScreen(501));
    expect([atFrame, cover(), owner() !== null]).toEqual([
      ["true", null],
      null,
      true,
    ]);
  });

  // A tab shown again draws its cover afresh over a screen that came long
  // ago; a quiet terminal is not one on its way.
  it("never says connecting over a screen drawn before the cover was", async () => {
    const v = await view();
    await v.stream(true);
    await v.draw();
    render(<MirrorLiveCover connection={v.connection} />);
    await pass(NOT_LIVE_AFTER_MS * 2);
    expect(cover()).toBeNull();
  });

  // A tab draws its cover before its view attaches, so the attach itself is
  // the first the cover hears of the view; an answer that never comes must
  // still be said, and said as what it is.
  it("says a view drawn before its attach, whose stream never came, is connecting", async () => {
    const desktop = new DesktopMirror(ipc, desktopName);
    desktop.attachReply = () => new Promise(() => {});
    setLinkStatus("live");
    const connection = await desktop.connection();
    render(<MirrorLiveCover connection={connection} />);
    act(() => connection.attach(7));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(lines()[0]).toBe("Connecting to Evans-MacBook-Pro…");
    expect(cover()?.textContent).not.toContain("Not live");
    expect(cover()?.textContent).not.toContain("last screen");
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
  afterEach(() => {
    setLinkBandShown(false);
    setLinkRemoved(false);
  });

  it("leaves the way back to the band while the band shows, and offers it again once the band goes", async () => {
    // A view whose link went: the cover is up after the wait.
    const v = await view();
    await v.stream(true);
    render(<MirrorLiveCover connection={v.connection} />);
    await v.stream(false);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(screen.getByRole("button", { name: "Reconnect" })).toBeTruthy();

    act(() => setLinkBandShown(true));
    expect(cover()).not.toBeNull();
    expect(screen.queryByRole("button", { name: "Reconnect" })).toBeNull();
    expect(cover()?.textContent).toContain("Not live.");

    act(() => setLinkBandShown(false));
    expect(screen.getByRole("button", { name: "Reconnect" })).toBeTruthy();
  });

  // Removed, no dial brings it back; an empty grid is still not a last screen.
  it("removed before any screen came, says nothing came, never a last screen", async () => {
    const v = await view(false);
    render(<MirrorLiveCover connection={v.connection} />);
    await v.stream(false);
    await pass(NOT_LIVE_AFTER_MS + 1);
    act(() => setLinkRemoved(true));
    expect(lines()).toEqual([
      "Not live.",
      "Nothing came from Evans-MacBook-Pro.",
    ]);
  });
});

describe("a terminal this phone started, which rides the link itself", () => {
  /**
   * Seen on a simulator (proof 4, p32): a terminal the phone had just opened
   * was a blank pane with nothing over it. The link was live, which the cover
   * took for a screen having come, but the grid had nothing in it yet.
   */
  it("says it is connecting from the moment it opens until its first screen comes", async () => {
    setLinkStatus("live");
    render(
      <LinkLiveCover leafId={401}>
        <span>who has control</span>
      </LinkLiveCover>,
    );
    // At once: a wait here is the blank pane the person saw.
    expect([cover() !== null, owner()]).toEqual([true, null]);
    expect(cover()?.getAttribute("data-connecting")).toBe("true");
    await pass(0);
    expect(lines()).toEqual([
      "Connecting to Evans-MacBook-Pro…",
      "Its first screen is on its way.",
    ]);
    act(() => markLeafScreen(401));
    expect([cover(), owner() !== null]).toEqual([null, true]);
  });

  it("is covered while the link is away and uncovered when it is back", async () => {
    setLinkStatus("connecting");
    setLinkStatus("live");
    markLeafScreen(402);
    render(
      <LinkLiveCover leafId={402}>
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
    markLeafScreen(403);
    render(<LinkLiveCover leafId={403} />);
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

  // Before the first dial lands nothing has come over the link, so the grid
  // is empty: it is on its way, and only a link that is lost is Not live.
  it("says it is connecting during the first dial, and never calls an empty grid the last screen", async () => {
    setLinkStatus("connecting");
    render(<LinkLiveCover leafId={404} />);
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(lines()).toEqual([
      "Connecting to Evans-MacBook-Pro…",
      "Typing is not sent until it connects.",
    ]);
    act(() => setLinkStatus("lost"));
    expect(lines()).toEqual([
      "Not live.",
      "Nothing has come from Evans-MacBook-Pro yet.",
      "Typing is not sent. Type it again once it is back.",
    ]);
    // A live link with nothing in the grid yet is still on its way.
    act(() => setLinkStatus("live"));
    expect(lines()[0]).toBe("Connecting to Evans-MacBook-Pro…");
    // Once a screen has come, a lost link leaves it as the last one.
    act(() => markLeafScreen(404));
    expect(cover()).toBeNull();
    act(() => setLinkStatus("lost"));
    await pass(NOT_LIVE_AFTER_MS + 1);
    expect(lines()[1]).toBe("This is the last screen from Evans-MacBook-Pro.");
  });
});
