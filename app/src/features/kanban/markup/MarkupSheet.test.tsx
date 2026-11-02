// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { INK_DISCARD } from "@/features/ink/handwriting";
import { resetKeptInkForTests } from "@/features/ink/keptInk";
import {
  attachedPicture,
  freshInkPath,
  keptInkAnswers,
  later,
  longEnoughToHash,
  onAnIpad,
  writeByHand,
} from "@/features/ink/keptInk.test-support";
import { useLeftInk } from "@/features/ink/leftInk";
import type { PdfEngine } from "@/features/kanban/pdf/pdfEngine";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { useWorkingFolder } from "@/lib/workingFolder";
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
import { type Answer, desktop } from "../desktop.test-support";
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

// The sheet's send is the one that must let the iPad's copy go, once it lands.
describe("the iPad's copy of a picture sent with a marked copy", () => {
  beforeEach(() => {
    useWorkingFolder.getState().set("/work/hylla/app");
  });
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    useWorkingFolder.getState().set(null);
    useLeftInk.setState({ left: [] });
    resetKeptInkForTests();
  });

  const CARD = "hylla.work@main/card/c";

  /**
   * The sheet on an iPad with one picture attached, past every check, and
   * Send pressed: the desktop's comment write answers with `comment`.
   */
  async function sentWithPicture(comment: Answer, order?: string[]) {
    const inkPath = freshInkPath("markup");
    onAnIpad();
    const d = desktop({
      hylla_card_comment: comment,
      ...keptInkAnswers({ pictures: [inkPath], order }),
    });
    answerAttachments(new FakeAttachments("/work/hylla", true));
    const onSent = vi.fn();
    render(
      <MarkupSheet
        client={d.client}
        cardId={CARD}
        cardTitle="Card c"
        originalName="paper.pdf"
        // No reader: the sheet says "In Preview", so nothing is drawn here.
        copies={[
          { name: "paper-markup.pdf", size: 4, mediaType: "application/pdf" },
        ]}
        choices={["lead"]}
        defaultTo={["lead"]}
        markupId="m-ink"
        upload={async () => []}
        onSent={onSent}
        onDiscard={async () => {}}
        onLater={() => {}}
      />,
    );
    const form = screen.getByTestId("markup-comment-form");
    await writeByHand(form);
    await attachedPicture(form, "markup-comment-files");
    const send = within(form).getByRole("button", { name: "Send" });
    await waitFor(() => expect(send.hasAttribute("aria-disabled")).toBe(false));
    fireEvent.click(send);
    await waitFor(() => expect(d.calls("hylla_card_comment")).toHaveLength(1));
    const [{ request }] = d.calls("hylla_card_comment") as [
      { request: { attachments?: string[] } },
    ];
    expect(request.attachments).toEqual([
      expect.stringMatching(/\/\.hylla\/attachments\/Handwriting .*\.png$/),
    ]);
    return { d, form, inkPath, onSent };
  }

  it("goes only after the comment carrying it is saved", async () => {
    const order: string[] = [];
    const landed = later();
    const p = await sentWithPicture(async () => {
      await landed.promise;
      order.push("comment saved");
      return {
        node_id: "hylla.work@main/comment/m",
        card_id: CARD,
        attached: 1,
      };
    }, order);
    await longEnoughToHash();
    // Sent is not saved: nothing may go before the comment is.
    expect(order).toEqual([]);
    await act(async () => landed.resolve());
    await waitFor(() => expect(p.onSent).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(order).toEqual(["comment saved", `discard ${p.inkPath}`]),
    );
    expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]);
  });

  // The comment is saved before the host hears of it, so a host that throws
  // must not leave a landed picture's iPad copy behind for ever.
  it("still goes when the host throws once the comment is saved", async () => {
    const landed = later();
    const p = await sentWithPicture(async () => {
      await landed.promise;
      return {
        node_id: "hylla.work@main/comment/m",
        card_id: CARD,
        attached: 1,
      };
    });
    p.onSent.mockImplementation(() => {
      throw new Error("the host broke after the comment was saved");
    });
    await act(async () => landed.resolve());
    await waitFor(() => expect(p.onSent).toHaveBeenCalledTimes(1));
    // The sheet's own catch holds the throw: it shows, it is not unhandled.
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain(
      "the host broke after the comment was saved",
    );
    await waitFor(() =>
      expect(p.d.calls(INK_DISCARD)).toEqual([{ path: p.inkPath }]),
    );
  });

  // A refusal is the desktop saying the comment was not written, so nothing
  // it carried has landed anywhere.
  it("stays when the comment is refused", async () => {
    const p = await sentWithPicture(() => {
      throw {
        error: "Hylla will not attach this file: no file exists there.",
        detail: "The attachment is not on the disk.",
      };
    });
    const alert = await within(p.form).findByRole("alert");
    expect(alert.textContent).toContain("Comment not saved");
    expect(p.onSent).not.toHaveBeenCalled();
    await longEnoughToHash();
    expect(p.d.calls(INK_DISCARD)).toEqual([]);
  });
});
