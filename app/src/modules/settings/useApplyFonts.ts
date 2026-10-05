import { resolveFontFamily } from "@/lib/fonts";
import { useSystemTextScale } from "@/mobile/systemTextScale";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useEffect } from "react";
import { editorFontSizeCss, rootFontSize, uiFontStack } from "./fontSettings";
import { textScaleWithin } from "./phoneTextSizeMax";
import { isPhoneBuild } from "./settingsSheet";

/** Read by the interface's `font-sans`. */
export const UI_FONT_VAR = "--ui-font-family";
/** Read by `font-mono`, the editor and every code surface outside the terminal. */
export const CODE_FONT_VAR = "--code-font-family";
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
    /** Already resolved by `editorFontSizeCss`, override rule included. */
    editorSize: string;
    /** The system text size over its default; see `rootFontSize`. */
    systemScale?: number;
  },
): void {
  // Every text size in the app is rem, so this one value sizes all of it.
  root.style.fontSize = rootFontSize(fonts, fonts.systemScale);
  root.style.setProperty(UI_FONT_VAR, uiFontStack(fonts.uiFontFamily));
  root.style.setProperty(
    CODE_FONT_VAR,
    resolveFontFamily(fonts.codeFontFamily),
  );
  root.style.setProperty(EDITOR_FONT_SIZE_VAR, fonts.editorSize);
}

export function useApplyFonts(): void {
  const fontSize = usePreferencesStore((s) => s.fontSize);
  const uiFontFamily = usePreferencesStore((s) => s.uiFontFamily);
  const codeFontFamily = usePreferencesStore((s) => s.codeFontFamily);
  const editorSize = usePreferencesStore(editorFontSizeCss);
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
      editorSize,
      systemScale,
    });
  }, [fontSize, uiFontFamily, codeFontFamily, editorSize, systemScale]);
}
