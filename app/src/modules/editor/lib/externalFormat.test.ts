import { describe, expect, it } from "vitest";
import {
  FORMATTERS,
  isKnownFormatter,
  resolveFormatter,
} from "./externalFormat";

const prefs = (
  global: Parameters<typeof resolveFormatter>[1]["editorFormatter"],
  byLang: Record<string, never> | Record<string, "ruff" | "prettier"> = {},
) => ({ editorFormatter: global, editorFormatterByLang: byLang });

/** Prefs as stored on disk: any string, even one no build knows. */
const stored = (global: string, byLang: Record<string, string> = {}) =>
  ({ editorFormatter: global, editorFormatterByLang: byLang }) as Parameters<
    typeof resolveFormatter
  >[1];

describe("resolveFormatter", () => {
  it("explicit override wins over the global default", () => {
    expect(resolveFormatter("py", prefs("biome", { py: "ruff" }))).toBe("ruff");
  });

  it("global external applies only to languages it understands", () => {
    expect(resolveFormatter("ts", prefs("biome"))).toBe("biome");
    expect(resolveFormatter("py", prefs("biome"))).toBe("lsp");
    expect(resolveFormatter("rs", prefs("prettier"))).toBe("lsp");
  });

  it("lsp and custom globals always apply", () => {
    expect(resolveFormatter("py", prefs("lsp"))).toBe("lsp");
    expect(resolveFormatter("py", prefs("custom"))).toBe("custom");
  });

  it("unknown language falls back to lsp for external globals", () => {
    expect(resolveFormatter(null, prefs("biome"))).toBe("lsp");
  });

  it("falls back to lsp for a stored formatter no build knows", () => {
    expect(resolveFormatter("c", stored("clang-format"))).toBe("lsp");
    expect(resolveFormatter("ts", stored("zigfmt"))).toBe("lsp");
    expect(resolveFormatter("zig", stored("biome", { zig: "zigfmt" }))).toBe(
      "lsp",
    );
  });
});

// Formatters cover the languages ingest serves, plus the non-programming
// file kinds still waiting on the developer's word. A fork merge must not
// bring back one for any other language.
const KEPT_LANGUAGES = new Set([
  "js",
  "jsx",
  "ts",
  "tsx",
  "py",
  "rs",
  "go",
  "json",
  "css",
  "html",
  "md",
  "yaml",
  "sh",
  "bash",
  "zsh",
]);

describe("formatter list", () => {
  it("holds only the kept formatters", () => {
    expect(Object.keys(FORMATTERS)).toEqual([
      "biome",
      "prettier",
      "ruff",
      "rustfmt",
      "gofmt",
      "shfmt",
    ]);
  });

  it("formats no language outside the kept set", () => {
    const langs = Object.values(FORMATTERS).flatMap((f) => [...f.langs]);
    expect(langs.filter((l) => !KEPT_LANGUAGES.has(l))).toEqual([]);
  });

  it("knows lsp, custom and every listed formatter, and nothing else", () => {
    for (const id of ["lsp", "custom", ...Object.keys(FORMATTERS)]) {
      expect(isKnownFormatter(id)).toBe(true);
    }
    for (const id of ["clang-format", "zigfmt", "toString", ""]) {
      expect(isKnownFormatter(id)).toBe(false);
    }
  });
});
