import { readFileSync } from "node:fs";
import path from "node:path";
import type { Locator, Page } from "@playwright/test";
import { answerCommands, BACKEND } from "./a11y-ipc";
import { phoneOrigin, stopPhoneVite } from "./phone-vite";
import { expect, test } from "./strict-page";
import { installTauriShellBridge, KANBAN_ROUTES } from "./tauri-shell-bridge";
import { installTauriStub } from "./tauri-stub";

/**
 * A DESKTOP'S NO IS REDIALLED BEFORE IT IS BELIEVED, on the phone build at a
 * phone's width. The desktop closes every failed admission with the same 4000
 * — a busy handshake gate, a handshake slower than its bound, a revoked phone —
 * so the phone redials it on the declared schedule like a drop, and says it was
 * refused only once every declared redial was refused too.
 *
 * The phone's native link answers from a fixture shaped like
 * `mobile/src-tauri`'s refusal; the number of redials is the one the phone
 * ships (`mobile/src-tauri/defaults/phone-link.json`), on waits made small:
 * the shipped waits add up to minutes, and their sum is `reconnect.test.ts`'s
 * to hold. A link that comes back live
 * needs the native link and is proven in `PhoneDesktop.test.tsx`; this proves
 * the page in a real engine keeps dialling and what it shows meanwhile.
 */

const shippedFile = (name: string): Record<string, number> =>
  JSON.parse(
    readFileSync(
      path.resolve(
        import.meta.dirname,
        `../../../mobile/src-tauri/defaults/${name}`,
      ),
      "utf8",
    ),
  );

/** Every declaration the phone's boot seeds that the link reads. */
const SHIPPED: Record<string, number> = {
  ...shippedFile("phone-link.json"),
  ...shippedFile("phone-route.json"),
};

/**
 * The shipped schedule with each wait cut to 100 ms. Long enough that the
 * redialling state stays on screen for seconds across the shipped count, short
 * enough that every redial is spent well inside the test's bound.
 */
const SCHEDULE: Record<string, number> = {
  ...SHIPPED,
  "link.retry_first_ms": 100,
  "link.retry_max_ms": 100,
};

/**
 * The first dial and one per declared redial, plus the one React's StrictMode
 * abandons: the dev server mounts the phone's effects twice, and the first
 * mount's dial is closed before it can count as a failure.
 */
const DIALS = 1 + SHIPPED["link.retry_attempts"] + 1;

const REFUSED = {
  kind: "refused",
  message: 'desktop refused the link: 4000 "rejected"',
  code: 4000,
  reason: "rejected",
};

/** A paused desktop, as `link_open` reports it once it has held the dial. */
const PAUSED = {
  kind: "refused",
  message: 'desktop refused the link: 4006 "desktop_paused"',
  code: 4006,
  reason: "desktop_paused",
};

/** A desktop that unpaired this phone, told once the phone proved its key. */
const REMOVED = {
  kind: "refused",
  message: 'desktop refused the link: 4011 "device_removed"',
  code: 4011,
  reason: "device_removed",
};

/** The pinned computer, as `link_status` reports it. */
const FINGERPRINT = "SHA256:q8V0cM1n4sZr6xYw2kLp9TtUe3HfGjB7aD5oRiNm0Qs";

/** A desktop nobody can reach, as `link_open` reports it. */
const UNREACHABLE = {
  kind: "unreachable",
  message: "websocket failed: Connection refused (os error 61)",
};

test.describe.configure({ mode: "serial", timeout: 180_000 });
test.afterAll(stopPhoneVite);

/**
 * Opens the phone build over the shipped schedule with every dial failing:
 * refused on `every` dial, or unreachable on all but the `last`, which is refused.
 */
async function openPhone(
  page: Page,
  refusedAt: "every" | "last" | "paused" | "removed" | "recovering",
  store: Record<string, unknown> = SCHEDULE,
): Promise<{ dot: Locator; dials: () => Promise<number> }> {
  const origin = await phoneOrigin();
  await installTauriStub(page);
  await answerCommands(page, {
    question_link_take: null,
    "plugin:app|name": "Hylla",
    link_status: {
      host: "100.101.102.103:47823",
      fingerprint: FINGERPRINT,
    },
    phone_lock_state: { locked: false, enabled: false },
  });
  // The phone's own store holds the shipped count on short waits, and every
  // dial fails.
  await page.addInitScript(
    ({ shipped, refused, unreachable, paused, removed, mode, last }) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        };
        __dials: number;
        __hold?: boolean;
      };
      w.__dials = 0;
      const inner = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === "plugin:store|get") {
          const key = (args as { key?: string } | undefined)?.key ?? "";
          return Object.hasOwn(shipped, key)
            ? [shipped[key], true]
            : [null, false];
        }
        if (cmd === "link_status" && mode === "recovering")
          throw { kind: "recovering" };
        if (cmd === "link_pair_validate") return null;
        if (cmd === "link_pair") throw { kind: "refused", code: 4009 };
        if (cmd === "link_open") {
          w.__dials += 1;
          // A dial a spec holds open, as a radio mid-handshake does.
          if (w.__hold === true) return new Promise(() => {});
          if (mode === "paused") throw structuredClone(paused);
          if (mode === "removed") throw structuredClone(removed);
          const no = mode === "every" || w.__dials === last;
          throw structuredClone(no ? refused : unreachable);
        }
        if (cmd === "link_path") return "100.101.102.103:47823 from 10.1.2.3";
        return inner(cmd, args);
      };
    },
    {
      shipped: store,
      refused: REFUSED,
      unreachable: UNREACHABLE,
      paused: PAUSED,
      removed: REMOVED,
      mode: refusedAt,
      last: DIALS,
    },
  );
  await page.goto(`${origin}/mobile.html`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");

  return {
    dot: page.getByRole("status", { name: "Encrypted link" }),
    dials: () =>
      page.evaluate(() => (window as { __dials?: number }).__dials ?? 0),
  };
}

const PHONE_ONLY =
  "the phone build is judged at a phone's width in this one project";

test("pairing recovery offers keyboard retry and a cancellable Forget", async ({
  page,
}, testInfo) => {
  test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
  const { dials } = await openPhone(page, "recovering");
  await expect(page.getByRole("alert")).toContainText(
    "couldn't finish saving the pairing",
  );
  await page.getByRole("button", { name: "Try again" }).press("Enter");
  const forget = page.getByRole("button", {
    name: "Forget link and pair again",
  });
  await forget.press("Enter");
  const ask = page.getByRole("alertdialog");
  await expect(ask.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(forget).toBeFocused();
  expect(await dials()).toBe(0);
});

test("Pair again keeps Back and the saved computer after a decline", async ({
  page,
}, testInfo) => {
  test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
  const { dials } = await openPhone(page, "removed", {
    ...SCHEDULE,
    "link.removed_by": FINGERPRINT,
  });
  await page.getByRole("button", { name: "Pair again" }).click();
  await page
    .getByTestId("pair-more")
    .getByRole("button", { name: "More" })
    .click();
  await page.getByLabel(/paste the pairing link/i).fill("valid scan");
  await page.getByRole("button", { name: "Pair", exact: true }).click();
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: "Forget computer" })
    .click();
  await expect(
    page.getByRole("alert").filter({ hasText: "Declined on the computer." }),
  ).toBeVisible();
  await page.getByRole("button", { name: /^Back/ }).press("Enter");
  await expect(page.getByRole("button", { name: "Pair again" })).toBeVisible();
  expect(await dials()).toBe(0);
});

test("a refused dial is redialled by itself, and named only once the declared redials are spent", async ({
  page,
}, testInfo) => {
  test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
  const { dot, dials } = await openPhone(page, "every");

  // Redialling: the dot says so, and nothing says refused or asks for a tap.
  await expect.poll(dials, { timeout: 30_000 }).toBeGreaterThanOrEqual(3);
  await expect(dot).toContainText(/Connecting|Reconnecting/);
  await expect(page.getByText(/refused/i)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(0);
  await page.screenshot({
    path: testInfo.outputPath("redialling-375x667.png"),
  });

  // Every declared redial refused too: now it is named, with the way back.
  const band = page.locator('[role="alert"]').filter({
    hasText: "The computer refused this device",
  });
  await expect(band).toBeVisible({ timeout: 90_000 });
  expect(await dials()).toBe(DIALS);
  await expect(band.getByRole("button", { name: "Try again" })).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("refused-375x667.png") });

  // Nothing redials on its own after that: 20 of the longest waits pass.
  await page.waitForTimeout(SCHEDULE["link.retry_max_ms"] * 20);
  expect(await dials()).toBe(DIALS);

  // The tap is the person asking.
  await band.getByRole("button", { name: "Try again" }).click();
  await expect.poll(dials).toBe(DIALS + 1);
});

test("a run of drops whose last redial is refused stops as out of reach, never as refused", async ({
  page,
}, testInfo) => {
  test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
  const { dials } = await openPhone(page, "last");

  const band = page.locator('[role="alert"]').filter({
    hasText: "Can't reach the computer",
  });
  await expect(band).toBeVisible({ timeout: 90_000 });
  expect(await dials()).toBe(DIALS);
  await expect(page.getByText(/refused/i)).toHaveCount(0);
  await expect(band.getByRole("button", { name: "Try again" })).toBeVisible();
  await page.screenshot({
    path: testInfo.outputPath("mixed-unreachable-375x667.png"),
  });
});

/**
 * WCAG 1.4.3 contrast of `target`'s words as painted: the most common pixel is
 * its fill, the pixel furthest from it in luminance is its text. Only the
 * words' own box is read, never the control's edge: a border or a ring is no
 * text, and would pass with the words unseen. Read off the screenshot, so an
 * opacity, a blend or a fade is measured, not assumed; axe skips a control
 * marked disabled, so it cannot judge this one.
 */
async function paintedContrast(page: Page, target: Locator): Promise<number> {
  const words = await target.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    const r = range.getBoundingClientRect();
    return { x: r.x, y: r.y, width: r.width, height: r.height };
  });
  if (words.width < 1 || words.height < 1) {
    throw new Error(
      `the words to measure have no box: ${JSON.stringify(words)}`,
    );
  }
  const png = (await page.screenshot({ clip: words })).toString("base64");
  return page.evaluate(async (data) => {
    const img = new Image();
    img.src = `data:image/png;base64,${data}`;
    await img.decode();
    const canvas = document.createElement("canvas");
    canvas.width = img.width;
    canvas.height = img.height;
    const ctx = canvas.getContext("2d");
    if (ctx === null) throw new Error("no 2d canvas to read the screenshot");
    ctx.drawImage(img, 0, 0);
    const px = ctx.getImageData(0, 0, img.width, img.height).data;
    const lum = (r: number, g: number, b: number) => {
      const lin = (c: number) => {
        const s = c / 255;
        return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
      };
      return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
    };
    const counts = new Map<number, number>();
    for (let i = 0; i < px.length; i += 4) {
      const key = (px[i] << 16) | (px[i + 1] << 8) | px[i + 2];
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    const fill = [...counts.entries()].sort((a, b) => b[1] - a[1])[0][0];
    const bg = lum((fill >> 16) & 255, (fill >> 8) & 255, fill & 255);
    let best = 1;
    for (const key of counts.keys()) {
      const l = lum((key >> 16) & 255, (key >> 8) & 255, key & 255);
      const ratio = (Math.max(l, bg) + 0.05) / (Math.min(l, bg) + 0.05);
      if (ratio > best) best = ratio;
    }
    return best;
  }, png);
}

for (const scheme of ["light", "dark"] as const) {
  // The try a tap started runs behind a button that says so. It cannot be
  // pressed again, yet it is the one line saying what the phone is doing, so
  // its words are held to AA like any other.
  test(`"Trying again…" keeps AA contrast while its try runs, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await page.emulateMedia({ colorScheme: scheme });
    const { dials } = await openPhone(page, "last");
    const band = page.locator('[role="alert"]').filter({
      hasText: "Can't reach the computer",
    });
    await expect(band).toBeVisible({ timeout: 90_000 });
    const before = await dials();

    await page.evaluate(() => {
      (window as { __hold?: boolean }).__hold = true;
    });
    await band.getByRole("button", { name: "Try again" }).click();
    const trying = band.getByRole("button", { name: "Trying again…" });
    await expect(trying).toBeVisible();
    await expect(trying).toHaveAttribute("aria-disabled", "true");
    expect(await dials()).toBe(before + 1);
    // Past any fade a theme might run, so the settled paint is what is read.
    await page.waitForTimeout(500);

    const ratio = await paintedContrast(page, trying);
    console.info(
      `MEASURED "Trying again…" painted contrast, ${scheme}: ${ratio.toFixed(2)}:1`,
    );
    await page.screenshot({
      path: testInfo.outputPath(`trying-again-${scheme}-375x667.png`),
    });
    expect(ratio).toBeGreaterThanOrEqual(4.5);
  });

  test(`a computer that unpaired this phone is said plainly, with Pair again and no redial, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await page.emulateMedia({ colorScheme: scheme });
    const { dials } = await openPhone(page, "removed");

    const band = page.locator('[role="alert"]').filter({
      hasText: "This computer removed this device",
    });
    await expect(band).toBeVisible({ timeout: 30_000 });
    await expect(
      band.getByRole("button", { name: "Pair again" }),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(
      0,
    );
    await expect(page.getByText(/refused/i)).toHaveCount(0);
    // One dial, plus the one React's StrictMode abandons on the dev server.
    const told = await dials();
    // The answer cannot change by asking again: 20 of the longest waits pass.
    await page.waitForTimeout(SCHEDULE["link.retry_max_ms"] * 20);
    expect({ told: told <= 2, after: await dials() }).toEqual({
      told: true,
      after: told,
    });
    await page.screenshot({
      path: testInfo.outputPath(`removed-${scheme}-375x667.png`),
    });
  });

  // Told on an earlier launch: the phone opens on what it was told, at once,
  // and dials nothing, as a computer with no paired device may listen nowhere.
  test(`a phone a computer removed says so at once after a relaunch, and dials nothing, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await page.emulateMedia({ colorScheme: scheme });
    const { dials } = await openPhone(page, "removed", {
      ...SCHEDULE,
      "link.removed_by": FINGERPRINT,
    });

    const band = page.locator('[role="alert"]').filter({
      hasText: "This computer removed this device",
    });
    await expect(band).toBeVisible({ timeout: 5_000 });
    await expect(
      band.getByRole("button", { name: "Pair again" }),
    ).toBeVisible();
    await expect(page.getByText(/connecting/i)).toHaveCount(0);
    await page.waitForTimeout(SCHEDULE["link.retry_max_ms"] * 20);
    expect(await dials()).toBe(0);
    await page.screenshot({
      path: testInfo.outputPath(`removed-relaunch-${scheme}-375x667.png`),
    });

    // Pair again opens the pair screen with a named way back, and nothing
    // drawn before the app does is left in a mode the device has left.
    await band.getByRole("button", { name: "Pair again" }).click();
    await expect(
      page.getByRole("heading", { name: "Pair with your computer" }),
    ).toBeVisible();
    const back = page.getByTestId("pair-back");
    await expect(back).toBeVisible();
    await expect(back).toHaveAccessibleName(/^Back/);
    const other = scheme === "dark" ? "light" : "dark";
    await page.emulateMedia({ colorScheme: other });
    await expect(page.locator("html")).toHaveClass(
      new RegExp(`\\b${other}\\b`),
    );
    await page.screenshot({
      path: testInfo.outputPath(`pair-again-${other}-375x667.png`),
    });
    await back.click();
    await expect(band).toBeVisible();
    expect(await dials()).toBe(0);
  });

  // The band says why, once; each surface says only its effect, and offers
  // nothing that could only fail. The phone's page shows these only over a
  // board saved from a paired computer, so each is mounted as it is drawn.
  test(`a removed device's graph says only that it is off, with no ingest form, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/kanban.html", { waitUntil: "load" });
    await page.addScriptTag({
      type: "module",
      content: `import { mountGraphOff } from "/tests/e2e/mount/removedSurfaces.tsx"; mountGraphOff();`,
    });
    const host = page.getByTestId("graph-host");
    await expect(host.getByTestId("graph-off")).toHaveText("Graph is off.");
    await expect(host.getByText(/unavailable|blocked|reach/i)).toHaveCount(0);
    await expect(host.getByTestId("ingest-repo-input")).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(`removed-graph-${scheme}-375x667.png`),
    });
  });

  test(`a removed device names each terminal row as its last screen, never New, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
    await answerCommands(page, {
      remote_sessions: {
        __reject: {
          name: "RemoteError",
          kind: "protocol",
          message: "device removed",
        },
      },
    });
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/kanban.html", { waitUntil: "load" });
    await page.addScriptTag({
      type: "module",
      content: `import { mountTerminalsOff } from "/tests/e2e/mount/removedSurfaces.tsx"; mountTerminalsOff();`,
    });
    const host = page.getByTestId("terminals-host");
    await expect(host.getByTestId("terminals-off")).toHaveText(
      "Terminals are off.",
    );
    // The tab whose shell never started is no row: no terminal stands behind
    // it, so it has no last screen to name.
    await expect(
      host.getByTestId("terminal-rows").locator("li button > span:first-child"),
    ).toHaveText(["Last screen of Terminal 2"]);
    await expect(host.getByRole("button", { name: /new/i })).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(`removed-terminals-${scheme}-375x667.png`),
    });
  });

  // A thread this device never saved stays unsaved once no read can come:
  // a loading line would wait for ever.
  test(`a removed device says a card's thread was not saved, never loading for ever, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto("/kanban.html", { waitUntil: "load" });
    await page.addScriptTag({
      type: "module",
      content: `import { mountCardThread } from "/tests/e2e/mount/cardThread.tsx"; mountCardThread();`,
    });
    const host = page.getByTestId("card-host");
    await expect(host.getByTestId("kanban-thread-unsaved")).toHaveText(
      "This card's thread wasn't saved on this device.",
    );
    await expect(host.getByText(/Loading this card's thread/)).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(`removed-thread-${scheme}-375x667.png`),
    });
  });

  test(`a computer that paused the link is waited on with nothing to tap, ${scheme}`, async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== "mobile-375x667", PHONE_ONLY);
    await page.emulateMedia({ colorScheme: scheme });
    const { dot, dials } = await openPhone(page, "paused");

    await expect(dot).toContainText("Paused on computer");
    // A dial keeps waiting on the computer, paced by the declared first wait.
    await expect.poll(dials, { timeout: 30_000 }).toBeGreaterThanOrEqual(3);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(
      0,
    );
    await expect(
      page.getByText(
        "Your computer paused this link. It comes back by itself when you resume it there.",
      ),
    ).toBeVisible();
    await page.screenshot({
      path: testInfo.outputPath(`paused-on-computer-${scheme}-375x667.png`),
    });
  });
}
