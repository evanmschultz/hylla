// @vitest-environment jsdom
import { FolderGitTwoIcon, FolderTreeIcon } from "@hugeicons/core-free-icons";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SidebarRail } from "./SidebarRail";

/**
 * jsdom lays nothing out, so the rail's row is given the widths a browser
 * would report: the room it has, and what its labelled buttons need. The real
 * widths are measured by the sidebars e2e spec.
 */
let room = 300;
const LABELLED = 240;
let resize: () => void = () => {};
/** Frames asked for, each run once: by the next frame, or by `resize`. */
let pendingFrames: FrameRequestCallback[] = [];

beforeEach(() => {
  room = 300;
  resize = () => {};
  pendingFrames = [];
  const nextFrame = globalThis.requestAnimationFrame.bind(globalThis);
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    let ran = false;
    const once: FrameRequestCallback = (t) => {
      if (ran) return;
      ran = true;
      cb(t);
    };
    pendingFrames.push(once);
    return nextFrame(once);
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private cb: () => void) {}
      // Only the rail's own observer; a tooltip brings one of its own. The
      // rail measures on the frame after the report, so a report here is
      // followed by that frame.
      observe(el: Element) {
        if (el.getAttribute("role") !== "toolbar") return;
        resize = () => {
          const before = pendingFrames.length;
          this.cb();
          const due = pendingFrames.splice(before);
          for (const run of due) run(performance.now());
        };
      }
      disconnect() {}
    },
  );
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
    function (this: Element) {
      const box = (left: number, width: number) =>
        ({ left, right: left + width, width, x: left }) as DOMRect;
      if (this.getAttribute("role") === "toolbar") return box(0, room);
      const row = this.closest('[role="toolbar"]');
      if (row && row.lastElementChild === this) {
        // With labels the row's content ends at its full width; icons alone
        // fit anywhere.
        return box(0, row.querySelector("span") ? LABELLED : 60);
      }
      return box(0, 0);
    },
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/**
 * jsdom runs no CSS. A tooltip's animation is read off its classes, matched to
 * its state as a browser would, and no animation ever ends.
 */
function showAnimationsThatNeverEnd() {
  const animationOf = (el: Element) => {
    const state = el.getAttribute("data-state");
    for (const token of el.className.split(/\s+/)) {
      const [variant, utility, ...rest] = token.split(":");
      if (rest.length > 0 || !utility?.startsWith("animate-")) continue;
      const wanted =
        variant === "data-open"
          ? "open"
          : variant === "data-closed"
            ? "closed"
            : /^data-\[state=(.+)\]$/.exec(variant ?? "")?.[1];
      if (wanted !== state) continue;
      if (utility === "animate-in") return "enter";
      if (utility === "animate-out") return "exit";
    }
    return "none";
  };
  const real = globalThis.getComputedStyle.bind(globalThis);
  vi.stubGlobal("getComputedStyle", (el: Element, pseudo?: string | null) => {
    const styles = real(el, pseudo);
    if (el.getAttribute("data-slot") !== "tooltip-content") return styles;
    return new Proxy(styles, {
      get: (target, key) => {
        if (key === "animationName") return animationOf(el);
        const value = Reflect.get(target, key, target);
        return typeof value === "function" ? value.bind(target) : value;
      },
    });
  });
}

const PANELS = [
  { id: "explorer", label: "Files", icon: FolderTreeIcon },
  { id: "source-control", label: "Source Control", icon: FolderGitTwoIcon },
];

const rail = () => screen.getByRole("toolbar", { name: "Left panels" });
const visibleWords = () =>
  [...rail().querySelectorAll("button")].map((b) => b.textContent);

function draw(fit?: "wrap" | "collapse") {
  render(
    <SidebarRail
      label="Left panels"
      panels={PANELS}
      activeView="explorer"
      onSelectView={() => {}}
      fit={fit}
    />,
  );
}

describe("the sidebar's panel rail", () => {
  it("keeps its words while they fit on one line", () => {
    draw();
    expect(visibleWords()).toEqual(["Files", "Source Control"]);
    expect(rail().className).toContain("flex-nowrap");
  });

  it("drops to icons on one line when the sidebar narrows, names kept", () => {
    draw();
    room = 200;
    act(() => resize());
    expect(rail().getAttribute("data-labels")).toBe("hidden");
    expect(visibleWords()).toEqual(["", ""]);
    expect(
      [...rail().querySelectorAll("button")].map((b) =>
        b.getAttribute("aria-label"),
      ),
    ).toEqual(["Files", "Source Control"]);
    expect(rail().className).toContain("flex-nowrap");
  });

  it("brings the words back only once there is room for them all", () => {
    draw();
    room = 200;
    act(() => resize());
    // Wider, but not wide enough: staying icons stops a flicker.
    room = LABELLED - 1;
    act(() => resize());
    expect(rail().getAttribute("data-labels")).toBe("hidden");
    room = LABELLED;
    act(() => resize());
    expect(visibleWords()).toEqual(["Files", "Source Control"]);
  });

  // WebKit's integer widths read a fitting row one pixel over; a fraction of a
  // pixel of room is still room.
  it("keeps its words when they fit to within a fraction of a pixel", () => {
    room = LABELLED - 0.4;
    draw();
    act(() => resize());
    expect(rail().getAttribute("data-labels")).toBe("shown");
  });

  // Each measure only on a resize flipped the words at every step of a drag:
  // shown at one width, gone at a wider one.
  it("checks again once the words are back, and drops them if they overflow", async () => {
    draw();
    room = 200;
    act(() => resize());
    room = LABELLED;
    act(() => resize());
    expect(rail().getAttribute("data-labels")).toBe("shown");
    // The words drawn need more than they did when measured, as after a zoom.
    room = LABELLED - 20;
    await waitFor(() =>
      expect(rail().getAttribute("data-labels")).toBe("hidden"),
    );
  });

  it("says an icon's name in a tooltip once the words are gone", async () => {
    draw();
    room = 200;
    act(() => resize());
    const files = screen.getByRole("button", { name: "Files" });
    fireEvent.focus(files);
    expect((await screen.findByRole("tooltip")).textContent).toBe("Files");
  });

  // Tab across the icons and on past the rail: each name goes as its icon
  // loses focus, so the tooltips never stack over the sidebar's foot. A
  // closing tooltip that waits for its fade to end stays drawn while the page
  // paints no frames, as WebKit's screenshots of a page in the background show.
  it("takes an icon's tooltip away once focus moves on, by Tab or out of the rail", async () => {
    showAnimationsThatNeverEnd();
    render(
      <>
        <SidebarRail
          label="Left panels"
          panels={[
            ...PANELS,
            { id: "terminals", label: "Terminals", icon: FolderTreeIcon },
          ]}
          activeView="explorer"
          onSelectView={() => {}}
        />
        <button type="button">After the rail</button>
      </>,
    );
    room = 200;
    act(() => resize());
    for (const name of ["Files", "Source Control", "Terminals"]) {
      act(() => screen.getByRole("button", { name }).focus());
      await waitFor(() =>
        expect(
          screen.getAllByRole("tooltip").map((t) => t.textContent),
          name,
        ).toEqual([name]),
      );
    }
    act(() => screen.getByRole("button", { name: "After the rail" }).focus());
    await waitFor(() => expect(screen.queryAllByRole("tooltip")).toEqual([]));
  });

  it("in a touch drawer, wraps to a second row and keeps its words", () => {
    room = 100;
    draw("wrap");
    act(() => resize());
    expect(visibleWords()).toEqual(["Files", "Source Control"]);
    expect(rail().className).toContain("flex-wrap");
  });
});
