// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { createPortal } from "react-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Fold, FoldBar } from "./fold-bar";

afterEach(cleanup);

/** A bar with words, a control of its own, and the part it folds. */
function Section({ onMenu = vi.fn() }: { onMenu?: () => void }) {
  const [folded, setFolded] = useState(true);
  return (
    <>
      <FoldBar
        folded={folded}
        onToggle={() => setFolded((was) => !was)}
        what="details"
        bodyId="body"
        data-testid="bar"
        controls={
          <button type="button" onClick={onMenu}>
            Menu
          </button>
        }
      >
        <span>Details</span>
      </FoldBar>
      <div id="body" hidden={folded}>
        The card's own words.
      </div>
    </>
  );
}

const arrow = () =>
  screen.getByRole("button", { name: /^(Show|Hide) details$/ });
const open = () => arrow().getAttribute("aria-expanded");

describe("a fold opens from its whole bar (DL-564)", () => {
  it("a compact arrow keeps the whole bar as its one press target", () => {
    const toggle = vi.fn();
    render(
      <FoldBar folded={false} onToggle={toggle} what="comment" compactArrow>
        <span>Comment</span>
      </FoldBar>,
    );
    const press = screen.getByRole("button", { name: "Hide comment" });
    const mark = press.parentElement?.querySelector("[data-fold-arrow]");
    expect(mark?.parentElement?.className).toContain("w-5");
    expect(press.className).toContain("absolute inset-0");
    expect(press.parentElement?.className).toContain("min-h-(--touch-target)");
    expect(screen.getAllByRole("button")).toHaveLength(1);
    fireEvent.click(mark as Element);
    expect(toggle).toHaveBeenCalledOnce();
  });
  it.each([
    ["its words", () => screen.getByText("Details")],
    ["the room between", () => screen.getByTestId("bar")],
    [
      "the arrow",
      () =>
        screen.getByTestId("bar").querySelector("[data-fold-arrow]") as Element,
    ],
    ["the arrow's button", arrow],
  ])("a click on %s opens it, and a second closes it", (_, part) => {
    render(<Section />);
    expect(open()).toBe("false");
    fireEvent.click(part());
    expect(open()).toBe("true");
    expect(arrow().getAttribute("aria-label")).toBe("Hide details");
    expect(
      screen.getByText("The card's own words.").closest("[hidden]"),
    ).toBeNull();
    fireEvent.click(part());
    expect(open()).toBe("false");
    expect(
      screen.getByText("The card's own words.").closest("[hidden]"),
    ).not.toBeNull();
  });

  it("a finger's tap on its words opens it once, the click after it ignored", () => {
    render(<Section />);
    const words = screen.getByText("Details");
    const at = { clientX: 5, clientY: 5 };
    fireEvent.pointerDown(words, { pointerType: "touch", pointerId: 1, ...at });
    fireEvent.pointerUp(words, { pointerType: "touch", pointerId: 1, ...at });
    // Open on the lift, before any click: WebKit may hold the click back.
    expect(open()).toBe("true");
    // The lift's default is cancelled, so the words' own default (a label
    // focusing its box) never raises the phone's keyboard.
    expect(
      fireEvent.touchEnd(words, { touches: [], changedTouches: [at] }),
    ).toBe(false);
    fireEvent.click(words);
    expect(open()).toBe("true");
  });

  it("a finger that drags across it, a scroll, leaves it as it was", () => {
    render(<Section />);
    const words = screen.getByText("Details");
    fireEvent.pointerDown(words, {
      pointerType: "touch",
      pointerId: 1,
      clientX: 5,
      clientY: 5,
    });
    fireEvent.pointerMove(words, {
      pointerType: "touch",
      pointerId: 1,
      clientX: 5,
      clientY: 60,
    });
    fireEvent.pointerUp(words, {
      pointerType: "touch",
      pointerId: 1,
      clientX: 5,
      clientY: 60,
    });
    expect(open()).toBe("false");
  });

  it("a control on the bar does its own work and never folds", () => {
    const onMenu = vi.fn();
    render(<Section onMenu={onMenu} />);
    const menu = screen.getByRole("button", { name: "Menu" });
    fireEvent.click(menu);
    fireEvent.pointerDown(menu, { pointerType: "touch", pointerId: 2 });
    fireEvent.pointerUp(menu, { pointerType: "touch", pointerId: 2 });
    expect(onMenu).toHaveBeenCalledTimes(1);
    expect(open()).toBe("false");
    // Down on it is its own too: it may take focus.
    expect(fireEvent.mouseDown(menu)).toBe(true);
  });

  it("a press in a menu a control on the bar opened elsewhere is the menu's, never a fold", () => {
    const onPick = vi.fn();
    function WithMenu() {
      const [folded, setFolded] = useState(true);
      return (
        <FoldBar
          folded={folded}
          onToggle={() => setFolded((was) => !was)}
          what="details"
          controls={createPortal(
            <div role="menu">
              <button
                type="button"
                role="menuitem"
                tabIndex={-1}
                onClick={onPick}
              >
                Move
              </button>
              <p>Pick a column.</p>
            </div>,
            document.body,
          )}
        >
          <span>Details</span>
        </FoldBar>
      );
    }
    render(<WithMenu />);
    for (const at of [
      screen.getByRole("menuitem", { name: "Move" }),
      screen.getByText("Pick a column."),
    ]) {
      fireEvent.pointerDown(at, { pointerType: "mouse", pointerId: 3 });
      fireEvent.pointerUp(at, { pointerType: "mouse", pointerId: 3 });
      fireEvent.click(at);
      // Down there keeps its own default, so the menu can take focus.
      expect(fireEvent.mouseDown(at)).toBe(true);
    }
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(open()).toBe("false");
  });

  it("a control among its words, as Back leads a header, does its own work and never folds", () => {
    const onBack = vi.fn();
    function Header() {
      const [folded, setFolded] = useState(false);
      return (
        <FoldBar
          folded={folded}
          onToggle={() => setFolded((was) => !was)}
          what="header"
          data-testid="head"
        >
          <div>
            <button type="button" onClick={onBack}>
              Back
            </button>
          </div>
        </FoldBar>
      );
    }
    render(<Header />);
    const press = screen.getByRole("button", { name: /header$/ });
    const back = screen.getByRole("button", { name: "Back" });
    fireEvent.click(back);
    fireEvent.pointerDown(back, { pointerType: "touch", pointerId: 3 });
    fireEvent.pointerUp(back, { pointerType: "touch", pointerId: 3 });
    expect(onBack).toHaveBeenCalledTimes(1);
    expect(press.getAttribute("aria-expanded")).toBe("true");
    // The room around it is the bar's.
    fireEvent.click(back.parentElement as HTMLElement);
    expect(press.getAttribute("aria-expanded")).toBe("false");
  });

  it.each([
    "Enter",
    " ",
  ])("%j on the bar's button opens and closes it", (key) => {
    render(<Section />);
    // A button's own Enter and Space end in a click, which jsdom does not
    // make: the keydown is checked to reach no handler of ours, then the
    // click the browser makes is sent.
    const press = arrow();
    press.focus();
    expect(fireEvent.keyDown(press, { key })).toBe(true);
    fireEvent.click(press);
    expect(open()).toBe("true");
    fireEvent.click(press);
    expect(open()).toBe("false");
    expect(document.activeElement).toBe(press);
  });

  it("is one button, named with its state, that says what it opens", () => {
    render(<Section />);
    const bar = screen.getByTestId("bar");
    const press = bar.querySelectorAll("[aria-expanded]");
    expect(press).toHaveLength(1);
    expect(press[0]).toBe(arrow());
    expect(arrow().getAttribute("aria-controls")).toBe("body");
    expect(arrow().getAttribute("aria-label")).toBe("Show details");
    expect(arrow().tagName).toBe("BUTTON");
  });

  // Layout is the browser's: these say what it is asked to draw, and the
  // Playwright and real-app tiers watch it drawn and pressed.
  it("makes its one button the whole bar, ringed when focused, with its words and controls drawn above it", () => {
    render(<Section />);
    const bar = screen.getByTestId("bar");
    const press = arrow();
    const classes = (el: Element) =>
      (el.getAttribute("class") ?? "").split(/\s+/);
    expect(classes(bar)).toEqual(
      expect.arrayContaining([
        "relative",
        // Every other child is positioned, so drawn after the button, and
        // lets a press through to it.
        "[&>:not([data-fold-press])]:relative",
        "[&>:not([data-fold-press])]:pointer-events-none",
      ]),
    );
    // A control among the words takes presses again, as on a card's header
    // Back does: every kind the bar treats as its own, and never its button.
    const takes = classes(bar).find((c) => c.endsWith(":pointer-events-auto"));
    expect(takes).toMatch(
      /^\[&_:is\(a\[href\],button,input,.*\):not\(\[data-fold-press\]\)\]:pointer-events-auto$/,
    );
    // The bar's own controls take their own presses again.
    const menu = screen.getByRole("button", { name: "Menu" });
    expect(classes(menu.closest("[data-fold-controls]") as Element)).toContain(
      "pointer-events-auto",
    );
    expect(classes(press)).toEqual(
      expect.arrayContaining([
        "absolute",
        "inset-0",
        "focus-visible:outline-2",
        "focus-visible:outline-ring",
      ]),
    );
    // First in the bar, so what comes after it is drawn over it.
    expect(bar.firstElementChild).toBe(press);
    // The arrow is a drawing inside the bar, not a second button.
    expect(
      bar.querySelector("[data-fold-arrow]")?.closest("button"),
    ).toBeNull();
  });

  it.each([
    [false, ["Menu", "arrow"]],
    [true, ["arrow", "Menu"]],
  ])("with arrowLeads %s, draws its arrow and controls in the order %j, the controls clear of the ring", (leads, order) => {
    render(
      <FoldBar
        folded
        onToggle={vi.fn()}
        what="details"
        data-testid="bar"
        arrowLeads={leads}
        controls={<button type="button">Menu</button>}
      >
        <span>Details</span>
      </FoldBar>,
    );
    const bar = screen.getByTestId("bar");
    const drawn = [
      ...bar.querySelectorAll("[data-fold-controls] button, [data-fold-arrow]"),
    ].map((el) =>
      el.hasAttribute("data-fold-arrow") ? "arrow" : el.textContent,
    );
    expect(drawn).toEqual(order);
    // Both orders keep the controls off the bar's edge and its focus ring.
    const controls = bar.querySelector("[data-fold-controls]");
    const own = (controls?.getAttribute("class") ?? "").split(/\s+/);
    expect(own).toContain("mr-3");
    // Leading, they narrow beside the arrow; ending, they take the room left.
    expect(own).toEqual(
      expect.arrayContaining(leads ? ["shrink"] : ["grow", "basis-0"]),
    );
    // Leading, the arrow never wraps away from the controls: they narrow
    // beside it instead, so it is never alone on a line.
    const row = (controls?.parentElement?.getAttribute("class") ?? "").split(
      /\s+/,
    );
    expect(row).toEqual(
      expect.arrayContaining([
        "ml-auto",
        "max-w-full",
        leads ? "flex-nowrap" : "flex-wrap",
        leads ? "items-start" : "items-center",
      ]),
    );
  });

  it.each([
    ["none", undefined],
    ["null", null],
    ["false", false],
  ])("with %s for controls, draws no row of controls, only the arrow", (_, controls) => {
    render(
      <FoldBar
        folded
        onToggle={vi.fn()}
        what="details"
        data-testid="bar"
        controls={controls}
      >
        <span>Details</span>
      </FoldBar>,
    );
    const bar = screen.getByTestId("bar");
    expect(bar.querySelector("[data-fold-controls]")).toBeNull();
    expect(bar.querySelector("[data-fold-arrow]")).not.toBeNull();
  });

  it("reaches into the room left of its column unless told not to", () => {
    const { rerender } = render(
      <FoldBar folded onToggle={vi.fn()} what="details" data-testid="bar">
        <span>Details</span>
      </FoldBar>,
    );
    expect(screen.getByTestId("bar").className.split(/\s+/)).toEqual(
      expect.arrayContaining(["-ml-2", "pl-2"]),
    );
    rerender(
      <FoldBar
        folded
        onToggle={vi.fn()}
        what="details"
        data-testid="bar"
        bleed={false}
      >
        <span>Details</span>
      </FoldBar>,
    );
    expect(screen.getByTestId("bar").className.split(/\s+/)).not.toContain(
      "-ml-2",
    );
  });

  it("is a finger's size: the bar's height is the touch target", () => {
    render(<Section />);
    expect(screen.getByTestId("bar").className).toContain(
      "min-h-(--touch-target)",
    );
  });

  it("a press on the bar never takes focus from the text being typed", () => {
    render(
      <>
        <textarea aria-label="Typing" />
        <Section />
      </>,
    );
    const box = screen.getByLabelText("Typing");
    box.focus();
    const words = screen.getByText("Details");
    expect(fireEvent.mouseDown(words)).toBe(false);
    fireEvent.click(words);
    expect(open()).toBe("true");
    expect(document.activeElement).toBe(box);
  });
});

describe("a Fold holds its bar and its part", () => {
  it("starts folded, and names the arrow from its title", () => {
    render(
      <Fold title="Phone fingerprint" testId="fold">
        AB:CD
      </Fold>,
    );
    const press = screen.getByRole("button", {
      name: "Show phone fingerprint",
    });
    expect(press.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByText("AB:CD").closest("[hidden]")).not.toBeNull();
    fireEvent.click(screen.getByText("Phone fingerprint"));
    expect(screen.getByText("AB:CD").closest("[hidden]")).toBeNull();
    expect(press.getAttribute("aria-controls")).toBe(
      screen.getByText("AB:CD").id,
    );
  });

  it("keeps a capital the title starts with when the next one is too", () => {
    render(<Fold title="LSP servers">x</Fold>);
    expect(
      screen.getByRole("button", { name: "Show LSP servers" }),
    ).toBeTruthy();
  });

  it("held by its caller, says each change and shows what it is told", () => {
    const told = vi.fn();
    const { rerender } = render(
      <Fold title="More settings" folded={true} onFoldedChange={told}>
        x
      </Fold>,
    );
    fireEvent.click(screen.getByText("More settings"));
    expect(told).toHaveBeenCalledWith(false);
    expect(screen.getByText("x").closest("[hidden]")).not.toBeNull();
    rerender(
      <Fold title="More settings" folded={false} onFoldedChange={told}>
        x
      </Fold>,
    );
    expect(screen.getByText("x").closest("[hidden]")).toBeNull();
  });

  it("with ofId, is named by its own words then the named element's", () => {
    render(
      <>
        <h4 id="q">Which layout?</h4>
        <Fold title="Full question" ofId="q">
          The long reasons.
        </Fold>
      </>,
    );
    expect(
      screen.getByRole("button", { name: "Show full question Which layout?" }),
    ).toBeTruthy();
  });
});
