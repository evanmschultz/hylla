import { describe, expect, it } from "vitest";
import { teraxDefault } from "./terax-default";

describe("the Terax theme", () => {
  // Terax's default is one theme among many here; the name is the credit
  // Apache-2.0 §4 obliges, and the id is what a user's selection persists as.
  it("is shown as Terax and keeps its stored id", () => {
    expect(teraxDefault.name).toBe("Terax");
    expect(teraxDefault.id).toBe("terax-default");
  });
});
