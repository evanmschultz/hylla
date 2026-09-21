// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { PairScreen } from "./PairScreen";

afterEach(cleanup);

function show() {
  return render(
    <PairScreen onPair={async () => {}} error={null} scan={async () => "x"} />,
  );
}

/** Text a reader must get through before the first thing they can touch. */
function wordsBeforeFirstControl(main: HTMLElement): number {
  const control = main.querySelector("button, input, summary");
  if (!control) throw new Error("no control on the pair screen");
  const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
  let words = 0;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (control.contains(n)) break;
    if (n.compareDocumentPosition(control) & Node.DOCUMENT_POSITION_PRECEDING)
      break;
    words += (n.textContent ?? "").trim().split(/\s+/).filter(Boolean).length;
  }
  return words;
}

/**
 * Every word actually on screen. A closed disclosure's body is not on screen,
 * so it does not count — but its summary line does. Counting the whole screen
 * is what stops prose being moved BELOW the first control to dodge the bound.
 */
function wordsOnScreen(main: HTMLElement): number {
  const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
  let words = 0;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const folded = (n.parentElement as Element | null)?.closest("details");
    if (folded && !(folded as HTMLDetailsElement).open) {
      const summary = folded.querySelector("summary");
      if (!summary?.contains(n)) continue;
    }
    words += (n.textContent ?? "").trim().split(/\s+/).filter(Boolean).length;
  }
  return words;
}

describe("the pair screen a reader meets first", () => {
  it("leads with the action, not a paragraph", () => {
    show();
    const main = screen.getByRole("main");
    expect(wordsBeforeFirstControl(main)).toBeLessThanOrEqual(20);
  });

  it("is not a wall of text anywhere on it, folded prose aside", () => {
    show();
    expect(wordsOnScreen(screen.getByRole("main"))).toBeLessThanOrEqual(40);
  });

  it("keeps the how-to behind a disclosure", () => {
    show();
    const details = screen.getByRole("group");
    expect(within(details).getByText(/Settings/)).toBeTruthy();
    expect((details as HTMLDetailsElement).open).toBe(false);
  });

  it("says what each disabled button is waiting for", () => {
    show();
    const pair = screen.getByRole("button", { name: "Pair" });
    expect(pair).toHaveProperty("disabled", true);
    const hintId = pair.getAttribute("aria-describedby");
    expect(hintId).toBeTruthy();
    expect(document.getElementById(hintId as string)?.textContent).toMatch(
      /paste the pairing link/i,
    );
  });

  it("asks for the link in words, not in machine text", () => {
    show();
    const link = screen.getByLabelText(/pairing link/i) as HTMLInputElement;
    expect(link.placeholder).not.toMatch(/http|#v=|&k=|…/);
    expect(link.placeholder.length).toBeGreaterThan(0);
  });
});
