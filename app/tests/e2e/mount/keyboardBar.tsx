/**
 * The phone's bar above the keyboard, added to a page of the app that already
 * shows a real screen: the board's card or the settings. On the phone the
 * shell draws it (`MobileShell`); the phone build's own page needs a paired
 * desktop, so this draws the same bar beside the screen the spec opened.
 *
 * Served by Vite as source, as `terminalKeys.tsx` is.
 */
import { KeyboardBar } from "@/mobile/KeyboardKeysBar";
import { createRoot } from "react-dom/client";

export function mountKeyboardBar(): void {
  const host = document.createElement("div");
  host.setAttribute("data-testid", "keyboard-bar-host");
  document.body.append(host);
  createRoot(host).render(<KeyboardBar />);
}
