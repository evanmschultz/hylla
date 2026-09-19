// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

const PLIST = path.resolve(
  __dirname,
  "../../../mobile/src-tauri/Info.ios.plist",
);

/** The top-level dict's `<key>`/value pairs; a key nested deeper is not the app's. */
function topLevelStrings(xml: string): Map<string, string | null> {
  const doc = new DOMParser().parseFromString(xml, "application/xml");
  const error = doc.querySelector("parsererror");
  if (error) throw new Error(`Info.ios.plist is not XML: ${error.textContent}`);
  const dict = doc.documentElement.firstElementChild;
  if (doc.documentElement.tagName !== "plist" || dict?.tagName !== "dict") {
    throw new Error("Info.ios.plist has no top-level <plist><dict>");
  }
  const out = new Map<string, string | null>();
  const children = [...dict.children];
  for (let i = 0; i < children.length; i += 2) {
    const key = children[i];
    const value = children[i + 1];
    if (key.tagName !== "key" || value === undefined) {
      throw new Error(`Info.ios.plist dict is not key/value pairs at ${i}`);
    }
    out.set(
      key.textContent ?? "",
      value.tagName === "string" ? (value.textContent ?? "") : null,
    );
  }
  return out;
}

describe("iOS Info.plist", () => {
  // iOS refuses any Face ID use, keychain ACL reads included, without this key.
  it("the_ios_plist_declares_a_face_id_usage_description", () => {
    const entries = topLevelStrings(readFileSync(PLIST, "utf8"));
    // Control: the parser reads the camera key the scanner already relies on.
    expect(entries.get("NSCameraUsageDescription")?.trim()).toBeTruthy();

    const faceId = entries.get("NSFaceIDUsageDescription");
    expect(typeof faceId).toBe("string");
    expect(faceId?.trim()).toMatch(/\S{3,}/);
  });
});
