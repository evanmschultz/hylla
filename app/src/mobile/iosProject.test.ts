import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

/**
 * The generated Xcode project carries the app's release identity. Regenerating
 * it (`tauri ios init`, a dev build) rewrites the bundle id and can stamp a
 * signing team; either, committed, ships the wrong app or someone's team id.
 *
 * An ALLOWLIST, not a list of bad forms: every line naming an identity or
 * signing key must be one of the exact lines below, in the config it belongs
 * to, exactly as many times. Xcode has more spellings than any enumeration.
 */
const PBXPROJ = path.resolve(
  __dirname,
  "../../../mobile/src-tauri/gen/apple/hylla-mobile.xcodeproj/project.pbxproj",
);

/** Case-insensitive substring: quoting, brackets and spacing cannot hide a key. */
const WATCHED =
  /PRODUCT_BUNDLE_IDENTIFIER|PRODUCT_NAME|DEVELOPMENT_TEAM|DevelopmentTeam|PROVISIONING_PROFILE|CODE_SIGN_IDENTITY|INFOPLIST_KEY_CFBundleDisplayName/i;

const TARGET_LINES = [
  'CODE_SIGN_IDENTITY = "iPhone Developer";',
  "PRODUCT_BUNDLE_IDENTIFIER = io.hylla.mobile;",
  'PRODUCT_NAME = "Hylla";',
];
const PROJECT_LINES = ['PRODUCT_NAME = "$(TARGET_NAME)";'];

/** Watched lines per `<owner>/<config>`; anything elsewhere is `outside`. */
const EXPECTED: Record<string, string[]> = {
  "target/debug": TARGET_LINES,
  "target/release": TARGET_LINES,
  "project/debug": PROJECT_LINES,
  "project/release": PROJECT_LINES,
};

const OWNERS: Record<string, string> = {
  'PBXNativeTarget "hylla-mobile_iOS"': "target",
  'PBXProject "hylla-mobile"': "project",
};

/** Config id → owner, from each XCConfigurationList. */
function configOwners(pbx: string): Map<string, string> {
  const owners = new Map<string, string>();
  for (const [, comment, ids] of pbx.matchAll(
    /\/\* Build configuration list for ([^*]*?) \*\/ = \{\s*isa = XCConfigurationList;\s*buildConfigurations = \(([^)]*)\)/g,
  )) {
    const owner = OWNERS[comment] ?? `unknown list ${comment}`;
    for (const [id] of ids.matchAll(/\b[0-9A-F]{24}\b/g)) owners.set(id, owner);
  }
  return owners;
}

/** Every way `pbx` differs from the allowlist; empty when it holds. */
function identityProblems(pbx: string): string[] {
  const owners = configOwners(pbx);
  const lines = pbx.split("\n");
  const found = new Map<string, string[]>();
  let block: { id: string; start: number } | null = null;
  const blockLabel = (start: number, end: number, id: string) => {
    const body = lines.slice(start, end + 1);
    if (!body.some((l) => /^\t\t\tisa = XCBuildConfiguration;$/.test(l)))
      return "outside";
    const name = body
      .map((l) => /^\t\t\tname = "?([^";]+)"?;$/.exec(l))
      .find(Boolean);
    return `${owners.get(id) ?? `unlisted ${id}`}/${name ? name[1] : "unnamed"}`;
  };

  // Blocks first, so each watched line is tagged by the config that holds it.
  const labels: string[] = lines.map(() => "outside");
  lines.forEach((line, i) => {
    const open = /^\t\t([0-9A-F]{24}) \/\*.*\*\/ = \{$/.exec(line);
    if (open) block = { id: open[1], start: i };
    else if (block && /^\t\t\};$/.test(line)) {
      const label = blockLabel(block.start, i, block.id);
      for (let j = block.start; j <= i; j++) labels[j] = label;
      block = null;
    }
  });

  const problems: string[] = [];
  lines.forEach((line, i) => {
    if (!WATCHED.test(line)) return;
    const label = labels[i];
    const text = line.trim();
    if (!(EXPECTED[label] ?? []).includes(text))
      problems.push(`line ${i + 1} not allowed in ${label}: ${text}`);
    found.set(label, [...(found.get(label) ?? []), text]);
  });

  for (const label of new Set([...Object.keys(EXPECTED), ...found.keys()])) {
    const want = [...(EXPECTED[label] ?? [])].sort();
    const got = [...(found.get(label) ?? [])].sort();
    if (want.join("\n") !== got.join("\n"))
      problems.push(
        `${label}: expected [${want.join(" | ")}], found [${got.join(" | ")}]`,
      );
  }
  return problems;
}

describe("iOS Xcode project identity", () => {
  const pbx = readFileSync(PBXPROJ, "utf8");

  it("every identity and signing line is exactly an allowed one", () => {
    expect(identityProblems(pbx)).toEqual([]);
  });

  it("the check refuses every other form (positive control)", () => {
    const anchor = 'PRODUCT_NAME = "Hylla";';
    expect(pbx.split(anchor)).toHaveLength(3);
    const withLine = (line: string) =>
      pbx.replace(anchor, `${anchor}\n\t\t\t\t${line}`);

    const forms = [
      "DEVELOPMENT_TEAM = ABCDE12345;",
      "DEVELOPMENT_TEAM=ABCDE12345;",
      '"DEVELOPMENT_TEAM" = ABCDE12345;',
      '"DEVELOPMENT_TEAM[sdk=iphoneos*]" = ABCDE12345;',
      '"DEVELOPMENT_TEAM[sdk=iphoneos*]" = "";',
      '"DEVELOPMENT_TEAM[sdk=iphoneos*][arch=arm64]" = ABCDE12345;',
      "DevelopmentTeam = ABCDE12345;",
      'DevelopmentTeamName = "Someone";',
      'PROVISIONING_PROFILE_SPECIFIER = "Evan Dev";',
      'INFOPLIST_KEY_CFBundleDisplayName = "Hylla Test";',
      'CODE_SIGN_IDENTITY = "Apple Development";',
      '"PRODUCT_BUNDLE_IDENTIFIER[sdk=iphoneos*]" = io.hylla.mobile.test;',
      '"PRODUCT_BUNDLE_IDENTIFIER[sdk=iphoneos*]"=io.hylla.mobile.test;',
      "PRODUCT_BUNDLE_IDENTIFIER[sdk=iphoneos*] = io.hylla.mobile.test;",
      '"PRODUCT_BUNDLE_IDENTIFIER[sdk=iphoneos*][arch=arm64]" = io.hylla.mobile.test;',
      '"PRODUCT_NAME[sdk=iphoneos*]" = "Hylla Test";',
      '"PRODUCT_NAME[sdk=iphoneos*][arch=*]" = "Hylla Test";',
      "PRODUCT_BUNDLE_IDENTIFIER = io.hylla.mobile.test;",
      'PRODUCT_NAME = "Hylla Test";',
    ];
    for (const form of forms)
      expect(identityProblems(withLine(form)), form).toContain(
        `line 280 not allowed in target/release: ${form}`,
      );

    // A repeated allowed line is still a second setting: the count catches it.
    for (const repeat of [
      "PRODUCT_BUNDLE_IDENTIFIER = io.hylla.mobile;",
      anchor,
    ])
      expect(identityProblems(withLine(repeat)).join(), repeat).toMatch(
        /^target\/release: expected/,
      );

    // Rewritten in place, and a key outside any build configuration.
    expect(
      identityProblems(
        pbx.replace(
          "PRODUCT_BUNDLE_IDENTIFIER = io.hylla.mobile;",
          "PRODUCT_BUNDLE_IDENTIFIER = io.hylla.mobile.test;",
        ),
      ).join(),
    ).toMatch(/not allowed in target\/release/);
    expect(
      identityProblems(
        pbx.replace(
          "TargetAttributes = {",
          "TargetAttributes = {\n\t\t\t\t\tDevelopmentTeam = ABCDE12345;",
        ),
      ).join(),
    ).toMatch(/not allowed in outside: DevelopmentTeam = ABCDE12345;/);
  });
});
