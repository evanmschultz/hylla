// @vitest-environment jsdom

import type { KanbanLink } from "@/lib/hylla";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LinksContext, MarkdownText } from "./MarkdownText";

/**
 * A mention is a person link the item holds (DL-681 items 1-2): drawn bold
 * and tinted, never a link, with its key kept as the anchor of where it is.
 * Nothing is read out of the text: an `@` typed there is only words, a name
 * on the card included, an email address included.
 */

afterEach(cleanup);

const PLANNER: KanbanLink = {
  key: "r1",
  target: { kind: "person", id: "u-planner", name: "planner" },
};

function shown(text: string, links: readonly KanbanLink[] | null) {
  const body = (
    <MarkdownText untrusted headingUnder={2} text={`${text}\n\nThe end.`} />
  );
  return render(
    links === null ? (
      body
    ) : (
      <LinksContext.Provider value={{ links, opener: () => null }}>
        {body}
      </LinksContext.Provider>
    ),
  );
}

/** The mentions drawn, in order. */
function marked(root: HTMLElement): string[] {
  return [...root.querySelectorAll<HTMLElement>("[data-at-name]")].map(
    (el) => el.textContent ?? "",
  );
}

describe("a mention in card text", () => {
  it("is the item's person link: bold and tinted, never a link, keyed", async () => {
    const { container } = shown("Ask [@planner](./ref/r1) today.", [PLANNER]);
    await screen.findByText("The end.");
    expect(marked(container)).toEqual(["@planner"]);
    const tag = container.querySelector<HTMLElement>("[data-at-name]");
    expect(tag?.tagName).toBe("STRONG");
    expect(tag?.dataset.atName).toBe("planner");
    expect(tag?.dataset.refKey).toBe("r1");
    expect(tag?.className).toContain("bg-accent");
    expect(tag?.className).not.toContain("underline");
    expect(
      container.querySelectorAll("a, button, [role=link], [tabindex]"),
    ).toHaveLength(0);
  });

  it("is never read out of typed text: an @name, known or not, is words", async () => {
    const { container } = shown(
      "Ask @planner and @orchestrator, mail evan@example.com.",
      [PLANNER],
    );
    await screen.findByText("The end.");
    expect(marked(container)).toEqual([]);
    expect(container.textContent).toContain(
      "Ask @planner and @orchestrator, mail evan@example.com.",
    );
  });

  it("is only a link the item holds: a ref to a key it lacks is words", async () => {
    const { container } = shown("Ask [@planner](./ref/r9).", [PLANNER]);
    await screen.findByText("The end.");
    expect(marked(container)).toEqual([]);
    expect(container.textContent).toContain("Ask @planner.");
  });

  it("cannot be forged by raw HTML", async () => {
    const { container } = shown(
      'Look <strong data-at-name="planner">here</strong> and <hylla-at data-name="planner">x</hylla-at>.',
      [PLANNER],
    );
    await screen.findByText("The end.");
    expect(container.querySelector("hylla-at, [data-at-name]")).toBeNull();
  });

  it("with no item around it, marks nothing", async () => {
    const { container } = shown("Ask [@planner](./ref/r1).", null);
    await screen.findByText("The end.");
    expect(marked(container)).toEqual([]);
  });
});
