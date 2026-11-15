// @vitest-environment jsdom

import {
  fieldDraftKey,
  installDeviceDrafts,
  installedDeviceDrafts,
  readFieldDraft,
  useFieldDraft,
  writeFieldDrafts,
} from "@/lib/fieldDraft";
import type { LinkRequest } from "@/lib/hylla";
import { asidesOf } from "@/lib/setAside";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { linksKey, useKeptLinks } from "./keptLinks";
import {
  answerToKey,
  keepRecipients,
  readKept,
  useKeptTo,
} from "./keptRecipients";
import { keptBefore, SHUT } from "./shutStore.test-support";

/**
 * Words kept from before, set aside once the drafts open because the person
 * typed over them while shut: the links and To kept with them go aside with
 * them, and the new words keep only what the person picked for them.
 */

afterEach(() => {
  cleanup();
  installDeviceDrafts(null);
});

const CARD = "hylla.work@main/card/aside-parts";
const TEXT = fieldDraftKey("board-answer", CARD, "q1");
const TO = answerToKey(CARD, "q1");
const PLANNER: LinkRequest = {
  key: "r1",
  target: { kind: "person", name: "planner" },
};
const BUILDER: LinkRequest = {
  key: "r2",
  target: { kind: "person", name: "builder" },
};
const OLD = "Ask [@planner](./ref/r1) ";
const NEW = "Tell [@builder](./ref/r2) ";

/** A store keeping a reply to the planner, naming the planner. */
const keptReply = () =>
  keptBefore(() => {
    writeFieldDrafts([
      [TEXT, OLD],
      [linksKey(TEXT), JSON.stringify([PLANNER])],
    ]);
    keepRecipients(TO, ["planner"]);
  });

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

const asides = () => asidesOf(installedDeviceDrafts(), CARD) ?? [];

for (const [state, shut] of SHUT) {
  describe(`words typed over kept ones while the drafts ${state === "still opening" ? "are still opening" : "did not open"}`, () => {
    it("set the kept words aside with their own links and To", async () => {
      const open = await shut(await keptReply());
      const { result } = renderHook(useBox);
      act(() => {
        result.current.setText(NEW);
        result.current.setLinks((was) => [...was, BUILDER]);
      });
      await open();
      await waitFor(() => expect(asides()).toHaveLength(1));
      expect(asides()[0]).toMatchObject({
        text: OLD,
        to: ["planner"],
        links: [PLANNER],
      });
      await waitFor(() => expect(readFieldDraft(TEXT)).toBe(NEW));
      expect(storedLinks()).toEqual([BUILDER]);
      expect(readKept(TO)).toBeNull();
      expect(result.current.links).toEqual([BUILDER]);
      expect(result.current.to).toBeNull();
    });

    it("keep the To picked for the new words", async () => {
      const open = await shut(await keptReply());
      const { result } = renderHook(useBox);
      act(() => {
        result.current.setText(NEW);
        result.current.setTo({ names: ["builder"], seen: null });
      });
      await open();
      await waitFor(() => expect(asides()).toHaveLength(1));
      expect(asides()[0]).toMatchObject({ text: OLD, to: ["planner"] });
      await waitFor(() => expect(readFieldDraft(TEXT)).toBe(NEW));
      expect(readKept(TO)?.names).toEqual(["builder"]);
      expect(storedLinks()).toEqual([]);
      expect(result.current.to?.names).toEqual(["builder"]);
    });
  });
}
