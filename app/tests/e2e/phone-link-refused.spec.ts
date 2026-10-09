import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { answerCommands } from "./a11y-ipc";
import { phoneOrigin, stopPhoneVite } from "./phone-vite";
import { installTauriStub } from "./tauri-stub";

/**
 * A DESKTOP'S NO IS REDIALLED BEFORE IT IS BELIEVED, on the phone build at a
 * phone's width. The desktop closes every failed admission with the same 4000
 * — a busy handshake gate, a handshake slower than its bound, a revoked phone —
 * so the phone redials it on the declared schedule like a drop, and says it was
 * refused only once every declared redial was refused too.
 *
 * The phone's native link answers from a fixture shaped like
 * `mobile/src-tauri`'s refusal; the schedule is the one the phone ships
 * (`mobile/src-tauri/defaults/phone-link.json`). A link that comes back live
 * needs the native link and is proven in `PhoneDesktop.test.tsx`; this proves
 * the page in a real engine keeps dialling and what it shows meanwhile.
 */

const SHIPPED = JSON.parse(
  readFileSync(
    path.resolve(
      import.meta.dirname,
      "../../../mobile/src-tauri/defaults/phone-link.json",
    ),
    "utf8",
  ),
) as Record<string, number>;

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

test.describe.configure({ mode: "serial", timeout: 180_000 });
test.afterAll(stopPhoneVite);

test("a refused dial is redialled by itself, and named only once the declared redials are spent", async ({
  page,
}, testInfo) => {
  test.skip(
    testInfo.project.name !== "mobile-375x667",
    "the phone build is judged at a phone's width in this one project",
  );
  const origin = await phoneOrigin();
  await installTauriStub(page);
  await answerCommands(page, {
    question_link_take: null,
    "plugin:app|name": "Hylla",
    link_status: {
      host: "100.101.102.103:47823",
      fingerprint: "SHA256:q8V0cM1n4sZr6xYw2kLp9TtUe3HfGjB7aD5oRiNm0Qs",
    },
    phone_lock_state: { locked: false, enabled: false },
  });
  // The phone's own store holds the shipped schedule, and every dial is refused.
  await page.addInitScript(
    ({ shipped, refused }) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        };
        __dials: number;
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
        if (cmd === "link_open") {
          w.__dials += 1;
          throw structuredClone(refused);
        }
        return inner(cmd, args);
      };
    },
    { shipped: SHIPPED, refused: REFUSED },
  );
  await page.goto(`${origin}/mobile.html`, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");

  const dot = page.getByRole("status", { name: "Encrypted link" });
  const dials = () =>
    page.evaluate(() => (window as { __dials?: number }).__dials ?? 0);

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
    hasText: "The desktop refused this device",
  });
  await expect(band).toBeVisible({ timeout: 90_000 });
  expect(await dials()).toBe(DIALS);
  await expect(band.getByRole("button", { name: "Try again" })).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath("refused-375x667.png") });

  // Nothing redials on its own after that.
  await page.waitForTimeout(SHIPPED["link.retry_max_ms"] * 2);
  expect(await dials()).toBe(DIALS);

  // The tap is the person asking.
  await band.getByRole("button", { name: "Try again" }).click();
  await expect.poll(dials).toBe(DIALS + 1);
});
