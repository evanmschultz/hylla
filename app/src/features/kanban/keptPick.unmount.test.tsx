// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  readFieldDraft,
  useFieldDraft,
} from "@/lib/fieldDraft";
import type { LinkRequest } from "@/lib/hylla";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { useCommentTo } from "./commentTo";
import { linksKey, useKeptLinks } from "./keptLinks";
import {
  answerToKey,
  commentToKey,
  keepRecipients,
  readKept,
  useKeptTo,
} from "./keptRecipients";
import { boardCard } from "./recipients.test-support";
import { keptBefore, SHUT } from "./shutStore.test-support";

const OPEN = boardCard();

/**
 * A pick made while this device's drafts are shut, in a box closed before
 * they open: like the words typed with it, it is kept once they open, over
 * the pick kept from before, and the box opened again shows it.
 */

afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
});

const CARD = "hylla.work@main/card/unmount";
const TEXT = fieldDraftKey("board-answer", CARD, "q1");
const TO = answerToKey(CARD, "q1");
const BUILDER: LinkRequest = {
  key: "r2",
  target: { kind: "person", name: "builder" },
};

/** One reply box: its words, links and To, as the card's reply box holds them. */
function useBox() {
  const [text, setText] = useFieldDraft(TEXT);
  const [links, setLinks] = useKeptLinks(TEXT);
  const [to, setTo] = useKeptTo(TO);
  return { text, setText, links, setLinks, to, setTo };
}

function storedLinks(): LinkRequest[] {
  const kept = readFieldDraft(linksKey(TEXT));
  return kept === "" ? [] : JSON.parse(kept);
}

for (const [state, shut] of SHUT) {
  describe(`a pick made while the drafts ${state === "still opening" ? "are still opening" : "did not open"}, its box closed before they open`, () => {
    it("keeps a picked link with its words", async () => {
      const open = await shut(await keptBefore(() => {}));
      const first = renderHook(useBox);
      act(() => {
        first.result.current.setText("Ask [@builder](./ref/r2) ");
        first.result.current.setLinks((was) => [...was, BUILDER]);
      });
      first.unmount();
      await open();
      expect(readFieldDraft(TEXT)).toBe("Ask [@builder](./ref/r2) ");
      expect(storedLinks()).toEqual([BUILDER]);
      const again = renderHook(useBox);
      expect(again.result.current.text).toBe("Ask [@builder](./ref/r2) ");
      expect(again.result.current.links).toEqual([BUILDER]);
    });

    it("keeps a picked To over the one kept from before", async () => {
      const open = await shut(
        await keptBefore(() => keepRecipients(TO, ["planner"])),
      );
      const first = renderHook(useBox);
      act(() => {
        first.result.current.setText("Yes.");
        first.result.current.setTo({ names: ["builder"], seen: null });
      });
      first.unmount();
      await open();
      expect(readKept(TO)?.names).toEqual(["builder"]);
      const again = renderHook(useBox);
      expect(again.result.current.to?.names).toEqual(["builder"]);
    });

    it("keeps a comment's To picked on an open card closed meanwhile", async () => {
      const key = commentToKey(OPEN.id);
      const text = fieldDraftKey("board-comment", OPEN.id);
      const open = await shut(
        await keptBefore(() => keepRecipients(key, ["planner"])),
      );
      const first = renderHook(() => ({
        box: useFieldDraft(text),
        to: useCommentTo(OPEN.id),
      }));
      act(() => {
        first.result.current.box[1]("Hello");
        first.result.current.to[1](OPEN, ["builder"]);
      });
      expect(first.result.current.to[0]?.names).toEqual(["builder"]);
      first.unmount();
      await open();
      expect(readFieldDraft(text)).toBe("Hello");
      expect(readKept(key)?.names).toEqual(["builder"]);
    });

    it("lets a To the page set give way to the one kept from before", async () => {
      const open = await shut(
        await keptBefore(() => keepRecipients(TO, ["planner"])),
      );
      const first = renderHook(useBox);
      act(() => {
        first.result.current.setTo(
          { names: ["builder"], seen: null },
          { typed: false },
        );
      });
      first.unmount();
      await open();
      expect(readKept(TO)?.names).toEqual(["planner"]);
    });
  });
}
