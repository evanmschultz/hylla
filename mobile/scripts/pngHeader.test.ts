import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";
import { readPngHeader } from "./pngHeader";

const SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

/** One chunk; the reader does not check CRCs, so these carry zeros. */
function chunk(type: string, data: Buffer = Buffer.alloc(0)): Buffer {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  return Buffer.concat([length, Buffer.from(type, "latin1"), data, Buffer.alloc(4)]);
}

function ihdr(width: number, height: number, colourType: number): Buffer {
  const data = Buffer.alloc(13);
  data.writeUInt32BE(width, 0);
  data.writeUInt32BE(height, 4);
  data[8] = 8; // bit depth
  data[9] = colourType;
  return chunk("IHDR", data);
}

function png(...chunks: Buffer[]): Buffer {
  return Buffer.concat([SIGNATURE, ...chunks, chunk("IEND")]);
}

const dir = mkdtempSync(join(tmpdir(), "ios-icons-png-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
let n = 0;
function file(bytes: Buffer): string {
  const path = join(dir, `${n++}.png`);
  writeFileSync(path, bytes);
  return path;
}

describe("readPngHeader", () => {
  it("reads width and height from IHDR", () => {
    expect(readPngHeader(file(png(ihdr(120, 87, 2))))).toEqual({ width: 120, height: 87, hasAlpha: false });
  });

  it("reports alpha for colour type 6 (RGBA)", () => {
    expect(readPngHeader(file(png(ihdr(4, 4, 6)))).hasAlpha).toBe(true);
  });

  it("reports alpha for colour type 4 (grey with alpha)", () => {
    expect(readPngHeader(file(png(ihdr(4, 4, 4)))).hasAlpha).toBe(true);
  });

  it("reports no alpha for colour type 2 (RGB)", () => {
    expect(readPngHeader(file(png(ihdr(4, 4, 2)))).hasAlpha).toBe(false);
  });

  it("reports alpha for a palette image with a tRNS chunk", () => {
    const bytes = png(ihdr(4, 4, 3), chunk("PLTE", Buffer.alloc(3)), chunk("tRNS", Buffer.from([0])), chunk("IDAT"));
    expect(readPngHeader(file(bytes)).hasAlpha).toBe(true);
  });

  it("reports no alpha for a palette image without tRNS", () => {
    const bytes = png(ihdr(4, 4, 3), chunk("PLTE", Buffer.alloc(3)), chunk("IDAT"));
    expect(readPngHeader(file(bytes)).hasAlpha).toBe(false);
  });

  it("reports alpha for an RGB image with a tRNS colour key", () => {
    expect(readPngHeader(file(png(ihdr(4, 4, 2), chunk("tRNS", Buffer.alloc(6))))).hasAlpha).toBe(true);
  });

  it("throws on a file that is not a PNG", () => {
    const path = file(Buffer.from("GIF89a, not a PNG at all"));
    expect(() => readPngHeader(path)).toThrow(/not a PNG/);
  });

  it("throws on a PNG whose first chunk is not IHDR", () => {
    const path = file(png(chunk("PLTE", Buffer.alloc(3)), ihdr(4, 4, 2)));
    expect(() => readPngHeader(path)).toThrow(/IHDR/);
  });

  it("throws on a file cut short inside IHDR", () => {
    const whole = png(ihdr(4, 4, 6));
    const path = file(whole.subarray(0, 20));
    expect(() => readPngHeader(path)).toThrow(/cut short/);
  });

  it("throws on a file cut short before IEND", () => {
    const whole = png(ihdr(4, 4, 2), chunk("IDAT", Buffer.alloc(10)));
    const path = file(whole.subarray(0, whole.length - 20));
    expect(() => readPngHeader(path)).toThrow(/cut short/);
  });

  it("throws on a file that ends between chunks with no IEND", () => {
    const path = file(Buffer.concat([SIGNATURE, ihdr(4, 4, 2)]));
    expect(() => readPngHeader(path)).toThrow(/cut short/);
  });
});
