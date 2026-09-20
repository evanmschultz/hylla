import {
  DEFAULT_THEME_ID,
  loadPreferences,
  onPreferencesChange,
  setTheme as persistTheme,
  setThemeId as persistThemeId,
  type ThemePref,
} from "@/modules/settings/store";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { isTauriRuntime } from "@/lib/hylla";
import { applyTheme, clearTheme } from "./applyTheme";
import {
  type CustomThemeConflict,
  loadThemeAuthoritySnapshot,
  onCustomThemesChange,
  resolveAuthorizedTheme,
  selectAuthoritativeTheme,
  type ThemeAuthoritySnapshot,
} from "./customThemes";
import { SurfaceLayer } from "./SurfaceLayer";
import type { Theme } from "./types";

export type { Theme };
export type ThemeModePref = ThemePref;

type ThemeProviderProps = {
  children: React.ReactNode;
  defaultMode?: ThemePref;
};

type ThemeProviderState = {
  mode: ThemePref;
  resolvedMode: "dark" | "light";
  themeId: string;
  /** Theme currently applied to the document, including transient previews. */
  effectiveThemeId: string;
  customThemes: Theme[];
  /** Stored custom records hidden until the user explicitly repairs them. */
  customThemeConflicts: CustomThemeConflict[];
  /** Fail-loud authority/listener error retained until a newer snapshot lands. */
  themeAuthorityError: string | null;
  setMode: (mode: ThemePref) => void;
  /** Selects through authority and returns the id retained after race fencing. */
  setThemeId: (id: string) => Promise<string>;
  /** Reloads authority without mutating selection and returns the retained id. */
  refreshThemeAuthority: () => Promise<string>;
  /** Apply a theme transiently without persisting; null reverts to committed. */
  previewThemeId: (id: string | null) => void;
};

const ThemeProviderContext = createContext<ThemeProviderState | null>(null);

const FAST_PATH_KEY = "terax-ui-theme-shadow";
const FAST_PATH_THEME_ID = "terax-ui-theme-id-shadow";

/**
 * The mode this webview settled on last session. Read before React so a host
 * that paints early paints what the user will still be looking at.
 */
export function readFastMode(fallback: ThemePref): ThemePref {
  if (typeof window === "undefined") return fallback;
  const v = window.localStorage.getItem(FAST_PATH_KEY);
  return v === "dark" || v === "light" || v === "system" ? v : fallback;
}

function writeFastMode(t: ThemePref): void {
  try {
    window.localStorage.setItem(FAST_PATH_KEY, t);
  } catch {
    /* ignore */
  }
}

/** The theme the authority last selected; a phone's copy of the desktop's pick. */
export function readFastThemeId(): string {
  if (typeof window === "undefined") return DEFAULT_THEME_ID;
  return window.localStorage.getItem(FAST_PATH_THEME_ID) ?? DEFAULT_THEME_ID;
}

function writeFastThemeId(id: string): void {
  try {
    window.localStorage.setItem(FAST_PATH_THEME_ID, id);
  } catch {
    /* ignore */
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export type ThemeAuthorityView = {
  revision: number;
  selectedThemeId: string;
  customThemes: Theme[];
  customThemeConflicts: CustomThemeConflict[];
};

/** Projects only backend-authorized records; quarantined bytes remain diagnostics. */
export function projectThemeAuthoritySnapshot(
  snapshot: ThemeAuthoritySnapshot,
): ThemeAuthorityView {
  const groups: CustomThemeConflict[] = [];
  const byId = new Map<string, CustomThemeConflict>();
  for (const conflict of snapshot.conflicts) {
    const record = {
      index: conflict.index,
      theme: structuredClone(snapshot.records[conflict.index]),
    };
    if (conflict.id === undefined) {
      groups.push({ reasons: [...conflict.reasons], records: [record] });
      continue;
    }
    let group = byId.get(conflict.id);
    if (!group) {
      group = { id: conflict.id, reasons: [], records: [] };
      byId.set(conflict.id, group);
      groups.push(group);
    }
    for (const reason of conflict.reasons) {
      if (!group.reasons.includes(reason)) group.reasons.push(reason);
    }
    group.records.push(record);
  }
  return {
    revision: snapshot.revision,
    selectedThemeId: snapshot.selectedThemeId,
    customThemes: structuredClone(snapshot.usableRecords),
    customThemeConflicts: groups,
  };
}

type ThemeAuthoritySelectionOps = {
  select: typeof selectAuthoritativeTheme;
  persist: typeof persistThemeId;
  adopt: (view: ThemeAuthorityView) => string;
  current: () => string;
  compatibilityError: (error: unknown) => void;
};

/**
 * Runs one authority selection without assuming its response wins a race.
 * The returned id is read after compatibility persistence too, so callers
 * never retain a request id or an authority view superseded while awaiting.
 */
export async function selectAndAdoptThemeAuthority(
  id: string,
  ops: ThemeAuthoritySelectionOps,
): Promise<string> {
  const result = await ops.select(id);
  const selectedThemeId = ops.adopt(
    projectThemeAuthoritySnapshot(result.snapshot),
  );
  try {
    await ops.persist(selectedThemeId);
  } catch (error) {
    ops.compatibilityError(error);
  }
  return ops.current();
}

type ThemeAuthorityRefreshOps = {
  load: typeof loadThemeAuthoritySnapshot;
  adopt: (view: ThemeAuthorityView) => string;
  current: () => string;
};

/** Reloads authority without issuing any selection mutation. */
export async function loadAndAdoptThemeAuthority(
  ops: ThemeAuthorityRefreshOps,
): Promise<string> {
  const snapshot = await ops.load();
  if (snapshot !== null) ops.adopt(projectThemeAuthoritySnapshot(snapshot));
  return ops.current();
}

type ThemeAuthorityFeedOps = {
  load: typeof loadThemeAuthoritySnapshot;
  subscribe: typeof onCustomThemesChange;
};

const themeAuthorityFeedOps: ThemeAuthorityFeedOps = {
  // Outside the desktop shell there is no IPC to carry a theme authority, so
  // asking for one raises a bridge error the user can do nothing about.
  load: async () => (isTauriRuntime() ? loadThemeAuthoritySnapshot() : null),
  subscribe: onCustomThemesChange,
};

/**
 * One restartable authority feed. Generation + request sequence fence Strict
 * remounts, late listener registration, stale event loads, and stale failures.
 */
export class ThemeAuthorityFeed {
  private generation = 0;
  private loadSequence = 0;

  constructor(private readonly ops: ThemeAuthorityFeedOps) {}

  start(
    publish: (view: ThemeAuthorityView) => void,
    publishError: (message: string) => void,
  ): () => void {
    const generation = ++this.generation;
    let unlisten: (() => void) | null = null;
    const current = (sequence?: number) =>
      generation === this.generation &&
      (sequence === undefined || sequence === this.loadSequence);
    const reload = async () => {
      const sequence = ++this.loadSequence;
      try {
        const snapshot = await this.ops.load();
        if (!current(sequence)) return;
        // Absent authority (browser leg) is a supported state, not a failure:
        // built-in themes stand and no error surfaces.
        if (snapshot !== null) publish(projectThemeAuthoritySnapshot(snapshot));
      } catch (error) {
        if (current(sequence)) publishError(errorMessage(error));
      }
    };

    void this.ops
      .subscribe(() => {
        if (current()) void reload();
      })
      .then((stop) => {
        if (current()) {
          unlisten = stop;
          void reload();
        } else {
          stop();
        }
      })
      .catch((error: unknown) => {
        if (current()) publishError(errorMessage(error));
      });

    return () => {
      if (generation === this.generation) this.generation += 1;
      unlisten?.();
    };
  }
}

export function ThemeProvider({
  children,
  defaultMode = "system",
}: ThemeProviderProps) {
  const [mode, setModeState] = useState<ThemePref>(() =>
    readFastMode(defaultMode),
  );
  const [themeId, setThemeIdState] = useState<string>(() => readFastThemeId());
  const [previewId, setPreviewId] = useState<string | null>(null);
  const [customThemes, setCustomThemes] = useState<Theme[]>([]);
  const [customThemeConflicts, setCustomThemeConflicts] = useState<
    CustomThemeConflict[]
  >([]);
  const [themeAuthorityError, setThemeAuthorityError] = useState<string | null>(
    null,
  );
  const authorityReadyRef = useRef(false);
  const authorityRevisionRef = useRef(0);
  const authoritySelectedIdRef = useRef(themeId);
  const selectionSequenceRef = useRef(0);
  const refreshSequenceRef = useRef(0);
  const authorityFeedRef = useRef<ThemeAuthorityFeed | null>(null);
  if (authorityFeedRef.current === null) {
    authorityFeedRef.current = new ThemeAuthorityFeed(themeAuthorityFeedOps);
  }
  const [systemDark, setSystemDark] = useState<boolean>(() =>
    typeof window === "undefined"
      ? true
      : window.matchMedia("(prefers-color-scheme: dark)").matches,
  );

  useEffect(() => {
    let alive = true;
    void loadPreferences().then((p) => {
      if (!alive) return;
      setModeState(p.theme);
      writeFastMode(p.theme);
      if (!authorityReadyRef.current) {
        setThemeIdState(p.themeId);
        writeFastThemeId(p.themeId);
      }
    });
    const unlistenP = onPreferencesChange((key, value) => {
      if (
        key === "theme" &&
        (value === "system" || value === "light" || value === "dark")
      ) {
        setModeState(value);
        writeFastMode(value);
      } else if (key === "themeId" && typeof value === "string") {
        if (!authorityReadyRef.current) {
          setThemeIdState(value);
          writeFastThemeId(value);
        }
      }
    });
    return () => {
      alive = false;
      void unlistenP.then((fn) => fn());
    };
  }, []);

  const adoptThemeAuthorityView = useCallback((view: ThemeAuthorityView) => {
    if (view.revision < authorityRevisionRef.current) {
      return authoritySelectedIdRef.current;
    }
    authorityRevisionRef.current = view.revision;
    authoritySelectedIdRef.current = view.selectedThemeId;
    authorityReadyRef.current = true;
    setThemeIdState(view.selectedThemeId);
    writeFastThemeId(view.selectedThemeId);
    setCustomThemes(view.customThemes);
    setCustomThemeConflicts(view.customThemeConflicts);
    setThemeAuthorityError(null);
    return authoritySelectedIdRef.current;
  }, []);

  useEffect(() => {
    return authorityFeedRef.current?.start(
      adoptThemeAuthorityView,
      (message) => {
        setThemeAuthorityError(`Theme authority unavailable: ${message}`);
      },
    );
  }, [adoptThemeAuthorityView]);

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const resolvedMode: "dark" | "light" =
    mode === "system" ? (systemDark ? "dark" : "light") : mode;

  useEffect(() => {
    const root = document.documentElement;
    root.classList.remove("light", "dark");
    root.classList.add(resolvedMode);
  }, [resolvedMode]);

  const effectiveThemeId = previewId ?? themeId;
  useEffect(() => {
    if (effectiveThemeId === DEFAULT_THEME_ID) {
      clearTheme();
      return;
    }
    applyTheme(
      resolveAuthorizedTheme(effectiveThemeId, customThemes),
      resolvedMode,
    );
  }, [effectiveThemeId, resolvedMode, customThemes]);

  const setMode = useCallback((next: ThemePref) => {
    setModeState(next);
    writeFastMode(next);
    void persistTheme(next);
  }, []);

  const setThemeId = useCallback(
    async (id: string) => {
      const sequence = ++selectionSequenceRef.current;
      setPreviewId(null);
      try {
        return await selectAndAdoptThemeAuthority(id, {
          select: selectAuthoritativeTheme,
          persist: persistThemeId,
          adopt: adoptThemeAuthorityView,
          current: () => authoritySelectedIdRef.current,
          compatibilityError: (error) => {
            if (sequence !== selectionSequenceRef.current) return;
            setThemeAuthorityError(
              `Theme selected, but its compatibility preference could not be saved: ${errorMessage(error)}`,
            );
          },
        });
      } catch (error) {
        if (sequence === selectionSequenceRef.current) {
          setThemeAuthorityError(
            `Could not select theme: ${errorMessage(error)}`,
          );
        }
        throw error;
      }
    },
    [adoptThemeAuthorityView],
  );

  const refreshThemeAuthority = useCallback(async () => {
    const sequence = ++refreshSequenceRef.current;
    try {
      return await loadAndAdoptThemeAuthority({
        load: loadThemeAuthoritySnapshot,
        adopt: adoptThemeAuthorityView,
        current: () => authoritySelectedIdRef.current,
      });
    } catch (error) {
      if (sequence === refreshSequenceRef.current) {
        setThemeAuthorityError(
          `Could not refresh theme authority: ${errorMessage(error)}`,
        );
      }
      throw error;
    }
  }, [adoptThemeAuthorityView]);

  const previewThemeId = useCallback((id: string | null) => {
    setPreviewId(id);
  }, []);

  const value = useMemo<ThemeProviderState>(
    () => ({
      mode,
      resolvedMode,
      themeId,
      effectiveThemeId,
      customThemes,
      customThemeConflicts,
      themeAuthorityError,
      setMode,
      setThemeId,
      refreshThemeAuthority,
      previewThemeId,
    }),
    [
      mode,
      resolvedMode,
      themeId,
      effectiveThemeId,
      customThemes,
      customThemeConflicts,
      themeAuthorityError,
      setMode,
      setThemeId,
      refreshThemeAuthority,
      previewThemeId,
    ],
  );

  return (
    <ThemeProviderContext.Provider value={value}>
      <SurfaceLayer />
      {themeAuthorityError ? (
        <div
          role="alert"
          className="fixed inset-x-3 top-3 z-[100] rounded-md border border-destructive/40 bg-background/95 px-3 py-2 text-xs text-destructive shadow-lg backdrop-blur"
        >
          {themeAuthorityError}
        </div>
      ) : null}
      {children}
    </ThemeProviderContext.Provider>
  );
}

export function useTheme(): ThemeProviderState {
  const ctx = useContext(ThemeProviderContext);
  if (!ctx) throw new Error("useTheme must be used within a <ThemeProvider>");
  return ctx;
}
