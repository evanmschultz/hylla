import { Button } from "@/components/ui/button";
import { Slider } from "@/components/ui/slider";
import { applyWebviewZoom, useWebviewZoom } from "@/lib/useZoom";
import { cn } from "@/lib/utils";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { setZoomLevel, ZOOM_MAX, zoomMin } from "@/modules/settings/store";
import { useShortcutLabel } from "@/modules/shortcuts";
import { useEffect, useState } from "react";

const SLIDER_STEP = 0.05;
/** The same step as the keyboard shortcuts. */
const BUTTON_STEP = 0.1;

const asPercent = (z: number) => `${Math.round(z * 100)}%`;

/**
 * One control for the size of everything, like a browser's zoom. The buttons
 * give a sure target where the slider thumb is small, and on the phone every
 * target is 44pt tall.
 */
export function ZoomSetting({ phone }: { phone: boolean }) {
  const stored = usePreferencesStore((s) => s.zoomLevel);
  const applied = useWebviewZoom((s) => s.applied);
  const error = useWebviewZoom((s) => s.error);
  // The level under a held slider. This window zooms too, so zooming while
  // the pointer is down rescales the slider under it and the drag fights
  // back; the zoom waits for the release.
  const [draft, setDraft] = useState<number | null>(null);
  // Held until the stored level moves, so the thumb never jumps back to the
  // old level between the release and the write landing.
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new stored level or refusal is what ends the preview
  useEffect(() => setDraft(null), [stored, error]);
  // A refused zoom leaves the window where it was; showing the level that was
  // asked for would claim a size nobody is looking at.
  const shown = draft ?? (error ? applied : stored);
  const min = zoomMin();
  const percent = asPercent(shown);
  // The same 12px text as the section's other controls.
  const target = cn(
    "text-[0.75rem] aria-disabled:cursor-not-allowed aria-disabled:opacity-50",
    phone ? "h-11 min-w-11" : "h-8",
  );
  const keys = [
    [useShortcutLabel("view.zoomIn"), "bigger"],
    [useShortcutLabel("view.zoomOut"), "smaller"],
    [useShortcutLabel("view.zoomReset"), "reset"],
  ]
    .filter(([key]) => key)
    .map(([key, what]) => `${key} ${what}`)
    .join(" · ");

  const atMin = shown <= min;
  const atMax = shown >= ZOOM_MAX;
  const atReset = shown === 1;

  return (
    <div className="flex flex-col gap-2">
      <span className="text-[0.6875rem] font-medium tracking-tight text-muted-foreground">
        Zoom
      </span>
      <div className="flex flex-col gap-3 rounded-lg border border-border/60 p-3">
        <div className="flex items-baseline justify-between gap-3">
          <div className="flex flex-col gap-0.5">
            <span className="text-[0.75rem] text-foreground">
              Size of all text and controls
            </span>
            <span className="text-[0.6875rem] text-muted-foreground">
              {phone ? "Sizes the whole app." : "Sizes every window."}
            </span>
            {!phone && keys && (
              <span className="text-[0.6875rem] text-muted-foreground">
                Keys: {keys}
              </span>
            )}
          </div>
          <span
            className="tabular-nums text-[0.75rem] text-foreground"
            data-testid="zoom-percent"
          >
            {percent}
          </span>
        </div>
        <Slider
          value={[shown]}
          thumbAriaLabels={["Zoom"]}
          thumbAriaValueTexts={[percent]}
          min={min}
          max={ZOOM_MAX}
          step={SLIDER_STEP}
          className={phone ? "h-11" : undefined}
          onValueChange={(v) => setDraft(v[0] ?? null)}
          // A key step commits at once, a drag on release.
          onValueCommit={(v) => void setZoomLevel(v[0] ?? 1)}
        />
        {/* aria-disabled, never disabled: a button that disables itself under
            the keyboard drops focus to the page, and the user loses their place. */}
        {/* Wraps: at a big zoom on a phone the three do not fit one row. */}
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            className={target}
            aria-disabled={atMin || undefined}
            onClick={() => {
              if (!atMin) void setZoomLevel(shown - BUTTON_STEP);
            }}
          >
            Smaller
          </Button>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className={target}
            aria-disabled={atMax || undefined}
            onClick={() => {
              if (!atMax) void setZoomLevel(shown + BUTTON_STEP);
            }}
          >
            Bigger
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className={target}
            aria-disabled={atReset || undefined}
            onClick={() => {
              if (!atReset) void setZoomLevel(1);
            }}
          >
            Reset to 100%
          </Button>
        </div>
        {error && (
          <div
            role="alert"
            data-tone="error"
            className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-destructive/50 bg-destructive/10 px-2.5 py-2"
          >
            <span className="text-[0.75rem] text-foreground">
              {error}. This window is at {asPercent(applied)}.
            </span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className={target}
              // A second refusal replaces this alert's text; nothing is lost.
              onClick={() =>
                void applyWebviewZoom(stored).catch(() => undefined)
              }
            >
              Try again
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}
