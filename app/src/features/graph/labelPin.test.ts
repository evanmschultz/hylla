import { describe, expect, it } from "vitest";
import { isPinnedLabel } from "./labelPin";

describe("isPinnedLabel", () => {
  it("pins the selected point", () => {
    expect(isPinnedLabel(3, 3)).toBe(true);
  });

  it("does not pin any other point", () => {
    expect(isPinnedLabel(4, 3)).toBe(false);
  });

  it("pins nothing when nothing is selected", () => {
    expect(isPinnedLabel(0, undefined)).toBe(false);
  });
});
