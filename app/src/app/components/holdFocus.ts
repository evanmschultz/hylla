/**
 * Focuses `el` and takes focus back if something else grabs it within `ms`.
 *
 * A terminal tab that becomes visible takes focus a few frames later
 * (`rendererPool` `scheduleUnhide`). When a user action both shows a terminal
 * AND means to land focus elsewhere, that late grab would win. The hold ends
 * at the user's next key or pointer press, so it never fights a deliberate move.
 */
export function holdFocus(el: HTMLElement | null, ms = 400): void {
  if (!el) return;
  el.focus({ preventScroll: true });
  const onFocusIn = (e: FocusEvent) => {
    if (!el.isConnected) return done();
    if (!el.contains(e.target as Node)) el.focus({ preventScroll: true });
  };
  const done = () => {
    window.clearTimeout(timer);
    document.removeEventListener("focusin", onFocusIn, true);
    window.removeEventListener("keydown", done, true);
    window.removeEventListener("pointerdown", done, true);
  };
  const timer = window.setTimeout(done, ms);
  document.addEventListener("focusin", onFocusIn, true);
  window.addEventListener("keydown", done, true);
  window.addEventListener("pointerdown", done, true);
}
