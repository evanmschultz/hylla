import type { Terminal } from "@xterm/xterm";

/** Enough glyphs that a fraction of a pixel per glyph shows in the total. */
const REPEAT = 32;

type Measured = { width: number; height: number };
type Strategy = { measure(): Readonly<Measured> };
type CharSizeService = { _measureStrategy?: Strategy; measure(): void };

let span: HTMLSpanElement | null = null;

/**
 * One span for every terminal, kept in the page's flow so it always lays out:
 * one inside a parked terminal is under `display: none` and measures nothing.
 */
function measureSpan(): HTMLSpanElement {
  if (span?.isConnected) return span;
  span = document.createElement("span");
  span.setAttribute("aria-hidden", "true");
  span.setAttribute("data-hylla-char-measure", "");
  span.style.cssText =
    "position:fixed;left:-99999px;top:0;visibility:hidden;white-space:pre;font-kerning:none;font-variant-ligatures:none;";
  span.textContent = "W".repeat(REPEAT);
  document.body.appendChild(span);
  return span;
}

/**
 * Sizes a terminal's cell by the advance the page draws its font at. xterm
 * 6.0.0 measures with canvas text metrics, and WKWebView's canvas does not
 * resolve a font the user installed: measured in the app for "IosevkaTerm Nerd
 * Font Mono" at 12px, canvas 7.2 px against the 6.0 px the page draws, so
 * every glyph sat in a cell a fifth too wide. The row height stays xterm's,
 * since a span's line box adds the font's line gap to it.
 *
 * Reaches into xterm's char-size service, which has no public hook; a version
 * without one throws here rather than silently measuring wrong again.
 */
export function installDomCharMeasure(term: Terminal): void {
  const service = (
    term as unknown as { _core?: { _charSizeService?: CharSizeService } }
  )._core?._charSizeService;
  const canvas = service?._measureStrategy;
  if (!service || typeof canvas?.measure !== "function") {
    throw new Error(
      "xterm's char size service has no measure strategy to replace; the terminal cell cannot be sized from the page",
    );
  }
  const dom: Strategy & { dom: true } = {
    dom: true,
    measure() {
      const base = canvas.measure();
      const el = measureSpan();
      const o = term.options;
      el.style.fontFamily = o.fontFamily ?? "";
      el.style.fontSize = `${o.fontSize}px`;
      el.style.fontWeight = String(o.fontWeight ?? "normal");
      const width = el.getBoundingClientRect().width / REPEAT;
      // Nothing laid out (a hidden document): xterm's own measure stands.
      if (!(width > 0)) return base;
      return { width, height: base.height };
    },
  };
  service._measureStrategy = dom;
  service.measure();
}
