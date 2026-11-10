import { expect, it } from "vitest";
import { compactLayout, type Rect } from "./compact-layout";

const rect = (left: number, top: number, width: number, height = 44): Rect => ({
  left,
  top,
  right: left + width,
  bottom: top + height,
});

it("accepts two non-overlapping compact rows", () => {
  expect(
    compactLayout(
      rect(0, 0, 300, 100),
      [rect(4, 4, 192), rect(200, 4, 90), rect(4, 52, 150)],
      44,
      4,
      12,
    ),
  ).toEqual({ rows: 2, overlap: false, contained: true, bounded: true });
});

it("counts the border around touch-sized state controls in each row", () => {
  const result = compactLayout(
    rect(0, 0, 292, 104),
    [rect(8, 5, 44), rect(56, 5, 192), rect(25, 54, 72)],
    46,
    4,
    10,
  );
  expect(result.bounded).toBe(true);
  expect(result.rows).toBe(2);
});

it("rejects a third row and a tall wrapped control", () => {
  const three = compactLayout(
    rect(0, 0, 300, 148),
    [rect(4, 4, 192), rect(4, 52, 150), rect(4, 100, 100)],
    44,
    4,
    12,
  );
  expect(three.rows).toBe(3);
  expect(three.bounded).toBe(false);
  const tall = compactLayout(
    rect(0, 0, 300, 148),
    [rect(4, 4, 192, 140)],
    44,
    4,
    12,
  );
  expect(tall.rows).toBe(1);
  expect(tall.bounded).toBe(false);
});

it("bounds a declared third line, and no fourth", () => {
  const controls = [rect(4, 4, 192), rect(4, 52, 150), rect(4, 100, 100)];
  // Three lines of 44 with two gaps of 4 and 12 of padding: 152, one to spare.
  const three = compactLayout(rect(0, 0, 300, 152), controls, 44, 4, 12, 3);
  expect(three).toEqual({
    rows: 3,
    overlap: false,
    contained: true,
    bounded: true,
  });
  expect(
    compactLayout(rect(0, 0, 300, 154), controls, 44, 4, 12, 3).bounded,
  ).toBe(false);
});

it.each([0, 1, 2])("detects overlap at control position %i", (position) => {
  const controls = [rect(4, 4, 90), rect(104, 4, 90), rect(4, 52, 90)];
  controls.splice(position, 0, rect(20, 10, 44));
  expect(compactLayout(rect(0, 0, 300, 100), controls, 44, 4, 12).overlap).toBe(
    true,
  );
});

it("detects overlap, escape and an empty control domain", () => {
  expect(
    compactLayout(
      rect(0, 0, 300, 100),
      [rect(4, 4, 192), rect(100, 4, 100)],
      44,
      4,
      12,
    ).overlap,
  ).toBe(true);
  expect(
    compactLayout(rect(0, 0, 180, 100), [rect(4, 4, 192)], 44, 4, 12).contained,
  ).toBe(false);
  const empty = compactLayout(rect(0, 0, 300, 100), [], 44, 4, 12);
  expect(empty.contained).toBe(false);
  expect(empty.bounded).toBe(false);
  expect(
    compactLayout(rect(0, 0, 300, 100), [rect(4, 4, 192)], Number.NaN, 4, 12)
      .bounded,
  ).toBe(false);
});
