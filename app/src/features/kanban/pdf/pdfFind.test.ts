// @vitest-environment jsdom

import { rangesIn, stepHit } from "@/lib/findInDom";
import { domFinder } from "@/modules/editor/lib/cardFileView";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PdfDocument } from "./pdfEngine";
import { hitsInRun, pdfFinder } from "./pdfFind";

afterEach(() => {
  document.body.replaceChildren();
});

describe("finding words a view has laid out (DL-677 item 5)", () => {
  it("finds every hit, ignoring case, inside each run of text", () => {
    const root = document.createElement("div");
    root.innerHTML = "<p>Alpha beta ALPHA</p><p>alp<b>ha</b> gamma alpha</p>";
    const hits = rangesIn(root, "alpha");
    expect(hits.map((r) => r.toString())).toEqual(["Alpha", "ALPHA", "alpha"]);
    // A hit split over two runs is not one: it could not be marked as one.
    expect(rangesIn(root, "")).toEqual([]);
  });

  it("steps through hits, wrapping at either end", () => {
    expect([stepHit(0, 3, 1), stepHit(3, 3, 1), stepHit(1, 3, -1)]).toEqual([
      1, 1, 3,
    ]);
    expect(stepHit(0, 0, 1)).toBe(0);
    expect(stepHit(0, 3, -1)).toBe(3);
  });

  it("a rendered view's finder counts N of M and moves through them", async () => {
    const root = document.createElement("div");
    root.innerHTML = "<p>one two one</p><p>One</p>";
    document.body.append(root);
    Element.prototype.scrollIntoView = vi.fn();
    const finder = domFinder(() => root);
    expect(await finder.find("one")).toEqual({ count: 3, at: 1 });
    expect(await finder.next()).toEqual({ count: 3, at: 2 });
    expect(await finder.previous()).toEqual({ count: 3, at: 1 });
    expect(await finder.previous()).toEqual({ count: 3, at: 3 });
    expect(await finder.find("none")).toEqual({ count: 0, at: 0 });
    expect(await finder.find("")).toEqual({ count: 0, at: 0 });
  });
});

describe("finding in a PDF", () => {
  it("counts hits in each run as the text layer lays them out", () => {
    expect(hitsInRun("Hylla hylla HYLLA", "hylla")).toBe(3);
    expect(hitsInRun("aaaa", "aa")).toBe(2);
    expect(hitsInRun("nothing", "")).toBe(0);
  });

  it("counts on every page, drawn or not, and goes to the page of each hit", async () => {
    const pages: Record<number, string[]> = {
      1: ["The graph", "no match"],
      2: [],
      3: ["graph and Graph", "graph"],
    };
    const doc: PdfDocument = {
      pageCount: 3,
      page: () => new Promise(() => {}),
      text: async (n) => pages[n] ?? [],
      close: () => {},
    };
    const root = document.createElement("div");
    for (const n of [1, 2, 3]) {
      const li = document.createElement("li");
      li.dataset.pdfPage = String(n);
      // Only page 3 is drawn: its words lie over its picture.
      li.dataset.drawn = n === 3 ? "drawn" : "failed";
      const words = document.createElement("div");
      words.className = "hylla-pdf-text";
      for (const run of n === 3 ? pages[3] : []) {
        const span = document.createElement("span");
        span.textContent = run;
        words.append(span);
      }
      li.append(words);
      root.append(li);
    }
    document.body.append(root);
    const went: string[] = [];
    Element.prototype.scrollIntoView = vi.fn(function (this: Element) {
      went.push(
        (this as HTMLElement).dataset?.pdfPage ?? this.textContent ?? "",
      );
    });
    const finder = pdfFinder(doc, () => root);
    expect(await finder.find("GRAPH")).toEqual({ count: 4, at: 1 });
    expect(went).toContain("1");
    expect(await finder.next()).toEqual({ count: 4, at: 2 });
    expect(went[went.length - 2]).toBe("3");
    // The second hit is the first on page 3, inside its first run.
    expect(went[went.length - 1]).toBe("graph and Graph");
    expect(await finder.previous()).toEqual({ count: 4, at: 1 });
    finder.clear();
    expect(await finder.find("absent")).toEqual({ count: 0, at: 0 });
  });
});
