import { appStore } from "@/lib/appStore";
import {
  type AutocompleteProviderId,
  type CustomEndpoint,
  DEFAULT_AUTOCOMPLETE_MODEL,
  DEFAULT_MODEL_ID,
  DEFAULT_STT_PROVIDER,
  isKnownModelId,
  LMSTUDIO_DEFAULT_BASE_URL,
  MLX_DEFAULT_BASE_URL,
  type ModelId,
  migrateLegacyCompatEndpoint,
  OLLAMA_DEFAULT_BASE_URL,
  OPENAI_COMPATIBLE_DEFAULT_BASE_URL,
  type SttProvider,
  WHISPERCPP_DEFAULT_BASE_URL,
} from "@/modules/ai/config";
import {
  isSearchMatch,
  SEARCH_MATCH_DEFAULT,
  type SearchMatch,
} from "@/modules/explorer/lib/searchMatch";
import {
  AUTO_SAVE_MODE_DEFAULT,
  type AutoSaveMode,
  isAutoSaveMode,
  resolveAutoSaveMode,
} from "@/modules/settings/autoSaveMode";
import {
  BOLD_STEP_DEFAULT,
  clampFontSize,
  coerceBoldStep,
  coerceSurfaceFontSizes,
  FONT_SETTINGS_VERSION,
  FONT_SIZE_DEFAULT,
  FONT_WEIGHT_DEFAULT,
  migrateBoldStep,
  migrateFontPrefs,
  type PlainSurface,
  type SurfaceFontSizes,
  terminalFont,
} from "@/modules/settings/fontSettings";
import {
  checkPhoneTextSizeMax,
  type IosTextSize,
  PHONE_TEXT_SIZE_MAX_DEFAULT,
  PHONE_TEXT_SIZE_MAX_KEY,
  readPhoneTextSizeMax,
} from "@/modules/settings/phoneTextSizeMax";
import {
  checkReplayRing,
  REPLAY_RING_DEFAULT,
  REPLAY_RING_KEY,
  readReplayRing,
} from "@/modules/settings/replayRing";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  checkUpdateValue,
  readUpdatePrefs,
  UPDATE_DEFAULTS,
  UPDATE_KEYS,
  type UpdateFaults,
  type UpdatePrefs,
} from "@/modules/settings/updates";
import type { KeyBinding, ShortcutId } from "@/modules/shortcuts/shortcuts";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";

export type ThemePref = "system" | "light" | "dark";

export const DEFAULT_THEME_ID = "catppuccin";

export type BackgroundKind = "none" | "image";

export const EDITOR_THEMES = [
  "kanagawa",
  "kanagawa-lotus",
  "kanagawa-dragon",
  "tokyo-night",
  "catppuccin-mocha",
  "catppuccin-latte",
  "rose-pine",
  "rose-pine-dawn",
  "everforest",
  "everforest-light",
  "dracula",
  "solarized-dark",
  "solarized-light",
  "nord",
  "gruvbox-dark",
  "atomone",
  "aura",
  "copilot",
  "github-dark",
  "github-light",
  "xcode-dark",
  "xcode-light",
] as const;

export type EditorThemeId = (typeof EDITOR_THEMES)[number];

/** "auto" follows the active app theme's editorTheme pairing (resolved live). */
export const EDITOR_THEME_AUTO = "auto" as const;
export type EditorThemePref = typeof EDITOR_THEME_AUTO | EditorThemeId;

export function isEditorThemeId(v: unknown): v is EditorThemeId {
  return (
    typeof v === "string" && (EDITOR_THEMES as readonly string[]).includes(v)
  );
}

export const EDITOR_THEME_MODE: Record<EditorThemeId, "light" | "dark"> = {
  kanagawa: "dark",
  "kanagawa-lotus": "light",
  "kanagawa-dragon": "dark",
  "tokyo-night": "dark",
  "catppuccin-mocha": "dark",
  "catppuccin-latte": "light",
  "rose-pine": "dark",
  "rose-pine-dawn": "light",
  everforest: "dark",
  "everforest-light": "light",
  dracula: "dark",
  "solarized-dark": "dark",
  "solarized-light": "light",
  nord: "dark",
  "gruvbox-dark": "dark",
  atomone: "dark",
  aura: "dark",
  copilot: "dark",
  "github-dark": "dark",
  "github-light": "light",
  "xcode-dark": "dark",
  "xcode-light": "light",
};

export const EDITOR_THEME_LABELS: Record<EditorThemeId, string> = {
  kanagawa: "Kanagawa Wave",
  "kanagawa-lotus": "Kanagawa Lotus",
  "kanagawa-dragon": "Kanagawa Dragon",
  "tokyo-night": "Tokyo Night",
  "catppuccin-mocha": "Catppuccin Mocha",
  "catppuccin-latte": "Catppuccin Latte",
  "rose-pine": "Rosé Pine",
  "rose-pine-dawn": "Rosé Pine Dawn",
  everforest: "Everforest Dark",
  "everforest-light": "Everforest Light",
  dracula: "Dracula",
  "solarized-dark": "Solarized Dark",
  "solarized-light": "Solarized Light",
  nord: "Nord",
  "gruvbox-dark": "Gruvbox Dark",
  atomone: "Atom One",
  aura: "Aura",
  copilot: "Copilot",
  "github-dark": "GitHub Dark",
  "github-light": "GitHub Light",
  "xcode-dark": "Xcode Dark",
  "xcode-light": "Xcode Light",
};

export type Preferences = {
  theme: ThemePref;
  themeId: string;
  backgroundKind: BackgroundKind;
  backgroundImageId: string | null;
  backgroundOpacity: number;
  backgroundBlur: number;
  defaultModelId: ModelId;
  editorTheme: EditorThemePref;
  /** The General size: every font in the app follows it. */
  fontSize: number;
  /** The General interface face; blank is the bundled one. */
  uiFontFamily: string;
  /** The General code face for terminal, editor and code; blank auto-detects. */
  codeFontFamily: string;
  /** The General code weight: the editor always, the terminal while it follows General. */
  codeFontWeight: string;
  /** Bold is the weight it sits on plus this, everywhere (`BOLD_STEPS`). */
  boldStep: number;
  /**
   * The font upgrade turned the terminal's own font on to keep its look, and
   * Settings has not yet said so. Settings says it once, then clears it.
   */
  terminalFontNotice: boolean;
  /** While off, the editor ignores `editorFontSize`. */
  editorFontOverride: boolean;
  editorFontSize: number;
  /** While off, the terminal ignores its own four font settings. */
  terminalFontOverride: boolean;
  /**
   * The file sidebar's and the board's own sizes; a surface absent here
   * follows `fontSize`. The terminal and editor keep their own switches.
   */
  surfaceFontSizes: SurfaceFontSizes;
  customInstructions: string;
  autostart: boolean;
  restoreWindowState: boolean;
  clockFormat: "24" | "12";
  autocompleteEnabled: boolean;
  autocompleteTrigger: AutocompleteTrigger;
  autocompleteProvider: AutocompleteProviderId;
  autocompleteModelId: string;
  lmstudioBaseURL: string;
  lmstudioModelId: string;
  mlxBaseURL: string;
  mlxModelId: string;
  ollamaBaseURL: string;
  ollamaModelId: string;
  openaiCompatibleBaseURL: string;
  openaiCompatibleModelId: string;
  openaiCompatibleContextLimit: number;
  customEndpoints: CustomEndpoint[];
  openrouterModelId: string;
  sttProvider: SttProvider;
  groqSttModel: string;
  whispercppBaseURL: string;
  favoriteModelIds: string[];
  recentModelIds: string[];
  vimMode: boolean;
  editorWordWrap: boolean;
  showHidden: boolean;
  explorerGitDecorations: boolean;
  /** Letters in order with gaps, or side by side, in the file search. */
  explorerSearchMatch: SearchMatch;
  terminalWebglEnabled: boolean;
  terminalCursorBlink: boolean;
  terminalFontFamily: string;
  terminalFontWeight: string;
  terminalShell: string;
  terminalLetterSpacing: number;
  terminalFontSize: number;
  /**
   * The phone's own terminal size. It rides the same store as every other
   * pref, so both builds load it; what no desktop path does is RENDER from it
   * — `terminalBaseFontSize` is its only reader and it branches on the build.
   */
  phoneTerminalFontSize: number;
  /** The largest iOS Text Size the phone's text follows; the phone's own. */
  phoneTextSizeMax: IosTextSize;
  /** A stored largest size no step of iOS has; never written, only shown. */
  phoneTextSizeMaxFault: string | null;
  terminalScrollback: number;
  /**
   * Compose is where a person writes prose, so the phone keyboard fixes
   * spelling and capitals there unless they write commands in it instead.
   * The live terminal's own input stays raw either way.
   */
  terminalComposeAutocorrect: boolean;
  /** Bytes each terminal keeps for a reload to bring back. */
  terminalReplayRingBytes: number;
  /** A stored ring size no terminal can open with; never written, only shown. */
  terminalReplayRingFault: string | null;
  lastWslDistro: string | null;
  zoomLevel: number;
  agentNotifications: boolean;
  defaultWorkspaceEnv: string;
  shortcuts: Record<ShortcutId, KeyBinding[]>;
  editorAutoSaveMode: AutoSaveMode;
  editorAutoSaveDelay: number;
  editorFormatOnSave: boolean;
  editorFormatter: EditorFormatter;
  /** languageResolver id -> formatter, overriding the global default. */
  editorFormatterByLang: Record<string, EditorFormatter>;
  /** Shell template for the "custom" formatter; {file} is the quoted path. */
  editorCustomFormatCommand: string;
  lspActivation: Record<string, LspActivation>;
  lspCustomServers: LspCustomServer[];
} & UpdatePrefs & {
    /** Stored update values no code knows; never written, only shown. */
    updateFaults: UpdateFaults;
  };

export type EditorFormatter =
  | "lsp"
  | "biome"
  | "prettier"
  | "ruff"
  | "rustfmt"
  | "gofmt"
  | "clang-format"
  | "shfmt"
  | "zigfmt"
  | "custom";

export type LspActivation = "enabled" | "dismissed";

export type LspCustomServer = {
  id: string;
  name: string;
  command: string;
  args: string[];
  /** languageResolver id -> LSP languageId */
  languages: Record<string, string>;
  rootMarkers: string[];
};

const KEY_THEME = "theme";
const KEY_THEME_ID = "themeId";
const KEY_BG_KIND = "backgroundKind";
const KEY_BG_IMAGE_ID = "backgroundImageId";
const KEY_BG_OPACITY = "backgroundOpacity";
const KEY_BG_BLUR = "backgroundBlur";
const KEY_DEFAULT_MODEL = "defaultModelId";
const KEY_EDITOR_THEME = "editorTheme";
const KEY_EDITOR_FONT_SIZE = "editorFontSize";
const KEY_FONT_SIZE = "fontSize";
const KEY_UI_FONT_FAMILY = "uiFontFamily";
const KEY_CODE_FONT_FAMILY = "codeFontFamily";
const KEY_CODE_FONT_WEIGHT = "codeFontWeight";
const KEY_BOLD_STEP = "boldStep";
const KEY_TERMINAL_FONT_NOTICE = "terminalFontNotice";
const KEY_EDITOR_FONT_OVERRIDE = "editorFontOverride";
const KEY_TERMINAL_FONT_OVERRIDE = "terminalFontOverride";
const KEY_SURFACE_FONT_SIZES = "surfaceFontSizes";
const KEY_FONT_SETTINGS_VERSION = "fontSettingsVersion";
const KEY_CUSTOM_INSTRUCTIONS = "customInstructions";
const KEY_AUTOSTART = "autostart";
const KEY_RESTORE_WINDOW = "restoreWindowState";
const KEY_CLOCK_FORMAT = "clockFormat";
export type AutocompleteTrigger = "auto" | "manual";

const KEY_AUTOCOMPLETE_ENABLED = "autocompleteEnabled";
const KEY_AUTOCOMPLETE_TRIGGER = "autocompleteTrigger";
const KEY_AUTOCOMPLETE_PROVIDER = "autocompleteProvider";
const KEY_AUTOCOMPLETE_MODEL = "autocompleteModelId";
const KEY_LMSTUDIO_BASE_URL = "lmstudioBaseURL";
const KEY_LMSTUDIO_MODEL_ID = "lmstudioModelId";
const KEY_MLX_BASE_URL = "mlxBaseURL";
const KEY_MLX_MODEL_ID = "mlxModelId";
const KEY_OLLAMA_BASE_URL = "ollamaBaseURL";
const KEY_OLLAMA_MODEL_ID = "ollamaModelId";
const KEY_OPENAI_COMPAT_BASE_URL = "openaiCompatibleBaseURL";
const KEY_OPENAI_COMPAT_MODEL_ID = "openaiCompatibleModelId";
const KEY_OPENAI_COMPAT_CONTEXT_LIMIT = "openaiCompatibleContextLimit";
const KEY_CUSTOM_ENDPOINTS = "customEndpoints";
const KEY_OPENROUTER_MODEL_ID = "openrouterModelId";
const KEY_STT_PROVIDER = "sttProvider";
const KEY_GROQ_STT_MODEL = "groqSttModel";
const KEY_WHISPERCPP_BASE_URL = "whispercppBaseURL";
const KEY_FAVORITE_MODELS = "favoriteModelIds";
const KEY_RECENT_MODELS = "recentModelIds";
const KEY_VIM_MODE = "vimMode";
const KEY_EDITOR_WORD_WRAP = "editorWordWrap";
const KEY_SHOW_HIDDEN = "showHidden";
const LEGACY_KEY_SHOW_HIDDEN_DIRS = "showHiddenDirectories";
const KEY_EXPLORER_GIT_DECORATIONS = "explorerGitDecorations";
const KEY_EXPLORER_SEARCH_MATCH = "explorerSearchMatch";
const KEY_TERMINAL_WEBGL_ENABLED = "terminalWebglEnabled";
const KEY_TERMINAL_CURSOR_BLINK = "terminalCursorBlink";
const KEY_TERMINAL_FONT_FAMILY = "terminalFontFamily";
const KEY_TERMINAL_FONT_WEIGHT = "terminalFontWeight";
const KEY_TERMINAL_SHELL = "terminalShell";
const KEY_TERMINAL_LETTER_SPACING = "terminalLetterSpacing";
const KEY_TERMINAL_FONT_SIZE = "terminalFontSize";
const KEY_PHONE_TERMINAL_FONT_SIZE = "phoneTerminalFontSize";
const KEY_TERMINAL_SCROLLBACK = "terminalScrollback";
const KEY_TERMINAL_COMPOSE_AUTOCORRECT = "terminalComposeAutocorrect";
const KEY_LAST_WSL_DISTRO = "lastWslDistro";
const KEY_ZOOM_LEVEL = "zoomLevel";
const KEY_AGENT_NOTIFICATIONS = "agentNotifications";
const KEY_DEFAULT_WORKSPACE_ENV = "defaultWorkspaceEnv";
const KEY_SHORTCUTS = "shortcuts";
/**
 * Kept as a boolean mirror of the mode for older builds, which know only
 * this key. Never holds a mode string: an old build would read it as `true`.
 */
const LEGACY_KEY_EDITOR_AUTO_SAVE = "editorAutoSave";
const KEY_EDITOR_AUTO_SAVE_MODE = "editorAutoSaveMode";
const KEY_EDITOR_AUTO_SAVE_DELAY = "editorAutoSaveDelay";
const KEY_EDITOR_FORMAT_ON_SAVE = "editorFormatOnSave";
const KEY_EDITOR_FORMATTER = "editorFormatter";
const KEY_EDITOR_FORMATTER_BY_LANG = "editorFormatterByLang";
const KEY_EDITOR_CUSTOM_FORMAT_COMMAND = "editorCustomFormatCommand";
const KEY_LSP_ACTIVATION = "lspActivation";
const KEY_LSP_CUSTOM_SERVERS = "lspCustomServers";

/** The General size, so switching the override on changes nothing until the size moves. */
export const TERMINAL_FONT_SIZE_DEFAULT = FONT_SIZE_DEFAULT;
/**
 * Not smaller than the desktop's: the line being typed must read at a glance
 * on a phone. Fewer columns is the price, and the reader can go down.
 */
export const PHONE_TERMINAL_FONT_SIZE_DEFAULT = FONT_SIZE_DEFAULT;
export const TERMINAL_FONT_SIZE_MIN = 8;
export const TERMINAL_FONT_SIZE_MAX = 32;

export const TERMINAL_FONT_SIZES = [
  10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24,
] as const;

/** The General size, so switching the override on changes nothing until the size moves. */
export const EDITOR_FONT_SIZE_DEFAULT = FONT_SIZE_DEFAULT;
export const EDITOR_FONT_SIZE_MIN = 8;
export const EDITOR_FONT_SIZE_MAX = 32;
export const EDITOR_FONT_SIZES = [
  10, 11, 12, 13, 14, 15, 16, 18, 20, 22, 24,
] as const;

export const TERMINAL_SCROLLBACK_DEFAULT = 2000;
export const TERMINAL_SCROLLBACK_MIN = 200;
export const TERMINAL_SCROLLBACK_MAX = 50_000;
export const TERMINAL_SCROLLBACK_PRESETS = [
  500, 1000, 2000, 5000, 10_000, 25_000,
] as const;

export const DEFAULT_PREFERENCES: Preferences = {
  theme: "system",
  themeId: DEFAULT_THEME_ID,
  backgroundKind: "none",
  backgroundImageId: null,
  backgroundOpacity: 0.5,
  backgroundBlur: 0,
  defaultModelId: DEFAULT_MODEL_ID,
  editorTheme: EDITOR_THEME_AUTO,
  fontSize: FONT_SIZE_DEFAULT,
  uiFontFamily: "",
  codeFontFamily: "",
  codeFontWeight: FONT_WEIGHT_DEFAULT,
  boldStep: BOLD_STEP_DEFAULT,
  terminalFontNotice: false,
  editorFontOverride: false,
  editorFontSize: EDITOR_FONT_SIZE_DEFAULT,
  terminalFontOverride: false,
  surfaceFontSizes: {},
  customInstructions: "",
  autostart: false,
  restoreWindowState: true,
  clockFormat: "24",
  autocompleteEnabled: false,
  autocompleteTrigger: "auto",
  autocompleteProvider: "cerebras",
  autocompleteModelId: DEFAULT_AUTOCOMPLETE_MODEL.cerebras ?? "",
  lmstudioBaseURL: LMSTUDIO_DEFAULT_BASE_URL,
  lmstudioModelId: "",
  mlxBaseURL: MLX_DEFAULT_BASE_URL,
  mlxModelId: "",
  ollamaBaseURL: OLLAMA_DEFAULT_BASE_URL,
  ollamaModelId: "",
  openaiCompatibleBaseURL: OPENAI_COMPATIBLE_DEFAULT_BASE_URL,
  openaiCompatibleModelId: "",
  openaiCompatibleContextLimit: 128_000,
  customEndpoints: [],
  openrouterModelId: "",
  sttProvider: DEFAULT_STT_PROVIDER,
  groqSttModel: "whisper-large-v3-turbo",
  whispercppBaseURL: WHISPERCPP_DEFAULT_BASE_URL,
  favoriteModelIds: [],
  recentModelIds: [],
  vimMode: false,
  editorWordWrap: false,
  showHidden: false,
  explorerGitDecorations: true,
  explorerSearchMatch: SEARCH_MATCH_DEFAULT,
  terminalWebglEnabled: true,
  terminalCursorBlink: false,
  terminalFontFamily: "",
  terminalFontWeight: FONT_WEIGHT_DEFAULT,
  terminalShell: "",
  terminalLetterSpacing: 0,
  terminalFontSize: TERMINAL_FONT_SIZE_DEFAULT,
  phoneTerminalFontSize: PHONE_TERMINAL_FONT_SIZE_DEFAULT,
  phoneTextSizeMax: PHONE_TEXT_SIZE_MAX_DEFAULT,
  phoneTextSizeMaxFault: null,
  terminalScrollback: TERMINAL_SCROLLBACK_DEFAULT,
  terminalComposeAutocorrect: true,
  terminalReplayRingBytes: REPLAY_RING_DEFAULT,
  terminalReplayRingFault: null,
  lastWslDistro: null,
  zoomLevel: 1.0,
  agentNotifications: true,
  defaultWorkspaceEnv: "local",
  shortcuts: {} as Record<ShortcutId, KeyBinding[]>,
  editorAutoSaveMode: AUTO_SAVE_MODE_DEFAULT,
  editorAutoSaveDelay: 1000,
  editorFormatOnSave: false,
  editorFormatter: "lsp",
  editorFormatterByLang: {},
  editorCustomFormatCommand: "",
  lspActivation: {},
  lspCustomServers: [],
  ...UPDATE_DEFAULTS,
  updateFaults: {},
};

const store = appStore("settings");

// The settings page lives in a separate webview. Every setter emits a Tauri
// event, which reaches every window's listener, the writer's own included.
const PREFS_CHANGED_EVENT = "hylla://prefs-changed";

async function writePref<T>(key: string, value: T): Promise<void> {
  await store.set(key, value);
  await store.save();
  await emit(PREFS_CHANGED_EVENT, { key, value });
}

const reportFault = (fault: string) => console.error(`[hylla] ${fault}`);

export async function loadPreferences(): Promise<Preferences> {
  // Single IPC roundtrip — fetching keys individually fans out to one
  // `plugin:store|get` per setting and is the dominant boot cost.
  const entries = await store.entries();
  const map = new Map<string, unknown>(entries);
  await migrateFonts(map);
  return readPreferences(map, reportFault);
}

/**
 * Every setting as a window holds it, from the saved rows in `map`: a row
 * missing, or holding nothing, reads as the shipped value, and a value out of
 * its declared range is brought into it. A change heard from another window
 * is read here too (`onPreferencesChange`), so no window ever holds a value a
 * load would not give it.
 */
function readPreferences(
  map: ReadonlyMap<string, unknown>,
  report: (fault: string) => void,
): Preferences {
  const get = <T>(k: string): T | undefined => map.get(k) as T | undefined;
  const updates = readUpdatePrefs((k) => map.get(k));
  for (const fault of Object.values(updates.faults)) report(fault);
  const ring = readReplayRing(map.get(REPLAY_RING_KEY));
  if (ring.fault) report(ring.fault);
  const textMax = readPhoneTextSizeMax(map.get(PHONE_TEXT_SIZE_MAX_KEY));
  if (textMax.fault) report(textMax.fault);
  return {
    ...updates.prefs,
    updateFaults: updates.faults,
    terminalReplayRingBytes: ring.bytes,
    terminalReplayRingFault: ring.fault,
    phoneTextSizeMax: textMax.size,
    phoneTextSizeMaxFault: textMax.fault,
    theme: get<ThemePref>(KEY_THEME) ?? DEFAULT_PREFERENCES.theme,
    themeId: get<string>(KEY_THEME_ID) ?? DEFAULT_PREFERENCES.themeId,
    backgroundKind:
      get<BackgroundKind>(KEY_BG_KIND) ?? DEFAULT_PREFERENCES.backgroundKind,
    backgroundImageId:
      get<string | null>(KEY_BG_IMAGE_ID) ??
      DEFAULT_PREFERENCES.backgroundImageId,
    backgroundOpacity: clampBgOpacity(
      get<number>(KEY_BG_OPACITY) ?? DEFAULT_PREFERENCES.backgroundOpacity,
    ),
    backgroundBlur: clampBlur(
      get<number>(KEY_BG_BLUR) ?? DEFAULT_PREFERENCES.backgroundBlur,
    ),
    defaultModelId: ((): ModelId => {
      const stored = get<string>(KEY_DEFAULT_MODEL);
      return stored && isKnownModelId(stored)
        ? stored
        : DEFAULT_PREFERENCES.defaultModelId;
    })(),
    editorTheme: ((): EditorThemePref => {
      const stored = get<string>(KEY_EDITOR_THEME);
      if (stored === EDITOR_THEME_AUTO || isEditorThemeId(stored))
        return stored;
      return DEFAULT_PREFERENCES.editorTheme;
    })(),
    fontSize: clampFontSize(
      get<number>(KEY_FONT_SIZE) ?? DEFAULT_PREFERENCES.fontSize,
    ),
    uiFontFamily:
      get<string>(KEY_UI_FONT_FAMILY) ?? DEFAULT_PREFERENCES.uiFontFamily,
    codeFontFamily:
      get<string>(KEY_CODE_FONT_FAMILY) ?? DEFAULT_PREFERENCES.codeFontFamily,
    codeFontWeight: coerceFontWeight(
      get<string>(KEY_CODE_FONT_WEIGHT) ?? DEFAULT_PREFERENCES.codeFontWeight,
    ),
    boldStep: coerceBoldStep(map.get(KEY_BOLD_STEP)),
    terminalFontNotice:
      get<boolean>(KEY_TERMINAL_FONT_NOTICE) ??
      DEFAULT_PREFERENCES.terminalFontNotice,
    editorFontOverride:
      get<boolean>(KEY_EDITOR_FONT_OVERRIDE) ??
      DEFAULT_PREFERENCES.editorFontOverride,
    editorFontSize: clampEditorFontSize(
      get<number>(KEY_EDITOR_FONT_SIZE) ?? DEFAULT_PREFERENCES.editorFontSize,
    ),
    terminalFontOverride:
      get<boolean>(KEY_TERMINAL_FONT_OVERRIDE) ??
      DEFAULT_PREFERENCES.terminalFontOverride,
    surfaceFontSizes: coerceSurfaceFontSizes(get(KEY_SURFACE_FONT_SIZES)),
    customInstructions:
      get<string>(KEY_CUSTOM_INSTRUCTIONS) ??
      DEFAULT_PREFERENCES.customInstructions,
    autostart: get<boolean>(KEY_AUTOSTART) ?? DEFAULT_PREFERENCES.autostart,
    clockFormat: get(KEY_CLOCK_FORMAT) === "12" ? "12" : "24",
    restoreWindowState:
      get<boolean>(KEY_RESTORE_WINDOW) ??
      DEFAULT_PREFERENCES.restoreWindowState,
    autocompleteEnabled:
      get<boolean>(KEY_AUTOCOMPLETE_ENABLED) ??
      DEFAULT_PREFERENCES.autocompleteEnabled,
    autocompleteTrigger:
      get<AutocompleteTrigger>(KEY_AUTOCOMPLETE_TRIGGER) ??
      DEFAULT_PREFERENCES.autocompleteTrigger,
    autocompleteProvider:
      get<AutocompleteProviderId>(KEY_AUTOCOMPLETE_PROVIDER) ??
      DEFAULT_PREFERENCES.autocompleteProvider,
    autocompleteModelId:
      get<string>(KEY_AUTOCOMPLETE_MODEL) ??
      DEFAULT_PREFERENCES.autocompleteModelId,
    lmstudioBaseURL:
      get<string>(KEY_LMSTUDIO_BASE_URL) ?? DEFAULT_PREFERENCES.lmstudioBaseURL,
    lmstudioModelId:
      get<string>(KEY_LMSTUDIO_MODEL_ID) ?? DEFAULT_PREFERENCES.lmstudioModelId,
    mlxBaseURL: get<string>(KEY_MLX_BASE_URL) ?? DEFAULT_PREFERENCES.mlxBaseURL,
    mlxModelId: get<string>(KEY_MLX_MODEL_ID) ?? DEFAULT_PREFERENCES.mlxModelId,
    ollamaBaseURL:
      get<string>(KEY_OLLAMA_BASE_URL) ?? DEFAULT_PREFERENCES.ollamaBaseURL,
    ollamaModelId:
      get<string>(KEY_OLLAMA_MODEL_ID) ?? DEFAULT_PREFERENCES.ollamaModelId,
    openaiCompatibleBaseURL:
      get<string>(KEY_OPENAI_COMPAT_BASE_URL) ??
      DEFAULT_PREFERENCES.openaiCompatibleBaseURL,
    openaiCompatibleModelId:
      get<string>(KEY_OPENAI_COMPAT_MODEL_ID) ??
      DEFAULT_PREFERENCES.openaiCompatibleModelId,
    openaiCompatibleContextLimit:
      get<number>(KEY_OPENAI_COMPAT_CONTEXT_LIMIT) ??
      DEFAULT_PREFERENCES.openaiCompatibleContextLimit,
    customEndpoints: (() => {
      const stored = get<CustomEndpoint[]>(KEY_CUSTOM_ENDPOINTS);
      if (stored && stored.length > 0) return stored;
      return migrateLegacyCompatEndpoint(
        get<string>(KEY_OPENAI_COMPAT_BASE_URL) ?? "",
        get<string>(KEY_OPENAI_COMPAT_MODEL_ID) ?? "",
        get<number>(KEY_OPENAI_COMPAT_CONTEXT_LIMIT) ?? 128_000,
        crypto.randomUUID().slice(0, 8),
      );
    })(),
    openrouterModelId:
      get<string>(KEY_OPENROUTER_MODEL_ID) ??
      DEFAULT_PREFERENCES.openrouterModelId,
    sttProvider:
      get<SttProvider>(KEY_STT_PROVIDER) ?? DEFAULT_PREFERENCES.sttProvider,
    groqSttModel:
      get<string>(KEY_GROQ_STT_MODEL) ?? DEFAULT_PREFERENCES.groqSttModel,
    whispercppBaseURL:
      get<string>(KEY_WHISPERCPP_BASE_URL) ??
      DEFAULT_PREFERENCES.whispercppBaseURL,
    favoriteModelIds: (
      get<string[]>(KEY_FAVORITE_MODELS) ?? DEFAULT_PREFERENCES.favoriteModelIds
    ).filter(isKnownModelId),
    recentModelIds: (
      get<string[]>(KEY_RECENT_MODELS) ?? DEFAULT_PREFERENCES.recentModelIds
    ).filter(isKnownModelId),
    vimMode: get<boolean>(KEY_VIM_MODE) ?? DEFAULT_PREFERENCES.vimMode,
    editorWordWrap:
      get<boolean>(KEY_EDITOR_WORD_WRAP) ?? DEFAULT_PREFERENCES.editorWordWrap,
    showHidden:
      get<boolean>(KEY_SHOW_HIDDEN) ??
      get<boolean>(LEGACY_KEY_SHOW_HIDDEN_DIRS) ??
      DEFAULT_PREFERENCES.showHidden,
    explorerGitDecorations:
      get<boolean>(KEY_EXPLORER_GIT_DECORATIONS) ??
      DEFAULT_PREFERENCES.explorerGitDecorations,
    explorerSearchMatch: readSearchMatch(map.get(KEY_EXPLORER_SEARCH_MATCH)),
    terminalWebglEnabled:
      get<boolean>(KEY_TERMINAL_WEBGL_ENABLED) ??
      DEFAULT_PREFERENCES.terminalWebglEnabled,
    terminalCursorBlink:
      get<boolean>(KEY_TERMINAL_CURSOR_BLINK) ??
      DEFAULT_PREFERENCES.terminalCursorBlink,
    terminalFontFamily:
      get<string>(KEY_TERMINAL_FONT_FAMILY) ??
      DEFAULT_PREFERENCES.terminalFontFamily,
    terminalFontWeight: coerceFontWeight(
      get<string>(KEY_TERMINAL_FONT_WEIGHT) ??
        DEFAULT_PREFERENCES.terminalFontWeight,
    ),
    terminalShell:
      get<string>(KEY_TERMINAL_SHELL) ?? DEFAULT_PREFERENCES.terminalShell,
    terminalLetterSpacing:
      get<number>(KEY_TERMINAL_LETTER_SPACING) ??
      DEFAULT_PREFERENCES.terminalLetterSpacing,
    terminalFontSize:
      get<number>(KEY_TERMINAL_FONT_SIZE) ??
      DEFAULT_PREFERENCES.terminalFontSize,
    phoneTerminalFontSize:
      get<number>(KEY_PHONE_TERMINAL_FONT_SIZE) ??
      DEFAULT_PREFERENCES.phoneTerminalFontSize,
    terminalScrollback: clampScrollback(
      get<number>(KEY_TERMINAL_SCROLLBACK) ??
        DEFAULT_PREFERENCES.terminalScrollback,
    ),
    terminalComposeAutocorrect:
      get<boolean>(KEY_TERMINAL_COMPOSE_AUTOCORRECT) ??
      DEFAULT_PREFERENCES.terminalComposeAutocorrect,
    lastWslDistro:
      get<string | null>(KEY_LAST_WSL_DISTRO) ??
      DEFAULT_PREFERENCES.lastWslDistro,
    zoomLevel: clampZoomLevel(
      get<number>(KEY_ZOOM_LEVEL) ?? DEFAULT_PREFERENCES.zoomLevel,
    ),
    agentNotifications:
      get<boolean>(KEY_AGENT_NOTIFICATIONS) ??
      DEFAULT_PREFERENCES.agentNotifications,
    defaultWorkspaceEnv:
      get<string>(KEY_DEFAULT_WORKSPACE_ENV) ??
      DEFAULT_PREFERENCES.defaultWorkspaceEnv,
    shortcuts:
      get<Record<ShortcutId, KeyBinding[]>>(KEY_SHORTCUTS) ??
      DEFAULT_PREFERENCES.shortcuts,
    editorAutoSaveMode: resolveAutoSaveMode(
      get<unknown>(KEY_EDITOR_AUTO_SAVE_MODE),
      get<unknown>(LEGACY_KEY_EDITOR_AUTO_SAVE),
    ),
    editorAutoSaveDelay: clampAutoSaveDelay(
      get<number>(KEY_EDITOR_AUTO_SAVE_DELAY) ??
        DEFAULT_PREFERENCES.editorAutoSaveDelay,
    ),
    editorFormatOnSave:
      get<boolean>(KEY_EDITOR_FORMAT_ON_SAVE) ??
      DEFAULT_PREFERENCES.editorFormatOnSave,
    editorFormatter:
      get<EditorFormatter>(KEY_EDITOR_FORMATTER) ??
      DEFAULT_PREFERENCES.editorFormatter,
    editorFormatterByLang:
      get<Record<string, EditorFormatter>>(KEY_EDITOR_FORMATTER_BY_LANG) ??
      DEFAULT_PREFERENCES.editorFormatterByLang,
    editorCustomFormatCommand:
      get<string>(KEY_EDITOR_CUSTOM_FORMAT_COMMAND) ??
      DEFAULT_PREFERENCES.editorCustomFormatCommand,
    lspActivation:
      get<Record<string, LspActivation>>(KEY_LSP_ACTIVATION) ??
      DEFAULT_PREFERENCES.lspActivation,
    lspCustomServers:
      get<LspCustomServer[]>(KEY_LSP_CUSTOM_SERVERS) ??
      DEFAULT_PREFERENCES.lspCustomServers,
  };
}

/**
 * Turns on the override for any area whose saved font predates the General
 * one, and records that it ran. Written before the prefs are read back, so
 * the first frame after an upgrade already draws each area at its old size.
 * A failed write fails the load: half a migration would change a size the
 * user never touched.
 */
async function migrateFonts(map: Map<string, unknown>): Promise<void> {
  // Before the General one: it reads the switch as the person left it, and
  // the bold a terminal drew counts only while its own font was on.
  await migrateBold(map);
  const migration = migrateFontPrefs((k) => map.get(k), isPhoneBuild());
  if (migration === null) return;
  const writes: [string, unknown][] = [
    [KEY_TERMINAL_FONT_OVERRIDE, migration.terminalFontOverride],
    [KEY_EDITOR_FONT_OVERRIDE, migration.editorFontOverride],
    [KEY_FONT_SETTINGS_VERSION, FONT_SETTINGS_VERSION],
  ];
  // The terminal switch the upgrade itself turns on, which Settings says once.
  const turnedOn =
    migration.terminalFontOverride && !map.has(KEY_TERMINAL_FONT_OVERRIDE);
  if (turnedOn) writes.push([KEY_TERMINAL_FONT_NOTICE, true]);
  for (const [key, value] of writes) {
    // A switch the user already set is theirs, never the migration's.
    if (
      key !== KEY_FONT_SETTINGS_VERSION &&
      key !== KEY_TERMINAL_FONT_NOTICE &&
      map.has(key)
    )
      continue;
    await store.set(key, value);
    map.set(key, value);
  }
  await store.save();
}

/**
 * Saves the bold step the retired bold pickers' choice comes to, once. Their
 * keys stay as they were, so nothing a person chose is erased. A failed write
 * fails the load, as `migrateFonts` does.
 */
async function migrateBold(map: Map<string, unknown>): Promise<void> {
  const step = migrateBoldStep((k) => map.get(k));
  if (step === null) return;
  await store.set(KEY_BOLD_STEP, step);
  map.set(KEY_BOLD_STEP, step);
  await store.save();
}

/** Settings has said the upgrade turned the terminal's own font on. */
export async function clearTerminalFontNotice(): Promise<void> {
  await writePref(KEY_TERMINAL_FONT_NOTICE, false);
}

export async function setCodeFontWeight(value: string): Promise<void> {
  await writePref(KEY_CODE_FONT_WEIGHT, coerceFontWeight(value));
}

export async function setBoldStep(value: number): Promise<void> {
  await writePref(KEY_BOLD_STEP, coerceBoldStep(value));
}

export async function setFontSize(value: number): Promise<void> {
  await writePref(KEY_FONT_SIZE, clampFontSize(value));
}

export async function setUiFontFamily(value: string): Promise<void> {
  await writePref(KEY_UI_FONT_FAMILY, value.trim());
}

export async function setCodeFontFamily(value: string): Promise<void> {
  await writePref(KEY_CODE_FONT_FAMILY, value.trim());
}

export async function setEditorFontOverride(value: boolean): Promise<void> {
  await writePref(KEY_EDITOR_FONT_OVERRIDE, value);
}

export async function setTerminalFontOverride(value: boolean): Promise<void> {
  await writePref(KEY_TERMINAL_FONT_OVERRIDE, value);
}

/**
 * The file sidebar's or the board's own size, or `null` to have it follow the
 * General size again. The terminal and the editor have their own switches.
 */
export async function setSurfaceFontSize(
  surface: PlainSurface,
  size: number | null,
): Promise<void> {
  const next = coerceSurfaceFontSizes(await store.get(KEY_SURFACE_FONT_SIZES));
  if (size === null) delete next[surface];
  else next[surface] = clampFontSize(size);
  await writePref(KEY_SURFACE_FONT_SIZES, next);
}

export async function setLspActivation(
  id: string,
  value: LspActivation | null,
): Promise<void> {
  const current =
    ((await store.get(KEY_LSP_ACTIVATION)) as Record<string, LspActivation>) ??
    {};
  const next = { ...current };
  if (value === null) delete next[id];
  else next[id] = value;
  await writePref(KEY_LSP_ACTIVATION, next);
}

export async function setLspCustomServers(
  value: LspCustomServer[],
): Promise<void> {
  await writePref(KEY_LSP_CUSTOM_SERVERS, value);
}

export async function setTheme(value: ThemePref): Promise<void> {
  await writePref(KEY_THEME, value);
}

export async function setThemeId(value: string): Promise<void> {
  await writePref(KEY_THEME_ID, value);
}

/** Slider stores 0..1. Actual rendered opacity is halved in SurfaceLayer
 *  so the image never exceeds 50% — keeps UI/terminal readable at any setting. */
export const BG_OPACITY_RENDER_FACTOR = 0.5;

function clampBgOpacity(v: number): number {
  if (!Number.isFinite(v)) return 0.7;
  return Math.min(1, Math.max(0, v));
}

function clampBlur(v: number): number {
  if (!Number.isFinite(v)) return 16;
  return Math.min(64, Math.max(0, Math.round(v)));
}

export async function setBackgroundKind(value: BackgroundKind): Promise<void> {
  await writePref(KEY_BG_KIND, value);
}

export async function setBackgroundImageId(
  value: string | null,
): Promise<void> {
  await writePref(KEY_BG_IMAGE_ID, value);
}

export async function setBackgroundOpacity(value: number): Promise<void> {
  await writePref(KEY_BG_OPACITY, clampBgOpacity(value));
}

export async function setBackgroundBlur(value: number): Promise<void> {
  await writePref(KEY_BG_BLUR, clampBlur(value));
}

export async function setDefaultModel(value: ModelId): Promise<void> {
  await writePref(KEY_DEFAULT_MODEL, value);
}

export async function setEditorTheme(value: EditorThemePref): Promise<void> {
  await writePref(KEY_EDITOR_THEME, value);
}

export function clampEditorFontSize(value: number): number {
  if (!Number.isFinite(value)) return EDITOR_FONT_SIZE_DEFAULT;
  return Math.min(
    EDITOR_FONT_SIZE_MAX,
    Math.max(EDITOR_FONT_SIZE_MIN, Math.round(value)),
  );
}

export async function setEditorFontSize(value: number): Promise<void> {
  await writePref(KEY_EDITOR_FONT_SIZE, clampEditorFontSize(value));
}

export async function setCustomInstructions(value: string): Promise<void> {
  await writePref(KEY_CUSTOM_INSTRUCTIONS, value);
}

export async function setAutostart(value: boolean): Promise<void> {
  await writePref(KEY_AUTOSTART, value);
}

export async function setClockFormat(
  value: Preferences["clockFormat"],
): Promise<void> {
  await writePref(KEY_CLOCK_FORMAT, value);
}

export async function setRestoreWindowState(value: boolean): Promise<void> {
  await writePref(KEY_RESTORE_WINDOW, value);
}

export async function setAutocompleteTrigger(
  value: AutocompleteTrigger,
): Promise<void> {
  await writePref(KEY_AUTOCOMPLETE_TRIGGER, value);
}

export async function setAutocompleteEnabled(value: boolean): Promise<void> {
  await writePref(KEY_AUTOCOMPLETE_ENABLED, value);
}

export async function setAutocompleteProvider(
  value: AutocompleteProviderId,
): Promise<void> {
  await writePref(KEY_AUTOCOMPLETE_PROVIDER, value);
}

export async function setAutocompleteModelId(value: string): Promise<void> {
  await writePref(KEY_AUTOCOMPLETE_MODEL, value);
}

export async function setLmstudioBaseURL(value: string): Promise<void> {
  await writePref(KEY_LMSTUDIO_BASE_URL, value);
}

export async function setLmstudioModelId(value: string): Promise<void> {
  await writePref(KEY_LMSTUDIO_MODEL_ID, value);
}

export async function setMlxBaseURL(value: string): Promise<void> {
  await writePref(KEY_MLX_BASE_URL, value);
}

export async function setMlxModelId(value: string): Promise<void> {
  await writePref(KEY_MLX_MODEL_ID, value);
}

export async function setOllamaBaseURL(value: string): Promise<void> {
  await writePref(KEY_OLLAMA_BASE_URL, value);
}

export async function setOllamaModelId(value: string): Promise<void> {
  await writePref(KEY_OLLAMA_MODEL_ID, value);
}

export async function setOpenaiCompatibleBaseURL(value: string): Promise<void> {
  await writePref(KEY_OPENAI_COMPAT_BASE_URL, value);
}

export async function setOpenaiCompatibleModelId(value: string): Promise<void> {
  await writePref(KEY_OPENAI_COMPAT_MODEL_ID, value);
}

export async function setOpenaiCompatibleContextLimit(
  value: number,
): Promise<void> {
  const clamped = Number.isFinite(value)
    ? Math.max(1_000, Math.round(value))
    : DEFAULT_PREFERENCES.openaiCompatibleContextLimit;
  await writePref(KEY_OPENAI_COMPAT_CONTEXT_LIMIT, clamped);
}

export async function setCustomEndpoints(
  value: CustomEndpoint[],
): Promise<void> {
  await writePref(KEY_CUSTOM_ENDPOINTS, value);
}

export async function setOpenrouterModelId(value: string): Promise<void> {
  await writePref(KEY_OPENROUTER_MODEL_ID, value);
}

export async function setSttProvider(value: SttProvider): Promise<void> {
  await writePref(KEY_STT_PROVIDER, value);
}

export async function setGroqSttModel(value: string): Promise<void> {
  await writePref(KEY_GROQ_STT_MODEL, value.trim());
}

export async function setWhispercppBaseURL(value: string): Promise<void> {
  await writePref(KEY_WHISPERCPP_BASE_URL, value.trim());
}

export async function setFavoriteModelIds(value: string[]): Promise<void> {
  await writePref(KEY_FAVORITE_MODELS, value);
}

export async function setRecentModelIds(value: string[]): Promise<void> {
  await writePref(KEY_RECENT_MODELS, value);
}

export async function setVimMode(value: boolean): Promise<void> {
  await writePref(KEY_VIM_MODE, value);
}

export async function setEditorWordWrap(value: boolean): Promise<void> {
  await writePref(KEY_EDITOR_WORD_WRAP, value);
}

export async function setShowHidden(value: boolean): Promise<void> {
  await writePref(KEY_SHOW_HIDDEN, value);
}

export async function setExplorerGitDecorations(value: boolean): Promise<void> {
  await writePref(KEY_EXPLORER_GIT_DECORATIONS, value);
}

export async function setTerminalWebglEnabled(value: boolean): Promise<void> {
  await writePref(KEY_TERMINAL_WEBGL_ENABLED, value);
}

export async function setTerminalCursorBlink(value: boolean): Promise<void> {
  await writePref(KEY_TERMINAL_CURSOR_BLINK, value);
}

export async function setTerminalFontFamily(value: string): Promise<void> {
  await writePref(KEY_TERMINAL_FONT_FAMILY, value.trim());
}

/** One list feeds both the picker and the allowlist, so a weight offered is a
 * weight that survives reload. */
/** The weights offered for the General code font and the terminal's own. */
export const FONT_WEIGHTS = [
  { value: "100", label: "Thin" },
  { value: "200", label: "Extra-Light" },
  { value: "300", label: "Light" },
  { value: "normal", label: "Normal" },
  { value: "500", label: "Medium" },
  { value: "600", label: "Semi-Bold" },
  { value: "bold", label: "Bold" },
] as const;

const FONT_WEIGHT_VALUES = new Set<string>(FONT_WEIGHTS.map((w) => w.value));

export function coerceFontWeight(value: string): string {
  const v = value.trim();
  return FONT_WEIGHT_VALUES.has(v) ? v : FONT_WEIGHT_DEFAULT;
}

export async function setTerminalFontWeight(value: string): Promise<void> {
  await writePref(KEY_TERMINAL_FONT_WEIGHT, coerceFontWeight(value));
}

export async function setTerminalShell(value: string): Promise<void> {
  await writePref(KEY_TERMINAL_SHELL, value.trim());
}

export async function setTerminalLetterSpacing(value: number): Promise<void> {
  const clamped = Number.isFinite(value)
    ? Math.max(-10, Math.min(10, Math.round(value)))
    : 0;
  await writePref(KEY_TERMINAL_LETTER_SPACING, clamped);
}

export function clampTerminalFontSize(value: number, fallback: number): number {
  if (!Number.isFinite(value)) return fallback;
  return Math.min(
    TERMINAL_FONT_SIZE_MAX,
    Math.max(TERMINAL_FONT_SIZE_MIN, Math.round(value)),
  );
}

export async function setTerminalFontSize(value: number): Promise<void> {
  await writePref(
    KEY_TERMINAL_FONT_SIZE,
    clampTerminalFontSize(value, TERMINAL_FONT_SIZE_DEFAULT),
  );
}

export async function setPhoneTerminalFontSize(value: number): Promise<void> {
  await writePref(
    KEY_PHONE_TERMINAL_FONT_SIZE,
    clampTerminalFontSize(value, PHONE_TERMINAL_FONT_SIZE_DEFAULT),
  );
}

/** Refuses, and stores nothing, for a size no step of iOS has. */
export async function setPhoneTextSizeMax(value: IosTextSize): Promise<void> {
  await writePref(PHONE_TEXT_SIZE_MAX_KEY, checkPhoneTextSizeMax(value));
}

type TerminalFontPrefs = Parameters<typeof terminalFont>[0];

/**
 * Terminal size for THIS build: the General size, or the terminal's own while
 * its override is on. The phone keeps its own override size, so a size chosen
 * at arm's length on a 6-inch screen never reaches the desktop's setting.
 */
export function terminalBaseFontSize(prefs: TerminalFontPrefs): number {
  return terminalFont(prefs, isPhoneBuild()).size;
}

/** The terminal override's own size on this build, whether or not it is on. */
export function terminalOwnFontSize(prefs: {
  terminalFontSize: number;
  phoneTerminalFontSize: number;
}): number {
  return isPhoneBuild() ? prefs.phoneTerminalFontSize : prefs.terminalFontSize;
}

/** The terminal's face as typed (blank auto-detects), after the override rule. */
export function terminalFontFamilyOf(prefs: TerminalFontPrefs): string {
  return terminalFont(prefs, isPhoneBuild()).family;
}

export function terminalFontWeightOf(prefs: TerminalFontPrefs): string {
  return terminalFont(prefs, isPhoneBuild()).weight;
}

export function terminalFontBoldWeightOf(prefs: TerminalFontPrefs): string {
  return terminalFont(prefs, isPhoneBuild()).boldWeight;
}

export function terminalLetterSpacingOf(prefs: TerminalFontPrefs): number {
  return terminalFont(prefs, isPhoneBuild()).letterSpacing;
}

function clampScrollback(value: number): number {
  if (!Number.isFinite(value)) return TERMINAL_SCROLLBACK_DEFAULT;
  return Math.min(
    TERMINAL_SCROLLBACK_MAX,
    Math.max(TERMINAL_SCROLLBACK_MIN, Math.round(value)),
  );
}

export async function setTerminalScrollback(value: number): Promise<void> {
  await writePref(KEY_TERMINAL_SCROLLBACK, clampScrollback(value));
}

/**
 * The stored way, or fuzzy when none is stored. A value no build knows is
 * said aloud and searched fuzzy, never taken as a third way.
 */
function readSearchMatch(stored: unknown): SearchMatch {
  if (stored === undefined) return DEFAULT_PREFERENCES.explorerSearchMatch;
  if (isSearchMatch(stored)) return stored;
  console.error(
    `[hylla] ${KEY_EXPLORER_SEARCH_MATCH}: unknown value ${JSON.stringify(stored)}; searching ${DEFAULT_PREFERENCES.explorerSearchMatch}`,
  );
  return DEFAULT_PREFERENCES.explorerSearchMatch;
}

/** Refuses, and stores nothing, for a way the search does not know. */
export async function setExplorerSearchMatch(
  value: SearchMatch,
): Promise<void> {
  if (!isSearchMatch(value)) {
    throw new Error(`unknown search matching: ${String(value)}`);
  }
  await writePref(KEY_EXPLORER_SEARCH_MATCH, value);
}

export async function setTerminalComposeAutocorrect(
  value: boolean,
): Promise<void> {
  await writePref(KEY_TERMINAL_COMPOSE_AUTOCORRECT, value);
}

/** Refuses, and stores nothing, for a size no terminal can open with. */
export async function setTerminalReplayRingBytes(value: number): Promise<void> {
  await writePref(REPLAY_RING_KEY, checkReplayRing(value));
}

export async function setLastWslDistro(value: string | null): Promise<void> {
  await writePref(KEY_LAST_WSL_DISTRO, value);
}

export const ZOOM_MAX = 2.0;
export const ZOOM_MIN_DESKTOP = 0.5;
/** Phone targets are drawn at 44pt, so zooming out would shrink them under it. */
export const ZOOM_MIN_PHONE = 1.0;

/** The smallest zoom THIS build allows. */
export function zoomMin(): number {
  return isPhoneBuild() ? ZOOM_MIN_PHONE : ZOOM_MIN_DESKTOP;
}

/** Rounds to whole percents so repeated steps never drift off 10% marks. */
export function clampZoomLevel(value: number): number {
  if (!Number.isFinite(value)) return 1.0;
  const rounded = Math.round(value * 100) / 100;
  return Math.max(zoomMin(), Math.min(ZOOM_MAX, rounded));
}

export async function setZoomLevel(value: number): Promise<void> {
  await writePref(KEY_ZOOM_LEVEL, clampZoomLevel(value));
}

export const AUTO_SAVE_DELAY_MIN = 100;
export const AUTO_SAVE_DELAY_MAX = 60000;

export function clampAutoSaveDelay(v: number): number {
  if (!Number.isFinite(v)) return 1000;
  return Math.min(
    AUTO_SAVE_DELAY_MAX,
    Math.max(AUTO_SAVE_DELAY_MIN, Math.round(v)),
  );
}

export async function setEditorAutoSaveMode(
  value: AutoSaveMode,
): Promise<void> {
  if (!isAutoSaveMode(value)) {
    throw new Error(`unknown auto save mode: ${String(value)}`);
  }
  await writePref(KEY_EDITOR_AUTO_SAVE_MODE, value);
  await writePref(LEGACY_KEY_EDITOR_AUTO_SAVE, value === "afterDelay");
}

export async function setEditorAutoSaveDelay(value: number): Promise<void> {
  await writePref(KEY_EDITOR_AUTO_SAVE_DELAY, clampAutoSaveDelay(value));
}

export async function setEditorFormatOnSave(value: boolean): Promise<void> {
  await writePref(KEY_EDITOR_FORMAT_ON_SAVE, value);
}

export async function setEditorFormatter(
  value: EditorFormatter,
): Promise<void> {
  await writePref(KEY_EDITOR_FORMATTER, value);
}

export async function setEditorFormatterByLang(
  value: Record<string, EditorFormatter>,
): Promise<void> {
  await writePref(KEY_EDITOR_FORMATTER_BY_LANG, value);
}

export async function setEditorCustomFormatCommand(
  value: string,
): Promise<void> {
  await writePref(KEY_EDITOR_CUSTOM_FORMAT_COMMAND, value);
}

export async function setAgentNotifications(value: boolean): Promise<void> {
  await writePref(KEY_AGENT_NOTIFICATIONS, value);
}

export async function setDefaultWorkspaceEnv(value: string): Promise<void> {
  await writePref(KEY_DEFAULT_WORKSPACE_ENV, value);
}

export async function setShortcuts(
  value: Partial<Record<ShortcutId, KeyBinding[]>>,
): Promise<void> {
  await writePref(KEY_SHORTCUTS, value);
}

export async function resetShortcuts(): Promise<void> {
  await writePref(KEY_SHORTCUTS, DEFAULT_PREFERENCES.shortcuts);
}

/** Refuses, and stores nothing, for a value outside the declared list. */
export async function setUpdatePref<K extends keyof UpdatePrefs>(
  pref: K,
  value: UpdatePrefs[K],
): Promise<void> {
  await writePref(UPDATE_KEYS[pref], checkUpdateValue(pref, value));
}

export type PrefKey = keyof Preferences;

/**
 * Subscribe to changes from any window (settings → main). Each value is read
 * as a load reads its row (`readPreferences`): one that carries nothing, as a
 * deleted key's does, is the shipped value, and one out of range is brought
 * into it. A window that took it raw would throw on it and draw nothing.
 */
export async function onPreferencesChange(
  cb: (key: PrefKey, value: unknown) => void,
): Promise<UnlistenFn> {
  return listen<{ key: string; value: unknown }>(PREFS_CHANGED_EVENT, (e) => {
    // A name the object inherits, as `constructor`, is no setting's key.
    const mapped = PREF_KEYS[e.payload.key] as PrefKey | undefined;
    if (typeof mapped !== "string") return;
    const row = new Map<string, unknown>();
    if (e.payload.value !== null && e.payload.value !== undefined) {
      row.set(e.payload.key, e.payload.value);
    }
    cb(mapped, readPreferences(row, reportFault)[mapped]);
  });
}

/** Each saved key a window hears a change to, and the setting it holds. */
export const PREF_KEYS: Readonly<Record<string, PrefKey>> = {
  [KEY_THEME]: "theme",
  [KEY_THEME_ID]: "themeId",
  [KEY_BG_KIND]: "backgroundKind",
  [KEY_BG_IMAGE_ID]: "backgroundImageId",
  [KEY_BG_OPACITY]: "backgroundOpacity",
  [KEY_BG_BLUR]: "backgroundBlur",
  [KEY_DEFAULT_MODEL]: "defaultModelId",
  [KEY_EDITOR_THEME]: "editorTheme",
  [KEY_EDITOR_FONT_SIZE]: "editorFontSize",
  [KEY_FONT_SIZE]: "fontSize",
  [KEY_UI_FONT_FAMILY]: "uiFontFamily",
  [KEY_CODE_FONT_FAMILY]: "codeFontFamily",
  [KEY_CODE_FONT_WEIGHT]: "codeFontWeight",
  [KEY_BOLD_STEP]: "boldStep",
  [KEY_TERMINAL_FONT_NOTICE]: "terminalFontNotice",
  [KEY_EDITOR_FONT_OVERRIDE]: "editorFontOverride",
  [KEY_TERMINAL_FONT_OVERRIDE]: "terminalFontOverride",
  [KEY_SURFACE_FONT_SIZES]: "surfaceFontSizes",
  [KEY_CUSTOM_INSTRUCTIONS]: "customInstructions",
  [KEY_AUTOSTART]: "autostart",
  [KEY_RESTORE_WINDOW]: "restoreWindowState",
  [KEY_CLOCK_FORMAT]: "clockFormat",
  [KEY_AUTOCOMPLETE_ENABLED]: "autocompleteEnabled",
  [KEY_AUTOCOMPLETE_TRIGGER]: "autocompleteTrigger",
  [KEY_AUTOCOMPLETE_PROVIDER]: "autocompleteProvider",
  [KEY_AUTOCOMPLETE_MODEL]: "autocompleteModelId",
  [KEY_LMSTUDIO_BASE_URL]: "lmstudioBaseURL",
  [KEY_LMSTUDIO_MODEL_ID]: "lmstudioModelId",
  [KEY_MLX_BASE_URL]: "mlxBaseURL",
  [KEY_MLX_MODEL_ID]: "mlxModelId",
  [KEY_OLLAMA_BASE_URL]: "ollamaBaseURL",
  [KEY_OLLAMA_MODEL_ID]: "ollamaModelId",
  [KEY_OPENAI_COMPAT_BASE_URL]: "openaiCompatibleBaseURL",
  [KEY_OPENAI_COMPAT_MODEL_ID]: "openaiCompatibleModelId",
  [KEY_OPENAI_COMPAT_CONTEXT_LIMIT]: "openaiCompatibleContextLimit",
  [KEY_CUSTOM_ENDPOINTS]: "customEndpoints",
  [KEY_OPENROUTER_MODEL_ID]: "openrouterModelId",
  [KEY_STT_PROVIDER]: "sttProvider",
  [KEY_GROQ_STT_MODEL]: "groqSttModel",
  [KEY_WHISPERCPP_BASE_URL]: "whispercppBaseURL",
  [KEY_FAVORITE_MODELS]: "favoriteModelIds",
  [KEY_RECENT_MODELS]: "recentModelIds",
  [KEY_VIM_MODE]: "vimMode",
  [KEY_EDITOR_WORD_WRAP]: "editorWordWrap",
  [KEY_SHOW_HIDDEN]: "showHidden",
  [KEY_EXPLORER_GIT_DECORATIONS]: "explorerGitDecorations",
  [KEY_EXPLORER_SEARCH_MATCH]: "explorerSearchMatch",
  [KEY_TERMINAL_WEBGL_ENABLED]: "terminalWebglEnabled",
  [KEY_TERMINAL_CURSOR_BLINK]: "terminalCursorBlink",
  [KEY_TERMINAL_FONT_FAMILY]: "terminalFontFamily",
  [KEY_TERMINAL_FONT_WEIGHT]: "terminalFontWeight",
  [KEY_TERMINAL_SHELL]: "terminalShell",
  [KEY_TERMINAL_LETTER_SPACING]: "terminalLetterSpacing",
  [KEY_TERMINAL_FONT_SIZE]: "terminalFontSize",
  [KEY_PHONE_TERMINAL_FONT_SIZE]: "phoneTerminalFontSize",
  [PHONE_TEXT_SIZE_MAX_KEY]: "phoneTextSizeMax",
  [KEY_TERMINAL_SCROLLBACK]: "terminalScrollback",
  [KEY_TERMINAL_COMPOSE_AUTOCORRECT]: "terminalComposeAutocorrect",
  [REPLAY_RING_KEY]: "terminalReplayRingBytes",
  [KEY_LAST_WSL_DISTRO]: "lastWslDistro",
  [KEY_ZOOM_LEVEL]: "zoomLevel",
  [KEY_AGENT_NOTIFICATIONS]: "agentNotifications",
  [KEY_DEFAULT_WORKSPACE_ENV]: "defaultWorkspaceEnv",
  [KEY_SHORTCUTS]: "shortcuts",
  [KEY_EDITOR_AUTO_SAVE_MODE]: "editorAutoSaveMode",
  [KEY_EDITOR_AUTO_SAVE_DELAY]: "editorAutoSaveDelay",
  [KEY_EDITOR_FORMAT_ON_SAVE]: "editorFormatOnSave",
  [KEY_EDITOR_FORMATTER]: "editorFormatter",
  [KEY_EDITOR_FORMATTER_BY_LANG]: "editorFormatterByLang",
  [KEY_EDITOR_CUSTOM_FORMAT_COMMAND]: "editorCustomFormatCommand",
  [KEY_LSP_ACTIVATION]: "lspActivation",
  [KEY_LSP_CUSTOM_SERVERS]: "lspCustomServers",
  [UPDATE_KEYS.updateMode]: "updateMode",
  [UPDATE_KEYS.updateChannel]: "updateChannel",
  [UPDATE_KEYS.updateApply]: "updateApply",
};

// API key changes are stored in OS keychain (not the prefs store),
// so we broadcast via a Tauri event for cross-window listeners.
const KEYS_CHANGED_EVENT = "hylla://ai-keys-changed";

export async function emitKeysChanged(): Promise<void> {
  await emit(KEYS_CHANGED_EVENT);
}

export function onKeysChanged(cb: () => void): Promise<UnlistenFn> {
  return listen(KEYS_CHANGED_EVENT, () => cb());
}
