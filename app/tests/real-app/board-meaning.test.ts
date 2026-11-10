import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * SEARCH BY MEANING ON THE REAL DESKTOP APP: Settings turns it on with a
 * declared model, and the board then finds a card by what it means where no
 * word of the search is on it.
 *
 * Opt-in, as every test that opens a window is. It needs a desktop built
 * with the `wdio` feature, in the background on a data dir of its own, given
 * the embedding key outside argv:
 *
 *   lanes.py app <job> --wdio --env-from OPENROUTER_API_KEY
 *
 * The app resolves models from what was declared when it started, so the
 * model is declared first (`HYLLA_REALAPP_PHASE=declare`) and the app
 * started again before the search (`HYLLA_REALAPP_PHASE=search`).
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_EMBED_KEY  the NAME of the variable holding the key; the
 *                            value never reaches this test
 *   HYLLA_REALAPP_PHASE      declare | search
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *
 * Without a WebDriver or a key name it reports SKIP, never PASS.
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const KEY = process.env.HYLLA_REALAPP_EMBED_KEY;
const PHASE = process.env.HYLLA_REALAPP_PHASE;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

const MODEL = "embed_board";
const PROVIDER = "openrouter";

describe.skipIf(WEBDRIVER === undefined || KEY === undefined)(
  "search by meaning on the real desktop app",
  () => {
    let wd: WebDriver;

    async function shot(name: string): Promise<void> {
      if (!SHOTS) return;
      // Two frames drawn after the last change, so the picture is of it.
      await wd.runAsync(
        `const done = arguments[arguments.length - 1];
         requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 300)));`,
      );
      mkdirSync(SHOTS, { recursive: true });
      writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
    }

    async function ok(cmd: string, args: Record<string, unknown> = {}) {
      const got = await wd.invoke(cmd, args);
      if (!("ok" in got)) throw new Error(`${cmd}: ${JSON.stringify(got.err)}`);
      return got.ok;
    }

    beforeAll(async () => {
      wd = await WebDriver.open(WEBDRIVER as string);
    });
    afterAll(async () => {
      await wd?.close();
    });

    it.runIf(PHASE === "declare")(
      "declares the embedding model as the Models screen does",
      async () => {
        await ok("hylla_provider_settings_upsert", {
          setting: {
            provider_id: PROVIDER,
            setting: {
              base_url: "https://openrouter.ai/api/v1",
              auth_mode: "api_key",
              key_env_var: KEY,
              timeout_ms: 30000,
              connect_timeout_ms: 5000,
            },
          },
          createOnly: null,
        });
        await ok("hylla_model_settings_upsert", {
          setting: {
            algo_id: MODEL,
            setting: {
              model: "openrouter/openai/text-embedding-3-small",
              embedding_dim: 1536,
              max_input_tokens: 8191,
              tokenizer: "cl100k_base",
            },
          },
          createOnly: null,
        });
        const models = (await ok("hylla_model_settings_list")) as {
          algo_id: string;
        }[];
        expect(models.map((m) => m.algo_id)).toContain(MODEL);
      },
    );

    it.runIf(PHASE === "search")(
      "turns meaning on in Settings, then finds a card by what it means",
      async () => {
        // Two cards; neither holds a word of the search.
        const board = (await ok("hylla_kanban_board")) as {
          columns: { name: string }[];
          recipients_default?: string[];
        };
        const column = board.columns[0]?.name;
        expect(column).toBeDefined();
        // Sent where a new card goes by default, as the New card form does.
        const to = board.recipients_default ?? [];
        expect(to.length).toBeGreaterThan(0);
        const stamp = Date.now().toString(36);
        for (const [key, title, body] of [
          [
            `ship-${stamp}`,
            "Deploy the release",
            "Push version 2 to production servers",
          ],
          [
            `garden-${stamp}`,
            "Garden chores",
            "Water the tomatoes and weed the beds",
          ],
        ]) {
          await ok("hylla_card_create", {
            request: { key, title, body, column, to },
          });
        }

        // Settings, opened as the app opens it, in its own window.
        // Off to start, so the run turns it on: an app this test turned on
        // before starts on.
        const start = (await ok("hylla_board_search_settings_get")) as {
          embeddings: boolean;
        };
        if (start.embeddings) {
          await ok("hylla_board_search_settings_set", {
            settings: { ...start, embeddings: false },
          });
        }
        await ok("open_settings_window", { tab: "general" });
        const settings = await wd.windowShowing(/settings\.html$/);
        const main = await wd.windowShowing(/^\/(index\.html)?$/);
        await wd.switchTo(settings);
        // A Settings window left open by an earlier run shows what it read
        // then; read afresh.
        await wd.run("window.__realappStale = true; location.reload();");
        const meaning = await wd.until(
          "the meaning switch, read afresh",
          async () =>
            (await wd.run<boolean>("return window.__realappStale === true;"))
              ? null
              : wd.find('[data-testid="board-search-meaning"]:not([disabled])'),
        );
        await wd.run(
          `document.querySelector('[data-testid="board-search-setting"]').scrollIntoView({block: "center"});`,
        );

        // The model, picked from the declared ones.
        await wd.click(
          (await wd.find('[data-testid="board-search-model"]')) as string,
        );
        const option = await wd.until(`the ${MODEL} option`, async () =>
          (await wd.run<boolean>(
            `const o = [...document.querySelectorAll('[role="option"]')]
               .find((o) => (o.textContent ?? "").trim() === arguments[0]);
             o?.setAttribute("data-realapp-option", "");
             return o !== undefined;`,
            MODEL,
          ))
            ? wd.find("[data-realapp-option]")
            : null,
        );
        await wd.click(option);
        // The closeness, typed and kept with Enter.
        const closeness = (await wd.find(
          '[data-testid="board-search-closeness"]',
        )) as string;
        await wd.click(closeness);
        await wd.clear(closeness);
        await wd.type(closeness, "0.2");
        await wd.press("");
        await wd.until("the closeness kept", async () =>
          (await wd.run<string>(
            `return document.querySelector('[data-testid="board-search-closeness"]').value;`,
          )) === "0.2"
            ? true
            : null,
        );
        // A run on an app this test turned on before finds it on already.
        const was = await wd.run<string | null>(
          `return document.querySelector('[data-testid="board-search-meaning"]').getAttribute("aria-checked");`,
        );
        if (was !== "true") await wd.click(meaning);
        await wd.until("meaning on", async () =>
          (await wd.run<string | null>(
            `return document.querySelector('[data-testid="board-search-meaning"]').getAttribute("aria-checked");`,
          )) === "true"
            ? true
            : null,
        );
        expect(
          await wd.run<string[]>(
            `return [...document.querySelectorAll('[data-testid="board-search-setting"] [role="alert"]')].map((a) => a.textContent);`,
          ),
        ).toEqual([]);
        await shot("board-meaning-settings-on");
        const stored = (await ok("hylla_board_search_settings_get")) as {
          embeddings: boolean;
          embedding_model?: string;
          similarity_threshold?: number;
        };
        expect(stored).toMatchObject({
          embeddings: true,
          embedding_model: MODEL,
          similarity_threshold: 0.2,
        });

        // The board, opened from the command palette, then searched by
        // meaning, as a person does.
        await wd.switchTo(main);
        const PALETTE = OPEN_PALETTE;
        if ((await wd.find(PALETTE)) === null)
          await wd.click(
            await wd.until("the palette button", async () =>
              (await wd.run<boolean>(
                `const b = [...document.querySelectorAll("button")].find((b) =>
                 (b.getAttribute("aria-label") || b.title || b.textContent.trim()) === "Command palette");
               b?.setAttribute("data-realapp-palette", "");
               return b !== undefined;`,
              ))
                ? wd.find("[data-realapp-palette]")
                : null,
            ),
          );
        const palette = await wd.until("the palette", () => wd.find(PALETTE));
        await wd.clear(palette);
        await wd.type(palette, "kanban");
        await wd.press("");
        // The search opens from the magnifier in the board's header row
        // (DL-557).
        await wd.click(
          await wd.until("the search's magnifier", () =>
            wd.find('[data-testid="kanban-search-open"]'),
          ),
        );
        await wd.click(
          await wd.until("sort and filter", () =>
            wd.find('[data-testid="kanban-filters-toggle"]'),
          ),
        );
        const mode = await wd.until("the Search by control", () =>
          wd.find('[data-testid="kanban-search-mode"]'),
        );
        await wd.click(mode);
        await wd.click(
          await wd.until("the Meaning option", async () =>
            (await wd.run<boolean>(
              `const o = [...document.querySelectorAll('[role="option"]')]
                 .find((o) => (o.textContent ?? "").trim() === "Meaning");
               o?.setAttribute("data-realapp-mode", "");
               return o !== undefined;`,
            ))
              ? wd.find("[data-realapp-mode]")
              : null,
          ),
        );
        await wd.click(
          await wd.until("close options", () =>
            wd.find(
              '[data-testid="kanban-options-dialog"] [data-slot="dialog-close"]',
            ),
          ),
        );
        await wd.until("options closed", async () =>
          (await wd.find('[data-testid="kanban-options-dialog"]')) === null
            ? true
            : null,
        );
        const box = (await wd.find('[data-testid="kanban-search"]')) as string;
        await wd.click(box);
        await wd.type(box, "shipping software to customers");
        const shown = await wd.until(
          "the board's answer",
          async () => {
            const busy = await wd.run<string>(
              `return document.querySelector('[data-testid="kanban-shown"]')?.textContent ?? "";`,
            );
            if (busy.includes("Searching more")) return null;
            const titles = await wd.run<string[]>(
              `return [...document.querySelectorAll("[data-column] [data-board-card-id]")]
                 .map((c) => c.getAttribute("aria-label") ?? c.textContent ?? "");`,
            );
            return titles.length > 0 ? titles : null;
          },
          60_000,
        );
        await shot("board-meaning-search");
        expect(
          await wd.run<string[]>(
            `return [...document.querySelectorAll('[data-testid="kanban-search-error"]')].map((a) => a.textContent);`,
          ),
        ).toEqual([]);
        expect(shown.some((t) => t.includes("Deploy the release"))).toBe(true);
        expect(shown.some((t) => t.includes("Garden chores"))).toBe(false);
      },
      180_000,
    );
  },
);
