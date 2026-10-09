// @vitest-environment jsdom

import { cleanup } from "@testing-library/react";
import { FitAddon } from "@xterm/addon-fit";
import type { Terminal } from "@xterm/xterm";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  DesktopIpc,
  DesktopShells,
  installTerminalHost,
  mountSession,
} from "../terminalBoundary.test-support";

vi.mock("@xterm/addon-webgl", () => import("../terminalBoundary.test-support"));

/** The one installed family the host knows, by weight; every other is absent. */
const INSTALLED = "IosevkaTerm Nerd Font Mono";
const FACE_BYTES: Record<number, ArrayBuffer> = {
  300: new ArrayBuffer(3),
  400: new ArrayBuffer(4),
  600: new ArrayBuffer(6),
  700: new ArrayBuffer(8),
};
// The desktop host is the boundary: its lookup has its own tests against Core
// Text and real font files (src-tauri/src/modules/fonts.rs).
const ipc = new DesktopIpc().install();
const shells = new DesktopShells(ipc);
ipc.answer = shells.answering((cmd, raw) => {
  const args = raw as { family: string; weight: number; name: string };
  if (cmd === "installed_font_family") {
    if (args.name === INSTALLED) {
      return { family: INSTALLED, system: false, bold: true };
    }
    throw { kind: "not_installed", family: args.name };
  }
  if (cmd !== "installed_font_face") throw new Error(`unexpected ${cmd}`);
  const bytes = FACE_BYTES[args.weight];
  if (args.family === INSTALLED && bytes) return bytes;
  throw { kind: "not_installed", family: args.family };
});
const asked = () =>
  ipc.argsOf("installed_font_face").map((a) => {
    const { family, weight } = a as { family: string; weight: number };
    return { family, weight };
  });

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

/** Every fit any terminal made, by the terminal it fitted. */
const fitCalls = vi.spyOn(FitAddon.prototype, "fit");
const fitTerm = new Map<FitAddon, Terminal>();
const fitsOf = (term: Terminal) =>
  fitCalls.mock.contexts.filter((a) => fitTerm.get(a as FitAddon) === term)
    .length;

installTerminalHost();
const { usePreferencesStore } = await import("@/modules/settings/preferences");
const { resolveFontFamily } = await import("@/lib/fonts");
const pool = await import("./rendererPool");
const session = await import("./useTerminalSession");
const { terminalFontRefusal } = await import("./terminalFace");

beforeAll(() => {
  globalThis.FontFace = FakeFontFace as unknown as typeof FontFace;
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: {
      add: (f: FakeFontFace) => {
        added.push({ family: f.family, source: f.source, weight: f.weight });
      },
      load: async () => [],
      ready: Promise.resolve(),
    },
  });
  globalThis.requestAnimationFrame = () => 0;
  globalThis.cancelAnimationFrame = () => {};
});

afterEach(() => {
  cleanup();
  for (const s of session.terminalDebugStats().sessions)
    session.disposeSession(s.leafId);
});

/** A terminal tab on screen; returns the grid it draws in. */
async function acquire(leafId: number) {
  await mountSession(leafId);
  const slot = pool.getSlotForLeaf(leafId);
  if (!slot) throw new Error(`leaf ${leafId} has no grid`);
  fitTerm.set(slot.fitAddon, slot.term);
  return slot;
}

/** A tab out of sight: its idle grid is handed back to the pool, kept. */
async function pooled(leafId: number) {
  const tab = await mountSession(leafId);
  const slot = pool.getSlotForLeaf(leafId);
  tab.show(false);
  await vi.waitFor(() => expect(pool.getSlotForLeaf(leafId)).toBeNull());
  if (!slot) throw new Error(`leaf ${leafId} had no grid`);
  return slot;
}

/** The developer's saved state: the upgrade left the terminal's own font on. */
const SEEDED = {
  fontSize: 12,
  codeFontFamily: "",
  codeFontWeight: "normal",
  codeFontBoldWeight: "auto",
  terminalFontOverride: true,
  terminalFontSize: 12,
  terminalFontFamily: "IosevkaTerm Nerd Font Mono",
  terminalFontWeight: "normal",
  terminalFontBoldWeight: "auto",
  terminalLetterSpacing: 0,
};

beforeEach(() => {
  usePreferencesStore.setState(SEEDED);
  fitCalls.mockClear();
});

describe("with the terminal switch off, every terminal follows the General font", () => {
  it("open and pooled terminals take General size, face and weight in one change, with no pane mounted", async () => {
    const shown = await acquire(1);
    const kept = await pooled(2);
    expect(shown.term.options.fontSize).toBe(12);
    fitCalls.mockClear();

    // What the settings window's writes become in this window's store.
    usePreferencesStore.setState({
      terminalFontOverride: false,
      fontSize: 18,
      codeFontFamily: "Hack Nerd Font",
      codeFontWeight: "300",
    });

    for (const slot of [shown, kept]) {
      expect(slot.term.options).toMatchObject({
        fontSize: 18,
        fontFamily: resolveFontFamily("Hack Nerd Font"),
        fontWeight: "300",
        // Light's bold is Semi-Bold, not xterm's 700.
        fontWeightBold: "600",
        letterSpacing: 0,
      });
    }
    // The shown grid refits once for the whole change, not once per option.
    expect(fitsOf(shown.term)).toBe(1);
  });

  it("each slot's cell is measured from the page's own advance", async () => {
    const slot = await acquire(3);
    const strategy = (
      slot.term as unknown as {
        _core: {
          _charSizeService: { _measureStrategy: { dom?: boolean } };
        };
      }
    )._core._charSizeService._measureStrategy;
    expect(strategy.dom).toBe(true);
  });
});

describe("an installed face reaches the terminal as a web font", () => {
  // WKWebView draws xterm's WebGL glyph atlas, a canvas outside the page, with
  // web and system fonts only: a face the user installed has to become one.
  it("registers the face's regular and bold bytes and draws every terminal with them", async () => {
    const slot = await acquire(10);
    await pool.ensureTerminalFace();

    // Once per weight since the pool started, however often it was asked.
    expect(asked().filter((a) => a.family === INSTALLED)).toEqual([
      { family: INSTALLED, weight: 400 },
      { family: INSTALLED, weight: 700 },
    ]);
    const alias = added[0]?.family;
    expect(alias).toBeTruthy();
    expect(alias).not.toBe(INSTALLED);
    expect(added).toEqual([
      { family: alias, source: FACE_BYTES[400], weight: "400" },
      { family: alias, source: FACE_BYTES[700], weight: "700" },
    ]);
    // The registered face first, then the stack as declared.
    expect(slot.term.options.fontFamily).toBe(
      `"${alias}", ${resolveFontFamily(INSTALLED)}`,
    );
    // A terminal made after the load starts on it.
    expect((await acquire(11)).term.options.fontFamily).toBe(
      slot.term.options.fontFamily,
    );
  });

  it("Light text with auto bold registers and draws bold at Semi-Bold, a new grid included", async () => {
    added.length = 0;
    usePreferencesStore.setState({ terminalFontWeight: "300" });
    const slot = await acquire(13);
    await pool.ensureTerminalFace();
    const alias = added.find((a) => a.weight === "300")?.family;
    expect(alias).toBeTruthy();
    expect(
      added.filter((a) => a.family === alias).map((a) => a.weight),
    ).toEqual(["300", "600"]);
    for (const s of [slot, await acquire(14)]) {
      expect(s.term.options).toMatchObject({
        fontWeight: "300",
        fontWeightBold: "600",
        fontFamily: `"${alias}", ${resolveFontFamily(INSTALLED)}`,
      });
    }
    // A chosen bold weight replaces it everywhere at once.
    usePreferencesStore.setState({ terminalFontBoldWeight: "300" });
    expect(slot.term.options.fontWeightBold).toBe("300");
  });

  it("a family the host does not have keeps the declared stack", async () => {
    added.length = 0;
    usePreferencesStore.setState({ terminalFontFamily: "No Such Font Xyz" });
    const slot = await acquire(12);
    await pool.ensureTerminalFace();
    expect(added).toEqual([]);
    expect(slot.term.options.fontFamily).toBe(
      resolveFontFamily("No Such Font Xyz"),
    );
    // Said for the terminal to show, not only kept to itself.
    expect(terminalFontRefusal()).toEqual({
      font: "No Such Font Xyz",
      reason: 'no installed font is named "No Such Font Xyz"',
    });
  });
});
