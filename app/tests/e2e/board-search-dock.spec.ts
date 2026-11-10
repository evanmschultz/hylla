import { type ChildProcess, spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { createServer as createNetServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { DEVSERVER, pinnedBinary } from "../e2e-bins";
import { backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { openPinnedBox } from "./card-box";
import { ownedWorkWrite } from "./work-writes";
import embeddingDeclaration from "./fixtures/embedding-declaration.json" with {
  type: "json",
};
import { expect, type Page, test } from "./protocol-capture";

/**
 * The search's line on the REAL board page, against a real devserver whose
 * meaning model goes down and comes back: the board's own layout, not a
 * mount.
 *
 * - A card's place never changes while the line's news comes and goes, the
 *   words emptied and typed again between.
 * - No card is ever covered, and the line's words are whole on one line.
 * - A search the model failed is said short on the line; Details opens the
 *   plain words, why, and the provider's own under "More". Escape gives
 *   focus back to Details.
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

/**
 * One card holds this word; the search for it shows that card alone, by
 * words and by meaning alike, so its place is the line's doing only.
 */
const ONE = "kestrel";
/** Other cards, so the board is not one card. */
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
      // Near the search for ONE only where ONE is in the text: the meaning
      // answer is the same one card the words find.
      const texts = Array.isArray(input) ? input : [input];
      reply(200, {
        object: "list",
        data: texts.map((text, index) => ({
          object: "embedding",
          index,
          embedding: Array.from({ length: DIM }, (_, i) =>
            i === 0
              ? text.toLowerCase().includes(ONE)
                ? 1
                : 0
              : i === 1
                ? 1
                : 0,
          ),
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
      // Only a card holding ONE is this near the search for it.
      similarity_threshold: 0.9,
      keyword_weight: 1,
      vector_weight: 1,
      search_deadline_ms: 10_000,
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

/** Empties the search box and types `words` again, key by key. */
async function retype(page: Page, words: string): Promise<void> {
  const field = page.getByTestId("kanban-search");
  await field.fill("");
  await field.pressSequentially(words);
}

/**
 * Where the one card shown sits, the line's box, and what is wrong with
 * either: a card covered at its middle, or the line's words on more than one
 * line or outside it.
 */
async function look(page: Page) {
  return page.evaluate(() => {
    const SLACK = 0.5;
    window.scrollTo(0, 0);
    const wrong: string[] = [];
    const cards = [
      ...document.querySelectorAll<HTMLElement>(
        "[data-column] [data-board-card-id]",
      ),
    ];
    const line = document.querySelector('[data-testid="kanban-search-line"]');
    if (line === null) return { card: null, line: null, wrong: ["no line"] };
    const l = line.getBoundingClientRect();
    for (const card of cards) {
      const r = card.getBoundingClientRect();
      const at = document.elementFromPoint(
        r.left + r.width / 2,
        Math.min(r.top + r.height / 2, innerHeight - 1),
      );
      if (at !== null && !card.contains(at))
        wrong.push(
          `${card.getAttribute("data-board-card-id")} is covered by ${at.outerHTML.slice(0, 80)}`,
        );
      if (r.top < l.bottom - SLACK && r.bottom > l.top + SLACK)
        wrong.push(`${card.getAttribute("data-board-card-id")} meets the line`);
    }
    const walk = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    for (let t = walk.nextNode(); t !== null; t = walk.nextNode()) {
      const words = (t.textContent ?? "").trim();
      if (words === "") continue;
      const range = document.createRange();
      range.selectNodeContents(t);
      const rects = [...range.getClientRects()].filter((r) => r.width > 0);
      if (new Set(rects.map((r) => Math.round(r.top))).size > 1)
        wrong.push(`"${words}" takes more than one line`);
      for (const r of rects)
        if (
          r.left < l.left - SLACK ||
          r.right > l.right + SLACK ||
          r.top < l.top - SLACK ||
          r.bottom > l.bottom + SLACK ||
          r.right > innerWidth + SLACK
        )
          wrong.push(`"${words}" is outside the line or the view`);
    }
    const first = cards[0]?.getBoundingClientRect();
    return {
      card:
        first === undefined
          ? null
          : [Math.round(first.x), Math.round(first.y)].join(","),
      line: [l.x, l.y, l.width, l.height].map(Math.round).join(","),
      wrong,
    };
  });
}

test.describe("the search's line on the real board page", () => {
  let model: Model;
  let backend: Backend;

  test.beforeAll(async () => {
    // Chromium, and WebKit, the engine the desktop app and the phone draw with.
    test.skip(
      !["desktop-1280x800", "webkit-1280x800"].includes(
        test.info().project.name,
      ),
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

  test("a generated question's failed embedding is a persisted app warning", async ({
    page,
  }, testInfo) => {
    model.down = false;
    const owned = { dataDir: backend.dir, providerBase: model.base };
    const card = (await ownedWorkWrite(
      "hylla_card_create",
      {
        card_id: "generated-warning",
        author: "e2e-orchestrator",
        title: "Generated warning choice",
        body: "Keep the generated question.",
        column: "backlog",
      },
      owned,
    )) as { node_id: string; embedding: { node_id: string; failure: unknown } };
    expect(card.embedding.node_id).toBe(card.node_id);
    expect([null, { kind: "pending" }]).toContainEqual(card.embedding.failure);
    await expect
      .poll(async () => {
        const admitted = await page.request.get(
          `${backend.origin}/kanban_card`,
          {
            params: { id: card.node_id },
          },
        );
        expect(admitted.ok(), await admitted.text()).toBe(true);
        const saved = (await admitted.json()) as {
          free_card: { id: string };
          embedding_warnings?: { node_id: string }[];
        };
        expect(saved.free_card.id).toBe(card.node_id);
        return saved.embedding_warnings?.find(
          (report) => report.node_id === card.node_id,
        );
      })
      .toBeUndefined();
    model.down = true;
    const moved = (await ownedWorkWrite(
      "hylla_card_move",
      {
        card_key: "generated-warning",
        author: "e2e-orchestrator",
        column: "waiting_on_human",
      },
      owned,
    )) as { needs_you: { question_id: string; raised: boolean } };
    expect(moved.needs_you.raised).toBe(true);
    await expect
      .poll(async () => {
        const read = await page.request.get(`${backend.origin}/kanban_card`, {
          params: { id: card.node_id },
        });
        expect(read.ok(), await read.text()).toBe(true);
        const saved = (await read.json()) as {
          embedding_warnings?: {
            node_id: string;
            failure: { kind: string; reason?: string };
          }[];
        };
        return saved.embedding_warnings?.find(
          (report) => report.node_id === moved.needs_you.question_id,
        );
      })
      .toMatchObject({
        node_id: moved.needs_you.question_id,
        failure: { kind: "failed", reason: expect.stringMatching(/503|down/) },
      });
    await carryTo(page, backend);
    await page.goto("/kanban.html");
    await page.getByText("Generated warning choice", { exact: true }).click();
    const warning = page
      .getByTestId("kanban-card-detail")
      .getByRole("alert")
      .filter({ hasText: "Saved. Meaning search is not ready" });
    await expect(warning).toBeVisible();
    await expect(warning).toHaveAttribute("data-tone", "error");
    await page.screenshot({
      path: testInfo.outputPath("generated-question-warning.png"),
    });
  });

  test("a failed write stays saved, shows its meaning warning, and search repair clears it", async ({
    page,
  }, testInfo) => {
    await carryTo(page, backend);
    await page.setViewportSize({ width: 375, height: 667 });
    await page.emulateMedia({ colorScheme: "dark" });
    model.down = false;
    await page.goto("/kanban.html");
    await page.getByText(`A ${ONE} over the field`, { exact: true }).click();
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const words = `Saved ${ONE} reply despite the provider failure.`;
    await form.locator("textarea").fill(words);
    model.down = true;
    const asked = model.asked;
    await form
      .getByRole("button", { name: "Send comment", exact: true })
      .click();
    await expect(detail.getByText(words, { exact: true })).toBeVisible();
    await expect.poll(() => model.asked).toBeGreaterThan(asked);
    const warning = detail.getByRole("alert").filter({
      hasText: "Saved. Meaning search is not ready",
    });
    await expect(warning).toBeVisible();
    await expect(warning).toHaveAttribute("data-tone", "error");
    await warning.getByText("Show meaning-search status").click();
    await expect(warning).toContainText(/503|down/);
    await page.screenshot({
      path: testInfo.outputPath("write-saved-warning.png"),
    });

    // A reload must read the saved item and its failure, not a local send result.
    await page.reload();
    await page.getByText(`A ${ONE} over the field`, { exact: true }).click();
    await expect(detail.getByText(words, { exact: true })).toBeVisible();
    await expect(warning).toBeVisible();
    await openPinnedBox(detail);
    const draft = "Unsent second draft survives meaning repair.";
    await form.locator("textarea").fill(draft);
    const disclosure = warning.locator("details");
    const summary = warning.getByText("Show meaning-search status");
    await expect(disclosure).not.toHaveAttribute("open", "");
    await summary.click();
    await expect(disclosure).toHaveAttribute("open", "");
    await summary.click();
    await expect(disclosure).not.toHaveAttribute("open", "");
    await summary.click();
    await expect(form.locator("textarea")).toHaveValue(draft);
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    ).toBe(true);
    await page.screenshot({
      path: testInfo.outputPath("phone-warning-with-unsent-draft.png"),
    });
    // Keep this detail mounted while another caller repairs search. A fresh
    // open could hide a broken embedding-revision notification.
    await detail.evaluate((element) =>
      element.setAttribute("data-held-proof", "yes"),
    );
    model.down = false;
    const repaired = await page.request.post(`${backend.origin}/board_search`, {
      data: { query: ONE, mode: "vector" },
    });
    expect(repaired.ok(), await repaired.text()).toBe(true);
    await expect(detail).toHaveAttribute("data-held-proof", "yes");
    await expect(detail.getByText(words, { exact: true })).toBeVisible();
    await expect(warning).toHaveCount(0);
    await expect(form.locator("textarea")).toHaveValue(draft);
    await expect(detail.getByText(words, { exact: true })).toHaveCount(1);
    await expect(
      detail.locator("[data-entry-id]").filter({ hasText: draft }),
    ).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath("write-warning-repaired.png"),
    });
  });

  test("keep every card in its place and uncovered as the line's news comes and goes, and say the model's failure plainly", async ({
    page,
  }, testInfo) => {
    test.setTimeout(320_000);
    const errors = collectBrowserErrors(page);
    await carryTo(page, backend);
    const found: string[] = [];
    const failed = page.getByTestId("kanban-search-error");
    const status = page.getByTestId("kanban-search-status");
    const shown = page.locator("[data-column] [data-board-card-id]");
    const project = testInfo.project.name;
    // Every size in light, and a phone's in dark too: each page is opened in
    // its mode, not switched to it, so what is drawn is that mode's palette.
    const passes = [
      ...SIZES.map((size) => ({ size, scheme: "light" as const })),
      { size: SIZES[SIZES.length - 1], scheme: "dark" as const },
    ];
    for (const { size, scheme } of passes) {
      await page.setViewportSize({ width: size.width, height: size.height });
      const at = `${size.name}, ${scheme}`;
      const shoot = (name: string) =>
        page.screenshot({
          path: testInfo.outputPath(
            `${name}-${size.width}x${size.height}-${scheme}-${project}.png`,
          ),
        });
      // The model up: an answer, and the line kept, empty.
      model.down = false;
      await page.emulateMedia({ colorScheme: scheme });
      await searchByMeaning(page, ONE);
      const lightness = await page.evaluate(() => {
        const rgb = getComputedStyle(document.body).backgroundColor.match(
          /\d+(\.\d+)?/g,
        );
        return rgb === null
          ? -1
          : (Number(rgb[0]) + Number(rgb[1]) + Number(rgb[2])) / 3;
      });
      if (scheme === "dark")
        expect(lightness, `${at}: drawn dark`).toBeLessThan(80);
      else expect(lightness, `${at}: drawn light`).toBeGreaterThan(170);
      await expect(page.getByTestId("kanban-shown"), at).toHaveText(
        `1 of ${MANY_CARDS + 5} cards`,
        { timeout: 20_000 },
      );
      await expect(status, at).toHaveText("");
      await expect(failed, at).toHaveCount(0);
      await expect(shown, at).toHaveCount(1);
      const before = await look(page);
      found.push(...before.wrong.map((w) => `${at}, answered: ${w}`));
      /** The card and the line are where they were, and all is whole. */
      const still = async (step: string) => {
        const now = await look(page);
        found.push(...now.wrong.map((w) => `${at}, ${step}: ${w}`));
        if (now.card !== before.card || now.line !== before.line)
          found.push(
            `${at}, ${step}: card ${now.card} line ${now.line}, was card ${before.card} line ${before.line}`,
          );
      };

      // The model down; the words emptied and typed again: it fails.
      model.down = true;
      await retype(page, ONE);
      await expect(failed, at).toHaveText("Search failed.", {
        timeout: 20_000,
      });
      await expect(shown, at).toHaveCount(1);
      await still("failed");
      await shoot("line-failed");

      // Details: the plain words, why, and the provider's own on asking.
      const details = page.getByRole("button", { name: "Details" });
      await details.click();
      const dialog = page.getByRole("dialog");
      await expect(dialog).toContainText(
        "The search could not finish. Cards that hold your words still show.",
      );
      await expect(dialog.getByTestId("kanban-search-details-why")).toHaveText(
        "Why: The meaning model did not answer, or could not be used.",
      );
      await expect(dialog.getByText(/503|down/)).toBeHidden();
      await dialog.getByRole("button", { name: "Show more" }).click();
      await expect(dialog.getByText(/503|down/)).toBeVisible();
      await page.evaluate(() =>
        Promise.all(document.getAnimations().map((a) => a.finished)),
      );
      await shoot("line-details");
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      await expect(details, `${at}: focus back on Details`).toBeFocused();
      await still("details closed");

      // The model back; emptied and typed again: the news goes.
      model.down = false;
      await retype(page, ONE);
      await expect(failed, at).toHaveCount(0, { timeout: 20_000 });
      await expect(page.getByTestId("kanban-shown")).toHaveText(
        `1 of ${MANY_CARDS + 5} cards`,
      );
      await still("answered again");
      // And down again, once more.
      model.down = true;
      await retype(page, ONE);
      await expect(failed, at).toHaveText("Search failed.", {
        timeout: 20_000,
      });
      await still("failed again");
    }

    // Failed, nothing asks the model again by itself.
    const asked = model.asked;
    await page.waitForTimeout(10_000);
    expect(
      model.asked - asked,
      "requests to the model that is down, 10 s after the search failed",
    ).toBe(0);

    expect(found, "moved, covered or cut").toEqual([]);
    // Each failed search is a failed request the browser logs; nothing else.
    expect(
      errors.filter((e) => !/status of 5\d\d/.test(e)),
      errors.join("\n"),
    ).toEqual([]);
  });
});
