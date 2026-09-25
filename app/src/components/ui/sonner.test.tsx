// @vitest-environment jsdom

import { act, render, screen } from "@testing-library/react";
import { toast } from "sonner";
import { describe, expect, it, vi } from "vitest";
import { Toaster } from "./sonner";

vi.mock("@/modules/theme", () => ({
  useTheme: () => ({ resolvedMode: "light" }),
}));

describe("Toaster", () => {
  it("draws the toast description in the theme's muted text colour", async () => {
    render(<Toaster />);
    act(() => {
      toast("Saved", { description: "Two files changed" });
    });
    const description = await screen.findByText("Two files changed");
    expect(description.closest("[data-description]")?.className).toContain(
      "text-muted-foreground!",
    );
  });
});
