import { readFileSync } from "node:fs";
import path from "node:path";

/**
 * A real Claude Code session on Haiku, recorded at 100 by 40 with `script -r`:
 * the folder-trust prompt, a prompt typed, about seven seconds of streamed
 * output on the other screen with the mouse taken (?1003h, ?1006h), then
 * `/exit`. Output only. Every private run of text was replaced, in place, by
 * neutral text of the same length, so the screen lays out as it did.
 */
export type Frame = { ms: number; data: string };

export type Recording = { cols: number; rows: number; frames: Frame[] };

const FILE = path.join(import.meta.dirname, "frames.json");

export function readClaudeCodeSession(): Recording {
  return JSON.parse(readFileSync(FILE, "utf8")) as Recording;
}

/** A frame's bytes, as the program wrote them. */
export function frameBytes(frame: Frame): Uint8Array {
  return Uint8Array.from(Buffer.from(frame.data, "base64"));
}

/** The whole output as text, for a reader or a check. */
export function sessionText(rec: Recording): string {
  return Buffer.concat(rec.frames.map(frameBytes)).toString("utf8");
}
