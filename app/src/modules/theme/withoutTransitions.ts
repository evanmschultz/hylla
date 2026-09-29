/** Marks the sheet, so a test and a reader can find it while it is in. */
export const THEME_SWAP_ATTR = "data-theme-swap";

/**
 * Runs a theme swap with every CSS transition off.
 *
 * Buttons transition their colours for hover. Left on during a swap, each one
 * animates from the old theme's colours to the new, and part-way a label is
 * the old theme's light text on the new theme's light fill: unreadable, and a
 * paused or captured frame keeps it that way. A swap is not an interaction,
 * so it lands at once.
 */
export function withoutTransitions(swap: () => void): void {
  const sheet = document.createElement("style");
  sheet.setAttribute(THEME_SWAP_ATTR, "");
  sheet.textContent = "*,*::before,*::after{transition:none!important}";
  document.head.appendChild(sheet);
  try {
    swap();
  } finally {
    // Reading a computed value makes the engine resolve the new colours now,
    // with transitions off; once resolved, nothing is left to animate.
    void window.getComputedStyle(document.body).color;
    setTimeout(() => sheet.remove(), 0);
  }
}
