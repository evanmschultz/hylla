/**
 * The sheet a marked copy is sent from, holding one PDF copy, for a spec to
 * read in a real browser: the copy's first page is drawn by the real pdf.js
 * from a real PDF's bytes, which jsdom cannot do (`MarkupSheet.test.tsx`
 * stands in at that one seam).
 *
 * `blank` hands the sheet an engine that draws nothing, so the spec can show
 * its pixel check tells a drawn page from an empty canvas.
 *
 * Served by Vite as source, as `cardFiles.tsx` is.
 */
import { MarkupSheet } from "@/features/kanban/markup/MarkupSheet";
import type { PdfEngine } from "@/features/kanban/pdf/pdfEngine";
import { createHyllaClient } from "@/lib/hylla";
import { ThemeProvider } from "@/modules/theme";
import { createRoot } from "react-dom/client";
import { fixture } from "./phoneFiles";

/** An engine whose page sizes the canvas as a page would, and paints nothing. */
const blankEngine: PdfEngine = async () => ({
  pageCount: 1,
  close: () => {},
  text: async () => [],
  page: async () => ({
    width: 600,
    height: 800,
    draw: (canvas, _text, scale) => {
      canvas.width = Math.round(600 * scale);
      canvas.height = Math.round(800 * scale);
      return { done: Promise.resolve(), cancel: () => {} };
    },
  }),
});

export function mountMarkupSheet(blank: boolean): void {
  const read = fixture("twelve-pages.pdf");
  const host = document.createElement("div");
  document.body.append(host);
  createRoot(host).render(
    <ThemeProvider>
      <MarkupSheet
        client={createHyllaClient({ transport: { kind: "tauri" } })}
        cardId="hylla.work@main/card/e2e"
        cardTitle="Markup e2e"
        originalName="twelve-pages.pdf"
        copies={[
          {
            name: "twelve-pages-markup.pdf",
            size: 26354,
            mediaType: "application/pdf",
            read: async () => new Blob([await read()]),
          },
        ]}
        choices={["lead"]}
        defaultTo={["lead"]}
        markupId="e2e-markup"
        engine={blank ? blankEngine : undefined}
        upload={async () => []}
        onSent={() => {}}
        onDiscard={async () => {}}
        onLater={() => {}}
      />
    </ThemeProvider>,
  );
}
