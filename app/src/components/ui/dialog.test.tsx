// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { loadAppDesign } from "@/styles/tailwindDesign";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "./dialog";

afterEach(cleanup);

function openDialog(showCloseButton = true) {
  render(
    <Dialog open>
      <DialogContent showCloseButton={showCloseButton}>
        <DialogTitle>Options</DialogTitle>
        <DialogDescription>Choose an option.</DialogDescription>
      </DialogContent>
    </Dialog>,
  );
  return screen.getByRole("dialog", { name: "Options" });
}

describe("dialog defaults", () => {
  it("keeps content opaque and full-size while the overlay animates", async () => {
    const dialog = openDialog();
    const design = await loadAppDesign();
    const css = [...dialog.classList]
      .map((token) => design.candidatesToCss([token])[0] ?? "")
      .join("\n");
    expect(css).toMatch(/background-color:\s*var\(--popover\)/);
    expect(css).not.toMatch(/(?:^|[;{\s])(?:animation|opacity|transform):/);
    expect(dialog.getAttribute("data-state")).toBe("open");
  });

  it("animates the scrim only while open so closing cannot leave a hit target", async () => {
    openDialog();
    const overlay = document.querySelector('[data-slot="dialog-overlay"]');
    expect(overlay).not.toBeNull();
    const design = await loadAppDesign();
    const css = [...overlay!.classList]
      .map((token) => design.candidatesToCss([token])[0] ?? "")
      .join("\n");
    expect(css).toMatch(/animation/);
    expect(css).toMatch(/data-state="open"/);
    expect(css).not.toMatch(/data-state="closed"/);
  });

  it("gives Close the shared full touch target in both dimensions", () => {
    openDialog();
    const close = screen.getByRole("button", { name: "Close" });
    expect(close.getAttribute("data-size")).toBe("icon-touch");
    expect([...close.classList]).toEqual(
      expect.arrayContaining([
        "size-(--touch-target)",
        "min-h-(--touch-target)",
        "min-w-(--touch-target)",
        "shrink-0",
      ]),
    );
  });

  it("preserves the explicit no-close contract", () => {
    openDialog(false);
    expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  });
});
