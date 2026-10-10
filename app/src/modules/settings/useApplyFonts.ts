import { resolveFontFamily, useMonoFontDetected } from "@/lib/fonts";
import { useSystemTextScale } from "@/mobile/systemTextScale";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useEffect } from "react";
import {
  boldWeight,
  editorFontSizeCss,
  PHONE_TEXT_SCALE,
  roleDeclarations,
  rootFontSize,
  surfaceFontCss,
  typeScale,
  uiFontStack,
  weightNumber,
} from "./fontSettings";
import { textScaleWithin } from "./phoneTextSizeMax";
import { isPhoneBuild } from "./settingsSheet";
import {
  terminalFontBoldWeightOf,
  terminalFontFamilyOf,
  terminalFontWeightOf,
} from "./store";

/** Read by the interface's `font-sans`. */
export const UI_FONT_VAR = "--ui-font-family";
/** Read by `font-mono`, the editor and every code surface outside the terminal. */
export const CODE_FONT_VAR = "--code-font-family";
/** The General weight, read by the editor. */
export const CODE_WEIGHT_VAR = "--code-font-weight";
/** The General bold weight, read by the editor's bold tokens. */
export const CODE_BOLD_WEIGHT_VAR = "--code-font-weight-bold";
/**
 * The two weights every piece of interface text draws at: `font-normal` and
 * the page's own text read the first, `font-bold` and `<strong>` the second.
 */
export const WEIGHT_VAR = "--weight-normal";
export const BOLD_WEIGHT_VAR = "--weight-bold";
/** The terminal's face after its switch, read by the terminal's own chrome. */
export const TERMINAL_FONT_VAR = "--terminal-font-family";
/** The terminal's weights after its switch, read by its chrome and input line. */
export const TERMINAL_WEIGHT_VAR = "--terminal-font-weight";
export const TERMINAL_BOLD_WEIGHT_VAR = "--terminal-font-weight-bold";
export const EDITOR_FONT_SIZE_VAR = "--editor-font-size";
/** The stylesheet that holds each surface's own roles, one per window. */
export const SURFACE_STYLE_ID = "hylla-surface-fonts";

/**
 * The CSS half of the General font settings, on this window's root. Every
 * window is its own document, so each one calls this; the terminal's xterm
 * options are the other half (`terminalFont`), since a canvas reads no CSS.
 */
export function applyFonts(
  root: HTMLElement,
  fonts: {
    fontSize: number;
    uiFontFamily: string;
    codeFontFamily: string;
    codeFontWeight: string;
    /** How much heavier bold is (`BOLD_STEPS`). */
    boldStep: number;
    /** As typed, after the terminal switch; blank auto-detects. */
    terminalFace: string;
    /** After the terminal switch; the bold one already resolved. */
    terminalWeight: string;
    terminalBoldWeight: string;
    /** Already resolved by `editorFontSizeCss`, override rule included. */
    editorSize: string;
    /** Each surface's roles, already resolved by `surfaceFontCss`. */
    surfaceCss: string;
    /** The system text size over its default; see `rootFontSize`. */
    systemScale?: number;
    /** Text alone, on top of `systemScale`: `PHONE_TEXT_SCALE` on the phone. */
    textScale?: number;
    /** Whether a blank face can be resolved yet; until then none is written. */
    monoDetected: boolean;
  },
): void {
  const systemScale = fonts.systemScale ?? 1;
  // Spacing is rem, so the room around text follows the General size too.
  root.style.fontSize = rootFontSize(fonts, systemScale);
  // Every text size is one of the roles, in whole px.
  for (const [name, value] of roleDeclarations(
    typeScale(fonts.fontSize, systemScale * (fonts.textScale ?? 1)),
  )) {
    root.style.setProperty(name, value);
  }
  const weight = String(weightNumber(fonts.codeFontWeight));
  const bold = boldWeight(fonts.codeFontWeight, fonts.boldStep);
  root.style.setProperty(WEIGHT_VAR, weight);
  root.style.setProperty(BOLD_WEIGHT_VAR, bold);
  root.style.setProperty(UI_FONT_VAR, uiFontStack(fonts.uiFontFamily));
  root.style.setProperty(CODE_WEIGHT_VAR, fonts.codeFontWeight);
  root.style.setProperty(CODE_BOLD_WEIGHT_VAR, bold);
  root.style.setProperty(TERMINAL_WEIGHT_VAR, fonts.terminalWeight);
  root.style.setProperty(TERMINAL_BOLD_WEIGHT_VAR, fonts.terminalBoldWeight);
  root.style.setProperty(EDITOR_FONT_SIZE_VAR, fonts.editorSize);
  writeSurfaceStyle(root.ownerDocument, fonts.surfaceCss);
  const faces: [string, string][] = [
    [CODE_FONT_VAR, fonts.codeFontFamily],
    [TERMINAL_FONT_VAR, fonts.terminalFace],
  ];
  for (const [name, typed] of faces) {
    // A blank face written before detection would name a font guessed at.
    if (typed.trim() === "" && !fonts.monoDetected) continue;
    root.style.setProperty(name, resolveFontFamily(typed));
  }
}

/** The one surfaces stylesheet in `doc`, holding exactly `css`. */
function writeSurfaceStyle(doc: Document, css: string): void {
  let style = doc.getElementById(SURFACE_STYLE_ID);
  if (style === null) {
    style = doc.createElement("style");
    style.id = SURFACE_STYLE_ID;
    doc.head.appendChild(style);
  }
  if (style.textContent !== css) style.textContent = css;
}

export function useApplyFonts(): void {
  const fontSize = usePreferencesStore((s) => s.fontSize);
  const uiFontFamily = usePreferencesStore((s) => s.uiFontFamily);
  const codeFontFamily = usePreferencesStore((s) => s.codeFontFamily);
  const codeFontWeight = usePreferencesStore((s) => s.codeFontWeight);
  const boldStep = usePreferencesStore((s) => s.boldStep);
  const terminalFace = usePreferencesStore(terminalFontFamilyOf);
  const terminalWeight = usePreferencesStore(terminalFontWeightOf);
  const terminalBoldWeight = usePreferencesStore(terminalFontBoldWeightOf);
  const editorSize = usePreferencesStore(editorFontSizeCss);
  const monoDetected = useMonoFontDetected();
  // The phone follows iOS Text Size up to its declared largest size; a
  // desktop window has no such setting.
  const phone = isPhoneBuild();
  const textSizeMax = usePreferencesStore((s) => s.phoneTextSizeMax);
  const iosScale = useSystemTextScale(phone);
  const systemScale = phone ? textScaleWithin(iosScale, textSizeMax) : 1;
  const textScale = phone ? PHONE_TEXT_SCALE : 1;
  // A string, so the effect runs again only when a surface's size moved.
  const surfaceCss = usePreferencesStore((s) =>
    surfaceFontCss(s, phone, systemScale * textScale),
  );

  useEffect(() => {
    applyFonts(document.documentElement, {
      fontSize,
      uiFontFamily,
      codeFontFamily,
      codeFontWeight,
      boldStep,
      terminalFace,
      terminalWeight,
      terminalBoldWeight,
      editorSize,
      surfaceCss,
      systemScale,
      textScale,
      monoDetected,
    });
  }, [
    fontSize,
    uiFontFamily,
    codeFontFamily,
    codeFontWeight,
    boldStep,
    terminalFace,
    terminalWeight,
    terminalBoldWeight,
    editorSize,
    surfaceCss,
    systemScale,
    textScale,
    monoDetected,
  ]);
}
