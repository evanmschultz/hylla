import { describe, expect, it } from "vitest";
import {
  describedName,
  folderName,
  type TerminalSession,
  terminalNames,
} from "./terminalNames";

function session(
  id: number,
  over: Partial<TerminalSession> = {},
): TerminalSession {
  return {
    id,
    shellPid: 1000 + id,
    name: null,
    command: "zsh",
    folder: "/Users/me/code/hylla",
    startedMs: 1,
    outputMs: 2,
    ended: null,
    service: "/data/sessions.sock",
    ...over,
  };
}

describe("terminal names (DL-462)", () => {
  it("names a terminal by its folder and running command", () => {
    const names = terminalNames([
      session(1),
      session(2, { command: "claude" }),
      session(3, { folder: "/Users/me/notes", command: "vim" }),
    ]);
    expect([...names]).toEqual([
      [1, "hylla · zsh"],
      [2, "hylla · claude"],
      [3, "notes · vim"],
    ]);
  });

  it("numbers only the terminals that would otherwise read the same, in id order", () => {
    const names = terminalNames([
      session(9, { command: "claude" }),
      session(4, { command: "claude" }),
      session(5),
    ]);
    expect(names.get(4)).toBe("hylla · claude 1");
    expect(names.get(9)).toBe("hylla · claude 2");
    expect(names.get(5)).toBe("hylla · zsh");
  });

  it("shows a given name as it is, and it takes no number", () => {
    const names = terminalNames([
      session(1, { name: "HYLLA - MAIN", command: "claude" }),
      session(2, { name: "HYLLA - SIG", command: "claude" }),
      session(3, { command: "claude" }),
    ]);
    expect(names.get(1)).toBe("HYLLA - MAIN");
    expect(names.get(2)).toBe("HYLLA - SIG");
    expect(names.get(3)).toBe("hylla · claude");
  });

  it("says what it can when the service knows only part, and the number when it knows nothing", () => {
    const names = terminalNames([
      session(1, { folder: null }),
      session(2, { command: null }),
      session(3, { folder: null, command: null }),
      session(4, { folder: null, command: null, ended: 0 }),
    ]);
    expect([...names.values()]).toEqual([
      "zsh",
      "hylla",
      "Terminal 3",
      "Ended terminal 4",
    ]);
  });

  it("reads a folder's last part, and the root as itself", () => {
    expect(folderName("/Users/me/code/hylla/")).toBe("hylla");
    expect(folderName("C:\\Users\\me")).toBe("me");
    expect(folderName("/")).toBe("/");
    expect(describedName(session(1, { folder: "/" }))).toBe("/ · zsh");
  });
});
