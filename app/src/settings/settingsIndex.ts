import type { SettingsTab } from "@/modules/settings/openSettingsWindow";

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
  // General
  {
    tab: "general",
    title: "General",
    description: "Mode, fonts, terminal, and startup.",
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
    title: "Font size",
    description:
      "Global: every surface follows it unless you give that surface its own size below. Headings and small text keep their share of it.",
    keywords: ["text size", "bigger", "smaller", "px", "global"],
  },
  {
    tab: "general",
    title: "Sizes by surface",
    description: "Each follows the global size unless you pick its own here.",
    keywords: [
      "sidebar",
      "file tree",
      "board",
      "graph",
      "settings",
      "terminal",
      "editor",
      "own size",
      "override",
    ],
  },
  {
    tab: "general",
    title: "Largest text size",
    description:
      "Text follows iOS Text Size up to this. Above XXXL, some screens do not fit yet.",
    keywords: ["dynamic type", "accessibility", "ios"],
    only: "phone",
  },
  {
    tab: "general",
    title: "Interface font",
    description: "Menus, board, graph, settings and dialogs. Blank uses Inter.",
    keywords: ["typeface", "face", "ui font"],
  },
  {
    tab: "general",
    title: "Code font",
    description:
      "Terminal, editor and code. Blank uses an installed Nerd Font, else JetBrains Mono.",
    keywords: ["monospace", "typeface", "nerd font", "face"],
  },
  {
    tab: "general",
    title: "Font weight",
    description:
      "How thick letters are, everywhere: interface, editor and terminal.",
    keywords: ["bold", "thin", "light", "thickness", "code"],
  },
  {
    tab: "general",
    title: "Bold weight",
    description:
      "How thick bold text is. Bold is never bigger. Auto is the weight above, plus 300.",
    keywords: ["bold", "prompt", "starship", "thickness", "code"],
  },
  {
    tab: "general",
    title: "Show hidden files",
    description:
      "Include dot-prefixed files and folders (.env, .gitignore, .config) in the file explorer and search.",
    keywords: ["dotfiles", "explorer"],
  },
  {
    tab: "general",
    title: "Git decorations",
    description:
      "Tint changed files and dim gitignored entries in the file explorer.",
    keywords: ["explorer", "colours", "colors"],
  },
  {
    tab: "general",
    title: "Search matching",
    description:
      "Fuzzy finds the letters in order, with gaps. Side by side finds them together.",
    keywords: ["file search", "fuzzy", "consecutive", "explorer", "find"],
  },
  {
    tab: "general",
    title: "Use WebGL renderer",
    description:
      "Hardware-accelerated rendering. Turn off if text shows corruption or blank tiles.",
    keywords: ["terminal", "gpu", "graphics"],
  },
  {
    tab: "general",
    title: "Cursor blinking",
    description:
      "Blink the terminal cursor. Off by default for lower idle CPU, matching VS Code and the macOS terminal.",
    keywords: ["terminal", "caret"],
  },
  {
    tab: "general",
    title: "Integrated terminal shell",
    description: "Shell for new terminal tabs. Existing tabs keep their shell.",
    keywords: ["zsh", "bash", "fish", "terminal"],
  },
  {
    tab: "general",
    title: "Workspace environment",
    description:
      "Where new spaces run: Windows or a WSL distro. Existing spaces keep theirs; switch any from the status bar.",
    keywords: ["wsl", "windows"],
  },
  {
    tab: "general",
    title: "Own font for the terminal",
    description:
      "On: the terminal uses its own size, font, weights and spacing. Off: it uses Font size, Code font and the code weights.",
    keywords: ["terminal font", "override"],
  },
  {
    tab: "general",
    title: "Terminal font size",
    description: "Terminal text only.",
    keywords: ["text size"],
    under: "Own font for the terminal",
  },
  {
    tab: "general",
    title: "Terminal font",
    description:
      'A font name, such as "CaskaydiaCove Nerd Font Mono". Blank uses the Code font.',
    keywords: ["typeface", "nerd font"],
    under: "Own font for the terminal",
  },
  {
    tab: "general",
    title: "Terminal font weight",
    description: "How thick terminal letters are.",
    keywords: ["bold", "thin", "light"],
    under: "Own font for the terminal",
  },
  {
    tab: "general",
    title: "Terminal bold weight",
    description:
      "How thick bold terminal text is, like a prompt's bold parts. Auto is the weight above, plus 300.",
    keywords: ["bold", "prompt", "starship"],
    under: "Own font for the terminal",
  },
  {
    tab: "general",
    title: "Terminal letter spacing",
    description:
      "Extra space between terminal letters, in px. Below 0 tightens Nerd Fonts.",
    keywords: ["tracking", "kerning"],
    under: "Own font for the terminal",
  },
  {
    tab: "general",
    title: "Scrollback",
    description:
      "Lines of history kept per terminal. Higher uses more RAM (~3 KB / line).",
    keywords: ["history", "lines", "terminal"],
  },
  {
    tab: "general",
    title: "Autocorrect in Compose",
    description:
      "Fixes spelling and capitals as you write. Turn off to write commands exactly as typed.",
    keywords: ["spelling", "keyboard"],
    only: "phone",
  },
  {
    tab: "general",
    title: "Kept for reload",
    description:
      "Output each terminal keeps, so a reload brings its screen back. New terminals only.",
    keywords: ["replay", "ring", "buffer", "terminal"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Largest attachment",
    description:
      "The biggest file a board card can attach or show. Hylla checks a file's size before reading it.",
    keywords: ["file size", "board", "card"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "A terminal needs you",
    description: "An agent waits for your answer or approval.",
    keywords: ["notices", "notifications", "alert"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "A long command ends",
    description: "A command ran at least the time below.",
    keywords: ["notices", "notifications"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "A board question or comment",
    description: "A question waits for you, or someone comments on a card.",
    keywords: ["notices", "notifications"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Long means at least",
    description: "How long a command runs before it earns a notice.",
    keywords: ["notices", "duration"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Your device gets notices when you are away",
    description:
      "Away means the screen is locked, or no typing or mouse for this long. A device connected to Hylla always gets them.",
    keywords: ["notices", "idle", "away", "phone", "ipad"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Look for new questions every",
    description: "How often this computer checks the board.",
    keywords: ["poll", "board", "notices"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Coding agent notifications",
    description:
      "Alert when Claude Code or Codex running in a terminal needs your input or finishes. Off turns all of them off. Notices chooses where the ones that need you go.",
    keywords: ["claude", "codex", "alerts"],
  },
  {
    tab: "general",
    title: "Launch at login",
    description: "Open Hylla automatically when you sign in.",
    keywords: ["startup", "autostart"],
    only: "desktop",
  },
  {
    tab: "general",
    title: "Restore window position & size",
    description:
      "Reopen the main window where you left it. Applies on next launch.",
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
    description: "Editing behavior, saving, and language servers.",
  },
  {
    tab: "editor",
    title: "Own font size for the editor",
    description: "On: the editor uses its own size. Off: it uses Font size.",
    keywords: ["editor font", "text size", "override"],
  },
  {
    tab: "editor",
    title: "Editor font size",
    description: "Code editor text only.",
    keywords: ["text size"],
    under: "Own font size for the editor",
  },
  {
    tab: "editor",
    title: "Vim mode",
    description: "Enable Vim keybindings in the code editor.",
    keywords: ["keybindings", "modal"],
  },
  {
    tab: "editor",
    title: "Word wrap",
    description: "Wrap long lines instead of scrolling horizontally.",
    keywords: ["lines"],
  },
  {
    tab: "editor",
    title: "Auto save",
    description: "Save files by themselves, after a delay or on leaving.",
    keywords: ["save"],
  },
  {
    tab: "editor",
    title: "Wait time",
    description: "How long to wait after you stop typing.",
    keywords: ["delay", "auto save"],
    under: "Auto save",
  },
  {
    tab: "editor",
    title: "Format on save",
    description:
      "Format the file when it saves. Not when saving after a delay.",
    keywords: ["prettier", "biome", "rustfmt", "formatter"],
  },
  {
    tab: "editor",
    title: "Formatter",
    description:
      "Language server formats the buffer before writing; external tools run on the saved file from your PATH.",
    keywords: ["prettier", "biome", "ruff", "rustfmt", "gofmt"],
    under: "Format on save",
  },
  {
    tab: "editor",
    title: "Custom command",
    description:
      "Runs on the saved file; {file} is replaced with the quoted path (appended when omitted).",
    keywords: ["formatter"],
    under: "Format on save",
  },
  {
    tab: "editor",
    title: "Language overrides",
    description:
      "Use a different formatter for specific languages (e.g. Ruff for Python).",
    keywords: ["formatter"],
    under: "Format on save",
  },
  {
    tab: "editor",
    title: "Language servers",
    description: "Turn language servers on or off, or add your own.",
    keywords: ["lsp", "rust-analyzer", "typescript"],
  },
  // Other tabs
  {
    tab: "themes",
    title: "Themes",
    description: "Theme, background image, and customization.",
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
    description:
      "Syntax colors for the code editor. Auto follows the app theme.",
    keywords: ["syntax", "highlighting", "colours", "colors"],
  },
  {
    tab: "themes",
    title: "Background",
    description: "An image behind the app, with its opacity and blur.",
    keywords: ["wallpaper", "image", "blur", "opacity"],
  },
  {
    tab: "shortcuts",
    title: "Shortcuts",
    description: "View and customize keyboard shortcuts.",
    keywords: ["keys", "keyboard", "hotkeys", "bindings"],
  },
  {
    tab: "terminals",
    title: "Terminal sessions",
    description:
      "Every terminal this computer runs. They keep running when Hylla quits.",
    keywords: ["terminal", "shell", "session", "close", "kill", "rename"],
  },
  {
    tab: "models",
    title: "Models",
    description:
      "Connect the providers you use. Keys live in your OS keychain and are used only by Hylla.",
    keywords: ["api key", "provider", "embeddings", "openrouter"],
  },
  {
    tab: "agents",
    title: "Agents",
    description:
      "Personas and snippets the AI uses. Switch agents from the input bar.",
    keywords: ["personas", "snippets"],
  },
  {
    tab: "harness",
    title: "Harnesses",
    description:
      "Launch profiles for the agent harnesses Hylla spawns (SPEC §14.1). Secrets are env-var NAMES only — key values stay in your environment.",
    keywords: ["claude code", "profiles", "harness"],
  },
  {
    tab: "prompts",
    title: "Prompt templates",
    description:
      "One template per profile × node type × action. Nothing falls back — a key you have not registered fails loud.",
    keywords: ["prompts", "templates"],
  },
  {
    tab: "pairing",
    title: "Pairing",
    description: "Use this computer's terminals from your iPhone or iPad.",
    keywords: ["phone", "iphone", "ipad", "device", "pair", "qr"],
  },
  {
    tab: "trust",
    title: "Trusted folders",
    description: "Agents can edit files only in folders you trust.",
    keywords: ["trust", "security", "folders"],
  },
  {
    tab: "trust",
    title: "Files you were asked about",
    description: "Hylla asks before it opens a file linked to a card.",
    keywords: ["trust", "attachments"],
  },
  {
    tab: "about",
    title: "About & licences",
    description: "Version, credits and the open-source software Hylla uses.",
    keywords: ["version", "licenses", "credits"],
  },
];

/** Plain-language tab names, for a result's "in General" line. */
export const TAB_LABELS: Record<SettingsTab, string> = {
  general: "General",
  editor: "Editor",
  themes: "Themes",
  shortcuts: "Shortcuts",
  terminals: "Terminal sessions",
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
