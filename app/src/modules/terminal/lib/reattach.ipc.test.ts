// @vitest-environment jsdom
// Its own file: the reads go through Tauri's `mockIPC`, which needs a window,
// and `reattach.test.ts` loads modules that listen for desktop events on load.
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it } from "vitest";
import { bootShells, detachForReload, readShellsAgain } from "./reattach";

afterEach(() => clearMocks());

// No desktop sends these; a stand-in or a version skew could. The page must
// treat each as a read that failed (DL-661 item 3), naming the command, never
// as a read of no shells or a bare TypeError.
describe("a shells answer not shaped as the desktop's Detached", () => {
  // The third column is the answer as the error quotes it, so a person reading
  // the error sees what the desktop actually sent.
  const answers: [string, unknown, string][] = [
    ["null", null, "null"],
    ["undefined", undefined, "undefined"],
    ["a list", [], "[]"],
    ["live only", { live: [1] }, '{"live":[1]}'],
    [
      "live not a list",
      { live: "1", closed: [], ended: "stopped" },
      '{"live":"1","closed":[],"ended":"stopped"}',
    ],
    [
      "a shell id not a number",
      { live: ["1"], closed: [], ended: "stopped" },
      '{"live":["1"],"closed":[],"ended":"stopped"}',
    ],
    [
      "closed missing",
      { live: [], ended: "stopped" },
      '{"live":[],"ended":"stopped"}',
    ],
    [
      "an unknown ended word",
      { live: [], closed: [], ended: "later" },
      '{"live":[],"closed":[],"ended":"later"}',
    ],
  ];

  for (const [what, answer, quoted] of answers) {
    it(`pty_detach_all answering ${what} fails the boot read, naming the command`, async () => {
      mockIPC((cmd) => (cmd === "pty_detach_all" ? answer : null));
      await expect(detachForReload()).rejects.toThrow(
        `pty_detach_all answered ${quoted}, not {live, closed, ended}`,
      );
      const boot = bootShells();
      expect(boot.kind).toBe("failed");
      expect(boot.kind === "failed" && boot.error).toContain(
        `pty_detach_all answered ${quoted},`,
      );
    });

    it(`pty_shells_read answering ${what} fails the read again, naming the command`, async () => {
      mockIPC((cmd) => (cmd === "pty_shells_read" ? answer : null));
      const got = await readShellsAgain();
      expect(got.kind).toBe("failed");
      expect(got.kind === "failed" && got.error).toContain(
        `pty_shells_read answered ${quoted},`,
      );
    });
  }
});

// The positive control: the check refuses only what is wrong, for each word
// the desktop's `ShellsEnded` serialises to.
for (const ended of ["restart", "stopped"]) {
  it(`the desktop's own shape still reads, ended ${ended}`, async () => {
    const answer = { live: [3, 4], closed: [5], ended };
    mockIPC((cmd) =>
      cmd === "pty_detach_all" || cmd === "pty_shells_read" ? answer : null,
    );
    const want = {
      kind: "read",
      live: new Set([3, 4]),
      closed: new Set([5]),
      ended,
    };
    await detachForReload();
    expect(bootShells()).toEqual(want);
    expect(await readShellsAgain()).toEqual(want);
  });
}
