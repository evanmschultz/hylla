// @vitest-environment jsdom

import { goBack } from "@/lib/back";
import { loadAppDesign } from "@/styles/tailwindDesign";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { Sheet, SheetContent, SheetTitle } from "./sheet";

afterEach(cleanup);

function sheet(side: "right" | "bottom", onOpenChange = vi.fn()) {
  render(
    <Sheet open onOpenChange={onOpenChange}>
      <SheetContent side={side} aria-describedby={undefined}>
        <SheetTitle>Card</SheetTitle>
      </SheetContent>
    </Sheet>,
  );
  return onOpenChange;
}

describe("a sheet's way out", () => {
  let css: (token: string) => string;
  beforeAll(async () => {
    const design = await loadAppDesign();
    css = (token) => design.candidatesToCss([token])[0] ?? "";
  }, 60_000);

  /** The CSS every class on `el` compiles to, token by token. */
  const compiled = (el: Element) => [...el.classList].map((t) => [t, css(t)]);

  it("keeps the close button below the phone's status bar, at a finger's size", () => {
    sheet("right");
    const close = screen.getByRole("button", { name: "Close" });
    const rules = compiled(close);
    // Its top clears the status bar on a side sheet, which starts at the
    // screen's top edge.
    expect(
      rules.some(
        ([t, c]) =>
          !t.includes(":") && /top:.*safe-area-inset-top/.test(c ?? ""),
      ),
      JSON.stringify(rules),
    ).toBe(true);
    // 44 by 44 points wherever the pointer is a finger.
    const coarse = rules.filter(([, c]) => /pointer:\s*coarse/.test(c ?? ""));
    expect(coarse.map(([, c]) => c).join("\n")).toMatch(
      /width: calc\(var\(--spacing\) \* 11\)/,
    );
    const content = screen.getByRole("dialog");
    expect(
      compiled(content).some(([t, c]) =>
        t.startsWith("data-[side=right]:")
          ? /padding-top:.*safe-area-inset-top/.test(c ?? "")
          : false,
      ),
    ).toBe(true);
  });

  it("a bottom sheet's close stays at its own top, not the screen's", () => {
    sheet("bottom");
    const close = screen.getByRole("button", { name: "Close" });
    expect(
      compiled(close).some(
        ([t, c]) =>
          t.startsWith("in-data-[side=bottom]:") && /top:/.test(c ?? ""),
      ),
    ).toBe(true);
  });
});

describe("back on a sheet", () => {
  it("closes it by the same path as its close button", () => {
    const onOpenChange = sheet("right");
    expect(goBack()).toBe(true);
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("is not offered once the sheet is gone", () => {
    render(
      <Sheet open={false}>
        <SheetContent>
          <SheetTitle>Card</SheetTitle>
        </SheetContent>
      </Sheet>,
    );
    expect(goBack()).toBe(false);
  });
});
