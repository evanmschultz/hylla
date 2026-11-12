// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  Composer,
  detailRoom,
  fitPinned,
  fitsWithThread,
  type PinnedFit,
  type PinnedParts,
  pinnedBoxRoom,
  revealRefusal,
  revealTyping,
  roomAbove,
  SendRefused,
  saidLeastOf,
} from "./Composer";
import { desktop } from "./desktop.test-support";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  clearMocks();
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

describe("optional send detail allocation", () => {
  it("reserves recipients, the editor and every send control before detail", () => {
    expect(
      detailRoom({
        room: 480,
        reserved: 200,
        essential: 240,
        detail: 500,
        least: 18,
      }),
    ).toBe(40);
    expect(
      detailRoom({
        room: 480,
        reserved: 230,
        essential: 240,
        detail: 500,
        least: 18,
      }),
    ).toBe(18);
  });

  it("does not grow short detail, and retains a scrollable line in the smallest fallback", () => {
    expect(
      detailRoom({
        room: 600,
        reserved: 200,
        essential: 240,
        detail: 30,
        least: 18,
      }),
    ).toBe(30);
    expect(
      detailRoom({
        room: 120,
        reserved: 200,
        essential: 240,
        detail: 500,
        least: 18,
      }),
    ).toBe(18);
  });
});

describe("what is said over a pinned box that must show whole", () => {
  // The draft clash holds two texts the person chooses between: each is
  // read whole, so the thread gives way rather than the words scrolling in
  // a small box of their own (Rule Zero).
  const parts = {
    said: 360,
    titleFoot: 0,
    edgeTop: 1,
    gap: 6,
    lastBottom: 0,
    edgeBottom: 1,
    whoRoom: 44 + 6,
  };

  it("is never capped, at every height from a phone's to a desktop's", () => {
    for (const area of [120, 200, 349, 500, 649]) {
      const p = {
        ...measured(area, parts.said),
        saidLeast: saidLeastOf({ ...parts, whole: true }),
      };
      expect(fitPinned(p).saidMax, `area ${area}`).toBeNull();
    }
  });

  it("while a refusal that may scroll keeps its title and Dismiss as its least", () => {
    expect(saidLeastOf({ ...parts, whole: false, titleFoot: 49 })).toBe(
      Math.ceil(1 + 49 + 6 + 0 + 1),
    );
    // The line under the title's last words counts too.
    expect(
      saidLeastOf({ ...parts, whole: false, titleFoot: 49, lastBottom: 12.5 }),
    ).toBe(Math.ceil(1 + 49 + 6 + 12.5 + 1));
    expect(saidLeastOf({ ...parts, whole: false })).toBe(44 + 6);
  });
});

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

describe("a draft notice over a pinned box, with the area's foot padding", () => {
  // A card deleted under a draft: its notice read whole, two lines of words
  // in the box, and the 12 px the pinned area keeps under its last part.
  // Left out where all is to show unscrolled, that padding scrolled the
  // area, and the held "To" row covered the notice's first line.
  const notice = (area: number): PinnedParts => ({
    ...measured(area, 68),
    saidLeast: 68,
    box: 80,
    foot: 12,
  });
  const whole = 50 + 68 + 6 + 80 + 42 + 12;

  it("holds the row with nothing capped only where the padding fits too", () => {
    expect(fitPinned({ ...notice(0), room: whole })).toEqual({
      held: "row",
      saidMax: null,
      boxMax: null,
      squeeze: false,
    });
  });

  it("holds the label line too only where it and the padding fit", () => {
    expect(fitPinned({ ...notice(0), room: 50 + whole })).toEqual({
      held: "both",
      saidMax: null,
      boxMax: null,
      squeeze: false,
    });
  });

  it("one pixel short, gives the box less so the padding still fits", () => {
    const p = { ...notice(0), room: whole - 1 };
    const fit = fitPinned(p);
    expect(fit).toEqual({
      held: "row",
      saidMax: null,
      boxMax: 79,
      squeeze: false,
    });
    expect(laidOut(p, fit).foot + 12).toBe(p.room);
  });
});

describe("the pinned editor's room without a refusal", () => {
  const parts = {
    room: 301 - 4,
    gap: 6,
    send: 309 - 134,
    foot: 12,
    boxLeast: 44,
  };

  it.each([
    ["both", 100],
    ["row", 50],
    ["line", 50],
  ] as const)("caps the editor below the held %s controls", (_mode, held) => {
    const cap = pinnedBoxRoom({ ...parts, held });
    expect(cap).toBe(Math.max(44, 297 - held - 6 - 175 - 12));
    expect(cap).toBeLessThan(134);
  });

  it("keeps the row, one line, the whole footer and padding inside the area", () => {
    const held = 50;
    const cap = pinnedBoxRoom({ ...parts, held });
    expect(cap).toBe(54);
    expect(held + parts.gap + cap + parts.send + parts.foot).toBe(parts.room);
  });

  it("returns room as the area grows and keeps one line in a smaller area", () => {
    expect(pinnedBoxRoom({ ...parts, held: 100, room: 649 })).toBe(356);
    expect(pinnedBoxRoom({ ...parts, held: 50, room: 200 })).toBe(44);
  });
});

describe("the room a pinned area can take from the thread over it", () => {
  // The card's shape: a panel holding the thread, then a `contents` fieldset
  // holding the pinned area. jsdom lays nothing out, so heights are given.
  const card = (threadLeast: string, overflow = "auto", holds = 552) => {
    const panel = document.createElement("div");
    const thread = document.createElement("div");
    const fieldset = document.createElement("fieldset");
    const area = document.createElement("div");
    thread.style.minHeight = threadLeast;
    thread.style.overflowY = overflow;
    fieldset.style.display = "contents";
    fieldset.append(area);
    panel.append(thread, fieldset);
    document.body.append(panel);
    Object.defineProperty(panel, "clientHeight", { value: 800 });
    Object.defineProperty(thread, "clientHeight", { value: holds });
    return area;
  };
  afterEach(() => document.body.replaceChildren());

  it.each([
    ["min(96px, 25%)", 552 - 96],
    ["min(96px, 10%)", 552 - 80],
    ["25%", 552 - 200],
    ["0px", 552],
  ])("with the thread's least at %s, gives the rest of the thread", (least, room) => {
    expect(roomAbove(card(least))).toBe(room);
  });

  it("gives a squeezed thread back only where the area keeps what it needs", () => {
    // Given way, the thread holds 20 px of the 800; its least back is 96 px,
    // read before it gave way, so the area would lose 76 of its 300.
    const area = card("0px", "auto", 20);
    Object.defineProperty(area, "clientHeight", { value: 300 });
    const floor = "min(96px, 25%)";
    expect(fitsWithThread(area, 224, floor)).toBe(true);
    expect(fitsWithThread(area, 225, floor)).toBe(false);
    // Unknown, it is tried.
    expect(fitsWithThread(area, null, floor)).toBe(true);
    expect(fitsWithThread(area, 225, null)).toBe(true);
  });

  it("gives nothing from a thread already at its least, or from no scroller", () => {
    expect(roomAbove(card("600px"))).toBe(0);
    expect(roomAbove(card("0px", "visible"))).toBe(0);
    const alone = document.createElement("div");
    document.body.append(alone);
    expect(roomAbove(alone)).toBe(0);
  });
});

describe("bringing a refusal into view", () => {
  // What a test puts on the page goes after it, passing or not: a tab bar
  // left behind covers the next test's area.
  let placed: Element[] = [];
  afterEach(() => {
    for (const el of placed) el.remove();
    placed = [];
  });

  /**
   * A pinned area as the real app lays it out at 800x600: its top at 181 px
   * with a 1 px border and 4 px top padding, the "To" row held at its top,
   * from 186 to 230, the form's 6 px gap, and the words, 129 px unless
   * `saidHeight` says, the box, its last 20 px line over 8 px of padding,
   * and Send in flow under it. Every part in flow moves up as the area
   * scrolls. With `barOver`, the phone's tab bar is drawn over the area's
   * last `barOver` px, and stays where it is as the area scrolls.
   */
  function area(
    flow: { said: number; box: number; send: number },
    opts: { saidHeight?: number; barOver?: number } = {},
  ) {
    const el = document.createElement("div");
    el.style.paddingTop = "4px";
    const form = document.createElement("form");
    form.setAttribute("data-composer", "");
    form.style.rowGap = "6px";
    const held = document.createElement("div");
    held.setAttribute("data-composer-held", "");
    const said = document.createElement("div");
    const box = document.createElement("textarea");
    box.style.lineHeight = "20px";
    box.style.paddingBottom = "8px";
    const send = document.createElement("button");
    form.append(held, said, box, send);
    el.append(form);
    document.body.append(el);
    placed.push(el);
    const tops = new Map<Element, [number, number]>([
      [el, [181, 531]],
      [held, [186, 230]],
      [said, [flow.said, flow.said + (opts.saidHeight ?? 129)]],
      [box, [flow.box, flow.box + 118]],
      [send, [flow.send, flow.send + 36]],
    ]);
    // Held and the bar do not move with the area's scroll.
    const still = new Set<Element>([el, held]);
    if (opts.barOver !== undefined) {
      const bar = document.createElement("nav");
      bar.setAttribute("data-phone-tab-bar", "");
      document.body.append(bar);
      placed.push(bar);
      tops.set(bar, [531 - opts.barOver, 531 - opts.barOver + 83]);
      still.add(bar);
    }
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
        const by = still.has(this) ? 0 : el.scrollTop;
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

  it("clears a revealed one-line refusal editor below the actual held row when Send has room", () => {
    const a = area({ said: 200, box: 220, send: 270 });
    a.box.style.lineHeight = "18px";
    a.box.style.paddingTop = "12px";
    a.box.style.paddingBottom = "12px";
    a.box.style.border = "1px solid transparent";
    a.el.scrollTop = 40;
    a.said.getBoundingClientRect = () =>
      ({ top: 280 - a.el.scrollTop, bottom: 290 - a.el.scrollTop }) as DOMRect;
    a.box.getBoundingClientRect = () =>
      ({
        top: 260 - a.el.scrollTop,
        bottom: 304 - a.el.scrollTop,
        height: 44,
      }) as DOMRect;
    revealRefusal(a.box, a.said, a.el, a.send);
    expect(a.el.scrollTop).toBe(30);
    expect(a.box.getBoundingClientRect().top).toBe(230);
  });

  it("brings words scrolled under the held row back out, as after the window is resized", () => {
    // Scrolled 12 px too far: the words begin under the row.
    const a = area({ said: 286, box: 421, send: 545 });
    a.el.scrollTop = 62;
    revealRefusal(a.box, a.said, a.el, a.send);
    expect(a.said.getBoundingClientRect().top).toBe(236);
  });

  it("shows a refusal just come whole though the box is typed in, and yields to the typed line after", () => {
    // Send's foot 90 px past the area's foot: the words and Send do not both
    // fit. Scrolled 50 px too far, the words begin under the held row.
    const a = area({ said: 286, box: 461, send: 585 });
    a.el.scrollTop = 100;
    a.box.focus();
    // Typed in, the words come back only as far as Send stays in sight.
    revealRefusal(a.box, a.said, a.el, a.send);
    expect(a.el.scrollTop).toBe(90);
    // Just come, the words show whole from their top.
    revealRefusal(a.box, a.said, a.el, a.send, true);
    expect(a.said.getBoundingClientRect().top).toBe(236);
  });

  // Short words, 60 px: the words, the box and Send end at 512, inside the
  // area's 531 px foot, so nothing moves until the tab bar covers that foot.
  const SHORT = { said: 286, box: 352, send: 476 };

  it("leaves a refusal that fits where it is, with no tab bar over the area", () => {
    const a = area(SHORT, { saidHeight: 60 });
    revealRefusal(a.box, a.said, a.el, a.send);
    expect(a.el.scrollTop).toBe(0);
  });

  it("brings Send out from under the phone's tab bar drawn over the area's foot", () => {
    // The bar's top at 491: the area's last 40 px are no room. Counted as
    // room, Send's foot stayed at 512, under the bar.
    const a = area(SHORT, { saidHeight: 60, barOver: 40 });
    revealRefusal(a.box, a.said, a.el, a.send);
    expect(a.el.scrollTop).toBe(21);
    expect(a.send.getBoundingClientRect().bottom).toBe(491);
    expect(a.said.getBoundingClientRect().top).toBeGreaterThanOrEqual(236);
  });
});

describe("keeping the line being typed and Send in view", () => {
  let placed: Element[] = [];
  afterEach(() => {
    for (const el of placed) el.remove();
    placed = [];
  });

  /**
   * The pinned area of `bringing a refusal into view`, no refusal showing:
   * the "To" row held from 186 to 230, the box from 421 to 539, its last
   * line from 511, and Send from 545 to 581, past the area's 531 px foot.
   */
  function typing(barOver?: number) {
    const el = document.createElement("div");
    const form = document.createElement("form");
    form.setAttribute("data-composer", "");
    const held = document.createElement("div");
    held.setAttribute("data-composer-held", "");
    const box = document.createElement("textarea");
    box.style.lineHeight = "20px";
    box.style.paddingBottom = "8px";
    const send = document.createElement("button");
    form.append(held, box, send);
    el.append(form);
    document.body.append(el);
    placed.push(el);
    const tops = new Map<Element, [number, number]>([
      [el, [181, 531]],
      [held, [186, 230]],
      [box, [421, 539]],
      [send, [545, 581]],
    ]);
    const still = new Set<Element>([el, held]);
    if (barOver !== undefined) {
      const bar = document.createElement("nav");
      bar.setAttribute("data-phone-tab-bar", "");
      document.body.append(bar);
      placed.push(bar);
      tops.set(bar, [531 - barOver, 531 - barOver + 83]);
      still.add(bar);
    }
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
        const by = still.has(this) ? 0 : el.scrollTop;
        return { top: at[0] - by, bottom: at[1] - by } as DOMRect;
      },
    );
    return { el, held, box, send };
  }

  it("keeps a short capped editor's whole target below the held row", () => {
    const a = typing();
    a.el.scrollTop = 40;
    a.box.style.border = "1px solid transparent";
    a.box.style.paddingTop = "12px";
    a.box.style.paddingBottom = "12px";
    a.box.style.lineHeight = "18px";
    a.box.getBoundingClientRect = () =>
      ({
        top: 260 - a.el.scrollTop,
        bottom: 304 - a.el.scrollTop,
        height: 44,
      }) as DOMRect;
    a.send.getBoundingClientRect = () =>
      ({
        top: 310 - a.el.scrollTop,
        bottom: 346 - a.el.scrollTop,
        height: 36,
      }) as DOMRect;
    revealTyping(a.box, a.send, a.el);
    const heldFoot = a.held.getBoundingClientRect().bottom;
    expect(a.el.scrollTop).toBeGreaterThanOrEqual(0);
    expect(a.box.getBoundingClientRect().top).toBeGreaterThanOrEqual(heldFoot);
    expect(
      a.box.getBoundingClientRect().bottom - heldFoot,
    ).toBeGreaterThanOrEqual(44);
  });

  it("does not scroll a short editor under the held row to reveal a lower Send", () => {
    const a = typing();
    a.el.scrollTop = 40;
    a.box.style.border = "1px solid transparent";
    a.box.style.paddingTop = "12px";
    a.box.style.paddingBottom = "12px";
    a.box.style.lineHeight = "18px";
    a.box.getBoundingClientRect = () =>
      ({
        top: 280 - a.el.scrollTop,
        bottom: 324 - a.el.scrollTop,
        height: 44,
      }) as DOMRect;
    a.send.getBoundingClientRect = () =>
      ({
        top: 550 - a.el.scrollTop,
        bottom: 586 - a.el.scrollTop,
        height: 36,
      }) as DOMRect;
    revealTyping(a.box, a.send, a.el);
    expect(a.box.getBoundingClientRect().top).toBeGreaterThanOrEqual(
      a.held.getBoundingClientRect().bottom,
    );
    expect(a.el.scrollTop).toBe(50);
  });

  it("scrolls Send's foot to the area's foot, with no tab bar over it", () => {
    const a = typing();
    revealTyping(a.box, a.send, a.el);
    expect(a.el.scrollTop).toBe(50);
    expect(a.send.getBoundingClientRect().bottom).toBe(531);
  });

  it("scrolls Send's foot to the tab bar's top where the bar is drawn over the area", () => {
    // The bar's top at 491. Counted as room, Send's foot stopped at 531,
    // 40 px under the bar.
    const a = typing(40);
    revealTyping(a.box, a.send, a.el);
    expect(a.el.scrollTop).toBe(90);
    expect(a.send.getBoundingClientRect().bottom).toBe(491);
  });

  it("counts the line's room from where a held row stops, not where it is drawn", () => {
    // A sideways phone's Preview: the "To" row held under a label line that
    // scrolls away, drawn from 220 to 264 and stuck, once scrolled, at the
    // area's top inside its 4 px padding, 170 to 214. The preview's line
    // from 286, Send from 320 to 356, past the area's 328 px foot. Counted
    // from the row as drawn, the line's room was 22 px and Send stayed 6 px
    // under the bar over the keyboard.
    const el = document.createElement("div");
    el.style.paddingTop = "4px";
    const form = document.createElement("form");
    form.setAttribute("data-composer", "");
    const held = document.createElement("div");
    held.setAttribute("data-composer-held", "");
    const shown = document.createElement("section");
    shown.style.lineHeight = "20px";
    shown.style.paddingBottom = "8px";
    const send = document.createElement("button");
    form.append(held, shown, send);
    el.append(form);
    document.body.append(el);
    placed.push(el);
    const tops = new Map<Element, [number, number]>([
      [el, [165, 328]],
      [held, [220, 264]],
      [shown, [270, 314]],
      [send, [320, 356]],
    ]);
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this === held ? 44 : 1;
      },
    );
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this === el ? 162 : 0;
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
    revealTyping(shown, send, el);
    expect(el.scrollTop).toBe(28);
    expect(send.getBoundingClientRect().bottom).toBe(328);
  });
});

describe("a pinned composer's active picker", () => {
  function openedPicker() {
    const observers: {
      targets: Element[];
      disconnect: ReturnType<typeof vi.fn>;
    }[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        targets: Element[] = [];
        disconnect = vi.fn();
        constructor() {
          observers.push(this);
        }
        observe(target: Element) {
          this.targets.push(target);
        }
      },
    );
    let area: HTMLElement | undefined;
    const rect = (top: number, height: number) =>
      DOMRect.fromRect({ y: top, height, width: 300 });
    const bounds = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockImplementation(function (this: HTMLElement) {
        if (this === area) return rect(0, 300);
        if (this.hasAttribute("data-composer-held"))
          return rect(0, 80 - Math.min(area?.scrollTop ?? 0, 20));
        if (this.hasAttribute("data-mention-picker")) return rect(100, 120);
        if (this.getAttribute("role") === "listbox") return rect(110, 100);
        return rect(0, 0);
      });
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this === area ? 300 : 0;
      },
    );
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this.getAttribute("role") === "listbox" ||
          this.hasAttribute("data-composer-held")
          ? 40
          : 0;
      },
    );
    const { client } = desktop({});
    function Writer() {
      const [text, setText] = useState("");
      return (
        <div
          ref={(el) => {
            area = el ?? undefined;
          }}
        >
          <Composer
            client={client}
            testId="picker-composer"
            label="Comment"
            text={text}
            setText={setText}
            files={[]}
            setFiles={() => {}}
            filesLabel="Files"
            filesTestId="picker-files"
            sending={false}
            sendable={false}
            sendLabel="Send"
            onSend={() => {}}
            withoutFiles
            previewOf="comment"
            previewUnder={2}
            maxLines={6}
            fold={{ folded: false, onToggle: () => {}, what: "comment box" }}
            recipients={{
              picked: [],
              choices: ["planner"],
              onChange: () => {},
            }}
            linking={{ links: [], setLinks: () => {} }}
          />
        </div>
      );
    }
    const view = render(<Writer />);
    if (area === undefined) throw new Error("no pinned area");
    const add = vi.spyOn(area, "addEventListener");
    const remove = vi.spyOn(area, "removeEventListener");
    const box = screen.getByRole("textbox", { name: "Comment" });
    fireEvent.change(box, { target: { value: "@", selectionStart: 1 } });
    const list = screen.getByRole("listbox", { name: "Who to mention" });
    const picker = list.parentElement;
    if (picker === null) throw new Error("no mention picker");
    const pinnedArea = area;
    const observer = [...observers]
      .reverse()
      .find(
        (o) => o.targets.includes(picker) && o.targets.includes(pinnedArea),
      );
    if (observer === undefined)
      throw new Error("picker has no resize observer");
    expect(list.style.maxHeight).toBe("min(18rem, 200px)");
    return { ...view, area, box, list, picker, observer, bounds, add, remove };
  }

  it("refits the open list on an area scroll without a resize", () => {
    const { area, list } = openedPicker();
    area.scrollTop = 20;
    fireEvent.scroll(area);
    expect(list.style.maxHeight).toBe("min(18rem, 220px)");
  });

  it.each([
    "close",
    "unmount",
  ])("%s releases the picker listener and observer", (end) => {
    const a = openedPicker();
    const registered = a.add.mock.calls.filter(([kind]) => kind === "scroll");
    expect(registered).toHaveLength(1);
    const callback = registered[0][1];
    expect(a.observer.disconnect).not.toHaveBeenCalled();
    if (end === "close") fireEvent.keyDown(a.box, { key: "Escape" });
    else a.unmount();
    expect(
      screen.queryByRole("listbox", { name: "Who to mention" }),
    ).toBeNull();
    expect(a.remove).toHaveBeenCalledWith("scroll", callback);
    expect(a.observer.disconnect).toHaveBeenCalledTimes(1);
    a.bounds.mockClear();
    fireEvent.scroll(a.area);
    expect(a.bounds.mock.contexts).not.toContain(a.picker);
  });
});

describe("safety region arrow scrolling", () => {
  const region = () => {
    render(
      <SendRefused
        what="Comment"
        failure={{ message: "transport failed", unsure: true }}
        onDismiss={() => {}}
      />,
    );
    const el = screen.getByRole("region", {
      name: "Send safety guidance; scroll for more",
    });
    el.style.lineHeight = "18px";
    Object.defineProperties(el, {
      clientHeight: { configurable: true, value: 66 },
      scrollHeight: { configurable: true, value: 116 },
    });
    return el;
  };
  it("scrolls one line down and up, and bounds the ends", () => {
    const el = region();
    expect(fireEvent.keyDown(el, { key: "ArrowDown" })).toBe(false);
    expect(el.scrollTop).toBe(18);
    fireEvent.keyDown(el, { key: "ArrowUp" });
    expect(el.scrollTop).toBe(0);
    el.scrollTop = 48;
    fireEvent.keyDown(el, { key: "ArrowDown" });
    expect(el.scrollTop).toBe(50);
    el.scrollTop = 2;
    fireEvent.keyDown(el, { key: "ArrowUp" });
    expect(el.scrollTop).toBe(0);
  });
  it.each([
    "ctrlKey",
    "altKey",
    "metaKey",
    "shiftKey",
  ])("leaves %s combinations alone", (modifier) => {
    const el = region();
    expect(fireEvent.keyDown(el, { key: "ArrowDown", [modifier]: true })).toBe(
      true,
    );
    expect(el.scrollTop).toBe(0);
  });
  it("leaves non-overflow, other keys and descendant controls alone", () => {
    const el = region();
    expect(fireEvent.keyDown(el, { key: "End" })).toBe(true);
    const button = document.createElement("button");
    el.append(button);
    expect(fireEvent.keyDown(button, { key: "ArrowDown" })).toBe(true);
    Object.defineProperty(el, "scrollHeight", { value: 66 });
    expect(fireEvent.keyDown(el, { key: "ArrowDown" })).toBe(true);
    expect(el.scrollTop).toBe(0);
  });
});

describe("a refused send", () => {
  it("keeps a realistic long refused-retry reason first and complete in the focusable safety region", () => {
    const reason = `Missing recipients: ${Array.from({ length: 80 }, (_, i) => `fixture-person-${i}`).join(", ")}`;
    const detail = "Read failure: retained diagnostic line.\n".repeat(200);
    render(
      <SendRefused
        what="Comment"
        failure={{
          message: "Original timeout",
          detail,
          unsure: true,
          retryRefused: reason,
        }}
        onDismiss={() => {}}
      />,
    );
    const safety = screen.getByRole("region", {
      name: "Send safety guidance; scroll for more",
    });
    expect(safety.getAttribute("tabindex")).toBe("0");
    expect(
      safety.querySelector("[data-composer-first-safety]")?.textContent,
    ).toBe(`Retry refused: ${reason}`);
    expect(safety.textContent).toContain(
      "Earlier try may be saved. Check before editing.",
    );
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    expect(
      screen.getByRole("region", { name: "Send confirmation details" })
        .textContent,
    ).toContain(detail);
    expect(
      screen.getByText("No reply yet").closest("[data-composer-safety]"),
    ).toBeNull();
  });
  it.each([
    true,
    false,
  ])("keeps whole treatment only for uncertainty: %s", (unsure) => {
    render(
      <SendRefused
        what="Comment"
        failure={{
          message: "Refused",
          detail: "Long detail. ".repeat(200),
          unsure,
        }}
        onDismiss={() => {}}
      />,
    );
    expect(screen.getByRole("alert").hasAttribute("data-composer-whole")).toBe(
      unsure,
    );
    fireEvent.click(screen.getByRole("button", { name: "Show more" }));
    const details = screen.queryByRole("region", {
      name: "Send confirmation details",
    });
    if (unsure) {
      expect(details?.className).toContain("overflow-y-auto");
      expect(details?.className).toContain("max-h-24");
      expect(details?.getAttribute("tabindex")).toBe("0");
    } else expect(details).toBeNull();
  });
  it("keeps distinct refusal message and detail separated in More", () => {
    render(
      <SendRefused
        what="Comment"
        failure={{
          message: "Original refusal.",
          detail: "Read detail.",
          unsure: true,
        }}
        onDismiss={() => {}}
      />,
    );
    const more = screen.getByRole("button", { name: "Show more" });
    fireEvent.click(more);
    expect(screen.getByRole("alert").textContent).toContain(
      "Original refusal.\nRead detail.",
    );
  });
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
