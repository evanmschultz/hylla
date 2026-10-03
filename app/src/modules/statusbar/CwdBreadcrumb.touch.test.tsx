// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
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

  it("keeps the desktop's size where a pointer uses it", () => {
    vi.stubEnv("MODE", "development");
    cwdMode();
    expect(controls().filter(touchSized)).toEqual([]);
  });
});
