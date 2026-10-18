// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { type ReactElement, StrictMode, useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clampZoom,
  DOUBLE_TAP_ZOOM,
  PDF_PROBLEM,
  PdfView,
  ZOOM_MAX,
  ZOOM_MIN,
} from "./PdfView";
import {
  outputScale,
  type PdfDocument,
  type PdfEngine,
  PdfOpenError,
} from "./pdfEngine";

const DATA = new TextEncoder().encode("%PDF-1.7").buffer as ArrayBuffer;

/** What the fake engine was asked to do, in order. */
interface Calls {
  draws: { page: number; scale: number }[];
  cancels: number[];
  closed: number;
}

function fakeDocument(
  pageCount: number,
  calls: Calls,
  failing: number[] = [],
): PdfDocument {
  return {
    pageCount,
    page: async (n) => ({
      width: 600,
      height: 800,
      draw: (_canvas, text, scale) => {
        calls.draws.push({ page: n, scale });
        text.textContent = `words of page ${n}`;
        return {
          done: failing.includes(n)
            ? Promise.reject(new Error("bad page"))
            : Promise.resolve(),
          cancel: () => calls.cancels.push(n),
        };
      },
    }),
    // The same words the drawn page lays out, as one run.
    text: async (n) => [`words of page ${n}`],
    close: () => {
      calls.closed += 1;
    },
  };
}

function newCalls(): Calls {
  return { draws: [], cancels: [], closed: 0 };
}

/** The viewer's scrolling region around the PDF, as the dialog provides it. */
function Host({
  engine,
  bare = false,
}: {
  engine: PdfEngine;
  bare?: boolean;
}): ReactElement {
  const scroller = useRef<HTMLElement>(null);
  const [controls, setControls] = useState<HTMLElement | null>(null);
  return (
    <>
      <div ref={setControls} data-testid="controls" />
      <section ref={scroller} data-testid="scroller">
        <PdfView
          data={DATA}
          scroller={scroller}
          controls={controls}
          engine={engine}
          bare={bare}
        />
      </section>
    </>
  );
}

// jsdom lays nothing out, so the tests say which pages are near the part on
// screen, exactly as the browser's observer would.
let observed: (entries: Partial<IntersectionObserverEntry>[]) => void;
let observerOptions: IntersectionObserverInit | undefined;
const watched: Element[] = [];

beforeEach(() => {
  watched.length = 0;
  vi.stubGlobal(
    "IntersectionObserver",
    class {
      constructor(
        callback: (entries: Partial<IntersectionObserverEntry>[]) => void,
        options?: IntersectionObserverInit,
      ) {
        observed = callback;
        observerOptions = options;
      }
      observe(el: Element) {
        watched.push(el);
      }
      disconnect() {}
    },
  );
  // 600 CSS pixels of page once the gutters are taken off: scale 1 at 100%.
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(616);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

function page(n: number): HTMLElement {
  const el = document.querySelector<HTMLElement>(`[data-pdf-page="${n}"]`);
  if (!el) throw new Error(`no page ${n}`);
  return el;
}

async function scrollNear(n: number, near: boolean) {
  await act(async () => {
    observed([{ target: page(n), isIntersecting: near }]);
  });
}

async function open(engine: PdfEngine) {
  await act(async () => {
    render(<Host engine={engine} />);
  });
}

describe("PdfView", () => {
  it("says it is opening, then shows the page count and every page's place", async () => {
    const calls = newCalls();
    let ready!: (doc: PdfDocument) => void;
    const engine: PdfEngine = () =>
      new Promise((resolve) => {
        ready = resolve;
      });
    await open(engine);
    expect(screen.getByRole("status").textContent).toBe("Opening the PDF…");

    await act(async () => ready(fakeDocument(12, calls)));

    expect({
      count: screen.getByTestId("pdf-page-count").textContent,
      pages: screen.getAllByRole("listitem").length,
      first: page(1).getAttribute("aria-label"),
      last: page(12).getAttribute("aria-label"),
      toolbar: screen.getByRole("toolbar").getAttribute("aria-label"),
      // The controls are outside the region that scrolls, so no page can
      // show above them.
      controlsOutside: [
        screen.getByTestId("controls").contains(screen.getByRole("toolbar")),
        screen.getByTestId("scroller").contains(screen.getByRole("toolbar")),
      ],
      // Every page holds its place before it is drawn, at the page's shape.
      held: [page(12).style.width, page(12).style.height],
    }).toEqual({
      controlsOutside: [true, false],
      count: "Page 1 of 12",
      pages: 12,
      first: "Page 1 of 12",
      last: "Page 12 of 12",
      toolbar: "PDF controls",
      held: ["600px", "800px"],
    });
  });

  it("draws only the pages near the part on screen, and gives a page back once it is far", async () => {
    const calls = newCalls();
    await open(async () => fakeDocument(40, calls));

    // Every page is watched, against the viewer's own scrolling region.
    expect({
      watched: watched.length,
      root: observerOptions?.root === screen.getByTestId("scroller"),
    }).toEqual({ watched: 40, root: true });
    expect(calls.draws).toEqual([{ page: 1, scale: 1 }]);
    expect(page(1).dataset.drawn).toBe("drawn");
    expect(page(30).dataset.drawn).toBe("waiting");
    expect(page(30).querySelector("canvas")).toBeNull();

    await scrollNear(30, true);
    expect(calls.draws).toEqual([
      { page: 1, scale: 1 },
      { page: 30, scale: 1 },
    ]);
    expect({
      drawn: page(30).dataset.drawn,
      canvas: page(30).querySelector("canvas")?.getAttribute("aria-hidden"),
      words: page(30).querySelector(".hylla-pdf-text")?.textContent,
    }).toEqual({ drawn: "drawn", canvas: "true", words: "words of page 30" });

    await scrollNear(1, false);
    expect({
      drawn: page(1).dataset.drawn,
      canvas: page(1).querySelector("canvas"),
      words: page(1).querySelector(".hylla-pdf-text")?.textContent,
    }).toEqual({ drawn: "waiting", canvas: null, words: "" });
  });

  it("zooms from the buttons, redraws once zoom rests, and stops at the limits", async () => {
    vi.useFakeTimers();
    const calls = newCalls();
    await open(async () => fakeDocument(2, calls));
    const zoomIn = screen.getByRole("button", { name: "Zoom in" });
    const zoomOut = screen.getByRole("button", { name: "Zoom out" });
    const fit = screen.getByRole("button", { name: "Fit width" });
    expect(fit.getAttribute("aria-disabled")).toBe("true");

    fireEvent.click(zoomIn);
    // The page is larger at once; it is drawn again only when zoom rests.
    expect({
      zoom: screen.getByTestId("pdf-zoom").textContent,
      width: page(1).style.width,
      draws: calls.draws.length,
    }).toEqual({ zoom: "125%", width: "750px", draws: 1 });
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    expect(calls.draws).toEqual([
      { page: 1, scale: 1 },
      { page: 1, scale: 1.25 },
    ]);

    for (let i = 0; i < 20; i++) fireEvent.click(zoomIn);
    expect({
      zoom: screen.getByTestId("pdf-zoom").textContent,
      limit: zoomIn.getAttribute("aria-disabled"),
    }).toEqual({ zoom: `${ZOOM_MAX * 100}%`, limit: "true" });
    for (let i = 0; i < 40; i++) fireEvent.click(zoomOut);
    expect({
      zoom: screen.getByTestId("pdf-zoom").textContent,
      limit: zoomOut.getAttribute("aria-disabled"),
    }).toEqual({ zoom: `${ZOOM_MIN * 100}%`, limit: "true" });

    fireEvent.click(fit);
    expect(screen.getByTestId("pdf-zoom").textContent).toBe("100%");
    expect(page(1).style.width).toBe("600px");
  });

  it("as a card's file on the phone: pages edge to edge, no zoom buttons, the page count in the controls, and a double tap zooms (DL-677)", async () => {
    const calls = newCalls();
    await act(async () => {
      render(<Host engine={async () => fakeDocument(2, calls)} bare />);
    });
    for (const name of ["Zoom in", "Zoom out", "Fit width"]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }
    expect(screen.queryByTestId("pdf-zoom")).toBeNull();
    expect(
      screen
        .getByTestId("controls")
        .contains(screen.getByTestId("pdf-page-count")),
    ).toBe(true);
    // No gutter: the page is as wide as the view, 616 here.
    expect(page(1).style.width).toBe("616px");
    const pdf = screen.getByTestId("attachment-pdf");
    fireEvent.doubleClick(pdf, { clientX: 300, clientY: 300 });
    expect(page(1).style.width).toBe(`${616 * DOUBLE_TAP_ZOOM}px`);
    fireEvent.doubleClick(pdf, { clientX: 300, clientY: 300 });
    expect(page(1).style.width).toBe("616px");
  });

  it("a double click on the desktop's PDF leaves zoom to its buttons", async () => {
    const calls = newCalls();
    await open(async () => fakeDocument(2, calls));
    fireEvent.doubleClick(screen.getByTestId("attachment-pdf"));
    expect(screen.getByTestId("pdf-zoom").textContent).toBe("100%");
  });

  it("zooms with a two-finger pinch, and one finger alone changes nothing", async () => {
    const calls = newCalls();
    await open(async () => fakeDocument(2, calls));
    const pdf = screen.getByTestId("attachment-pdf");
    const touch = (type: string, pointerId: number, x: number, y: number) => {
      const e = new Event(type, { bubbles: true });
      Object.assign(e, {
        pointerId,
        pointerType: "touch",
        clientX: x,
        clientY: y,
      });
      fireEvent(pdf, e);
    };

    touch("pointerdown", 1, 100, 300);
    touch("pointermove", 1, 60, 300);
    expect(screen.getByTestId("pdf-zoom").textContent).toBe("100%");

    touch("pointerdown", 2, 160, 300);
    // Fingers 100 apart move to 200 apart: twice the size.
    touch("pointermove", 2, 260, 300);
    expect(screen.getByTestId("pdf-zoom").textContent).toBe("200%");
    expect(page(1).style.width).toBe("1200px");

    touch("pointerup", 2, 260, 300);
    touch("pointermove", 1, 0, 300);
    expect(screen.getByTestId("pdf-zoom").textContent).toBe("200%");
    // The app itself must not zoom under the fingers.
    expect(pdf.style.touchAction).toBe("pan-x pan-y");
  });

  it("zooms on Ctrl-scroll, and leaves a plain scroll to scroll", async () => {
    const calls = newCalls();
    await open(async () => fakeDocument(2, calls));
    const scroller = screen.getByTestId("scroller");

    const plain = new WheelEvent("wheel", { deltaY: -50, cancelable: true });
    act(() => {
      scroller.dispatchEvent(plain);
    });
    expect({
      zoom: screen.getByTestId("pdf-zoom").textContent,
      taken: plain.defaultPrevented,
    }).toEqual({ zoom: "100%", taken: false });

    const pinch = new WheelEvent("wheel", {
      deltaY: -50,
      ctrlKey: true,
      cancelable: true,
    });
    act(() => {
      scroller.dispatchEvent(pinch);
    });
    expect({
      zoom: screen.getByTestId("pdf-zoom").textContent,
      taken: pinch.defaultPrevented,
    }).toEqual({ zoom: "165%", taken: true });
  });

  it.each([
    ["locked", PDF_PROBLEM.locked],
    ["not-a-pdf", PDF_PROBLEM["not-a-pdf"]],
    ["failed", PDF_PROBLEM.failed],
  ] as const)("says why a PDF that is %s cannot be opened", async (problem, words) => {
    await open(async () => {
      throw new PdfOpenError(problem, "engine words");
    });
    const alert = screen.getByRole("alert");
    expect({
      tone: alert.getAttribute("data-tone"),
      says: alert.textContent?.includes(words),
      pdf: screen.queryByTestId("attachment-pdf"),
    }).toEqual({ tone: "error", says: true, pdf: null });
  });

  it("says which page could not be shown, and still shows the others", async () => {
    const calls = newCalls();
    await open(async () => fakeDocument(3, calls, [2]));
    await scrollNear(2, true);
    await scrollNear(3, true);

    const alert = screen.getByRole("alert");
    expect({
      says: alert.textContent,
      tone: alert.getAttribute("data-tone"),
      inPage: page(2).contains(alert),
      third: page(3).dataset.drawn,
    }).toEqual({
      says: "Page 2 could not be shown.",
      tone: "error",
      inPage: true,
      third: "drawn",
    });
  });

  it("closes the file when the viewer goes, once per open, under StrictMode too", async () => {
    const calls = newCalls();
    const engine = vi.fn(async () => fakeDocument(2, calls));
    let view!: ReturnType<typeof render>;
    await act(async () => {
      view = render(
        <StrictMode>
          <Host engine={engine} />
        </StrictMode>,
      );
    });
    expect(screen.getByTestId("pdf-page-count").textContent).toBe(
      "Page 1 of 2",
    );
    const opens = engine.mock.calls.length;
    await act(async () => view.unmount());
    expect(calls.closed).toBe(opens);
  });
});

describe("PDF sizing", () => {
  it("keeps zoom inside its limits", () => {
    expect([clampZoom(0.01), clampZoom(1.5), clampZoom(99)]).toEqual([
      ZOOM_MIN,
      1.5,
      ZOOM_MAX,
    ]);
  });

  it("draws at the screen's density until a page would outgrow a canvas", () => {
    expect(outputScale(600, 800, 3)).toBe(3);
    expect(outputScale(600, 800, 0.5)).toBe(1);
    // 6000 x 8000 CSS pixels cannot be drawn at 3x: the canvas would be
    // larger than a phone allows, and a phone shows that blank.
    const capped = outputScale(6000, 8000, 3);
    expect(capped).toBeLessThan(1);
    expect(6000 * capped * 8000 * capped).toBeLessThanOrEqual(4096 * 4096 + 1);
  });
});
