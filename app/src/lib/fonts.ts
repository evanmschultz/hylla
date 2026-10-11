import { useEffect, useState } from "react";

const NERD_FONT_CANDIDATES = [
  "JetBrainsMono Nerd Font",
  "JetBrainsMono Nerd Font Mono",
  "JetBrainsMonoNL Nerd Font",
  "FiraCode Nerd Font",
  "FiraCode Nerd Font Mono",
  "MesloLGS NF",
  "MesloLGM Nerd Font",
  "Hack Nerd Font",
  "Hack Nerd Font Mono",
  "CaskaydiaCove Nerd Font",
  "CaskaydiaMono Nerd Font",
  "Iosevka Nerd Font",
  "IosevkaTerm Nerd Font",
  "IosevkaTerm Nerd Font Mono",
  "SauceCodePro Nerd Font",
  "Hasklug Nerd Font",
];

const FALLBACK_CHAIN = '"JetBrains Mono", SFMono-Regular, Menlo, monospace';

let detected: string | null = null;
let detecting: Promise<string> | null = null;
let monoReady: Promise<void> | null = null;
const detectedListeners = new Set<() => void>();

/**
 * Whether a face is installed on this machine. `document.fonts.check` answers
 * true for a family that does not exist, so presence is asked by loading it: a
 * `local()` face rejects when the font is absent.
 */
function installed(family: string): Promise<boolean> {
  if (typeof FontFace === "undefined") return Promise.resolve(false);
  return new FontFace("hylla-font-probe", `local("${family}")`).load().then(
    () => true,
    () => false,
  );
}

/**
 * Settles the auto-detected code face before anything draws with it: the
 * bundled face's two weights, and which installed Nerd Font a blank Code font
 * means. A terminal sized before this settles is sized for the wrong face.
 */
export function ensureMonoFontsLoaded(): Promise<void> {
  if (monoReady) return monoReady;
  const bundled =
    typeof document === "undefined" || !document.fonts?.load
      ? Promise.resolve()
      : Promise.allSettled([
          document.fonts.load('400 14px "JetBrains Mono"'),
          document.fonts.load('700 14px "JetBrains Mono"'),
        ]).then(() => undefined);
  monoReady = Promise.all([bundled, detectMonoFontFamily()]).then(
    () => undefined,
  );
  return monoReady;
}

/**
 * The stack for a typed face. Blank means the detected Nerd Font; until that
 * is known it is the bundled chain, never a guess at an installed one.
 */
export function resolveFontFamily(userInput: string): string {
  const name = userInput.trim();
  if (!name) return detected ?? FALLBACK_CHAIN;
  // A comma means the user gave a full stack; otherwise quote the single family.
  // Strip any quotes first so a stray quote can't produce a malformed token.
  const head = name.includes(",") ? name : `"${name.replace(/['"]/g, "")}"`;
  return `${head}, ${FALLBACK_CHAIN}`;
}

/**
 * Nerd Fonts are installed per machine and none ships in the app, so a phone
 * mirroring a desktop prompt usually has no font for its icon glyphs.
 */
export async function hasNerdFont(): Promise<boolean> {
  const found = await Promise.all(NERD_FONT_CANDIDATES.map(installed));
  return found.includes(true);
}

/**
 * The General code font for a style built once and never rebuilt, such as a
 * CodeMirror theme: the CSS variable follows a changed setting, and the
 * bundled chain stands in until a window has written it.
 */
export function codeFontStack(): string {
  return `var(--code-font-family, ${FALLBACK_CHAIN})`;
}

/**
 * The first installed Nerd Font, in the candidates' order, as a full stack;
 * the bundled chain when none is installed. Asked once per window.
 */
export function detectMonoFontFamily(): Promise<string> {
  if (detecting) return detecting;
  detecting = Promise.all(NERD_FONT_CANDIDATES.map(installed)).then((found) => {
    const first = NERD_FONT_CANDIDATES[found.indexOf(true)];
    const stack = first ? `"${first}", ${FALLBACK_CHAIN}` : FALLBACK_CHAIN;
    detected = stack;
    for (const fn of detectedListeners) fn();
    detectedListeners.clear();
    return stack;
  });
  return detecting;
}

/**
 * Whether a blank face can be resolved yet. A surface that draws with the
 * auto-detected face waits for this rather than drawing with a guess.
 */
export function useMonoFontDetected(): boolean {
  const [known, setKnown] = useState(detected !== null);
  useEffect(() => {
    if (known) return;
    let alive = true;
    const done = () => {
      if (alive) setKnown(true);
    };
    detectedListeners.add(done);
    void detectMonoFontFamily();
    // Settled between the render and this effect: its listeners already ran.
    if (detected !== null) done();
    return () => {
      alive = false;
      detectedListeners.delete(done);
    };
  }, [known]);
  return known;
}
