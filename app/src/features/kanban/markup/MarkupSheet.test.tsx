// @vitest-environment jsdom

import type { PdfEngine } from "@/features/kanban/pdf/pdfEngine";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "../desktop.test-support";
import { MarkupSheet } from "./MarkupSheet";

// The sheet and Hylla's own client run for real; the desktop answers through
// Tauri's IPC mock, and pdf.js, which jsdom cannot draw with, is stood in for
// at its one seam (`pdfEngine.ts`). The real engine draws on the device.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

beforeEach(stubDraftStorage);
afterEach(() => {
  cleanup();
  clearMocks();
});

describe("the marked copy in the sheet", () => {
  it("shows a PDF copy's first page, read from the phone, not a word for its kind", async () => {
    const drawn: string[] = [];
    const engine: PdfEngine = async (data) => {
      drawn.push(`open ${data.byteLength}`);
      return {
        pageCount: 3,
        async page(n) {
          drawn.push(`page ${n}`);
          return {
            width: 600,
            height: 800,
            draw(canvas, _text, scale) {
              drawn.push(`draw at ${scale}`);
              canvas.width = 60;
              canvas.height = 80;
              return { done: Promise.resolve(), cancel: () => {} };
            },
          };
        },
        text: async () => [],
        close: () => drawn.push("close"),
      };
    };
    const d = desktop({});
    render(
      <MarkupSheet
        client={d.client}
        cardId="hylla.work@main/card/c"
        cardTitle="Card c"
        originalName="paper.pdf"
        copies={[
          {
            name: "paper-markup.pdf",
            size: 4,
            mediaType: "application/pdf",
            read: async () => new Blob([new Uint8Array([37, 80, 68, 70])]),
          },
        ]}
        choices={["lead"]}
        defaultTo={["lead"]}
        markupId="m1"
        engine={engine}
        upload={async () => []}
        onSent={() => {}}
        onDiscard={async () => {}}
        onLater={() => {}}
      />,
    );
    const copies = screen.getByRole("list", { name: "Marked copies" });
    const page = await within(copies).findByRole("img", {
      name: "Marked copy paper-markup.pdf, page 1",
    });
    expect(page.tagName).toBe("CANVAS");
    expect(within(copies).queryByText("PDF")).toBeNull();
    // Fitted to the 80 px square: the longer side, 800, at a tenth.
    expect(drawn).toEqual(["open 4", "page 1", "draw at 0.1"]);
  });
});

describe("a marked copy sent to a name nobody holds", () => {
  // The core's two notes, as `hylla_work::NOT_HELD_NOTE` and
  // `hylla_work::NOT_READ_NOTE` say them.
  it.each([
    {
      names: ["lead"],
      note: "nobody holds this name now; it is kept for the next agent that takes it",
    },
    {
      names: [],
      note: "Hylla could not check who holds these names now; the message is stored",
    },
  ])("hands what the core told, %j, to the card with the comment", async (notHeld) => {
    const d = desktop({
      hylla_card_comment: () => ({
        node_id: "hylla.work@main/comment/new",
        card_id: "hylla.work@main/card/c",
        attached: 1,
        not_held: notHeld,
      }),
    });
    const onSent = vi.fn();
    render(
      <MarkupSheet
        client={d.client}
        cardId="hylla.work@main/card/c"
        cardTitle="Card c"
        originalName="paper.png"
        copies={[{ name: "paper-markup.png", size: 4, mediaType: "image/png" }]}
        choices={["lead"]}
        defaultTo={["lead"]}
        markupId="m1"
        upload={async () => []}
        onSent={onSent}
        onDiscard={async () => {}}
        onLater={() => {}}
      />,
    );
    const form = screen.getByTestId("markup-comment-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Move this." },
    });
    await act(async () => {
      fireEvent.click(within(form).getByRole("button", { name: "Send" }));
    });
    await waitFor(() =>
      expect(onSent).toHaveBeenCalledWith(
        "hylla.work@main/comment/new",
        notHeld,
      ),
    );
  });
});
