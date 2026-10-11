// @vitest-environment jsdom

import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setOsPlatform } from "../terminalBoundary.test-support";

let quoteShellPath: (p: string) => string;
let formatDroppedPaths: (paths: string[]) => string;

/** The platform is read once, as the app loads, from what Tauri's OS plugin says. */
async function loadOn(os: "macos" | "windows") {
  setOsPlatform(os);
  vi.resetModules();
  ({ quoteShellPath, formatDroppedPaths } = await import("./quoteShellPath"));
}

describe("quoteShellPath on macOS and Linux", () => {
  beforeEach(() => loadOn("macos"));

  it("passes a clean path through unquoted so apps can resolve it", () => {
    expect(quoteShellPath("/Users/me/img.png")).toBe("/Users/me/img.png");
  });

  it("escapes a space with a backslash, as Terminal.app does", () => {
    expect(quoteShellPath("/Users/me/My Photos/a.png")).toBe(
      "/Users/me/My\\ Photos/a.png",
    );
  });

  it("escapes a single quote so a program reading the path gets it back", () => {
    expect(quoteShellPath("/tmp/it's a file")).toBe("/tmp/it\\'s\\ a\\ file");
  });

  it("escapes shell metacharacters", () => {
    expect(quoteShellPath("/tmp/$(whoami).png")).toBe(
      "/tmp/\\$\\(whoami\\).png",
    );
  });

  it("escapes a backslash in a file name", () => {
    expect(quoteShellPath("/tmp/a\\b.png")).toBe("/tmp/a\\\\b.png");
  });

  it("leaves non-ASCII letters, such as a screenshot's narrow space, as they are", () => {
    expect(
      quoteShellPath("/Users/me/Screenshot 2026-10-02 at 1.37.12\u202fPM.png"),
    ).toBe("/Users/me/Screenshot\\ 2026-10-02\\ at\\ 1.37.12\u202fPM.png");
  });

  it("single-quotes a name holding a control character, which a backslash cannot carry", () => {
    expect(quoteShellPath("/tmp/a\nb")).toBe("'/tmp/a\nb'");
  });

  it("joins several paths as separate words with a trailing space", () => {
    expect(formatDroppedPaths(["/a/My b.png", "/c/d e.png"])).toBe(
      "/a/My\\ b.png /c/d\\ e.png ",
    );
  });
});

describe("quoteShellPath on Windows", () => {
  beforeEach(() => loadOn("windows"));

  it("leaves a clean drive path unquoted", () => {
    expect(quoteShellPath("C:\\Users\\me\\img.png")).toBe(
      "C:\\Users\\me\\img.png",
    );
  });

  it("double-quotes a path containing spaces", () => {
    expect(quoteShellPath("C:\\My Photos\\a.png")).toBe(
      '"C:\\My Photos\\a.png"',
    );
  });
});

// The shells a person types into read each quoted word back to the exact path.
const SHELLS = ["/bin/sh", "/bin/zsh", "/bin/bash"].filter((s) =>
  existsSync(s),
);
const HOSTILE = [
  "/Users/me/My Photos/a.png",
  '/tmp/it\'s a "file".png',
  "/tmp/$(whoami) `id` ;&|<>*?[]{}~#!=%.png",
  "/tmp/back\\slash and\ttab.png",
  "/tmp/a\nb.png",
  "/Users/me/Screenshot 2026-10-02 at 1.37.12\u202fPM.png",
];

describe.skipIf(process.platform === "win32" || SHELLS.length === 0)(
  "a dropped path read back by a real shell",
  () => {
    beforeEach(() => loadOn("macos"));

    for (const shell of SHELLS) {
      it(`${shell} gets every path back exactly`, () => {
        const line = formatDroppedPaths(HOSTILE);
        const out = execFileSync(shell, ["-c", `printf '%s\\0' ${line}`], {
          encoding: "utf8",
          env: { LC_ALL: "en_US.UTF-8", PATH: "/usr/bin:/bin" },
        });
        expect(out.split("\0").slice(0, -1)).toEqual(HOSTILE);
      });
    }
  },
);
