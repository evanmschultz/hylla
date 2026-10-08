import { isTauriRuntime } from "@/lib/hylla/transport";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { clampZoomLevel, setZoomLevel } from "@/modules/settings/store";
import { useGlobalShortcuts } from "@/modules/shortcuts";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { useCallback, useEffect, useMemo } from "react";
import { toast } from "sonner";
import { create } from "zustand";

const ZOOM_STEP = 0.1;
const ZOOM_ERROR_TOAST = "zoom-error";

/**
 * Read by the few rules that must keep a PHYSICAL size under zoom, such as the
 * gap left for the macOS window buttons, which the OS never scales.
 */
export const ZOOM_CSS_VAR = "--app-zoom";

type WebviewZoom = {
  /** What THIS webview is really zoomed to, never merely what was asked. */
  applied: number;
  /** Why the last zoom this webview asked for was refused. */
  error: string | null;
};

/** Per window: every window is its own webview and its own JS context. */
export const useWebviewZoom = create<WebviewZoom>(() => ({
  applied: 1,
  error: null,
}));

/**
 * The zoom this window is really at. Page zoom scales CSS px and nothing else,
 * so it is also the factor between the window's own units and CSS px.
 */
export function appliedZoom(): number {
  // The CSS value is written only once the webview has taken the zoom.
  const z = Number.parseFloat(
    document.documentElement.style.getPropertyValue(ZOOM_CSS_VAR),
  );
  return Number.isFinite(z) && z > 0 ? z : 1;
}

/**
 * The phone page's viewport at zoom `z`. iOS lays the page out `1/z` as wide
 * and scales it by `z`, so it reflows and still fills the screen. WKWebView's
 * page zoom does not: fixed layers keep the unzoomed width and run off the
 * screen, and taps land beside what they hit. `minimum-scale` keeps a pinch
 * from shrinking the page below the chosen size; pinching in still works.
 */
export function phoneViewport(z: number): string {
  return `initial-scale=${z}, minimum-scale=${z}, viewport-fit=cover`;
}

function setPhoneViewport(z: number): void {
  const meta = document.querySelector<HTMLMetaElement>('meta[name="viewport"]');
  if (!meta) throw new Error("the mobile page has no viewport to scale");
  meta.content = phoneViewport(z);
}

/**
 * One zoom command to this webview, through the one route this build has.
 *
 * `async` so a handle that cannot be built fails as a rejection, never a
 * synchronous throw: `drain` must reach its first await before it can
 * finish, or it clears `draining` before the caller stores it, and the
 * settled loop left there would swallow every later zoom.
 */
async function setWebviewZoom(z: number): Promise<void> {
  if (isPhoneBuild()) return setPhoneViewport(z);
  return getCurrentWebview().setZoom(z);
}

/** The newest level asked for and not yet sent. */
let wanted: number | null = null;
/** The loop sending zoom commands, while one runs. */
let draining: Promise<void> | null = null;

/**
 * Sends one command at a time, always the newest level. The zoom command is
 * async on the Tauri side, so two in flight can land in either order; one at
 * a time, the last request is the one the webview ends at, and the CSS value
 * only ever names a zoom the webview has taken.
 */
async function drain(): Promise<void> {
  try {
    while (wanted !== null) {
      const z = wanted;
      wanted = null;
      try {
        await setWebviewZoom(z);
      } catch (e) {
        console.error(`[hylla] zoom to ${Math.round(z * 100)}% failed:`, e);
        // A newer request decides the final zoom; its outcome is the one to show.
        if (wanted !== null) continue;
        const reason = (e instanceof Error ? e.message : String(e)).replace(
          /\.$/,
          "",
        );
        useWebviewZoom.setState({
          error: `Could not zoom to ${Math.round(z * 100)}%: ${reason}`,
        });
        throw e;
      }
      document.documentElement.style.setProperty(ZOOM_CSS_VAR, String(z));
      useWebviewZoom.setState({ applied: z, error: null });
    }
  } finally {
    // In the same turn as the last check above, so no request can slip
    // between "nothing left" and "no loop running".
    draining = null;
  }
}

/**
 * Zooms this window the way a browser does: the webview's own page zoom, so
 * every surface scales and layout reflows, with none of CSS `zoom`'s broken
 * pointer and popover maths. Each window is its own webview and applies it.
 * A plain browser owns its zoom, so nothing is done there.
 *
 * Settles once the webview is at the NEWEST level asked for, and rejects if
 * that last attempt was refused.
 */
export function applyWebviewZoom(level: number): Promise<void> {
  if (!isTauriRuntime()) return Promise.resolve();
  wanted = clampZoomLevel(level);
  draining ??= drain();
  return draining;
}

/** Keeps this window's zoom equal to the stored level. */
export function useApplyZoom(enabled = true): void {
  const zoomLevel = usePreferencesStore((s) => s.zoomLevel);
  const hydrated = usePreferencesStore((s) => s.hydrated);

  useEffect(() => {
    if (!enabled || !hydrated) return;
    applyWebviewZoom(zoomLevel).catch((e: unknown) => {
      // Overlapping requests share one outcome: one toast, not one each.
      toast.error(useWebviewZoom.getState().error ?? String(e), {
        id: ZOOM_ERROR_TOAST,
      });
    });
  }, [enabled, hydrated, zoomLevel]);
}

/** Bigger, smaller and reset, as the shortcuts and the settings card use them. */
export function useZoomActions() {
  const zoomIn = useCallback(() => {
    const current = usePreferencesStore.getState().zoomLevel;
    const next = clampZoomLevel(current + ZOOM_STEP);
    if (next !== current) void setZoomLevel(next);
  }, []);

  const zoomOut = useCallback(() => {
    const current = usePreferencesStore.getState().zoomLevel;
    const next = clampZoomLevel(current - ZOOM_STEP);
    if (next !== current) void setZoomLevel(next);
  }, []);

  const zoomReset = useCallback(() => {
    if (usePreferencesStore.getState().zoomLevel !== 1.0) {
      void setZoomLevel(1.0);
    }
  }, []);

  return { zoomIn, zoomOut, zoomReset };
}

export function useZoom() {
  useApplyZoom();
  return useZoomActions();
}

/**
 * A window that is not the main one: it zooms itself and answers the same
 * zoom keys the settings card advertises. The main window wires its keys with
 * the rest of its shortcuts.
 */
export function useSecondaryWindowZoom(enabled: boolean): void {
  useApplyZoom(enabled);
  const { zoomIn, zoomOut, zoomReset } = useZoomActions();
  const handlers = useMemo(
    () =>
      enabled
        ? {
            "view.zoomIn": zoomIn,
            "view.zoomOut": zoomOut,
            "view.zoomReset": zoomReset,
          }
        : {},
    [enabled, zoomIn, zoomOut, zoomReset],
  );
  useGlobalShortcuts(handlers);
}
