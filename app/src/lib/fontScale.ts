/**
 * The one factor every fixed text size in the app is multiplied by. The
 * General "Font size" setting writes it on each window's root; nothing else
 * does. Page zoom is separate: it scales controls and spacing too.
 */
export const FONT_SCALE_VAR = "--font-scale";

/**
 * A fixed size the scale may multiply. Only absolute lengths and the theme's
 * own text tokens: `em` and `%` already follow a parent that was scaled, and a
 * `max()`/`min()` guard (the phone's 16px input floor) is a floor on purpose.
 */
function isScalable(value: string): boolean {
  return (
    /^\d*\.?\d+(px|rem)$/.test(value) || /^var\(--text-[\w-]+\)$/.test(value)
  );
}

/** One fixed size, multiplied by the General font scale. */
export function scaledFontSize(value: string): string {
  const v = value.trim();
  return isScalable(v) ? `calc(${v} * var(${FONT_SCALE_VAR}, 1))` : value;
}

/** A fixed pixel size, multiplied by the General font scale. */
export function scaledPx(px: number): string {
  return scaledFontSize(`${px}px`);
}

// The property itself, never the tail of a custom property such as
// `--editor-font-size`, which already holds a resolved size.
const FONT_SIZE_DECL =
  /(?<![\w-])font-size(\s*:\s*)([^;{}!]+?)(\s*!important)?(\s*)(?=[;}])/g;

/**
 * Every fixed `font-size` in a stylesheet, rewritten to follow the General
 * font scale. Run over every stylesheet the app bundles, so a size written as
 * a Tailwind class, in a module's own CSS or in a vendored sheet all follow
 * the one setting without each author remembering to.
 */
export function scaleFontSizes(css: string): string {
  return css.replace(
    FONT_SIZE_DECL,
    (whole, sep: string, value: string, important = "", tail = "") => {
      if (!isScalable(value.trim())) return whole;
      return `font-size${sep}${scaledFontSize(value)}${important}${tail}`;
    },
  );
}

type ThemeSpec = {
  [key: string]: string | number | ThemeSpec | null | undefined;
};

/**
 * The same rewrite for a CodeMirror theme spec, whose styles are injected at
 * run time and so never pass through the bundler's stylesheet step.
 */
export function scaleThemeFonts<T extends ThemeSpec>(spec: T): T {
  const out: ThemeSpec = {};
  for (const [key, value] of Object.entries(spec)) {
    if (key === "fontSize" && typeof value === "string") {
      out[key] = scaledFontSize(value);
    } else if (value !== null && typeof value === "object") {
      out[key] = scaleThemeFonts(value);
    } else {
      out[key] = value;
    }
  }
  return out as T;
}
