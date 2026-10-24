// @vitest-environment jsdom

import type { KanbanLink } from "@/lib/hylla";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type LinkScope, LinksContext, MarkdownText } from "./MarkdownText";

/**
 * A Hylla link in text is `[label](./ref/<key>)`, and its meaning comes from
 * the item's own `links`, never from the text (DL-650). Only an exact
 * `./ref/<key>` with an entry for its key becomes something to press; every
 * other link keeps the external-link confirmation.
 */

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const COMMENT: KanbanLink = {
  key: "r1",
  target: { kind: "comment", id: "hylla.work@main/comment/c9" },
};

/** Card text as an item shows it, with its links and a recorded opener. */
function shown(text: string, links: readonly KanbanLink[] = [COMMENT]) {
  const opened: { link: KanbanLink; from: HTMLElement }[] = [];
  const scope: LinkScope = {
    links,
    opener: (link) => (from) => opened.push({ link, from }),
  };
  const view = render(
    <LinksContext.Provider value={scope}>
      <MarkdownText untrusted headingUnder={2} text={`${text}\n\nThe end.`} />
    </LinksContext.Provider>,
  );
  return { ...view, opened };
}

/** Everything in `root` a person could press or tab to. */
function pressable(root: HTMLElement): Element[] {
  return [
    ...root.querySelectorAll(
      "a, button, [role=link], [role=button], [tabindex]",
    ),
  ];
}

describe("a Hylla link in card text", () => {
  it("with an entry for its key, is a link named by its label that opens that entry", async () => {
    const { opened } = shown("See [the plan](./ref/r1).");
    await screen.findByText("The end.");
    const link = screen.getByRole("link", { name: "the plan" });
    fireEvent.click(link);
    expect(opened).toEqual([{ link: COMMENT, from: link }]);
    // A page link a keyboard reaches, and Return presses (a real `href`).
    expect(link.tagName).toBe("A");
    expect(link.getAttribute("href")).not.toBeNull();
  });

  it("with no entry for its key, is its words only: no link, no press, no focus", async () => {
    const { container, opened } = shown("See [r9](./ref/r9).");
    await screen.findByText("The end.");
    expect(screen.getByText("r9")).toBeTruthy();
    expect(pressable(container)).toEqual([]);
    fireEvent.click(screen.getByText("r9"));
    expect(opened).toEqual([]);
  });

  it("with no item's links around it, is its words only", async () => {
    const { container } = render(
      <MarkdownText untrusted text={"[a](./ref/r1)\n\nThe end."} />,
    );
    await screen.findByText("The end.");
    expect(pressable(container)).toEqual([]);
  });

  it("is only the exact `./ref/<key>`: `/ref/r1` and `../ref/r1` never open an entry", async () => {
    const { container, opened } = shown("[root](/ref/r1) and [up](../ref/r1).");
    await screen.findByText("The end.");
    expect(container.querySelector("[data-hylla-ref]")).toBeNull();
    for (const name of ["root", "up"]) {
      const el = screen.getByText(name);
      fireEvent.click(el.closest("a, button") ?? el);
    }
    expect(opened).toEqual([]);
  });

  it("cannot be forged by raw HTML: a typed `<hylla-ref>` draws nothing to press", async () => {
    const { container, opened } = shown(
      'Look <hylla-ref data-ref-key="r1">here</hylla-ref> now.',
    );
    await screen.findByText("The end.");
    expect(container.querySelector("hylla-ref, [data-hylla-ref]")).toBeNull();
    expect(pressable(container)).toEqual([]);
    expect(opened).toEqual([]);
  });

  it("asks before opening a web link", async () => {
    const open = vi.fn();
    vi.stubGlobal("open", open);
    const { opened } = shown("[example](https://example.com)");
    await screen.findByText("The end.");
    fireEvent.click(screen.getByRole("button", { name: "example" }));
    expect(
      screen.getByRole("dialog", { name: "Open external link?" }),
    ).toBeTruthy();
    expect(screen.getByText("Open external link?")).toBeTruthy();
    expect(open).not.toHaveBeenCalled();
    expect(opened).toEqual([]);
  });

  it("draws a script or file link as its words only, with nothing to press", async () => {
    const open = vi.fn();
    vi.stubGlobal("open", open);
    const { container, opened } = shown(
      "[run](javascript:alert(1)) and [disk](file:///etc/passwd)",
    );
    await screen.findByText("The end.");
    const run = screen.getByText(/^run/);
    const disk = screen.getByText(/^disk/);
    expect(pressable(container)).toEqual([]);
    fireEvent.click(run);
    fireEvent.click(disk);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(open).not.toHaveBeenCalled();
    expect(opened).toEqual([]);
  });
});
