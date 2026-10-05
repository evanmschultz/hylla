// @vitest-environment jsdom

import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { atHistoryTop } from "./historyTop";

function write(term: Terminal, data: string): Promise<void> {
  return new Promise((done) => term.write(data, done));
}

async function terminalWith(lines: number, scrollback = 1000) {
  const term = new Terminal({ rows: 10, cols: 40, scrollback });
  await write(
    term,
    Array.from({ length: lines }, (_, i) => `line ${i}`).join("\r\n"),
  );
  return term;
}

describe("atHistoryTop, on a real xterm", () => {
  it("says nothing at the newest rows of a cut replay", async () => {
    const term = await terminalWith(200);
    expect(atHistoryTop(term, true)).toBe(false);
  });

  it("says so once a reader reaches the oldest row of a cut replay", async () => {
    const term = await terminalWith(200);
    term.scrollToTop();
    expect(atHistoryTop(term, true)).toBe(true);
  });

  /**
   * Seen on a simulator: a note written into the grid lost a line when the
   * shell redrew its prompt. A redraw moves the program's cursor, never the
   * pane, so what the pane says outlives it.
   */
  it("still says so after the program redraws its prompt", async () => {
    const term = await terminalWith(200);
    await write(term, "\r\x1b[2K$ \x1b[H\x1b[2J$ ");
    term.scrollToTop();
    expect(atHistoryTop(term, true)).toBe(true);
  });

  it("says nothing at the top when the phone holds every line", async () => {
    const term = await terminalWith(200);
    term.scrollToTop();
    expect(atHistoryTop(term, false)).toBe(false);
  });

  /**
   * Seen on a simulator: live output past the scrollback, and the note said
   * the computer had older lines. It had exactly the same rows: the desktop's
   * own history lets lines go at the same count.
   */
  it("says nothing when only the phone's own scrollback let lines go", async () => {
    const term = await terminalWith(300, 100);
    term.scrollToTop();
    expect(atHistoryTop(term, false)).toBe(false);
  });

  /**
   * Seen on a simulator: 60000 lines, then a reopen. The replay was cut, but it
   * still filled the phone's history, so the phone held what the desktop held.
   */
  it("says nothing when a cut replay still filled the phone's history", async () => {
    const term = await terminalWith(300, 100);
    term.scrollToTop();
    expect(atHistoryTop(term, true)).toBe(false);
  });

  it("says nothing with no history to reach", async () => {
    const term = await terminalWith(3);
    expect(atHistoryTop(term, true)).toBe(false);
  });

  it("says nothing on a full-screen program's screen", async () => {
    const term = await terminalWith(200);
    await write(term, "\x1b[?1049h");
    expect(atHistoryTop(term, true)).toBe(false);
  });
});
