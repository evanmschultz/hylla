// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { expect, it } from "vitest";
import { ALWAYS_TEXT, frameBytes, readClaudeCodeSession } from "./session";

const write = (term: Terminal, data: Uint8Array) =>
  new Promise<void>((done) => term.write(data, done));

it("holds text in its ALWAYS_TEXT cells after every frame on the other screen", async () => {
  const rec = readClaudeCodeSession();
  const term = new Terminal({ cols: rec.cols, rows: rec.rows });
  const { row, from, to } = ALWAYS_TEXT;
  const shown: number[] = [];
  const blank: number[] = [];
  let left = false;
  try {
    for (const f of rec.frames) {
      const was = term.buffer.active.type;
      await write(term, frameBytes(f));
      const buf = term.buffer.active;
      if (was === "alternate" && buf.type === "normal") left = true;
      if (buf.type !== "alternate") continue;
      shown.push(f.ms);
      const text = buf.getLine(row)?.translateToString(true, from, to) ?? "";
      if (text === "") blank.push(f.ms);
    }
  } finally {
    term.dispose();
  }
  // The other screen is up through the whole stream, and gone at the end:
  // a selection held on it ends there.
  expect(shown.length).toBeGreaterThan(100);
  expect(left).toBe(true);
  expect(blank).toEqual([]);
});
