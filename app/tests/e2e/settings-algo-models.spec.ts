import { writeFile } from "node:fs/promises";
import type { AlgoModelSetting, ModelSettingWire } from "@/lib/hylla";
import type { Page, TestInfo } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
import { pickOption } from "./select-option";
import { expect, test } from "./strict-page";

/**
 * EB-B1c2 — the algo-models panel must CARRY a declared setting through an
 * edit-and-save, not rebuild a lossy one. Save reconstructs the row from the
 * draft, so a field the FE mirror does not know about is ERASED from a setting
 * declared through MCP and the resolver silently falls back to the shipped
 * definition (HYLLA.md §1 fail-loud). No compiler sees that: the mirror is
 * hand-written and the wire is JSON.
 *
 * Runs against the LIVE devserver at 127.0.0.1:4952 (playwright.config.ts
 * `webServer`), never a binding-less Vite (§9), at all three viewport projects.
 *
 * ORACLE: a fully populated setting seeded through the backend survives an
 * edit-and-save with its whole field SET intact — whole-object equality over a
 * `Required<AlgoModelSetting>` fixture, so a field the MIRROR declares reddens
 * on drop, and a mirror field added without a value here fails `tsc`.
 *
 * ISOLATION: the settings.db is shared across viewport projects, so every row
 * carries a project + time + random algo id and teardown deletes it.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const ORIGIN = `http://${BACKEND}`;
const SETTINGS_URL = "/settings.html?tab=models";

/**
 * Every declared field carries a distinct value, so a swap between two fields
 * is as visible as a drop. `Required` is the range: the fixture cannot omit a
 * field the mirror declares.
 */
const DECLARED: Required<AlgoModelSetting> = {
  model: "fixture/text-embedding-fixture",
  reasoning_effort: "high",
  max_input_tokens: 8192,
  max_batch_tokens: 300_000,
  max_batch_items: 96,
  max_batch_bytes: 400_000,
  embedding_dim: 8,
  // `false`, not `true`: the backend refuses `true` without `embedding_dim`, so
  // `true` would make the clear-that-field case a refusal. `false` still differs
  // from absent, so a dropped carry still reddens.
  request_dimensions: false,
  tokenizer: "cl100k_base",
  fallback_policy: "split",
  margin: 16,
};

/** Installs the Tauri shell the settings window mounts under, model IPC bridged live. */
async function installTauriBridge(page: Page): Promise<void> {
  await page.addInitScript((origin: string) => {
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
    // Tauri IPC Err values cross as strings; preserving the live backend detail
    // is what lets a rejected write reach the panel's alert unaltered.
    const checked = async (url: string, init?: RequestInit) => {
      const response = await fetch(url, init);
      if (!response.ok) {
        return Promise.reject(`${response.status} ${await response.text()}`);
      }
      return response;
    };
    w.__TAURI_INTERNALS__.invoke = async (
      cmd: string,
      payload?: Record<string, unknown>,
    ) => {
      switch (cmd) {
        case "hylla_model_settings_list":
          return (await checked(`${origin}/model_settings`)).json();
        // The Models page also mounts the embedding route panel, which reads
        // this list; the default arm's `null` would leave it in its error state.
        case "hylla_provider_settings_list":
          return (await checked(`${origin}/provider_settings`)).json();
        case "hylla_model_settings_upsert": {
          const createOnly =
            payload?.createOnly === true ? "?create_only=true" : "";
          await checked(`${origin}/model_settings${createOnly}`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify(payload?.setting),
          });
          return null;
        }
        case "hylla_model_settings_delete": {
          const algoId = encodeURIComponent(String(payload?.algoId));
          const response = await fetch(
            `${origin}/model_settings?algo_id=${algoId}`,
            {
              method: "DELETE",
            },
          );
          if (response.status === 404) return false;
          if (!response.ok)
            throw new Error(`${response.status} ${await response.text()}`);
          return true;
        }
        case "secrets_get_all":
          return Array.isArray(payload?.accounts)
            ? payload.accounts.map(() => null)
            : [];
        case "secrets_get":
          return null;
        case "plugin:store|entries":
        case "plugin:store|keys":
        case "plugin:store|values":
          return [];
        case "plugin:store|get":
          return [null, false];
        case "plugin:store|length":
          return 0;
        case "plugin:store|has":
          return false;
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
  }, ORIGIN);
}

/** Canonical `[a-z0-9_]` id, unique per project and test (no `__`, no trailing `_`). */
function freshAlgoId(info: TestInfo): string {
  const project = info.project.name.toLowerCase().replace(/[^a-z0-9]+/g, "_");
  return `eb_${project}_${Date.now()}_${Math.floor(Math.random() * 1e6)}`;
}

/** Rows this run created; teardown removes them from the shared settings.db. */
const liveRows = new Set<string>();

/** Declares one row straight through the backend, outside the UI client. */
async function seed(
  page: Page,
  algoId: string,
  setting: AlgoModelSetting,
): Promise<void> {
  const response = await page.request.post(
    `${ORIGIN}/model_settings?create_only=true`,
    {
      data: {
        algo_id: algoId,
        setting,
        updated_at: 0,
      } satisfies ModelSettingWire,
    },
  );
  expect(response.status(), await response.text()).toBe(204);
  liveRows.add(algoId);
}

/** Reads one row straight from the backend, outside the UI client. */
async function backendSetting(
  page: Page,
  algoId: string,
): Promise<AlgoModelSetting | undefined> {
  const response = await page.request.get(`${ORIGIN}/model_settings`);
  expect(response.ok(), await response.text()).toBe(true);
  const rows = (await response.json()) as ModelSettingWire[];
  return rows.find((row) => row.algo_id === algoId)?.setting;
}

/** Opens the models tab and waits for the panel's first load to settle. */
async function openModels(page: Page): Promise<void> {
  await page.goto(SETTINGS_URL);
  await expect(page.getByTestId("algo-models-panel")).toBeVisible({
    timeout: 30_000,
  });
  await expect(page.getByTestId("algo-list")).not.toContainText("Loading", {
    timeout: 10_000,
  });
}

/**
 * Records browser-issued writes; `page.request` seeding bypasses this by design.
 *
 * A zero here means a refusal only if the collector fires at all, so the
 * edit-and-save path asserts the ONE write it observes. Each test drives its own
 * page, so that control licenses this FUNCTION rather than any one instance.
 */
function collectWrites(page: Page): string[] {
  const writes: string[] = [];
  page.on("request", (request) => {
    if (
      request.method() === "POST" &&
      request.url().includes("/model_settings")
    ) {
      writes.push(request.url());
    }
  });
  return writes;
}

/**
 * One value per half of the client guard, each refused by that half alone: `0`
 * is whole and non-positive, `1.5` is positive and not whole. A non-finite value
 * is not a third case — `input[type="number"]` blanks anything that does not
 * parse to a finite double, so it never reaches the draft to be guarded.
 */
const REFUSED_BUDGETS = ["0", "1.5"] as const;

/**
 * Every numeric field the wire builder carries, with the accessible name that
 * reaches it. Ranged rather than sampled: each is exercised on its own, so a
 * field that behaves unlike its neighbours reddens alone.
 */
const NUMERIC_FIELDS = [
  { label: "Max input tokens", key: "max_input_tokens" },
  { label: "Max batch tokens", key: "max_batch_tokens" },
  { label: "Embedding size", key: "embedding_dim" },
  { label: "Margin", key: "margin" },
] as const satisfies readonly {
  label: string;
  key: keyof AlgoModelSetting;
}[];

/**
 * Entries a numeric control discards before any handler runs: letters are
 * swallowed keystroke by keystroke, an overflowing exponent parses to a
 * non-finite double. Either leaves the control EMPTY, byte-identical to a
 * deliberate clear, so the declared value would leave the save with nothing
 * anywhere reporting that anything was refused.
 */
const UNHOLDABLE = ["abc", "1e999"] as const;

/**
 * Raw entries that are CONTENT the operator can see rather than a clear, so each
 * must be refused BY NAME with nothing written. Whitespace leads the set because
 * `Number` trims: a guard reducing to the finiteness of `Number(field)` reads
 * three spaces as a finite `0` and stores a value nobody declared.
 */
const REFUSED_ENTRIES = [
  { raw: "   ", name: "three spaces" },
  { raw: " ", name: "a single space" },
  { raw: "abc", name: "abc" },
  { raw: "1e", name: "1e" },
  { raw: "-", name: "a lone minus" },
] as const;

/**
 * Raw entries a numeric field must ACCEPT, each paired with the number that must
 * reach the backend. The STORED value is the assertion, not the accept decision:
 * a guard can partition accept-from-refuse correctly and still forward a
 * different number than the operator declared.
 */
const ACCEPTED_ENTRIES = [
  { raw: "5", stored: 5 },
  { raw: " 5 ", stored: 5 },
  { raw: "007", stored: 7 },
  { raw: "5.0", stored: 5 },
  { raw: "+5", stored: 5 },
  { raw: "1e5", stored: 100_000 },
] as const;

/**
 * An integer one past the JavaScript safe range. The wire field is a JSON number
 * and the transport serializes with `JSON.stringify`, so this value reaches
 * storage as its EVEN NEIGHBOUR — a declaration altered with nothing said.
 * Scoped to the budget, where the drift was measured.
 */
const UNSAFE_BUDGET = "9007199254740993";

/**
 * Every effort token, ranged rather than sampled: a token the panel lists but
 * `ReasoningEffort::from_normalized` refuses is a 400 on save, and a sampled
 * test would find that only for the token it happened to pick.
 *
 * This list and the panel's are held to the Rust domain by
 * `crates/hylla-config/tests/effort_domain_is_one_domain.rs`, which reads both
 * files. Without it the range is over a hand-kept copy of the thing under test,
 * which is a claim of coverage rather than coverage.
 */
const EFFORTS = ["low", "medium", "high", "xhigh", "max"] as const;

/**
 * The effort field's hint, verbatim. It is shipped COPY telling an operator the
 * one thing the screen cannot show — which request reads THIS row — so it is
 * asserted where it is announced rather than trusted to a reading. It goes red
 * when the copy changes without this claim, which is the pairing that keeps it
 * maintainable.
 *
 * The reach it names is proven at the HTTP boundary by
 * `the_saved_judge_reasoning_effort_reaches_the_posted_chat_body`
 * (`crates/hylla-mcp/src/tools/concepts.rs`): `hylla_link_corpus` reads the
 * judge's `models.<algo>` row and sends its effort on every judge request.
 * `README.md` makes the same claim about the same reach, and the two must not
 * drift.
 */
const EFFORT_HINT = "Sent only when this model checks links between concepts.";

/** The operator's replace gesture — select what is there, type over it. */
async function retype(page: Page, label: string, raw: string): Promise<void> {
  const field = page.getByLabel(label, { exact: true });
  await field.press("ControlOrMeta+a");
  await field.pressSequentially(raw);
}

/** How long a list's scroll goes unanswered when no press comes first. */
const LATE_MS = 300;

/** Long enough for the list to finish moving between the press and the release. */
const HELD_MS = 250;

/**
 * Keeps every scroll of an open list from the page until the next press, or
 * until `lateMs` has passed. The list has scrolled but has not yet grown or
 * dropped its scroll button, which is the state a pick must wait out.
 */
async function answerListScrollsLate(
  page: Page,
  lateMs: number,
): Promise<void> {
  await page.evaluate((late) => {
    const replays = new WeakSet<Event>();
    const held: Array<() => void> = [];
    window.addEventListener(
      "scroll",
      (event) => {
        const list = event.target;
        if (replays.has(event) || !(list instanceof Element)) return;
        if (!list.matches("[data-radix-select-viewport]")) return;
        event.stopImmediatePropagation();
        let answered = false;
        const answer = () => {
          if (answered) return;
          answered = true;
          const replay = new Event("scroll");
          replays.add(replay);
          list.dispatchEvent(replay);
        };
        held.push(answer);
        setTimeout(answer, late);
      },
      true,
    );
    // After the press itself has been handled, so the move lands under a
    // button that is already down.
    window.addEventListener(
      "pointerdown",
      () => {
        for (const answer of held.splice(0)) setTimeout(answer, 0);
      },
      true,
    );
  }, lateMs);
}

test.describe("algo model settings carry every field the mirror declares (live devserver)", () => {
  test.beforeEach(async ({ page }) => {
    await installTauriBridge(page);
  });

  test.afterEach(async ({ page }) => {
    for (const algoId of liveRows) {
      const response = await page.request.delete(
        `${ORIGIN}/model_settings?algo_id=${encodeURIComponent(algoId)}`,
      );
      expect([204, 404]).toContain(response.status());
    }
    liveRows.clear();
  });

  test("an edit-and-save preserves the whole declared field set", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const writes = collectWrites(page);
    const algoId = freshAlgoId(testInfo);
    await seed(page, algoId, DECLARED);

    await openModels(page);
    await page.getByTestId(`algo-edit-${algoId}`).click();
    await expect(page.getByTestId("algo-form")).toBeVisible();

    // The budget is untouched by the operator; only the model changes.
    await expect(
      page.getByLabel("Max batch tokens", { exact: true }),
    ).toHaveValue(String(DECLARED.max_batch_tokens));
    const revised = "fixture/text-embedding-revised";
    await page.getByLabel("Model", { exact: true }).fill(revised);
    await page.getByTestId("algo-save").click();
    await expect(page.getByTestId("algo-form")).toHaveCount(0);

    // Positive control for the refusal test's collector: the save is ONE
    // browser-issued write, so a zero there is silence rather than deafness.
    expect(writes, writes.join("\n")).toHaveLength(1);
    expect(await backendSetting(page, algoId)).toEqual({
      ...DECLARED,
      model: revised,
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  for (const effort of EFFORTS) {
    test(`reasoning effort ${effort} is offered, saved and read back`, async ({
      page,
    }, testInfo) => {
      const errors = collectBrowserErrors(page);
      const algoId = freshAlgoId(testInfo);
      await seed(page, algoId, { model: DECLARED.model });

      await openModels(page);
      await page.getByTestId(`algo-edit-${algoId}`).click();
      await expect(page.getByTestId("algo-form")).toBeVisible();

      await page.getByLabel("Reasoning effort", { exact: true }).click();
      await pickOption(page, effort);
      await page.getByTestId("algo-save").click();
      await expect(page.getByTestId("algo-form")).toHaveCount(0);

      expect(
        (await backendSetting(page, algoId))?.reasoning_effort,
        "a token the panel offers must be one the backend accepts",
      ).toBe(effort);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  // The worst order a real page can produce, made to happen every time: the
  // list answers its scroll only once the button is down, so a pick that
  // presses before the list is at rest loses the option under the pointer.
  test("the last effort is picked from a list that answers its scroll late", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const algoId = freshAlgoId(testInfo);
    await seed(page, algoId, { model: DECLARED.model });

    await openModels(page);
    await page.getByTestId(`algo-edit-${algoId}`).click();
    await expect(page.getByTestId("algo-form")).toBeVisible();

    // A short window with the field on its bottom edge: the list cannot fit,
    // so it opens with a scroll button whatever else the page holds.
    const control = page.getByLabel("Reasoning effort", { exact: true });
    await page.setViewportSize({
      width: page.viewportSize()?.width ?? 768,
      height: 400,
    });
    await control.evaluate((el) => el.scrollIntoView({ block: "end" }));
    await control.click();
    await expect(
      page.locator('[data-slot="select-scroll-down-button"]'),
      "the list must be too tall for the window, or nothing moves under the press",
    ).toBeVisible();

    await answerListScrollsLate(page, LATE_MS);
    await pickOption(page, "max", HELD_MS);
    await expect(control).toHaveText("max");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("the effort field says where it applies, and a screen reader hears it", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const algoId = freshAlgoId(testInfo);
    await seed(page, algoId, { model: DECLARED.model });

    await openModels(page);
    await page.getByTestId(`algo-edit-${algoId}`).click();
    await expect(page.getByTestId("algo-form")).toBeVisible();

    // Visible is not enough: the hint must be BOUND to the control, or it is a
    // line a screen-reader user never hears at the moment they choose a tier.
    const control = page.getByLabel("Reasoning effort", { exact: true });
    const describedBy = await control.getAttribute("aria-describedby");
    expect(describedBy, "the hint must be announced with the control").toBe(
      "algo-field-reasoning_effort-hint",
    );
    const hint = page.locator(`#${describedBy}`);
    await expect(hint).toBeVisible();
    await expect(hint).toHaveText(EFFORT_HINT);

    // The FORM, not the page: this panel lives in an inner scroll container, so
    // a `fullPage` capture of the settings window frames everything except the
    // control under judgement.
    await testInfo.attach("algo-effort-hint", {
      body: await page.getByTestId("algo-form").screenshot(),
      contentType: "image/png",
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  for (const budget of REFUSED_BUDGETS) {
    test(`a budget of ${budget} is refused with an alert and no write`, async ({
      page,
    }, testInfo) => {
      const errors = collectBrowserErrors(page);
      const writes = collectWrites(page);
      const algoId = freshAlgoId(testInfo);
      await seed(page, algoId, DECLARED);

      await openModels(page);
      await page.getByTestId(`algo-edit-${algoId}`).click();
      await page.getByLabel("Max batch tokens", { exact: true }).fill(budget);
      await page.getByTestId("algo-save").click();

      const alert = page.getByTestId("algo-error");
      await expect(alert).toBeVisible();
      await expect(alert).toHaveAttribute("role", "alert");
      await expect(alert).toHaveAttribute("data-tone", "error");
      await expect(alert).toContainText("Max batch tokens");
      expect(writes, writes.join("\n")).toHaveLength(0);
      // The refusal is a NO, never a mutation: the declared row is untouched.
      expect(await backendSetting(page, algoId)).toEqual(DECLARED);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  test("a budget past the safe integer range is refused, never rounded", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const writes = collectWrites(page);
    const algoId = freshAlgoId(testInfo);
    await seed(page, algoId, DECLARED);

    await openModels(page);
    await page.getByTestId(`algo-edit-${algoId}`).click();
    await page
      .getByLabel("Max batch tokens", { exact: true })
      .fill(UNSAFE_BUDGET);
    await page.getByTestId("algo-save").click();

    // Stored FIRST: a value differing from the typed one IS the defect, so the
    // failure has to show what reached storage rather than what the panel said.
    await expect
      .poll(
        async () => (await backendSetting(page, algoId))?.max_batch_tokens,
        {
          message: `typed “${UNSAFE_BUDGET}” into Max batch tokens — any other stored value is a silently altered declaration`,
        },
      )
      .toBe(DECLARED.max_batch_tokens);

    const alert = page.getByTestId("algo-error");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("role", "alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("Max batch tokens");
    // The limit is NAMED: an operator told only "too large" cannot pick a value.
    await expect(alert).toContainText(String(Number.MAX_SAFE_INTEGER));
    expect(writes, writes.join("\n")).toHaveLength(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("an absent budget stays absent through an edit-and-save", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const algoId = freshAlgoId(testInfo);
    const withoutBudget: AlgoModelSetting = {
      model: DECLARED.model,
      max_input_tokens: DECLARED.max_input_tokens,
    };
    await seed(page, algoId, withoutBudget);

    await openModels(page);
    await page.getByTestId(`algo-edit-${algoId}`).click();
    await expect(
      page.getByLabel("Max batch tokens", { exact: true }),
    ).toHaveValue("");
    await page.getByLabel("Margin", { exact: true }).fill("4");
    await page.getByTestId("algo-save").click();
    await expect(page.getByTestId("algo-form")).toHaveCount(0);

    const stored = await backendSetting(page, algoId);
    expect(stored).toEqual({ ...withoutBudget, margin: 4 });
    expect(stored && "max_batch_tokens" in stored).toBe(false);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  for (const { label, key } of NUMERIC_FIELDS) {
    for (const raw of UNHOLDABLE) {
      test(`${label} typed as ${raw} is refused, never erased`, async ({
        page,
      }, testInfo) => {
        const errors = collectBrowserErrors(page);
        const writes = collectWrites(page);
        const algoId = freshAlgoId(testInfo);
        await seed(page, algoId, DECLARED);

        await openModels(page);
        await page.getByTestId(`algo-edit-${algoId}`).click();
        await retype(page, label, raw);
        await page.getByTestId("algo-save").click();

        const alert = page.getByTestId("algo-error");
        await expect(alert).toBeVisible();
        await expect(alert).toHaveAttribute("role", "alert");
        await expect(alert).toHaveAttribute("data-tone", "error");
        await expect(alert).toContainText(label);
        expect(writes, writes.join("\n")).toHaveLength(0);
        expect(await backendSetting(page, algoId)).toEqual(DECLARED);
        expect(errors, errors.join("\n")).toHaveLength(0);
      });
    }

    for (const { raw, name } of REFUSED_ENTRIES) {
      test(`${label} typed as ${name} is refused by name and writes nothing`, async ({
        page,
      }, testInfo) => {
        const errors = collectBrowserErrors(page);
        const writes = collectWrites(page);
        const algoId = freshAlgoId(testInfo);
        await seed(page, algoId, DECLARED);

        await openModels(page);
        await page.getByTestId(`algo-edit-${algoId}`).click();
        await retype(page, label, raw);
        await page.getByTestId("algo-save").click();

        const alert = page.getByTestId("algo-error");
        await expect(alert).toBeVisible();
        await expect(alert).toHaveAttribute("role", "alert");
        await expect(alert).toHaveAttribute("data-tone", "error");
        await expect(alert).toContainText(label);
        expect(writes, writes.join("\n")).toHaveLength(0);
        expect(await backendSetting(page, algoId)).toEqual(DECLARED);
        expect(errors, errors.join("\n")).toHaveLength(0);
      });
    }

    for (const { raw, stored } of ACCEPTED_ENTRIES) {
      test(`${label} typed as “${raw}” is stored as ${stored}`, async ({
        page,
      }, testInfo) => {
        const errors = collectBrowserErrors(page);
        const algoId = freshAlgoId(testInfo);
        await seed(page, algoId, DECLARED);

        await openModels(page);
        await page.getByTestId(`algo-edit-${algoId}`).click();
        await retype(page, label, raw);
        await page.getByTestId("algo-save").click();
        await expect(page.getByTestId("algo-form")).toHaveCount(0);

        expect(await backendSetting(page, algoId)).toEqual({
          ...DECLARED,
          [key]: stored,
        });
        expect(errors, errors.join("\n")).toHaveLength(0);
      });
    }

    test(`${label} cleared on purpose still reaches the backend absent`, async ({
      page,
    }, testInfo) => {
      const errors = collectBrowserErrors(page);
      const algoId = freshAlgoId(testInfo);
      await seed(page, algoId, DECLARED);

      const transport: object[] = [];
      page.on("request", (request) => {
        if (new URL(request.url()).pathname === "/model_settings")
          transport.push({
            event: "request",
            method: request.method(),
            at: Date.now(),
          });
      });
      page.on("response", (response) => {
        if (new URL(response.url()).pathname === "/model_settings")
          transport.push({
            event: "response",
            method: response.request().method(),
            status: response.status(),
            at: Date.now(),
          });
      });
      page.on("requestfailed", (request) => {
        if (new URL(request.url()).pathname === "/model_settings")
          transport.push({
            event: "failed",
            method: request.method(),
            error: request.failure()?.errorText,
            at: Date.now(),
          });
      });
      let phase = "open";
      try {
        await openModels(page);
        phase = "edit";
        await page.getByTestId(`algo-edit-${algoId}`).click();
        phase = "clear";
        await page.getByLabel(label, { exact: true }).fill("");
        phase = "save-click";
        await page.getByTestId("algo-save").click();
        phase = "form-closed";
        await expect(page.getByTestId("algo-form")).toHaveCount(0);
      } catch (error) {
        // Keep the original failure even if navigation also destroys the evidence read.
        const view = await page
          .evaluate(() => {
            const save = document.querySelector<HTMLButtonElement>(
              '[data-testid="algo-save"]',
            );
            return {
              timeOrigin: performance.timeOrigin,
              formPresent: !!document.querySelector(
                '[data-testid="algo-form"]',
              ),
              save: save
                ? {
                    connected: save.isConnected,
                    disabled: save.disabled,
                    text: save.textContent,
                    rect: save.getBoundingClientRect().toJSON(),
                  }
                : null,
              error: document.querySelector('[data-testid="algo-error"]')
                ?.textContent,
            };
          })
          .catch((cause: unknown) => ({ unavailable: String(cause) }));
        try {
          const path = testInfo.outputPath("algo-clear-save-diagnostic.json");
          await writeFile(
            path,
            JSON.stringify({ label, algoId, phase, transport, view }),
          );
          await testInfo.attach("algo-clear-save-diagnostic", {
            path,
            contentType: "application/json",
          });
        } catch {
          // Evidence failure must not replace the action's original exception.
        }
        throw error;
      }

      const stored = await backendSetting(page, algoId);
      const { [key]: _cleared, ...kept } = DECLARED;
      expect(stored).toEqual(kept);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }
});
