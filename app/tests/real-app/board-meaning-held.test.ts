import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { OPEN_PALETTE, WebDriver } from "./webdriver";

/**
 * SEARCH BY MEANING WHILE ANOTHER PROCESS HOLDS work.db, ON THE REAL DESKTOP
 * APP: a search by meaning is a read, so it answers at once, as a search by
 * words does, and the board shows its answer with no alert.
 *
 * Opt-in, as every test that opens a window is. It needs a desktop built with
 * the `wdio` feature, in the background on a data dir of its own, and a
 * loopback OpenAI-compatible embeddings route (no key, no network). The app
 * resolves models from what was declared when it started, so the model is
 * declared first (`HYLLA_REALAPP_PHASE=declare`) and the app started again
 * before the search (`HYLLA_REALAPP_PHASE=search`).
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_EMBED_URL  the loopback route's base, http://127.0.0.1:<port>/v1
 *   HYLLA_REALAPP_EMBED_DIM  the width that route answers
 *   HYLLA_REALAPP_WORK_DB    the app's work.db, whose write lock this test holds
 *   HYLLA_REALAPP_PHASE      declare | search
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 *
 * Without them it reports SKIP, never PASS.
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const EMBED_URL = process.env.HYLLA_REALAPP_EMBED_URL;
const EMBED_DIM = Number(process.env.HYLLA_REALAPP_EMBED_DIM);
const WORK_DB = process.env.HYLLA_REALAPP_WORK_DB;
const PHASE = process.env.HYLLA_REALAPP_PHASE;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

const MODEL = "embed_board";
const PROVIDER = "loopback";

/**
 * Well under one statement's wait of the shipped lock policy (seconds), so a
 * search that queued on the held lock is caught.
 */
const AT_ONCE_MS = 2_000;

describe.skipIf(
  WEBDRIVER === undefined || EMBED_URL === undefined || WORK_DB === undefined,
)("search by meaning under a held work.db on the real desktop app", () => {
  let wd: WebDriver;

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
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
    "declares the loopback embedding model as the Models screen does",
    async () => {
      expect(Number.isInteger(EMBED_DIM) && EMBED_DIM > 0).toBe(true);
      await ok("hylla_provider_settings_upsert", {
        setting: {
          provider_id: PROVIDER,
          setting: {
            base_url: EMBED_URL,
            auth_mode: "none",
            timeout_ms: 5000,
            connect_timeout_ms: 5000,
          },
        },
        createOnly: null,
      });
      await ok("hylla_model_settings_upsert", {
        setting: {
          algo_id: MODEL,
          setting: {
            model: `${PROVIDER}/fixture`,
            embedding_dim: EMBED_DIM,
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
    "answers a search by meaning at once while another process holds work.db",
    async () => {
      // Meaning on, its index made, and one card to find.
      await ok("hylla_board_search_settings_set", {
        settings: {
          embeddings: true,
          embedding_model: MODEL,
          similarity_threshold: 0.1,
          keyword_weight: 1,
          vector_weight: 1,
          search_deadline_ms: 10_000,
        },
      });
      const board = (await ok("hylla_kanban_board")) as {
        columns: { name: string }[];
        recipients_default?: string[];
      };
      const column = board.columns[0]?.name;
      expect(column).toBeDefined();
      const stamp = Date.now().toString(36);
      await ok("hylla_card_create", {
        request: {
          key: `heron-${stamp}`,
          title: `Heron ${stamp}`,
          body: "Watch the herons at dawn",
          column,
          to: board.recipients_default ?? [],
        },
      });
      // Unlocked first, so every card's vector is saved.
      await ok("hylla_board_search", {
        request: { query: "herons", mode: "vector" },
      });

      // Another process takes work.db's write lock and keeps it.
      const rival = new DatabaseSync(WORK_DB as string);
      rival.exec("PRAGMA busy_timeout = 1000; BEGIN IMMEDIATE");
      try {
        for (const mode of ["keyword", "vector", "mixed"]) {
          const asked = Date.now();
          const got = await wd.invoke("hylla_board_search", {
            request: { query: "herons", mode },
          });
          const took = Date.now() - asked;
          console.log(
            `${mode} search over IPC under the held lock: ${took} ms`,
          );
          expect("ok" in got, `${mode}: ${JSON.stringify(got)}`).toBe(true);
          expect(took, mode).toBeLessThan(AT_ONCE_MS);
        }

        // The board, searched by meaning as a person does.
        if ((await wd.find(OPEN_PALETTE)) === null)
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
        const palette = await wd.until("the palette", () =>
          wd.find(OPEN_PALETTE),
        );
        await wd.clear(palette);
        await wd.type(palette, "kanban");
        // WebDriver's Enter key.
        await wd.press("");
        // The search opens from the magnifier, unless an earlier run left it
        // open.
        await wd.until("the board's search, or its magnifier", async () => {
          if (await wd.find('[data-testid="kanban-search"]')) return true;
          const open = await wd.find('[data-testid="kanban-search-open"]');
          if (open === null) return null;
          await wd.click(open);
          return true;
        });
        await wd.clear(
          await wd.until("the search box", () =>
            wd.find('[data-testid="kanban-search"]'),
          ),
        );
        if ((await wd.find('[data-testid="kanban-search-mode"]')) === null)
          await wd.click(
            (await wd.find('[data-testid="kanban-filters-toggle"]')) as string,
          );
        await wd.click(
          await wd.until("the Search by control", () =>
            wd.find('[data-testid="kanban-search-mode"]'),
          ),
        );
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
        const typed = Date.now();
        await wd.type(box, "herons");
        const shown = await wd.until(
          "the board's answer",
          async () => {
            const busy = await wd.run<string>(
              `return document.querySelector('[data-testid="kanban-shown"]')?.textContent ?? "";`,
            );
            return busy.includes("Searching more") ? null : busy;
          },
          15_000,
        );
        const answered = Date.now() - typed;
        console.log(
          `meaning search on the board under the held lock: ${answered} ms (${shown})`,
        );
        await shot("board-meaning-held-lock");
        expect(
          await wd.run<string[]>(
            `return [...document.querySelectorAll('[role="alert"]')].map((a) => a.textContent);`,
          ),
        ).toEqual([]);
        expect(
          await wd.run<string>(
            `return document.querySelector('[data-testid="kanban-search-status"]')?.textContent ?? "";`,
          ),
        ).toBe("");
        // The pause before searching, the search, and a frame: never the
        // lock's wait.
        expect(answered).toBeLessThan(AT_ONCE_MS + 1_000);
      } finally {
        rival.exec("ROLLBACK");
        rival.close();
      }
    },
    180_000,
  );
});
