import { spawnSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { readPngHeader } from "./pngHeader";

// App Store Connect refuses an app whose marketing icon has an alpha channel,
// and `tauri icon` writes every iOS icon with one. The script needs the real
// `tauri icon` and Xcode's Swift, so these checks run on macOS only. The icons
// are read in-process, so the checks start no program per icon.
const onMac = process.platform === "darwin";

const scripts = dirname(fileURLToPath(import.meta.url));
const script = join(scripts, "ios-icons.sh");
const committed = join(scripts, "..", "src-tauri", "gen", "apple", "Assets.xcassets", "AppIcon.appiconset");

/** The pixel size a file name promises: `AppIcon-20x20@3x.png` is 60. */
function promisedPixels(name: string): number {
  if (name === "AppIcon-512@2x.png") return 1024;
  const m = name.match(/^AppIcon-([\d.]+)x[\d.]+@(\d)x(?:-1)?\.png$/);
  if (m === null) throw new Error(`unrecognised icon name ${name}`);
  return Number(m[1]) * Number(m[2]);
}

/** Every file name the committed asset catalogue names. */
function catalogueNames(): string[] {
  const contents = JSON.parse(readFileSync(join(committed, "Contents.json"), "utf8")) as {
    images: { filename: string }[];
  };
  return contents.images.map((i) => i.filename).sort();
}

const pngs = (dir: string) => readdirSync(dir).filter((f) => f.endsWith(".png")).sort();

describe.runIf(onMac)("ios-icons.sh", () => {
  let out: string;
  let run: ReturnType<typeof spawnSync<string>>;
  beforeAll(() => {
    out = mkdtempSync(join(tmpdir(), "ios-icons-"));
    copyFileSync(join(committed, "Contents.json"), join(out, "Contents.json"));
    run = spawnSync("bash", [script, out], { encoding: "utf8" });
  }, 300_000);
  afterAll(() => rmSync(out, { recursive: true, force: true }));

  it("exits 0 and writes every icon the asset catalogue names", () => {
    expect(run.stderr).not.toContain("ios-icons:");
    expect(run.status).toBe(0);
    expect(pngs(out)).toEqual(catalogueNames());
  });

  it("writes every icon with no alpha channel", () => {
    expect(pngs(out)).toEqual(catalogueNames());
    const withAlpha = pngs(out).filter((f) => readPngHeader(join(out, f)).hasAlpha);
    expect(withAlpha).toEqual([]);
  });

  it("writes every icon at the size its name promises", () => {
    expect(pngs(out)).toEqual(catalogueNames());
    for (const f of pngs(out)) {
      const want = promisedPixels(f);
      const { width, height } = readPngHeader(join(out, f));
      expect([f, width, height]).toEqual([f, want, want]);
    }
  });

  it("refuses an icon set whose catalogue names a file tauri did not write", () => {
    const dir = mkdtempSync(join(tmpdir(), "ios-icons-extra-"));
    try {
      const contents = readFileSync(join(committed, "Contents.json"), "utf8").replace(
        '"AppIcon-512@2x.png"',
        '"AppIcon-missing.png"',
      );
      writeFileSync(join(dir, "Contents.json"), contents);
      const refused = spawnSync("bash", [script, dir], { encoding: "utf8" });
      expect(refused.status).toBe(2);
      expect(refused.stderr).toContain("AppIcon-missing.png");
      expect(pngs(dir)).toEqual([]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 300_000);

  it("refuses a destination that is not a directory", () => {
    const refused = spawnSync("bash", [script, join(tmpdir(), "ios-icons-no-such-dir")], { encoding: "utf8" });
    expect(refused.status).toBe(2);
    expect(refused.stderr).toContain("not a directory");
  });
});

describe.runIf(onMac)("the committed iOS icon set", () => {
  it("has no alpha channel in any icon, so App Store Connect accepts it", () => {
    expect(pngs(committed)).toEqual(catalogueNames());
    const withAlpha = pngs(committed).filter((f) => readPngHeader(join(committed, f)).hasAlpha);
    expect(withAlpha).toEqual([]);
  });

  it("holds exactly the icons its catalogue names", () => {
    expect(pngs(committed)).toEqual(catalogueNames());
  });
});
