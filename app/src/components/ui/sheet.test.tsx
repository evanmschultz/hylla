// @vitest-environment jsdom

import { goBack, useBackSwipe } from "@/lib/back";
import { isBackSwipe } from "@/mobile/backSwipe";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sheet, SheetClose, SheetContent, SheetTitle } from "./sheet";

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
    expect(close.className).toContain("top-[calc(var(--safe-top)+1rem)]");
    expect(close.getAttribute("data-size")).toBe("icon-touch");
    expect(screen.getByRole("dialog").className).toContain(
      "data-[side=right]:pt-[var(--safe-top)]",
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
    expect(close.getAttribute("data-size")).toBe("icon-sm");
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

describe("a closing sheet", () => {
  /**
   * Radix keeps a sheet drawn through its exit animation, which it tells by
   * the computed animation's name changing. jsdom computes none, so the
   * sheet's is given as the stylesheet's `data-closed` rules give it.
   */
  function slidesAway() {
    const real = window.getComputedStyle.bind(window);
    return vi
      .spyOn(window, "getComputedStyle")
      .mockImplementation((el, pseudo) => {
        const style = real(el, pseudo);
        if (!(el instanceof HTMLElement) || el.dataset.slot !== "sheet-content")
          return style;
        return new Proxy(style, {
          get(target, prop) {
            if (prop === "animationName")
              return el.dataset.state === "closed" ? "exit" : "enter";
            const value = Reflect.get(target, prop, target);
            return typeof value === "function" ? value.bind(target) : value;
          },
        });
      });
  }

  const tap = (el: HTMLElement) => {
    const touch = { pointerType: "touch", isPrimary: true, pointerId: 3 };
    fireEvent.pointerDown(el, touch);
    fireEvent.pointerUp(el, touch);
    fireEvent.click(el);
  };

  function closingPanel() {
    const onOpenChange = vi.fn();
    const pressed = vi.fn();
    const closed = vi.fn();
    const ui = (open: boolean) => (
      <Sheet open={open} onOpenChange={onOpenChange}>
        <SheetContent side="bottom" aria-describedby={undefined}>
          <SheetTitle>Keys</SheetTitle>
          <button
            type="button"
            onPointerDown={() => pressed("down")}
            onPointerUp={() => pressed("up")}
            onClick={() => pressed("click")}
          >
            Key
          </button>
          <SheetClose asChild>
            <button type="button" onClick={closed}>
              Done
            </button>
          </SheetClose>
        </SheetContent>
      </Sheet>
    );
    const view = render(ui(true));
    return {
      onOpenChange,
      pressed,
      closed,
      close: () => view.rerender(ui(false)),
    };
  }

  it("takes no press, lift or click while it slides away", () => {
    const spy = slidesAway();
    try {
      const { pressed, close } = closingPanel();
      const key = screen.getByRole("button", { name: "Key" });
      // Positive control: open, the key hears all three.
      tap(key);
      expect(pressed.mock.calls).toEqual([["down"], ["up"], ["click"]]);
      pressed.mockClear();

      const content = screen.getByRole("dialog");
      close();
      // Precondition: closing, and still on the page.
      expect(content.getAttribute("data-state")).toBe("closed");
      expect(key.isConnected).toBe(true);
      tap(key);
      expect(pressed).not.toHaveBeenCalled();
    } finally {
      spy.mockRestore();
    }
  });

  /**
   * Radix asks to close a sheet already closed for nothing, so what a close
   * does is told by what it runs of its own, as the keys sheet's does.
   */
  it("its close does nothing while it slides away", () => {
    const spy = slidesAway();
    try {
      const { onOpenChange, closed, close } = closingPanel();
      const button = screen.getByRole("button", { name: "Done" });
      // Positive control: open, the close runs its own and closes.
      tap(button);
      expect(closed).toHaveBeenCalledTimes(1);
      expect(onOpenChange).toHaveBeenCalledWith(false);
      closed.mockClear();

      close();
      expect(button.isConnected).toBe(true);
      tap(button);
      expect(closed).not.toHaveBeenCalled();
    } finally {
      spy.mockRestore();
    }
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
