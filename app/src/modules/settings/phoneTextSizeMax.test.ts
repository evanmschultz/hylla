import { describe, expect, it } from "vitest";
import {
  checkPhoneTextSizeMax,
  InvalidPhoneTextSizeMax,
  IOS_TEXT_SIZES,
  PHONE_TEXT_SIZE_MAX_DEFAULT,
  PHONE_TEXT_SIZE_MAX_KEY,
  readPhoneTextSizeMax,
  textScaleWithin,
} from "./phoneTextSizeMax";

describe("the largest iOS text size the phone follows", () => {
  it("ships at extra-extra-extra-large", () => {
    expect(PHONE_TEXT_SIZE_MAX_DEFAULT).toBe("extra-extra-extra-large");
  });

  it("names every iOS text size, smallest to largest", () => {
    expect(IOS_TEXT_SIZES.map((s) => s.id)).toEqual([
      "extra-small",
      "small",
      "medium",
      "large",
      "extra-large",
      "extra-extra-large",
      "extra-extra-extra-large",
      "accessibility-medium",
      "accessibility-large",
      "accessibility-extra-large",
      "accessibility-extra-extra-large",
      "accessibility-extra-extra-extra-large",
    ]);
    const pts = IOS_TEXT_SIZES.map((s) => s.bodyPt);
    expect([...pts].sort((a, b) => a - b)).toEqual(pts);
  });

  it("a nothing-stored phone uses the shipped size, with no fault", () => {
    expect(readPhoneTextSizeMax(undefined)).toEqual({
      size: PHONE_TEXT_SIZE_MAX_DEFAULT,
      fault: null,
    });
  });

  it("a stored size is used", () => {
    expect(readPhoneTextSizeMax("accessibility-large")).toEqual({
      size: "accessibility-large",
      fault: null,
    });
  });

  it("a stored value that is no iOS size is said, and the shipped size runs", () => {
    const read = readPhoneTextSizeMax("huge");
    expect(read.size).toBe(PHONE_TEXT_SIZE_MAX_DEFAULT);
    expect(read.fault).toContain(PHONE_TEXT_SIZE_MAX_KEY);
    expect(read.fault).toContain('"huge"');
  });

  it("refuses to store a value that is no iOS size", () => {
    expect(() => checkPhoneTextSizeMax("huge")).toThrow(
      InvalidPhoneTextSizeMax,
    );
    expect(checkPhoneTextSizeMax("large")).toBe("large");
  });
});

describe("text follows iOS up to the declared size, and stays there above it", () => {
  // iOS body text at Large is 17 pt and at Extra Extra Extra Large 23 pt.
  const XXXL = 23 / 17;

  it("below the declared size, the iOS scale passes through", () => {
    expect(textScaleWithin(1, "extra-extra-extra-large")).toBe(1);
    expect(textScaleWithin(14 / 17, "extra-extra-extra-large")).toBe(14 / 17);
    expect(textScaleWithin(21 / 17, "extra-extra-extra-large")).toBe(21 / 17);
  });

  it("at the declared size, text is that size", () => {
    expect(textScaleWithin(XXXL, "extra-extra-extra-large")).toBeCloseTo(XXXL);
  });

  it("above it, text stays at the declared size", () => {
    expect(textScaleWithin(28 / 17, "extra-extra-extra-large")).toBeCloseTo(
      XXXL,
    );
    expect(textScaleWithin(53 / 17, "extra-extra-extra-large")).toBeCloseTo(
      XXXL,
    );
  });

  it("a larger declared size lets text grow further", () => {
    expect(
      textScaleWithin(53 / 17, "accessibility-extra-extra-extra-large"),
    ).toBeCloseTo(53 / 17);
    expect(textScaleWithin(53 / 17, "accessibility-medium")).toBeCloseTo(
      28 / 17,
    );
  });
});
