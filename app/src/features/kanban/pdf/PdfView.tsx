/**
 * A PDF shown inside Hylla's own file viewer, on the desktop and the phone.
 *
 * The bytes are the linked file's, read through the same command as any
 * other attachment; nothing is written anywhere. Only pages near the part on
 * screen are drawn, and a page scrolled away gives its picture back, so a
 * long paper costs what is on screen, not its length.
 *
 * Zoom is relative to the width of the viewer: 100% always fits the page
 * across it. Buttons, a pinch and Ctrl-scroll all change the same number.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
  type ReactElement,
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import {
  openPdf,
  type PdfDocument,
  type PdfDrawing,
  type PdfEngine,
  PdfOpenError,
  type PdfProblem,
} from "./pdfEngine";
import "./pdfView.css";

export const ZOOM_MIN = 0.5;
export const ZOOM_MAX = 5;
/** One press of a zoom button. */
export const ZOOM_STEP = 1.25;

/** Space kept either side of a page at 100%. */
const GUTTER = 8;
/** How long zoom must rest before pages are drawn again at the new size. */
const REDRAW_AFTER_MS = 150;

export function clampZoom(level: number): number {
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, level));
}

/** What to say for each way a PDF can fail to open. */
export const PDF_PROBLEM: Record<PdfProblem, string> = {
  locked:
    "This PDF is locked with a password. Hylla cannot open locked PDFs yet.",
  "not-a-pdf": "This file is not a PDF Hylla can read. It may be damaged.",
  failed: "Hylla could not show this PDF.",
};

interface PageSize {
  width: number;
  height: number;
}

type Opened =
  | { kind: "loading" }
  | { kind: "ready"; doc: PdfDocument; first: PageSize }
  | { kind: "failed"; problem: PdfProblem; detail: string };

/** A point in the viewer, and where in the whole document it sits. */
interface Anchor {
  x: number;
  y: number;
  fx: number;
  fy: number;
}

function useOpened(data: ArrayBuffer, engine: PdfEngine): Opened {
  const [opened, setOpened] = useState<Opened>({ kind: "loading" });
  useEffect(() => {
    let live = true;
    let doc: PdfDocument | null = null;
    const fail = (e: unknown) => {
      if (!live) return;
      setOpened({
        kind: "failed",
        problem: e instanceof PdfOpenError ? e.problem : "failed",
        detail: e instanceof Error ? e.message : String(e),
      });
    };
    engine(data)
      .then(async (got) => {
        if (!live) {
          got.close();
          return;
        }
        doc = got;
        const first = await got.page(1);
        if (live) {
          setOpened({
            kind: "ready",
            doc: got,
            first: { width: first.width, height: first.height },
          });
        }
      })
      .catch(fail);
    return () => {
      live = false;
      doc?.close();
    };
  }, [data, engine]);
  return opened;
}

/** `value`, once it has stopped changing for `ms`. */
function useRested<T>(value: T, ms: number): T {
  const [rested, setRested] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setRested(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return rested;
}

/** A canvas holds its pixels until it is resized, even once off the page. */
function release(canvas: HTMLCanvasElement | null | undefined): void {
  if (!canvas) return;
  canvas.width = 0;
  canvas.height = 0;
}

type Drawn = "waiting" | "drawn" | "failed";

function PdfPage({
  doc,
  n,
  total,
  width,
  drawWidth,
  estimate,
  near,
}: {
  doc: PdfDocument;
  n: number;
  total: number;
  /** The page's width on screen now, in CSS pixels. */
  width: number;
  /** The width it is drawn for: `width`, once zoom has come to rest. */
  drawWidth: number;
  /** The size assumed until this page has been read. */
  estimate: PageSize;
  near: boolean;
}): ReactElement {
  const picture = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<PageSize | null>(null);
  const [drawn, setDrawn] = useState<Drawn>("waiting");
  const shape = size ?? estimate;

  useEffect(() => {
    const holder = picture.current;
    const words = text.current;
    if (!near || !holder || !words) return;
    let live = true;
    let drawing: PdfDrawing | null = null;
    // Drawn off the page and swapped in when whole, so a redraw at a new
    // zoom never blanks the page that is being read.
    const canvas = document.createElement("canvas");
    canvas.setAttribute("aria-hidden", "true");
    canvas.className = "block h-full w-full";
    doc
      .page(n)
      .then((page) => {
        if (!live) return;
        setSize({ width: page.width, height: page.height });
        drawing = page.draw(canvas, words, drawWidth / page.width);
        return drawing.done.then(() => {
          if (!live) return;
          const old = holder.querySelector("canvas");
          holder.replaceChildren(canvas);
          release(old);
          setDrawn("drawn");
        });
      })
      .catch(() => {
        if (live) setDrawn("failed");
      });
    return () => {
      live = false;
      drawing?.cancel();
      if (canvas.parentElement !== holder) release(canvas);
    };
  }, [doc, n, near, drawWidth]);

  // A page scrolled well away gives its picture and words back.
  useEffect(() => {
    if (near) return;
    release(picture.current?.querySelector("canvas"));
    picture.current?.replaceChildren();
    text.current?.replaceChildren();
    setDrawn("waiting");
  }, [near]);

  const style = {
    width,
    height: (width * shape.height) / shape.width,
    "--total-scale-factor": width / shape.width,
  } as CSSProperties;

  return (
    <li
      data-pdf-page={n}
      data-drawn={drawn}
      aria-label={`Page ${n} of ${total}`}
      style={style}
      className="relative mx-auto shrink-0 overflow-hidden bg-white shadow-sm ring-1 ring-border"
    >
      <div ref={picture} className="absolute inset-0" />
      <div ref={text} className="hylla-pdf-text" />
      {drawn === "waiting" && (
        <p
          aria-hidden="true"
          className="absolute inset-0 flex items-center justify-center text-sm text-neutral-500"
        >
          {`Page ${n}`}
        </p>
      )}
      {drawn === "failed" && (
        <p
          role="alert"
          data-tone="error"
          className="absolute inset-0 flex items-center justify-center p-4 text-center text-sm text-red-700"
        >
          {`Page ${n} could not be shown.`}
        </p>
      )}
    </li>
  );
}

function Pages({
  doc,
  first,
  scroller,
  controls,
}: {
  doc: PdfDocument;
  first: PageSize;
  scroller: RefObject<HTMLElement | null>;
  controls: HTMLElement | null;
}): ReactElement {
  const total = doc.pageCount;
  const root = useRef<HTMLDivElement>(null);
  const [viewWidth, setViewWidth] = useState(0);
  const [zoom, setZoom] = useState(1);
  const [current, setCurrent] = useState(1);
  const [near, setNear] = useState<ReadonlySet<number>>(() => new Set([1]));
  const anchor = useRef<Anchor | null>(null);
  const fingers = useRef(new Map<number, { x: number; y: number }>());
  /** The fingers' spread, and the zoom level, when a pinch began. */
  const pinch = useRef<{ distance: number; level: number } | null>(null);

  // The viewer's own width decides what 100% is.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const measure = () => setViewWidth(el.clientWidth);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [scroller]);

  // No page is laid out before the viewer's width is known: a guess would
  // draw every near page twice.
  const measured = viewWidth > 0;
  const fit = Math.max(120, viewWidth - 2 * GUTTER);
  const pageWidth = fit * zoom;
  const drawWidth = fit * useRested(zoom, REDRAW_AFTER_MS);
  /** Zoom as last asked for, ahead of the render that shows it. */
  const asked = useRef(1);

  /**
   * Changes zoom, keeping the point at (`x`, `y`) of the viewer in place: the
   * fingers' or the pointer's. A button has no point of its own; it keeps
   * the viewer's left edge, where a line is read from, and the middle of the
   * height, so the line being read stays in view with its start.
   */
  const zoomTo = useCallback(
    (next: number, at?: { x: number; y: number }) => {
      const el = scroller.current;
      const to = clampZoom(next);
      asked.current = to;
      if (el) {
        const x = at?.x ?? 0;
        const y = at?.y ?? el.clientHeight / 2;
        anchor.current = {
          x,
          y,
          fx: (el.scrollLeft + x) / Math.max(1, el.scrollWidth),
          fy: (el.scrollTop + y) / Math.max(1, el.scrollHeight),
        };
      }
      setZoom(to);
    },
    [scroller],
  );

  // After the pages take their new size, put the anchored point back.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs for each zoom, which is what moves the point
  useLayoutEffect(() => {
    const el = scroller.current;
    const a = anchor.current;
    anchor.current = null;
    if (!el || !a) return;
    el.scrollLeft = a.fx * el.scrollWidth - a.x;
    el.scrollTop = a.fy * el.scrollHeight - a.y;
  }, [zoom, scroller]);

  // Only pages within a screen or so of the part on show are drawn.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `total` and `measured` decide which page elements exist to watch
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const pages = Array.from(
      el.querySelectorAll<HTMLElement>("[data-pdf-page]"),
    );
    if (typeof IntersectionObserver === "undefined") {
      // Nothing can say which pages are near, so none is left blank.
      setNear(new Set(pages.map((p) => Number(p.dataset.pdfPage))));
      return;
    }
    const watch = new IntersectionObserver(
      (entries) => {
        setNear((was) => {
          const next = new Set(was);
          for (const entry of entries) {
            const n = Number((entry.target as HTMLElement).dataset.pdfPage);
            if (entry.isIntersecting) next.add(n);
            else next.delete(n);
          }
          return next;
        });
      },
      { root: scroller.current, rootMargin: "150% 0px" },
    );
    for (const page of pages) watch.observe(page);
    return () => watch.disconnect();
  }, [total, measured, scroller]);

  // The page count follows the page under the upper part of the viewer.
  useEffect(() => {
    const el = scroller.current;
    const list = root.current;
    if (!el || !list) return;
    let frame = 0;
    const read = () => {
      frame = 0;
      const line = el.getBoundingClientRect().top + el.clientHeight * 0.4;
      let at = 1;
      for (const page of list.querySelectorAll<HTMLElement>(
        "[data-pdf-page]",
      )) {
        if (page.getBoundingClientRect().top > line) break;
        at = Number(page.dataset.pdfPage);
      }
      setCurrent(at);
    };
    const onScroll = () => {
      if (frame === 0) frame = requestAnimationFrame(read);
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      el.removeEventListener("scroll", onScroll);
      if (frame !== 0) cancelAnimationFrame(frame);
    };
  }, [scroller]);

  // A trackpad pinch arrives as Ctrl-scroll. Not passive: left alone, it
  // would zoom the whole window instead of the file.
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      const box = el.getBoundingClientRect();
      zoomTo(asked.current * Math.exp(-e.deltaY * 0.01), {
        x: e.clientX - box.left,
        y: e.clientY - box.top,
      });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [scroller, zoomTo]);

  const spread = (): { distance: number; x: number; y: number } | null => {
    const [a, b] = [...fingers.current.values()];
    if (!a || !b) return null;
    const box = scroller.current?.getBoundingClientRect();
    return {
      distance: Math.hypot(a.x - b.x, a.y - b.y),
      x: (a.x + b.x) / 2 - (box?.left ?? 0),
      y: (a.y + b.y) / 2 - (box?.top ?? 0),
    };
  };
  const onPointerDown = (e: ReactPointerEvent) => {
    if (e.pointerType !== "touch") return;
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const now = fingers.current.size === 2 ? spread() : null;
    pinch.current = now ? { distance: now.distance, level: zoom } : null;
  };
  const onPointerMove = (e: ReactPointerEvent) => {
    if (!fingers.current.has(e.pointerId)) return;
    fingers.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
    const began = pinch.current;
    const now = began ? spread() : null;
    if (!began || !now || began.distance === 0) return;
    zoomTo(began.level * (now.distance / began.distance), now);
  };
  const onPointerEnd = (e: ReactPointerEvent) => {
    fingers.current.delete(e.pointerId);
    pinch.current = null;
  };

  const percent = Math.round(zoom * 100);
  const atMin = zoom <= ZOOM_MIN;
  const atMax = zoom >= ZOOM_MAX;
  const control = "aria-disabled:opacity-50";
  const toolbar = (
    <>
      <p
        data-testid="pdf-page-count"
        className="text-sm font-medium whitespace-nowrap"
      >
        {`Page ${current} of ${total}`}
      </p>
      <div className="flex items-center gap-1">
        {/* aria-disabled, not disabled, at a limit: a disabled control
            drops keyboard focus to the page. */}
        <Button
          variant="outline"
          size="icon-touch"
          aria-label="Zoom out"
          aria-disabled={atMin || undefined}
          className={control}
          onClick={() => !atMin && zoomTo(zoom / ZOOM_STEP)}
        >
          <span aria-hidden="true">−</span>
        </Button>
        <span
          data-testid="pdf-zoom"
          className="w-12 text-center text-sm tabular-nums"
        >
          {`${percent}%`}
        </span>
        <Button
          variant="outline"
          size="icon-touch"
          aria-label="Zoom in"
          aria-disabled={atMax || undefined}
          className={control}
          onClick={() => !atMax && zoomTo(zoom * ZOOM_STEP)}
        >
          <span aria-hidden="true">+</span>
        </Button>
        <Button
          variant="outline"
          size="touch"
          // Short on screen so the controls fit one row on a phone.
          aria-label="Fit width"
          aria-disabled={zoom === 1 || undefined}
          className={control}
          onClick={() => zoomTo(1)}
        >
          Fit
        </Button>
      </div>
    </>
  );

  return (
    <div
      ref={root}
      data-testid="attachment-pdf"
      data-zoom={percent}
      // One finger scrolls; two are ours, so the page never zooms the app.
      style={{
        touchAction: "pan-x pan-y",
        minWidth: "100%",
        width: "max-content",
      }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
    >
      {/* Outside the scrolling region. Held to its top instead, the controls
          miss a row at the edge whenever the dialog sits on a part pixel,
          and the page shows in that row. */}
      {controls !== null &&
        createPortal(
          <div
            role="toolbar"
            aria-label="PDF controls"
            // Inset from the sides: the pane it sits in clips at a rounded
            // edge, which cut the last control off a phone's row.
            className="flex flex-wrap items-center justify-between gap-1 border-b px-2 py-1"
          >
            {toolbar}
          </div>,
          controls,
        )}
      <ol
        aria-label="Pages"
        className="m-0 flex list-none flex-col gap-2 p-2"
        style={{ paddingInline: GUTTER }}
      >
        {Array.from({ length: measured ? total : 0 }, (_, i) => i + 1).map(
          (n) => (
            <PdfPage
              key={n}
              doc={doc}
              n={n}
              total={total}
              width={pageWidth}
              drawWidth={drawWidth}
              estimate={first}
              near={near.has(n)}
            />
          ),
        )}
      </ol>
    </div>
  );
}

export function PdfView({
  data,
  scroller,
  controls,
  engine = openPdf,
}: {
  /** The linked file's bytes, as the attachment read returned them. */
  data: ArrayBuffer;
  /** The viewer's scrolling region: what pages are measured against. */
  scroller: RefObject<HTMLElement | null>;
  /**
   * Where the page count and zoom buttons go: an element outside the
   * scrolling region, so no page can ever show above or under them.
   */
  controls: HTMLElement | null;
  /** The PDF engine; a test passes its own. */
  engine?: PdfEngine;
}): ReactElement {
  const opened = useOpened(data, engine);
  if (opened.kind === "loading") {
    return <p role="status">Opening the PDF…</p>;
  }
  if (opened.kind === "failed") {
    return (
      <Alert variant="destructive" data-tone="error">
        <AlertTitle>Can't open this file</AlertTitle>
        <AlertDescription>
          <div>{PDF_PROBLEM[opened.problem]}</div>
          {opened.problem === "failed" && (
            <details className="mt-1">
              <summary className="cursor-pointer underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-ring">
                More
              </summary>
              <div className="mt-1 break-all">{opened.detail}</div>
            </details>
          )}
        </AlertDescription>
      </Alert>
    );
  }
  return (
    <Pages
      doc={opened.doc}
      first={opened.first}
      scroller={scroller}
      controls={controls}
    />
  );
}
