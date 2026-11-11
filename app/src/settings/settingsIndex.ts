import type { SettingsTab } from "@/modules/settings/openSettingsWindow";
import { SETTING_LABELS } from "./labels";

/**
 * Every setting the Settings search can find, with the words it is found by.
 * Titles and descriptions are the ones the rows show; `settingsIndex.test.ts`
 * holds them to the source, both ways, so a renamed row cannot drop out.
 */
export type SettingEntry = {
  tab: SettingsTab;
  /** The row's title, as `data-setting-title` carries it on screen. */
  title: string;
  description?: string;
  /** Other words a person might search with. */
  keywords?: string[];
  /** A row shown only while this other row's switch is on. */
  under?: string;
  /** A row only one build shows. */
  only?: "phone" | "desktop";
};

export const SETTINGS_INDEX: readonly SettingEntry[] = [
  {
    tab: "general",
    title: "Clock",
    description: "Card and comment times, in your zone.",
    keywords: ["time", "timestamps", "24-hour", "12-hour"],
  },
  {
    tab: "board",
    title: "Board delivery",
    description: "Cards excluded from agent delivery.",
    keywords: ["archived", "acknowledgement", "skip", "states", "columns"],
  },
  // General
  {
    tab: "general",
    title: "General",
    description: "Look, fonts and startup.",
  },
  {
    tab: "general",
    title: "Appearance",
    description: "System, light or dark mode.",
    keywords: ["dark mode", "light mode", "system", "colour", "color"],
  },
  {
    tab: "general",
    title: "Zoom",
    description: "Size of all text and controls.",
    keywords: ["scale", "bigger", "smaller", "magnify"],
  },
  {
    tab: "general",
    title: "Fonts",
    keywords: ["font", "global", "default", "same size", "info"],
  },
  {
    tab: "general",
    title: "Font size",
    keywords: ["text size", "bigger", "smaller", "px", "global"],
  },
  {
    tab: "general",
    title: "Largest text size",
    description: "Follows iOS Text Size up to this.",
    keywords: ["dynamic type", "accessibility", "ios"],
    only: "phone",
  },
  {
    tab: "general",
    title: "Interface font",
    description: "Blank uses the system font.",
    keywords: ["typeface", "face", "ui font"],
  },
  {
    tab: "general",
    title: "Code font",
    description: "Blank finds a Nerd Font.",
    keywords: ["monospace", "typeface", "nerd font", "face", "jetbrains mono"],
  },
  {
    tab: "general",
    title: "Font weight",
    keywords: ["thin", "light", "thickness", "code"],
  },
  {
    tab: "general",
    title: "Bold step",
    description: "Bold is the weight plus this.",
    keywords: ["bold weight", "prompt", "starship", "thickness"],
  },
  {
    tab: "general",
    title: "Read bubbles across devices",
    description: "Opening an item clears it everywhere.",
    keywords: ["notices", "unread", "seen", "sync", "phone", "ipad"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "A terminal needs you",
    description: "An agent waits for your answer.",
    keywords: ["notices", "notifications", "alert"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "A long command ends",
    description: "It ran at least the time below.",
    keywords: ["notices", "notifications"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "A board question or comment",
    description: "A question or a card comment.",
    keywords: ["notices", "notifications"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Long means at least",
    description: "Before a command earns a notice.",
    keywords: ["notices", "duration"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Your device gets notices when you are away",
    description: "Screen locked or idle this long.",
    keywords: ["notices", "idle", "away", "phone", "ipad"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Look for new questions every",
    description: "How often the board is checked.",
    keywords: ["poll", "board", "notices"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Coding agent notifications",
    description: "When a terminal agent needs you or ends.",
    keywords: ["claude", "codex", "alerts"],
  },
  {
    tab: "general",
    title: "Launch at login",
    description: "Open Hylla when you sign in.",
    keywords: ["startup", "autostart"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Restore window position & size",
    description: "From the next launch.",
    keywords: ["startup", "window"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Get updates",
    description: "How new versions arrive.",
    keywords: ["update", "version"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Channel",
    description: "Which builds you get.",
    keywords: ["update", "beta", "stable"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Restart to update",
    description: "When the new version takes over.",
    keywords: ["update", "restart"],
    only: "desktop",
  },
  // Editor
  {
    tab: "editor",
    title: "Editor",
    description: "Editing, saving and language servers.",
  },
  {
    tab: "editor",
    title: "Own font size for the editor",
    keywords: ["editor font", "text size", "override", "own size"],
  },
  {
    tab: "editor",
    title: "Editor font size",
    keywords: ["text size"],
    under: "Own font size for the editor",
  },
  {
    tab: "editor",
    title: "Vim mode",
    description: "Vim keys in the editor.",
    keywords: ["keybindings", "modal"],
  },
  {
    tab: "editor",
    title: "Word wrap",
    description: "Wrap long lines, no sideways scroll.",
    keywords: ["lines"],
  },
  {
    tab: "editor",
    title: "Auto save",
    description: "After a delay or on leaving.",
    keywords: ["save"],
  },
  {
    tab: "editor",
    title: "Wait time",
    description: "After you stop typing.",
    keywords: ["delay", "auto save"],
    under: "Auto save",
  },
  {
    tab: "editor",
    title: "Format on save",
    description: "Not for saves after a delay.",
    keywords: ["prettier", "biome", "rustfmt", "formatter"],
  },
  {
    tab: "editor",
    title: "Formatter",
    description: "Tools run from your PATH.",
    keywords: ["prettier", "biome", "ruff", "rustfmt", "gofmt", "lsp"],
    under: "Format on save",
  },
  {
    tab: "editor",
    title: "Custom command",
    description: "{file} is the saved file's path.",
    keywords: ["formatter"],
    under: "Format on save",
  },
  {
    tab: "editor",
    title: "Language overrides",
    description: "A formatter per language.",
    keywords: ["formatter", "ruff", "python"],
    under: "Format on save",
  },
  {
    tab: "editor",
    title: "Language servers",
    description: "Turn servers on or off, or add one.",
    keywords: ["lsp", "rust-analyzer", "typescript"],
  },
  // Terminal
  {
    tab: "terminals",
    title: "Terminal",
    description: "Font, shell and sessions.",
  },
  {
    tab: "terminals",
    title: "Own font for the terminal",
    keywords: ["terminal font", "override", "own size", "text size"],
  },
  {
    tab: "terminals",
    title: "Terminal font size",
    keywords: ["text size"],
    under: "Own font for the terminal",
  },
  {
    tab: "terminals",
    title: "Terminal font",
    description: "Blank uses the Code font.",
    keywords: ["typeface", "nerd font"],
    under: "Own font for the terminal",
  },
  {
    tab: "terminals",
    title: "Terminal font weight",
    keywords: ["thin", "light", "thickness"],
    under: "Own font for the terminal",
  },
  {
    tab: "terminals",
    title: "Terminal letter spacing",
    description: "Extra px between letters.",
    keywords: ["tracking", "kerning", "nerd font"],
    under: "Own font for the terminal",
  },
  {
    tab: "terminals",
    title: "Use WebGL renderer",
    description: "Turn off if text looks broken.",
    keywords: ["terminal", "gpu", "graphics", "corruption"],
  },
  {
    tab: "terminals",
    title: "Cursor blinking",
    description: "Off saves CPU.",
    keywords: ["terminal", "caret"],
  },
  {
    tab: "terminals",
    title: "Integrated terminal shell",
    description: "For new terminal tabs.",
    keywords: ["zsh", "bash", "fish", "terminal"],
  },
  {
    tab: "terminals",
    title: "Workspace environment",
    description: "Where new spaces run.",
    keywords: ["wsl", "windows"],
  },
  {
    tab: "terminals",
    title: "Scrollback",
    description: "Lines kept per terminal.",
    keywords: ["history", "lines", "terminal"],
  },
  {
    tab: "terminals",
    title: "Autocorrect in Compose",
    description: "Off writes commands as typed.",
    keywords: ["spelling", "keyboard"],
    only: "phone",
  },
  {
    tab: "terminals",
    title: "Kept for reload",
    description: "Output a reload brings back.",
    keywords: ["replay", "ring", "buffer", "terminal"],
    only: "desktop",
  },
  {
    tab: "terminals",
    title: "Terminal sessions",
    description: "They keep running when Hylla quits.",
    keywords: ["terminal", "shell", "session", "close", "kill", "rename"],
  },
  // Sidebar
  {
    tab: "sidebar",
    title: "Sidebar",
    description: "Files and other panels.",
  },
  {
    tab: "sidebar",
    title: "Sidebar text size",
    keywords: ["file tree", "files", "explorer", "font size", "own size"],
  },
  {
    tab: "sidebar",
    title: "Show hidden files",
    description: "Dotfiles in the tree and search.",
    keywords: ["dotfiles", "explorer"],
  },
  {
    tab: "sidebar",
    title: "Git decorations",
    description: "Tint changes, dim ignored files.",
    keywords: ["explorer", "colours", "colors"],
  },
  {
    tab: "sidebar",
    title: "Search matching",
    description: "Fuzzy lets letters have gaps.",
    keywords: ["file search", "fuzzy", "consecutive", "explorer", "find"],
  },
  // Board
  {
    tab: "board",
    title: "Board",
    description: "Cards, files and search.",
  },
  {
    tab: "board",
    title: "Board text size",
    keywords: ["cards", "font size", "own size"],
  },
  {
    tab: "board",
    title: SETTING_LABELS.attachmentLimit,
    description: "Biggest file a card can attach.",
    keywords: ["file size", "card"],
    only: "desktop",
  },
  // Other tabs
  {
    tab: "themes",
    title: "Themes",
    description: "Colours and background.",
  },
  {
    tab: "themes",
    title: "Theme",
    description: "The app's colours.",
    keywords: ["colours", "colors", "palette", "catppuccin"],
  },
  {
    tab: "themes",
    title: "Editor theme",
    description: "Auto follows the app theme.",
    keywords: ["syntax", "highlighting", "colours", "colors"],
  },
  {
    tab: "themes",
    title: "Background",
    description: "An image behind the app.",
    keywords: ["wallpaper", "image", "blur", "opacity"],
  },
  {
    tab: "shortcuts",
    title: "Shortcuts",
    description: "Keyboard shortcuts.",
    keywords: ["keys", "keyboard", "hotkeys", "bindings"],
  },
  {
    tab: "models",
    title: "Models",
    description: "Models for embeddings and algorithms.",
    keywords: ["api key", "provider", "embeddings", "openrouter", "keychain"],
  },
  {
    tab: "models",
    title: "Concept link thresholds",
    description: "Per-model scores for linking concepts",
    keywords: ["threshold", "analogy", "judge", "embed", "budget", "concepts"],
  },
  {
    tab: "agents",
    title: "Agents",
    description: "Personas and snippets for the AI.",
    keywords: ["personas", "snippets"],
  },
  {
    tab: "harness",
    title: "Harnesses",
    description: "Agent launch profiles, key names only.",
    keywords: ["claude code", "profiles", "harness", "env"],
  },
  {
    tab: "prompts",
    title: "Prompt templates",
    description: "One per profile, node type and action.",
    keywords: ["prompts", "templates"],
  },
  {
    tab: "pairing",
    title: "Pairing",
    description: "Terminals on your iPhone or iPad.",
    keywords: ["phone", "iphone", "ipad", "device", "pair", "qr"],
  },
  {
    tab: "trust",
    title: "Trusted folders",
    description: "Agents edit only in these folders.",
    keywords: ["trust", "security", "folders"],
  },
  {
    tab: "trust",
    title: "Files you were asked about",
    description: "Asked before a card's file opens.",
    keywords: ["trust", "attachments"],
  },
  {
    tab: "about",
    title: "About & licences",
    description: "Version, credits and licences.",
    keywords: ["version", "licenses", "credits"],
  },
];

/** Plain-language tab names, for a result's "in General" line. */
export const TAB_LABELS: Record<SettingsTab, string> = {
  general: "General",
  editor: "Editor",
  terminals: "Terminal",
  sidebar: "Sidebar",
  board: "Board",
  themes: "Themes",
  shortcuts: "Shortcuts",
  models: "Models",
  agents: "Agents",
  harness: "Harnesses",
  prompts: "Prompts",
  pairing: "Pairing",
  trust: "Trusted folders",
  about: "About & licences",
};

/**
 * The settings a query finds on this build, best first: a title that starts
 * with it, then one that holds it, then a match in the words around it.
 * Every word of the query must match; nothing found is an empty list.
 */
export function searchSettings(
  query: string,
  tabs: readonly SettingsTab[],
  phone: boolean,
): SettingEntry[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return [];
  const q = words.join(" ");
  const scored: { entry: SettingEntry; score: number; at: number }[] = [];
  SETTINGS_INDEX.forEach((entry, at) => {
    if (!tabs.includes(entry.tab)) return;
    if (entry.only === "phone" && !phone) return;
    if (entry.only === "desktop" && phone) return;
    const title = entry.title.toLowerCase();
    const hay = [
      title,
      entry.description ?? "",
      ...(entry.keywords ?? []),
      TAB_LABELS[entry.tab],
    ]
      .join(" ")
      .toLowerCase();
    if (!words.every((w) => hay.includes(w))) return;
    const score = title.startsWith(q) ? 0 : title.includes(q) ? 1 : 2;
    scored.push({ entry, score, at });
  });
  scored.sort((a, b) => a.score - b.score || a.at - b.at);
  return scored.map((s) => s.entry);
}
