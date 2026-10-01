// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GROW_SHARE, growCap, grownHeight, Textarea } from "./textarea";

/** One line of text and its padding, as the box measures it here. */
const ONE = 46;
const LINE = 20;

/** What a box holding `value` needs: jsdom lays nothing out. */
function need(value: string): number {
  return ONE + (value === "" ? 0 : value.split("\n").length - 1) * LINE;
}

beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(
    function (this: HTMLElement) {
      return this instanceof HTMLTextAreaElement ? need(this.value) : 0;
    },
  );
  vi.stubGlobal("innerHeight", 800);
});

// vitest here does not clean up after itself.
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function Controlled(props: { maxHeight?: number; autoGrow?: boolean }) {
  const [text, setText] = useState("");
  return (
    <Textarea
      aria-label="Note"
      value={text}
      onChange={(e) => setText(e.target.value)}
      {...props}
    />
  );
}

const box = () => screen.getByLabelText("Note") as HTMLTextAreaElement;
const type = (value: string) => fireEvent.change(box(), { target: { value } });
const lines = (n: number) => Array.from({ length: n }, () => "x").join("\n");

describe("growCap", () => {
  it("is a share of what shows of the screen", () => {
    expect(growCap(undefined, 800)).toBe(Math.floor(800 * GROW_SHARE));
    // With a phone's keyboard up, less shows, and the box may take less.
    expect(growCap(undefined, 471)).toBe(Math.floor(471 * GROW_SHARE));
  });

  it("is the caller's own room where that is smaller, never where it is larger", () => {
    expect(growCap(120, 800)).toBe(120);
    expect(growCap(5000, 800)).toBe(Math.floor(800 * GROW_SHARE));
  });
});

describe("grownHeight", () => {
  it("is what the text needs between one line and the cap", () => {
    expect(grownHeight(46, 46, 320)).toBe(46);
    expect(grownHeight(106, 46, 320)).toBe(106);
    expect(grownHeight(900, 46, 320)).toBe(320);
  });

  it("is never under one line, whatever the cap", () => {
    expect(grownHeight(900, 46, 20)).toBe(46);
    expect(grownHeight(0, 46, 320)).toBe(46);
  });
});

describe("Textarea", () => {
  it("starts as one line", () => {
    render(<Controlled />);
    expect(box().rows).toBe(1);
    expect(box().style.height).toBe(`${ONE}px`);
    expect(box().className).not.toMatch(/\bmin-h-16\b/);
    expect(box().style.overflowY).toBe("hidden");
  });

  it("grows a line at a time with what is typed, and shrinks as it is removed", () => {
    render(<Controlled />);
    type(lines(2));
    expect(box().style.height).toBe(`${ONE + LINE}px`);
    type(lines(5));
    expect(box().style.height).toBe(`${ONE + 4 * LINE}px`);
    type(lines(2));
    expect(box().style.height).toBe(`${ONE + LINE}px`);
    type("");
    expect(box().style.height).toBe(`${ONE}px`);
  });

  it("stops at its share of the screen, and scrolls inside from there", () => {
    render(<Controlled />);
    type(lines(60));
    expect(box().style.height).toBe(`${800 * GROW_SHARE}px`);
    expect(box().style.overflowY).toBe("auto");
  });

  it("takes its share of what the keyboard leaves showing", () => {
    const listeners = new Set<() => void>();
    const vv = {
      height: 800,
      addEventListener: (_: string, f: () => void) => listeners.add(f),
      removeEventListener: (_: string, f: () => void) => listeners.delete(f),
    };
    vi.stubGlobal("visualViewport", vv);
    render(<Controlled />);
    type(lines(60));
    expect(box().style.height).toBe(`${800 * GROW_SHARE}px`);

    // The keyboard comes up: less shows, and the box gives room back.
    vv.height = 450;
    for (const tell of listeners) tell();
    expect(box().style.height).toBe(`${450 * GROW_SHARE}px`);
  });

  it("never passes the room its caller has for it", () => {
    render(<Controlled maxHeight={100} />);
    type(lines(60));
    expect(box().style.height).toBe("100px");
  });

  it("grows a box nobody controls, from its own input", () => {
    render(<Textarea aria-label="Note" defaultValue="" />);
    expect(box().style.height).toBe(`${ONE}px`);
    box().value = lines(3);
    fireEvent.input(box());
    expect(box().style.height).toBe(`${ONE + 2 * LINE}px`);
  });

  it("is not fitted from a controlled box's own input, ahead of React reading the key", () => {
    const heights: number[] = [];
    function Told() {
      const [text, setText] = useState("");
      return (
        <Textarea
          aria-label="Note"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onHeightChange={(px) => heights.push(px)}
        />
      );
    }
    render(<Told />);
    expect(heights).toEqual([ONE]);
    // The raw event, as the browser fires it before React's own handler: a
    // height told from here re-renders the box with its old text.
    box().value = lines(3);
    box().dispatchEvent(new Event("input"));
    expect(heights).toEqual([ONE]);
  });

  it("tells its caller the height it took, once per change", () => {
    const told = vi.fn();
    function Told() {
      const [text, setText] = useState("");
      return (
        <Textarea
          aria-label="Note"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onHeightChange={told}
        />
      );
    }
    render(<Told />);
    type(lines(2));
    type(`${lines(2)} `);
    expect(told.mock.calls).toEqual([[ONE], [ONE + LINE]]);
  });

  it("leaves a height of the caller's own alone when told not to grow", () => {
    render(
      <Textarea
        aria-label="Note"
        autoGrow={false}
        defaultValue={lines(40)}
        style={{ height: 120 }}
      />,
    );
    expect(box().style.height).toBe("120px");
    expect(box().style.overflowY).toBe("");
    expect(box().getAttribute("rows")).toBeNull();
  });

  it("measures on a hidden copy, never by collapsing the box itself", () => {
    render(<Controlled />);
    const heights: string[] = [];
    const style = box().style;
    const set = vi.spyOn(style, "height", "set");
    set.mockImplementation((v: string) => {
      heights.push(v);
    });
    type(lines(3));
    // One write, of the height it ends at: no "0px" or "auto" on the way.
    expect(heights).toEqual([`${ONE + 2 * LINE}px`]);
    expect(document.querySelectorAll("textarea")).toHaveLength(1);
  });
});
