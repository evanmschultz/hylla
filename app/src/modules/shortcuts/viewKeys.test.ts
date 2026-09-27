// @vitest-environment jsdom

import { MOD_PROP } from "@/lib/platform";
import { terminalShellRewrite } from "@/modules/terminal/lib/keymap";
import {
  closeBracketsKeymap,
  completionKeymap,
} from "@codemirror/autocomplete";
import { defaultKeymap, historyKeymap } from "@codemirror/commands";
import { foldKeymap } from "@codemirror/language";
import { lintKeymap } from "@codemirror/lint";
import { searchKeymap } from "@codemirror/search";
import type { KeyBinding as CmBinding } from "@codemirror/view";
import { EditorView } from "@codemirror/view";
import { getCM, Vim, vim } from "@replit/codemirror-vim";
import { afterEach, describe, expect, it } from "vitest";
import { type KeyBinding, SHORTCUTS, type ShortcutId } from "./shortcuts";

/**
 * The app's key listener runs before the editor and the terminal, so a view
 * key they already use is taken from them. These keys must be free.
 */
const VIEW_KEYS: ShortcutId[] = [
  "hylla.showBoard",
  "hylla.showGraph",
  "view.minimize",
  "view.moveLeft",
  "view.moveRight",
];

/** What `@uiw/react-codemirror`'s basicSetup installs, in every editor. */
const CODEMIRROR_KEYMAPS: Record<string, readonly CmBinding[]> = {
  closeBracketsKeymap,
  defaultKeymap,
  searchKeymap,
  historyKeymap,
  foldKeymap,
  completionKeymap,
  lintKeymap,
};

type Platform = "mac" | "other";
type Chord = {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
  key: string;
};

const chordId = (c: Chord) =>
  `${c.ctrl ? "C" : ""}${c.alt ? "A" : ""}${c.shift ? "S" : ""}${c.meta ? "M" : ""}-${c.key.toLowerCase()}`;

/** An app binding on a platform: `MOD_PROP` stands for the platform's Mod key. */
function appChord(b: KeyBinding, p: Platform): Chord {
  const mod = !!b[MOD_PROP];
  return {
    ctrl: (p === "other" && mod) || (MOD_PROP !== "ctrl" && !!b.ctrl),
    meta: (p === "mac" && mod) || (MOD_PROP !== "meta" && !!b.meta),
    alt: !!b.alt,
    shift: !!b.shift,
    key: b.key === " " ? "space" : b.key,
  };
}

/** CodeMirror's key name ("Shift-Mod-k") on a platform. */
function cmChord(name: string, p: Platform): Chord {
  const parts = name.split(/-(?!$)/);
  const key = parts.pop() ?? "";
  const c: Chord = { ctrl: false, alt: false, shift: false, meta: false, key };
  for (const m of parts) {
    if (m === "Shift" || m === "s") c.shift = true;
    else if (m === "Alt" || m === "a") c.alt = true;
    else if (m === "Ctrl" || m === "Control" || m === "c") c.ctrl = true;
    else if (m === "Cmd" || m === "Meta" || m === "m") c.meta = true;
    else if (m === "Mod") {
      if (p === "mac") c.meta = true;
      else c.ctrl = true;
    } else throw new Error(`unknown modifier ${m} in ${name}`);
  }
  // CodeMirror reads a shifted letter as its capital; the chord is the same.
  if (/^[A-Z]$/.test(c.key)) c.shift = true;
  return c;
}

function codeMirrorChords(p: Platform): Map<string, string> {
  const out = new Map<string, string>();
  for (const [map, bindings] of Object.entries(CODEMIRROR_KEYMAPS)) {
    for (const b of bindings) {
      const name = (p === "mac" ? b.mac : (b.linux ?? b.win)) ?? b.key;
      if (!name) continue;
      const base = cmChord(name, p);
      out.set(chordId(base), `${map}: ${name}`);
      if (b.shift)
        out.set(chordId({ ...base, shift: true }), `${map}: Shift-${name}`);
    }
  }
  return out;
}

const bindingsOf = (id: ShortcutId) =>
  SHORTCUTS.find((s) => s.id === id)?.defaultBindings ?? [];

/** Every CodeMirror default that one of `bindings` would take, on either platform. */
function takenFromCodeMirror(bindings: readonly KeyBinding[]): string[] {
  const hits: string[] = [];
  for (const p of ["mac", "other"] as const) {
    const cm = codeMirrorChords(p);
    for (const b of bindings) {
      const hit = cm.get(chordId(appChord(b, p)));
      if (hit) hits.push(`${p} ${hit}`);
    }
  }
  return hits;
}

const mod = { [MOD_PROP]: true } as const;

describe("view keys leave the editor its own keys", () => {
  it("the check sees a key CodeMirror uses (positive control)", () => {
    expect(takenFromCodeMirror([{ ...mod, shift: true, key: "k" }])).toContain(
      "other defaultKeymap: Shift-Mod-k",
    );
    expect(
      takenFromCodeMirror([{ ...mod, shift: true, key: "g" }]).join(),
    ).toMatch(/searchKeymap: Shift-Mod-g/);
    expect(
      takenFromCodeMirror([{ ...mod, shift: true, key: "m" }]).join(),
    ).toMatch(/lintKeymap: Mod-Shift-m/);
  });

  it("every view key is bound", () => {
    for (const id of VIEW_KEYS) expect(bindingsOf(id), id).not.toHaveLength(0);
  });

  it("no view key equals a CodeMirror default binding", () => {
    for (const id of VIEW_KEYS)
      expect(takenFromCodeMirror(bindingsOf(id)), id).toEqual([]);
  });

  it("no view key equals another app shortcut", () => {
    for (const p of ["mac", "other"] as const) {
      const owner = new Map<string, ShortcutId>();
      for (const s of SHORTCUTS)
        if (!VIEW_KEYS.includes(s.id))
          for (const b of s.defaultBindings)
            owner.set(chordId(appChord(b, p)), s.id);
      for (const id of VIEW_KEYS)
        for (const b of bindingsOf(id))
          expect(owner.get(chordId(appChord(b, p))), `${p} ${id}`).toBe(
            undefined,
          );
    }
  });

  it("the terminal rewrites none of them", () => {
    for (const p of ["mac", "other"] as const)
      for (const id of VIEW_KEYS)
        for (const b of bindingsOf(id)) {
          const c = appChord(b, p);
          const event = {
            ctrlKey: c.ctrl,
            altKey: c.alt,
            metaKey: c.meta,
            key: b.key,
            code: b.key.length === 1 ? `Key${b.key.toUpperCase()}` : b.key,
          };
          expect(
            terminalShellRewrite(event, {
              isMac: p === "mac",
              altScreen: false,
            }),
            `${p} ${id}`,
          ).toBeNull();
        }
  });
});

describe("view keys leave vim mode its own keys", () => {
  let view: EditorView | null = null;
  afterEach(() => {
    view?.destroy();
    view = null;
  });

  /**
   * Vim's name for a chord, from vim's own event reader over the event a
   * browser sends: Shift makes a letter's `key` its capital ("G", not "<S-g>").
   */
  function vimName(c: Chord, key: string): string {
    const letter = /^[a-z]$/i.test(key);
    const name = Vim.vimKeyFromEvent(
      new KeyboardEvent("keydown", {
        key: letter && c.shift ? key.toUpperCase() : key,
        code: letter ? `Key${key.toUpperCase()}` : key,
        ctrlKey: c.ctrl,
        altKey: c.alt,
        metaKey: c.meta,
        shiftKey: c.shift,
      }),
    );
    if (!name) throw new Error(`vim reads no key from ${key}`);
    return name;
  }

  function mapped(key: string, mode: "normal" | "insert"): boolean {
    view?.destroy();
    view = new EditorView({
      doc: "one\ntwo\nthree",
      extensions: [vim()],
      parent: document.body,
    });
    const cm = getCM(view);
    if (!cm) throw new Error("vim did not attach");
    if (mode === "insert") Vim.handleKey(cm, "i", "user");
    return !!Vim.findKey(cm, key, "user");
  }

  it("the check sees a key vim uses (positive control)", () => {
    expect(mapped("<C-d>", "normal")).toBe(true);
    expect(mapped("<C-w>", "insert")).toBe(true);
    // A shifted letter must be spelled as vim spells it, or it never matches.
    const shiftG = vimName(appChord({ shift: true, key: "g" }, "other"), "g");
    expect(shiftG).toBe("G");
    expect(mapped(shiftG, "normal")).toBe(true);
    expect(
      vimName(appChord({ ...mod, shift: true, key: "b" }, "other"), "b"),
    ).toBe("<C-S-B>");
  });

  it("no view key is a vim key, in normal or insert mode", () => {
    for (const p of ["mac", "other"] as const)
      for (const id of VIEW_KEYS)
        for (const b of bindingsOf(id)) {
          const name = vimName(appChord(b, p), b.key);
          expect(mapped(name, "normal"), `${p} ${id} ${name}`).toBe(false);
          expect(mapped(name, "insert"), `${p} ${id} ${name}`).toBe(false);
        }
  });
});
