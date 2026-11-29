// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  writeFieldDraft,
  writeFieldDrafts,
} from "@/lib/fieldDraft";
import type { KanbanColumn, LinkRequest } from "@/lib/hylla";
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
import { afterEach, describe, expect, it, vi } from "vitest";
import { desktop } from "./desktop.test-support";
import { linksKey } from "./keptLinks";
import { keepRecipients, readKept } from "./keptRecipients";
import { NewCardPanel } from "./NewCard";
import { keptBefore, SHUT } from "./shutStore.test-support";

// The panel and Hylla's own client run for real; only the desktop answers,
// through Tauri's IPC mock.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A new card begun in an earlier run, its form shown while this device's
 * drafts are shut, then open: its kept To and links show once they can be
 * read, unless the person picked otherwise meanwhile.
 */

afterEach(() => {
  cleanup();
  clearMocks();
  installDeviceDrafts(null);
});

const COLUMNS: KanbanColumn[] = [
  { name: "todo", label: "To do", position: 10 },
];
const DEFAULT_TO = ["lead", "reviewer"];
const KEPT_TO = ["planner"];
const TITLE = fieldDraftKey("board-new-card", "title");
const DETAILS = fieldDraftKey("board-new-card", "details");
const TO = fieldDraftKey("board-new-card", "to");

/** A store keeping a card titled "Plan" for the planner, from before. */
const keeping = () =>
  keptBefore(() => {
    writeFieldDraft(TITLE, "Plan");
    keepRecipients(TO, KEPT_TO);
  });

/** The panel open; what each Create sent. */
function shown() {
  const d = desktop({
    hylla_card_create: () => ({
      node_id: "hylla.work@main/card/new",
      card_id: "hylla.work@main/card/new",
      attached: 0,
    }),
  });
  render(
    <NewCardPanel
      client={d.client}
      columns={COLUMNS}
      person="developer"
      recipientsDefault={DEFAULT_TO}
      participants={[...DEFAULT_TO, ...KEPT_TO]}
      onClose={vi.fn()}
      onCreated={vi.fn()}
    />,
  );
  return () =>
    d
      .calls("hylla_card_create")
      .map(
        (c) => c.request as { title: string; to?: string[]; links?: unknown },
      );
}

const form = () => screen.getByTestId("kanban-new-card-form");
const title = () => within(form()).getByLabelText("Title") as HTMLInputElement;

/** The names on the To row, in order. */
function chips(): string[] {
  return within(within(form()).getByRole("group", { name: "To" }))
    .getAllByRole("button", { name: /^Remove / })
    .map((b) => (b.getAttribute("aria-label") ?? "").slice("Remove ".length));
}

async function create(): Promise<void> {
  await act(async () => {
    fireEvent.click(
      within(form()).getByRole("button", { name: "Create card" }),
    );
  });
}

for (const [state, shut] of SHUT) {
  describe(`a new card's To, the drafts ${state} as it shows`, () => {
    it("shows the To kept from before once the drafts open, and Create carries it", async () => {
      const open = await shut(await keeping());
      const created = shown();
      expect(chips()).toEqual(DEFAULT_TO);
      await open();
      await waitFor(() => expect(title().value).toBe("Plan"));
      expect(chips()).toEqual(KEPT_TO);
      await create();
      await waitFor(() => expect(created()).toHaveLength(1));
      expect(created()[0].to).toEqual(KEPT_TO);
    });

    it("keeps a pick made meanwhile over the one from before once the drafts open", async () => {
      const open = await shut(await keeping());
      shown();
      fireEvent.click(
        within(form()).getByRole("button", { name: "Remove lead" }),
      );
      expect(chips()).toEqual(["reviewer"]);
      await open();
      expect(chips()).toEqual(["reviewer"]);
      expect(readKept(TO)?.names).toEqual(["reviewer"]);
    });

    it("creates for whom it shows while shut, and leaves the card from before kept", async () => {
      const open = await shut(await keeping());
      const created = shown();
      fireEvent.change(title(), { target: { value: "Other" } });
      await create();
      await waitFor(() => expect(created()).toHaveLength(1));
      // The defaults it shows are no one picked: the core fills them in.
      expect(created()[0]).not.toHaveProperty("to");
      await open();
      expect(readKept(TO)?.names).toEqual(KEPT_TO);
      await waitFor(() => expect(title().value).toBe("Plan"));
      expect(chips()).toEqual(KEPT_TO);
    });

    it("creates for a pick made meanwhile, and keeps neither it nor anything new once the drafts open", async () => {
      const open = await shut(await keeping());
      const created = shown();
      fireEvent.click(
        within(form()).getByRole("button", { name: "Remove lead" }),
      );
      fireEvent.change(title(), { target: { value: "Other" } });
      await create();
      await waitFor(() => expect(created()).toHaveLength(1));
      expect(created()[0].to).toEqual(["reviewer"]);
      await open();
      expect(readKept(TO)?.names).toEqual(KEPT_TO);
    });

    it("shows the links kept from before once the drafts open, and Create carries them", async () => {
      const link: LinkRequest = {
        key: "r1",
        target: { kind: "person", name: "planner" },
      };
      const open = await shut(
        await keptBefore(() => {
          writeFieldDraft(TITLE, "Plan");
          writeFieldDrafts([
            [DETAILS, "Ask [@planner](./ref/r1) "],
            [linksKey(DETAILS), JSON.stringify([link])],
          ]);
        }),
      );
      const created = shown();
      await open();
      await waitFor(() => expect(title().value).toBe("Plan"));
      await create();
      await waitFor(() => expect(created()).toHaveLength(1));
      expect(created()[0].links).toEqual([link]);
    });
  });
}
