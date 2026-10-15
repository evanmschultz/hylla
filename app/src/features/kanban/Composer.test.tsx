// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  fitPinned,
  type PinnedFit,
  type PinnedParts,
  revealRefusal,
  SendRefused,
} from "./Composer";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

/**
 * A ten-name refusal in the comment box of the lane's real desktop app, as
 * measured there: a 44 px "To" row and label line, a 6 px gap, the words'
 * title and Dismiss 49 px into them, the box 134 px at its six lines and 44
 * px at one, Send 36 px tall, and the pinned area's 4 px top padding.
 */
function measured(area: number, said: number): PinnedParts {
  return {
    room: area - 4,
    gap: 6,
    head: 44 + 6,
    row: 44 + 6,
    said,
    saidLeast: 49 + 6,
    box: 134,
    boxLeast: 44,
    send: 6 + 36,
  };
}

/** Where each part's foot falls, in the area, as `fit` lays them out. */
function laidOut(p: PinnedParts, fit: PinnedFit) {
  const said = fit.saidMax ?? p.said;
  const box = fit.boxMax ?? p.box;
  return {
    said,
    box,
    foot: p.row + said + p.gap + box + p.send,
  };
}

describe("a refusal in a pinned box, at every size the desktop window allows", () => {
  // The pinned area's height, as the real app laid it out at each window
  // size, with the words' whole height at that width.
  it("800x600: the To row, the words, the kept text and Send all show, the words scrolling inside their own box", () => {
    const p = measured(349, 360);
    const fit = fitPinned(p);
    expect(fit.held).toBe("row");
    expect(fit.squeeze).toBe(false);
    const at = laidOut(p, fit);
    // Send's foot is inside the area: not below it, as a cap on the words
    // alone left it.
    expect(at.foot).toBeLessThanOrEqual(p.room);
    expect(at.said).toBeGreaterThanOrEqual(p.saidLeast);
    expect(at.said).toBeLessThan(p.said);
    expect(at.box).toBeGreaterThanOrEqual(p.boxLeast);
    // The real app's own: 129 px of words over 118 px of box.
    expect(fit).toEqual({
      held: "row",
      saidMax: 129,
      boxMax: 118,
      squeeze: false,
    });
  });

  it("640x480: all four still show, the box down to two lines and the words to their title", () => {
    const p = measured(232, 306);
    const fit = fitPinned(p);
    const at = laidOut(p, fit);
    expect(fit.held).toBe("row");
    expect(fit.squeeze).toBe(false);
    expect(at.foot).toBeLessThanOrEqual(p.room);
    expect(at.said).toBeGreaterThanOrEqual(p.saidLeast);
    expect(at.box).toBeGreaterThanOrEqual(p.boxLeast);
  });

  it("420x280: the area cannot show the least of each, so the thread gives way, then the To row and the words come first", () => {
    // With the thread at its floor: 82 px.
    const tight = fitPinned(measured(82, 280));
    expect(tight.squeeze).toBe(true);
    // With the thread given way: 125 px. Still short of the least of all
    // four (50 + 55 + 6 + 44 + 42 = 197 px), so the row and the words show,
    // and the box and Send are right under them, at one line.
    const p = measured(125, 280);
    const fit = fitPinned(p);
    expect(fit.held).toBe("row");
    expect(fit.squeeze).toBe(true);
    expect(fit.saidMax).toBe(p.room - p.row);
    expect(fit.saidMax).toBeGreaterThanOrEqual(p.saidLeast);
    expect(fit.boxMax).toBe(p.boxLeast);
  });

  it("holds nothing where even the To row and the words' title leave no room", () => {
    const fit = fitPinned(measured(90, 280));
    expect(fit).toEqual({
      held: "none",
      saidMax: null,
      boxMax: null,
      squeeze: true,
    });
  });

  it("1400x900: nothing is capped, and the label line is held with the row", () => {
    expect(fitPinned(measured(649, 360))).toEqual({
      held: "both",
      saidMax: null,
      boxMax: null,
      squeeze: false,
    });
  });

  it("gives the box its whole height back where short words leave it room", () => {
    const p = measured(349, 120);
    const fit = fitPinned(p);
    expect(fit.saidMax).toBeNull();
    expect(laidOut(p, fit).foot).toBe(p.room);
    expect(fit.boxMax).toBe(p.room - p.row - 120 - p.gap - p.send);
  });
});

describe("bringing a refusal into view", () => {
  /**
   * A pinned area as the real app lays it out at 800x600: its top at 181 px
   * with a 1 px border and 4 px top padding, the "To" row held at its top,
   * the form's 6 px gap, and the words, the box and Send in flow under it.
   * Every part moves up as the area scrolls.
   */
  function area(flow: { said: number; box: number; send: number }) {
    const el = document.createElement("div");
    el.style.paddingTop = "4px";
    const form = document.createElement("form");
    form.setAttribute("data-composer", "");
    form.style.rowGap = "6px";
    const held = document.createElement("div");
    held.setAttribute("data-composer-held", "");
    const said = document.createElement("div");
    const box = document.createElement("textarea");
    const send = document.createElement("button");
    form.append(held, said, box, send);
    el.append(form);
    document.body.append(el);
    const tops = new Map<Element, [number, number]>([
      [el, [181, 531]],
      [said, [flow.said, flow.said + 129]],
      [box, [flow.box, flow.box + 118]],
      [send, [flow.send, flow.send + 36]],
    ]);
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this === held ? 44 : 1;
      },
    );
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this === el ? 349 : 0;
      },
    );
    vi.spyOn(HTMLElement.prototype, "clientTop", "get").mockImplementation(
      function (this: HTMLElement) {
        return this === el ? 1 : 0;
      },
    );
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(
      function (this: Element) {
        const at = tops.get(this) ?? [0, 0];
        const by = this === el ? 0 : el.scrollTop;
        return { top: at[0] - by, bottom: at[1] - by } as DOMRect;
      },
    );
    return { el, said, box, send };
  }

  it("puts the words a gap under the held To row, clear of the area's top padding, with Send at the area's foot", () => {
    // In flow, before any scroll: the words at 236 + 50, Send's foot past
    // the area's.
    const a = area({ said: 286, box: 421, send: 545 });
    revealRefusal(a.box, a.said, a.el, a.send);
    // Scrolled so Send's foot meets the area's foot, 531, and no further:
    // the words start at 236, 6 px under the row held at 186 to 230.
    expect(a.el.scrollTop).toBe(50);
    const words = a.said.getBoundingClientRect().top;
    expect(words).toBe(236);
    expect(words).toBeGreaterThanOrEqual(182 + 4 + 44 + 6);
  });

  it("brings words scrolled under the held row back out, as after the window is resized", () => {
    // Scrolled 12 px too far: the words begin under the row.
    const a = area({ said: 286, box: 421, send: 545 });
    a.el.scrollTop = 62;
    revealRefusal(a.box, a.said, a.el, a.send);
    expect(a.said.getBoundingClientRect().top).toBe(236);
  });
});

describe("a refused send", () => {
  it("gives its words the alert's whole width: Dismiss sits on the title's line only", () => {
    render(
      <SendRefused
        what="Comment"
        failure={{
          message: "No one here is called @media or @ghost.",
          unsure: false,
        }}
        onDismiss={() => {}}
      />,
    );
    const alert = screen.getByRole("alert");
    const dismiss = screen.getByRole("button", { name: "Dismiss this error" });
    const title = alert.querySelector("[data-slot=alert-title]") as HTMLElement;
    const words = alert.querySelector(
      "[data-slot=alert-description]",
    ) as HTMLElement;
    expect(dismiss.parentElement).toBe(title.parentElement);
    expect(words.parentElement?.contains(dismiss)).toBe(false);
    expect(alert.className).toContain("flex-col");
  });
});
