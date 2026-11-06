import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const DRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const CARD = process.env.HYLLA_RECEIVED_CARD;
const QUESTION = process.env.HYLLA_RECEIVED_QUESTION;

type Item = {
  id: string;
  receipts: { to: string; stage: string; at: string }[];
};
type Card = Item & {
  questions: Item[];
  comments: Item[];
  thread_held: boolean;
};

describe.skipIf(!DRIVER || !CARD || !QUESTION)(
  "addressed bodies on the real desktop",
  () => {
    let wd: WebDriver;
    beforeAll(async () => {
      wd = await WebDriver.open(DRIVER as string);
      await wd.scriptTimeout(30_000);
    });
    afterAll(async () => {
      await wd?.close();
    });

    async function read(): Promise<Card> {
      const result = await wd.invoke("hylla_kanban_card", { cardId: CARD });
      expect("ok" in result, JSON.stringify(result)).toBe(true);
      return (result as { ok: { free_card: Card } }).ok.free_card;
    }

    async function detailsToggle(): Promise<void> {
      await wd.click(
        (await wd.find(
          '[data-testid="kanban-card-details"] button[aria-expanded]',
        )) as string,
      );
    }

    it("receives only exposed bodies, including a question sharing Details, and keeps one receipt after reopening", async () => {
      // A full production read prefetches text without showing any of it.
      const prefetched = await read();
      expect(prefetched.thread_held).toBe(true);
      expect(prefetched.receipts).toEqual([]);
      expect(
        prefetched.questions.find((q) => q.id === QUESTION)?.receipts,
      ).toEqual([]);

      await wd.click(await wd.hyllaTab("Board"));
      const card = await wd.until("seeded card", () =>
        wd.find(`[data-board-card-id="${CARD}"]`),
      );
      await wd.click(card);
      await wd.until("loaded thread with folded Details", async () => {
        const ready =
          await wd.run<boolean>(`const fold = document.querySelector('[data-testid="kanban-card-details"]');
        return !!fold?.querySelector('button[aria-expanded="false"]')
          && document.querySelector('[data-testid="kanban-thread-loading"]') === null
          && document.querySelector('[data-testid="kanban-thread"]') !== null;`);
        return ready ? true : null;
      });
      // This separate observer proves comment geometry, not completion of the
      // production receipt observer or its IPC. The folded negative check below
      // is a sampled control; the production hook exposes no completion barrier.
      const visible = await wd.runAsync<{
        ok: boolean;
        error?: string;
      }>(`const done = arguments[arguments.length - 1];
      const root = document.querySelector('[data-testid="kanban-card-body"]');
      const target = document.querySelector('[data-testid="kanban-thread"] [data-receipt-body]');
      if (!root || !target) { done({ ok: false, error: 'missing real comment body' }); return; }
      target.scrollIntoView({ block: 'nearest' });
      const observer = new IntersectionObserver((entries) => {
        if (entries.some((e) => e.isIntersecting)) { observer.disconnect(); done({ ok: true }); }
      }, { root });
      observer.observe(target);`);
      expect(visible).toEqual({ ok: true });
      const folded = await read();
      expect(folded.receipts).toEqual([]);
      expect(folded.questions.find((q) => q.id === QUESTION)?.receipts).toEqual(
        [],
      );
      expect(folded.comments.every((c) => c.receipts.length === 0)).toBe(true);

      await detailsToggle();
      await wd.run(
        `document.querySelector('[data-testid="kanban-card-details"]').scrollIntoView({ block: 'start' });`,
      );
      const received = await wd.until(
        "both exposed bodies recorded Received over real IPC",
        async () => {
          const current = await read();
          const q = current.questions.find((item) => item.id === QUESTION);
          return current.receipts.some(
            (r) => r.stage === "received" && r.to === "developer",
          ) &&
            q?.receipts.some(
              (r) => r.stage === "received" && r.to === "developer",
            )
            ? current
            : null;
        },
      );
      expect(received.receipts).toHaveLength(1);
      expect(
        received.questions.find((q) => q.id === QUESTION)?.receipts,
      ).toHaveLength(1);
      for (const item of [
        received,
        received.questions.find((q) => q.id === QUESTION) as Item,
      ]) {
        expect(Number.isFinite(Date.parse(item.receipts[0].at))).toBe(true);
      }
      expect(received.comments.every((c) => c.receipts.length === 0)).toBe(
        true,
      );
      await wd.until("shared body visible once", async () =>
        (await wd.run<boolean>(
          `
      const root = document.querySelector('[data-testid="kanban-card-details"]');
      const body = root?.querySelector('[data-receipt-body="' + arguments[0] + '"]');
      return !!body && body.getBoundingClientRect().height > 0
        && root.textContent.split('Shared addressed details.').length === 2;`,
          QUESTION,
        ))
          ? true
          : null,
      );
      // Receipt metadata does not move the board mark. Back releases the held
      // thread; opening the card again calls hold -> readWhole -> kanbanCard,
      // independently of the unchanged mark. A board refresh alone is not this read.
      await wd.click(
        (await wd.find('[data-testid="kanban-card-back"]')) as string,
      );
      const reopenedCard = await wd.until("card back on the board", () =>
        wd.find(`[data-board-card-id="${CARD}"]`),
      );
      await wd.click(reopenedCard);
      await wd.until(
        "Received shown after authoritative card reopen",
        async () =>
          (await wd.run<boolean>(`return document.querySelector('[data-testid="kanban-card-body"]')?.textContent.includes('Received') === true
        && document.querySelector('[data-testid="kanban-thread-loading"]') === null;`))
            ? true
            : null,
      );
      const detailsFolded = await wd.find(
        '[data-testid="kanban-card-details"] button[aria-expanded="false"]',
      );
      if (detailsFolded !== null) await wd.click(detailsFolded);
      await wd.run(
        `document.querySelector('[data-testid="kanban-card-details"]').scrollIntoView({ block: 'start' });`,
      );
      const reopened = await read();
      expect(reopened.receipts).toEqual(received.receipts);
      expect(
        reopened.questions.find((q) => q.id === QUESTION)?.receipts,
      ).toEqual(received.questions.find((q) => q.id === QUESTION)?.receipts);
      expect(reopened.comments.every((c) => c.receipts.length === 0)).toBe(
        true,
      );
      const shots = process.env.HYLLA_REALAPP_SHOTS;
      if (shots) {
        mkdirSync(shots, { recursive: true });
        writeFileSync(
          path.join(shots, "board-received-shared-details.png"),
          await wd.screenshot(),
        );
      }
      await detailsToggle();
      await detailsToggle();
      await wd.run(
        `document.querySelector('[data-testid="kanban-card-details"]').scrollIntoView({ block: 'start' });`,
      );
      const repeated = await read();
      expect(repeated.receipts).toEqual(received.receipts);
      expect(
        repeated.questions.find((q) => q.id === QUESTION)?.receipts,
      ).toEqual(received.questions.find((q) => q.id === QUESTION)?.receipts);
      expect(
        await wd.find('[data-testid="kanban-card-received-error"]'),
      ).toBeNull();
    }, 90_000);
  },
);
