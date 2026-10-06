/**
 * Tauri's own boundary mock for `terminalEdit.tsx`, installed when this module
 * is evaluated: the terminal modules listen for desktop events as they load,
 * so the mock must stand before they are imported. The clipboard plugin is
 * answered from a private clipboard the spec fills; every other command
 * answers nothing, as a desktop with no shell for the leaf would.
 *
 * A desktop runtime has a current window too: the bar's "+" listens for files
 * dropped on it, and without the window's metadata that listen throws.
 */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";

declare global {
  interface Window {
    __clipboardText: string;
  }
}

window.__clipboardText = "";

mockWindows("main");

mockIPC((cmd, args) => {
  if (cmd === "plugin:clipboard-manager|read_text") {
    return window.__clipboardText;
  }
  if (cmd === "plugin:clipboard-manager|write_text") {
    window.__clipboardText = String((args as { text?: unknown }).text);
  }
  return null;
});
