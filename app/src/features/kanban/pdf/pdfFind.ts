/**
 * Find in a PDF (DL-677 item 5).
 *
 * Only pages near the part on screen are drawn, so the hits are counted from
 * every page's text as pdf.js reads it, and marked in the words a drawn page
 * lays over its picture. Both see the same runs of text in the same order,
 * so the k-th hit counted on a page is the k-th marked there.
 */

import {
  clearHits,
  paintHits,
  rangesIn,
  revealRange,
  stepHit,
} from "@/lib/findInDom";
import type { FileFinder, FindState } from "@/modules/editor/lib/cardFileView";
import type { PdfDocument } from "./pdfEngine";

/** How long a page turned to may take to draw its words before Find stops waiting. */
const DRAWN_WITHIN_MS = 5000;

/** How many times `needle` (already lower-cased) is in `run`. */
export function hitsInRun(run: string, needle: string): number {
  if (needle === "") return 0;
  const lower = run.toLocaleLowerCase();
  const hay = lower.length === run.length ? lower : run;
  let n = 0;
  for (
    let at = hay.indexOf(needle);
    at !== -1;
    at = hay.indexOf(needle, at + needle.length)
  ) {
    n += 1;
  }
  return n;
}

interface Hit {
  page: number;
  /** Which hit on its page, from 0. */
  k: number;
}

function pageOf(root: HTMLElement, n: number): HTMLElement | null {
  return root.querySelector<HTMLElement>(`[data-pdf-page="${n}"]`);
}

function waitDrawn(page: HTMLElement): Promise<void> {
  const started = Date.now();
  return new Promise((resolve) => {
    const look = () => {
      if (
        page.dataset.drawn !== "waiting" ||
        Date.now() - started > DRAWN_WITHIN_MS
      ) {
        resolve();
        return;
      }
      setTimeout(look, 50);
    };
    look();
  });
}

export interface PdfFinder extends FileFinder {
  /** Marks the hits again once pages have drawn or redrawn their words. */
  repaint(): void;
}

/** A finder over `doc`, marking hits in the pages under `root`. */
export function pdfFinder(
  doc: PdfDocument,
  root: () => HTMLElement | null,
): PdfFinder {
  const texts = new Map<number, Promise<string[]>>();
  const text = (n: number) => {
    let got = texts.get(n);
    if (got === undefined) {
      got = doc.text(n);
      texts.set(n, got);
    }
    return got;
  };
  let query = "";
  let hits: Hit[] = [];
  let at = 0;

  const paint = (reveal: boolean) => {
    const el = root();
    if (el === null || query === "") return;
    const current = at === 0 ? null : (hits[at - 1] ?? null);
    const all: Range[] = [];
    let mark: Range | null = null;
    for (const page of el.querySelectorAll<HTMLElement>(
      '[data-pdf-page][data-drawn="drawn"]',
    )) {
      const words = page.querySelector(".hylla-pdf-text");
      if (words === null) continue;
      const ranges = rangesIn(words, query);
      all.push(...ranges);
      if (current !== null && Number(page.dataset.pdfPage) === current.page) {
        mark = ranges[current.k] ?? null;
      }
    }
    paintHits(all, mark);
    if (reveal && mark !== null) revealRange(mark);
  };

  const show = async (): Promise<FindState> => {
    const current = at === 0 ? null : (hits[at - 1] ?? null);
    const el = root();
    if (current !== null && el !== null) {
      const page = pageOf(el, current.page);
      if (page !== null) {
        page.scrollIntoView?.({ block: "start" });
        await waitDrawn(page);
      }
    }
    paint(true);
    return { count: hits.length, at };
  };

  return {
    async find(next) {
      query = next.toLocaleLowerCase();
      hits = [];
      at = 0;
      if (query === "") {
        clearHits();
        return { count: 0, at: 0 };
      }
      const asked = query;
      for (let n = 1; n <= doc.pageCount; n += 1) {
        const runs = await text(n);
        // A newer search began while this one read pages: it owns the marks.
        if (asked !== query) return { count: hits.length, at };
        let k = 0;
        for (const run of runs) {
          for (let i = hitsInRun(run, query); i > 0; i -= 1) {
            hits.push({ page: n, k });
            k += 1;
          }
        }
      }
      at = hits.length === 0 ? 0 : 1;
      return show();
    },
    async next() {
      at = stepHit(at, hits.length, 1);
      return show();
    },
    async previous() {
      at = stepHit(at, hits.length, -1);
      return show();
    },
    clear() {
      query = "";
      hits = [];
      at = 0;
      clearHits();
    },
    repaint() {
      paint(false);
    },
  };
}
