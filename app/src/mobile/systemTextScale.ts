import { useEffect, useState } from "react";

/**
 * iOS body text at the default Text Size, in points. WebKit draws
 * `-apple-system-body` at the reader's chosen size, so that size over this one
 * is how much they asked text to grow.
 */
export const IOS_BODY_DEFAULT_PX = 17;

const PROBE_ATTR = "data-system-text-probe";

/** The reader's iOS text size over the default, from a probe drawn at it. */
export function readSystemTextScale(probe: HTMLElement): number {
  const px = Number.parseFloat(window.getComputedStyle(probe).fontSize);
  if (!Number.isFinite(px) || px <= 0) {
    throw new Error(
      `the iOS text size could not be read: the system body font resolved to "${window.getComputedStyle(probe).fontSize}"`,
    );
  }
  return px / IOS_BODY_DEFAULT_PX;
}

/**
 * The reader's iOS text size as a scale, kept current while the app is open.
 * A WKWebView's default font size never follows Dynamic Type; only the system
 * font keywords do. So a hidden element is drawn in `-apple-system-body`, read,
 * and watched: WebKit resizes it when Text Size changes.
 *
 * The probe's size must never come from the root size this feeds. An engine
 * without the keyword drops the whole `font` declaration, and an inherited
 * size would then shrink the root on every resize until text hits the engine's
 * floor. So the default body size is declared first: the keyword
 * overrides it where it exists, and elsewhere there is no Text Size to follow.
 */
export function useSystemTextScale(enabled: boolean): number {
  const [scale, setScale] = useState(1);
  useEffect(() => {
    if (!enabled) {
      setScale(1);
      return;
    }
    const probe = document.createElement("span");
    probe.setAttribute(PROBE_ATTR, "");
    probe.setAttribute("aria-hidden", "true");
    probe.textContent = "M";
    probe.style.cssText = `position:absolute;visibility:hidden;pointer-events:none;white-space:nowrap;font-size:${IOS_BODY_DEFAULT_PX}px;font:-apple-system-body;`;
    document.body.appendChild(probe);
    const read = () => {
      try {
        setScale(readSystemTextScale(probe));
      } catch (e) {
        // Text stays at its design size, which is readable; the cause is said.
        console.error("[hylla]", e);
      }
    };
    read();
    const watch = new ResizeObserver(read);
    watch.observe(probe);
    return () => {
      watch.disconnect();
      probe.remove();
    };
  }, [enabled]);
  return scale;
}
