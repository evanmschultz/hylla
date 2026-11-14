import { describe, expect, it } from "vitest";
import { openThreadNotice } from "./openCard";

const K = "card/k";
const failures = new Map([[K, "no link"]]);
const waits = new Set([K]);

describe("openThreadNotice", () => {
  it("says the open card's failure and wait", () => {
    expect(openThreadNotice(failures, waits, K)).toEqual({
      threadFailed: "no link",
      threadWaiting: true,
    });
    expect(openThreadNotice(new Map(), new Set(), K)).toEqual({
      threadFailed: null,
      threadWaiting: false,
    });
  });

  it("says nothing with no card to say it on", () => {
    expect(openThreadNotice(failures, waits, null)).toEqual({
      threadFailed: null,
      threadWaiting: false,
    });
  });
});
