import { describe, expect, it } from "vitest";
import { highlight, isHighlightable } from "./chat-code-lezer";

describe("chat code highlighting", () => {
  it("colours languages with a Lezer parser and with a legacy mode", async () => {
    expect(isHighlightable("ts")).toBe(true);
    expect(isHighlightable("yaml")).toBe(true);
    const nodes = await highlight("key: 1", "yaml");
    expect(nodes?.some((n) => n.kind === "text" && n.cls !== "")).toBe(true);
  });

  it("shows PHP as plain text", async () => {
    expect(isHighlightable("php")).toBe(false);
    expect(await highlight("echo 1;", "php")).toBeNull();
  });
});
