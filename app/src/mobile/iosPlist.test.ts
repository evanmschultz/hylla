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

  // WKWebView's own picture menu offers "Save to Photos", and iOS aborts the
  // whole app on that save without this key: the crash a phone report showed
  // after a long press on a card's picture.
  it("the_ios_plist_declares_a_photo_library_add_usage_description", () => {
    const entries = topLevelStrings(readFileSync(PLIST, "utf8"));
    const add = entries.get("NSPhotoLibraryAddUsageDescription");
    expect(typeof add).toBe("string");
    expect(add?.trim()).toMatch(/\S{3,}/);
  });
});

const SRC_TAURI = path.resolve(__dirname, "../../../mobile/src-tauri");

/** Every `CFBundleURLSchemes` string a plist registers, at any depth. */
function urlSchemes(file: string): string[] {
  const doc = new DOMParser().parseFromString(
    readFileSync(path.join(SRC_TAURI, file), "utf8"),
    "application/xml",
  );
  if (doc.querySelector("parsererror")) throw new Error(`${file} is not XML`);
  return [...doc.querySelectorAll("key")]
    .filter((k) => k.textContent === "CFBundleURLSchemes")
    .flatMap((k) =>
      [...(k.nextElementSibling?.querySelectorAll("string") ?? [])].map(
        (s) => s.textContent ?? "",
      ),
    );
}

type Conf = {
  bundle?: { iOS?: { infoPlist?: string } };
  plugins?: { "hylla-link"?: { scheme?: string } };
};

function conf(file: string): Conf {
  return JSON.parse(readFileSync(path.join(SRC_TAURI, file), "utf8")) as Conf;
}

describe("question link schemes", () => {
  // The desktop's stable root sends `hylla://`, its dev root `hylla-dev://`
  // (`crates/hylla-settings/src/question_link.rs`): each build registers only
  // its own, so iOS can never hand one build the other's link.
  it("each build registers exactly its own scheme and parses that one", () => {
    const stable = conf("tauri.conf.json");
    const dev = conf("tauri.dev.conf.json");
    // The dev overlay replaces the template rather than adding to it.
    expect(dev.bundle?.iOS?.infoPlist).not.toBe(stable.bundle?.iOS?.infoPlist);

    for (const [build, want] of [
      [stable, "hylla"],
      [dev, "hylla-dev"],
    ] as const) {
      const plist =
        build.bundle?.iOS?.infoPlist ?? stable.bundle?.iOS?.infoPlist;
      expect(plist).toBeTruthy();
      expect(urlSchemes(plist as string)).toEqual([want]);
      expect(build.plugins?.["hylla-link"]?.scheme).toBe(want);
    }
    // Info.ios.plist merges into both builds, so a scheme there would reach both.
    expect(urlSchemes("Info.ios.plist")).toEqual([]);
  });
});
