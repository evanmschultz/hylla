// @vitest-environment jsdom

import type { Terminal } from "@xterm/xterm";
import { afterEach, describe, expect, it, vi } from "vitest";
import { installDomCharMeasure } from "./charMeasure";

/**
 * xterm's own char-size service, as 6.0.0 builds it: a strategy that measures
 * with canvas text metrics. Measured in the lane app's WKWebView for
 * "IosevkaTerm Nerd Font Mono" at 12px: canvas 7.2 px, a DOM span 6.0 px.
 */
function termWith(canvas: { width: number; height: number }) {
  const service = {
    width: 0,
    height: 0,
    _measureStrategy: { measure: () => canvas },
    measure() {
      const r = this._measureStrategy.measure();
      this.width = r.width;
      this.height = r.height;
    },
  };
  const term = {
    options: {
      fontFamily: '"IosevkaTerm Nerd Font Mono", monospace',
      fontSize: 12,
      fontWeight: "normal",
    },
    _core: { _charSizeService: service },
  };
  return { term: term as unknown as Terminal, service };
}

/** jsdom lays nothing out: the span's advance is what WebKit drew it at. */
function spanAdvance(px: number): void {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      const n = this.textContent?.length ?? 0;
      return { width: px * n, height: 18 } as DOMRect;
    },
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("the terminal's cell width", () => {
  it("is the advance the page draws the font at, not the canvas's guess", () => {
    spanAdvance(6);
    const { term, service } = termWith({ width: 7.2, height: 16 });
    installDomCharMeasure(term);
    expect(service.width).toBe(6);
    // The row height stays xterm's: a span's line box adds the font's gap.
    expect(service.height).toBe(16);
  });

  it("is measured again at the font a later change sets", () => {
    spanAdvance(6);
    const { term, service } = termWith({ width: 7.2, height: 16 });
    installDomCharMeasure(term);
    vi.restoreAllMocks();
    spanAdvance(9);
    term.options.fontSize = 18;
    service.measure();
    expect(service.width).toBe(9);
  });

  it("measures with the face, size and weight the terminal draws with", () => {
    const seen: string[] = [];
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
      function (this: HTMLElement) {
        seen.push(
          `${this.style.fontWeight}|${this.style.fontSize}|${this.style.fontFamily}`,
        );
        return { width: 6 * (this.textContent?.length ?? 0) } as DOMRect;
      },
    );
    const { term } = termWith({ width: 7.2, height: 16 });
    term.options.fontWeight = "300";
    installDomCharMeasure(term);
    expect(seen[seen.length - 1]).toBe(
      '300|12px|"IosevkaTerm Nerd Font Mono", monospace',
    );
  });

  it("keeps the canvas measure when the page cannot lay the span out", () => {
    spanAdvance(0);
    const { term, service } = termWith({ width: 7.2, height: 16 });
    installDomCharMeasure(term);
    expect(service.width).toBe(7.2);
  });

  it("fails loudly when xterm no longer has the service it hooks", () => {
    const term = { options: {}, _core: {} } as unknown as Terminal;
    expect(() => installDomCharMeasure(term)).toThrow(/char size/);
  });
});
