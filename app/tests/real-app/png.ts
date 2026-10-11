import { inflateSync } from "node:zlib";

/**
 * The pixels of a screenshot, as the WebDriver hands it back: an 8-bit,
 * non-interlaced RGB or RGBA PNG. Any other kind is refused by name, never
 * read as something else, so a measurement never rests on misread pixels.
 */
export type Pixels = {
  width: number;
  height: number;
  /** RGBA, four bytes a pixel, rows top to bottom. */
  rgba: Uint8Array;
};

const SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];

export function decodePng(file: Buffer): Pixels {
  if (!SIGNATURE.every((b, i) => file[i] === b)) {
    throw new Error("not a PNG");
  }
  let at = 8;
  let width = 0;
  let height = 0;
  let channels = 0;
  const data: Buffer[] = [];
  while (at < file.length) {
    const length = file.readUInt32BE(at);
    const type = file.toString("ascii", at + 4, at + 8);
    const body = file.subarray(at + 8, at + 8 + length);
    if (type === "IHDR") {
      width = body.readUInt32BE(0);
      height = body.readUInt32BE(4);
      const depth = body[8];
      const colour = body[9];
      const interlace = body[12];
      if (depth !== 8 || interlace !== 0 || (colour !== 2 && colour !== 6)) {
        throw new Error(
          `PNG kind not read here: depth ${depth}, colour ${colour}, interlace ${interlace}`,
        );
      }
      channels = colour === 6 ? 4 : 3;
    } else if (type === "IDAT") {
      data.push(body);
    } else if (type === "IEND") {
      break;
    }
    at += 12 + length;
  }
  if (channels === 0) throw new Error("PNG has no header");
  const raw = inflateSync(Buffer.concat(data));
  const stride = width * channels;
  const rows = new Uint8Array(height * stride);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)];
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1));
    for (let x = 0; x < stride; x++) {
      const left = x >= channels ? rows[y * stride + x - channels] : 0;
      const up = y > 0 ? rows[(y - 1) * stride + x] : 0;
      const corner =
        y > 0 && x >= channels ? rows[(y - 1) * stride + x - channels] : 0;
      let value = line[x];
      switch (filter) {
        case 0:
          break;
        case 1:
          value += left;
          break;
        case 2:
          value += up;
          break;
        case 3:
          value += (left + up) >> 1;
          break;
        case 4: {
          const p = left + up - corner;
          const pa = Math.abs(p - left);
          const pb = Math.abs(p - up);
          const pc = Math.abs(p - corner);
          value += pa <= pb && pa <= pc ? left : pb <= pc ? up : corner;
          break;
        }
        default:
          throw new Error(`PNG row ${y} has filter ${filter}`);
      }
      rows[y * stride + x] = value & 0xff;
    }
  }
  if (channels === 4) return { width, height, rgba: rows };
  const rgba = new Uint8Array(width * height * 4);
  for (let i = 0; i < width * height; i++) {
    rgba[i * 4] = rows[i * 3];
    rgba[i * 4 + 1] = rows[i * 3 + 1];
    rgba[i * 4 + 2] = rows[i * 3 + 2];
    rgba[i * 4 + 3] = 255;
  }
  return { width, height, rgba };
}

/** A box on the page in CSS px. */
export type Box = { left: number; top: number; width: number; height: number };

/** One run of rows that hold ink, in device px from the box's top. */
export type Ink = { top: number; bottom: number };

/**
 * The runs of rows inside `box` (CSS px, scaled by `scale` to device px) that
 * hold ink: any pixel far enough from the box's commonest colour, which is
 * its background. Runs are what a person sees as lines of glyphs.
 */
export function inkRuns(px: Pixels, box: Box, scale: number): Ink[] {
  const x0 = Math.max(0, Math.round(box.left * scale));
  const x1 = Math.min(px.width, Math.round((box.left + box.width) * scale));
  const y0 = Math.max(0, Math.round(box.top * scale));
  const y1 = Math.min(px.height, Math.round((box.top + box.height) * scale));
  const counts = new Map<number, number>();
  const at = (x: number, y: number) => (y * px.width + x) * 4;
  for (let y = y0; y < y1; y++) {
    for (let x = x0; x < x1; x++) {
      const i = at(x, y);
      const key = (px.rgba[i] << 16) | (px.rgba[i + 1] << 8) | px.rgba[i + 2];
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
  }
  let bg = 0;
  let most = -1;
  for (const [key, n] of counts) {
    if (n > most) {
      most = n;
      bg = key;
    }
  }
  const br = (bg >> 16) & 0xff;
  const bgG = (bg >> 8) & 0xff;
  const bb = bg & 0xff;
  // Half the distance from the background to the text, at least: a glyph's
  // anti-aliased edge counts only where it is mostly ink.
  let far = 0;
  for (let y = y0; y < y1; y++) {
    for (let x = x0; x < x1; x++) {
      const i = at(x, y);
      far = Math.max(
        far,
        Math.abs(px.rgba[i] - br) +
          Math.abs(px.rgba[i + 1] - bgG) +
          Math.abs(px.rgba[i + 2] - bb),
      );
    }
  }
  const threshold = far / 2;
  const runs: Ink[] = [];
  let open: Ink | null = null;
  for (let y = y0; y < y1; y++) {
    let ink = false;
    for (let x = x0; x < x1 && !ink; x++) {
      const i = at(x, y);
      ink =
        Math.abs(px.rgba[i] - br) +
          Math.abs(px.rgba[i + 1] - bgG) +
          Math.abs(px.rgba[i + 2] - bb) >
        threshold;
    }
    if (ink) {
      if (open === null) open = { top: y - y0, bottom: y - y0 + 1 };
      else open.bottom = y - y0 + 1;
    } else if (open !== null) {
      runs.push(open);
      open = null;
    }
  }
  if (open !== null) runs.push(open);
  return runs;
}
