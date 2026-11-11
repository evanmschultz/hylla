// @vitest-environment jsdom

import { DeviceDrafts } from "@/lib/deviceDrafts";
import {
  deviceDrafts,
  fieldPlace,
  installDeviceDrafts,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import {
  MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  commentToKey,
  keepRecipients,
  readKept,
  readKeptRecipients,
} from "./keptRecipients";

beforeEach(() => stubDraftStorage());
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  installDeviceDrafts(null);
});

const KEY = commentToKey("hylla.work@main/card/kept");

describe("who a box's text goes to, kept on the device", () => {
  it("keeps a card box's pick with the newest change the card had as it was picked", () => {
    keepRecipients(KEY, ["orch", "lead"], "c-off");
    expect(readKept(KEY)).toEqual({ names: ["orch", "lead"], seen: "c-off" });
    expect(readKeptRecipients(KEY)).toEqual(["orch", "lead"]);
    keepRecipients(KEY, ["lead"], null);
    expect(readKept(KEY)).toEqual({ names: ["lead"], seen: null });
  });

  it("keeps a box on no card as having seen no change", () => {
    keepRecipients(KEY, ["lead"]);
    expect(readKept(KEY)).toEqual({ names: ["lead"], seen: null });
    expect(readKeptRecipients(KEY)).toEqual(["lead"]);
  });

  it("reads a bare list, as a build that kept no change wrote it, as having seen none", () => {
    writeFieldDraft(KEY, '["lead","planner"]');
    expect(readKept(KEY)).toEqual({ names: ["lead", "planner"], seen: null });
  });

  it("keeps an empty pick, and keeps nothing once sent", () => {
    keepRecipients(KEY, [], null);
    expect(readKept(KEY)).toEqual({ names: [], seen: null });
    keepRecipients(KEY, null);
    expect(readKept(KEY)).toBeNull();
    expect(readKeptRecipients(KEY)).toBeNull();
  });

  it.each([
    ["not JSON", "{"],
    ["a list holding a number", "[1]"],
    ["an object without names", '{"seen":"c1"}'],
    ["names that are not a list", '{"names":"lead","seen":null}'],
    ["a number", "7"],
    ["null", "null"],
  ])("reads %s as nothing kept", (_, raw) => {
    writeFieldDraft(KEY, raw);
    expect(readKept(KEY)).toBeNull();
    expect(readKeptRecipients(KEY)).toBeNull();
  });

  it("says so, and throws nothing, when the device cannot take the pick now", () => {
    // A store still opening refuses every change at once.
    installDeviceDrafts(new DeviceDrafts(new MemoryRecoveryStore()));
    const said = vi.spyOn(toast, "error").mockImplementation(() => "");
    expect(() => keepRecipients(KEY, ["lead"], null)).not.toThrow();
    expect(said).toHaveBeenCalledWith(
      "What you type here is not being kept",
      expect.objectContaining({
        description: expect.stringContaining("still opening"),
      }),
    );
  });

  it("keeps the pick in the page, and names it not kept, when the disk refuses it", async () => {
    const { recovery } = stubDraftStorage();
    recovery.failWith = new Error("the disk is full");
    keepRecipients(KEY, ["lead"], null);
    const box = fieldPlace(KEY).box;
    // A quit waits on this list, and the box's own field says it (`useFieldDraft`).
    expect(await deviceDrafts().flush()).toEqual([box]);
    expect(deviceDrafts().state(box)).toEqual({
      kind: "not-kept",
      why: "the disk is full",
    });
    expect(readKept(KEY)).toEqual({ names: ["lead"], seen: null });
    expect(recovery.records.size).toBe(0);
  });

  it("reads a seen that is not words as no change seen", () => {
    writeFieldDraft(KEY, '{"names":["lead"],"seen":3}');
    expect(readKept(KEY)).toEqual({ names: ["lead"], seen: null });
  });
});
