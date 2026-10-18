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
import { More } from "@/components/ui/fold-more";
import { useViewZoom } from "@/lib/useViewZoom";
import {
  FIND_ROOM_VAR,
  useOfferFinder,
} from "@/modules/editor/lib/cardFileView";
import {
  type CSSProperties,
  type MouseEvent,
  type ReactElement,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useMemo,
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
import { pdfFinder } from "./pdfFind";
import "./pdfView.css";

export const ZOOM_MIN = 0.5;
export const ZOOM_MAX = 5;
/** One press of a zoom button. */
export const ZOOM_STEP = 1.25;
/** Where a double tap zooms to from the width that fits. */
export const DOUBLE_TAP_ZOOM = 2.5;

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
          className="absolute inset-0 flex items-center justify-center text-body text-neutral-500"
        >
          {`Page ${n}`}
        </p>
      )}
      {drawn === "failed" && (
        <p
          role="alert"
          data-tone="error"
          className="absolute inset-0 flex items-center justify-center p-4 text-center text-body text-red-700"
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
  bare,
}: {
  doc: PdfDocument;
  first: PageSize;
  scroller: RefObject<HTMLElement | null>;
  controls: HTMLElement | null;
  bare: boolean;
}): ReactElement {
  const total = doc.pageCount;
  const root = useRef<HTMLDivElement>(null);
  const [viewWidth, setViewWidth] = useState(0);
  const [current, setCurrent] = useState(1);
  const [near, setNear] = useState<ReadonlySet<number>>(() => new Set([1]));
  // State, so the zoom gestures bind once the scrolling region exists.
  const [view, setView] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => setView(scroller.current), [scroller]);
  const { level: zoom, zoomTo, gestures } = useViewZoom(view, clampZoom);
  const gutter = bare ? 0 : GUTTER;

  // Find in this PDF, offered to the card file's controls around it.
  const finder = useMemo(() => pdfFinder(doc, () => root.current), [doc]);
  useOfferFinder(finder);
  // A page that draws, or draws again at a new zoom, gets fresh words: the
  // hits are marked on them again.
  useEffect(() => {
    const el = root.current;
    if (el === null || typeof MutationObserver === "undefined") return;
    const watch = new MutationObserver(() => finder.repaint());
    watch.observe(el, {
      subtree: true,
      attributes: true,
      attributeFilter: ["data-drawn"],
    });
    return () => {
      watch.disconnect();
      finder.clear();
    };
  }, [finder]);

  // As in any iOS viewer, a double tap zooms in on that point, and out again.
  // WebKit sends it as `dblclick` where the page itself does not zoom.
  const onDoubleClick = (e: MouseEvent) => {
    if (!bare || !view) return;
    const box = view.getBoundingClientRect();
    zoomTo(zoom > 1.01 ? 1 : DOUBLE_TAP_ZOOM, {
      x: e.clientX - box.left,
      y: e.clientY - box.top,
    });
  };
  // With no zoom buttons, a keyboard still zooms: + and - step, 0 fits, as
  // on a picture. Read on the region that scrolls, which takes the focus.
  const zoomed = useRef(zoom);
  zoomed.current = zoom;
  useEffect(() => {
    if (!bare || view === null) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const at = zoomed.current;
      if (e.key === "+" || e.key === "=") zoomTo(at * ZOOM_STEP);
      else if (e.key === "-") zoomTo(at / ZOOM_STEP);
      else if (e.key === "0") zoomTo(1);
      else return;
      e.preventDefault();
    };
    view.addEventListener("keydown", onKey);
    return () => view.removeEventListener("keydown", onKey);
  }, [bare, view, zoomTo]);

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
  const fit = Math.max(120, viewWidth - 2 * gutter);
  const pageWidth = fit * zoom;
  const drawWidth = fit * useRested(zoom, REDRAW_AFTER_MS);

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

  const percent = Math.round(zoom * 100);
  const atMin = zoom <= ZOOM_MIN;
  const atMax = zoom >= ZOOM_MAX;
  const control = "aria-disabled:opacity-50";
  const pageCount = (
    <p data-testid="pdf-page-count" className="text-body whitespace-nowrap">
      {`Page ${current} of ${total}`}
    </p>
  );
  // A card's file on the phone zooms by pinch and double tap alone (DL-677
  // item 2): its controls hold only where the reader is.
  const toolbar = bare ? (
    pageCount
  ) : (
    <>
      {pageCount}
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
          className="w-12 text-center text-label tabular-nums"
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
    // biome-ignore lint/a11y/noStaticElementInteractions: a double tap is the finger's zoom; the keyboard's is + - 0 on the region that scrolls (above)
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
      onDoubleClick={onDoubleClick}
      {...gestures}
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
            className={
              bare
                ? "flex items-center justify-center"
                : "flex flex-wrap items-center justify-between gap-1 border-b px-2 py-1"
            }
          >
            {toolbar}
          </div>,
          controls,
        )}
      <ol
        aria-label="Pages"
        className="m-0 flex list-none flex-col gap-2 p-2"
        // Bare, the first page starts below the phone's status bar and the
        // last ends above its home bar; between them the pages run edge to
        // edge.
        style={
          bare
            ? {
                paddingInline: 0,
                paddingTop: "var(--safe-top, 0px)",
                // Room under the last page for Find's bar while it is open,
                // so a hit there scrolls above it.
                paddingBottom: `calc(var(--safe-bottom, 0px) + var(${FIND_ROOM_VAR}, 0px))`,
              }
            : { paddingInline: GUTTER }
        }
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
  bare = false,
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
  /**
   * A card's file on the phone: pages edge to edge, no zoom buttons, and a
   * double tap zooms (DL-677 items 1 and 2).
   */
  bare?: boolean;
}): ReactElement {
  const opened = useOpened(data, engine);
  if (opened.kind === "loading") {
    return (
      // Where a picture's "Loading…" is: in the middle, clear of the edges.
      <p
        role="status"
        className="flex h-full items-center justify-center p-4 text-body text-muted-foreground"
      >
        Opening the PDF…
      </p>
    );
  }
  if (opened.kind === "failed") {
    return (
      <Alert variant="destructive" data-tone="error">
        <AlertTitle>Can't open this file</AlertTitle>
        <AlertDescription>
          <div>{PDF_PROBLEM[opened.problem]}</div>
          {opened.problem === "failed" && (
            <More title="More">{opened.detail}</More>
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
      bare={bare}
    />
  );
}
