// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CardChildren } from "./CardChildren";

beforeEach(stubDraftStorage);
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
it("remembers only this parent's collapse and restores it after remount", () => {
  const props = {
    id: "parent:/one",
    title: "Parent",
    header: <h3>Parent</h3>,
    attention: <p>Attention</p>,
  };
  const view = render(
    <CardChildren {...props}>
      <p>Ordinary child</p>
    </CardChildren>,
  );
  fireEvent.click(
    screen.getByRole("button", { name: "Collapse sub-cards of Parent" }),
  );
  expect(
    localStorage.getItem(`hylla:card-children:${encodeURIComponent(props.id)}`),
  ).toBe("false");
  view.unmount();
  render(
    <CardChildren {...props}>
      <p>Ordinary child</p>
    </CardChildren>,
  );
  expect(screen.queryByText("Ordinary child")).toBeNull();
  fireEvent.click(
    screen.getByRole("button", { name: "Expand sub-cards of Parent" }),
  );
  expect(screen.getByText("Ordinary child")).toBeTruthy();
});
it("keeps children reachable and reports a failed persistence write", () => {
  vi.stubGlobal("localStorage", {
    getItem: () => {
      throw new Error("unavailable");
    },
    setItem: () => {
      throw new Error("full");
    },
  });
  render(
    <CardChildren
      id="p"
      title="Parent"
      header={<h3>Parent</h3>}
      attention={<p>Attention</p>}
    >
      <p>Ordinary child</p>
    </CardChildren>,
  );
  expect(screen.getByText("Ordinary child")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(
    screen.getByRole("button", { name: "Collapse sub-cards of Parent" }),
  );
  expect(screen.getByRole("alert").textContent).toContain("cannot remember");
});
it("retains attention when the parent folds its ordinary children", () => {
  render(
    <CardChildren
      id="p"
      title="Parent"
      header={<h3>Parent</h3>}
      attention={<p>Question and draft</p>}
    >
      <p>Ordinary child</p>
    </CardChildren>,
  );
  expect(screen.getByText("Ordinary child")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(
    screen.getByRole("button", { name: "Collapse sub-cards of Parent" }),
  );
  expect(screen.queryByText("Ordinary child")).toBeNull();
  expect(screen.getByText("Question and draft")).toBeTruthy();
  expect(
    screen
      .getByRole("button", { name: "Expand sub-cards of Parent" })
      .getAttribute("aria-expanded"),
  ).toBe("false");
});
