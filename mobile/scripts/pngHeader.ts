import { readFileSync } from "node:fs";

export type PngHeader = { width: number; height: number; hasAlpha: boolean };

const SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

/**
 * A PNG's pixel size and whether it carries alpha, read in-process so a check
 * over many icons starts no program per file. Alpha means colour type 4 or 6
 * (an alpha sample per pixel) or a `tRNS` chunk (transparent palette entries
 * or a transparent colour key). CRCs are not checked.
 */
export function readPngHeader(path: string): PngHeader {
  const bytes = readFileSync(path);
  if (bytes.length < SIGNATURE.length || !bytes.subarray(0, SIGNATURE.length).equals(SIGNATURE)) {
    throw new Error(`${path}: not a PNG (no PNG signature)`);
  }
  let at = SIGNATURE.length;
  let header: { width: number; height: number; colourType: number } | undefined;
  let tRNS = false;
  for (;;) {
    if (at + 8 > bytes.length) throw new Error(`${path}: PNG cut short before IEND`);
    const length = bytes.readUInt32BE(at);
    const type = bytes.toString("latin1", at + 4, at + 8);
    const data = at + 8;
    const end = data + length + 4;
    if (end > bytes.length) throw new Error(`${path}: PNG cut short inside its ${type} chunk`);
    if (header === undefined) {
      if (type !== "IHDR" || length !== 13) throw new Error(`${path}: first chunk is ${type}, not IHDR`);
      header = { width: bytes.readUInt32BE(data), height: bytes.readUInt32BE(data + 4), colourType: bytes[data + 9] };
    }
    if (type === "tRNS") tRNS = true;
    if (type === "IEND") break;
    at = end;
  }
  const { width, height, colourType } = header;
  return { width, height, hasAlpha: colourType === 4 || colourType === 6 || tRNS };
}
