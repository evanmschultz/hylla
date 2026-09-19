import { describe, expect, it } from "vitest";
import { serverById, serverForLanguage } from "./presets";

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
