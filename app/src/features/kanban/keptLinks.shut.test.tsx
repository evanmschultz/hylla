// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  readFieldDraft,
  writeFieldDrafts,
} from "@/lib/fieldDraft";
import type { LinkRequest } from "@/lib/hylla";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { linksKey, useKeptLinks } from "./keptLinks";
import { keptBefore, SHUT } from "./shutStore.test-support";

/**
 * A box's links kept from an earlier run, shown while this device's drafts
 * are shut: nothing is decided from the shut store. Once it opens, the kept
 * links show, joined by any the person picked meanwhile.
 */

afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
});

const TEXT = fieldDraftKey("board-comment", "hylla.work@main/card/links");
const PLANNER: LinkRequest = {
  key: "r1",
  target: { kind: "person", name: "planner" },
};
const BUILDER: LinkRequest = {
  key: "r2",
  target: { kind: "person", name: "builder" },
};
const LEAD_AS_R1: LinkRequest = {
  key: "r1",
  target: { kind: "person", name: "lead" },
};

/** A store keeping a text naming the planner, and its link. */
const keptText = () =>
  keptBefore(() =>
    writeFieldDrafts([
      [TEXT, "Ask [@planner](./ref/r1) "],
      [linksKey(TEXT), JSON.stringify([PLANNER])],
    ]),
  );

/** The links the store keeps for the box now. */
function stored(): LinkRequest[] {
  const kept = readFieldDraft(linksKey(TEXT));
  return kept === "" ? [] : JSON.parse(kept);
}

for (const [state, shut] of SHUT) {
  describe(`a box's links, its drafts ${state} as it shows`, () => {
    it("show what was kept once the drafts open", async () => {
      const open = await shut(await keptText());
      const { result } = renderHook(() => useKeptLinks(TEXT));
      expect(result.current[0]).toEqual([]);
      await open();
      expect(result.current[0]).toEqual([PLANNER]);
      expect(stored()).toEqual([PLANNER]);
    });

    it("keep a link picked meanwhile beside the kept ones once the drafts open", async () => {
      const open = await shut(await keptText());
      const { result } = renderHook(() => useKeptLinks(TEXT));
      act(() => result.current[1]((was) => [...was, BUILDER]));
      expect(result.current[0]).toEqual([BUILDER]);
      await open();
      expect(result.current[0]).toEqual([PLANNER, BUILDER]);
      expect(stored()).toEqual([PLANNER, BUILDER]);
    });

    it("give a key picked meanwhile to the newer pick, which the text on screen names", async () => {
      const open = await shut(await keptText());
      const { result } = renderHook(() => useKeptLinks(TEXT));
      act(() => result.current[1]((was) => [...was, LEAD_AS_R1]));
      await open();
      expect(result.current[0]).toEqual([LEAD_AS_R1]);
      expect(stored()).toEqual([LEAD_AS_R1]);
    });

    // A send while shut empties the box's links: the kept ones, never shown,
    // were not sent, and stay with the kept text they belong to.
    it("lose no kept link to a send made meanwhile", async () => {
      const open = await shut(await keptText());
      const { result } = renderHook(() => useKeptLinks(TEXT));
      act(() => result.current[1]((was) => [...was, BUILDER]));
      act(() => result.current[1]([]));
      expect(result.current[0]).toEqual([]);
      await open();
      expect(result.current[0]).toEqual([PLANNER]);
      expect(stored()).toEqual([PLANNER]);
    });
  });
}
