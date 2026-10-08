import { describe, expect, it } from "vitest";
import {
  DELIVERY_LINE,
  DELIVERY_WORDS,
  defaultRecipients,
  deliveryGroups,
  deliveryOf,
  pickableRecipients,
  receiptAt,
  replyRecipients,
  respondAllDiffers,
  respondAllTo,
  respondTo,
} from "./recipients";

const ME = "developer";

describe("who a write goes to (DL-554, DL-555 item 3)", () => {
  it("a new card or comment goes to the default recipients, never to the person", () => {
    expect(defaultRecipients(["lead", ME, "lead", "ops"], ME)).toEqual([
      "lead",
      "ops",
    ]);
    expect(defaultRecipients([], ME)).toEqual([]);
  });

  it("a reply goes to whoever asked, then the default recipients, each once", () => {
    expect(replyRecipients("builder", ["lead", "builder"], ME)).toEqual([
      "builder",
      "lead",
    ]);
    // A reply to the person's own question goes to the defaults alone.
    expect(replyRecipients(ME, ["lead"], ME)).toEqual(["lead"]);
  });

  it("offers the default recipients and the card's writers, never the person", () => {
    expect(
      pickableRecipients(["lead"], ["builder", ME, "lead", "planner"], ME),
    ).toEqual(["lead", "builder", "planner"]);
  });

  it("Respond is the entry's author and nobody else", () => {
    expect(respondTo("builder")).toEqual(["builder"]);
  });

  it("Respond all is every writer but the person, and adds no default", () => {
    expect(respondAllTo(["builder", ME, "planner"], ME)).toEqual([
      "builder",
      "planner",
    ]);
  });

  it("Respond all is offered only when it reaches someone Respond does not", () => {
    expect(respondAllDiffers(["builder", ME], "builder", ME)).toBe(false);
    expect(respondAllDiffers(["builder", ME, "planner"], "builder", ME)).toBe(
      true,
    );
  });
});

describe("how far an item has got (DL-439 item 7)", () => {
  const at = (s: number) => `2026-10-07T12:00:0${s}Z`;
  const item = {
    to: ["lead", "builder", "planner", "ops"],
    sent_at: at(0),
    receipts: [
      { to: "lead", stage: "delivered" as const, at: at(1) },
      { to: "builder", stage: "delivered" as const, at: at(2) },
      { to: "lead", stage: "received" as const, at: at(3) },
      // Received without a delivered receipt still reads as received.
      { to: "ops", stage: "received" as const, at: at(4) },
    ],
  };

  it("reads each recipient's own receipts and no one else's", () => {
    expect(item.to.map((n) => deliveryOf(item, n))).toEqual([
      "received",
      "delivered",
      "pending",
      "received",
    ]);
    expect(receiptAt(item, "lead", "received")).toBe(at(3));
    expect(receiptAt(item, "planner", "delivered")).toBeNull();
  });

  it("groups recipients by state, in the order they were picked", () => {
    expect(deliveryGroups(item)).toEqual([
      { state: "received", names: ["lead", "ops"] },
      { state: "delivered", names: ["builder"] },
      { state: "pending", names: ["planner"] },
    ]);
    expect(deliveryGroups({})).toEqual([]);
  });

  it("says each state in its own words", () => {
    expect(DELIVERY_WORDS).toEqual({
      pending: "Not delivered yet",
      delivered: "Delivered, not yet received",
      received: "Received",
    });
    // On an item's one line, ahead of the names, short enough for a narrow
    // pane.
    expect(DELIVERY_LINE).toEqual({
      pending: "Not delivered to",
      delivered: "Delivered to",
      received: "Received by",
    });
  });
});
