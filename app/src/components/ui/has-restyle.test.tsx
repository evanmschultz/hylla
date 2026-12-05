// @vitest-environment jsdom

import { readFile } from "node:fs/promises";
import path from "node:path";
import { StateChip } from "@/features/kanban/CardHeader";
import { APP, loadAppDesign } from "@/styles/tailwindDesign";
import { cleanup, render } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { Alert, AlertTitle } from "./alert";
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogHeader,
  AlertDialogMedia,
  AlertDialogTitle,
} from "./alert-dialog";
import { Button } from "./button";
import { ButtonGroup } from "./button-group";
import { Checkbox } from "./checkbox";
import { Command, CommandItem, CommandList, CommandShortcut } from "./command";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
  InputGroupTextarea,
} from "./input-group";
import { Item, ItemContent, ItemDescription, ItemMedia } from "./item";

// Chromium restyles the whole page on every insert while a style sheet holds
// a `:has()` inside `:is(... *)`, the selector Tailwind writes for
// `group-has-*` and `has-[...]:*:`. Card
// slow-chromium-seven-css-rules-restyle-the-whole-page-on-every-insert-2026-11-15.

afterEach(cleanup);

type Rule = { selector: string; decls: string[] };

let compile: (tokens: string[]) => Rule[];

/** Flattens Tailwind's nested output into plain rules; at-rules other than
 * `@media` hold no rule of ours and are skipped, and a `@media` is taken
 * as matching. */
function flatten(css: string): Rule[] {
  const rules: Rule[] = [];
  let i = 0;
  const block = (parent: string | null) => {
    let head = "";
    const decls: string[] = [];
    while (i < css.length) {
      const ch = css[i++];
      if (ch === "{") {
        const sel = head.trim();
        head = "";
        if (sel.startsWith("@media")) block(parent);
        else if (sel.startsWith("@")) block(null);
        else
          block(
            parent === null
              ? sel
              : sel.includes("&")
                ? sel.split("&").join(parent)
                : `${parent} ${sel}`,
          );
      } else if (ch === "}") {
        break;
      } else if (ch === ";") {
        decls.push(head.trim());
        head = "";
      } else {
        head += ch;
      }
    }
    if (parent !== null && decls.length) {
      rules.push({ selector: parent, decls });
    }
  };
  while (i < css.length) block(null);
  return rules;
}

/** True when the selector holds a `:has()` inside an `:is(...)` whose
 * argument ends in a descendant or child `*`. */
function hasInsideIsStar(selector: string): boolean {
  for (let at = selector.indexOf(":is("); at >= 0; ) {
    let depth = 0;
    let end = at + 3;
    for (; end < selector.length; end++) {
      if (selector[end] === "(") depth++;
      else if (selector[end] === ")" && --depth === 0) break;
    }
    const arg = selector.slice(at + 4, end).trim();
    if (arg.includes(":has(") && /[\s>]\*$/.test(arg)) return true;
    at = selector.indexOf(":is(", at + 1);
  }
  return false;
}

/** True when a `:has()` sits before a combinator and the part after it
 * names a `[data-slot]`. Measured on the board page: each such rule alone
 * restyled about 1200 more elements for 30 inserted rows (about 17 ms
 * against 6.6 ms), whatever the argument; the same test on the subject
 * itself, or a plain sibling combinator, cost nothing. */
function slotAfterHas(selector: string): boolean {
  for (let at = selector.indexOf(":has("); at >= 0; ) {
    let depth = 0;
    let end = at + 4;
    for (; end < selector.length; end++) {
      if (selector[end] === "(") depth++;
      else if (selector[end] === ")" && --depth === 0) break;
    }
    const rest = selector.slice(end + 1);
    const next = rest.search(/[\s>~+]/);
    if (next >= 0 && /\[data-slot/.test(rest.slice(next))) return true;
    at = selector.indexOf(":has(", end);
  }
  return false;
}

beforeAll(async () => {
  // jsdom has no ResizeObserver; cmdk's list watches its height.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  // jsdom has no scrollIntoView; cmdk scrolls its selected row into view.
  Element.prototype.scrollIntoView ??= () => {};
  const design = await loadAppDesign();
  compile = (tokens) =>
    design
      .candidatesToCss(tokens)
      .flatMap((css) => (css === null ? [] : flatten(css)));
}, 60_000);

function classTokens(root: ParentNode): string[] {
  const tokens = new Set<string>();
  for (const el of root.querySelectorAll("[class]")) {
    for (const t of (el.getAttribute("class") ?? "").split(/\s+/)) {
      if (t) tokens.add(t);
    }
  }
  return [...tokens];
}

/** Whether a rule compiled from the tree's own classes gives the target the
 * declaration. */
function applies(root: ParentNode, target: Element, decl: string): boolean {
  return compile(classTokens(root)).some(
    (r) => r.decls.includes(decl) && target.matches(r.selector),
  );
}

describe("the shape check", () => {
  it("flags the shape and passes its rewrite", () => {
    const cases: [string, boolean][] = [
      [".a:is(:where(.group\\/item):has(*[data-slot=x]) *)", true],
      [":is(.a:has(>[data-variant=outline]) > *)[data-slot=y]", true],
      [".a:is(:where(.group\\/x)[data-size=default] *)", false],
      [".a:has(*[data-slot=x]) [data-slot=y]", false],
      [".a:has(>svg)>[data-slot=y]", false],
    ];
    for (const [selector, flagged] of cases) {
      expect(hasInsideIsStar(selector), selector).toBe(flagged);
    }
  });

  it("flags a slot styled from a :has() above it", () => {
    const cases: [string, boolean][] = [
      ['.a:has([data-slot="x"]) [data-slot="y"]', true],
      ['.a:has(> svg) > [data-slot="y"]', true],
      ['.a:has(> input) > [data-align="y"]', false],
      ['.a [data-slot="y"]:has(~ * [data-slot="x"])', false],
      ['.a > svg ~ [data-slot="y"]', false],
      ['.a:has([data-slot="x"])', false],
    ];
    for (const [selector, flagged] of cases) {
      expect(slotAfterHas(selector), selector).toBe(flagged);
    }
  });
});

/** Paths under `src/`. */
const FILES = [
  "components/ui/item.tsx",
  "components/ui/alert-dialog.tsx",
  "components/ui/command.tsx",
  "components/ui/alert.tsx",
  "components/ui/button-group.tsx",
  "components/ui/input-group.tsx",
  "components/ui/checkbox.tsx",
  "features/kanban/CardHeader.tsx",
];

describe("components that restyled the whole page in Chromium", () => {
  it("write no :has() inside :is(... *), and style no slot from a :has() above it", async () => {
    const found: Record<string, string[]> = {};
    for (const name of FILES) {
      const src = await readFile(path.join(APP, "src", name), "utf8");
      const tokens = [...src.matchAll(/"([^"\n]*)"/g)].flatMap((m) =>
        m[1].split(/\s+/).filter(Boolean),
      );
      const bad = compile(tokens)
        .map((r) => r.selector)
        .filter((s) => hasInsideIsStar(s) || slotAfterHas(s));
      if (bad.length) found[name] = bad;
    }
    expect(found).toEqual({});
  });
});

type Case = {
  name: string;
  /** The tree in the state the rule serves, and in the state it does not. */
  on: ReactElement;
  off: ReactElement;
  target: (root: ParentNode) => Element | null;
  decl: string;
  /** Puts the rendered tree in its state, such as focus. */
  arrange?: (root: ParentNode) => void;
};

const media = (root: ParentNode) =>
  root.querySelector("[data-slot=item-media]");
const itemTree = (withDescription: boolean) => (
  <Item>
    <ItemMedia>m</ItemMedia>
    <ItemContent>
      {withDescription && <ItemDescription>d</ItemDescription>}
    </ItemContent>
  </Item>
);
const dialogTree = (withMedia: boolean) => (
  <AlertDialog open>
    <AlertDialogContent>
      <AlertDialogHeader>
        {withMedia && <AlertDialogMedia>m</AlertDialogMedia>}
        <AlertDialogTitle>t</AlertDialogTitle>
        <AlertDialogDescription>d</AlertDialogDescription>
      </AlertDialogHeader>
    </AlertDialogContent>
  </AlertDialog>
);
const commandTree = (withShortcut: boolean) => (
  <Command>
    <CommandList>
      <CommandItem>
        run
        {withShortcut && <CommandShortcut>K</CommandShortcut>}
      </CommandItem>
    </CommandList>
  </Command>
);
const alertTree = (withIcon: boolean) => (
  <Alert>
    {withIcon && <svg aria-hidden="true" />}
    <AlertTitle>t</AlertTitle>
  </Alert>
);
const groupTree = (variant: "outline" | "default", outlineLast = false) => (
  <ButtonGroup>
    {!outlineLast && <Button variant={variant}>b</Button>}
    <button type="button" data-slot="select-trigger">
      s
    </button>
    <div data-slot="input-group">i</div>
    {outlineLast && <Button variant={variant}>b</Button>}
  </ButtonGroup>
);
/** A Radix select in a group: its trigger, then the hidden native select. */
const groupSelectTree = (hiddenSelect: boolean) => (
  <ButtonGroup>
    <Button variant="outline">b</Button>
    <button type="button" data-slot="select-trigger">
      s
    </button>
    {hiddenSelect ? <select aria-hidden="true" tabIndex={-1} /> : <span />}
  </ButtonGroup>
);

const inputGroupTree = (align: "block-start" | "block-end", input: boolean) => (
  <InputGroup>
    <InputGroupAddon align={align}>a</InputGroupAddon>
    {input ? (
      <InputGroupInput aria-label="i" />
    ) : (
      <InputGroupTextarea aria-label="i" />
    )}
  </InputGroup>
);
const addon = (root: ParentNode) =>
  root.querySelector("[data-slot=input-group-addon]");
const COLUMNS = [
  { name: "ready", label: "Ready", position: 0 },
  { name: "done", label: "Done", position: 1 },
];
const chipTree = (busy: boolean) => (
  <StateChip
    card={{ column: "ready", title: "A card" }}
    columns={COLUMNS}
    busy={busy}
    onMove={() => {}}
  />
);
/** The drawn chip: the select's sibling that the reader sees. */
const chipFace = (root: ParentNode) =>
  root.querySelector("[data-state-chip] > span");
const focusSelect = (root: ParentNode) =>
  root.querySelector<HTMLSelectElement>("[data-state-chip] select")?.focus();

const CASES: Case[] = [
  {
    name: "item media drops half a step beside a description",
    on: itemTree(true),
    off: itemTree(false),
    target: media,
    decl: "--tw-translate-y: calc(var(--spacing) * 0.5)",
  },
  {
    name: "item media sits at the top beside a description",
    on: itemTree(true),
    off: itemTree(false),
    target: media,
    decl: "align-self: flex-start",
  },
  {
    name: "alert dialog title moves beside its media",
    on: dialogTree(true),
    off: dialogTree(false),
    target: (root) => root.querySelector("[data-slot=alert-dialog-title]"),
    decl: "grid-column-start: 2",
  },
  {
    name: "command row hides its tick beside a shortcut",
    on: commandTree(true),
    off: commandTree(false),
    target: (root) =>
      root.querySelector("[data-slot=command-item]")?.lastElementChild ?? null,
    decl: "display: none",
  },
  {
    name: "alert title moves beside its icon",
    on: alertTree(true),
    off: alertTree(false),
    target: (root) => root.querySelector("[data-slot=alert-title]"),
    decl: "grid-column-start: 2",
  },
  {
    name: "outline group gives its select trigger the border colour",
    on: groupTree("outline"),
    off: groupTree("default"),
    target: (root) => root.querySelector("[data-slot=select-trigger]"),
    decl: "border-color: var(--border)",
  },
  {
    name: "outline group gives its input group the border colour",
    on: groupTree("outline"),
    off: groupTree("default"),
    target: (root) => root.querySelector("[data-slot=input-group]"),
    decl: "border-color: var(--border)",
  },
  {
    name: "outline group gives a trigger before its outline button the border colour",
    on: groupTree("outline", true),
    off: groupTree("default", true),
    target: (root) => root.querySelector("[data-slot=select-trigger]"),
    decl: "border-color: var(--border)",
  },
  {
    name: "outline group gives an input group before its outline button the border colour",
    on: groupTree("outline", true),
    off: groupTree("default", true),
    target: (root) => root.querySelector("[data-slot=input-group]"),
    decl: "border-color: var(--border)",
  },
  {
    name: "outline group rings its focused select trigger",
    on: groupTree("outline"),
    off: groupTree("default"),
    arrange: (root) =>
      root.querySelector<HTMLElement>("[data-slot=select-trigger]")?.focus(),
    target: (root) => root.querySelector("[data-slot=select-trigger]"),
    decl: "border-color: var(--ring)",
  },
  {
    name: "group rounds its last select trigger before a hidden select",
    on: groupSelectTree(true),
    off: groupSelectTree(false),
    target: (root) => root.querySelector("[data-slot=select-trigger]"),
    decl: "border-top-right-radius: var(--radius-md)",
  },
  {
    name: "input group's top addon takes more room above an input",
    on: inputGroupTree("block-start", true),
    off: inputGroupTree("block-start", false),
    target: addon,
    decl: "padding-top: calc(var(--spacing) * 3.5)",
  },
  {
    name: "input group's bottom addon takes more room below an input",
    on: inputGroupTree("block-end", true),
    off: inputGroupTree("block-end", false),
    target: addon,
    decl: "padding-bottom: calc(var(--spacing) * 3.5)",
  },
  {
    name: "state chip fades while its select is disabled",
    on: chipTree(true),
    off: chipTree(false),
    target: chipFace,
    decl: "opacity: 60%",
  },
  {
    name: "state chip draws the focus ring while its select has focus",
    on: chipTree(false),
    off: chipTree(false),
    arrange: focusSelect,
    target: chipFace,
    decl: "outline-color: var(--ring)",
  },
];

describe("the same drawing in each state", () => {
  it("styles the part only in the state its rule serves", () => {
    for (const c of CASES) {
      for (const [state, tree, expected] of [
        ["on", c.on, true],
        ["off", c.off, false],
      ] as const) {
        render(tree);
        if (state === "on") c.arrange?.(document.body);
        const target = c.target(document.body);
        expect(target, `${c.name} (${state}): part`).not.toBeNull();
        expect(
          applies(document.body, target as Element, c.decl),
          `${c.name} (${state})`,
        ).toBe(expected);
        cleanup();
      }
    }
  });

  it("leaves a disabled checkbox unfaded, as its doc says", () => {
    render(<Checkbox disabled aria-label="c" />);
    const box = document.querySelector("[data-slot=checkbox]");
    expect(box).not.toBeNull();
    expect(applies(document.body, box as Element, "opacity: 50%")).toBe(false);
  });

  it("marks the command row's tick so the row can hide it", () => {
    render(commandTree(true));
    const row = document.querySelector("[data-slot=command-item]");
    expect(row?.lastElementChild?.getAttribute("data-slot")).toBe(
      "command-item-check",
    );
  });
});
