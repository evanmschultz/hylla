// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSub,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "./dropdown-menu";

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

/** Reads the one size that keeps 44 pt on the glass at every page zoom. */
const touchSized = (el: Element) =>
  (el.getAttribute("class") ?? "")
    .split(/\s+/)
    .some((c) => /^(?:min-)?(?:h|size)-\(--touch-target\)$/.test(c));

/** Every kind of row a menu draws, open, as a reader finds it. */
function menu(): Record<string, boolean> {
  render(
    <DropdownMenu open>
      <DropdownMenuTrigger>Open</DropdownMenuTrigger>
      <DropdownMenuContent>
        <DropdownMenuItem>Plain</DropdownMenuItem>
        <DropdownMenuCheckboxItem checked>Check</DropdownMenuCheckboxItem>
        <DropdownMenuRadioGroup value="a">
          <DropdownMenuRadioItem value="a">Radio</DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
        <DropdownMenuSub>
          <DropdownMenuSubTrigger>Sub</DropdownMenuSubTrigger>
        </DropdownMenuSub>
      </DropdownMenuContent>
    </DropdownMenu>,
  );
  return {
    plain: touchSized(screen.getByRole("menuitem", { name: "Plain" })),
    check: touchSized(screen.getByRole("menuitemcheckbox", { name: "Check" })),
    radio: touchSized(screen.getByRole("menuitemradio", { name: "Radio" })),
    sub: touchSized(screen.getByRole("menuitem", { name: "Sub" })),
  };
}

describe("a menu's rows", () => {
  it("are each a finger's height on the phone", () => {
    vi.stubEnv("MODE", "mobile");
    expect(menu()).toEqual({
      plain: true,
      check: true,
      radio: true,
      sub: true,
    });
  });

  it("keep the desktop's height where a pointer uses them", () => {
    vi.stubEnv("MODE", "development");
    expect(menu()).toEqual({
      plain: false,
      check: false,
      radio: false,
      sub: false,
    });
  });
});
