// @vitest-environment jsdom

import { isBackSwipe } from "@/mobile/backSwipe";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sheet, SheetContent, SheetTitle } from "./sheet";

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

function panel(side: "right" | "bottom", onOpenChange: (o: boolean) => void) {
  render(
    <Sheet open onOpenChange={onOpenChange}>
      <SheetContent side={side} aria-describedby={undefined}>
        <SheetTitle>Question</SheetTitle>
      </SheetContent>
    </Sheet>,
  );
}

const swipe = (from: number, to: number, y = 300) => {
  const at = [{ clientX: from, clientY: y }];
  fireEvent.touchStart(document, { touches: at, changedTouches: at });
  fireEvent.touchEnd(document, {
    touches: [],
    changedTouches: [{ clientX: to, clientY: y + 10 }],
  });
};

describe("sheet on the phone build", () => {
  /**
   * A panel that reaches the top of the screen drew its close under the iOS
   * status bar, where a tap hits the clock instead.
   */
  it("puts its close below the status bar, at a 44 pt target", () => {
    vi.stubEnv("MODE", "mobile");
    panel("right", () => {});
    const close = screen.getByRole("button", { name: "Close" });
    expect(close.className).toContain(
      "top-[calc(env(safe-area-inset-top)+1rem)]",
    );
    expect(close.className).toMatch(/\bsize-11\b/);
    expect(screen.getByRole("dialog").className).toContain(
      "data-[side=right]:pt-[env(safe-area-inset-top)]",
    );
  });

  it("closes on the back swipe from the left edge", () => {
    vi.stubEnv("MODE", "mobile");
    const onOpenChange = vi.fn();
    panel("right", onOpenChange);

    swipe(200, 320);
    expect(onOpenChange).not.toHaveBeenCalled();
    swipe(4, 140);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("leaves a bottom sheet to its own dismissal", () => {
    vi.stubEnv("MODE", "mobile");
    const onOpenChange = vi.fn();
    panel("bottom", onOpenChange);
    swipe(4, 140);
    expect(onOpenChange).not.toHaveBeenCalled();
  });
});

describe("sheet on the desktop build", () => {
  it("keeps its compact close and takes no swipe", () => {
    const onOpenChange = vi.fn();
    panel("right", onOpenChange);
    const close = screen.getByRole("button", { name: "Close" });
    expect(close.className).not.toMatch(/\bsize-11\b/);
    swipe(4, 140);
    expect(onOpenChange).not.toHaveBeenCalled();
  });
});

describe("isBackSwipe", () => {
  it("needs the left edge, the travel, and more across than down", () => {
    expect(isBackSwipe({ x: 4, y: 0 }, { x: 100, y: 10 })).toBe(true);
    expect(isBackSwipe({ x: 60, y: 0 }, { x: 200, y: 0 })).toBe(false);
    expect(isBackSwipe({ x: 4, y: 0 }, { x: 40, y: 0 })).toBe(false);
    expect(isBackSwipe({ x: 4, y: 0 }, { x: 80, y: 200 })).toBe(false);
  });
});
