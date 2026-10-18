/**
 * The one place that touches pdf.js.
 *
 * The viewer sees a small interface, so a test can stand in for the engine
 * and nothing else in the app depends on pdf.js's shape. pdf.js itself loads
 * on the first PDF opened: it is large, and most cards link no PDF.
 *
 * A PDF is untrusted content, so the engine is held to what the page's CSP
 * already admits: no `eval`, no WebAssembly built from the file's contents
 * (`useWasm: false`), no scripts from the PDF, no network. Its worker and data
 * files come from the app's own bundle.
 */

import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

/** A draw in progress; `cancel` stops it and `done` then settles quietly. */
export interface PdfDrawing {
  done: Promise<void>;
  cancel(): void;
}

export interface PdfPageView {
  /** The page's size in CSS pixels at scale 1. */
  width: number;
  height: number;
  /**
   * Paints the page into `canvas` and its words into `text`, both at `scale`.
   * The words sit over the picture, invisible, so they can be selected and a
   * screen reader can read them. `text` sizes its words from the CSS variable
   * `--total-scale-factor`, which the caller keeps at the scale on screen.
   */
  draw(canvas: HTMLCanvasElement, text: HTMLElement, scale: number): PdfDrawing;
}

export interface PdfDocument {
  pageCount: number;
  /** Page `n`, counted from 1. */
  page(n: number): Promise<PdfPageView>;
  /**
   * Page `n`'s runs of text, in the order its text layer lays them out: one
   * entry per run, so a search counts on a page that is not drawn the same
   * hits it then marks in the drawn words.
   */
  text(n: number): Promise<string[]>;
  /** Stops the worker's work for this file and frees what it holds. */
  close(): void;
}

/** Why a file could not be opened as a PDF. */
export type PdfProblem = "locked" | "not-a-pdf" | "failed";

export class PdfOpenError extends Error {
  constructor(
    readonly problem: PdfProblem,
    message: string,
  ) {
    super(message);
    this.name = "PdfOpenError";
  }
}

export type PdfEngine = (data: ArrayBuffer) => Promise<PdfDocument>;

/**
 * The most pixels one page's canvas may hold. iOS refuses a canvas above
 * this, and shows it blank rather than failing, so a deep zoom on a phone
 * draws at a lower density instead.
 */
const MAX_CANVAS_PIXELS = 4096 * 4096;

/** Device pixels per CSS pixel for a page `width` by `height` CSS pixels. */
export function outputScale(
  width: number,
  height: number,
  devicePixelRatio: number,
): number {
  const wanted = Math.max(1, devicePixelRatio);
  const most = Math.sqrt(MAX_CANVAS_PIXELS / Math.max(1, width * height));
  return Math.min(wanted, most);
}

/** Where the bundle serves pdf.js's data files; see `pdfjsData` in the Vite config. */
function dataUrl(folder: string): string {
  return new URL(
    `${import.meta.env.BASE_URL}pdfjs/${folder}/`,
    window.location.href,
  ).href;
}

export const openPdf: PdfEngine = async (data) => {
  const pdfjs = await import("pdfjs-dist");
  pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
  const task = pdfjs.getDocument({
    // pdf.js hands the bytes it is given to its worker and empties the
    // original, so it gets its own copy: the same bytes open again on a
    // second mount.
    data: new Uint8Array(data.slice(0)),
    useWasm: false,
    enableXfa: false,
    // A font the PDF leaves out is drawn with the device's own: the only
    // free stand-in pdf.js carries for Helvetica is GPL, which Hylla does not
    // ship. Symbol and Dingbats have no device font, so those two come from
    // the Foxit fonts in the bundle.
    useSystemFonts: true,
    cMapUrl: dataUrl("cmaps"),
    cMapPacked: true,
    standardFontDataUrl: dataUrl("standard_fonts"),
    wasmUrl: dataUrl("wasm"),
  });
  let doc: Awaited<typeof task.promise>;
  try {
    doc = await task.promise;
  } catch (e) {
    void task.destroy();
    const message = e instanceof Error ? e.message : String(e);
    if (e instanceof pdfjs.PasswordException) {
      throw new PdfOpenError("locked", message);
    }
    if (e instanceof pdfjs.InvalidPDFException) {
      throw new PdfOpenError("not-a-pdf", message);
    }
    throw new PdfOpenError("failed", message);
  }
  return {
    pageCount: doc.numPages,
    async page(n) {
      const page = await doc.getPage(n);
      const base = page.getViewport({ scale: 1 });
      return {
        width: base.width,
        height: base.height,
        draw(canvas, text, scale) {
          const viewport = page.getViewport({ scale });
          const ratio = outputScale(
            viewport.width,
            viewport.height,
            window.devicePixelRatio || 1,
          );
          canvas.width = Math.floor(viewport.width * ratio);
          canvas.height = Math.floor(viewport.height * ratio);
          const render = page.render({
            canvas,
            viewport,
            transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0],
          });
          text.replaceChildren();
          const words = new pdfjs.TextLayer({
            textContentSource: page.streamTextContent(),
            container: text,
            viewport,
          });
          let cancelled = false;
          const done = Promise.all([render.promise, words.render()]).then(
            () => {},
            (e: unknown) => {
              // A cancelled draw rejects; only a real failure is the caller's.
              if (!cancelled) throw e;
            },
          );
          return {
            done,
            cancel() {
              cancelled = true;
              render.cancel();
              words.cancel();
            },
          };
        },
      };
    },
    async text(n) {
      const page = await doc.getPage(n);
      const content = await page.getTextContent();
      // Marked-content markers carry no text and draw no run.
      return content.items.flatMap((item) => ("str" in item ? [item.str] : []));
    },
    close() {
      void task.destroy();
    },
  };
};
