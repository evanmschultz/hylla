/**
 * The colours the prototype draws with, read from the theme in use.
 *
 * Categories take the theme's own terminal palette, so a graph looks like the
 * rest of the window in every theme. A theme without one falls back to the
 * colour-blind-safe palette the Graph view uses.
 */

import { resolveCanvasBackground } from "@/features/graph/GraphCanvas";
import { KIND_COLORS, OTHER_KIND_COLOR } from "@/features/graph/toCosmos";
import { useTheme } from "@/modules/theme";
import { useEffect, useState } from "react";

export type Rgba = [number, number, number, number];

/** The palette slots a category can take, in the order categories are given them. */
const HUES = ["blue", "magenta", "yellow", "green", "cyan", "red"] as const;
export type Hue = (typeof HUES)[number];

export interface ProtoColors {
  mode: "light" | "dark";
  background: Rgba;
  foreground: Rgba;
  muted: Rgba;
  primary: Rgba;
  /** CSS colour per hue, for DOM drawing. */
  hue: Record<Hue, string>;
  /** The same, as renderer channels. */
  hueRgba: Record<Hue, Rgba>;
  other: Rgba;
}

function read(name: string): string {
  return window
    .getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
}

function rgba(css: string, fallback: string): Rgba {
  return (
    resolveCanvasBackground(css) ??
    resolveCanvasBackground(fallback) ?? [0.5, 0.5, 0.5, 1]
  );
}

function snapshot(mode: "light" | "dark"): ProtoColors {
  const hue = {} as Record<Hue, string>;
  const hueRgba = {} as Record<Hue, Rgba>;
  HUES.forEach((h, i) => {
    // The bright variant reads better on a dark canvas, the plain one on light.
    const own =
      read(
        mode === "dark"
          ? `--terminal-ansi-bright-${h}`
          : `--terminal-ansi-${h}`,
      ) || read(`--terminal-ansi-${h}`);
    const css = own || KIND_COLORS[i] || OTHER_KIND_COLOR;
    hue[h] = css;
    hueRgba[h] = rgba(css, OTHER_KIND_COLOR);
  });
  return {
    mode,
    background: rgba(read("--background"), "#ffffff"),
    foreground: rgba(read("--foreground"), "#000000"),
    muted: rgba(read("--muted-foreground"), "#888888"),
    primary: rgba(read("--primary"), "#4477AA"),
    hue,
    hueRgba,
    other: rgba(read("--muted-foreground"), OTHER_KIND_COLOR),
  };
}

/** The palette slot for the n-th category; past the palette, null (drawn as "other"). */
export function hueAt(n: number): Hue | null {
  return HUES[n] ?? null;
}

/**
 * The current colours, re-read whenever the theme or its mode changes. The
 * theme writes its variables on the root element, so that is what is watched.
 */
export function useProtoColors(): ProtoColors {
  const { resolvedMode } = useTheme();
  const [colors, setColors] = useState(() => snapshot(resolvedMode));
  useEffect(() => {
    const update = () => setColors(snapshot(resolvedMode));
    update();
    const observer = new MutationObserver(update);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "style"],
    });
    return () => observer.disconnect();
  }, [resolvedMode]);
  return colors;
}
