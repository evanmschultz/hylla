import { invoke } from "@tauri-apps/api/core";

/**
 * Installed fonts, re-registered as web fonts for the terminal.
 *
 * WKWebView draws on a canvas that is not in the page with bundled and web
 * fonts only, never one the user installed. xterm's WebGL glyph atlas is such
 * a canvas: with an installed face set, every glyph was drawn in the next font
 * of the stack, in cells sized for the installed one. The face's own file,
 * registered with `FontFace`, is drawn on every canvas.
 *
 * It goes under a name of its own, so the editor and the rest of the page keep
 * the installed family with all its styles; only the terminal's stack names it.
 */

/** Families the page has without help: the bundled face and CSS generics. */
const PAGE_FAMILIES = new Set([
  "jetbrains mono",
  "monospace",
  "ui-monospace",
  "sans-serif",
  "serif",
  "system-ui",
]);

/** xterm's bold weight: `fontWeightBold` is left at its default. */
const BOLD = 700;

const loads = new Map<string, Promise<boolean>>();
const loaded = new Set<string>();

function aliasFor(family: string): string {
  return `Hylla terminal ${family}`;
}

/** A setting's weight as the number CSS matches on. */
function cssWeight(weight: string): number {
  if (weight === "bold") return BOLD;
  const n = Number(weight);
  return Number.isFinite(n) && n > 0 ? n : 400;
}

/** The weights a terminal draws at: its own, and bold. */
function weightsFor(weight: string): number[] {
  return [...new Set([cssWeight(weight), BOLD])];
}

/** The first family of a stack, unquoted, when the page may lack it. */
function installedHead(stack: string): string | null {
  const head = stack.split(",")[0]?.trim().replace(/['"]/g, "") ?? "";
  if (!head || PAGE_FAMILIES.has(head.toLowerCase())) return null;
  return head;
}

function describeRefusal(e: unknown): string {
  if (e && typeof e === "object" && "kind" in e) {
    const r = e as {
      kind: string;
      family?: string;
      path?: string;
      error?: string;
    };
    switch (r.kind) {
      case "not_installed":
        return `no installed font is named "${r.family}"`;
      case "collection":
        return `it is installed as a font collection (${r.path}), which cannot be loaded as one face`;
      case "read":
        return `its file ${r.path} could not be read: ${r.error}`;
      case "unsupported":
        return "this platform cannot look up installed fonts";
    }
  }
  return String(e);
}

function loadWeight(family: string, weight: number): Promise<boolean> {
  const key = `${family}\u0000${weight}`;
  const known = loads.get(key);
  if (known) return known;
  const load = invoke<ArrayBuffer>("installed_font_face", { family, weight })
    .then((bytes) =>
      new FontFace(aliasFor(family), bytes, {
        weight: String(weight),
        style: "normal",
      }).load(),
    )
    .then(
      (face) => {
        document.fonts.add(face);
        loaded.add(key);
        return true;
      },
      (e: unknown) => {
        console.warn(
          `[hylla-font] the terminal cannot draw "${family}" at ${weight} on its GPU renderer: ${describeRefusal(e)}`,
        );
        return false;
      },
    );
  loads.set(key, load);
  return load;
}

/**
 * Registers the installed face a terminal stack starts with, at the weights
 * the terminal draws. Resolves once each is loaded or refused; asked once per
 * family and weight.
 */
export async function loadTerminalFace(
  stack: string,
  weight: string,
): Promise<void> {
  const family = installedHead(stack);
  if (!family) return;
  await Promise.all(weightsFor(weight).map((w) => loadWeight(family, w)));
}

/**
 * The stack the terminal draws with: the registered face first once every
 * weight it needs has loaded, else the stack as declared.
 */
export function terminalStack(stack: string, weight: string): string {
  const family = installedHead(stack);
  if (!family) return stack;
  const ready = weightsFor(weight).every((w) =>
    loaded.has(`${family}\u0000${w}`),
  );
  return ready ? `"${aliasFor(family)}", ${stack}` : stack;
}
