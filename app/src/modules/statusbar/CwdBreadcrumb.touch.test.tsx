// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CwdBreadcrumb } from "./CwdBreadcrumb";

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

/** Reads the one size that keeps 44 pt on the glass at every page zoom. */
const touchSized = (el: Element) =>
  (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => /^(?:min-)?(?:h|size)-\(--touch-target\)$/.test(c));

const PATH_MENU = "Go to a folder in this path";

function fileMode() {
  render(
    <CwdBreadcrumb
      cwd={null}
      home="/home/e"
      onCd={() => {}}
      filePath="/w/deep/nested/file.txt"
    />,
  );
}

function cwdMode() {
  render(<CwdBreadcrumb cwd="/w/deep/nested" home="/home/e" onCd={() => {}} />);
}

/** Every control the breadcrumb draws, by what a finger would aim at. */
function controls(): Element[] {
  return [...document.querySelectorAll("ol button")];
}

describe("the breadcrumb's folders", () => {
  it("the collapsed folders are named for what the menu does", () => {
    fileMode();
    expect(screen.getByRole("button", { name: PATH_MENU })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /hidden/i })).toBeNull();
  });

  it("each is a finger's size on the phone, a file open", () => {
    vi.stubEnv("MODE", "mobile");
    fileMode();
    const small = controls()
      .filter((el) => !touchSized(el))
      .map((el) => el.getAttribute("aria-label") ?? el.textContent);
    expect(controls().length).toBeGreaterThan(1);
    expect(small).toEqual([]);
  });

  it("each is a finger's size on the phone, in a folder", () => {
    vi.stubEnv("MODE", "mobile");
    cwdMode();
    const small = controls()
      .filter((el) => !touchSized(el))
      .map((el) => el.getAttribute("aria-label") ?? el.textContent);
    expect(controls().length).toBeGreaterThan(2);
    expect(small).toEqual([]);
  });

  /**
   * At phone width the strip beside the breadcrumb holds Keys, Compose and
   * More, which leave it room for two 44 pt controls and their separators.
   * Every folder above the current one folds into the path menu, so the
   * current folder is the second control and its name stays on screen.
   */
  it("on the phone, the path menu is the only control before the folder", () => {
    vi.stubEnv("MODE", "mobile");
    cwdMode();
    const shown = controls()
      .filter((el) => !el.closest(".max-md\\:hidden"))
      .map((el) => el.getAttribute("aria-label") ?? el.textContent);
    expect(shown).toEqual([PATH_MENU, "nested"]);
  });

  it("on the phone, the path menu still reaches the top folder", () => {
    vi.stubEnv("MODE", "mobile");
    cwdMode();
    const menu = screen.getByRole("button", { name: PATH_MENU });
    fireEvent.pointerDown(menu, { button: 0, ctrlKey: false });
    const rows = screen.getAllByRole("menuitem").map((el) => el.textContent);
    expect(rows).toEqual(["/", "w", "deep"]);
  });

  it("on the phone, a long folder name ends in an ellipsis, not a cut", () => {
    vi.stubEnv("MODE", "mobile");
    cwdMode();
    const current = document.querySelector("[aria-current=page]");
    const name = current?.querySelector("[data-crumb-name]");
    expect({
      item: current?.closest("li")?.className.split(/\s+/).includes("min-w-0"),
      name: name?.className.split(/\s+/).includes("truncate"),
      text: name?.textContent,
    }).toEqual({ item: true, name: true, text: "nested" });
  });

  it("keeps the desktop's size where a pointer uses it", () => {
    vi.stubEnv("MODE", "development");
    cwdMode();
    expect(controls().filter(touchSized)).toEqual([]);
  });
});
