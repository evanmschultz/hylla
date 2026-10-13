// @vitest-environment jsdom

import { readdirSync, readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { answerIpc, freshStore, writes } from "./store.test-support";

afterEach(() => {
  clearMocks();
  vi.unstubAllEnvs();
  vi.resetModules();
});

/** `src/`, from the path string: under jsdom a `URL` is jsdom's. */
const SRC = `${resolve(dirname(fileURLToPath(import.meta.url)), "../..")}/`;

/** The real store on `build`, its settings holding `rows`, over Tauri's IPC. */
async function storeOn(
  build: "desktop" | "mobile",
  rows: Record<string, unknown> = {},
) {
  const calls = answerIpc(
    build === "desktop"
      ? { desktop: { ...rows }, files: {} }
      : { desktop: {}, files: { "hylla-settings.json": { ...rows } } },
  );
  const store = await freshStore(build);
  return { store, written: () => writes(calls) };
}

describe("zoom level", () => {
  it("the desktop may zoom from 50% to 200%", async () => {
    const { store, written } = await storeOn("desktop");
    await store.setZoomLevel(0.1);
    await store.setZoomLevel(9);
    await store.setZoomLevel(0.5);
    expect(written()).toEqual([
      ["zoomLevel", 0.5],
      ["zoomLevel", 2],
      ["zoomLevel", 0.5],
    ]);
  });

  // 44pt phone targets are 44 CSS px at 100%; below it they shrink under 44pt.
  it("the phone never zooms under 100%", async () => {
    const { store, written } = await storeOn("mobile");
    await store.setZoomLevel(0.5);
    expect(written()).toEqual([["zoomLevel", 1]]);
    expect(store.zoomMin()).toBe(1);
  });

  it("a stored level outside the range loads clamped", async () => {
    const { store } = await storeOn("mobile", { zoomLevel: 0.6 });
    expect((await store.loadPreferences()).zoomLevel).toBe(1);
  });

  it("a non-number resets to 100%", async () => {
    const { store, written } = await storeOn("desktop");
    await store.setZoomLevel(Number.NaN);
    expect(written()).toEqual([["zoomLevel", 1]]);
  });

  it("ten steps of 10% land exactly on 200%", async () => {
    const { store } = await storeOn("desktop");
    let z = 1;
    for (let i = 0; i < 10; i++) z = store.clampZoomLevel(z + 0.1);
    expect(z).toBe(2);
  });

  // Unrounded, 1.1 - 0.1 is 1.0000000000000002: Reset would never go inert.
  it("a step back down lands exactly on 100%", async () => {
    const { store } = await storeOn("desktop");
    expect(store.clampZoomLevel(1.1 - 0.1)).toBe(1);
    expect(store.clampZoomLevel(0.7 + 0.1)).toBe(0.8);
  });

  // Page zoom already scales every pixel. A surface that ALSO multiplies by
  // the level, or a CSS `zoom`, scales twice or cancels the page zoom out.
  // Ranging over the tree catches the next one, which a file list cannot.
  it("nothing but the page zoom scales by the level", () => {
    const src = SRC;
    const allowed = new Set([
      "lib/useZoom.ts",
      "modules/settings/store.ts",
      "settings/sections/ZoomSetting.tsx",
    ]);
    const offenders: string[] = [];
    const walk = (dir: string): void => {
      for (const e of readdirSync(dir, { withFileTypes: true })) {
        const at = `${dir}${e.name}`;
        if (e.isDirectory()) {
          walk(`${at}/`);
          continue;
        }
        if (!/\.(tsx?|css)$/.test(e.name) || /\.test\./.test(e.name)) continue;
        const rel = at.slice(src.length);
        const text = readFileSync(at, "utf8");
        if (/(^|[\s;{"'])zoom\s*:/m.test(text)) offenders.push(`${rel} zoom:`);
        if (/zoom-(content|exempt)\b/.test(text)) offenders.push(rel);
        if (!allowed.has(rel) && /\bzoomLevel\b/.test(text)) {
          offenders.push(`${rel} reads zoomLevel`);
        }
        // The CSS mirror of the zoom may only UNDO it, to hold a physical
        // size; multiplying by it scales a second time.
        if (rel.endsWith(".css")) {
          for (const m of text.matchAll(/var\(\s*--app-zoom/g)) {
            const before = text.slice(0, m.index).trimEnd();
            if (!before.endsWith("/"))
              offenders.push(`${rel} scales by --app-zoom`);
          }
        } else if (
          rel !== "lib/useZoom.ts" &&
          /--app-zoom|ZOOM_CSS_VAR/.test(text)
        ) {
          offenders.push(`${rel} reads --app-zoom`);
        }
      }
    };
    walk(src);
    expect(offenders).toEqual([]);
  });

  it("the macOS window-button gaps divide by the zoom", () => {
    const css = readFileSync(`${SRC}styles/globals.css`, "utf8");
    for (const cls of [
      "mac-window-buttons-gap",
      "mac-window-buttons-gap-settings",
    ]) {
      const rule = css.match(new RegExp(`\\.${cls}\\s*\\{([^}]*)\\}`));
      expect(rule, cls).not.toBeNull();
      expect(rule?.[1]).toMatch(
        /padding-left:\s*calc\(\s*\d+px\s*\/\s*var\(--app-zoom\)\s*\)/,
      );
      // The header height the buttons sit in is physical too, at zoom < 1.
      expect(rule?.[1]).toMatch(
        /min-height:\s*max\(\s*\d+px\s*,\s*calc\(\s*\d+px\s*\/\s*var\(--app-zoom\)\s*\)\s*\)/,
      );
    }
  });
});
