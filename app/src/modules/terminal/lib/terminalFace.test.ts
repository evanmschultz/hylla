// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";
import { DesktopIpc } from "../terminalBoundary.test-support";

/** The developer's terminal font, as Core Text names it (`fonts.rs`). */
const IOSEVKA = "IosevkaTerm Nerd Font Mono";
/** Every name the host finds it by, in any case: the break-it table's rows. */
const IOSEVKA_NAMES = [
  IOSEVKA,
  "IosevkaTerm NFM",
  "IosevkaTermNFM",
  "IosevkaTermNFM-Regular",
];
const FACE_BYTES: Record<number, ArrayBuffer> = {
  300: new ArrayBuffer(3),
  400: new ArrayBuffer(4),
  600: new ArrayBuffer(6),
  700: new ArrayBuffer(8),
};
/** A family installed with its regular face only, as Andale Mono ships. */
const REGULAR_ONLY = "Plain Mono";

/** What the host is asked, in order, and what it answers. */
const host = {
  asked: [] as { cmd: string; args: Record<string, unknown> }[],
  /** Typed names the host knows only as system fonts. */
  system: new Set<string>(),
  /** Family names whose faces are installed but will not load. */
  unreadable: new Set<string>(),
  /** Typed names the host answers only once their gate opens. */
  gates: new Map<string, Promise<void>>(),
};

// The desktop host is the boundary: its lookup has its own tests against Core
// Text and real font files (src-tauri/src/modules/fonts.rs).
new DesktopIpc().install().answer = async (cmd, raw) => {
  const args = raw as Record<string, unknown>;
  host.asked.push({ cmd, args });
  if (cmd === "installed_font_family") {
    const name = String(args.name);
    await host.gates.get(name);
    if (host.system.has(name)) {
      return { family: name, system: true, bold: true };
    }
    const known = IOSEVKA_NAMES.some(
      (n) => n.toLowerCase() === name.trim().toLowerCase(),
    );
    if (known) return { family: IOSEVKA, system: false, bold: true };
    if (name === REGULAR_ONLY) {
      return { family: REGULAR_ONLY, system: false, bold: false };
    }
    throw { kind: "not_installed", family: name };
  }
  if (cmd === "installed_font_face") {
    const family = String(args.family);
    const bytes = FACE_BYTES[Number(args.weight)];
    if (host.unreadable.has(family)) {
      throw { kind: "read", path: `/fonts/${family}.ttf`, error: "denied" };
    }
    if (family === IOSEVKA && bytes) return bytes;
    // The host answers any weight with the nearest face: here, the regular.
    if (family === REGULAR_ONLY) return FACE_BYTES[400];
    throw { kind: "not_installed", family };
  }
  throw new Error(`unexpected ${cmd}`);
};

/** Every face the page registered, in order. */
const added: { family: string; source: unknown; weight: string }[] = [];
class FakeFontFace {
  constructor(
    readonly family: string,
    readonly source: unknown,
    readonly descriptors: { weight?: string } = {},
  ) {}
  get weight() {
    return this.descriptors.weight ?? "normal";
  }
  load() {
    return Promise.resolve(this);
  }
}

const FALLBACK = 'ui-monospace, "SF Mono", SFMono-Regular, Menlo, monospace';
const stackOf = (name: string) => `"${name}", ${FALLBACK}`;

/** A fresh module per test: nothing a previous test asked is remembered. */
async function fresh() {
  vi.resetModules();
  return import("./terminalFace");
}

beforeEach(() => {
  host.asked.length = 0;
  host.system.clear();
  host.unreadable.clear();
  host.gates.clear();
  added.length = 0;
  globalThis.FontFace = FakeFontFace as unknown as typeof FontFace;
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: {
      add: (f: FakeFontFace) => {
        added.push({ family: f.family, source: f.source, weight: f.weight });
      },
    },
  });
});

describe("the faces the page has already", () => {
  it.each([
    FALLBACK,
    "monospace",
    "ui-monospace, monospace",
  ])("%s is never asked of the host", async (stack) => {
    const face = await fresh();
    await face.loadTerminalFace(stack, "normal", "700");
    expect(await face.terminalFontProblem(stack)).toBeNull();
    expect(host.asked).toEqual([]);
    expect(face.terminalStack(stack, "normal", "700")).toBe(stack);
    expect(face.terminalFontRefusal()).toBeNull();
  });
});

describe("every spelling of an installed font", () => {
  it("registers the one face, under the font's own family, once", async () => {
    const face = await fresh();
    const spellings = [
      ...IOSEVKA_NAMES,
      "iosevkaterm nerd font mono",
      "IOSEVKATERM NERD FONT MONO",
    ];
    const stacks: string[] = [];
    for (const typed of spellings) {
      await face.loadTerminalFace(stackOf(typed), "normal", "700");
      expect(face.terminalFontRefusal(), typed).toBeNull();
      stacks.push(face.terminalStack(stackOf(typed), "normal", "700"));
    }
    // Two weights, loaded from the font's own family, whatever was typed.
    expect(host.asked.filter((a) => a.cmd === "installed_font_face")).toEqual([
      { cmd: "installed_font_face", args: { family: IOSEVKA, weight: 400 } },
      { cmd: "installed_font_face", args: { family: IOSEVKA, weight: 700 } },
    ]);
    const alias = added[0]?.family ?? "";
    expect(alias).toContain(IOSEVKA);
    expect(alias).not.toBe(IOSEVKA);
    expect(added).toEqual([
      { family: alias, source: FACE_BYTES[400], weight: "400" },
      { family: alias, source: FACE_BYTES[700], weight: "700" },
    ]);
    // Each terminal stack starts with that face, then the stack as typed.
    stacks.forEach((s, i) => {
      expect(s).toBe(`"${alias}", ${stackOf(spellings[i] ?? "")}`);
    });
  });

  it("with no bold face, registers the regular only, so bold is drawn bold", async () => {
    const face = await fresh();
    await face.loadTerminalFace(stackOf(REGULAR_ONLY), "normal", "700");
    expect(face.terminalFontRefusal()).toBeNull();
    // The regular face registered at 700 would be drawn for bold as it is.
    expect(added.map((a) => a.weight)).toEqual(["400"]);
    expect(
      host.asked
        .filter((a) => a.cmd === "installed_font_face")
        .map((a) => a.args.weight),
    ).toEqual([400]);
    // The missing bold does not hold the face back from the terminal.
    expect(face.terminalStack(stackOf(REGULAR_ONLY), "normal", "700")).toBe(
      `"${added[0]?.family}", ${stackOf(REGULAR_ONLY)}`,
    );
  });

  it("with no bold face and a bold setting, registers the regular at its own weight", async () => {
    const face = await fresh();
    await face.loadTerminalFace(stackOf(REGULAR_ONLY), "bold", "900");
    expect(added.map((a) => a.weight)).toEqual(["400"]);
    expect(face.terminalStack(stackOf(REGULAR_ONLY), "bold", "900")).toBe(
      `"${added[0]?.family}", ${stackOf(REGULAR_ONLY)}`,
    );
  });

  it("registers bold at the bold setting, so Light text gets a Semi-Bold bold, not 700", async () => {
    const face = await fresh();
    await face.loadTerminalFace(stackOf(IOSEVKA), "300", "600");
    expect(
      host.asked
        .filter((a) => a.cmd === "installed_font_face")
        .map((a) => a.args.weight),
    ).toEqual([300, 600]);
    expect(added.map((a) => [a.weight, a.source])).toEqual([
      ["300", FACE_BYTES[300]],
      ["600", FACE_BYTES[600]],
    ]);
    // Ready only once both are in: the alias leads the stack.
    expect(face.terminalStack(stackOf(IOSEVKA), "300", "600")).toBe(
      `"${added[0]?.family}", ${stackOf(IOSEVKA)}`,
    );
    // A bold weight never loaded keeps the declared stack.
    expect(face.terminalStack(stackOf(IOSEVKA), "300", "700")).toBe(
      stackOf(IOSEVKA),
    );
  });

  it("bold set to the text's own weight registers one face", async () => {
    const face = await fresh();
    await face.loadTerminalFace(stackOf(IOSEVKA), "300", "300");
    expect(added.map((a) => a.weight)).toEqual(["300"]);
  });

  it("a font macOS ships is drawn as declared, with no web font", async () => {
    host.system.add("Menlo");
    const face = await fresh();
    await face.loadTerminalFace(stackOf("Menlo"), "normal", "700");
    expect(added).toEqual([]);
    expect(face.terminalStack(stackOf("Menlo"), "normal", "700")).toBe(
      stackOf("Menlo"),
    );
    expect(face.terminalFontRefusal()).toBeNull();
  });
});

describe("a font the terminal cannot draw", () => {
  it("asks the host for a user-chosen JetBrains Mono rather than assuming it ships", async () => {
    const face = await fresh();
    const stack = stackOf("JetBrains Mono");
    await face.loadTerminalFace(stack, "normal", "700");
    expect(host.asked).toEqual([
      { cmd: "installed_font_family", args: { name: "JetBrains Mono" } },
    ]);
    expect(face.terminalFontRefusal()).toEqual({
      font: "JetBrains Mono",
      reason: 'no installed font is named "JetBrains Mono"',
    });
    expect(face.terminalStack(stack, "normal", "700")).toBe(stack);
  });

  it("is said with the font and the host's reason, and keeps the stack", async () => {
    const face = await fresh();
    const heard = vi.fn();
    face.subscribeTerminalFontRefusal(heard);
    await face.loadTerminalFace(stackOf("No Such Font"), "normal", "700");
    expect(face.terminalFontRefusal()).toEqual({
      font: "No Such Font",
      reason: 'no installed font is named "No Such Font"',
    });
    expect(heard).toHaveBeenCalled();
    expect(face.terminalStack(stackOf("No Such Font"), "normal", "700")).toBe(
      stackOf("No Such Font"),
    );
    expect(await face.terminalFontProblem(stackOf("No Such Font"))).toBe(
      'no installed font is named "No Such Font"',
    );
    // Fixed: the font changes to one that loads, and the refusal goes.
    await face.loadTerminalFace(stackOf(IOSEVKA), "normal", "700");
    expect(face.terminalFontRefusal()).toBeNull();
  });

  it("a face found but not loaded is said too", async () => {
    host.unreadable.add(IOSEVKA);
    const face = await fresh();
    await face.loadTerminalFace(stackOf(IOSEVKA), "normal", "700");
    expect(face.terminalFontRefusal()).toEqual({
      font: IOSEVKA,
      reason: `its file /fonts/${IOSEVKA}.ttf could not be read: denied`,
    });
    expect(face.terminalStack(stackOf(IOSEVKA), "normal", "700")).toBe(
      stackOf(IOSEVKA),
    );
  });

  it("is asked again, so a font installed meanwhile is found", async () => {
    const face = await fresh();
    await face.loadTerminalFace(stackOf("Later Mono"), "normal", "700");
    await face.loadTerminalFace(stackOf("Later Mono"), "normal", "700");
    expect(
      host.asked.filter((a) => a.cmd === "installed_font_family"),
    ).toHaveLength(2);
  });

  it("dismissed, stays hidden for that font only", async () => {
    const face = await fresh();
    await face.loadTerminalFace(stackOf("No Such Font"), "normal", "700");
    face.dismissTerminalFontRefusal();
    expect(face.terminalFontRefusal()).toBeNull();
    // Any other setting change re-runs the load: still dismissed.
    await face.loadTerminalFace(stackOf("No Such Font"), "normal", "700");
    expect(face.terminalFontRefusal()).toBeNull();
    // Another missing font is a new thing to say.
    await face.loadTerminalFace(stackOf("Other Missing"), "normal", "700");
    expect(face.terminalFontRefusal()?.font).toBe("Other Missing");
  });

  it("an older answer never replaces a newer font's", async () => {
    let answer = () => {};
    host.gates.set(
      "No Such Font",
      new Promise<void>((r) => {
        answer = r;
      }),
    );
    const face = await fresh();
    const slow = face.loadTerminalFace(
      stackOf("No Such Font"),
      "normal",
      "700",
    );
    await face.loadTerminalFace(stackOf(IOSEVKA), "normal", "700");
    answer();
    await slow;
    expect(face.terminalFontRefusal()).toBeNull();
  });
});
