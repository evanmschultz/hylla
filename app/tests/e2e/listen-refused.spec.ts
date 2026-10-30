import { assertClean, scan } from "./a11y-scan";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";

/**
 * A desktop that refuses the terminal's subscriptions is said where the person
 * sees it: one notice per refused event, in plain words about what they lose,
 * held until they close it. The page-side IPC refuses only those listens, the
 * way a capability that leaves an event out refuses it; everything else is
 * the live devserver's.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const REFUSED = [
  "hylla:agent-signal",
  "hylla:pty-lost",
  "hylla:terminal-owner",
];

/** What the person reads for each refusal the first screen makes. */
const NOTICES = [
  "Hylla cannot follow agent runs in terminals.",
  "Hylla cannot hear when a shell is lost.",
  "Hylla cannot hear who holds a terminal.",
];

/** The console line each refusal also writes, for whoever reads the log. */
const CONSOLE = [
  /^\[hylla\] agent runs in terminals will not be heard: event\.listen not allowed on this window$/,
  /^\[hylla\] a lost shell will not be heard: event\.listen not allowed on this window$/,
  /^\[hylla\] a change of who holds this terminal will not be heard: event\.listen not allowed on this window$/,
];

/** Where a run leaves its screenshot, for a person to read. */
const SHOT = process.env.HYLLA_E2E_SHOT_DIR;

test.skip(
  ({ browserName, viewport }) =>
    browserName !== "webkit" ||
    (viewport?.width !== 1280 && viewport?.width !== 375),
  "WebKit, at desktop and phone width",
);

test("a refused listen is shown as a notice the person can read and close", async ({
  page,
  browserErrors,
}, info) => {
  test.setTimeout(120_000);
  for (const line of CONSOLE) browserErrors.expect(line);
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
  });
  await page.addInitScript((refused: string[]) => {
    const tauri = (
      window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: Record<string, unknown>) => unknown;
        };
      }
    ).__TAURI_INTERNALS__;
    const invoke = tauri.invoke;
    tauri.invoke = (cmd, args) => {
      if (
        cmd === "plugin:event|listen" &&
        refused.includes(String(args?.event))
      )
        return Promise.reject("event.listen not allowed on this window");
      return invoke(cmd, args);
    };
  }, REFUSED);
  await page.goto(FIRST_SCREEN);

  const toaster = page.locator("[data-sonner-toaster]");
  for (const title of NOTICES)
    await expect(toaster.getByText(title)).toBeVisible({ timeout: 60_000 });
  // One notice per event, however many terminals asked.
  for (const title of NOTICES)
    await expect(toaster.getByText(title)).toHaveCount(1);
  if (SHOT)
    await page.screenshot({
      path: `${SHOT}/listen-refused-${info.project.name}.png`,
    });
  assertClean(await scan(page, "[data-sonner-toaster]"), "the refusal notices");
  for (const line of CONSOLE)
    expect(browserErrors.seen.filter((e) => line.test(e))).toHaveLength(1);

  // Held until closed, and closed by the person.
  const first = toaster
    .locator("[data-sonner-toast]")
    .filter({ hasText: NOTICES[0] });
  await first.getByRole("button", { name: /close/i }).click();
  await expect(toaster.getByText(NOTICES[0])).toHaveCount(0);
  await expect(toaster.getByText(NOTICES[1])).toBeVisible();
});
