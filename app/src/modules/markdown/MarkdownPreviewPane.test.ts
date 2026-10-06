import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = path.dirname(fileURLToPath(import.meta.url));
const read = (file: string) => readFileSync(path.join(here, file), "utf8");
const pane = read("MarkdownPreviewPane.tsx");
const streamdownMatch = read("MarkdownText.tsx").match(
  /<Streamdown[\s\S]*?<\/Streamdown>/,
);
const streamdownJsx = streamdownMatch?.[0] ?? "";

describe("MarkdownPreviewPane Streamdown configuration", () => {
  it("draws the file through the app's one Markdown renderer", () => {
    expect(pane).toMatch(
      /<MarkdownText className="select-text" text=\{status\.content\} \/>/,
    );
    expect(pane).not.toMatch(/<Streamdown/);
  });

  it("renders complete markdown files in static mode", () => {
    expect(streamdownJsx).toMatch(/mode="static"/);
  });

  it("does not run streaming incomplete-markdown repair for files", () => {
    expect(streamdownJsx).toMatch(/parseIncompleteMarkdown=\{false\}/);
  });
});
