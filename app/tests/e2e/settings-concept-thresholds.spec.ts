import type { Page } from "@playwright/test";
import { AxeBuilder } from "./a11y-scan";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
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

async function installTauriMock(
  page: Page,
  { failRead = false }: { failRead?: boolean } = {},
): Promise<void> {
  const notices = noticesUndeclared();
  await page.addInitScript(
    ({ origin, notices, failRead }) => {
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
      // A Tauri command's Err crosses as the error's own string, or, for a
      // command that answers a body (the thresholds set), as that body; the
      // devserver's refusal is unwrapped the same way before it reaches the
      // panel.
      const checked = async (
        url: string,
        init?: RequestInit,
        asBody = false,
      ) => {
        const res = await fetch(url, init);
        if (!res.ok) {
          const text = await res.text();
          let words: unknown = text;
          try {
            const body = JSON.parse(text) as { error?: unknown };
            if (typeof body.error === "string") {
              words = asBody ? body : body.error;
            }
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
            if (failRead) {
              throw "settings.db: database is locked (code 5): SQLITE_BUSY";
            }
            return checked(`${origin}/concept_analogy_policy`);
          case "hylla_concept_analogy_policy_set":
            return checked(
              `${origin}/concept_analogy_policy_set`,
              {
                method: "POST",
                headers: { "content-type": "application/json" },
                body: JSON.stringify({
                  policy: payload?.policy,
                  expected: payload?.expected,
                }),
              },
              true,
            );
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
    { origin: ORIGIN, notices, failRead },
  );
}

/** The row straight from the backend, outside the UI client. */
async function stored(page: Page): Promise<Policy | null> {
  const res = await page.request.get(`${ORIGIN}/concept_analogy_policy`);
  expect(res.ok(), await res.text()).toBe(true);
  return (await res.json()) as Policy | null;
}

/** A write made elsewhere: `next` in place of the row as read just now. */
async function writeElsewhere(
  page: Page,
  change: (read: Policy) => Policy | null,
): Promise<void> {
  const read = await stored(page);
  if (!read) throw new Error("the row vanished");
  const next = change(structuredClone(read));
  if (next === null) return;
  const res = await page.request.post(`${ORIGIN}/concept_analogy_policy_set`, {
    data: { policy: next, expected: read },
  });
  expect(res.ok(), await res.text()).toBe(true);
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

  // A read that fails says so in a plain sentence; Hylla's own words are one
  // click away, never the body of the alert.
  test("a failed read is a plain sentence, Hylla's words folded away", async ({
    page,
  }, testInfo) => {
    await installTauriMock(page, { failRead: true });
    await page.goto("/settings.html?tab=models");
    const panel = page.getByTestId("concept-thresholds-panel");
    const alert = panel.getByTestId("thresholds-load-error");
    await expect(alert).toBeVisible({ timeout: 30_000 });
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("Could not load the thresholds");
    await expect(alert).toContainText("Hylla could not read them.");
    const words = alert.getByText("SQLITE_BUSY", { exact: false });
    await expect(words).toBeHidden();
    await alert.getByText("What Hylla said").click();
    await expect(words).toBeVisible();
    await panel.screenshot({
      path: testInfo.outputPath(
        `concept-thresholds-load-error-${testInfo.project.name}.png`,
      ),
      animations: "disabled",
    });
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="concept-thresholds-panel"]')
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 1)).toEqual([]);
  });

  test("adds, edits, refuses and deletes by keyboard, focus never lost, and the linker's row changes", async ({
    page,
    browserErrors,
  }, testInfo) => {
    browserErrors.expect(
      /^Failed to load resource: the server responded with a status of 409 \(Conflict\)$/,
    );
    test.skip(
      testInfo.project.name !== WRITER,
      "settings.db is shared; one project writes",
    );
    const errors = collectBrowserErrors(page, { withSource: true });
    const run = `${Date.now()}-${Math.floor(Math.random() * 1e6)}`;
    const model = `e2e/thresholds-${run}`;
    const second = `e2e/thresholds-second-${run}`;
    const third = `e2e/thresholds-third-${run}`;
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
      // The refusal sits above the hint, as every field's refusal does.
      const budgetError = panel.getByTestId("thresholds-budget-error");
      const budgetHint = panel.locator("#concept-thresholds-budget-hint");
      expect(
        await budgetError.evaluate(
          (error, hint) =>
            hint !== null &&
            (error.compareDocumentPosition(hint) &
              Node.DOCUMENT_POSITION_FOLLOWING) !==
              0,
          await budgetHint.elementHandle(),
        ),
      ).toBe(true);
      await shoot("refused-budget");
      // The largest budget, digits grouped, then the one kept before.
      await budget.fill("4294967295");
      await panel.getByRole("button", { name: "Save budget" }).click();
      await expect(status).toHaveText("Pair budget saved: 4,294,967,295.");
      await budget.fill(String(kept));
      await panel.getByRole("button", { name: "Save budget" }).click();
      await expect(status).toHaveText(
        `Pair budget saved: ${kept.toLocaleString("en-US")}.`,
      );
      await expect(
        panel.getByRole("button", { name: "Save budget" }),
      ).toBeFocused();
      await expect(budgetError).toHaveCount(0);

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

      // Edit while the new-model form holds typed text: the text is kept,
      // the panel says why, and focus goes back to the form.
      await panel.getByRole("button", { name: "Add model" }).click();
      const modelField = form.getByLabel("Model id", { exact: true });
      await modelField.fill(third);
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      await expect(status).toHaveText(
        "Save or cancel the open form first. Its text is kept.",
      );
      await expect(modelField).toHaveValue(third);
      await expect(modelField).toBeFocused();
      await expect(form.getByRole("heading")).toHaveText(
        "New model thresholds",
      );
      // A tab inside the id is refused in plain words; nothing is sent.
      await modelField.fill(`${third}\tx`);
      await embed.fill("0.5");
      await judge.fill("0.5");
      await judge.press("Enter");
      await expect(form.getByTestId("thresholds-error-model")).toHaveText(
        "Model id must not hold a tab or other control character.",
      );
      await expect(modelField).toBeFocused();
      // Focus on a refused field still shows, unlike its resting look. Each
      // read finishes the field's transitions first, so it sees where the
      // look settles, not a frame on the way.
      const ring = () =>
        modelField.evaluate((el) => {
          for (const a of el.getAnimations()) a.finish();
          return getComputedStyle(el).boxShadow;
        });
      await page.keyboard.press("Tab");
      const resting = await ring();
      await page.keyboard.press("Shift+Tab");
      await expect(modelField).toBeFocused();
      expect(await ring()).not.toBe(resting);
      await shoot("refused-field-focused");
      await modelField.fill(third);
      await judge.press("Enter");
      await expect(panel.getByTestId(`thresholds-row-${third}`)).toBeFocused();

      // Two rows deleted in the same tick, both built on the row on screen:
      // one lands, the other is refused beside its row, offering a reload,
      // and nothing it did not show is overwritten.
      await page.evaluate(
        ([a, b]) => {
          const button = (name: string) =>
            [...document.querySelectorAll("button")].find(
              (x) => x.getAttribute("aria-label") === `Delete ${name}`,
            );
          button(a)?.click();
          button(b)?.click();
        },
        [model, third],
      );
      const staleRow = panel.locator(
        '[role="alert"][data-testid^="thresholds-row-error-"]',
      );
      await expect(staleRow).toHaveCount(1);
      await expect(staleRow).toContainText(
        "Not deleted: these thresholds changed elsewhere. Reload, then delete again.",
      );
      await expect(staleRow).not.toContainText("Not saved");
      // A delete carries nothing typed, so it promises nothing kept.
      await expect(staleRow).not.toContainText("What you typed is kept");
      // Hylla's own words, folded under the refusal, never ask for a save
      // either: what was refused was a delete.
      await staleRow.getByText("What Hylla said").click();
      const said = staleRow.locator("details p");
      await expect(said).toBeVisible();
      await expect(said).toContainText("nothing was written");
      await expect(said).not.toContainText(/sav/i);
      const after = await stored(page);
      const gone = [model, third].filter(
        (m) => !(m in (after?.thresholds ?? {})),
      );
      expect(gone, JSON.stringify(after)).toHaveLength(1);
      await shoot("burst-delete");
      await axe("burst delete");
      await staleRow.getByRole("button", { name: "Reload" }).click();
      await expect(staleRow).toHaveCount(0);
      // No form open and the budget untouched: nothing typed to keep.
      await expect(status).toHaveText("Reloaded.");
      await expect(panel.getByTestId(`thresholds-row-${gone[0]}`)).toHaveCount(
        0,
      );
      const left = gone[0] === model ? third : model;
      await expect(panel.getByTestId(`thresholds-row-${left}`)).toHaveCount(1);
      if (left !== model) {
        // Put the first model back, so the rest of the run edits it.
        await writeElsewhere(page, (read) => ({
          ...read,
          thresholds: {
            ...read.thresholds,
            [model]: { embed: 0.35, judge: 0.9 },
          },
        }));
      }

      // DATA SAFETY. Another writer changes a field this edit did not type:
      // Save is refused, Reload gives that field the stored value and keeps
      // the typed one, and the next Save stores both changes.
      const fresh = async () => {
        await page.reload();
        await expect(panel.getByTestId("thresholds-list")).not.toContainText(
          "Loading",
          { timeout: 10_000 },
        );
      };
      const setModel = (t: { embed?: number; judge?: number }) =>
        writeElsewhere(page, (read) => ({
          ...read,
          thresholds: {
            ...read.thresholds,
            [model]: { ...read.thresholds[model], ...t },
          },
        }));
      const saveRefusal = form.getByTestId("thresholds-error");
      const saveButton = panel.getByRole("button", { name: "Save thresholds" });
      const embedNote = form.getByTestId("thresholds-stored-embed");
      const judgeNote = form.getByTestId("thresholds-stored-judge");
      await fresh();
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      await embed.fill("0.3");
      await setModel({ judge: 0.55 });
      await saveButton.click();
      await expect(saveRefusal).toContainText(
        "Not saved: these thresholds changed elsewhere. Reload, then save again. What you typed is kept.",
      );
      await saveRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(status).toHaveText("Reloaded. What you typed is kept.");
      await expect(embed).toHaveValue("0.3");
      await expect(judge).toHaveValue("0.55");
      // Neither stored value moved under a typed field: nothing to say.
      await expect(embedNote).toHaveText("");
      await expect(judgeNote).toHaveText("");
      await saveButton.click();
      await expect(form).toHaveCount(0);
      await expect
        .poll(async () => (await stored(page))?.thresholds[model])
        .toEqual({ embed: 0.3, judge: 0.55 });

      // The typed field's own stored value changed: it keeps what was typed
      // and says beside it what is stored now; the other field follows.
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      await judge.fill("0.6");
      await setModel({ embed: 0.45, judge: 0.65 });
      await saveButton.click();
      await expect(saveRefusal).toContainText("What you typed is kept.");
      await saveRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(status).toHaveText("Reloaded. What you typed is kept.");
      await expect(judge).toHaveValue("0.6");
      await expect(judgeNote).toHaveText("Stored value is now 0.65.");
      await expect(judgeNote).toHaveAttribute("role", "status");
      await expect(embed).toHaveValue("0.45");
      await expect(embedNote).toHaveText("");
      await shoot("stored-value-note");
      await axe("stored value note");
      await saveButton.click();
      await expect(form).toHaveCount(0);
      await expect
        .poll(async () => (await stored(page))?.thresholds[model])
        .toEqual({ embed: 0.45, judge: 0.6 });

      // Nothing typed: the refusal promises nothing kept, and after Reload
      // Save writes the stored values, never the ones the form opened with.
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      await setModel({ embed: 0.5 });
      await saveButton.click();
      await expect(saveRefusal.locator("p").first()).toHaveText(
        "Not saved: these thresholds changed elsewhere. Reload, then save again.",
      );
      await saveRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(status).toHaveText("Reloaded.");
      await expect(embed).toHaveValue("0.5");
      await saveButton.click();
      await expect(form).toHaveCount(0);
      await expect
        .poll(async () => (await stored(page))?.thresholds[model])
        .toEqual({ embed: 0.5, judge: 0.6 });

      // A typed budget, refused because a model changed elsewhere: the
      // refusal and the reload each say the typed budget is kept, and the
      // next save stores both. No form is open, so only the budget is typed.
      const budgetSave = panel.getByRole("button", { name: "Save budget" });
      const budgetRefusal = panel.getByTestId("thresholds-budget-error");
      const budgetNote = panel.getByTestId("thresholds-stored-budget");
      await expect(form).toHaveCount(0);
      await budget.fill("777");
      await setModel({ judge: 0.7 });
      await budgetSave.click();
      await expect(budgetRefusal).toContainText(
        "Not saved: these thresholds changed elsewhere. Reload, then save again. What you typed is kept.",
      );
      await budgetRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(status).toHaveText("Reloaded. What you typed is kept.");
      await expect(budget).toHaveValue("777");
      await expect(budgetNote).toHaveText("");
      await budgetSave.click();
      await expect(status).toHaveText("Pair budget saved: 777.");
      const both = await stored(page);
      expect(
        { budget: both?.budget, judge: both?.thresholds[model]?.judge },
        JSON.stringify(both),
      ).toEqual({ budget: 777, judge: 0.7 });

      // The budget itself changed elsewhere under a typed one: kept, and
      // the stored value said beside it.
      await budget.fill("778");
      await writeElsewhere(page, (read) => ({ ...read, budget: 1_779 }));
      await budgetSave.click();
      await expect(budgetRefusal).toContainText("What you typed is kept.");
      await budgetRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(budget).toHaveValue("778");
      await expect(budgetNote).toHaveText("Stored value is now 1,779.");
      await shoot("budget-kept");
      await axe("budget kept");

      // The note is never stale: set back to the stored budget, then moved
      // elsewhere and reloaded, a newly typed budget names nothing older
      // than what is stored now.
      await budget.fill("1779");
      await writeElsewhere(page, (read) => ({ ...read, budget: 2_000 }));
      await budgetSave.click();
      await expect(budgetRefusal.locator("p").first()).toHaveText(
        "Not saved: these thresholds changed elsewhere. Reload, then save again.",
      );
      await budgetRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(status).toHaveText("Reloaded.");
      await expect(budget).toHaveValue("2000");
      await budget.fill("900");
      await expect(budgetNote).not.toContainText("1,779");
      await expect(budgetNote).toHaveText(/^(?:|Stored value is now 2,000\.)$/);
      await budget.fill(String(kept));
      await budgetSave.click();
      await expect(status).toHaveText(
        `Pair budget saved: ${kept.toLocaleString("en-US")}.`,
      );
      await expect(budgetNote).toHaveText("");
      await setModel({ embed: 0.35, judge: 0.9 });

      // A new model under an id the screen still lists but the store no
      // longer holds: Save is not refused from the stale row. It says the
      // row changed elsewhere, keeps the typed text, and after a reload the
      // same Save stores it.
      await fresh();
      await panel.getByRole("button", { name: "Add model" }).click();
      const newId = form.getByLabel("Model id", { exact: true });
      await newId.fill(model);
      await embed.fill("0.4");
      await judge.fill("0.4");
      await writeElsewhere(page, (read) => {
        delete read.thresholds[model];
        return read;
      });
      await saveButton.click();
      await expect(saveRefusal).toContainText(
        "Not saved: these thresholds changed elsewhere. Reload, then save again. What you typed is kept.",
      );
      await expect(form.getByTestId("thresholds-error-model")).toHaveCount(0);
      await expect(saveButton).toBeFocused();
      expect((await stored(page))?.thresholds[model]).toBeUndefined();
      await shoot("new-id-deleted-elsewhere");
      await axe("new id deleted elsewhere");
      await saveRefusal.getByRole("button", { name: "Reload" }).click();
      await expect(status).toHaveText("Reloaded. What you typed is kept.");
      await expect(row).toHaveCount(0);
      await expect(newId).toHaveValue(model);
      await saveButton.click();
      await expect(form).toHaveCount(0);
      await expect
        .poll(async () => (await stored(page))?.thresholds[model])
        .toEqual({ embed: 0.4, judge: 0.4 });
      // While the store still holds that id, the same Save is refused by
      // name beside the id, and nothing is written.
      await panel.getByRole("button", { name: "Add model" }).click();
      await newId.fill(model);
      await embed.fill("0.5");
      await judge.fill("0.5");
      await saveButton.click();
      await expect(form.getByTestId("thresholds-error-model")).toHaveText(
        `“${model}” already has thresholds. Edit that one instead.`,
      );
      await expect(newId).toBeFocused();
      expect((await stored(page))?.thresholds[model]).toEqual({
        embed: 0.4,
        judge: 0.4,
      });
      await panel.getByRole("button", { name: "Cancel" }).click();
      await expect(form).toHaveCount(0);
      await setModel({ embed: 0.35, judge: 0.9 });

      // Deleted elsewhere while its edit is open: Save is refused as changed
      // elsewhere, the typed text kept; after a reload, Save says the model
      // was deleted, and it is not brought back.
      await page.reload();
      await expect(panel.getByTestId("thresholds-list")).not.toContainText(
        "Loading",
        { timeout: 10_000 },
      );
      await panel.getByRole("button", { name: `Edit ${model}` }).click();
      await writeElsewhere(page, (read) => {
        delete read.thresholds[model];
        return read;
      });
      await judge.fill("0.95");
      await panel.getByRole("button", { name: "Save thresholds" }).click();
      const refusal = form.getByTestId("thresholds-error");
      await expect(refusal).toContainText(
        "Not saved: these thresholds changed elsewhere. Reload, then save again. What you typed is kept.",
      );
      await expect(
        panel.getByRole("button", { name: "Save thresholds" }),
      ).toBeFocused();
      await expect(judge).toHaveValue("0.95");
      await shoot("changed-elsewhere");
      await axe("changed elsewhere");
      await refusal.getByRole("button", { name: "Reload" }).click();
      await expect(refusal).toHaveCount(0);
      await expect(status).toHaveText("Reloaded. What you typed is kept.");
      await expect(row).toHaveCount(0);
      await expect(judge).toHaveValue("0.95");
      await panel.getByRole("button", { name: "Save thresholds" }).click();
      await expect(refusal).toHaveText(
        `“${model}” was deleted, so this edit was not saved.`,
      );
      expect((await stored(page))?.thresholds[model]).toBeUndefined();
      await shoot("deleted-meanwhile");
      await axe("deleted meanwhile");

      // Cancel hands focus back to what opened the form.
      await panel.getByRole("button", { name: "Cancel" }).click();
      await expect(form).toHaveCount(0);
      expect(await focusedOnBody()).toBe(false);

      // The only requests refused at the backend are the eight writes built
      // on an older read, each a 409 the panel showed; nothing else logged.
      const conflicts = errors.filter(
        (e) =>
          e.startsWith(`${ORIGIN}/concept_analogy_policy_set: `) &&
          e.includes("409"),
      );
      const others = errors.filter((e) => !conflicts.includes(e));
      expect(others, others.join("\n")).toHaveLength(0);
      expect(conflicts, conflicts.join("\n")).toHaveLength(8);
    } finally {
      if ((await stored(page)) !== null) {
        await writeElsewhere(page, (read) => {
          const ours = [model, second, third].filter(
            (m) => m in read.thresholds,
          );
          if (ours.length === 0) return null;
          for (const m of ours) delete read.thresholds[m];
          return read;
        });
      }
    }
  });
});
