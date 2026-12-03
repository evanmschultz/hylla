import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  createFlowHover,
  HOVER_REST_MS,
  hoverPlace,
  hoversWith,
} from "./flowHover";

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("hoversWith", () => {
  it("opens for a mouse or a pen, never for a finger or an unknown pointer", () => {
    const cases: [string, boolean][] = [
      ["mouse", true],
      ["pen", true],
      ["touch", false],
      ["", false],
    ];
    for (const [type, hovers] of cases) {
      expect(hoversWith(type), type).toBe(hovers);
    }
  });
});

describe("createFlowHover", () => {
  /** A hover whose every change is logged, as "id" or "-". */
  const logged = () => {
    const log: string[] = [];
    const hover = createFlowHover((id) => log.push(id ?? "-"));
    return { hover, log };
  };

  it("rests 100 ms", () => {
    expect(HOVER_REST_MS).toBe(100);
  });

  it("shows a box only after the pointer rests on it, and as the table says", () => {
    type Step =
      | { at: "rest"; id: string; type?: string }
      | { at: "focus"; id: string }
      | { at: "wait"; ms: number }
      | { at: "clear" };
    const cases: {
      name: string;
      steps: Step[];
      log: string[];
      over: string | null;
    }[] = [
      {
        name: "99 ms is not a rest",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 99 },
        ],
        log: [],
        over: "a",
      },
      {
        name: "100 ms is",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 100 },
        ],
        log: ["a"],
        over: "a",
      },
      {
        name: "a pen rests too",
        steps: [
          { at: "rest", id: "a", type: "pen" },
          { at: "wait", ms: 100 },
        ],
        log: ["a"],
        over: "a",
      },
      {
        name: "a finger never does",
        steps: [
          { at: "rest", id: "a", type: "touch" },
          { at: "wait", ms: 500 },
        ],
        log: [],
        over: null,
      },
      {
        name: "keyboard focus rests as a pointer does",
        steps: [
          { at: "focus", id: "a" },
          { at: "wait", ms: 100 },
        ],
        log: ["a"],
        over: "a",
      },
      {
        name: "moving on the same box keeps the rest running",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 60 },
          { at: "rest", id: "a" },
          { at: "wait", ms: 40 },
        ],
        log: ["a"],
        over: "a",
      },
      {
        name: "another box starts the rest again",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 60 },
          { at: "rest", id: "b" },
          { at: "wait", ms: 60 },
        ],
        log: [],
        over: "b",
      },
      {
        name: "another box hides the shown one at once and shows itself after its rest",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 100 },
          { at: "rest", id: "b" },
          { at: "wait", ms: 99 },
          { at: "wait", ms: 1 },
        ],
        log: ["a", "-", "b"],
        over: "b",
      },
      {
        name: "clear before the rest shows nothing",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 50 },
          { at: "clear" },
          { at: "wait", ms: 500 },
        ],
        log: [],
        over: null,
      },
      {
        name: "clear hides a shown box",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 100 },
          { at: "clear" },
        ],
        log: ["a", "-"],
        over: null,
      },
      {
        name: "clear with nothing shown tells nothing",
        steps: [{ at: "clear" }, { at: "clear" }],
        log: [],
        over: null,
      },
      {
        name: "a finger leaves a shown box as it is",
        steps: [
          { at: "rest", id: "a" },
          { at: "wait", ms: 100 },
          { at: "rest", id: "b", type: "touch" },
        ],
        log: ["a"],
        over: "a",
      },
    ];
    for (const c of cases) {
      const { hover, log } = logged();
      for (const step of c.steps) {
        if (step.at === "rest") hover.rest(step.id, step.type ?? "mouse");
        else if (step.at === "focus") hover.focus(step.id);
        else if (step.at === "wait") vi.advanceTimersByTime(step.ms);
        else hover.clear();
      }
      expect(log, c.name).toEqual(c.log);
      expect(hover.over(), c.name).toBe(c.over);
      hover.clear();
      expect(vi.getTimerCount(), c.name).toBe(0);
    }
  });

  it("leaves no timer behind once cleared, as an unmount does", () => {
    const { hover, log } = logged();
    hover.rest("a", "mouse");
    expect(vi.getTimerCount()).toBe(1);
    hover.clear();
    expect(vi.getTimerCount()).toBe(0);
    vi.advanceTimersByTime(1000);
    expect(log).toEqual([]);
  });
});

describe("hoverPlace", () => {
  it("puts the box after its target, else before, else below, else above, inside the room", () => {
    const cases: {
      name: string;
      target: { left: number; top: number; right: number; bottom: number };
      size: { w: number; h: number };
      room: { w: number; h: number };
      at: { left: number; top: number };
    }[] = [
      {
        name: "after it where it fits",
        target: { left: 100, top: 100, right: 140, bottom: 120 },
        size: { w: 80, h: 30 },
        room: { w: 400, h: 300 },
        at: { left: 148, top: 100 },
      },
      {
        name: "before it near the right edge",
        target: { left: 320, top: 100, right: 360, bottom: 120 },
        size: { w: 80, h: 30 },
        room: { w: 400, h: 300 },
        at: { left: 232, top: 100 },
      },
      {
        name: "below a target as wide as the room",
        target: { left: 10, top: 100, right: 190, bottom: 120 },
        size: { w: 80, h: 30 },
        room: { w: 200, h: 300 },
        at: { left: 10, top: 128 },
      },
      {
        name: "above it when below has no room",
        target: { left: 10, top: 110, right: 190, bottom: 130 },
        size: { w: 80, h: 30 },
        room: { w: 200, h: 150 },
        at: { left: 10, top: 72 },
      },
      {
        name: "after it, held inside the room, where no side fits",
        target: { left: 10, top: 10, right: 30, bottom: 30 },
        size: { w: 80, h: 40 },
        room: { w: 100, h: 50 },
        at: { left: 12, top: 8 },
      },
    ];
    for (const c of cases) {
      expect(hoverPlace(c.target, c.size, c.room, 8), c.name).toEqual(c.at);
    }
  });
});
