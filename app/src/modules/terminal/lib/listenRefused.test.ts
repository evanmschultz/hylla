// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
} from "../terminalBoundary.test-support";

// The pool reads the platform once, at import.
vi.hoisted(() => {
  Object.defineProperty(window.navigator, "userAgent", {
    configurable: true,
    value:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15",
  });
});

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

// Where the notice is shown: the app's own toaster, which the real app renders.
const toast = vi.hoisted(() => Object.assign(vi.fn(), { error: vi.fn() }));
vi.mock("sonner", () => ({ toast }));

/**
 * A desktop that refuses these subscriptions, as a capability that leaves an
 * event out refuses it. The refusal is said in the product's own words, on the
 * console and in a notice the person sees until they close it, and never left
 * as an unhandled rejection: vitest fails a file on one.
 */
const REFUSED = "event.listen not allowed on this window";
const REFUSED_EVENTS = new Set([
  "hylla:agent-signal",
  "hylla:pty-lost",
  "hylla:pty-input-dropped",
  "hylla:terminal-owner",
]);

const said = vi.spyOn(console, "error").mockImplementation(() => {});
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.reset(shells.answering(() => null));
ipc.refuseListen = (event) => (REFUSED_EVENTS.has(event) ? REFUSED : null);

installTerminalHost();
await import("./useTerminalSession");
const owner = await import("./terminalOwner");

const told = (words: string) =>
  vi.waitFor(() => expect(said).toHaveBeenCalledWith(words, REFUSED));

/** The notice for `event`: shown, held until closed, and saying `title`. */
const shown = (event: string, title: string) =>
  vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      title,
      expect.objectContaining({
        id: `listen-refused:${event}`,
        description: expect.any(String),
        duration: Number.POSITIVE_INFINITY,
        closeButton: true,
      }),
    ),
  );

/** How many times `event`'s notice was shown. */
const timesShown = (event: string) =>
  toast.error.mock.calls.filter(
    ([, options]) =>
      (options as { id?: string } | undefined)?.id ===
      `listen-refused:${event}`,
  ).length;

describe("a desktop that refuses a listen", () => {
  // Each listener is the page's, started by the first terminal, so the page's
  // first terminal is where its refusals are said.
  it("the first terminal says agent runs and lost shells will not be heard, and its shell still opens", async () => {
    const tab = await mountSession(1);
    await told("[hylla] agent runs in terminals will not be heard:");
    await shown(
      "hylla:agent-signal",
      "Hylla cannot follow agent runs in terminals.",
    );
    await told("[hylla] a lost shell will not be heard:");
    await shown("hylla:pty-lost", "Hylla cannot hear when a shell is lost.");
    await told("[hylla] dropped typing will not be said:");
    await shown(
      "hylla:pty-input-dropped",
      "Hylla cannot hear when typing is dropped.",
    );
    expect(toast.error).toHaveBeenCalledWith(
      "Hylla cannot hear when typing is dropped.",
      expect.objectContaining({
        description:
          "If a terminal's program stops taking input, its pane will not say what was lost.",
      }),
    );
    expect(tab.pty).toBe(41);
    expect(ipc.listening("hylla:agent-signal")).toBe(0);
    expect(ipc.listening("hylla:pty-lost")).toBe(0);
    expect(ipc.listening("hylla:pty-input-dropped")).toBe(0);
    tab.close();
  });

  it("says a change of owner will not be heard once a page, however many watch, and still reads the owner", async () => {
    const seen: unknown[] = [];
    const stops = [9, 10].map((pty) =>
      owner.watchOwnership(pty, (w) => seen.push(w)),
    );
    await told(
      "[hylla] a change of who holds this terminal will not be heard:",
    );
    await shown(
      "hylla:terminal-owner",
      "Hylla cannot hear who holds a terminal.",
    );
    await vi.waitFor(() => expect(seen).toEqual([null, null]));
    expect(ipc.argsOf("terminal_owner")).toContainEqual({ id: 9 });
    expect(ipc.argsOf("terminal_owner")).toContainEqual({ id: 10 });
    // A notice the person closed stays closed: no later watcher shows it.
    expect(timesShown("hylla:terminal-owner")).toBe(1);
    expect(
      said.mock.calls.filter(
        ([words]) =>
          words ===
          "[hylla] a change of who holds this terminal will not be heard:",
      ),
    ).toHaveLength(1);
    // Letting go after a refused listen is quiet: nothing more is said.
    const before = said.mock.calls.length;
    for (const stop of stops) stop();
    await new Promise((r) => setTimeout(r, 0));
    expect(said.mock.calls.length).toBe(before);
  });
});
