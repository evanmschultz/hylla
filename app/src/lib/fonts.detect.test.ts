// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const FALLBACK = 'ui-monospace, "SF Mono", SFMono-Regular, Menlo, monospace';

/**
 * The `patchedName` of every font in Nerd Fonts v3.4.0
 * (`bin/scripts/lib/fonts.json`). The patcher names a family after one of
 * these, plus the source's own variant written straight on ("NL", "S"), then
 * " Nerd Font", " Nerd Font Mono" or " Nerd Font Propo", or the short " NF",
 * " NFM" or " NFP": "MesloLGS NF", "IosevkaTerm Nerd Font Mono".
 */
const NERD_PATCHED = [
  "0xProto",
  "3270",
  "AdwaitaMono",
  "Agave",
  "AnonymicePro",
  "Arimo",
  "AtkynsonMono",
  "AurulentSansM",
  "BigBlueTerm",
  "BitstromWera",
  "BlexMono",
  "CaskaydiaCove",
  "CaskaydiaMono",
  "CodeNewRoman",
  "ComicShannsMono",
  "CommitMono",
  "Cousine",
  "D2CodingLigature",
  "DaddyTimeMono",
  "DejaVuSansM",
  "DepartureMono",
  "DroidSansM",
  "EnvyCodeR",
  "FantasqueSansM",
  "FiraCode",
  "FiraMono",
  "GeistMono",
  "GoMono",
  "GohuFont",
  "Hack",
  "Hasklug",
  "HeavyData",
  "Hurmit",
  "iMWriting",
  "Inconsolata",
  "InconsolataGo",
  "Inconsolata LGC",
  "IntoneMono",
  "Iosevka",
  "IosevkaTerm",
  "IosevkaTermSlab",
  "JetBrainsMono",
  "Lekton",
  "LiterationMono",
  "Lilex",
  "MartianMono",
  "MesloLG",
  "Monaspice",
  "Monofur",
  "Monoid",
  "Mononoki",
  "M+",
  "Noto",
  "OpenDyslexic",
  "Overpass",
  "ProFont",
  "ProggyClean",
  "RecMono",
  "RobotoMono",
  "ShureTechMono",
  "SauceCodePro",
  "SpaceMono",
  "Symbols",
  "Terminess",
  "Tinos",
  "Ubuntu",
  "UbuntuMono",
  "UbuntuSans",
  "VictorMono",
  "ZedMono",
];
const literal = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const NERD_FAMILY = new RegExp(
  `^(${NERD_PATCHED.map(literal).join("|")})[^ ]* (Nerd Font( Mono| Propo)?|NF[MP]?)$`,
);

/**
 * WebKit as measured in the lane app: `document.fonts.check` answers true for
 * every family, installed or not, while a `local()` face loads only for an
 * installed one.
 */
function machineWith(installed: string[]): void {
  vi.stubGlobal(
    "FontFace",
    class {
      private readonly src: string;
      constructor(_family: string, src: string) {
        this.src = src;
      }
      load() {
        const name = /local\("(.+)"\)/.exec(this.src)?.[1] ?? "";
        return installed.includes(name)
          ? Promise.resolve(this)
          : Promise.reject(new Error(`no ${name}`));
      }
    },
  );
  Object.defineProperty(document, "fonts", {
    configurable: true,
    value: { check: () => true, load: () => Promise.resolve([]) },
  });
}

beforeEach(() => {
  vi.resetModules();
});
afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the auto-detected code face", () => {
  it("is the first INSTALLED candidate, never one the font check only claims", async () => {
    machineWith(["Hack Nerd Font"]);
    const fonts = await import("./fonts");
    expect(await fonts.detectMonoFontFamily()).toBe(
      `"Hack Nerd Font", ${FALLBACK}`,
    );
  });

  it("is the system chain when no candidate is installed", async () => {
    machineWith([]);
    const fonts = await import("./fonts");
    expect(await fonts.detectMonoFontFamily()).toBe(FALLBACK);
  });

  it("a blank face resolves to no installed guess before detection settles", async () => {
    machineWith(["Hack Nerd Font"]);
    const fonts = await import("./fonts");
    expect(fonts.resolveFontFamily("")).toBe(FALLBACK);
    await fonts.ensureMonoFontsLoaded();
    expect(fonts.resolveFontFamily("")).toBe(`"Hack Nerd Font", ${FALLBACK}`);
  });

  it("settles detection without requesting bundled font files", async () => {
    machineWith([]);
    const load = vi.fn(() => Promise.resolve([]));
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: { load },
    });
    const fonts = await import("./fonts");
    const ready = fonts.ensureMonoFontsLoaded();
    expect(fonts.ensureMonoFontsLoaded()).toBe(ready);
    await ready;
    expect(fonts.resolveFontFamily("")).toBe(FALLBACK);
    expect(load).not.toHaveBeenCalled();
  });

  it("asks only for family names Nerd Fonts really installs", async () => {
    const asked: string[] = [];
    vi.stubGlobal(
      "FontFace",
      class {
        constructor(_family: string, src: string) {
          asked.push(/local\("(.+)"\)/.exec(src)?.[1] ?? src);
        }
        load() {
          return Promise.reject(new Error("absent"));
        }
      },
    );
    const fonts = await import("./fonts");
    await fonts.detectMonoFontFamily();
    expect(asked.length).toBeGreaterThan(0);
    // A name no font carries is a font never found: auto-detect skips it.
    expect(asked.filter((n) => !NERD_FAMILY.test(n))).toEqual([]);
  });

  it("finds IosevkaTerm by the family names its files carry", async () => {
    // Read from the installed IosevkaTerm Nerd Font Mono 3.5.1 (Core Text).
    machineWith(["IosevkaTerm Nerd Font Mono"]);
    const fonts = await import("./fonts");
    expect(await fonts.detectMonoFontFamily()).toBe(
      `"IosevkaTerm Nerd Font Mono", ${FALLBACK}`,
    );
  });

  it("the shared style's stand-in is never a guess either", async () => {
    machineWith([]);
    const fonts = await import("./fonts");
    expect(fonts.codeFontStack()).toBe(`var(--code-font-family, ${FALLBACK})`);
  });
});
