import { LEGACY_THEME_FILE_EXT } from "@/modules/theme/themeFileExt";
import type { LanguageSupport } from "@codemirror/language";
import { describe, expect, it } from "vitest";
import { resolveDisplayName, resolveLanguage } from "./languageResolver";

describe("resolveDisplayName", () => {
  it("resolves real extensions", () => {
    expect(resolveDisplayName("App.tsx")).toBe("TypeScript React");
    expect(resolveDisplayName("main.go")).toBe("Go");
    expect(resolveDisplayName("README.md")).toBe("Markdown");
    expect(resolveDisplayName("query.sql")).toBe("SQL");
  });

  it("strips directories before resolving", () => {
    expect(resolveDisplayName("/Users/foo/src/index.ts")).toBe("TypeScript");
    expect(resolveDisplayName("C:\\proj\\Dockerfile.prod")).toBe("Dockerfile");
  });

  it("matches fixed filenames", () => {
    expect(resolveDisplayName("Dockerfile")).toBe("Dockerfile");
    expect(resolveDisplayName(".env")).toBe("Dotenv");
    expect(resolveDisplayName(".eslintrc")).toBe("JSON");
  });

  // Regression: removing isDockerfileLike dropped highlighting for Dockerfile
  // variants. The name-scoped prefix fallback restores it generically.
  it("resolves filename-prefix variants of name-based languages", () => {
    expect(resolveDisplayName("Dockerfile.web")).toBe("Dockerfile");
    expect(resolveDisplayName("Dockerfile.dev")).toBe("Dockerfile");
    expect(resolveDisplayName("web.dockerfile")).toBe("Dockerfile");
    expect(resolveDisplayName(".env.local")).toBe("Dotenv");
    expect(resolveDisplayName(".env.production.local")).toBe("Dotenv");
    expect(resolveDisplayName("example.env")).toBe("Dotenv");
  });

  it("loads dotenv files with their language mode", async () => {
    const result = await resolveLanguage("/project/.env.local");
    expect(result?.name).toBe("Dotenv");
    expect(result?.id).toBe("env");
    expect(result?.ext).toBeTruthy();
  });

  // The prefix fallback must not let extension languages capture lookalike
  // files: `go.sum` / `go.mod` are not Go, `json.backup` is not JSON.
  it("does not let extension languages capture prefix lookalikes", () => {
    expect(resolveDisplayName("go.sum")).not.toBe("Go");
    expect(resolveDisplayName("go.mod")).not.toBe("Go");
    expect(resolveDisplayName("json.backup")).not.toBe("JSON");
  });

  it("opens current and legacy theme files as Hylla Theme", async () => {
    expect(resolveDisplayName("mine.hylla-theme")).toBe("Hylla Theme");
    expect(resolveDisplayName(`/themes/old${LEGACY_THEME_FILE_EXT}`)).toBe(
      "Hylla Theme",
    );
    expect((await resolveLanguage("a.hylla-theme"))?.id).toBe("hylla-theme");
    expect((await resolveLanguage(`b${LEGACY_THEME_FILE_EXT}`))?.name).toBe(
      "Hylla Theme",
    );
  });

  // No installed package colours PHP, so a .php file opens as plain text.
  it("opens PHP files as plain text", async () => {
    expect(resolveDisplayName("index.php")).toBe("Index.php");
    expect(await resolveLanguage("/site/index.php")).toBeNull();
  });

  // A Vue file is an HTML-shaped file, so the HTML language colours it.
  it("colours Vue files with the HTML language", async () => {
    expect(resolveDisplayName("App.vue")).toBe("Vue");
    const result = await resolveLanguage("/src/App.vue");
    expect(result?.id).toBe("vue");
    expect((result?.ext as LanguageSupport).language.name).toBe("html");
  });

  it("falls back to a capitalized basename for unknown files", () => {
    expect(resolveDisplayName("notes")).toBe("Notes");
    expect(resolveDisplayName(null)).toBe("Plain Text");
    expect(resolveDisplayName("")).toBe("Plain Text");
  });
});
