import { describe, expect, it } from "vitest";
import { LSP_PRESETS, serverById, serverForLanguage } from "./presets";

describe("typescript preset", () => {
  it("launches TypeScript 7's own language server", () => {
    const preset = serverById("typescript", []);
    expect(preset?.command).toBe("tsc");
    expect(preset?.args).toEqual(["--lsp", "--stdio"]);
    expect(preset?.install?.command).toBe("npm install -g typescript@7");
  });

  it("carries no tsserver-only initialization options", () => {
    expect(serverById("typescript", [])?.initializationOptions).toBeUndefined();
  });

  it("serves every TypeScript and JavaScript file kind", () => {
    for (const lang of ["ts", "tsx", "js", "jsx"]) {
      expect(serverForLanguage(lang, [])?.id).toBe("typescript");
    }
  });

  it("names no typescript-language-server anywhere in the preset", () => {
    expect(JSON.stringify(serverById("typescript", []))).not.toContain(
      "typescript-language-server",
    );
  });
});

// Presets cover the languages ingest serves, plus the non-programming file
// kinds still waiting on the developer's word. A fork merge must not bring
// back a server for any other language.
const KEPT_PRESETS = [
  "typescript",
  "rust-analyzer",
  "pyright",
  "ruff",
  "gopls",
  "yaml-ls",
  "bash-ls",
  "json-ls",
  "css-ls",
  "html-ls",
];

const KEPT_LANGUAGES = new Set([
  "ts",
  "tsx",
  "js",
  "jsx",
  "rs",
  "py",
  "go",
  "yaml",
  "yml",
  "sh",
  "bash",
  "zsh",
  "json",
  "css",
  "scss",
  "less",
  "html",
]);

describe("preset list", () => {
  it("holds only the kept presets", () => {
    expect(LSP_PRESETS.map((p) => p.id)).toEqual(KEPT_PRESETS);
  });

  it("serves no language outside the kept set", () => {
    const served = LSP_PRESETS.flatMap((p) => Object.keys(p.languages));
    expect(served.filter((l) => !KEPT_LANGUAGES.has(l))).toEqual([]);
  });
});

describe("a stored setting that names a removed preset", () => {
  const stale = {
    clangd: "enabled",
    "vue-ls": "enabled",
    intelephense: "dismissed",
  };

  it("finds no server for that language", () => {
    expect(serverById("clangd", [])).toBeNull();
    expect(serverForLanguage("c", [], stale)).toBeNull();
    expect(serverForLanguage("vue", [], stale)).toBeNull();
    expect(serverForLanguage("php", [], stale)).toBeNull();
  });

  it("leaves the kept presets working", () => {
    expect(serverForLanguage("ts", [], stale)?.id).toBe("typescript");
    expect(serverForLanguage("py", [], { ...stale, ruff: "enabled" })?.id).toBe(
      "ruff",
    );
  });
});
