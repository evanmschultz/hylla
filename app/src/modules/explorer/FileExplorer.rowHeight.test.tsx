// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { FileExplorer } from "./FileExplorer";
import { FakeDisk } from "./fsBoundary.test-support";

/**
 * The phone's rows are the touch size, set in CSS, which is fewer px on a
 * zoomed page. The list places its rows itself, so it must follow that size
 * as it changes. This runs the REAL virtualizer: jsdom lays nothing out, so
 * the probe's height is answered here, and the list's own total height —
 * which the virtualizer computes from the row size — is what is read.
 */

const DISK = new FakeDisk({
  "/proj": [
    { name: "a", kind: "dir" },
    { name: "b", kind: "dir" },
    { name: "c.txt", kind: "file" },
  ],
});

// The file commands at the Tauri boundary, through Tauri's own mock.
beforeEach(() => {
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      const answer = DISK.handle(cmd, args);
      if (answer === undefined) throw new Error(`unexpected command ${cmd}`);
      return answer;
    },
    { shouldMockEvents: true },
  );
});

/** What the touch size measures, in px, at the page's current zoom. */
let touchPx = 44;
const observers: { cb: ResizeObserverCallback; el: Element[] }[] = [];

/** The probe the list reads the touch size from. */
const isProbe = (el: Element) =>
  el.getAttribute("aria-hidden") === "true" &&
  el.className.split(/\s+/).includes("h-(--touch-target)");

beforeAll(() => {
  globalThis.ResizeObserver = class {
    private entry: { cb: ResizeObserverCallback; el: Element[] };
    constructor(cb: ResizeObserverCallback) {
      this.entry = { cb, el: [] };
      observers.push(this.entry);
    }
    observe(el: Element) {
      this.entry.el.push(el);
    }
    unobserve() {}
    disconnect() {
      this.entry.el = [];
    }
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
  const real = HTMLElement.prototype.getBoundingClientRect;
  HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
    if (isProbe(this)) {
      return {
        x: 0,
        y: 0,
        top: 0,
        left: 0,
        right: 1,
        bottom: touchPx,
        width: 1,
        height: touchPx,
        toJSON: () => ({}),
      } as DOMRect;
    }
    return real.call(this);
  };
});

afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllEnvs();
  touchPx = 44;
});

/** The height the virtualizer gives the whole list. */
function listHeight(): number {
  const tree = screen.getByRole("tree");
  const body = [...tree.querySelectorAll<HTMLElement>('[role="none"]')].find(
    (el) => el.style.position === "relative",
  );
  if (!body) throw new Error("the list has no rows body");
  return Number.parseFloat(body.style.height);
}

it("the list follows the touch size as the page zooms", async () => {
  vi.stubEnv("MODE", "mobile");
  render(<FileExplorer rootPath="/proj" onOpenFile={() => {}} />);
  await waitFor(() => expect(listHeight()).toBe(3 * 44));

  // Zoomed: the same touch size is fewer px.
  touchPx = 32;
  act(() => {
    for (const o of observers) {
      const probe = o.el.find(isProbe);
      if (probe) o.cb([], {} as ResizeObserver);
    }
  });
  await waitFor(() => expect(listHeight()).toBe(3 * 32));
});
