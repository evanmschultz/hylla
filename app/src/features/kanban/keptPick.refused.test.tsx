// @vitest-environment jsdom

import {
  fieldPlace,
  installDeviceDrafts,
  installedDeviceDrafts,
  writeParts,
} from "@/lib/fieldDraft";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { answerToKey, readKept, useKeptTo } from "./keptRecipients";
import { keptBefore } from "./shutStore.test-support";

/**
 * A pick the open store refuses, every time it is asked: the pick is held on
 * screen, and is tried again only when the store itself changes, never on
 * the news of its own failure.
 */

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  installDeviceDrafts(null);
});

const CARD = "hylla.work@main/card/refused";
const TO = answerToKey(CARD, "q1");

const tick = () => new Promise((resolve) => setTimeout(resolve, 20));

it("holds a pick the open store refuses, without trying over and over", async () => {
  await keptBefore(() => {});
  const drafts = installedDeviceDrafts();
  if (drafts === null) throw new Error("no drafts installed");
  const box = renderHook(() => useKeptTo(TO));
  const update = vi.spyOn(drafts, "update").mockImplementation(() => {
    throw new Error("the disk is full");
  });
  act(() => {
    box.result.current[1]({ names: ["builder"], seen: null });
  });
  await act(tick);
  await act(tick);
  // The pick's own write, and at most one more from the draw that follows.
  expect(update.mock.calls.length).toBeLessThanOrEqual(2);
  expect(box.result.current[0]?.names).toEqual(["builder"]);
  expect(readKept(TO)).toBeNull();

  // The store takes writes again and its box changes: the held pick is kept.
  update.mockRestore();
  act(() => {
    writeParts(fieldPlace(TO).box, [["another-part", "1"]]);
  });
  await act(tick);
  expect(readKept(TO)?.names).toEqual(["builder"]);
  expect(box.result.current[0]?.names).toEqual(["builder"]);
});
