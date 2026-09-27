// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { pointerReachesHost } from "./pointerReach";

function fixture() {
  const root = document.createElement("div");
  const host = document.createElement("div");
  const canvas = document.createElement("canvas");
  const summary = document.createElement("summary");
  host.append(canvas);
  root.append(host, summary);
  return { host, canvas, summary };
}

describe("pointerReachesHost", () => {
  it("accepts a point whose topmost element is the host's canvas", () => {
    const { host, canvas } = fixture();
    expect(pointerReachesHost(host, 10, 10, () => canvas)).toBe(true);
  });

  it("refuses a point an overlay outside the host covers", () => {
    const { host, summary } = fixture();
    expect(pointerReachesHost(host, 10, 10, () => summary)).toBe(false);
  });

  it("refuses a point off the document", () => {
    const { host } = fixture();
    expect(pointerReachesHost(host, 10, 10, () => null)).toBe(false);
  });

  it("asks for the exact point it was given", () => {
    const { host, canvas } = fixture();
    const asked: [number, number][] = [];
    pointerReachesHost(host, 3.5, 7.25, (x, y) => {
      asked.push([x, y]);
      return canvas;
    });
    expect(asked).toEqual([[3.5, 7.25]]);
  });
});
