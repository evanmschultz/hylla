// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { AtNamesContext, MarkdownText } from "./MarkdownText";

/**
 * An at-sign name in card text is shown bold and tinted when that name is on
 * the card, and as plain text when it is not (DL-644 item 5, C5.5). It is
 * worked out as the text is drawn, from whoever is on the card then, and it
 * is never a link: it sends nothing and opens nothing.
 */

afterEach(cleanup);

const ON_CARD = (name: string) => name === "orchestrator";

function shown(
  text: string,
  onCard: ((name: string) => boolean) | null = ON_CARD,
) {
  return render(
    <AtNamesContext.Provider value={onCard}>
      <MarkdownText untrusted headingUnder={2} text={`${text}\n\nThe end.`} />
    </AtNamesContext.Provider>,
  );
}

/** The names drawn as on the card, in order. */
function marked(root: HTMLElement): string[] {
  return [...root.querySelectorAll<HTMLElement>("[data-at-name]")].map(
    (el) => el.textContent ?? "",
  );
}

describe("an at-sign name in card text", () => {
  it("on the card is bold and tinted with no underline, and never a link", async () => {
    const { container } = shown("Ask @orchestrator, and @planner too.");
    await screen.findByText("The end.");
    expect(marked(container)).toEqual(["@orchestrator"]);
    const tag = container.querySelector<HTMLElement>("[data-at-name]");
    expect(tag?.tagName).toBe("STRONG");
    expect(tag?.className).toContain("bg-accent");
    expect(tag?.className).not.toContain("underline");
    expect(
      container.querySelectorAll("a, button, [role=link], [tabindex]"),
    ).toHaveLength(0);
    // The name not on the card is still there, as words.
    expect(container.textContent).toContain("@planner too.");
  });

  it("ends before a full stop, so the sentence's own stop stays text", async () => {
    const { container } = shown("Thanks @orchestrator.");
    await screen.findByText("The end.");
    expect(marked(container)).toEqual(["@orchestrator"]);
    expect(container.textContent).toContain("@orchestrator.");
  });

  it("is not read inside code, a link's words, or an email address", async () => {
    const { container } = shown(
      "`@orchestrator` and [@orchestrator](https://example.com) and dev@orchestrator.io",
    );
    await screen.findByText("The end.");
    expect(marked(container)).toEqual([]);
  });

  it("cannot be forged by raw HTML: a typed `<hylla-at>` marks nothing", async () => {
    const { container } = shown(
      'Look <hylla-at data-name="orchestrator">here</hylla-at> now.',
    );
    await screen.findByText("The end.");
    expect(container.querySelector("hylla-at, [data-at-name]")).toBeNull();
  });

  it("with no card around it, marks nothing", async () => {
    const { container } = shown("Ask @orchestrator.", null);
    await screen.findByText("The end.");
    expect(marked(container)).toEqual([]);
    expect(container.textContent).toContain("Ask @orchestrator.");
  });
});
