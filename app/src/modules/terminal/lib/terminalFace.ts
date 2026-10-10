import { weightNumber } from "@/modules/settings/fontSettings";
import { invoke } from "@tauri-apps/api/core";

/**
 * Installed fonts, re-registered as web fonts for the terminal.
 *
 * WKWebView draws on a canvas that is not in the page with bundled, web and
 * system fonts only, never one the user installed. xterm's WebGL glyph atlas
 * is such a canvas: with an installed face set, every glyph was drawn in the
 * next font of the stack, in cells sized for the installed one. The face's
 * own file, registered with `FontFace`, is drawn on every canvas.
 *
 * The host finds the font by any name the person typed and answers with its
 * own family name, so every spelling lands on one registered face. That face
 * goes under a name of its own, so the editor and the rest of the page keep
 * the installed family with all its styles; only the terminal's stack names it.
 *
 * A font that cannot be loaded is said on screen, never only in a log: the
 * terminal then draws with a fallback, and the person has to know why.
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

/** The lightest weight `fonts.rs` counts as a bold face. */
const BOLD_FROM = 600;

/** What the host says a typed name means (`fonts.rs`, `InstalledFamily`). */
type Installed = { family: string; system: boolean; bold: boolean };

type Lookup = { ok: true; found: Installed } | { ok: false; reason: string };

/** Why the terminal cannot draw the font it was given. */
export type TerminalFontRefusal = { font: string; reason: string };

const lookups = new Map<string, Promise<Lookup>>();
/** Typed name → the host's family, once found: the stack is built in sync. */
const familyOf = new Map<string, Installed>();
const loads = new Map<string, Promise<string | null>>();
const loaded = new Set<string>();

let refusal: TerminalFontRefusal | null = null;
let dismissedFont: string | null = null;
let latest = 0;
const listeners = new Set<() => void>();

function aliasFor(family: string): string {
  return `Hylla terminal ${family}`;
}

/**
 * The weights to register the family's faces at: the terminal's own and its
 * bold, the one xterm draws bold cells at (`fontWeightBold`). The host answers
 * each with the family's nearest face, so a bold heavier than the family has
 * draws its heaviest. A family with no bold face is registered once, below
 * bold, so WebKit draws bold itself: the regular face registered as bold is
 * drawn as it is.
 */
function weightsFor(weight: string, bold: string, found: Installed): number[] {
  const own = weightNumber(weight);
  if (!found.bold) return [own >= BOLD_FROM ? 400 : own];
  return [...new Set([own, weightNumber(bold)])];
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
      case "font_list":
        return "the list of installed fonts could not be read";
      case "unsupported":
        return "this platform cannot look up installed fonts";
    }
  }
  return String(e);
}

/**
 * The host's answer for a typed name. A found font is asked once; a refusal
 * is asked again next time, since the person may install the font meanwhile.
 */
function lookUp(name: string): Promise<Lookup> {
  const known = lookups.get(name);
  if (known) return known;
  const lookup = invoke<Installed>("installed_font_family", { name }).then(
    (found): Lookup => {
      familyOf.set(name, found);
      return { ok: true, found };
    },
    (e: unknown): Lookup => {
      lookups.delete(name);
      return { ok: false, reason: describeRefusal(e) };
    },
  );
  lookups.set(name, lookup);
  return lookup;
}

/** Registers one weight of a family; the reason when it could not be. */
function loadWeight(family: string, weight: number): Promise<string | null> {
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
        return null;
      },
      (e: unknown) => {
        loads.delete(key);
        return describeRefusal(e);
      },
    );
  loads.set(key, load);
  return load;
}

function setRefusal(next: TerminalFontRefusal | null): void {
  if (next?.font !== dismissedFont) dismissedFont = null;
  const shown = next && next.font !== dismissedFont ? next : null;
  if (shown?.font === refusal?.font && shown?.reason === refusal?.reason) {
    return;
  }
  refusal = shown;
  for (const fn of listeners) fn();
}

/**
 * Registers the installed face a terminal stack starts with, at the weights
 * the terminal draws. Resolves once each is loaded or refused, and leaves the
 * refusal, if any, for `terminalFontRefusal`.
 */
export async function loadTerminalFace(
  stack: string,
  weight: string,
  bold: string,
): Promise<void> {
  const call = ++latest;
  const head = installedHead(stack);
  if (!head) {
    setRefusal(null);
    return;
  }
  const lookup = await lookUp(head);
  let reason: string | null = lookup.ok ? null : lookup.reason;
  if (lookup.ok && !lookup.found.system) {
    const failed = await Promise.all(
      weightsFor(weight, bold, lookup.found).map((w) =>
        loadWeight(lookup.found.family, w),
      ),
    );
    reason = failed.find((r) => r !== null) ?? null;
  }
  // A later font change has its own answer coming.
  if (call !== latest) return;
  setRefusal(reason === null ? null : { font: head, reason });
}

/**
 * The stack the terminal draws with: the registered face first once every
 * weight it needs has loaded, else the stack as declared.
 */
export function terminalStack(
  stack: string,
  weight: string,
  bold: string,
): string {
  const head = installedHead(stack);
  const found = head ? familyOf.get(head) : undefined;
  if (!found || found.system) return stack;
  const ready = weightsFor(weight, bold, found).every((w) =>
    loaded.has(`${found.family}\u0000${w}`),
  );
  return ready ? `"${aliasFor(found.family)}", ${stack}` : stack;
}

/**
 * Why a font stack's first font cannot be drawn by the terminal, or null when
 * it can. Asks the host only: Settings says so beside the field without
 * loading the face into its own window.
 */
export async function terminalFontProblem(
  stack: string,
): Promise<string | null> {
  const head = installedHead(stack);
  if (!head) return null;
  const lookup = await lookUp(head);
  return lookup.ok ? null : lookup.reason;
}

/** Why the terminal's font is not drawn, while that is so and not dismissed. */
export function terminalFontRefusal(): TerminalFontRefusal | null {
  return refusal;
}

export function subscribeTerminalFontRefusal(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** Hides the refusal until the terminal font changes. */
export function dismissTerminalFontRefusal(): void {
  if (!refusal) return;
  dismissedFont = refusal.font;
  refusal = null;
  for (const fn of listeners) fn();
}
