import { isTauriRuntime } from "@/lib/hylla";
import { onLinkStatus } from "@/lib/remote/linkStatus";
import { isLinkFailure } from "@/mobile/ipc/routes";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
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
import { applyTheme } from "./applyTheme";
import {
  type CustomThemeConflict,
  loadThemeAuthoritySnapshot,
  onCustomThemesChange,
  resolveAuthorizedTheme,
  selectAuthoritativeTheme,
  type ThemeAuthoritySnapshot,
} from "./customThemes";
import {
  FIRST_RUN_MODE,
  readFastMode as readStoredMode,
  readFastThemeId as readStoredThemeId,
  readFastThemeRecord as readStoredThemeRecord,
  readSystemDark,
  writeFastMode,
  writeFastThemeId,
  writeFastThemeRecord,
} from "./fastPath";
import { SurfaceLayer } from "./SurfaceLayer";
import type { Theme } from "./types";
import { withoutTransitions } from "./withoutTransitions";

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
  /**
   * Calls back each time a link to the desktop comes up. On the phone the
   * authority sits across that link, and a link coming back changes no theme,
   * so no change event would ever ask for the snapshot the phone missed.
   */
  onLinkLive?: (fn: () => void) => () => void;
};

const themeAuthorityFeedOps: ThemeAuthorityFeedOps = {
  load: loadThemeAuthoritySnapshot,
  subscribe: onCustomThemesChange,
  onLinkLive: (fn) =>
    onLinkStatus((status) => {
      if (status === "live") fn();
    }),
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
        // An absent authority is a supported state, not a failure:
        // built-in themes stand and no error surfaces.
        if (snapshot !== null) publish(projectThemeAuthoritySnapshot(snapshot));
      } catch (error) {
        // A phone with no link has no authority to ask yet. The saved theme
        // stands, the link's own notice already says why, and the link coming
        // back reloads; a red line over the board would say it twice and
        // outlive the cause.
        if (isLinkFailure(error)) return;
        if (current(sequence)) publishError(errorMessage(error));
      }
    };
    const stopLink = this.ops.onLinkLive?.(() => {
      if (current()) void reload();
    });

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
      stopLink?.();
      unlisten?.();
    };
  }
}

export function ThemeProvider({
  children,
  defaultMode = FIRST_RUN_MODE,
}: ThemeProviderProps) {
  const [mode, setModeState] = useState<ThemePref>(() =>
    readStoredMode(defaultMode),
  );
  const [themeId, setThemeIdState] = useState<string>(() =>
    readStoredThemeId(DEFAULT_THEME_ID),
  );
  const [previewId, setPreviewId] = useState<string | null>(null);
  // The custom theme last selected, so a start with no authority to reach (a
  // phone with the desktop away) draws it until the authority answers.
  const [customThemes, setCustomThemes] = useState<Theme[]>(() => {
    const kept = readStoredThemeRecord(themeId);
    return kept === null ? [] : [kept];
  });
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
  const [systemDark, setSystemDark] = useState<boolean>(readSystemDark);

  useEffect(() => {
    let alive = true;
    // The phone's settings file never holds the desktop's theme, so its
    // `themeId` row is the shipped default or a stale pick. Taking it would
    // replace the kept desktop theme offline, and overwrite the copy the next
    // cold start paints. On the phone only the desktop's authority sets it.
    const themeIdIsLocal = !isPhoneBuild();
    loadPreferences().then(
      (p) => {
        if (!alive) return;
        setModeState(p.theme);
        writeFastMode(p.theme);
        if (themeIdIsLocal && !authorityReadyRef.current) {
          setThemeIdState(p.themeId);
          writeFastThemeId(p.themeId);
        }
      },
      // The same read fails the settings load, which tells the person; the
      // theme keeps the last look this window drew until a change arrives.
      (error: unknown) => {
        console.error(
          `The theme could not read the saved settings: ${errorMessage(error)}`,
        );
      },
    );
    // Outside the desktop shell no IPC carries a settings change, and asking
    // to hear one only raises a bridge error nobody can act on.
    if (!isTauriRuntime()) {
      return () => {
        alive = false;
      };
    }
    const unlistenP = onPreferencesChange((key, value) => {
      if (
        key === "theme" &&
        (value === "system" || value === "light" || value === "dark")
      ) {
        setModeState(value);
        writeFastMode(value);
      } else if (key === "themeId" && typeof value === "string") {
        if (themeIdIsLocal && !authorityReadyRef.current) {
          setThemeIdState(value);
          writeFastThemeId(value);
        }
      }
    }).catch((error: unknown) => {
      // The window keeps the look it has; a change made elsewhere will not
      // reach it until a reload, and that is said rather than dropped.
      console.error(
        `The theme cannot hear settings changes: ${errorMessage(error)}`,
      );
      return () => {};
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
    writeFastThemeRecord(
      view.customThemes.find((t) => t.id === view.selectedThemeId) ?? null,
    );
    setCustomThemes(view.customThemes);
    setCustomThemeConflicts(view.customThemeConflicts);
    setThemeAuthorityError(null);
    return authoritySelectedIdRef.current;
  }, []);

  useEffect(() => {
    // Outside the desktop shell there is no IPC to carry a theme authority:
    // asking for one raises a bridge error the user can do nothing about, and
    // its banner covers the page. Built-in themes stand instead.
    if (!isTauriRuntime()) return;
    return authorityFeedRef.current?.start(
      adoptThemeAuthorityView,
      (message) => {
        setThemeAuthorityError(`Theme authority unavailable: ${message}`);
      },
    );
  }, [adoptThemeAuthorityView]);

  useEffect(() => {
    let mq: MediaQueryList;
    try {
      mq = window.matchMedia("(prefers-color-scheme: dark)");
    } catch {
      /* see readSystemDark: a webview that refuses the query never changes it */
      return;
    }
    const onChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

  const resolvedMode: "dark" | "light" =
    mode === "system" ? (systemDark ? "dark" : "light") : mode;

  const effectiveThemeId = previewId ?? themeId;
  // No id is special here: the default carries its own palette, and the
  // stylesheet tokens are the Terax theme's, not the default's.
  useEffect(() => {
    withoutTransitions(() => {
      const root = document.documentElement;
      root.classList.remove("light", "dark");
      root.classList.add(resolvedMode);
      applyTheme(
        resolveAuthorizedTheme(effectiveThemeId, customThemes),
        resolvedMode,
      );
    });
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
          // Below a phone's status bar, which draws over the page.
          className="fixed inset-x-3 top-[calc(var(--safe-top)+0.75rem)] z-[100] rounded-md border border-destructive/40 bg-background/95 px-3 py-2 text-body text-destructive shadow-lg backdrop-blur"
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

/**
 * The theme, or `null` on a page that mounts no ThemeProvider (the
 * standalone board route, which paints the stored theme without one).
 */
export function useThemeIfAny(): ThemeProviderState | null {
  return useContext(ThemeProviderContext);
}
