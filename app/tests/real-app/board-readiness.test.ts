import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

// Startup declarations are resolved by the real app, never patched in its page.
const BASE = process.env.HYLLA_REALAPP_WEBDRIVER;
const PORT = Number(process.env.HYLLA_REALAPP_EMBED_PORT);
const JOB = process.env.HYLLA_READINESS_JOB;
const PHASE = process.env.HYLLA_READINESS_PHASE;
const STATE = process.env.HYLLA_READINESS_STATE;
const MODEL = "embed_readiness";
const PROVIDER = "readiness_loopback";
const WORD = "readinesskestrel";
const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../..",
);
const require = createRequire(import.meta.url);
const tid = (name: string) => `[data-testid="${name}"]`;

describe.skipIf(BASE === undefined)(
  "board readiness through native IPC",
  () => {
    let wd: WebDriver;
    let server: Server;
    let evidence: string;
    let fixture: string;
    let calls = 0;
    let down = false;

    async function ok(command: string, args: Record<string, unknown> = {}) {
      const reply = await wd.invoke(command, args);
      if (!("ok" in reply))
        throw new Error(`${command}: ${JSON.stringify(reply.err)}`);
      return reply.ok;
    }

    beforeAll(async () => {
      expect(["declare", "enable", "remove", "check"]).toContain(PHASE);
      expect(["missing", "malformed", "valid", "removed"]).toContain(STATE);
      if (PHASE === "enable" || PHASE === "remove")
        expect(["valid", "removed"]).toContain(STATE);
      expect(JOB).toBe("searchmodes");
      expect(Number.isInteger(PORT) && PORT > 0 && PORT < 65536).toBe(true);
      const url = new URL(BASE as string);
      expect(url.protocol).toBe("http:");
      expect(url.hostname).toBe("127.0.0.1");
      expect(Number(url.port)).not.toBe(PORT);

      // Reuse the tooling's process/data/slot checks before any native write.
      // This reads ownership, not database contents, and refuses a non-lane app.
      const data = execFileSync(
        "python3",
        [
          "-B",
          "-c",
          "import sys; sys.path.insert(0, '.claude/tools'); import lanes, reap; job, port = sys.argv[1:]; root = reap._root(None); data = lanes._lane_data(job, root); pid = lanes.lane_listener(int(port), data); ids = lanes.lane_identities(job, root, pid); wd = lanes.lane_session(int(port), ids); wd.close(); print(data)",
          JOB as string,
          url.port,
        ],
        { cwd: ROOT, encoding: "utf8", timeout: 30_000 },
      ).trim();
      fixture = path.join(realpathSync(data), "readiness-fixture.json");
      evidence = path.join(realpathSync(data), "readiness-evidence");
      mkdirSync(evidence, { recursive: true });
      expect(realpathSync(evidence)).toBe(
        path.join(realpathSync(data), "readiness-evidence"),
      );

      server = createServer((req, res) => {
        const chunks: Buffer[] = [];
        let bytes = 0;
        req.on("data", (chunk: Buffer) => {
          bytes += chunk.length;
          if (bytes > 4_194_304)
            req.destroy(new Error("fixture request exceeds frame-sized bound"));
          else chunks.push(chunk);
        });
        req.on("error", () => res.destroy());
        req.on("end", () => {
          res.setHeader("content-type", "application/json");
          try {
            if (req.method !== "POST" || req.url !== "/v1/embeddings") {
              res
                .writeHead(404)
                .end(JSON.stringify({ error: { message: "embeddings only" } }));
              return;
            }
            calls++;
            if (down) {
              res.writeHead(503).end(
                JSON.stringify({
                  error: { message: "owned provider unavailable" },
                }),
              );
              return;
            }
            const { input } = JSON.parse(
              Buffer.concat(chunks).toString("utf8"),
            );
            const texts = Array.isArray(input) ? input : [input];
            if (!texts.every((text: unknown) => typeof text === "string"))
              throw new Error("input must be text");
            res.end(
              JSON.stringify({
                object: "list",
                data: texts.map((_: string, index: number) => ({
                  object: "embedding",
                  index,
                  embedding: [1, 1, 0, 0, 0, 0, 0, 0],
                })),
              }),
            );
          } catch (error) {
            res
              .writeHead(400)
              .end(JSON.stringify({ error: { message: String(error) } }));
          }
        });
      });
      server.requestTimeout = 5000;
      await new Promise<void>((resolve, reject) => {
        server.once("error", reject);
        server.listen(PORT, "127.0.0.1", resolve);
      });
      wd = await WebDriver.open(BASE as string);
    }, 60_000);

    afterAll(async () => {
      try {
        await wd?.close();
      } finally {
        if (server?.listening)
          await new Promise<void>((resolve, reject) => {
            server.closeAllConnections();
            server.close((error) => (error ? reject(error) : resolve()));
          });
      }
    });

    it.runIf(PHASE === "declare")(
      "declares only owned provider, model and retained card",
      async () => {
        await ok("hylla_provider_settings_upsert", {
          setting: {
            provider_id: PROVIDER,
            setting: {
              base_url: `http://127.0.0.1:${PORT}/v1`,
              auth_mode: "none",
              timeout_ms: 5000,
              connect_timeout_ms: 2000,
            },
          },
          createOnly: true,
        });
        if (STATE === "valid" || STATE === "removed") {
          await ok("hylla_model_settings_upsert", {
            setting: {
              algo_id: MODEL,
              setting: {
                model: `${PROVIDER}/fixture`,
                embedding_dim: 8,
                max_input_tokens: 1_000_000,
                tokenizer: "cl100k_base",
              },
            },
            createOnly: true,
          });
        }
        const board = (await ok("hylla_kanban_board")) as {
          columns: { name: string }[];
          recipients_default?: string[];
        };
        expect(board.columns.length).toBeGreaterThan(0);
        await ok("hylla_card_create", {
          request: {
            key: WORD,
            title: `Retained ${WORD}`,
            body: `${WORD}\n${"owned fixture text ".repeat(16000)}`,
            column: board.columns[0].name,
            to: board.recipients_default ?? [],
          },
        });
        // The stopped-app helper accepts only data explicitly prepared by this test.
        writeFileSync(
          fixture,
          JSON.stringify({ job: JOB, model: MODEL, card: WORD, state: STATE }),
          { flag: "wx" },
        );
        console.info("readiness declaration", {
          model: MODEL,
          provider: PROVIDER,
          state: STATE,
          fixture,
        });
      },
      60_000,
    );

    it.runIf(PHASE === "enable")(
      "enables the startup-resolved fixture model",
      async () => {
        await ok("hylla_board_search_settings_set", {
          settings: {
            embeddings: true,
            embedding_model: MODEL,
            similarity_threshold: 0.9,
            keyword_weight: 1,
            vector_weight: 1,
          },
        });
      },
      60_000,
    );

    it.runIf(PHASE === "remove")(
      "removes only its own valid model declaration",
      async () => {
        expect(await ok("hylla_model_settings_delete", { algoId: MODEL })).toBe(
          true,
        );
      },
    );

    async function openSearch() {
      if (!(await wd.find("[data-board-page]")))
        await wd.click(await wd.hyllaTab("Board"));
      const back = await wd.find(tid("kanban-card-back"));
      if (back) await wd.click(back);
      await wd.until("search field or its open button", async () => {
        if (await wd.find(tid("kanban-search"))) return true;
        const open = await wd.find(tid("kanban-search-open"));
        if (open) await wd.click(open);
        return null;
      });
    }
    async function openOptions() {
      const trigger = await wd.until("sort and filter trigger", () =>
        wd.find(tid("kanban-filters-toggle")),
      );
      if (!(await wd.find(tid("kanban-options-dialog"))))
        await wd.click(trigger);
      expect(
        await wd.run(
          `const dialog = document.querySelector(arguments[0]);
          const text = (attr) => document.getElementById(dialog.getAttribute(attr))?.textContent.trim();
          return {role: dialog.getAttribute('role'), modal: dialog.getAttribute('aria-modal'),
            title: text('aria-labelledby'), description: text('aria-describedby')};`,
          tid("kanban-options-dialog"),
        ),
      ).toEqual({
        role: "dialog",
        modal: "true",
        title: "Sort and filter",
        description:
          "Choose how to search, order and narrow the cards. Changes apply as you choose.",
      });
    }
    async function closeOptions() {
      await wd.nativeInput(path.join(evidence, `${STATE}-escape-input.json`), {
        kind: "key",
        chars: "\u001b",
        key_code: 53,
        window: "main",
      });
      await wd.until(
        "dialog closes and returns focus to its trigger",
        async () =>
          (await wd.run<boolean>(
            `return !document.querySelector(arguments[0]) &&
          document.activeElement === document.querySelector(arguments[1]);`,
            tid("kanban-options-dialog"),
            tid("kanban-filters-toggle"),
          ))
            ? true
            : null,
      );
    }
    async function field() {
      return wd.until("search field", () => wd.find(tid("kanban-search")));
    }
    async function retained() {
      await wd.until("retained keyword card", async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll('[data-column] [data-board-card-id]')].some(e => e.textContent.includes(arguments[0]));`,
          WORD,
        ))
          ? true
          : null,
      );
    }
    async function capture(name: string) {
      writeFileSync(
        path.join(evidence, `${STATE}-${name}.png`),
        await wd.screenshot(),
      );
      await wd.run(
        readFileSync(require.resolve("axe-core/axe.min.js"), "utf8"),
      );
      const violations = await wd.runAsync<unknown[]>(
        `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector('[data-testid="kanban-options-dialog"]') ?? document.querySelector('[data-testid="kanban-finder"]'),
         {runOnly: ['wcag2a','wcag2aa','wcag21aa','wcag22aa']})
         .then(r => done(r.violations)).catch(e => done([{error: String(e)}]));`,
      );
      writeFileSync(
        path.join(evidence, `${STATE}-${name}-axe.json`),
        JSON.stringify(violations, null, 2),
      );
      expect(violations).toEqual([]);
    }

    it.runIf(PHASE === "check")(
      "keeps keyword search and exact native mode offers across keyboard, reopen and startup",
      async () => {
        const valid = STATE === "valid";
        const expected = valid ? ["keyword", "vector", "mixed"] : ["keyword"];
        const settings = (await ok("hylla_board_search_settings_get")) as {
          embeddings: boolean;
          embedding_model: string;
        };
        expect(settings.embeddings).toBe(true);
        expect(settings.embedding_model).toBe(MODEL);
        const answer = (await ok("hylla_board_search", {
          request: { query: WORD, mode: "keyword", every_word: true },
        })) as {
          modes: string[];
          cards: { key: string; id: string }[];
        };
        expect(answer.modes).toEqual(expected);
        expect(answer.cards.map((card) => card.key)).toContain(WORD);

        type Tuning = { reply_part_bytes: number; max_frame_bytes: number };
        const link = (await ok("remote_link_settings_show")) as {
          settings: { tuning: Tuning } | null;
          unreadable: string | null;
          shipped: { tuning: Tuning };
        };
        expect(link.unreadable).toBeNull();
        const tuning = (link.settings ?? link.shipped).tuning;
        const hit = answer.cards.find((card) => card.key === WORD);
        if (hit === undefined)
          throw new Error("retained keyword card is missing");
        const card = (await ok("hylla_kanban_card", { cardId: hit.id })) as {
          free_card: { body: string } | null;
        };
        expect(card.free_card?.body).toBe(
          `${WORD}\n${"owned fixture text ".repeat(16000)}`,
        );
        const cardBytes = Buffer.byteLength(JSON.stringify(card), "utf8");
        expect(tuning.reply_part_bytes).toBe(262144);
        expect(tuning.max_frame_bytes).toBe(4194304);
        expect(cardBytes).toBeGreaterThan(tuning.reply_part_bytes);
        expect(cardBytes).toBeLessThan(tuning.max_frame_bytes);
        writeFileSync(
          path.join(evidence, `${STATE}-native.json`),
          JSON.stringify(
            {
              state: STATE,
              modes: answer.modes,
              tuning,
              cardBytes,
              payload: "hylla_kanban_card",
              transport:
                "desktop native IPC; NOT remote chunk/reassembly proof",
            },
            null,
            2,
          ),
        );

        await openSearch();
        const box = await field();
        await wd.click(box);
        expect(
          await wd.run(
            `return document.activeElement?.getAttribute('data-testid')`,
          ),
        ).toBe("kanban-search");
        await wd.clear(box);
        await wd.type(box, WORD);
        await retained();
        await openOptions();
        if (valid) {
          const mode = await wd.until("ready mode picker", () =>
            wd.find(tid("kanban-search-mode")),
          );
          await wd.click(mode);
          await wd.press("");
          expect(
            await wd.run(
              `return [...document.querySelectorAll('[role="option"]')].map(e => e.textContent.trim())`,
            ),
          ).toEqual(["Words", "Meaning", "Words and meaning"]);
          await wd.press("");
          expect(
            await wd.run(
              `return document.activeElement?.getAttribute('data-testid')`,
            ),
          ).toBe("kanban-search-mode");
          for (const mode of ["vector", "mixed"]) {
            await wd.until(`${mode} answers on the real host`, async () => {
              const reply = await wd.invoke("hylla_board_search", {
                request: { query: WORD, mode },
              });
              if ("err" in reply) {
                const failure = reply.err as { refusal?: string };
                if (failure.refusal === "getting_ready") return null;
                throw new Error(JSON.stringify(reply.err));
              }
              const found = reply.ok as {
                modes: string[];
                cards: { key: string }[];
              };
              expect(found.modes).toEqual(expected);
              expect(found.cards.map((card) => card.key)).toContain(WORD);
              return true;
            });
          }
        } else {
          expect(await wd.find(tid("kanban-search-mode"))).toBeNull();
          for (const mode of ["vector", "mixed"]) {
            const refused = await wd.invoke("hylla_board_search", {
              request: { query: WORD, mode },
            });
            expect(refused).toHaveProperty("err");
          }
        }
        await closeOptions();
        expect(
          await wd.run(
            `return document.querySelector(arguments[0]).getAttribute('aria-label');`,
            tid("kanban-finder"),
          ),
        ).toBe("Find cards");
        expect(
          await wd.run(
            `return document.querySelector(arguments[0]).getAttribute('aria-label');`,
            tid("kanban-search"),
          ),
        ).toBe("Search cards");
        await capture("words");
        await wd.click(await field());
        await wd.press("");
        expect(
          await wd.run(
            `return document.querySelector(arguments[0]).value`,
            tid("kanban-search"),
          ),
        ).toBe("");
        await wd.type(await field(), WORD);
        await retained();
        const close = await wd.find(tid("kanban-search-close"));
        if (close) {
          await wd.click(close);
          await wd.click(
            await wd.until("reopen search", () =>
              wd.find(tid("kanban-search-open")),
            ),
          );
          expect(
            await wd.run(
              `return document.activeElement?.getAttribute('data-testid')`,
            ),
          ).toBe("kanban-search");
          await wd.type(await field(), WORD);
          await retained();
        }
        await capture("reopened");
        expect(
          valid || calls === 0,
          "unavailable startup model must not call a provider",
        ).toBe(true);
      },
      120_000,
    );

    it.runIf(PHASE === "check" && STATE === "valid")(
      "says a provider failure visibly and retains the keyword card",
      async () => {
        down = true;
        try {
          await openSearch();
          await openOptions();
          const mode = await wd.until("mode picker", () =>
            wd.find(tid("kanban-search-mode")),
          );
          await wd.click(mode);
          // Select by the visible label, without replacing invoke or the client.
          await wd.run(
            `const e = [...document.querySelectorAll('[role="option"]')].find(e => e.textContent.trim() === 'Meaning'); e?.setAttribute('data-readiness-meaning', '');`,
          );
          await wd.click(
            await wd.until("Meaning option", () =>
              wd.find("[data-readiness-meaning]"),
            ),
          );
          expect(
            await wd.run(
              `return document.activeElement?.getAttribute('data-testid')`,
            ),
          ).toBe("kanban-search-mode");
          const options = tid("kanban-options-dialog");
          await capture("options");
          for (const name of [
            "kanban-sort",
            "kanban-filter-column",
            "kanban-filter-author",
            "kanban-filter-waiting",
            "kanban-filter-files",
            "kanban-filter-unreceived",
          ]) {
            await wd.run(`
              const events = [];
              const listen = (event) => events.push({
                type: event.type, key: event.key, trusted: event.isTrusted,
                prevented: event.defaultPrevented,
                target: event.target?.getAttribute?.('data-testid') ?? null,
              });
              window.__readinessKeyboard = {events, listen};
              for (const type of ['keydown', 'keyup', 'focusin'])
                document.addEventListener(type, listen);
            `);
            let native: Record<string, unknown> | null = null;
            try {
              native = await wd.nativeInput(
                path.join(evidence, `${STATE}-tab-input.json`),
                { kind: "key", chars: "\t", key_code: 48, window: "main" },
              );
            } finally {
              const diagnostic = await wd.run(
                `
                const {events, listen} = window.__readinessKeyboard;
                for (const type of ['keydown', 'keyup', 'focusin'])
                  document.removeEventListener(type, listen);
                delete window.__readinessKeyboard;
                const control = document.querySelector(arguments[0]);
                const scroll = document.querySelector(arguments[1]);
                const rect = (element) => element?.getBoundingClientRect().toJSON();
                return {
                  events, pageFocused: document.hasFocus(),
                  active: document.activeElement?.getAttribute('data-testid'),
                  expected: {rect: rect(control), tabIndex: control?.tabIndex,
                    disabled: control?.disabled},
                  scroll: {rect: rect(scroll), top: scroll?.scrollTop,
                    height: scroll?.clientHeight, total: scroll?.scrollHeight},
                  openSelects: document.querySelectorAll('[data-slot="select-content"][data-state="open"]').length,
                };
              `,
                tid(name),
                options,
              );
              writeFileSync(
                path.join(evidence, `${STATE}-tab-${name}.json`),
                JSON.stringify({ native, diagnostic }, null, 2),
              );
            }
            await wd.until(
              `${name} is focused and scrolled into view`,
              async () =>
                (await wd.run<boolean>(
                  `const control = document.querySelector(arguments[0]);
                 const scroll = document.querySelector(arguments[1]);
                 if (!control || !scroll || document.activeElement !== control) return false;
                 const c = control.getBoundingClientRect(), s = scroll.getBoundingClientRect();
                 if (c.width <= 0 || c.height <= 0 || c.top < Math.max(0, s.top) || c.bottom > Math.min(innerHeight, s.bottom) || c.left < Math.max(0, s.left) || c.right > Math.min(innerWidth, s.right)) return false;
                 const front = document.elementFromPoint(c.left + c.width / 2, c.top + c.height / 2);
                 return front !== null && control.contains(front);`,
                  tid(name),
                  options,
                ))
                  ? true
                  : null,
            );
          }
          await wd.nativeInput(path.join(evidence, `${STATE}-tab-close.json`), {
            kind: "key",
            chars: "\t",
            key_code: 48,
            window: "main",
          });
          expect(
            await wd.run(
              `return document.activeElement?.closest('[data-slot="dialog-close"]') !== null;`,
            ),
          ).toBe(true);
          await wd.nativeInput(path.join(evidence, `${STATE}-tab-wrap.json`), {
            kind: "key",
            chars: "\t",
            key_code: 48,
            window: "main",
          });
          expect(
            await wd.run(
              `return document.activeElement?.getAttribute('data-testid');`,
            ),
          ).toBe("kanban-search-mode");
          await closeOptions();
          await wd.click(await field());
          await wd.clear(await field());
          await wd.type(await field(), WORD);
          await retained();
          await wd.until("visible failure role", () =>
            wd.find(
              '[data-testid="kanban-search-error"][role="alert"][data-tone="error"], [data-testid="kanban-search-meaning-failed"][role="alert"][data-tone="error"]',
            ),
          );
          await capture("provider-error");
          const visible =
            await wd.run<boolean>(`const alert = document.querySelector('[data-testid="kanban-search-error"][role="alert"][data-tone="error"], [data-testid="kanban-search-meaning-failed"][role="alert"][data-tone="error"]');
            const panel = alert?.closest('[data-board-page]');
            if (!alert || !panel) return false;
            const a = alert.getBoundingClientRect(), p = panel.getBoundingClientRect();
            const left = Math.max(0, p.left), top = Math.max(0, p.top);
            const right = Math.min(innerWidth, p.right), bottom = Math.min(innerHeight, p.bottom);
            if (a.width <= 0 || a.height <= 0 || a.left < left || a.top < top || a.right > right || a.bottom > bottom) return false;
            const front = document.elementFromPoint(a.left + a.width / 2, a.top + a.height / 2);
            return front !== null && alert.contains(front);`);
          expect(
            visible,
            "provider error must be in view within the board panel",
          ).toBe(true);
        } finally {
          down = false;
        }
      },
      120_000,
    );
  },
);
