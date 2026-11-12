import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { workWrite, workWrites } from "./work-writes";

/**
 * ONE SET OF TEXT ROLES, EVERY SIZE A SHARE OF THE GLOBAL BASE, AND BOLD THAT
 * CHANGES WEIGHT ONLY (DL-598), read off the board as the browser draws it, on
 * every viewport project: the phone, the iPad and the desktop.
 *
 * The standalone board route mounts no settings store, so each case writes the
 * fonts with the app's own `applyFonts` and `surfaceFontCss`, the functions
 * every window calls, and then reads computed styles.
 *
 * Each case mints its own cards, keyed by project and time: one asks a
 * question nobody has opened (it needs attention), one does not.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";

/** The shares of the base each role draws at (`fontSettings.ts`). */
const ROLES = {
  small: 0.9,
  body: 1,
  label: 1,
  section: 1.15,
  panel: 1.3,
  page: 1.5,
} as const;

function mint(project: string): { quiet: string; asking: string } {
  const stamp = `${project}-${Date.now().toString(36)}`;
  const card = (what: string, ask: boolean): string => {
    const key = `e2e-roles-${what}-${stamp}`;
    const made = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `Roles ${what}`,
      body: "Minted by text-roles.spec.ts.",
    }) as { node_id: string };
    if (ask) {
      workWrite("hylla_question_ask", {
        card_id: key,
        author: ORCH,
        title: "Which size?",
        body: "Say which size reads best.",
      });
    }
    return made.node_id;
  };
  return { quiet: card("quiet", false), asking: card("asking", true) };
}

/** Writes the fonts as a window with these settings would. */
async function applyFonts(
  page: Page,
  fontSize: number,
  weight: string,
  boldStep: number,
): Promise<void> {
  await page.evaluate(
    async ([size, w, step]) => {
      type Mod = Record<string, (...a: unknown[]) => unknown>;
      const fonts = (await import(
        "/src/modules/settings/fontSettings.ts" as string
      )) as Mod;
      const store = (await import(
        "/src/modules/settings/store.ts" as string
      )) as Mod & { DEFAULT_PREFERENCES: Record<string, unknown> };
      const apply = (await import(
        "/src/modules/settings/useApplyFonts.ts" as string
      )) as Mod;
      const prefs = {
        ...store.DEFAULT_PREFERENCES,
        fontSize: size,
        codeFontWeight: w,
        boldStep: step,
      };
      apply.applyFonts(document.documentElement, {
        fontSize: size,
        uiFontFamily: "",
        codeFontFamily: "",
        codeFontWeight: w,
        boldStep: step,
        terminalFace: "",
        terminalWeight: w,
        terminalBoldWeight: fonts.boldWeight(w, step),
        editorSize: fonts.editorFontSizeCss(prefs),
        surfaceCss: fonts.surfaceFontCss(prefs, false, 1),
        monoDetected: false,
      });
    },
    [fontSize, weight, boldStep] as const,
  );
}

type Read = {
  quiet: { px: number; weight: number };
  asking: { px: number; weight: number };
  column: number;
  /** Every size any text on the board is drawn at. */
  sizes: number[];
  /** Every weight any text on the board is drawn at. */
  weights: number[];
  /** One element drawn at each size and weight, to name an offender. */
  seen: Record<string, string>;
  /**
   * Every text drawn heavier than the lightest weight on the board that sits
   * in nothing that needs attention: an unseen card, an alert, an error, a
   * count bubble (DL-598 item 4).
   */
  boldAtRest: string[];
};

async function read(page: Page, ids: { quiet: string; asking: string }) {
  // Some controls animate their text's size: read once no transition runs.
  await page.waitForFunction(
    () =>
      document
        .getAnimations()
        .filter((a) => a instanceof CSSTransition && a.playState === "running")
        .length === 0,
  );
  return page.evaluate(({ quiet, asking }): Read => {
    const at = (id: string) => {
      const el = document.querySelector(`[data-board-card-id="${id}"]`);
      if (el === null) throw new Error(`card ${id} is not drawn`);
      const cs = getComputedStyle(el);
      return {
        px: Number.parseFloat(cs.fontSize),
        weight: Number.parseFloat(cs.fontWeight),
      };
    };
    const label = document.querySelector("[data-column-label]");
    if (label === null) throw new Error("no column label");
    const board = document.querySelector('[data-font-surface="board"]');
    if (board === null) throw new Error("no board surface");
    const sizes = new Set<number>();
    const weights = new Set<number>();
    const seen: Record<string, string> = {};
    const drawn: { el: Element; words: string; weight: number }[] = [];
    for (const el of board.querySelectorAll("*")) {
      // A select's options are drawn by the system's own menu, never on the
      // board; the select itself, which shows the chosen one, is read.
      if (el.tagName === "OPTION") continue;
      const words = [...el.childNodes]
        .filter((n) => n.nodeType === Node.TEXT_NODE)
        .map((n) => n.textContent?.trim() ?? "")
        .join(" ")
        .trim();
      if (!words) continue;
      const cs = getComputedStyle(el);
      const px = Number.parseFloat(cs.fontSize);
      const weight = Number.parseFloat(cs.fontWeight);
      sizes.add(px);
      weights.add(weight);
      drawn.push({ el, words, weight });
      seen[`${px}px ${cs.fontWeight}`] ??=
        `${el.tagName.toLowerCase()}.${el.getAttribute("class") ?? ""}: ${words.slice(0, 30)}`;
    }
    const lightest = Math.min(...weights);
    const ATTENTION =
      '[data-attention], [role="alert"], [data-tone="error"], [data-count-bubble]';
    const boldAtRest = drawn
      .filter((d) => d.weight > lightest && d.el.closest(ATTENTION) === null)
      .map(
        (d) =>
          `${d.weight} ${d.el.tagName.toLowerCase()}.${d.el.getAttribute("class") ?? ""}: ${d.words.slice(0, 30)}`,
      );
    return {
      quiet: at(quiet),
      asking: at(asking),
      column: Number.parseFloat(getComputedStyle(label).fontSize),
      sizes: [...sizes].sort((a, b) => a - b),
      weights: [...weights].sort((a, b) => a - b),
      seen,
      boldAtRest,
    };
  }, ids);
}

const BASES: ReadonlyArray<readonly [number, string, number, number, number]> =
  [
    // base, weight as stored, normal, bold, bold step (DL-609 item 2)
    [11, "300", 300, 400, 100],
    [12, "normal", 400, 500, 100],
    [16, "300", 300, 600, 300],
    [16, "normal", 400, 600, 200],
  ];

test("every board text is a role of the base; attention is bold at the same size", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const ids = mint(info.project.name);
  await page.goto(KANBAN_URL);
  for (const id of [ids.quiet, ids.asking]) {
    await expect(page.locator(`[data-board-card-id="${id}"]`)).toBeAttached({
      timeout: 30_000,
    });
  }
  await expect(
    page.locator(`[data-board-card-id="${ids.asking}"]`),
  ).toHaveAttribute("data-attention", "");

  for (const [base, weight, normal, bold, step] of BASES) {
    await applyFonts(page, base, weight, step);
    const allowed = Object.values(ROLES).map((r) => Math.round(base * r));
    await expect
      .poll(async () => (await read(page, ids)).quiet.px)
      .toBe(Math.round(base * ROLES.body));
    const now = await read(page, ids);
    expect(
      {
        quiet: now.quiet,
        asking: now.asking,
        column: now.column,
      },
      `base ${base}, weight ${weight}`,
    ).toEqual({
      // A card is body text, at the chosen weight, unless it needs attention.
      quiet: { px: base, weight: normal },
      // Then it is bold, and no bigger (DL-598 R3, R4).
      asking: { px: base, weight: bold },
      column: Math.round(base * ROLES.section),
    });
    // Every size on the board is one of the roles; every weight one of two.
    expect(
      now.sizes.filter((px) => !allowed.includes(px)),
      `sizes off the roles at base ${base}: ${JSON.stringify(now.seen)}`,
    ).toEqual([]);
    expect(
      now.weights.filter((w) => w !== normal && w !== bold),
      `weights at ${weight}: ${JSON.stringify(now.seen)}`,
    ).toEqual([]);
    // Nothing on the board is bold unless it needs attention (DL-598 item 4):
    // column heads, counts, buttons and run cards are all at rest.
    expect(now.boldAtRest, `bold at rest, base ${base}`).toEqual([]);
    await page
      .locator(`[data-board-card-id="${ids.asking}"]`)
      .scrollIntoViewIfNeeded();
    await page.screenshot({
      path: info.outputPath(`board-${base}-${weight}.png`),
    });
  }
  expect(errors, errors.join("\n")).toHaveLength(0);
});

/**
 * A card's text and a comment on it, as Markdown: their bold and headings are
 * thicker and never larger (DL-598 item 3), at the bold weight, never at the
 * normal one. The board's title is a panel title (DL-598 item 2).
 */
test("Markdown bold and headings draw bold at their role's size; the board's title is a panel title", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const errors = collectBrowserErrors(page);
  const key = `e2e-roles-md-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: "Roles markdown",
    body: "## Steps\n\nSay **this** now.",
  }) as { node_id: string };
  // A comment is the card's own agent's: only a card-pinned serve takes it.
  workWrites(
    [
      [
        "hylla_card_comment",
        {
          card_id: key,
          agent_id: "builder",
          body: "### Seen\n\nIt reads **well**.",
        },
      ],
    ],
    { cardKey: key, agentId: "builder" },
  );
  await page.goto(KANBAN_URL);
  const opener = page.locator(`[data-board-card-id="${card.node_id}"]`);
  await expect(opener).toBeAttached({ timeout: 30_000 });
  const [base, weight, normal, bold, step] = BASES[0];
  await applyFonts(page, base, weight, step);
  const title = page.locator("[data-board-header] [data-panel-title]");
  await expect
    .poll(async () =>
      title.evaluate((el) => {
        const cs = getComputedStyle(el);
        return [Number.parseFloat(cs.fontSize), Number(cs.fontWeight)];
      }),
    )
    .toEqual([Math.round(base * ROLES.panel), normal]);

  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  await detail.getByRole("button", { name: "Show details" }).click();
  await expect(detail.getByText("well", { exact: true })).toBeVisible();
  const drawn = await detail.evaluate((root) =>
    [
      ...root.querySelectorAll(
        '[data-streamdown="strong"], [data-markdown-heading]',
      ),
    ].map((el) => {
      const cs = getComputedStyle(el);
      return {
        words: el.textContent ?? "",
        px: Number.parseFloat(cs.fontSize),
        weight: Number(cs.fontWeight),
      };
    }),
  );
  const section = Math.round(base * ROLES.section);
  expect(drawn).toEqual([
    { words: "Steps", px: section, weight: bold },
    { words: "this", px: base, weight: bold },
    { words: "Seen", px: section, weight: bold },
    { words: "well", px: base, weight: bold },
  ]);
  await page.screenshot({ path: info.outputPath(`markdown-${base}.png`) });
  expect(errors, errors.join("\n")).toHaveLength(0);
});

test("a board with its own size draws its roles from that size, not the base", async ({
  page,
}, info) => {
  const errors = collectBrowserErrors(page);
  const ids = mint(`${info.project.name}-own`);
  await page.goto(KANBAN_URL);
  await expect(
    page.locator(`[data-board-card-id="${ids.quiet}"]`),
  ).toBeAttached({ timeout: 30_000 });
  await page.evaluate(async () => {
    type Mod = Record<string, (...a: unknown[]) => unknown>;
    const fonts = (await import(
      "/src/modules/settings/fontSettings.ts" as string
    )) as Mod;
    const store = (await import(
      "/src/modules/settings/store.ts" as string
    )) as { DEFAULT_PREFERENCES: Record<string, unknown> };
    const apply = (await import(
      "/src/modules/settings/useApplyFonts.ts" as string
    )) as Mod;
    const prefs = {
      ...store.DEFAULT_PREFERENCES,
      fontSize: 11,
      surfaceFontSizes: { board: 16 },
    };
    apply.applyFonts(document.documentElement, {
      fontSize: 11,
      uiFontFamily: "",
      codeFontFamily: "",
      codeFontWeight: "normal",
      boldStep: 100,
      terminalFace: "",
      terminalWeight: "normal",
      terminalBoldWeight: "500",
      editorSize: fonts.editorFontSizeCss(prefs),
      surfaceCss: fonts.surfaceFontCss(prefs, false, 1),
      monoDetected: false,
    });
  });
  await expect.poll(async () => (await read(page, ids)).quiet.px).toBe(16);
  const now = await read(page, ids);
  expect({
    quiet: now.quiet.px,
    asking: now.asking.px,
    column: now.column,
  }).toEqual({ quiet: 16, asking: 16, column: Math.round(16 * ROLES.section) });
  // Text that names no role is the surface's body too, never the window's.
  const own = Object.values(ROLES).map((r) => Math.round(16 * r));
  expect(
    now.sizes.filter((px) => !own.includes(px)),
    `sizes off the board's own roles: ${JSON.stringify(now.seen)}`,
  ).toEqual([]);
  // The window's own root stays at the base.
  expect(
    await page.evaluate(() =>
      getComputedStyle(document.documentElement).getPropertyValue("--fs-body"),
    ),
  ).toBe("11px");
  expect(errors, errors.join("\n")).toHaveLength(0);
});
