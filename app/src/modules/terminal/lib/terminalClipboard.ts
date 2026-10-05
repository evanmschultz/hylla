import { isTauriRuntime } from "@/lib/hylla/transport";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";

/**
 * A desktop web view reads the clipboard only from inside its own paste event:
 * WKWebView refuses `navigator.clipboard.readText()` with NotAllowedError, and
 * WebKitGTK cannot see copies made in other apps. So the desktop app reads and
 * writes through the native plugin. The phone shell does not register the
 * plugin, so it stays on the web clipboard.
 */
function usesNativeClipboard(): boolean {
  return isTauriRuntime() && !isPhoneBuild();
}

/**
 * The plugin hands arboard's error to the page as its display text, so this
 * exact text is the only sign that the clipboard holds no text at all — an
 * image or a screenshot. That is not a failure: an empty paste is what lets a
 * program such as Claude Code fetch the image itself.
 */
export const NO_TEXT_ON_CLIPBOARD =
  "The clipboard contents were not available in the requested format or the clipboard is empty.";

/** A terminal paste, copy or file drop that did not reach its target. */
export type ClipboardFailure = {
  action: "paste" | "copy" | "drop";
  reason: string;
};

let failure: ClipboardFailure | null = null;
const listeners = new Set<() => void>();

function report(next: ClipboardFailure | null): void {
  failure = next;
  for (const l of listeners) l();
}

export function clipboardFailure(): ClipboardFailure | null {
  return failure;
}

export function subscribeClipboardFailure(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function dismissClipboardFailure(): void {
  report(null);
}

/** A dropped file's path did not reach the terminal: shown to the person. */
export function reportDropFailure(reason: string): void {
  report({ action: "drop", reason });
}

/** Text was read but did not reach the terminal: shown to the person. */
export function reportPasteFailure(reason: string): void {
  report({ action: "paste", reason });
}

/** A drop reached its terminal, so an earlier drop failure is stale. */
export function clearDropFailure(): void {
  if (failure?.action === "drop") report(null);
}

export function reasonOf(e: unknown): string {
  if (e instanceof Error) return e.message || e.name;
  return String(e);
}

/**
 * The clipboard's text: "" when it holds no text, null when the read failed.
 * A failure is shown to the person; the caller only skips the paste.
 */
export async function readTerminalClipboard(): Promise<string | null> {
  try {
    let text: string;
    if (usesNativeClipboard()) {
      const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
      try {
        text = await readText();
      } catch (e) {
        if (reasonOf(e) === NO_TEXT_ON_CLIPBOARD) text = "";
        else throw e;
      }
    } else {
      if (!navigator.clipboard) throw new Error("this view has no clipboard");
      text = await navigator.clipboard.readText();
    }
    if (failure?.action === "paste") report(null);
    return text;
  } catch (e) {
    report({ action: "paste", reason: reasonOf(e) });
    return null;
  }
}

/** Puts `text` on the clipboard; a failure is shown to the person. */
export async function writeTerminalClipboard(text: string): Promise<boolean> {
  try {
    if (usesNativeClipboard()) {
      const { writeText } = await import(
        "@tauri-apps/plugin-clipboard-manager"
      );
      await writeText(text);
    } else {
      if (!navigator.clipboard) throw new Error("this view has no clipboard");
      await navigator.clipboard.writeText(text);
    }
    if (failure?.action === "copy") report(null);
    return true;
  } catch (e) {
    report({ action: "copy", reason: reasonOf(e) });
    return false;
  }
}
