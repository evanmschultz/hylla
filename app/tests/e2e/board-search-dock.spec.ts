import { type ChildProcess, spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { createServer as createNetServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, type Page, test } from "@playwright/test";
import { DEVSERVER, pinnedBinary } from "../e2e-bins";
import { backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import embeddingDeclaration from "./fixtures/embedding-declaration.json" with {
  type: "json",
};

/**
 * The search's notices on the REAL board page, against a real devserver whose
 * meaning model is down (finding R15): the board's own layout, not a mount.
 *
 * - Every card shown can be scrolled clear of the notices, which lie over the
 *   board's foot out of its flow.
 * - At rest the notices never lie over the search's options or the count.
 * - A search the model failed is said in plain words, the provider's own
 *   under "More".
 * - Nothing asks the model again by itself once a search failed.
 *
 * The run's shared devserver ships meaning search off and other specs read
 * that, so this spec starts its own: the run's pinned devserver binary, its
 * own data dir, and a loopback embeddings route it can take down. The page is
 * the run's own Vite page; its requests to the shared devserver are carried
 * to this one unchanged.
 */

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");

/** The sizes judged: a side panel, a small window, a phone. */
const SIZES = [
  { name: "side panel 800x600", width: 800, height: 600 },
  { name: "small 520x420", width: 520, height: 420 },
  { name: "phone 375x667", width: 375, height: 667 },
] as const;

/** One card holds this word; the search for it shows that card alone. */
const ONE = "kestrel";
/** Many cards hold this word, so the board scrolls under the notices. */
const MANY = "heron";
const MANY_CARDS = 7;

const DIM = Number(
  embeddingDeclaration.HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM,
);

async function freePort(): Promise<number> {
  return new Promise((done, fail) => {
    const s = createNetServer();
    s.once("error", fail);
    s.listen(0, "127.0.0.1", () => {
      const at = s.address();
      if (at === null || typeof at === "string") {
        s.close();
        fail(new Error("no port"));
        return;
      }
      s.close(() => done(at.port));
    });
  });
}

/** A loopback embeddings route that answers until it is taken down. */
interface Model {
  base: string;
  down: boolean;
  /** Embedding requests it has had. */
  asked: number;
  close: () => Promise<void>;
}

async function startModel(): Promise<Model> {
  const model = { down: false, asked: 0 } as Model;
  const server: Server = createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (c: Buffer) => chunks.push(c));
    req.on("end", () => {
      const reply = (status: number, body: unknown) => {
        const text = JSON.stringify(body);
        res.writeHead(status, { "content-type": "application/json" });
        res.end(text);
      };
      if (req.method !== "POST" || req.url !== "/v1/embeddings") {
        reply(404, { error: { message: "POST /v1/embeddings only" } });
        return;
      }
      model.asked += 1;
      if (model.down) {
        reply(503, { error: { message: "the embedding service is down" } });
        return;
      }
      const input = (
        JSON.parse(Buffer.concat(chunks).toString("utf8")) as {
          input: string | string[];
        }
      ).input;
      const count = Array.isArray(input) ? input.length : 1;
      reply(200, {
        object: "list",
        data: Array.from({ length: count }, () => ({
          object: "embedding",
          embedding: new Array(DIM).fill(0.5),
        })),
      });
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const at = server.address();
  if (at === null || typeof at === "string") throw new Error("no address");
  model.base = `http://127.0.0.1:${at.port}/v1`;
  model.close = () =>
    new Promise((done) => {
      server.closeAllConnections();
      server.close(() => done());
    });
  return model;
}

/** The run's devserver binary on a data dir and port of its own. */
interface Backend {
  origin: string;
  dir: string;
  stop: () => Promise<void>;
}

async function startBackend(model: Model): Promise<Backend> {
  const dir = await mkdtemp(join(tmpdir(), "hylla-dock-"));
  const seed = join(dir, "board.json");
  const card = (key: string, title: string) => ({
    key,
    title,
    column: "backlog",
    body: `Seeded for the search notices: ${title}.`,
    questions: [],
  });
  await writeFile(
    seed,
    JSON.stringify({
      author: "e2e-orchestrator",
      honesty: "declared test cards; no agent wrote them",
      cards: [
        card("dock-one", `A ${ONE} over the field`),
        ...Array.from({ length: MANY_CARDS }, (_, i) =>
          card(`dock-many-${i}`, `The ${MANY} count, part ${i + 1}`),
        ),
        ...Array.from({ length: 4 }, (_, i) =>
          card(`dock-other-${i}`, `Fern survey ${i + 1}`),
        ),
      ],
    }),
  );
  const port = await freePort();
  const vite = process.env.HYLLA_E2E_VITE_ORIGIN ?? "http://localhost:1420";
  const origins = [vite, vite.replace("localhost", "127.0.0.1")].flatMap(
    (o) => ["--allow-origin", o],
  );
  let log = "";
  const child: ChildProcess = spawn(
    pinnedBinary(DEVSERVER),
    [
      "--seed-board",
      seed,
      "--settings-db",
      join(dir, "settings.db"),
      "--work-db",
      join(dir, "work.db"),
      ...origins,
    ],
    {
      cwd: REPO_ROOT,
      env: {
        ...process.env,
        ...embeddingDeclaration,
        HYLLA_PROVIDERS__FIXTURE__BASE_URL: model.base,
        // Short, so a model that is down is said at once.
        HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS: "3000",
        HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS: "1000",
        HYLLA_FE_API_ADDR: `127.0.0.1:${port}`,
        HYLLA_DATA_DIR: dir,
        HYLLA_SETTINGS_DB: join(dir, "settings.db"),
        HYLLA_WORK_DB: join(dir, "work.db"),
      },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  child.stdout?.on("data", (c) => {
    log = `${log}${String(c)}`.slice(-16_384);
  });
  child.stderr?.on("data", (c) => {
    log = `${log}${String(c)}`.slice(-16_384);
  });
  const origin = `http://127.0.0.1:${port}`;
  const stop = async () => {
    if (child.exitCode === null && child.signalCode === null) {
      const gone = new Promise((done) => child.once("exit", done));
      child.kill("SIGTERM");
      await Promise.race([gone, new Promise((d) => setTimeout(d, 5_000))]);
      if (child.exitCode === null && child.signalCode === null)
        child.kill("SIGKILL");
    }
    await rm(dir, { recursive: true, force: true });
  };
  const deadline = Date.now() + 60_000;
  for (;;) {
    if (child.exitCode !== null || child.signalCode !== null) {
      await stop();
      throw new Error(`the devserver exited before it answered:\n${log}`);
    }
    const ok = await fetch(`${origin}/board_search_settings`, {
      signal: AbortSignal.timeout(500),
    }).then(
      (r) => r.ok,
      () => false,
    );
    if (ok) break;
    if (Date.now() > deadline) {
      await stop();
      throw new Error(`the devserver did not answer in 60 s:\n${log}`);
    }
    await new Promise((d) => setTimeout(d, 100));
  }
  // Meaning on, as Settings turns it on, with the model up.
  const on = await fetch(`${origin}/board_search_settings`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      embeddings: true,
      embedding_model: "embed_content",
      similarity_threshold: 0.1,
      keyword_weight: 1,
      vector_weight: 1,
    }),
  });
  if (!on.ok) {
    const said = await on.text();
    await stop();
    throw new Error(`meaning search was not turned on: ${said}\n${log}`);
  }
  return { origin, dir, stop };
}

/** The page's requests to the run's devserver go to `backend`, unchanged. */
async function carryTo(page: Page, backend: Backend): Promise<void> {
  await page.route(backendRoute(), async (route) => {
    const from = new URL(route.request().url());
    const to = `${backend.origin}${from.pathname}${from.search}`;
    const response = await route.fetch({ url: to });
    await route.fulfill({ response });
  });
}

/** Opens the board's search, by meaning, and types `words`. */
async function searchByMeaning(page: Page, words: string): Promise<void> {
  await page.goto("/kanban.html");
  const open = page.getByTestId("kanban-search-open");
  await expect(open).toBeVisible({ timeout: 30_000 });
  await open.click();
  await page.getByTestId("kanban-filters-toggle").click();
  const mode = page.getByTestId("kanban-search-mode");
  await expect(mode).toBeVisible({ timeout: 15_000 });
  await mode.click();
  await page.getByRole("option", { name: "Meaning", exact: true }).click();
  await expect(mode).toContainText("Meaning");
  // Folded again, as the person leaves it.
  await page.getByTestId("kanban-filters-toggle").click();
  await page.getByTestId("kanban-search").fill(words);
}

/** Where `testid` is on screen; throws if it is not drawn. */
async function box(page: Page, testid: string) {
  const at = await page.getByTestId(testid).boundingBox();
  if (at === null) throw new Error(`${testid} is not drawn`);
  return at;
}

/**
 * Each card shown, scrolled as far as it needs to clear the notices: what is
 * still under them, or above the board's held header, then.
 */
async function cardsLeftUnder(page: Page): Promise<string[]> {
  return page.evaluate(async () => {
    const SLACK = 0.5;
    const frame = () =>
      new Promise((done) => requestAnimationFrame(() => done(null)));
    const dock = document.querySelector(
      '[data-testid="kanban-search-notices"]',
    );
    const header = document.querySelector("[data-board-header]");
    if (dock === null || header === null) return ["no notices or no header"];
    const under: string[] = [];
    const cards = [
      ...document.querySelectorAll<HTMLElement>(
        "[data-column] [data-board-card-id]",
      ),
    ];
    if (cards.length === 0) return ["no card is shown"];
    for (const card of cards) {
      const name = card.getAttribute("data-board-card-id") ?? "?";
      // From the top, then down by what the card needs.
      window.scrollTo(0, 0);
      await frame();
      const need =
        card.getBoundingClientRect().bottom - dock.getBoundingClientRect().top;
      if (need > 0) window.scrollBy(0, need + 1);
      await frame();
      const c = card.getBoundingClientRect();
      const d = dock.getBoundingClientRect();
      const h = header.getBoundingClientRect();
      const held = header.hasAttribute("data-sticky");
      if (c.bottom > d.top + SLACK)
        under.push(
          `${name}: its foot ${Math.round(c.bottom)} is under the notices at ${Math.round(d.top)} (scrolled ${Math.round(window.scrollY)} of ${document.documentElement.scrollHeight - innerHeight})`,
        );
      else if (held && c.top < h.bottom - SLACK && c.height < d.top - h.bottom)
        under.push(
          `${name}: its top ${Math.round(c.top)} is under the header at ${Math.round(h.bottom)}`,
        );
    }
    window.scrollTo(0, 0);
    await frame();
    return under;
  });
}

test.describe("the search's notices on the real board page", () => {
  let model: Model;
  let backend: Backend;

  test.beforeAll(async () => {
    test.skip(
      test.info().project.name !== "desktop-1280x800",
      "one devserver of its own; the sizes are set in the test",
    );
    test.setTimeout(120_000);
    model = await startModel();
    backend = await startBackend(model);
  });

  test.afterAll(async () => {
    await backend?.stop();
    await model?.close();
  });

  test("never hide a card or the search's options, say the model's failure plainly, and ask it nothing more", async ({
    page,
  }, testInfo) => {
    test.setTimeout(240_000);
    const errors = collectBrowserErrors(page);
    await carryTo(page, backend);
    model.down = true;
    const found: string[] = [];
    for (const size of SIZES) {
      await page.setViewportSize({ width: size.width, height: size.height });
      for (const [words, shown] of [
        [ONE, 1],
        [MANY, MANY_CARDS],
      ] as const) {
        const at = `${size.name}, "${words}"`;
        await searchByMeaning(page, words);
        const alert = page.getByTestId("kanban-search-error");
        await expect(alert, at).toBeVisible({ timeout: 20_000 });
        await expect(
          page.locator("[data-column] [data-board-card-id]"),
          at,
        ).toHaveCount(shown);

        // Plain words; the provider's own only on asking.
        await expect(alert.locator("p").first()).toHaveText(
          "The search could not finish. Cards that hold your words still show.",
        );
        await expect(page.getByTestId("kanban-search-error-why")).toHaveText(
          "Why: The meaning model did not answer, or could not be used.",
        );
        await expect(alert.getByText(/503|down/)).toBeHidden();
        await expect(
          alert.getByRole("button", { name: "Show more" }),
        ).toHaveAttribute("aria-expanded", "false");
        await expect(
          page.getByTestId("kanban-search-getting-ready"),
        ).toHaveText("");

        /** At rest, under the search's options and the count. */
        const atRest = async (how: string) => {
          await page.evaluate(() => window.scrollTo(0, 0));
          const dock = await box(page, "kanban-search-notices");
          for (const id of ["kanban-filters-toggle", "kanban-shown"]) {
            const over = await box(page, id);
            if (dock.y < over.y + over.height - 0.5)
              found.push(
                `${at}, ${how}: the notices at ${Math.round(dock.y)} lie over ${id}, whose foot is at ${Math.round(over.y + over.height)}`,
              );
          }
          await page.screenshot({
            path: testInfo.outputPath(
              `dock-rest-${size.width}x${size.height}-${words}-${how}.png`,
            ),
          });
        };
        await atRest("folded");

        // Every card shown can be scrolled clear of them.
        for (const left of await cardsLeftUnder(page))
          found.push(`${at}, folded: ${left}`);

        // The provider's words asked for: taller, and still clear.
        await alert.getByRole("button", { name: "Show more" }).click();
        await expect(alert.getByText(/503|down/)).toBeVisible();
        await atRest("more");
        for (const left of await cardsLeftUnder(page))
          found.push(`${at}, more: ${left}`);
        await alert.getByRole("button", { name: "Hide more" }).click();

        // The search's options open: the header is tallest.
        await page.getByTestId("kanban-filters-toggle").click();
        await expect(page.getByTestId("kanban-sort")).toBeVisible();
        await atRest("options-open");
        for (const left of await cardsLeftUnder(page))
          found.push(`${at}, options open: ${left}`);
        // Both: the tallest header under the tallest notice.
        await alert.getByRole("button", { name: "Show more" }).click();
        await expect(alert.getByText(/503|down/)).toBeVisible();
        await atRest("options-open-more");
        for (const left of await cardsLeftUnder(page))
          found.push(`${at}, options open, more: ${left}`);
        await alert.getByRole("button", { name: "Hide more" }).click();
        await page.getByTestId("kanban-filters-toggle").click();

        if (words === MANY) {
          await page.evaluate(() =>
            window.scrollTo(0, document.documentElement.scrollHeight),
          );
          await page.screenshot({
            path: testInfo.outputPath(
              `dock-end-${size.width}x${size.height}-${words}.png`,
            ),
          });
          await page.evaluate(() => window.scrollTo(0, 0));
        }
      }
    }

    // Failed, nothing asks the model again by itself.
    const asked = model.asked;
    await page.waitForTimeout(10_000);
    expect(
      model.asked - asked,
      "requests to the model that is down, 10 s after the search failed",
    ).toBe(0);

    expect(found, "hidden by the notices").toEqual([]);
    // Each failed search is a failed request the browser logs; nothing else.
    expect(
      errors.filter((e) => !/status of 5\d\d/.test(e)),
      errors.join("\n"),
    ).toEqual([]);
  });
});
