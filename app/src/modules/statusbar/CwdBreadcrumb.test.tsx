// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => []) }));
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (sel: (s: object) => unknown) =>
    sel({ showHidden: false }),
}));
vi.mock("@/modules/workspace", () => ({
  currentWorkspaceEnv: () => "local",
}));

import { CwdBreadcrumb } from "./CwdBreadcrumb";

afterEach(cleanup);

const base = { home: "/home/e", onCd: () => {} };

describe("CwdBreadcrumb without a cwd", () => {
  it("names the session a mirrored tab is attached to", () => {
    render(
      <CwdBreadcrumb {...base} cwd={null} fallbackLabel="Desktop session 3" />,
    );
    expect(screen.getByText("Desktop session 3")).toBeTruthy();
    expect(screen.queryByText("no directory")).toBeNull();
  });

  it("says there is no directory when nothing else names the tab", () => {
    render(<CwdBreadcrumb {...base} cwd={null} />);
    expect(screen.getByText("no directory")).toBeTruthy();
  });

  it("prefers a real cwd over the fallback", () => {
    render(
      <CwdBreadcrumb
        {...base}
        cwd="/w/api"
        fallbackLabel="Desktop session 3"
      />,
    );
    expect(screen.queryByText("Desktop session 3")).toBeNull();
    expect(screen.getByText("api")).toBeTruthy();
  });
});

const PATH_MENU = "Go to a folder in this path";

function openPathMenu(): HTMLElement[] {
  fireEvent.pointerDown(screen.getByRole("button", { name: PATH_MENU }), {
    button: 0,
    ctrlKey: false,
  });
  return screen.getAllByRole("menuitem");
}

/** A narrow window folds the folders between the top one and the current one. */
describe("the path menu", () => {
  it("is named for what it does", () => {
    render(
      <CwdBreadcrumb {...base} cwd={null} filePath="/w/deep/nested/file.txt" />,
    );
    expect(screen.getByRole("button", { name: PATH_MENU })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /hidden/i })).toBeNull();
  });

  it("holds the folders under the top one, the top one staying in the strip", () => {
    render(<CwdBreadcrumb {...base} cwd="/w/deep/nested" />);
    expect(openPathMenu().map((el) => el.textContent)).toEqual(["w", "deep"]);
  });

  /**
   * Measured with VoiceOver's frames: rows whose name sat in a box that clips
   * (`truncate`) were each reported far taller than the menu; a row whose name
   * is its own text was reported at its drawn height. A long name wraps.
   */
  it("gives each row its name as its own text, wrapping a long one", () => {
    render(
      <CwdBreadcrumb
        {...base}
        cwd="/w/a-folder-name-far-too-long-for-the-menu/nested"
      />,
    );
    const rows = openPathMenu();
    expect(rows.map((el) => el.textContent)).toEqual([
      "w",
      "a-folder-name-far-too-long-for-the-menu",
    ]);
    const clips =
      /^(?:truncate|overflow-(?:[xy]-)?(?:hidden|clip|auto|scroll)|text-ellipsis)$/;
    for (const row of rows) {
      const boxes = [...row.querySelectorAll("*")].filter((el) =>
        (el.getAttribute("class") ?? "")
          .split(/\s+/)
          .some((c) => clips.test(c)),
      );
      expect(boxes, row.textContent ?? "").toEqual([]);
      expect(row.className.split(/\s+/)).toContain("wrap-anywhere");
    }
  });
});

describe("the current folder", () => {
  it("ends a long name in an ellipsis, not a cut", () => {
    render(<CwdBreadcrumb {...base} cwd="/w/deep/nested" />);
    const current = document.querySelector("[aria-current=page]");
    const name = current?.querySelector("[data-crumb-name]");
    expect({
      item: current?.closest("li")?.className.split(/\s+/).includes("min-w-0"),
      name: name?.className.split(/\s+/).includes("truncate"),
      text: name?.textContent,
    }).toEqual({ item: true, name: true, text: "nested" });
  });
});
