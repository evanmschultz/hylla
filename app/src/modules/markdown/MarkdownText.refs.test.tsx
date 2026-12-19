// @vitest-environment jsdom

import type { KanbanLink } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { LinksContext, MarkdownText } from "./MarkdownText";
import vectors from "./ref-vectors.json";

afterEach(cleanup);

// Offer every candidate even in negative cases: a missing target would hide a false positive.
const links: KanbanLink[] = [
  ...new Set([...vectors.flatMap((v) => v.keys), "x".repeat(65), "r1?q"]),
].map((key) => ({
  key,
  target: { kind: "comment", id: "hylla.work@main/comment/c9" },
}));

it.each(vectors)("draws the keys checked on write: $markdown", async ({
  markdown,
  keys,
  inline,
}) => {
  const opened = new Set<string>();
  const { container } = render(
    <LinksContext.Provider
      value={{
        links,
        opener: (link) => () => {
          opened.add(link.key);
        },
      }}
    >
      <MarkdownText
        untrusted
        inline={inline ?? false}
        text={`Start.\n\n${markdown}`}
      />
    </LinksContext.Provider>,
  );
  await screen.findByText("Start.");
  for (const link of container.querySelectorAll("[data-hylla-ref]"))
    fireEvent.click(link);
  expect([...opened]).toEqual(keys);
});
