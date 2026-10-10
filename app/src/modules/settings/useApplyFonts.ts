import { resolveFontFamily, useMonoFontDetected } from "@/lib/fonts";
import { useSystemTextScale } from "@/mobile/systemTextScale";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useEffect } from "react";
import {
  boldWeight,
  editorFontSizeCss,
  rootFontSize,
  uiFontStack,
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
/** The General code weight, read by the editor. */
export const CODE_WEIGHT_VAR = "--code-font-weight";
/** The General bold code weight, read by the editor's bold tokens. */
export const CODE_BOLD_WEIGHT_VAR = "--code-font-weight-bold";
/** The terminal's face after its switch, read by the terminal's own chrome. */
export const TERMINAL_FONT_VAR = "--terminal-font-family";
/** The terminal's weights after its switch, read by its chrome and input line. */
export const TERMINAL_WEIGHT_VAR = "--terminal-font-weight";
export const TERMINAL_BOLD_WEIGHT_VAR = "--terminal-font-weight-bold";
export const EDITOR_FONT_SIZE_VAR = "--editor-font-size";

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
    /** As stored: `auto` or a weight. */
    codeFontBoldWeight: string;
    /** As typed, after the terminal switch; blank auto-detects. */
    terminalFace: string;
    /** After the terminal switch; the bold one already resolved. */
    terminalWeight: string;
    terminalBoldWeight: string;
    /** Already resolved by `editorFontSizeCss`, override rule included. */
    editorSize: string;
    /** The system text size over its default; see `rootFontSize`. */
    systemScale?: number;
    /** Whether a blank face can be resolved yet; until then none is written. */
    monoDetected: boolean;
  },
): void {
  // Every text size in the app is rem, so this one value sizes all of it.
  root.style.fontSize = rootFontSize(fonts, fonts.systemScale);
  root.style.setProperty(UI_FONT_VAR, uiFontStack(fonts.uiFontFamily));
  root.style.setProperty(CODE_WEIGHT_VAR, fonts.codeFontWeight);
  root.style.setProperty(
    CODE_BOLD_WEIGHT_VAR,
    boldWeight(fonts.codeFontWeight, fonts.codeFontBoldWeight),
  );
  root.style.setProperty(TERMINAL_WEIGHT_VAR, fonts.terminalWeight);
  root.style.setProperty(TERMINAL_BOLD_WEIGHT_VAR, fonts.terminalBoldWeight);
  root.style.setProperty(EDITOR_FONT_SIZE_VAR, fonts.editorSize);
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

export function useApplyFonts(): void {
  const fontSize = usePreferencesStore((s) => s.fontSize);
  const uiFontFamily = usePreferencesStore((s) => s.uiFontFamily);
  const codeFontFamily = usePreferencesStore((s) => s.codeFontFamily);
  const codeFontWeight = usePreferencesStore((s) => s.codeFontWeight);
  const codeFontBoldWeight = usePreferencesStore((s) => s.codeFontBoldWeight);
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

  useEffect(() => {
    applyFonts(document.documentElement, {
      fontSize,
      uiFontFamily,
      codeFontFamily,
      codeFontWeight,
      codeFontBoldWeight,
      terminalFace,
      terminalWeight,
      terminalBoldWeight,
      editorSize,
      systemScale,
      monoDetected,
    });
  }, [
    fontSize,
    uiFontFamily,
    codeFontFamily,
    codeFontWeight,
    codeFontBoldWeight,
    terminalFace,
    terminalWeight,
    terminalBoldWeight,
    editorSize,
    systemScale,
    monoDetected,
  ]);
}
