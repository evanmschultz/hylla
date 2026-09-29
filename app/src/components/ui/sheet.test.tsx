// @vitest-environment jsdom

import { goBack, useBackSwipe } from "@/lib/back";
import { isBackSwipe } from "@/mobile/backSwipe";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sheet, SheetContent, SheetTitle } from "./sheet";

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

/** The phone shell's one back swipe listener, as `MobileShell` installs it. */
function PhoneBackSwipe() {
  useBackSwipe(true);
  return null;
}

function panel(
  side: "right" | "bottom",
  onOpenChange: (o: boolean) => void = vi.fn(),
  { phoneShell = false }: { phoneShell?: boolean } = {},
) {
  render(
    <>
      {phoneShell ? <PhoneBackSwipe /> : null}
      <Sheet open onOpenChange={onOpenChange}>
        <SheetContent side={side} aria-describedby={undefined}>
          <SheetTitle>Question</SheetTitle>
        </SheetContent>
      </Sheet>
    </>,
  );
  return onOpenChange;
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
    panel("right");
    const close = screen.getByRole("button", { name: "Close" });
    expect(close.className).toContain(
      "top-[calc(env(safe-area-inset-top)+1rem)]",
    );
    expect(close.className).toMatch(/\bsize-11\b/);
    expect(screen.getByRole("dialog").className).toContain(
      "data-[side=right]:pt-[env(safe-area-inset-top)]",
    );
  });

  it("a bottom sheet's close stays at its own top, not the screen's", () => {
    vi.stubEnv("MODE", "mobile");
    panel("bottom");
    const close = screen.getByRole("button", { name: "Close" });
    expect(close.className).toMatch(/(^|\s)top-4(\s|$)/);
    expect(close.className).not.toContain("safe-area-inset-top");
  });

  it("closes on the back swipe from the left edge, once per swipe", () => {
    vi.stubEnv("MODE", "mobile");
    const onOpenChange = panel("right", vi.fn(), { phoneShell: true });

    swipe(200, 320);
    expect(onOpenChange).not.toHaveBeenCalled();
    swipe(4, 140);
    expect(onOpenChange).toHaveBeenCalledTimes(1);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("leaves a bottom sheet to its own dismissal", () => {
    vi.stubEnv("MODE", "mobile");
    const onOpenChange = panel("bottom", vi.fn(), { phoneShell: true });
    swipe(4, 140);
    expect(onOpenChange).not.toHaveBeenCalled();
  });

  /**
   * The swipe that leaves a bottom sheet open must not close what it covers:
   * the reader would lose the screen they were on without seeing it go.
   */
  it("a swipe over a bottom sheet closes nothing under it either", () => {
    vi.stubEnv("MODE", "mobile");
    const card = vi.fn();
    const settings = vi.fn();
    render(
      <>
        <PhoneBackSwipe />
        <Sheet open onOpenChange={card}>
          <SheetContent side="right" aria-describedby={undefined}>
            <SheetTitle>Card</SheetTitle>
          </SheetContent>
        </Sheet>
        <Sheet open onOpenChange={settings}>
          <SheetContent side="bottom" aria-describedby={undefined}>
            <SheetTitle>Settings</SheetTitle>
          </SheetContent>
        </Sheet>
      </>,
    );
    swipe(4, 140);
    expect(settings).not.toHaveBeenCalled();
    expect(card).not.toHaveBeenCalled();
  });
});

describe("sheet on the desktop build", () => {
  it("keeps its compact close and takes no swipe", () => {
    const onOpenChange = panel("right");
    const close = screen.getByRole("button", { name: "Close" });
    expect(close.className).not.toMatch(/\bsize-11\b/);
    swipe(4, 140);
    expect(onOpenChange).not.toHaveBeenCalled();
  });
});

describe("back on a sheet", () => {
  it("closes it by the same path as its close button", () => {
    const onOpenChange = panel("right");
    expect(goBack()).toBe(true);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("is not offered once the sheet is gone", () => {
    render(
      <Sheet open={false}>
        <SheetContent>
          <SheetTitle>Card</SheetTitle>
        </SheetContent>
      </Sheet>,
    );
    expect(goBack()).toBe(false);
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
