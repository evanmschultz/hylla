import type { Page } from "@playwright/test";

/**
 * The web-storage key this context's recovery store lives under. No spec
 * counts or lists web storage, so one more key changes nothing a spec reads; a
 * spec that wants a record it cannot read writes anything that is not a record
 * under its box's name inside this key.
 */
export const RECOVERY_KEY = "__e2e.recovery";

/**
 * The window property holding the store's command handler. The in-page
 * `invoke` of the bridge and the stub each take it as an init-script argument,
 * since the page sees nothing of this module.
 */
export const RECOVERY_HANDLER = "__e2eRecovery";

/**
 * Runs in the page. Installs the recovery store (`crates/hylla-recovery`) as
 * this context's own: kept in its web storage so it outlives a reload as the
 * real one outlives a relaunch, and shared with no other spec. Its answers are
 * the real store's: each load hands out a higher epoch, a write older than the
 * kept record is stale, a delete removes only what was sent, and a record that
 * cannot be read is listed and never overwritten.
 *
 * It must stay self-contained: Playwright sends its source text to the page,
 * so it can use nothing from this module's scope.
 */
function installRecoveryStore([key, handler]: [string, string]): void {
  type Gen = { epoch: number; seq: number };
  type Rec = {
    key: string;
    generation: Gen;
    moved_from: string | null;
    body: unknown;
  };
  type Kept = { epoch: number; records: Record<string, unknown> };
  const kept = (): Kept => {
    const raw = window.localStorage.getItem(key);
    if (raw === null) return { epoch: 0, records: {} };
    // A store that cannot be read at all rejects the load, as a folder that
    // cannot be listed does.
    return JSON.parse(raw);
  };
  const save = (k: Kept) => window.localStorage.setItem(key, JSON.stringify(k));
  const isGen = (g: unknown): g is Gen =>
    typeof g === "object" &&
    g !== null &&
    Number.isInteger((g as Gen).epoch) &&
    Number.isInteger((g as Gen).seq);
  const isRec = (r: unknown, name: string): r is Rec =>
    typeof r === "object" &&
    r !== null &&
    (r as Rec).key === name &&
    isGen((r as Rec).generation) &&
    typeof (r as Rec).body === "object" &&
    (r as Rec).body !== null;
  const newer = (a: Gen, b: Gen) =>
    a.epoch > b.epoch || (a.epoch === b.epoch && a.seq > b.seq);
  const unreadableWhy = "damaged: not a record of this store";
  const command = (cmd: string, args: Record<string, unknown>): unknown => {
    const k = kept();
    switch (cmd) {
      case "hylla_recovery_load": {
        const records: Rec[] = [];
        const unreadable: Array<{
          file: string;
          key: string | null;
          why: string;
        }> = [];
        for (const [name, r] of Object.entries(k.records)) {
          if (isRec(r, name)) records.push(r);
          else
            unreadable.push({
              file: `${name}.json`,
              key: name,
              why: unreadableWhy,
            });
        }
        records.sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
        k.epoch =
          Math.max(k.epoch, ...records.map((r) => r.generation.epoch)) + 1;
        save(k);
        return { epoch: k.epoch, records, unreadable };
      }
      case "hylla_recovery_write": {
        const record = args.record as Rec;
        const was = k.records[record.key];
        if (was !== undefined) {
          if (!isRec(was, record.key))
            return { kind: "unreadable", why: unreadableWhy };
          if (newer(was.generation, record.generation))
            return { kind: "stale", kept: was.generation };
        }
        k.records[record.key] = {
          key: record.key,
          generation: record.generation,
          moved_from: record.moved_from ?? null,
          body: record.body,
        };
        save(k);
        return { kind: "written" };
      }
      case "hylla_recovery_delete": {
        const name = args.key as string;
        const sent = args.sent as Gen;
        const was = k.records[name];
        if (was === undefined) return { kind: "absent" };
        if (!isRec(was, name))
          return { kind: "unreadable", why: unreadableWhy };
        if (
          was.generation.epoch !== sent.epoch ||
          was.generation.seq !== sent.seq
        )
          return { kind: "newer", kept: was.generation };
        delete k.records[name];
        save(k);
        return { kind: "removed" };
      }
      default:
        // The desktop names no other recovery command, so neither does this.
        throw new Error(`Command ${cmd} not found`);
    }
  };
  (window as unknown as Record<string, unknown>)[handler] = command;
}

/** A box's parts, as the page keeps them: each part one string. */
export type BoxBody = Record<string, string>;

/**
 * The box of a card's comment field, as `fieldPlace` in `src/lib/fieldDraft.ts`
 * names it: part `text` holds its words, part `to` its recipients as JSON.
 */
export function commentBox(cardId: string): string {
  return `comment/${encodeURIComponent(cardId)}`;
}

/** The box of an answer field to one question, as `commentBox` is named. */
export function answerBox(cardId: string, questionId: string): string {
  return `answer/${encodeURIComponent(cardId)}/${encodeURIComponent(questionId)}`;
}

/** A record no page has written over yet: any load's epoch is above it. */
export function seedRecord(box: string, body: BoxBody) {
  return {
    key: box,
    generation: { epoch: 1, seq: 1 },
    moved_from: null,
    body,
  };
}

/**
 * Keeps `body` in box `box` of the in-page recovery store before `page`
 * loads, as an earlier run of the app left it. A box the page has written
 * since is left as the page wrote it, so a reload never undoes its typing.
 */
export async function seedPageBox(
  page: Page,
  box: string,
  body: BoxBody,
): Promise<void> {
  await page.addInitScript(
    ([key, record]) => {
      const raw = window.localStorage.getItem(key);
      const kept = raw === null ? { epoch: 0, records: {} } : JSON.parse(raw);
      if (kept.records[record.key] !== undefined) return;
      kept.records[record.key] = record;
      window.localStorage.setItem(key, JSON.stringify(kept));
    },
    [RECOVERY_KEY, seedRecord(box, body)] as const,
  );
}

/**
 * Gives every page `page` loads this context's own recovery store. Both the
 * shell bridge and the plain stub install it, so a page that starts the store
 * gets the desktop's answers under either.
 */
export async function installPageRecovery(page: Page): Promise<void> {
  await page.addInitScript(installRecoveryStore, [
    RECOVERY_KEY,
    RECOVERY_HANDLER,
  ] as [string, string]);
}
