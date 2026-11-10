// @vitest-environment jsdom

import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  alerts,
  appliedBackground,
  boot,
  chooseTheme,
  demoControl as control,
  endTest,
  FULL,
  LONG,
  nameOf,
  passage,
  press,
  stubPage,
  stubSystemScheme,
  themeMode,
} from "./boot.test-support";

vi.mock("react-dom/client", async (original) =>
  (await import("./boot.test-support")).recordRoots(
    await original<typeof import("react-dom/client")>(),
  ),
);
vi.mock("@tanstack/react-virtual", async () => {
  return (await import("./boot.test-support")).allRows;
});

beforeEach(() => void stubPage());
afterEach(endTest);

const TOUCH = [
  ["iPhone portrait", "?device=iphone&orient=portrait&shot=drawer-shut"],
  ["iPad portrait", "?device=ipad&orient=portrait&shot=drawer-shut"],
  ["iPad compact", "?device=ipad&orient=compact&shot=drawer-shut"],
] as const;

describe.each(TOUCH)("touch: %s", (_where, query) => {
  it("Spaces opens the selected project's Spaces", async () => {
    await boot(query);
    press(control(/\bspaces\b/i));
    await screen.findByText("New space", {}, LONG);
    await screen.findAllByText("O-B-P", {}, LONG);
    await screen.findAllByText("R-V-L", {}, LONG);
  });

  it("the helper opens, says DEMO, and closes", async () => {
    await boot(query);
    expect(document.querySelector("[data-ai-mini-window]")).toBeNull();
    press(control(/\bhelper\b/i));
    await waitFor(
      () =>
        expect(document.querySelector("[data-ai-mini-window]")).not.toBeNull(),
      LONG,
    );
    const win = document.querySelector<HTMLElement>("[data-ai-mini-window]");
    if (!win) throw new Error("the helper window did not mount");
    // No leading boundary: the session title runs straight into the first message.
    await waitFor(() => expect(win.textContent).toMatch(/DEMO\b/), LONG);
    press(within(win).getByRole("button", { name: "Close" }));
    await waitFor(() =>
      expect(document.querySelector("[data-ai-mini-window]")).toBeNull(),
    );
  });

  it("holds the same demo controls as the desktop", async () => {
    await boot(query);
    for (const name of [
      /standalone applet|learning quiz/i,
      /openui/i,
      /\btheme\b/i,
      /reset demo/i,
    ]) {
      expect(control(name)).toBeTruthy();
    }
  });
});

describe("what the demo says is not final", () => {
  const NOT_FINAL = [
    /\bnot final\b/i,
    /\bpopovers?\b/i,
    /\bdrop-?\s?down menus?\b/i,
    /\bhelper\b[^.]*\bcorners?\b/i,
  ];

  /** Beside the label, or behind a control whose own name says what it holds. */
  async function reveal(): Promise<void> {
    if (passage(NOT_FINAL) !== null) return;
    const more = [
      ...document.querySelectorAll("button,summary,[role=button]"),
    ].find((c) => /not final/i.test(nameOf(c)));
    if (!more) return;
    press(more);
    if (more.parentElement instanceof HTMLDetailsElement) {
      more.parentElement.open = true;
    }
    await waitFor(() => expect(passage(NOT_FINAL)).not.toBeNull());
  }

  it.each<readonly [string, string]>([
    ["desktop", `${FULL}baseline`],
    ...TOUCH,
  ])("%s says in visible words that popovers, dropdown menus and the helper's corner are not final", async (_where, query) => {
    await boot(query);
    await reveal();
    expect(passage(NOT_FINAL)).not.toBeNull();
  });

  const WORDS =
    "Popovers, dropdown menus and the helper's corner are not final.";
  const plant = (className: string) => {
    const p = document.createElement("p");
    p.className = className;
    p.textContent = WORDS;
    document.body.append(p);
    return p;
  };

  it("does not count words only a screen reader gets", () => {
    const p = plant("sr-only");
    expect(passage(NOT_FINAL)).toBeNull();
    p.remove();
  });

  it("counts the same words when they are in plain view", () => {
    const p = plant("text-small");
    expect(passage(NOT_FINAL)).toBe(WORDS);
    p.remove();
  });
});

describe("the label's colours", () => {
  const LITERAL =
    /\[(oklch|#|rgb|hsl|color)|(^|:)(bg|text|border)-(black|white)\b|-(slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose)-\d/;

  it.each<readonly [string, string]>([
    ["desktop", `${FULL}baseline`],
    ...TOUCH,
  ])("%s: theme tokens only", async (_where, query) => {
    await boot(query);
    const label = document.querySelector("[data-demo-label]");
    if (!label) throw new Error("no demo label");
    const own = [label, ...label.querySelectorAll("p")];
    expect(own.length).toBeGreaterThan(1);
    for (const el of own) {
      const literal = [...el.classList].filter((c) => LITERAL.test(c));
      expect(literal).toEqual([]);
      expect(el.getAttribute("style") ?? "").not.toMatch(
        /color|background|oklch|rgb|#/i,
      );
    }
    expect(
      [...label.classList].some((c) => /^bg-[a-z]/.test(c)),
      "the label draws no background of its own",
    ).toBe(true);
  });
});

describe("the theme switch", () => {
  const root = document.documentElement.classList;

  const expectApplied = async (mode: "dark" | "light", background: string) =>
    waitFor(() => {
      expect(root.contains(mode)).toBe(true);
      expect(appliedBackground()).toBe(background);
    }, LONG);

  async function startLight(): Promise<string> {
    await waitFor(() => {
      expect(root.contains("light")).toBe(true);
      expect(appliedBackground()).not.toBe("");
    }, LONG);
    return appliedBackground();
  }

  it("moves the page through the app's own theme code, both ways", async () => {
    await boot(`${FULL}baseline`);
    const light = await startLight();

    await chooseTheme("dark");
    await waitFor(() => expect(root.contains("dark")).toBe(true), LONG);
    expect(root.contains("light")).toBe(false);
    const dark = appliedBackground();
    expect(dark, "the provider applied no dark palette").not.toBe(light);

    await chooseTheme("light");
    await expectApplied("light", light);
    expect(alerts()).toEqual([]);
  });

  it("offers system, which follows what the system says", async () => {
    stubSystemScheme(true);
    await boot(`${FULL}baseline`);
    await waitFor(() => expect(root.contains("dark")).toBe(true), LONG);

    await chooseTheme("light");
    await waitFor(() => expect(root.contains("light")).toBe(true), LONG);

    await chooseTheme("system");
    await waitFor(() => expect(root.contains("dark")).toBe(true), LONG);
    expect(alerts()).toEqual([]);
  });

  it("keeps the chosen mode when the frame unloads", async () => {
    await boot(`${FULL}baseline`);
    await startLight();
    await chooseTheme("dark");
    await waitFor(() => expect(root.contains("dark")).toBe(true), LONG);
    const dark = appliedBackground();

    await boot("");
    await expectApplied("dark", dark);
    expect(await themeMode()).toBe("dark");
    expect(alerts()).toEqual([]);
  });
});
