import { describe, expect, it } from "vitest";
import { kept, keptCard } from "./keptCard";

const entry = (id: string, body = `text of ${id}`) => ({
  id,
  author: "lead",
  body,
  to: ["developer"],
  links: [{ target: { kind: "card", id: "k9" } }],
});

const card = (comments: ReturnType<typeof entry>[]) => ({
  id: "k1",
  title: "Release name",
  writers: ["lead", "developer"],
  comments,
  questions: [{ id: "q1", answers: [entry("a1")] }],
  outcomes: [] as ReturnType<typeof entry>[],
});

/** A read of the same thing: new objects throughout, as JSON gives. */
const again = <T>(v: T): T => JSON.parse(JSON.stringify(v));

describe("keptCard", () => {
  it("hands back the held card when nothing differs at all", () => {
    const held = card([entry("c1"), entry("c2")]);
    expect(keptCard(held, again(held))).toBe(held);
  });

  it("takes the read whole when nothing is held", () => {
    const now = card([entry("c1")]);
    expect(keptCard(undefined, now)).toBe(now);
  });

  it("keeps the held entries that did not change, and takes the changed one", () => {
    const held = card([entry("c1"), entry("c2"), entry("c3")]);
    const read = again(held);
    read.comments[1].body = "edited";
    const shown = keptCard(held, read);
    expect(shown).not.toBe(held);
    expect(shown).toEqual(read);
    expect(shown.comments).not.toBe(held.comments);
    expect(shown.comments[0]).toBe(held.comments[0]);
    expect(shown.comments[1]).not.toBe(held.comments[1]);
    expect(shown.comments[1].body).toBe("edited");
    // The changed entry keeps its unchanged parts.
    expect(shown.comments[1].links).toBe(held.comments[1].links);
    expect(shown.comments[2]).toBe(held.comments[2]);
    // Untouched parts of the card are the held ones.
    expect(shown.questions).toBe(held.questions);
    expect(shown.writers).toBe(held.writers);
  });

  it("follows the read's order, additions and removals exactly", () => {
    const held = card([entry("c1"), entry("c2"), entry("c3")]);
    const read = card([entry("c3"), entry("c1"), entry("c4")]);
    const shown = keptCard(held, read);
    expect(shown).toEqual(read);
    expect(shown.comments.map((e) => e.id)).toEqual(["c3", "c1", "c4"]);
    expect(shown.comments[0]).toBe(held.comments[2]);
    expect(shown.comments[1]).toBe(held.comments[0]);
    expect(shown.comments[2]).toBe(read.comments[2]);
  });

  it("an appended comment leaves every old one the held object", () => {
    const held = card([entry("c1"), entry("c2")]);
    const read = again(card([entry("c1"), entry("c2"), entry("c3")]));
    const shown = keptCard(held, read);
    expect(shown.comments[0]).toBe(held.comments[0]);
    expect(shown.comments[1]).toBe(held.comments[1]);
    expect(shown.comments[2]).toBe(read.comments[2]);
  });

  it("an answer added to a question changes that question alone", () => {
    const held = {
      ...card([]),
      questions: [
        { id: "q1", answers: [] as ReturnType<typeof entry>[] },
        { id: "q2", answers: [] as ReturnType<typeof entry>[] },
      ],
    };
    const read = again(held);
    read.questions[0].answers.push(entry("a1"));
    const shown = keptCard(held, read);
    expect(shown.questions[0]).not.toBe(held.questions[0]);
    expect(shown.questions[0].answers).toHaveLength(1);
    expect(shown.questions[1]).toBe(held.questions[1]);
  });

  it("a field the read adds or drops is never kept from before", () => {
    const held: Record<string, unknown> = { id: "k1", stale: true };
    expect(kept(held, { id: "k1" })).toEqual({ id: "k1" });
    expect(kept({ id: "k1" }, { id: "k1", error: undefined })).toHaveProperty(
      "error",
    );
  });

  it("a value that differs in kind is the read's own", () => {
    expect(kept({ a: [1] }, { a: { 0: 1 } })).toEqual({ a: { 0: 1 } });
    expect(kept({ a: null }, { a: {} })).toEqual({ a: {} });
    expect(kept([1, 2], [1, 2, 3])).toEqual([1, 2, 3]);
    const at = new Date(0);
    // Not plain data: kept only when it is the very same object.
    expect(kept({ at: new Date(0) }, { at }).at).toBe(at);
  });
});
