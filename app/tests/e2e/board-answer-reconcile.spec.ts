import type { BoardReader } from "../../src/lib/boardReader";
import type { HyllaClient } from "../../src/lib/hylla";
import { BACKEND_URL, backendRoute } from "./backend";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { expect, test } from "./protocol-capture";
import { workWrite } from "./work-writes";

type ScheduleWindow = Window & {
  answerSchedule: {
    client: HyllaClient;
    reader: BoardReader;
    oldestReadConsumed: Promise<void>;
    release: () => void;
  };
};

test("commit with lost ACK stays checking until the authoritative thread is read", async ({
  page,
}, testInfo) => {
  const key = `e2e-reconcile-${testInfo.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: "e2e-orchestrator",
    column: "backlog",
    title: "Answer reconciliation",
    body: "A reply read through the real stores.",
  }) as { node_id: string };
  const question = workWrite("hylla_question_ask", {
    card_id: key,
    author: "e2e-orchestrator",
    title: "Can this reply be checked?",
    body: "Keep checking while the authoritative read is on its way.",
  }) as { node_id: string };
  await page.goto("/kanban.html");
  await (await boardTile(page, card.node_id)).click();
  const detail = page.getByTestId("kanban-card-detail");
  await openPinnedBox(detail);
  const box = detail.getByRole("textbox", {
    name: "Your reply to: Can this reply be checked?",
  });
  await box.fill("The committed answer.");
  let committed = false;
  let readsHeld = 0;
  let release = () => {};
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(backendRoute("/kanban_card\\?"), async (route) => {
    const response = await route.fetch();
    if (committed) {
      readsHeld += 1;
      await gate;
    }
    await route.fulfill({ response });
  });
  await page.route(backendRoute("/card_answer$"), async (route) => {
    const response = await route.fetch();
    expect(response.ok()).toBe(true);
    committed = true;
    // The real client's deadline fires while the committed reply is held back.
    await gate;
    await route.fulfill({ response });
  });
  try {
    await detail.getByRole("button", { name: "Send reply" }).click();
    await expect.poll(() => readsHeld, { timeout: 20_000 }).toBeGreaterThan(0);
    const read = await page.request.get(`${BACKEND_URL}/kanban_card`, {
      params: { id: card.node_id },
    });
    expect(read.ok()).toBe(true);
    const saved = await read.json();
    expect(
      saved.free_card.questions
        .find((q: { id: string }) => q.id === question.node_id)
        .answers.map((a: { body: string }) => a.body),
    ).toEqual(["The committed answer."]);
    await expect(detail.getByTestId("kanban-answer-checking")).toBeVisible({
      timeout: 15_000,
    });
  } finally {
    release();
  }
  await expect(box).toHaveCount(0);
});

test("an older real whole-card reply cannot replace a newer held reply", async ({
  page,
}, testInfo) => {
  const key = `e2e-old-reply-${testInfo.project.name}-${Date.now().toString(36)}`;
  const made = await page.request.post(`${BACKEND_URL}/card_create`, {
    data: {
      key,
      title: "Old reply control",
      body: "Owned schedule fixture.",
      column: "backlog",
      to: ["orchestrator"],
    },
  });
  expect(made.ok()).toBe(true);
  const { node_id: id } = await made.json();
  let release = () => {};
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let captured = false;
  await page.route(backendRoute("/kanban_card\\?"), async (route) => {
    if (
      new URL(route.request().url()).searchParams.get("id") !== id ||
      captured
    ) {
      await route.continue();
      return;
    }
    const response = await route.fetch();
    expect(response.ok()).toBe(true);
    const before = await response.json();
    expect(before.free_card.id).toBe(id);
    expect(before.free_card.comments).toEqual([]);
    captured = true;
    await gate;
    await route.fulfill({
      response,
      headers: {
        ...response.headers(),
        "x-hylla-test-schedule": "old-held-read",
      },
    });
  });
  await page.goto("/kanban.html");
  await page.evaluate(
    async ({ backend, id }) => {
      const clientPath = "/src/lib/hylla/client.ts";
      const readerPath = "/src/lib/boardReader.ts";
      const { createHyllaClient } = await import(clientPath);
      const { BoardReader } = await import(readerPath);
      const client = createHyllaClient({
        transport: { kind: "http", baseUrl: backend },
      });
      const reader = new BoardReader(client);
      await reader.read();
      // Observe completion of the real consumer, including its reject-old branch.
      const consumer = reader as unknown as {
        readWhole(cardId: string): Promise<void>;
      };
      const readWhole = consumer.readWhole.bind(reader);
      let first = true;
      let consumed = () => {};
      const oldestReadConsumed = new Promise<void>((resolve) => {
        consumed = resolve;
      });
      consumer.readWhole = async (cardId) => {
        const oldest = first;
        first = false;
        await readWhole(cardId);
        if (oldest) consumed();
      };
      const release = reader.hold(id);
      Object.assign(window, {
        answerSchedule: { client, reader, release, oldestReadConsumed },
      });
    },
    { backend: BACKEND_URL, id },
  );
  try {
    await expect.poll(() => captured).toBe(true);
    await page.evaluate(async (id) => {
      const { client, reader } = (window as unknown as ScheduleWindow)
        .answerSchedule;
      await client.kanbanCardComment(
        id,
        `new-reply-${crypto.randomUUID()}`,
        "New authoritative words",
        ["orchestrator"],
        [],
      );
      await reader.refresh();
    }, id);
    const words = () =>
      page.evaluate(
        (id) =>
          (
            window as unknown as ScheduleWindow
          ).answerSchedule.reader.current.board?.free_cards
            .find((c: { id: string }) => c.id === id)
            ?.comments.map((c: { body: string }) => c.body),
        id,
      );
    await expect.poll(words).toEqual(["New authoritative words"]);
    const oldResponse = page.waitForResponse(
      (response) =>
        response.headers()["x-hylla-test-schedule"] === "old-held-read",
    );
    release();
    expect(await (await oldResponse).finished()).toBeNull();
    await page.evaluate(async () => {
      await (window as unknown as ScheduleWindow).answerSchedule
        .oldestReadConsumed;
    });
    expect(await words()).toEqual(["New authoritative words"]);
  } finally {
    release();
    await page.evaluate(() =>
      (window as unknown as ScheduleWindow).answerSchedule.release(),
    );
  }
});

// Only the transport fails; both reads use the real client and desktop stores.
test("an unchanged board retries a failed held-thread read", async ({
  page,
}) => {
  let reads = 0;
  await page.route(backendRoute("/kanban_card\\?"), async (route) => {
    reads += 1;
    if (reads === 1) await route.abort("failed");
    else await route.continue();
  });
  await page.goto("/kanban.html");
  const result = await page.evaluate(async (backend) => {
    const clientPath = "/src/lib/hylla/client.ts";
    const readerPath = "/src/lib/boardReader.ts";
    const { createHyllaClient } = await import(clientPath);
    const { BoardReader } = await import(readerPath);
    const reader = new BoardReader(
      createHyllaClient({
        transport: { kind: "http", baseUrl: backend },
      }),
    );
    const board = await reader.read();
    const card = board.free_cards[0];
    if (!card) throw new Error("The real backend has no seeded board card.");
    const release = reader.hold(card.id);
    return await new Promise<{ held: boolean; error: string | null }>(
      (resolve) => {
        // A watcher runs the production unchanged-mark path after the failed hold.
        let stop = () => {};
        const deadline = setTimeout(() => {
          stop();
          release();
          resolve({ held: false, error: reader.current.error });
        }, 1500);
        stop = reader.watch(
          (state: {
            board: {
              free_cards: { id: string; thread_held?: boolean }[];
            } | null;
            error: string | null;
          }) => {
            if (
              state.board?.free_cards.find((c) => c.id === card.id)?.thread_held
            ) {
              clearTimeout(deadline);
              queueMicrotask(() => {
                stop();
                release();
              });
              resolve({ held: true, error: state.error });
            }
          },
          100,
        );
      },
    );
  }, BACKEND_URL);
  expect(result).toEqual({ held: true, error: null });
  expect(reads).toBeGreaterThanOrEqual(2);
});
