import { describe, expect, it } from "vitest";
import { type NamedQuestion, replyLabel } from "./replyLabel";

const q = (
  id: string,
  title: string,
  author = "orchestrator",
  time: string | null = "10:42",
): NamedQuestion => ({ id, title, author, time });

const words = (l: { lead: string; rest: string }) => `${l.lead}${l.rest}`;

describe("the reply box's label", () => {
  it("names a question alone on the card by its title", () => {
    const one = q("a", "Pick the release name");
    expect(words(replyLabel(one, [one]))).toBe(
      "Your reply to: Pick the release name",
    );
  });

  it("names each of two questions by its own title only", () => {
    const a = q("a", "Pick the release name");
    const b = q("b", "Which name ships?");
    expect(words(replyLabel(a, [a, b]))).toBe(
      "Your reply to: Pick the release name",
    );
    expect(words(replyLabel(b, [a, b]))).toBe(
      "Your reply to: Which name ships?",
    );
  });

  it("adds who asked where the titles are equal and the askers differ", () => {
    const a = q("a", "Pick the release name", "orchestrator");
    const b = q("b", "Pick the release name", "planner");
    const la = replyLabel(a, [a, b]);
    const lb = replyLabel(b, [a, b]);
    expect(la).toEqual({
      lead: "Your reply to: Pick the release name",
      rest: " · asked by orchestrator",
    });
    expect(words(lb)).toBe(
      "Your reply to: Pick the release name · asked by planner",
    );
  });

  it("adds when it was asked where the same person asked both", () => {
    const a = q("a", "Pick the release name", "orchestrator", "09:15");
    const b = q("b", "Pick the release name", "orchestrator", "10:42");
    expect(words(replyLabel(a, [a, b]))).toBe(
      "Your reply to: Pick the release name · asked by orchestrator · 09:15",
    );
    expect(words(replyLabel(b, [a, b]))).toBe(
      "Your reply to: Pick the release name · asked by orchestrator · 10:42",
    );
  });

  it("still tells them apart where only one has a time", () => {
    const a = q("a", "Pick the release name", "orchestrator", null);
    const b = q("b", "Pick the release name", "orchestrator", "10:42");
    const la = words(replyLabel(a, [a, b]));
    const lb = words(replyLabel(b, [a, b]));
    expect(la).toBe(
      "Your reply to: Pick the release name · asked by orchestrator",
    );
    expect(lb).toBe(
      "Your reply to: Pick the release name · asked by orchestrator · 10:42",
    );
    expect(la).not.toBe(lb);
  });

  it("compares only with open questions it is given, not with itself", () => {
    const a = q("a", "Pick the release name");
    expect(words(replyLabel(a, []))).toBe(
      "Your reply to: Pick the release name",
    );
  });
});
