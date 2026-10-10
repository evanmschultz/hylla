import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { ALL_SETTINGS_TABS } from "@/modules/settings/settingsSheet";
import { describe, expect, it } from "vitest";
import { SETTINGS_INDEX, searchSettings } from "./settingsIndex";

const SRC = fileURLToPath(new URL("../", import.meta.url));

/** Every settings source a findable row can live in. */
function sources(): { path: string; text: string }[] {
  const out: { path: string; text: string }[] = [];
  const walk = (dir: string) => {
    for (const e of readdirSync(dir, { withFileTypes: true })) {
      const at = `${dir}${e.name}`;
      if (e.isDirectory()) walk(`${at}/`);
      else if (
        /\.tsx?$/.test(e.name) &&
        !/\.test\./.test(e.name) &&
        e.name !== "settingsIndex.ts"
      ) {
        out.push({
          path: at.slice(SRC.length),
          text: readFileSync(at, "utf8"),
        });
      }
    }
  };
  walk(`${SRC}settings/`);
  const pairing = `${SRC}features/pairing/PairingPanel.tsx`;
  out.push({
    path: "features/pairing/PairingPanel.tsx",
    text: readFileSync(pairing, "utf8"),
  });
  return out;
}

type Row = { path: string; title: string; description?: string };

/** Each row's literal title and literal description, as the source writes them. */
function literalRows(): Row[] {
  const rows: Row[] = [];
  const tag =
    /<(SettingRow|FontFamilyInput|SectionHeader)\b((?:=>|[^>])*?)\/?>/gs;
  for (const { path, text } of sources()) {
    for (const m of text.matchAll(tag)) {
      const props = m[2] ?? "";
      const title = /\b(?:searchTitle|title)="([^"]+)"/.exec(props)?.[1];
      if (!title) continue;
      const description =
        /\bdescription="([^"]*)"/.exec(props)?.[1] ??
        /\bdescription='([^']*)'/.exec(props)?.[1];
      rows.push({ path, title, description });
    }
    for (const m of text.matchAll(/data-setting-title="([^"]+)"/g)) {
      rows.push({ path, title: m[1] as string });
    }
  }
  return rows;
}

describe("the settings search index", () => {
  it("holds every row the settings show by a literal title", () => {
    const indexed = new Set(SETTINGS_INDEX.map((e) => e.title));
    const missing = literalRows()
      .filter((r) => !indexed.has(r.title))
      .map((r) => `${r.path}: ${r.title}`);
    expect(missing).toEqual([]);
  });

  it("holds no title the settings no longer show", () => {
    const all = sources()
      .map((s) => s.text)
      .join("\n");
    // A title the page marks: a row's own, a marked group's, or a row
    // built from a list of titles.
    const marked = (t: string) =>
      all.includes(`title="${t}"`) ||
      all.includes(`searchTitle="${t}"`) ||
      all.includes(`title: "${t}"`) ||
      all.includes(`TITLE = "${t}"`);
    const gone = SETTINGS_INDEX.filter((e) => !marked(e.title)).map(
      (e) => e.title,
    );
    expect(gone).toEqual([]);
  });

  it("finds a row by the same words the row shows", () => {
    // A title one tab shows in several states (Models) matches any of them.
    const shown = new Map<string, Set<string>>();
    for (const r of literalRows()) {
      if (r.description === undefined) continue;
      shown.set(r.title, (shown.get(r.title) ?? new Set()).add(r.description));
    }
    const drifted = SETTINGS_INDEX.filter((e) => {
      const said = shown.get(e.title);
      return said !== undefined && !said.has(e.description ?? "");
    }).map((e) => e.title);
    expect(drifted).toEqual([]);
  });

  it("names only tabs that exist", () => {
    for (const e of SETTINGS_INDEX) {
      expect(ALL_SETTINGS_TABS).toContain(e.tab);
    }
  });
});

describe("searching", () => {
  const tabs = [...ALL_SETTINGS_TABS];

  it("finds by title, best match first", () => {
    const titles = searchSettings("font size", tabs, false).map((e) => e.title);
    expect(titles[0]).toBe("Font size");
    expect(titles).toContain("Terminal font size");
    expect(titles).toContain("Editor font size");
  });

  it("finds by description and by keyword", () => {
    const thick = searchSettings("thick", tabs, false).map((e) => e.title);
    expect(thick).toEqual([
      "Font weight",
      "Bold weight",
      "Terminal font weight",
      "Terminal bold weight",
    ]);
    expect(searchSettings("starship", tabs, false).map((e) => e.title)).toEqual(
      ["Bold weight", "Terminal bold weight"],
    );
    // Each surface's own size is found by the surface's name.
    expect(
      searchSettings("board size", tabs, false).map((e) => e.title),
    ).toContain("Sizes by surface");
    expect(searchSettings("dark mode", tabs, false)[0]?.title).toBe(
      "Appearance",
    );
  });

  it("every word must match, in any case", () => {
    expect(searchSettings("VIM keybindings", tabs, false)[0]?.title).toBe(
      "Vim mode",
    );
    expect(searchSettings("vim zebra", tabs, false)).toEqual([]);
  });

  it("finds only what this build shows", () => {
    const phone = searchSettings("launch at login", tabs, true);
    expect(phone).toEqual([]);
    expect(searchSettings("compose", tabs, false)).toEqual([]);
    expect(searchSettings("compose", tabs, true)[0]?.title).toBe(
      "Autocorrect in Compose",
    );
    expect(
      searchSettings("pairing", ["general"], false).map((e) => e.tab),
    ).not.toContain("pairing");
  });

  it("an empty query finds nothing, not everything", () => {
    expect(searchSettings("   ", tabs, false)).toEqual([]);
  });
});
