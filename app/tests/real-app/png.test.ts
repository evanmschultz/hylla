import { deflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { decodePng, inkRuns } from "./png";

/** A PNG of `w`×`h` RGB pixels, each row written with `filter`. */
function png(
  w: number,
  h: number,
  pixel: (x: number, y: number) => [number, number, number],
  filter = 0,
): Buffer {
  const raw: number[] = [];
  for (let y = 0; y < h; y++) {
    raw.push(filter);
    for (let x = 0; x < w; x++) {
      const [r, g, b] = pixel(x, y);
      const [lr, lg, lb] = x > 0 ? pixel(x - 1, y) : [0, 0, 0];
      // Filter 1 (Sub) writes each byte less the one to its left.
      raw.push(
        ...(filter === 1
          ? [(r - lr) & 0xff, (g - lg) & 0xff, (b - lb) & 0xff]
          : [r, g, b]),
      );
    }
  }
  const chunk = (type: string, body: Buffer) => {
    const head = Buffer.alloc(8);
    head.writeUInt32BE(body.length, 0);
    head.write(type, 4, "ascii");
    return Buffer.concat([head, body, Buffer.alloc(4)]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(Buffer.from(raw))),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/** White, with dark ink on rows 3–6 and 10–11 in columns 2–4. */
const glyphs = (x: number, y: number): [number, number, number] =>
  x >= 2 && x <= 4 && ((y >= 3 && y <= 6) || (y >= 10 && y <= 11))
    ? [20, 20, 20]
    : [255, 255, 255];

// The instrument the type check reads glyph heights with: it must see ink
// where ink is, and nowhere else, before any measurement rests on it.
describe("the screenshot reader", () => {
  it.each([
    0, 1,
  ])("reads ink runs exactly, rows written with filter %i", (f) => {
    const px = decodePng(png(8, 14, glyphs, f));
    expect([px.width, px.height]).toEqual([8, 14]);
    expect(inkRuns(px, { left: 0, top: 0, width: 8, height: 14 }, 1)).toEqual([
      { top: 3, bottom: 7 },
      { top: 10, bottom: 12 },
    ]);
  });

  it("scales a CSS box to device pixels", () => {
    const px = decodePng(png(8, 14, glyphs));
    // At 2×, CSS 0–7 is device 0–14: both runs, in device rows.
    expect(
      inkRuns(px, { left: 0, top: 0, width: 4, height: 7 }, 2).length,
    ).toBe(2);
  });

  it("sees nothing on a blank box", () => {
    const px = decodePng(png(8, 14, () => [255, 255, 255]));
    expect(inkRuns(px, { left: 0, top: 0, width: 8, height: 14 }, 1)).toEqual(
      [],
    );
  });

  it("refuses a PNG kind it does not read", () => {
    const bad = png(2, 2, () => [0, 0, 0]);
    bad[8 + 8 + 8] = 16; // IHDR bit depth
    expect(() => decodePng(bad)).toThrow(/depth 16/);
  });
});
