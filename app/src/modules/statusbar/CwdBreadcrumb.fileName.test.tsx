// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CwdBreadcrumb } from "./CwdBreadcrumb";

afterEach(cleanup);

const classes = (el: Element | null) =>
  (el?.getAttribute("class") ?? "").split(/\s+/);

/**
 * jsdom lays nothing out, so this reads what the name ASKS for: to give way
 * with an ellipsis rather than be cut at the strip's edge mid-letter. The
 * drawn result is the simulator pass's to see.
 */
describe("a file's name in the breadcrumb", () => {
  const NAME = "a-rather-long-file-name-for-search-hits.txt";

  it("ends in an ellipsis when the strip is too narrow, never cut mid-letter", () => {
    render(
      <CwdBreadcrumb
        cwd={null}
        home="/home/e"
        onCd={() => {}}
        filePath={`/w/deep/nested/${NAME}`}
      />,
    );
    const name = screen.getByText(NAME);
    const item = name.closest("li");
    expect({
      name: classes(name).filter((c) => ["truncate", "min-w-0"].includes(c)),
      item: classes(item).filter((c) => ["min-w-0"].includes(c)),
      list: classes(name.closest("ol")).includes("overflow-x-auto"),
    }).toEqual({
      name: ["min-w-0", "truncate"],
      item: ["min-w-0"],
      // A list that scrolls hands the overflow to its scroller, which is what
      // cut the name: the name must be what gives way.
      list: false,
    });
  });

  it("keeps the folders ahead of it whole, so only the name gives way", () => {
    render(
      <CwdBreadcrumb
        cwd={null}
        home="/home/e"
        onCd={() => {}}
        filePath={`/w/deep/nested/${NAME}`}
      />,
    );
    const items = [
      ...(screen.getByText(NAME).closest("ol")?.children ?? []),
    ].filter((el) => !el.querySelector(`[aria-current="page"]`));
    expect(items.length).toBeGreaterThan(0);
    for (const el of items) {
      // `contents` boxes draw no box of their own; their children are checked.
      const boxes = classes(el).includes("contents") ? [...el.children] : [el];
      for (const box of boxes) {
        expect(classes(box), box.outerHTML.slice(0, 80)).toContain("shrink-0");
      }
    }
  });
});
