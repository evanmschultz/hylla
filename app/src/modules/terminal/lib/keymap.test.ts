import { describe, expect, it } from "vitest";
import {
  type TerminalKeyEvent,
  terminalDeleteSequence,
  terminalHomeEndSequence,
  terminalLineNavigationSequence,
  terminalShellRewrite,
  terminalWordNavigationSequence,
} from "./keymap";

const evt = (partial: Partial<TerminalKeyEvent>): TerminalKeyEvent => ({
  altKey: false,
  ctrlKey: false,
  metaKey: false,
  key: "",
  code: "",
  ...partial,
});

const key = (name: string, mods: Partial<TerminalKeyEvent> = {}) =>
  evt({ key: name, code: name, ...mods });

const HOME = "\x1bOH";
const END = "\x1bOF";
const mac = { isMac: true };
const other = { isMac: false };

describe("terminalWordNavigationSequence", () => {
  it("maps Option+Left to readline word-left", () => {
    expect(
      terminalWordNavigationSequence(key("ArrowLeft", { altKey: true })),
    ).toBe("\x1bb");
  });

  it("maps Option+Right to readline word-right", () => {
    expect(
      terminalWordNavigationSequence(key("ArrowRight", { altKey: true })),
    ).toBe("\x1bf");
  });

  it("does not remap plain arrows", () => {
    expect(terminalWordNavigationSequence(key("ArrowLeft"))).toBeNull();
  });
});

describe("terminalLineNavigationSequence", () => {
  it("maps Cmd+Left to the Home key on macOS", () => {
    expect(
      terminalLineNavigationSequence(key("ArrowLeft", { metaKey: true }), mac),
    ).toBe(HOME);
  });

  it("maps Cmd+Right to the End key on macOS", () => {
    expect(
      terminalLineNavigationSequence(key("ArrowRight", { metaKey: true }), mac),
    ).toBe(END);
  });

  it("does not remap Cmd+Arrow off macOS", () => {
    expect(
      terminalLineNavigationSequence(
        key("ArrowLeft", { metaKey: true }),
        other,
      ),
    ).toBeNull();
  });

  it("does not remap Cmd+Option+Arrow (selection-style combos pass through)", () => {
    expect(
      terminalLineNavigationSequence(
        key("ArrowLeft", { metaKey: true, altKey: true }),
        mac,
      ),
    ).toBeNull();
  });
});

describe("terminalHomeEndSequence", () => {
  // Stock macOS zsh binds terminfo's khome/kend and nothing else for these keys.
  it("maps Home and End to terminfo's khome and kend on macOS", () => {
    expect(terminalHomeEndSequence(key("Home"), mac)).toBe(HOME);
    expect(terminalHomeEndSequence(key("End"), mac)).toBe(END);
  });

  it("leaves Home and End to xterm.js off macOS", () => {
    expect(terminalHomeEndSequence(key("Home"), other)).toBeNull();
    expect(terminalHomeEndSequence(key("End"), other)).toBeNull();
  });

  it("leaves a modified Home or End alone", () => {
    for (const mod of ["metaKey", "altKey", "ctrlKey"] as const) {
      expect(terminalHomeEndSequence(key("Home", { [mod]: true }), mac)).toBe(
        null,
      );
      expect(terminalHomeEndSequence(key("End", { [mod]: true }), mac)).toBe(
        null,
      );
    }
  });
});

describe("terminalDeleteSequence", () => {
  // End first: Ctrl+U alone stops at the cursor in bash, vi-mode zsh and
  // Claude Code.
  it("maps Cmd+Backspace to end-of-line then kill-to-start on macOS", () => {
    expect(
      terminalDeleteSequence(key("Backspace", { metaKey: true }), mac),
    ).toBe(`${END}\x15`);
  });

  it("maps Option+Backspace to kill-word-backward on macOS", () => {
    expect(
      terminalDeleteSequence(key("Backspace", { altKey: true }), mac),
    ).toBe("\x17");
  });

  it("maps Cmd+Delete to kill-to-line-end on macOS", () => {
    expect(terminalDeleteSequence(key("Delete", { metaKey: true }), mac)).toBe(
      "\x0b",
    );
  });

  it("maps Option+Delete to kill-word-forward on macOS", () => {
    expect(terminalDeleteSequence(key("Delete", { altKey: true }), mac)).toBe(
      "\x1bd",
    );
  });

  it("leaves plain Delete to xterm.js everywhere", () => {
    expect(terminalDeleteSequence(key("Delete"), mac)).toBeNull();
    expect(terminalDeleteSequence(key("Delete"), other)).toBeNull();
  });

  it("does not remap Cmd+Option+Delete or Ctrl+Delete on macOS", () => {
    expect(
      terminalDeleteSequence(
        key("Delete", { metaKey: true, altKey: true }),
        mac,
      ),
    ).toBeNull();
    expect(
      terminalDeleteSequence(key("Delete", { ctrlKey: true }), mac),
    ).toBeNull();
  });

  it("maps Ctrl+Backspace to kill-word-backward off macOS", () => {
    expect(
      terminalDeleteSequence(key("Backspace", { ctrlKey: true }), other),
    ).toBe("\x17");
  });

  // Linux shells and PSReadLine bind the sequence xterm.js sends for these.
  it("leaves every modified Delete to xterm.js off macOS", () => {
    for (const mod of ["metaKey", "altKey", "ctrlKey"] as const)
      expect(
        terminalDeleteSequence(key("Delete", { [mod]: true }), other),
      ).toBeNull();
  });

  it("does not remap Ctrl+Backspace on macOS (reserved for native readline binding)", () => {
    expect(
      terminalDeleteSequence(key("Backspace", { ctrlKey: true }), mac),
    ).toBeNull();
  });

  it("does not remap Cmd+Backspace off macOS", () => {
    expect(
      terminalDeleteSequence(key("Backspace", { metaKey: true }), other),
    ).toBeNull();
  });

  it("does not remap plain Backspace", () => {
    expect(terminalDeleteSequence(key("Backspace"), mac)).toBeNull();
  });
});

describe("terminalShellRewrite", () => {
  const cmd = { metaKey: true };
  const opt = { altKey: true };
  const shell = { isMac: true, altScreen: false };
  const tui = { isMac: true, altScreen: true };

  const chords: [string, TerminalKeyEvent, string][] = [
    ["Cmd+Left", key("ArrowLeft", cmd), HOME],
    ["Cmd+Right", key("ArrowRight", cmd), END],
    ["Cmd+Backspace", key("Backspace", cmd), `${END}\x15`],
    ["Cmd+Delete", key("Delete", cmd), "\x0b"],
    ["Option+Left", key("ArrowLeft", opt), "\x1bb"],
    ["Option+Right", key("ArrowRight", opt), "\x1bf"],
    ["Option+Backspace", key("Backspace", opt), "\x17"],
    ["Option+Delete", key("Delete", opt), "\x1bd"],
    ["Home", key("Home"), HOME],
    ["End", key("End"), END],
  ];

  it.each(chords)("rewrites %s for a shell prompt", (_name, event, sent) => {
    expect(terminalShellRewrite(event, shell)).toBe(sent);
  });

  // xterm.js sends Cmd+Backspace as a plain Backspace, and Claude Code reads
  // the native Option+Delete as delete-to-end-of-line: no program on the
  // alternate screen can read these for itself.
  const unreadable = ([name, e]: (typeof chords)[number]) =>
    e.metaKey || name === "Option+Delete";

  it.each(
    chords.filter(unreadable),
  )("still sends %s on the alternate screen", (_name, event, sent) => {
    expect(terminalShellRewrite(event, tui)).toBe(sent);
  });

  // vim, less and Claude Code read these keys themselves.
  it.each(
    chords.filter((c) => !unreadable(c)),
  )("leaves %s alone on the alternate screen", (_name, event) => {
    expect(terminalShellRewrite(event, tui)).toBeNull();
  });

  it("leaves the keys xterm.js already encodes alone", () => {
    for (const name of ["Delete", "ArrowLeft", "ArrowUp", "PageUp"])
      expect(terminalShellRewrite(key(name), shell), name).toBeNull();
    // Cmd+Up/Down are the app's block shortcuts, not text sent to the shell.
    for (const name of ["ArrowUp", "ArrowDown"])
      expect(terminalShellRewrite(key(name, cmd), shell), name).toBeNull();
  });

  it("off macOS rewrites only Alt+Arrow and Ctrl+Backspace", () => {
    const linux = { isMac: false, altScreen: false };
    const sent = (e: TerminalKeyEvent) => terminalShellRewrite(e, linux);
    expect(sent(key("ArrowLeft", opt))).toBe("\x1bb");
    expect(sent(key("Backspace", { ctrlKey: true }))).toBe("\x17");
    for (const e of [
      key("Home"),
      key("End"),
      key("Delete"),
      key("Delete", { ctrlKey: true }),
      key("Delete", opt),
      key("ArrowLeft", { ctrlKey: true }),
      key("ArrowLeft", cmd),
      key("Backspace", cmd),
      key("Delete", cmd),
    ])
      expect(sent(e), JSON.stringify(e)).toBeNull();
    expect(
      terminalShellRewrite(key("Backspace", cmd), {
        isMac: false,
        altScreen: true,
      }),
    ).toBeNull();
  });
});
