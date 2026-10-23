// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { MarkdownText } from "./MarkdownText";

afterEach(cleanup);

describe("MarkdownText math", () => {
  it.each([
    undefined,
    2,
  ] as const)("renders real KaTeX and accessible MathML under heading %s", (headingUnder) => {
    const { container } = render(
      <MarkdownText
        headingUnder={headingUnder}
        text={"$$\n\\frac{a^2}{b} = \\sqrt{c}\n$$"}
      />,
    );
    expect(container.querySelectorAll(".katex")).toHaveLength(1);
    expect(container.querySelector("math")?.getAttribute("display")).toBe(
      "block",
    );
    expect(container.querySelector("mfrac")).not.toBeNull();
    expect(container.querySelector("msqrt")).not.toBeNull();
    expect(container.querySelector("annotation")?.textContent).toBe(
      "\\frac{a^2}{b} = \\sqrt{c}",
    );
    expect(
      container.querySelector(".katex-html")?.getAttribute("aria-hidden"),
    ).toBe("true");
  });

  it("leaves currency, single-dollar expressions, and pasted bare LaTeX unchanged", () => {
    const text = String.raw`Pay $5 or $10. Inline $a^2 + b^2 = c^2$. Bare \frac{a}{b}.`;
    const { container } = render(<MarkdownText text={text} />);
    expect(container.textContent).toBe(text);
    expect(container.querySelector(".katex, math")).toBeNull();
  });

  it("keeps inline and fenced math source as code and Mermaid as code", async () => {
    const { container } = render(
      <MarkdownText
        text={[
          "`$$x^2$$`",
          "```latex\n$$\nE = mc^2\n$$\n```",
          "```math\nx^2\n```",
          "```mermaid\ngraph TD\n  A[Start] --> B[End]\n```",
          "After.",
        ].join("\n\n")}
      />,
    );
    await screen.findByText("After.");
    await waitFor(() =>
      expect(container.textContent).toContain("A[Start] --> B[End]"),
    );
    expect(container.querySelectorAll("pre")).toHaveLength(3);
    expect(container.querySelector("code")?.textContent).toBe("$$x^2$$");
    expect(container.textContent).toContain("E = mc^2");
    expect(
      container.querySelector('.katex, math, [data-streamdown="mermaid"]'),
    ).toBeNull();
  });

  it.each([
    String.raw`\href{https://evil.example}{open}`,
    String.raw`\includegraphics{https://evil.example/pixel.png}`,
    String.raw`\htmlStyle{background:url(https://evil.example/pixel.png)}{x}`,
  ])("refuses trusted commands in untrusted math: %s", (command) => {
    const { container } = render(
      <MarkdownText untrusted text={`$$\n${command}\n$$`} />,
    );
    expect(container.querySelector(".katex")).not.toBeNull();
    expect(
      container.querySelector('a, img, [style*="evil.example"]'),
    ).toBeNull();
    expect(container.textContent).toContain(command.split("{")[0]);
  });

  it("shows invalid LaTeX as readable source instead of throwing", () => {
    const { container } = render(<MarkdownText text={"$$\n\\frac{\n$$"} />);
    expect(container.querySelector(".katex-error")).not.toBeNull();
    expect(container.textContent).toContain("\\frac{");
  });

  it("does not auto-close inline malformed delimiters", () => {
    const { container } = render(<MarkdownText text="Before $$x + 1 after." />);
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.textContent).toBe("Before $$x + 1 after.");
  });
});
