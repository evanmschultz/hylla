// Hand-written on purpose (DL-403 item 2): these are the people and projects
// Hylla is built from, named by us. The generated lists in licences.json cover
// every package; this is the thank-you that a package list cannot say.
//
// Every theme credit was checked against the theme's own source, named in
// `source` (DL-409 item 5): the holder and licence from its licence file, and
// the colours by matching the theme's values against the upstream palette.

export type Credit = {
  name: string;
  by: string;
  what?: string;
  /** SPDX id. */
  license: string;
  url: string;
  /** The holder's copyright line, as their licence file writes it. */
  copyright?: string;
  /**
   * Where no licence file gives a copyright line: why, in this project's own
   * facts, and who we credit instead. A generic line would be false for some
   * project, so each one is written from its `source`.
   */
  noHolder?: string;
  /** Where this credit was checked. */
  source: string;
};

/** Shown over a standard text, so it must name its holder or say why not. */
type ThemeCredit = Credit &
  (
    | { copyright: string; noHolder?: undefined }
    | { noHolder: string; copyright?: undefined }
  );

export const TERAX: Credit = {
  name: "Terax",
  by: "Crynta",
  what: "Hylla's desktop app began as a fork of Terax.",
  license: "Apache-2.0",
  url: "https://github.com/crynta/terax-ai",
  copyright: "Copyright 2026 Crynta",
  source: "https://github.com/crynta/terax-ai/blob/v0.8.5/LICENSE",
};

const KANAGAWA = {
  by: "Tommaso Laurenzi",
  license: "MIT",
  url: "https://github.com/rebelot/kanagawa.nvim",
  copyright: "Copyright (c) 2021 Tommaso Laurenzi",
  source: "https://github.com/rebelot/kanagawa.nvim/blob/master/LICENSE",
};

/** Keyed by built-in theme id, so a theme added without a credit fails a test. */
export const THEME_CREDITS: Record<string, ThemeCredit> = {
  catppuccin: {
    name: "Catppuccin",
    by: "Catppuccin",
    license: "MIT",
    url: "https://github.com/catppuccin/catppuccin",
    copyright: "Copyright (c) 2021 Catppuccin",
    source: "https://github.com/catppuccin/catppuccin/blob/main/LICENSE",
  },
  kanagawa: { name: "Kanagawa", ...KANAGAWA },
  "kanagawa-dragon": { name: "Kanagawa Dragon", ...KANAGAWA },
  "tokyo-night": {
    name: "Tokyo Night",
    by: "Enkia",
    license: "MIT",
    url: "https://github.com/tokyo-night/tokyo-night-vscode-theme",
    copyright: "Copyright (c) 2018-present Enkia",
    source:
      "https://github.com/tokyo-night/tokyo-night-vscode-theme/blob/master/LICENSE.txt",
  },
  "rose-pine": {
    name: "Rosé Pine",
    by: "Rosé Pine",
    license: "MIT",
    url: "https://github.com/rose-pine/rose-pine-theme",
    copyright: "Copyright (c) 2023 Rosé Pine",
    source: "https://github.com/rose-pine/rose-pine-theme/blob/main/LICENSE",
  },
  everforest: {
    name: "Everforest",
    by: "sainnhe",
    license: "MIT",
    url: "https://github.com/sainnhe/everforest",
    copyright: "Copyright (c) 2019 sainnhe",
    source: "https://github.com/sainnhe/everforest/blob/master/LICENSE",
  },
  nord: {
    name: "Nord",
    by: "Sven Greb",
    license: "MIT",
    url: "https://github.com/nordtheme/nord",
    copyright:
      "Copyright (c) 2016-present Sven Greb <development@svengreb.de> (https://www.svengreb.de)",
    source: "https://github.com/nordtheme/nord/blob/develop/license",
  },
  // The README's "MIT/X11" is read as MIT: X11's one extra clause is about
  // the X Consortium's name, and Gruvbox names no one in its place. The line
  // quotes the README, so the reader can judge that reading too.
  gruvbox: {
    name: "Gruvbox",
    by: "morhetz",
    license: "MIT",
    url: "https://github.com/morhetz/gruvbox",
    noHolder:
      'Gruvbox has no licence file. Its README says "MIT/X11". Its colour file names morhetz as the author.',
    source: "https://github.com/morhetz/gruvbox/blob/master/README.md",
  },
  dracula: {
    name: "Dracula",
    by: "Dracula Theme",
    license: "MIT",
    url: "https://github.com/dracula/dracula-theme",
    copyright: "Copyright (c) 2023 Dracula Theme",
    source: "https://github.com/dracula/dracula-theme/blob/main/LICENSE",
  },
  solarized: {
    name: "Solarized",
    by: "Ethan Schoonover",
    license: "MIT",
    url: "https://github.com/altercation/solarized",
    copyright: "Copyright (c) 2011 Ethan Schoonover",
    source: "https://github.com/altercation/solarized/blob/master/LICENSE",
  },
  // Terax shipped it; 50 of its 54 colours are tweakcn's Caffeine preset.
  caffeine: {
    name: "Caffeine",
    by: "Sahaj Jain",
    what: "From the Caffeine preset in tweakcn.",
    license: "Apache-2.0",
    url: "https://github.com/jnsahaj/tweakcn",
    noHolder:
      "tweakcn's licence file names no copyright holder. The project is on Sahaj Jain's GitHub account (jnsahaj).",
    source:
      "https://github.com/jnsahaj/tweakcn/blob/main/utils/theme-presets.ts",
  },
};

/**
 * Built-in themes that came with the Terax fork and that we could not trace
 * any further: no source names them, and none is a copy of a published theme
 * we checked.
 */
export const CAME_WITH_TERAX = [
  "terax-default",
  "claude",
  "tide",
  "sage",
] as const;

export const OWN_PROJECTS: Credit[] = [
  {
    name: "bage",
    by: "Hylla",
    what: "Reads and edits files by their structure.",
    license: "MIT",
    url: "https://github.com/hylla-io/bage",
    source: "https://github.com/hylla-io/bage/blob/main/LICENSE",
  },
  {
    name: "lagom",
    by: "Hylla",
    what: "Gives each agent only the tools it needs.",
    license: "MIT",
    url: "https://github.com/hylla-io/lagom",
    source: "https://github.com/hylla-io/lagom/blob/main/LICENSE",
  },
];
