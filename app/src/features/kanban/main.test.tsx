// @vitest-environment jsdom

import { act, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

afterEach(() => {
  document.body.innerHTML = "";
});

describe("standalone board route", () => {
  it("names its loading state after the board, never 'kanban'", async () => {
    document.body.innerHTML = '<div id="kanban-root"></div>';
    // The real board chunk: the route shows its loading state while that
    // chunk's whole module graph loads, which takes far longer than a render.
    await act(async () => {
      await import("./main");
    });
    const status = await screen.findByRole("status", { name: "Loading board" });
    expect(status).toBeTruthy();
    expect(screen.queryByRole("status", { name: /kanban/i })).toBeNull();
    // The entry's first import transforms its whole eager graph, stylesheet
    // included; under a full parallel run that alone outlasts the 5s default.
  }, 30_000);
});
