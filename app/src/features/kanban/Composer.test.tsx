// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { SendRefused } from "./Composer";

afterEach(() => cleanup());

describe("a refused send", () => {
  it("gives its words the alert's whole width: Dismiss sits on the title's line only", () => {
    render(
      <SendRefused
        what="Comment"
        failure={{
          message: "No one here is called @media or @ghost.",
          unsure: false,
        }}
        onDismiss={() => {}}
      />,
    );
    const alert = screen.getByRole("alert");
    const dismiss = screen.getByRole("button", { name: "Dismiss this error" });
    const title = alert.querySelector("[data-slot=alert-title]") as HTMLElement;
    const words = alert.querySelector(
      "[data-slot=alert-description]",
    ) as HTMLElement;
    expect(dismiss.parentElement).toBe(title.parentElement);
    expect(words.parentElement?.contains(dismiss)).toBe(false);
    expect(alert.className).toContain("flex-col");
  });
});
