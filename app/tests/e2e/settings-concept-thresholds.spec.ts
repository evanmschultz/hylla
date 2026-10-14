import { expect, type Page, test } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { noticesUndeclared } from "./tauri-shell-bridge";

/**
 * Settings > Models > "Concept link thresholds" against the LIVE devserver:
 * the panel shows the `concepts.analogy_policy` row settings.db holds, and a
 * model added or changed there is the row the corpus linker reads.
 *
 * The settings window is a Tauri webview, so the IPC mock bridges the two
 * commands this panel calls to the devserver's routes, failing with the
 * backend's own words the way each command fails.
 *
 * ISOLATION: settings.db is shared across parallel specs and this row is one
 * document, so only one project writes, under a model id unique to the run,
 * and takes that model out again when it ends.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const ORIGIN = `http://${BACKEND}`;

type Policy = {
  thresholds: Record<string, { embed: number; judge: number }>;
  budget: number;
};

async function installTauriMock(page: Page): Promise<void> {
  const notices = noticesUndeclared();
  await page.addInitScript(
    ({ origin, notices }) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__?: Record<string, unknown>;
        __TAURI_EVENT_PLUGIN_INTERNALS__?: Record<string, unknown>;
      };
      w.__TAURI_INTERNALS__ = w.__TAURI_INTERNALS__ ?? {};
      w.__TAURI_EVENT_PLUGIN_INTERNALS__ =
        w.__TAURI_EVENT_PLUGIN_INTERNALS__ ?? {};
      w.__TAURI_INTERNALS__.metadata = {
        currentWindow: { label: "settings" },
        currentWebview: { windowLabel: "settings", label: "settings" },
      };
      const callbacks = new Map<number, (data: unknown) => unknown>();
      // A Tauri command's Err crosses as the error's own string, so the
      // devserver's refusal is unwrapped to the same words before it reaches
      // the panel's alert.
      const checked = async (url: string, init?: RequestInit) => {
        const res = await fetch(url, init);
        if (!res.ok) {
          const text = await res.text();
          let words = text;
          try {
            const body = JSON.parse(text) as { error?: unknown };
            if (typeof body.error === "string") words = body.error;
          } catch {
            // Not JSON: the raw text is the refusal.
          }
          throw words;
        }
        return res.json();
      };
      w.__TAURI_INTERNALS__.invoke = async (
        cmd: string,
        payload?: Record<string, unknown>,
      ) => {
        switch (cmd) {
          case "hylla_concept_analogy_policy_get":
            return checked(`${origin}/concept_analogy_policy`);
          case "hylla_concept_analogy_policy_set":
            return checked(`${origin}/concept_analogy_policy_set`, {
              method: "POST",
              headers: { "content-type": "application/json" },
              body: JSON.stringify(payload?.policy),
            });
          // The Models page's other panels read these on mount.
          case "hylla_model_settings_list":
            return checked(`${origin}/model_settings`);
          case "hylla_provider_settings_list":
            return checked(`${origin}/provider_settings`);
          case "hylla_app_store_entries":
          case "pty_list_shells":
          case "wsl_list_distros":
          case "hylla_bell_list":
            return [];
          case "hylla_notices_get":
            return notices;
          default:
            return null;
        }
      };
      w.__TAURI_INTERNALS__.transformCallback = (
        cb?: (data: unknown) => unknown,
        once = false,
      ) => {
        const id = Math.floor(Math.random() * 2 ** 31);
        callbacks.set(id, (data: unknown) => {
          if (once) callbacks.delete(id);
          return cb?.(data);
        });
        return id;
      };
      w.__TAURI_INTERNALS__.unregisterCallback = (id: number) =>
        callbacks.delete(id);
      w.__TAURI_INTERNALS__.runCallback = (id: number, data: unknown) =>
        callbacks.get(id)?.(data);
      w.__TAURI_INTERNALS__.callbacks = callbacks;
      w.__TAURI_EVENT_PLUGIN_INTERNALS__.unregisterListener = () => {};
    },
    { origin: ORIGIN, notices },
  );
}

/** The row straight from the backend, outside the UI client. */
async function stored(page: Page): Promise<Policy | null> {
  const res = await page.request.get(`${ORIGIN}/concept_analogy_policy`);
  expect(res.ok(), await res.text()).toBe(true);
  return (await res.json()) as Policy | null;
}

/** Opens the Models tab and waits for the panel's first load to settle. */
async function openPanel(page: Page) {
  await installTauriMock(page);
  await page.goto("/settings.html?tab=models");
  const panel = page.getByTestId("concept-thresholds-panel");
  await expect(panel).toBeVisible({ timeout: 30_000 });
  await expect(panel.getByTestId("thresholds-list")).not.toContainText(
    "Loading",
    { timeout: 10_000 },
  );
  return panel;
}

/** The one project that changes the shared row; the others only read it. */
const WRITER = "desktop-1280x800";

test.describe("Settings > Concept link thresholds (live devserver, 3 viewports)", () => {
  for (const scheme of ["light", "dark"] as const) {
    test(`reads the declared row, readable and named, in ${scheme}`, async ({
      page,
    }, testInfo) => {
      await page.emulateMedia({ colorScheme: scheme });
      const errors = collectBrowserErrors(page);
      const panel = await openPanel(page);
      await expect(
        panel.getByRole("heading", { name: "Concept link thresholds" }),
      ).toBeVisible();
      await expect(panel.locator('[role="alert"]')).toHaveCount(0);
      await expect(
        panel.getByRole("button", { name: "Add model" }),
      ).toBeEnabled();
      await panel.scrollIntoViewIfNeeded();
      await panel.screenshot({
        path: testInfo.outputPath(
          `concept-thresholds-${scheme}-${testInfo.project.name}.png`,
        ),
        animations: "disabled",
      });
      const axe = await new AxeBuilder({ page })
        .include('[data-testid="concept-thresholds-panel"]')
        .analyze();
      expect(axe.violations, JSON.stringify(axe.violations, null, 1)).toEqual(
        [],
      );
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  test("adds, edits, refuses and deletes by keyboard, focus never lost, and the linker's row changes", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== WRITER,
      "settings.db is shared; one project writes",
    );
    const errors = collectBrowserErrors(page, { withSource: true });
    const run = `${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
    const model = `e2e/thresholds-${run}`;
    const second = `e2e/thresholds-second-${run}`;
    const before = await stored(page);
    const focusedOnBody = () =>
      page.evaluate(() => document.activeElement === document.body);
    const shoot = async (name: string) => {
      for (const scheme of ["light", "dark"] as const) {
        await page.emulateMedia({ colorScheme: scheme });
        await panel.screenshot({
          path: testInfo.outputPath(`concept-thresholds-${name}-${scheme}.png`),
          animations: "disabled",
        });
      }
      await page.emulateMedia({ colorScheme: "light" });
    };
    const axe = async (what: string) => {
      const scan = await new AxeBuilder({ page })
        .include('[data-testid="concept-thresholds-panel"]')
        .analyze();
      expect(
        scan.violations,
        `${what}: ${JSON.stringify(scan.violations)}`,
      ).toEqual([]);
    };
    const panel = await openPanel(page);
    const form = panel.getByTestId("thresholds-form");
    const status = panel.getByTestId("thresholds-status");
    try {
      // Keyboard only: opening the form puts focus in it.
      await panel.getByRole("button", { name: "Add model" }).focus();
      await page.keyboard.press("Enter");
      await expect(form.getByLabel("Model id", { exact: true })).toBeFocused();
      await page.keyboard.type(model);
      await page.keyboard.press("Tab");
      await expect(
        form.getByLabel("Embedding match", { exact: true }),
      ).toBeFocused();
      await page.keyboard.type("0.35");
      await page.keyboard.press("Tab");
      await expect(
        form.getByLabel("Judge confidence", { exact: true }),
      ).toBeFocused();
      await page.keyboard.type("0.8");
      if (before === null) {
        await page.keyboard.press("Tab");
        await expect(
          form.getByLabel("Pair budget", { exact: true }),
        ).toBeFocused();
        await page.keyboard.type("10");
      }
      await page.keyboard.press("Enter");
      await expect(form).toHaveCount(0);
      // Saved: focus is on the row it saved, and the status says so.
      const row = panel.getByTestId(`thresholds-row-${model}`);
      await expect(row).toBeFocused();
      await expect(status).toHaveText(`Saved thresholds for “${model}”.`);
      await expect
        .poll(async () => (await stored(page))?.thresholds[model])
        .toEqual({ embed: 0.35, judge: 0.8 });
      await expect(row).toContainText(
        "Embedding match 0.35 · Judge confidence 0.8",
      );
      await shoot("saved");

      // Each refusal is in plain words, beside its own field, the field
      // marked and focused; nothing is sent.
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      await expect(form.getByLabel("Model id", { exact: true })).toBeFocused();
      const embed = form.getByLabel("Embedding match", { exact: true });
      const judge = form.getByLabel("Judge confidence", { exact: true });
      await embed.fill("0x1");
      await judge.fill("1.5");
      await judge.press("Enter");
      for (const [field, input, words] of [
        ["embed", embed, "Embedding match must be from 0 to 1."],
        ["judge", judge, "Judge confidence must be from 0 to 1."],
      ] as const) {
        const refusal = form.getByTestId(`thresholds-error-${field}`);
        await expect(refusal).toHaveText(words);
        await expect(refusal).toHaveAttribute("data-tone", "error");
        await expect(input).toHaveAttribute("aria-invalid", "true");
        const describedBy =
          (await input.getAttribute("aria-describedby")) ?? "";
        expect(describedBy.split(" ")).toContain(
          await refusal.getAttribute("id"),
        );
      }
      await expect(embed).toBeFocused();
      await shoot("refused-fields");
      await axe("field refusals");
      expect((await stored(page))?.thresholds[model]).toEqual({
        embed: 0.35,
        judge: 0.8,
      });

      await embed.fill("0.35");
      await judge.fill("0.9");
      await judge.press("Enter");
      await expect(form).toHaveCount(0);
      await expect(row).toBeFocused();
      await expect
        .poll(async () => (await stored(page))?.thresholds[model])
        .toEqual({ embed: 0.35, judge: 0.9 });

      // The budget: a refusal beside its field, then a save that keeps focus.
      const budget = panel.getByLabel("Pair budget", { exact: true });
      const kept = (await stored(page))?.budget ?? 10;
      await budget.fill("0");
      await budget.press("Enter");
      await expect(panel.getByTestId("thresholds-budget-error")).toHaveText(
        "Pair budget must be a whole number from 1 to 4,294,967,295.",
      );
      await expect(budget).toBeFocused();
      await expect(budget).toHaveAttribute("aria-invalid", "true");
      await shoot("refused-budget");
      await budget.fill(String(kept));
      await panel.getByRole("button", { name: "Save budget" }).click();
      await expect(status).toHaveText(`Pair budget saved: ${kept}.`);
      await expect(
        panel.getByRole("button", { name: "Save budget" }),
      ).toBeFocused();
      await expect(panel.getByTestId("thresholds-budget-error")).toHaveCount(0);

      // A second model, deleted from its row: focus goes to the status.
      await panel.getByRole("button", { name: "Add model" }).click();
      await form.getByLabel("Model id", { exact: true }).fill(second);
      await embed.fill("0.5");
      await judge.fill("0.5");
      await judge.press("Enter");
      await expect(panel.getByTestId(`thresholds-row-${second}`)).toBeFocused();
      await panel.getByRole("button", { name: `Delete ${second}` }).click();
      await expect(panel.getByTestId(`thresholds-row-${second}`)).toHaveCount(
        0,
      );
      await expect(status).toHaveText(`Removed “${second}”.`);
      await expect(status).toBeFocused();
      expect(await focusedOnBody()).toBe(false);
      expect((await stored(page))?.thresholds[second]).toBeUndefined();

      // Deleted elsewhere while its edit is open: Save refuses beside the
      // button, and the model is not brought back.
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      const elsewhere = await stored(page);
      if (!elsewhere) throw new Error("the row vanished");
      delete elsewhere.thresholds[model];
      const res = await page.request.post(
        `${ORIGIN}/concept_analogy_policy_set`,
        { data: elsewhere },
      );
      expect(res.ok(), await res.text()).toBe(true);
      await judge.fill("0.95");
      await panel.getByRole("button", { name: "Save thresholds" }).click();
      const deleted = form.getByTestId("thresholds-error");
      await expect(deleted).toHaveText(
        `“${model}” was deleted, so this edit was not saved.`,
      );
      await expect(
        panel.getByRole("button", { name: "Save thresholds" }),
      ).toBeFocused();
      await expect(row).toHaveCount(0);
      expect((await stored(page))?.thresholds[model]).toBeUndefined();
      await shoot("deleted-meanwhile");
      await axe("deleted meanwhile");

      // Cancel hands focus back to what opened the form.
      await panel.getByRole("button", { name: "Cancel" }).click();
      await expect(form).toHaveCount(0);
      expect(await focusedOnBody()).toBe(false);

      // No refused request reached the backend, so no error was logged.
      expect(errors, errors.join("\n")).toHaveLength(0);
    } finally {
      const now = await stored(page);
      if (now && (model in now.thresholds || second in now.thresholds)) {
        delete now.thresholds[model];
        delete now.thresholds[second];
        const res = await page.request.post(
          `${ORIGIN}/concept_analogy_policy_set`,
          { data: now },
        );
        expect(res.ok(), await res.text()).toBe(true);
      }
    }
  });
});
