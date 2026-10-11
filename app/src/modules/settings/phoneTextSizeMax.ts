import { IOS_BODY_DEFAULT_PX } from "@/mobile/systemTextScale";

/**
 * The largest iOS Text Size the phone's text follows. Above it, text stays at
 * it: a larger size breaks screens that do not reflow yet, and a screen that
 * breaks is worse than text that stops growing.
 */
export const PHONE_TEXT_SIZE_MAX_KEY = "phone.text_size_max";

/**
 * iOS's own names for its Text Size steps, and the body text size each draws
 * at, which is what the phone reads (`-apple-system-body`). Apple's table, so
 * the cap means the same step a person picks in iOS Settings.
 */
export const IOS_TEXT_SIZES = [
  { id: "extra-small", label: "Extra small", bodyPt: 14 },
  { id: "small", label: "Small", bodyPt: 15 },
  { id: "medium", label: "Medium", bodyPt: 16 },
  { id: "large", label: "Large (iOS default)", bodyPt: IOS_BODY_DEFAULT_PX },
  { id: "extra-large", label: "XL", bodyPt: 19 },
  { id: "extra-extra-large", label: "XXL", bodyPt: 21 },
  { id: "extra-extra-extra-large", label: "XXXL", bodyPt: 23 },
  { id: "accessibility-medium", label: "Accessibility 1", bodyPt: 28 },
  { id: "accessibility-large", label: "Accessibility 2", bodyPt: 33 },
  { id: "accessibility-extra-large", label: "Accessibility 3", bodyPt: 40 },
  {
    id: "accessibility-extra-extra-large",
    label: "Accessibility 4",
    bodyPt: 47,
  },
  {
    id: "accessibility-extra-extra-extra-large",
    label: "Accessibility 5",
    bodyPt: 53,
  },
] as const;

export type IosTextSize = (typeof IOS_TEXT_SIZES)[number]["id"];

/** Shipped value; the user can change it. The largest size no screen breaks at. */
export const PHONE_TEXT_SIZE_MAX_DEFAULT: IosTextSize =
  "extra-extra-extra-large";

export class InvalidPhoneTextSizeMax extends Error {
  constructor(value: unknown) {
    super(
      `${PHONE_TEXT_SIZE_MAX_KEY} is ${JSON.stringify(value) ?? String(value)}. Use an iOS text size, such as "${PHONE_TEXT_SIZE_MAX_DEFAULT}".`,
    );
    this.name = "InvalidPhoneTextSizeMax";
  }
}

function find(value: unknown) {
  return IOS_TEXT_SIZES.find((s) => s.id === value);
}

/** Throws rather than store a size no step of iOS has. */
export function checkPhoneTextSizeMax(value: unknown): IosTextSize {
  const size = find(value);
  if (!size) throw new InvalidPhoneTextSizeMax(value);
  return size.id;
}

export type ReadPhoneTextSizeMax = {
  size: IosTextSize;
  fault: string | null;
};

/** A stored value no step of iOS has is reported; the shipped size runs meanwhile. */
export function readPhoneTextSizeMax(stored: unknown): ReadPhoneTextSizeMax {
  if (stored === undefined) {
    return { size: PHONE_TEXT_SIZE_MAX_DEFAULT, fault: null };
  }
  const size = find(stored);
  if (size) return { size: size.id, fault: null };
  return {
    size: PHONE_TEXT_SIZE_MAX_DEFAULT,
    fault: new InvalidPhoneTextSizeMax(stored).message,
  };
}

export function iosTextSizeLabel(id: IosTextSize): string {
  return find(id)?.label ?? id;
}

/** The reader's iOS text scale, no larger than the declared size's. */
export function textScaleWithin(scale: number, max: IosTextSize): number {
  const size = find(max);
  if (!size) throw new InvalidPhoneTextSizeMax(max);
  return Math.min(scale, size.bodyPt / IOS_BODY_DEFAULT_PX);
}
