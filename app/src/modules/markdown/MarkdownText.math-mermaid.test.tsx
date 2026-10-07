// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { MarkdownText } from "./MarkdownText";

afterEach(cleanup);

/**
 * katex reaches the lock only through mermaid, which Streamdown lists as a
 * dependency. Streamdown draws math and diagrams only through its separate
 * math and mermaid plugins, which the app does not install, and the app's
 * own `code` component takes every fence. So a math block and a mermaid
 * block both show as their source, and whatever katex version the lock
 * holds is never loaded. If a plugin is ever added, these assertions break
 * and the katex override must be proven against real rendering.
 */
describe("MarkdownText with math and a mermaid diagram", () => {
  it("shows both as source, with no error and no katex or mermaid output", async () => {
    const { container } = render(
      <MarkdownText
        text={[
          "Before.",
          "$$\nE = mc^2\n$$",
          "Inline $a^2 + b^2 = c^2$ math.",
          "```mermaid\ngraph TD\n  A[Start] --> B[End]\n```",
          "After.",
        ].join("\n\n")}
      />,
    );
    // The last block, so every one before it has mounted.
    await screen.findByText("After.");
    await waitFor(() =>
      expect(container.textContent).toContain("A[Start] --> B[End]"),
    );
    expect(container.textContent).toContain("E = mc^2");
    expect(container.textContent).toContain("$a^2 + b^2 = c^2$");
    expect(container.querySelector(".katex, math")).toBeNull();
    expect(container.querySelector('[data-streamdown="mermaid"]')).toBeNull();
    expect(container.querySelector("svg[id^='mermaid-']")).toBeNull();
    expect(container.textContent).not.toMatch(/plugin not available/i);
    expect(
      container.querySelector('[role="alert"], [data-tone="error"]'),
    ).toBeNull();
  });
});
