// @vitest-environment jsdom

/**
 * A file from a card, open in the phone's markup viewer as its pairing ends,
 * is the old computer's: it is deleted as the viewer closes, copies and all,
 * and never offered to be sent (the developer's sign-out ruling).
 */

import type { HyllaClient, KanbanAttachment } from "@/lib/hylla";
import { endPairing } from "@/lib/remote/linkStatus";
import { invoke } from "@tauri-apps/api/core";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useMarkupStore } from "./markupStore";
import { forgetPhoneMarkups, pendingMarkups } from "./phoneMarkup";
import { answerPhoneMarkup, FakePhoneMarkup } from "./phoneMarkup.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockIPC(() => null);
});

const FILE: KanbanAttachment = {
  attachment_id: "hylla.work@main/attachment/shot",
  file_name: "shot.png",
  size: 4,
  sha256: "a".repeat(64),
  media_type: "image/png",
  author: "orchestrator",
  added_at: "2026-10-07T12:00:00Z",
  folder: "/Users/someone/project/.hylla/attachments",
} as KanbanAttachment;

const client = {
  attachmentRead: async () => new Uint8Array([1, 2, 3, 4]).buffer,
} as unknown as HyllaClient;

let phone: FakePhoneMarkup;

beforeEach(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockIPC(() => null);
  phone = new FakePhoneMarkup();
  answerPhoneMarkup(phone);
  useMarkupStore.setState({
    pending: [],
    sending: null,
    step: { kind: "idle" },
  });
});

afterEach(() => {
  clearMocks();
});

describe("a pairing's end and the phone's markups", () => {
  it("deletes a file whose viewer was open as the pairing ended, copies and all, and offers nothing", async () => {
    phone.closesItself = false;
    phone.viewer = () => [];
    const begun = useMarkupStore
      .getState()
      .begin(client, "hylla.work@main/card/shots", FILE);
    await vi.waitFor(() =>
      expect(useMarkupStore.getState().step.kind).toBe("viewing"),
    );
    const [id] = [...phone.kept.keys()];
    await invoke("test_viewer_saves", {
      id,
      name: "shot-markup.png",
      bytes: [1, 2, 3],
    });

    endPairing();
    // What the sign-out does while the viewer is still open.
    const left = await forgetPhoneMarkups();
    await invoke("test_viewer_closes");
    await begun;

    expect([
      left,
      phone.kept.size,
      await pendingMarkups(),
      useMarkupStore.getState().pending,
      useMarkupStore.getState().sending,
      useMarkupStore.getState().step,
    ]).toEqual([[], 0, [], [], null, { kind: "idle" }]);
  });

  it("forgets the markups it was offering, and a read on its way shows none", async () => {
    phone.leave(
      {
        id: "11111111-1111-4111-8111-111111111111",
        card_id: "hylla.work@main/card/shots",
        attachment_id: FILE.attachment_id,
        file_name: "shot.png",
        media_type: "image/png",
        folder: FILE.folder ?? "",
        copies: [],
      },
      [{ name: "shot-markup.png", bytes: new Uint8Array([1]) }],
    );
    await useMarkupStore.getState().load();
    const shownBefore = useMarkupStore.getState().pending.length;
    const reading = useMarkupStore.getState().load();
    endPairing();
    await reading;

    expect([shownBefore, useMarkupStore.getState().pending]).toEqual([1, []]);
  });
});
