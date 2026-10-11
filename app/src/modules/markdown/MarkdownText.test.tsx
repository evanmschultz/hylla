// @vitest-environment jsdom

import { MessageResponse } from "@/components/ai-elements/message";
import { loadAppDesign } from "@/styles/tailwindDesign";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { MarkdownText } from "./MarkdownText";

afterEach(cleanup);

let design: Awaited<ReturnType<typeof loadAppDesign>>;
beforeAll(async () => {
  design = await loadAppDesign();
}, 60_000);

/**
 * The weight an element's own classes draw it at, as the app's compiler
 * resolves them: "bold", "normal", or null when no class sets one. The
 * compiler is the oracle, so a class that names bold but draws the normal
 * weight reads as normal.
 */
function weightOf(el: Element): "bold" | "normal" | null {
  let found: "bold" | "normal" | null = null;
  for (const token of (el.getAttribute("class") ?? "").split(/\s+/)) {
    if (!token) continue;
    const css = design.candidatesToCss([token])[0] ?? "";
    const m = /(?<![\w-])font-weight:\s*var\(--weight-(bold|normal)/.exec(css);
    if (m) found = m[1] as "bold" | "normal";
  }
  return found;
}

/** Every element in the rendered text that would make the page fetch. */
function fetchers(root: HTMLElement): string[] {
  return [
    ...root.querySelectorAll(
      "img, script, iframe, video, audio, source, link, object, embed, [style], [srcset]",
    ),
  ].map((el) => el.outerHTML);
}

describe("MarkdownText", () => {
  it("renders Markdown, not its syntax", async () => {
    const { container } = render(
      <MarkdownText
        untrusted
        text={"## Plan\n\n- **one**\n- `two`\n\n[docs](https://example.com)"}
      />,
    );
    expect(
      await screen.findByRole("heading", { level: 2, name: "Plan" }),
    ).toBeTruthy();
    // Each block mounts in turn.
    await waitFor(() =>
      expect(container.querySelectorAll("li")).toHaveLength(2),
    );
    expect(
      container.querySelector('[data-streamdown="strong"]')?.textContent,
    ).toBe("one");
    expect(container.querySelector("code")?.textContent).toBe("two");
    // A link asks before it leaves the app (Streamdown's link check).
    expect(screen.getByRole("button", { name: "docs" })).toBeTruthy();
    // The parse tree stays out of the page.
    expect(container.querySelector("[node]")).toBeNull();
    expect(container.textContent).not.toContain("**");
    expect(container.textContent).not.toContain("##");
  });

  it("fetches nothing and runs nothing from untrusted text", async () => {
    const { container } = render(
      <MarkdownText
        untrusted
        text={[
          "![a chart](https://evil.example/pixel.png)",
          '<img src="https://evil.example/raw.png" alt="raw">',
          "<script>window.__ran = true</script>",
          '<p style="background:url(https://evil.example/bg.png)" onclick="window.__ran = true">styled</p>',
          '<iframe src="https://evil.example/"></iframe>',
          "The end.",
        ].join("\n\n")}
      />,
    );
    // The last block, so every one before it has mounted.
    await screen.findByText("The end.");
    expect(screen.getByText("styled")).toBeTruthy();
    expect(fetchers(container)).toEqual([]);
    expect(container.innerHTML).not.toContain("onclick");
    expect(
      [...container.querySelectorAll("[data-unloaded-image]")].map(
        (el) => el.textContent,
      ),
    ).toEqual(["Image not loaded: a chart", "Image not loaded: raw"]);
    expect((window as { __ran?: boolean }).__ran).toBeUndefined();
  });

  it("under a page heading, sets its own headings below it and smaller", async () => {
    const { container } = render(
      <MarkdownText
        untrusted
        headingUnder={2}
        text={"# Plan\n\n## Steps\n\n###### Deep\n\nThe end."}
      />,
    );
    await screen.findByText("The end.");
    const placed = [...container.querySelectorAll("h1, h2, h3, h4, h5, h6")];
    expect(placed.map((h) => [h.tagName, h.textContent])).toEqual([
      ["H3", "Plan"],
      ["H4", "Steps"],
      ["H6", "Deep"],
    ]);
    // A section title's size, under the panel title above them, never the
    // renderer's display sizes; thicker, never larger (DL-598 item 3).
    for (const h of placed) {
      expect(h.className.split(/\s+/)).toContain("text-section");
      expect(h.className).not.toMatch(/text-(lg|xl|2xl|3xl|panel|page)/);
      expect(weightOf(h), h.textContent ?? "").toBe("bold");
    }
    expect(container.querySelector("[node]")).toBeNull();
  });

  it("under a page heading, places text by its own top heading, not by `#`", async () => {
    const { container } = render(
      <MarkdownText
        untrusted
        headingUnder={2}
        text={
          "> ### Quoted\n\n## Why\n\n#### Deeper\n\n```md\n# not a heading\n```\n\nThe end."
        }
      />,
    );
    await screen.findByText("The end.");
    const placed = [...container.querySelectorAll("h1, h2, h3, h4, h5, h6")];
    // `##` is the top here, so it sits one level under the page's h2; the
    // steps between headings are kept; a `#` inside code is not a heading.
    expect(placed.map((h) => [h.tagName, h.textContent])).toEqual([
      ["H4", "Quoted"],
      ["H3", "Why"],
      ["H5", "Deeper"],
    ]);
    for (const h of placed)
      expect(h.className.split(/\s+/)).toContain("text-section");
  });

  it("draws a fenced block with no language as a block, its lines kept", async () => {
    const { container } = render(
      <MarkdownText
        untrusted
        headingUnder={2}
        text={
          "Evidence\n\n```\nembed: provider 503 after 30s\nembed: stopped, 0 rows written\n```\n\nThe end."
        }
      />,
    );
    await screen.findByText("The end.");
    const pre = container.querySelector("pre");
    expect(pre?.textContent).toBe(
      "embed: provider 503 after 30s\nembed: stopped, 0 rows written",
    );
    // Not the inline pill, which runs the lines together.
    expect(
      container.querySelector("p code, [data-streamdown='inline-code']"),
    ).toBeNull();
    expect(pre?.closest("p")).toBeNull();
  });

  it("keeps `code` in a line inline", async () => {
    const { container } = render(
      <MarkdownText untrusted text={"Run `cargo xtask ci` first."} />,
    );
    await screen.findByText("cargo xtask ci");
    expect(container.querySelector("pre")).toBeNull();
    expect(container.querySelector("p code")?.textContent).toBe(
      "cargo xtask ci",
    );
  });

  it("on its own, keeps a document's headings as written, even from `##`", async () => {
    render(<MarkdownText text={"## Notes\n\nThe end."} />);
    expect(
      await screen.findByRole("heading", { level: 2, name: "Notes" }),
    ).toBeTruthy();
  });

  it("on its own, keeps a document's headings as written", async () => {
    render(<MarkdownText text={"# Readme\n\nThe end."} />);
    expect(
      await screen.findByRole("heading", { level: 1, name: "Readme" }),
    ).toBeTruthy();
  });

  it("inside a heading, a Markdown heading is only its words", async () => {
    const { container } = render(
      <h4>
        <MarkdownText untrusted inline headingUnder={4} text="# Ship it?" />
      </h4>,
    );
    await screen.findByText("Ship it?");
    expect(
      container.querySelector("h4 h1, h4 h2, h4 h3, h4 h5, h4 h6"),
    ).toBeNull();
    expect(container.querySelector("h4")?.textContent).toBe("Ship it?");
  });

  // F1 of DL-598's second round: Markdown bold and headings are bold at the
  // bold weight wherever Markdown is drawn: a document, a card's text or a
  // comment (placed under a heading), and a chat reply.
  it.each([
    ["a document", undefined],
    ["a card's text", 2],
  ] as const)("in %s, bold text and headings draw at the bold weight", async (_where, under) => {
    const { container } = render(
      <MarkdownText
        untrusted
        headingUnder={under}
        text={"# Top\n\n## Next\n\nSay **this** now.\n\nThe end."}
      />,
    );
    await screen.findByText("The end.");
    const strong = container.querySelector('[data-streamdown="strong"]');
    const heads = [...container.querySelectorAll("h1, h2, h3, h4, h5, h6")];
    expect(heads).toHaveLength(2);
    expect(
      [strong, ...heads].map((el) => [el?.textContent, el && weightOf(el)]),
    ).toEqual([
      ["this", "bold"],
      ["Top", "bold"],
      ["Next", "bold"],
    ]);
  });

  it("in a chat reply, bold text and headings draw at the bold weight", async () => {
    const { container } = render(
      <MessageResponse>{"## Plan\n\nSay **this** now."}</MessageResponse>,
    );
    await screen.findByText("this");
    const strong = container.querySelector('[data-streamdown="strong"]');
    const head = container.querySelector("h2");
    expect([strong, head].map((el) => el && weightOf(el))).toEqual([
      "bold",
      "bold",
    ]);
  });

  it("inside a heading, puts no paragraph box around the line", async () => {
    const { container } = render(
      <h4>
        <MarkdownText untrusted inline text="Ship **now**?" />
      </h4>,
    );
    await screen.findByText("now");
    expect(container.querySelector("h4 p")).toBeNull();
    expect(
      container.querySelector('h4 [data-streamdown="strong"]')?.textContent,
    ).toBe("now");
    expect(container.querySelector("h4")?.textContent).toBe("Ship now?");
  });
});
