// @vitest-environment jsdom

import { readdirSync, readFileSync } from "node:fs";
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

/**
 * The phone does no work in the background: a notification carries only its
 * small packet, and opening the app reads the rest from the desktop. Every
 * way iOS offers to wake an app unseen is absent: no background mode, no
 * scheduled task, no silent push handler.
 */
describe("no background work", () => {
  /** Every plist and entitlements file the iOS builds are made from. */
  const CONFIG = [
    "Info.ios.plist",
    "ios-template/Info.dev.plist",
    "ios-template/Info.identity.plist",
    "gen/apple/hylla-mobile_iOS/Info.plist",
    "gen/apple/hylla-mobile_iOS/hylla-mobile_iOS.entitlements",
  ];
  /** Every Swift file under `dir`, relative to `SRC_TAURI`. */
  function swiftUnder(dir: string): string[] {
    const full = path.join(SRC_TAURI, dir);
    return readdirSync(full, { recursive: true, encoding: "utf8" })
      .filter((f) => f.endsWith(".swift"))
      .map((f) => path.join(dir, f))
      .sort();
  }
  /**
   * The phone's own native code: every Swift source of every plugin, found,
   * so a new file is scanned without a line here.
   */
  const NATIVE = [
    ...swiftUnder("push/ios/Sources"),
    ...readdirSync(path.join(SRC_TAURI, "plugins")).flatMap((p) =>
      swiftUnder(path.join("plugins", p, "ios/Sources")),
    ),
    "gen/apple/Sources/hylla-mobile/main.mm",
  ];

  it("the native scan finds every plugin's Swift sources", () => {
    for (const known of [
      "push/ios/Sources/HyllaPushPlugin.swift",
      "plugins/hylla-markup/ios/Sources/MarkupPlugin.swift",
      "plugins/hylla-markup/ios/Sources/InkPadScreen.swift",
    ]) {
      expect(NATIVE, known).toContain(known);
    }
  });
  const BACKGROUND_KEYS = [
    "UIBackgroundModes",
    "BGTaskSchedulerPermittedIdentifiers",
  ];
  const BACKGROUND_APIS = [
    "BGTaskScheduler",
    "BGAppRefreshTask",
    "BGProcessingTask",
    "beginBackgroundTask",
    "setMinimumBackgroundFetchInterval",
    "performFetchWithCompletionHandler",
    "fetchCompletionHandler",
    "content-available",
  ];

  /** Every `<key>` at any depth of a plist. */
  function keys(xml: string, file: string): string[] {
    const doc = new DOMParser().parseFromString(xml, "application/xml");
    if (doc.querySelector("parsererror")) throw new Error(`${file} is not XML`);
    return [...doc.querySelectorAll("key")].map((k) => k.textContent ?? "");
  }

  /** The background APIs `source` names, outside its comments. */
  function backgroundApis(source: string): string[] {
    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");
    return BACKGROUND_APIS.filter((api) => code.includes(api));
  }

  it("the checks see a background key and a background API when one is there", () => {
    const planted =
      "<plist><dict><key>UIBackgroundModes</key><array><string>fetch</string></array></dict></plist>";
    expect(
      keys(planted, "planted").filter((k) => BACKGROUND_KEYS.includes(k)),
    ).toEqual(["UIBackgroundModes"]);
    expect(
      backgroundApis(
        "// BGTaskScheduler is named here only\nBGTaskScheduler.shared.submit(r)",
      ),
    ).toEqual(["BGTaskScheduler"]);
    expect(backgroundApis("// BGTaskScheduler in a comment")).toEqual([]);
  });

  it("no iOS build declares a background mode or a scheduled task", () => {
    for (const file of CONFIG) {
      const found = keys(
        readFileSync(path.join(SRC_TAURI, file), "utf8"),
        file,
      );
      // Control: each file is read as a plist with keys at all.
      expect(found.length, file).toBeGreaterThan(0);
      expect(
        found.filter((k) => BACKGROUND_KEYS.includes(k)),
        file,
      ).toEqual([]);
    }
  });

  it("the phone's native code asks iOS for no background time", () => {
    for (const file of NATIVE) {
      const source = readFileSync(path.join(SRC_TAURI, file), "utf8");
      expect(source.length, file).toBeGreaterThan(0);
      expect(backgroundApis(source), file).toEqual([]);
    }
  });
});
