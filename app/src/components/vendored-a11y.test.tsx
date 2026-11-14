// @vitest-environment jsdom

// These four files are regenerable: `pnpm dlx shadcn add` overwrites them, and
// a regeneration would silently restore the semantics each
// test below pins. Without a lock the loss is invisible — tsc and biome both
// pass either way. A red test here means the hand-edit was discarded; re-apply
// it, do not relax the assertion.

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

// vitest runs without `globals`, so testing-library's automatic teardown never
// registers and one test's DOM is visible to the next.
afterEach(cleanup);

import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbList,
  BreadcrumbPage,
} from "@/components/ui/breadcrumb";
import { ButtonGroup } from "@/components/ui/button-group";
import { InputGroup, InputGroupAddon } from "@/components/ui/input-group";
import { Item, ItemContent, ItemGroup } from "@/components/ui/item";

describe("breadcrumb.tsx — the current page is not a link", () => {
  it("marks the current page with aria-current only", () => {
    render(
      <Breadcrumb>
        <BreadcrumbList>
          <BreadcrumbItem>
            <BreadcrumbPage>Settings</BreadcrumbPage>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>,
    );
    const page = screen.getByText("Settings");
    expect(page.getAttribute("aria-current")).toBe("page");
    // shadcn ships role="link" aria-disabled="true", which announces the page
    // you are already on as a broken link.
    expect(page.getAttribute("role")).toBeNull();
    expect(page.getAttribute("aria-disabled")).toBeNull();
  });
});

describe("button-group.tsx — a native grouping element", () => {
  it("renders a fieldset rather than a div with role=group", () => {
    render(<ButtonGroup aria-label="Zoom" />);
    const group = screen.getByRole("group", { name: "Zoom" });
    expect(group.tagName).toBe("FIELDSET");
    expect(group.getAttribute("role")).toBeNull();
  });

  it("keeps min-w-0, which a fieldset needs and a div did not", () => {
    // A fieldset's UA `min-inline-size: min-content` is not reset by Tailwind
    // preflight's universal rule, so without this the group refuses to shrink.
    render(<ButtonGroup aria-label="Zoom" />);
    expect(
      screen.getByRole("group", { name: "Zoom" }).className.split(/\s+/),
    ).toContain("min-w-0");
  });
});

describe("input-group.tsx — a native grouping element", () => {
  it("renders a fieldset rather than a div with role=group", () => {
    render(<InputGroup aria-label="Search" />);
    const group = screen.getByRole("group", { name: "Search" });
    expect(group.tagName).toBe("FIELDSET");
    expect(group.getAttribute("role")).toBeNull();
  });

  it("does not nest a second group inside the addon", () => {
    // The addon is decoration around the control; announcing it as a group put
    // an empty grouping in the accessibility tree inside the real one.
    render(
      <InputGroup aria-label="Search">
        <InputGroupAddon>
          <span>icon</span>
        </InputGroupAddon>
      </InputGroup>,
    );
    expect(screen.getAllByRole("group")).toHaveLength(1);
  });
});

describe("item.tsx — an item group is not a list", () => {
  it("exposes no list role when its children are not list items", () => {
    render(
      <ItemGroup>
        <Item>
          <ItemContent>One</ItemContent>
        </Item>
      </ItemGroup>,
    );
    expect(screen.queryByRole("list")).toBeNull();
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
  });
});
