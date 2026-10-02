import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it, vi } from "vitest";

const written = vi.hoisted(() => ({ keys: [] as [string, unknown][] }));
const build = vi.hoisted(() => ({ phone: false }));

vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set(key: string, value: unknown) {
      written.keys.push([key, value]);
    },
    async save() {},
    async entries() {
      return [];
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));
vi.mock("./settingsSheet", () => ({ isPhoneBuild: () => build.phone }));

beforeEach(() => {
  written.keys = [];
  build.phone = false;
});

describe("the phone's terminal size is its own", () => {
  it("writes only the phone key and leaves the desktop's alone", async () => {
    const store = await import("./store");
    await store.setPhoneTerminalFontSize(18);
    expect(written.keys).toEqual([["phoneTerminalFontSize", 18]]);
  });

  it("clamps like the desktop setter", async () => {
    const store = await import("./store");
    await store.setPhoneTerminalFontSize(999);
    await store.setPhoneTerminalFontSize(Number.NaN);
    expect(written.keys).toEqual([
      ["phoneTerminalFontSize", store.TERMINAL_FONT_SIZE_MAX],
      ["phoneTerminalFontSize", store.PHONE_TERMINAL_FONT_SIZE_DEFAULT],
    ]);
  });

  it("the desktop setter never touches the phone key", async () => {
    const store = await import("./store");
    await store.setTerminalFontSize(20);
    expect(written.keys).toEqual([["terminalFontSize", 20]]);
  });

  it("starts the phone no smaller than the desktop, and at a size it offers", async () => {
    const store = await import("./store");
    expect(store.PHONE_TERMINAL_FONT_SIZE_DEFAULT).toBeGreaterThanOrEqual(
      store.TERMINAL_FONT_SIZE_DEFAULT,
    );
    expect(store.TERMINAL_FONT_SIZES).toContain(
      store.PHONE_TERMINAL_FONT_SIZE_DEFAULT,
    );
  });

  it("offers 11 px, as the editor does", async () => {
    const store = await import("./store");
    expect(store.TERMINAL_FONT_SIZES).toContain(11);
  });

  // A size the picker offers but the clamp moves would snap on write.
  it("writes every offered size unchanged", async () => {
    const store = await import("./store");
    for (const size of store.TERMINAL_FONT_SIZES) {
      await store.setTerminalFontSize(size);
    }
    expect(written.keys).toEqual(
      store.TERMINAL_FONT_SIZES.map((s) => ["terminalFontSize", s]),
    );
  });

  it("each build reads its own size while the terminal override is on", async () => {
    const store = await import("./store");
    const prefs = {
      ...store.DEFAULT_PREFERENCES,
      terminalFontOverride: true,
      terminalFontSize: 16,
      phoneTerminalFontSize: 11,
    };
    expect(store.terminalBaseFontSize(prefs)).toBe(16);
    expect(store.terminalOwnFontSize(prefs)).toBe(16);
    build.phone = true;
    expect(store.terminalBaseFontSize(prefs)).toBe(11);
    expect(store.terminalOwnFontSize(prefs)).toBe(11);
  });

  it("neither build's own size counts while the override is off", async () => {
    const store = await import("./store");
    const prefs = {
      ...store.DEFAULT_PREFERENCES,
      fontSize: 18,
      terminalFontSize: 16,
      phoneTerminalFontSize: 11,
    };
    expect(store.terminalBaseFontSize(prefs)).toBe(18);
    build.phone = true;
    expect(store.terminalBaseFontSize(prefs)).toBe(18);
  });

  // The seam is only as good as its last reader: one surface left on the raw
  // pref renders the desktop's size beside a phone-sized terminal. Ranging
  // over the whole source tree catches the next one too, which a list of files
  // cannot — and the settings UI that edits the size lives outside `modules/`.
  // Rooted at `src/`, never `app/`: that adds node_modules — ~20x the files,
  // no source — and a walk slow enough to time out under load.
  it("no surface renders from the raw desktop pref", () => {
    const src = fileURLToPath(new URL("../../", import.meta.url));
    const offenders: string[] = [];
    const walk = (dir: string): void => {
      for (const e of readdirSync(dir, { withFileTypes: true })) {
        const at = `${dir}${e.name}`;
        if (e.isDirectory()) {
          walk(`${at}/`);
          continue;
        }
        if (!/\.tsx?$/.test(e.name) || /\.test\./.test(e.name)) continue;
        if (at.endsWith("modules/settings/store.ts")) continue;
        // The override rule itself, which branches on the build it is given.
        if (at.endsWith("modules/settings/fontSettings.ts")) continue;
        if (/\.terminalFontSize\b/.test(readFileSync(at, "utf8"))) {
          offenders.push(at.slice(src.length));
        }
      }
    };
    walk(src);
    expect(offenders).toEqual([]);
  });
});
