// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { HyllaClient, KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => stubDraftStorage());
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
});

/**
 * "Changed since this link" is worked out on the desktop for the whole card
 * in one ask (C6): when the card opens, and again when the board says the
 * card changed. Drawing the card again asks nothing; the count is taken at
 * the desktop's door, where every ask arrives.
 */

const CARD = "hylla.work@main/card/linked";
const FILE_ID = "hylla.work@main/attachment/plan";

function linked(touched: number): KanbanFreeCard {
  return {
    id: CARD,
    title: "Linked",
    column: "backlog",
    branch: null,
    body: "See [the plan](./ref/f1).",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: touched,
    touched_seq: touched,
    attachments: [
      {
        attachment_id: FILE_ID,
        file_name: "plan.md",
        size: 10,
        sha256: "0".repeat(64),
        media_type: "text/markdown",
        author: "lead",
      },
    ],
    links: [{ key: "f1", target: { kind: "file", attachment_id: FILE_ID } }],
    comments: [],
    questions: [],
    outcomes: [],
  };
}

function detail(client: HyllaClient, card: KanbanFreeCard) {
  return (
    <KanbanCardDetail
      card={card}
      person="developer"
      client={client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />
  );
}

describe("whether a card's linked files changed", () => {
  it("is asked once for ten draws, and once more when the board says the card changed", async () => {
    const d = desktop({
      hylla_link_status: () => ({
        files: [
          {
            attachment_id: FILE_ID,
            changed: { state: "unchanged" },
            trust_required: false,
          },
        ],
      }),
    });
    const asks = () => d.calls("hylla_link_status");
    const view = render(detail(d.client, linked(1)));
    await waitFor(() => expect(asks()).toHaveLength(1));
    for (let i = 0; i < 10; i++) {
      // A fresh read of the same card, as each board poll gives.
      view.rerender(detail(d.client, linked(1)));
    }
    await screen.findByRole("list", { name: "Links in this card" });
    expect(asks()).toEqual([{ cardId: CARD }]);

    view.rerender(detail(d.client, linked(2)));
    await waitFor(() => expect(asks()).toHaveLength(2));
    view.rerender(detail(d.client, linked(2)));
    expect(asks()).toHaveLength(2);
  });

  it("is not asked for a card that links no file", async () => {
    const d = desktop({ hylla_link_status: () => ({ files: [] }) });
    const card = { ...linked(1), body: "Nothing linked.", links: [] };
    render(detail(d.client, card));
    await screen.findByText("Nothing linked.");
    expect(d.calls("hylla_link_status")).toEqual([]);
  });
});
