// @vitest-environment jsdom

import { listBuiltinThemes } from "@/modules/theme";
import catppuccinIcons from "@iconify-json/catppuccin/icons.json";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { EntryRow } from "../TreeRow";
import * as fileIconsMod from "./fileIcons";
import * as folderIconsMod from "./folderIcons";
import { fileIconUrl, folderIconUrl } from "./iconResolver";

// WCAG 2.2 SC 1.4.11: a graphic that tells files apart needs 3:1 on its surface.
const NON_TEXT = 3;

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const full =
    hex.length === 4 ? `#${[...hex.slice(1)].map((c) => c + c).join("")}` : hex;
  const m = /^#([0-9a-f]{6})$/i.exec(full);
  if (!m) throw new Error(`contrast check reads #rgb or #rrggbb, got ${hex}`);
  const n = Number.parseInt(m[1], 16);
  return (
    0.2126 * channel((n >> 16) & 0xff) +
    0.7152 * channel((n >> 8) & 0xff) +
    0.0722 * channel(n & 0xff)
  );
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Every colour the icon paints, leaving out masks and gradient stops, which are never seen. */
function paintedColours(url: string): string[] {
  const prefix = "data:image/svg+xml;utf8,";
  expect(url.startsWith(prefix)).toBe(true);
  const svg = decodeURIComponent(url.slice(prefix.length))
    .replace(/<mask[\s\S]*?<\/mask>/g, "")
    .replace(/<defs>[\s\S]*?<\/defs>/g, "");
  return [...svg.matchAll(/(?:fill|stroke)="(#[0-9a-f]{3,6})"/gi)].map((m) =>
    m[1].toLowerCase(),
  );
}

// Every surface an icon sits on in a light theme. Terax declares no colours
// and draws the stylesheet's white.
const LIGHT_SURFACES = [
  "#ffffff",
  ...listBuiltinThemes().flatMap((t) => {
    const c = t.variants.light?.colors;
    if (!c) return [];
    return [
      c.background,
      c.card,
      c.popover,
      c.muted,
      c.accent,
      c.sidebar,
      c.sidebarAccent,
    ].filter((v): v is string => v !== undefined);
  }),
];

const fileNames = [
  ...Object.keys(fileIconsMod.fileNames as Record<string, string>),
  ...Object.keys(fileIconsMod.fileExtensions as Record<string, string>).map(
    (ext) => `a.${ext}`,
  ),
  "untitled",
];
const folderNames = [
  "",
  ...Object.keys(folderIconsMod.folderNames as Record<string, string>),
];

function everyUrl(mode: "light" | "dark"): string[] {
  return [
    ...fileNames.map((n) => fileIconUrl(n, mode)),
    ...folderNames.flatMap((n) => [
      folderIconUrl(n, false, mode),
      folderIconUrl(n, true, mode),
    ]),
  ];
}

describe("file and folder icons in a light theme", () => {
  it("covers many light surfaces and many icons", () => {
    expect(LIGHT_SURFACES.length).toBeGreaterThanOrEqual(20);
    expect(everyUrl("light").length).toBeGreaterThan(500);
  });

  it("paints every colour at 3:1 or more on every light surface", () => {
    const failures = new Set<string>();
    for (const url of everyUrl("light")) {
      for (const colour of paintedColours(url)) {
        for (const surface of LIGHT_SURFACES) {
          const r = contrast(colour, surface);
          if (r < NON_TEXT) {
            failures.add(`${colour} on ${surface} ${r.toFixed(2)}:1`);
          }
        }
      }
    }
    expect([...failures]).toEqual([]);
  });

  it("keeps the dark theme's icons exactly as the icon set draws them", () => {
    const set = catppuccinIcons as unknown as {
      icons: Record<string, { body: string }>;
    };
    const svg = decodeURIComponent(
      folderIconUrl("", false, "dark").split(",")[1],
    );
    expect(svg).toContain(set.icons.folder.body);
  });
});

describe("an explorer row follows the theme", () => {
  afterEach(() => {
    cleanup();
    document.documentElement.classList.remove("light", "dark");
  });

  it("redraws its icon when the theme turns from light to dark", async () => {
    document.documentElement.classList.add("light");
    const noop = () => {};
    const { container } = render(
      <EntryRow
        treeItemId="r"
        path="/w/src"
        name="src"
        isDir
        isExpanded={false}
        depth={0}
        actions={{
          toggle: noop,
          openLink: noop,
          beginRename: noop,
          commitRename: noop,
          cancelRename: noop,
        }}
        renameInProgress={false}
        isSelected={false}
        isRenaming={false}
        onOpenFile={noop}
        onSelectPath={noop}
      />,
    );
    const src = () => container.querySelector("img")?.getAttribute("src");
    expect(src()).toBe(folderIconUrl("src", false, "light"));

    await act(async () => {
      document.documentElement.classList.replace("light", "dark");
      // The class is watched by a MutationObserver, which reports in a microtask.
      await Promise.resolve();
    });
    expect(src()).toBe(folderIconUrl("src", false, "dark"));
    expect(src()).not.toBe(folderIconUrl("src", false, "light"));
  });
});
