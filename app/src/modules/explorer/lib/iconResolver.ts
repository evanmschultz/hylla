import catppuccinIcons from "@iconify-json/catppuccin/icons.json";
import { useSyncExternalStore } from "react";
import { EXT_TO_LANGUAGE_ID } from "./constants";
import * as fileIconsMod from "./fileIcons";
import * as folderIconsMod from "./folderIcons";

const catFileNames = fileIconsMod.fileNames as Record<string, string>;
const catFileExtensions = fileIconsMod.fileExtensions as Record<string, string>;
const catLanguageIds = fileIconsMod.languageIds as Record<string, string>;
const catFolderNames = folderIconsMod.folderNames as Record<string, string>;

type IconifySet = {
  icons: Record<string, { body: string }>;
  aliases?: Record<string, { parent: string }>;
  width?: number;
  height?: number;
};

const cat = catppuccinIcons as unknown as IconifySet;
const CAT_W = cat.width ?? 16;
const CAT_H = cat.height ?? 16;

const DEFAULT_FILE = "file";
const DEFAULT_FOLDER = "folder";
const DEFAULT_FOLDER_OPEN = "folder-open";

/** The theme mode an icon is drawn for: the page's `.dark` class decides. */
export type IconMode = "light" | "dark";

/**
 * The icon set paints Catppuccin Macchiato, a dark palette: its pastels fall
 * to about 1.5:1 on a light surface, under the 3:1 a graphic needs (WCAG
 * 1.4.11). In a light theme each one is drawn as its Catppuccin Latte
 * counterpart, darkened where Latte itself falls under 3:1 on the shipped
 * light surfaces. Latte's yellow is mapped too: one icon paints it directly.
 */
const LIGHT_COLOURS: Readonly<Record<string, string>> = {
  "#cad3f5": "#4c4f69",
  "#8aadf4": "#1e66f5",
  "#eed49f": "#a36815",
  "#df8e1d": "#a36815",
  "#a6da95": "#358524",
  "#8087a2": "#717486",
  "#f5a97f": "#c64e09",
  "#ed8796": "#d20f39",
  "#c6a0f6": "#8839ef",
  "#91d7e3": "#037dae",
  "#7dc4e4": "#1a7f91",
  "#f5bde6": "#ab5694",
  "#8bd5ca": "#148087",
  "#ee99a0": "#d13f4c",
  "#b7bdf8": "#5c6dcd",
  "#f4dbd6": "#a16558",
  "#f0c6c6": "#ac5e5e",
};

const LIGHT_COLOUR_RE = new RegExp(Object.keys(LIGHT_COLOURS).join("|"), "gi");

function forMode(body: string, mode: IconMode): string {
  if (mode === "dark") return body;
  return body.replace(
    LIGHT_COLOUR_RE,
    (hex) => LIGHT_COLOURS[hex.toLowerCase()] ?? hex,
  );
}

function readMode(): IconMode {
  return document.documentElement.classList.contains("dark") ? "dark" : "light";
}

function subscribeMode(onChange: () => void): () => void {
  const observer = new MutationObserver(onChange);
  observer.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["class"],
  });
  return () => observer.disconnect();
}

/**
 * The icon mode, read from the class the stylesheet reads, re-rendering the
 * caller when the theme turns.
 */
export function useIconMode(): IconMode {
  return useSyncExternalStore(subscribeMode, readMode, () => "dark");
}

const dataUrlCache = new Map<string, string>();

// Catppuccin's manifest emits names like `folder_src`/`typescript-react`, but
// the iconify export normalizes everything to hyphenated slugs.
function toIconifySlug(name: string): string {
  return name.replace(/_/g, "-");
}

function catBody(iconName: string): string | null {
  const slug = toIconifySlug(iconName);
  const direct = cat.icons[slug];
  if (direct) return direct.body;
  const alias = cat.aliases?.[slug];
  if (alias) {
    const parent = cat.icons[alias.parent];
    if (parent) return parent.body;
  }
  return null;
}

function buildDataUrl(iconName: string, mode: IconMode): string | null {
  const key = `${mode}:${iconName}`;
  const cached = dataUrlCache.get(key);
  if (cached !== undefined) return cached || null;
  const body = catBody(iconName);
  if (!body) {
    dataUrlCache.set(key, "");
    return null;
  }
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${CAT_W} ${CAT_H}">${forMode(body, mode)}</svg>`;
  const url = `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
  dataUrlCache.set(key, url);
  return url;
}

function extOf(name: string): string {
  const lower = name.toLowerCase();
  const dot = lower.indexOf(".");
  if (dot === -1 || dot === lower.length - 1) return "";
  return lower.slice(dot + 1);
}

export function fileIconUrl(name: string, mode: IconMode): string {
  const lower = name.toLowerCase();

  const byName = catFileNames[lower];
  if (byName) {
    const url = buildDataUrl(byName, mode);
    if (url) return url;
  }

  let ext = extOf(lower);
  while (ext) {
    const iconName = catFileExtensions[ext];
    if (iconName) {
      const url = buildDataUrl(iconName, mode);
      if (url) return url;
    }
    const langId = EXT_TO_LANGUAGE_ID[ext];
    if (langId) {
      const iconByLang = catLanguageIds[langId];
      if (iconByLang) {
        const url = buildDataUrl(iconByLang, mode);
        if (url) return url;
      }
    }
    const nextDot = ext.indexOf(".");
    if (nextDot === -1) break;
    ext = ext.slice(nextDot + 1);
  }

  return buildDataUrl(DEFAULT_FILE, mode) ?? "";
}

export function folderIconUrl(
  name: string,
  expanded: boolean,
  mode: IconMode,
): string {
  const lower = name.toLowerCase();

  const mapped = catFolderNames[lower];
  if (mapped) {
    const slug = toIconifySlug(mapped);
    const target = expanded ? `${slug}-open` : slug;
    const url = buildDataUrl(target, mode);
    if (url) return url;
  }

  return (
    buildDataUrl(expanded ? DEFAULT_FOLDER_OPEN : DEFAULT_FOLDER, mode) ?? ""
  );
}
