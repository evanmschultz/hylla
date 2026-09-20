import { describe, expect, it } from "vitest";
import { teraxDefault } from "./terax-default";

describe("default theme", () => {
  it("is shown as Hylla Default and keeps its stored id", () => {
    expect(teraxDefault.name).toBe("Hylla Default");
    expect(teraxDefault.id).toBe("terax-default");
    expect(teraxDefault.description ?? "").not.toMatch(/terax/i);
  });
});
