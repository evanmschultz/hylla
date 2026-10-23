// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  STANDARD14,
  standard14Pdf,
} from "../../../../tests/e2e/fixtures/standard14Pdf";

// The real pdf.js needs a canvas and a worker, which jsdom lacks; Playwright
// drives it for real. This stands in for the library so the test can read
// exactly what the engine asks of it.
const lib = vi.hoisted(() => {
  class PasswordException extends Error {}
  class InvalidPDFException extends Error {}
  return {
    getDocument: vi.fn(),
    destroy: vi.fn(async () => {}),
    GlobalWorkerOptions: { workerSrc: "" },
    PasswordException,
    InvalidPDFException,
    TextLayer: class {
      render = async () => {};
      cancel = () => {};
    },
  };
});
vi.mock("pdfjs-dist", () => lib);

import { openPdf, PdfOpenError } from "./pdfEngine";

const require = createRequire(import.meta.url);

function opens(result: Promise<unknown>) {
  lib.getDocument.mockReturnValue({ promise: result, destroy: lib.destroy });
}

beforeEach(() => {
  lib.getDocument.mockReset();
  lib.destroy.mockClear();
});

describe("how Hylla opens a PDF", () => {
  it("builds no code from the file, uses the app's own data files, and keeps the caller's bytes", async () => {
    opens(Promise.resolve({ numPages: 7 }));
    const data = new TextEncoder().encode("%PDF-1.7 body")
      .buffer as ArrayBuffer;

    const doc = await openPdf(data);

    const [asked] = lib.getDocument.mock.calls[0];
    const origin = window.location.origin;
    expect({
      pages: doc.pageCount,
      useWasm: asked.useWasm,
      useSystemFonts: asked.useSystemFonts,
      enableXfa: asked.enableXfa,
      cMapUrl: asked.cMapUrl,
      fonts: asked.standardFontDataUrl,
      decoders: asked.wasmUrl,
      // Nothing names a file or a URL to load the PDF from: bytes only.
      url: asked.url,
    }).toEqual({
      pages: 7,
      useWasm: false,
      useSystemFonts: true,
      enableXfa: false,
      cMapUrl: `${origin}/pdfjs/cmaps/`,
      fonts: undefined,
      decoders: `${origin}/pdfjs/wasm/`,
      url: undefined,
    });
    // pdf.js empties the array it is given; the viewer's bytes must survive
    // that, or the same file could not be opened a second time.
    expect(asked.data).toBeInstanceOf(Uint8Array);
    expect(asked.data.buffer).not.toBe(data);
    expect(new TextDecoder().decode(asked.data)).toBe("%PDF-1.7 body");
    expect(data.byteLength).toBe(13);
    // The worker is a file of the app's own bundle, never a CDN.
    expect(lib.GlobalWorkerOptions.workerSrc).toMatch(/pdf\.worker\.min\.mjs/);
    expect(lib.GlobalWorkerOptions.workerSrc).not.toMatch(/^https?:\/\//);

    doc.close();
    expect(lib.destroy).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["locked", () => new lib.PasswordException("needs a password")],
    ["not-a-pdf", () => new lib.InvalidPDFException("no header")],
    ["failed", () => new Error("worker died")],
  ] as const)("names a file that is %s, and lets the worker go", async (problem, error) => {
    opens(Promise.reject(error()));
    const failure = await openPdf(new ArrayBuffer(4)).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(PdfOpenError);
    expect((failure as PdfOpenError).problem).toBe(problem);
    expect(lib.destroy).toHaveBeenCalledTimes(1);
  });
});

describe("the standard-14 capture fixture", () => {
  it("has all fourteen non-embedded fonts and a byte-correct object table", () => {
    const bytes = standard14Pdf();
    const pdf = new TextDecoder().decode(bytes);
    expect(pdf).not.toMatch(/\/FontFile[23]?\b/);
    expect(
      [...pdf.matchAll(/\/BaseFont \/([^\s>]+)/g)].map((m) => m[1]),
    ).toEqual(STANDARD14);
    const start = Number(pdf.match(/startxref\n(\d+)/)?.[1]);
    expect(pdf.slice(start, start + 4)).toBe("xref");
    const entries = pdf.slice(start).split("\n").slice(3, 21);
    expect(entries).toHaveLength(18);
    entries.forEach((entry, i) => {
      const offset = Number(entry.slice(0, 10));
      expect(pdf.slice(offset).startsWith(`${i + 1} 0 obj\n`)).toBe(true);
    });
    expect(pdf).toContain("(abcW) Tj");
    expect(pdf).toContain("(3456) Tj");
  });
});

describe("what the PDF engine may do", () => {
  // A PDF is untrusted. The library Hylla ships must hold no way to turn
  // text into running code, and neither app may allow one.
  it("ships no eval and no Function constructor in the files Hylla loads", () => {
    const root = path.dirname(require.resolve("pdfjs-dist/package.json"));
    const main = (
      JSON.parse(readFileSync(path.join(root, "package.json"), "utf8")) as {
        main: string;
      }
    ).main;
    const files = [
      main,
      "build/pdf.worker.min.mjs",
      "wasm/openjpeg_nowasm_fallback.js",
      "wasm/jbig2_nowasm_fallback.js",
    ];
    const builds = /(^|[^\w.$])(eval|Function)\s*\(/;
    expect(
      files.filter((f) =>
        builds.test(readFileSync(path.join(root, f), "utf8")),
      ),
    ).toEqual([]);
    // The pattern can see what it hunts for.
    expect(
      ["x=eval(y)", "new Function('a')", "medieval(1)", "a.eval(b)"].map((s) =>
        builds.test(s),
      ),
    ).toEqual([true, true, false, false]);
  });

  it.each([
    ["desktop", "../../../../src-tauri/tauri.conf.json"],
    ["phone", "../../../../../mobile/src-tauri/tauri.conf.json"],
  ])("the %s CSP admits no eval, and scripts and workers only from the app", (where, conf) => {
    const { csp } = (
      JSON.parse(readFileSync(path.resolve(__dirname, conf), "utf8")) as {
        app: { security: { csp: string } };
      }
    ).app.security;
    const directive = (name: string) =>
      csp
        .split(";")
        .map((p) => p.trim().split(/\s+/))
        .find(([head]) => head === name)
        ?.slice(1);
    const scripts = directive("script-src") ?? [];
    expect(scripts).not.toContain("'unsafe-eval'");
    expect(scripts.filter((s) => /^(https?:|\*|data:|blob:)/.test(s))).toEqual(
      [],
    );
    expect(scripts).toContain("'self'");
    if (where === "phone") {
      // The phone admits no WebAssembly at all, so the engine must not need it.
      expect(scripts).toEqual(["'self'"]);
      // No worker-src: a worker falls under script-src, the app's own files.
      expect(directive("worker-src")).toBeUndefined();
    }
  });
});
