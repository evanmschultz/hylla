import { describe, expect, it } from "vitest";
import {
  type DeleteAnswer,
  DeviceDrafts,
  type Generation,
  type Purged,
  type RecoveryLoaded,
  type RecoveryStore,
  type StoreRecord,
  type WriteAnswer,
} from "./deviceDrafts";

/**
 * A store answered by hand: each call waits until the test releases it, so
 * the order of writes and answers is the test's to choose. The real store's
 * own rules are proven in `crates/hylla-recovery`; here only the page's side.
 */
class HeldStore implements RecoveryStore {
  writes: StoreRecord[] = [];
  deletes: { key: string; sent: Generation }[] = [];
  private held: (() => void)[] = [];
  answer: WriteAnswer = { kind: "written" };
  deleteAnswer: DeleteAnswer = { kind: "removed" };
  loadWith: RecoveryLoaded | Error = { epoch: 7, records: [], unreadable: [] };
  private releaseLoad: (() => void) | null = null;
  holdLoad = false;

  recoveryLoad(): Promise<RecoveryLoaded> {
    return new Promise((resolve, reject) => {
      const go = () =>
        this.loadWith instanceof Error
          ? reject(this.loadWith)
          : resolve(this.loadWith);
      if (this.holdLoad) this.releaseLoad = go;
      else go();
    });
  }

  finishLoad(): void {
    this.releaseLoad?.();
  }

  recoveryWrite(record: StoreRecord): Promise<WriteAnswer> {
    this.writes.push(structuredClone(record));
    const answer = this.answer;
    return new Promise((resolve) => this.held.push(() => resolve(answer)));
  }

  recoveryDelete(key: string, sent: Generation): Promise<DeleteAnswer> {
    this.deletes.push({ key, sent });
    const answer = this.deleteAnswer;
    return new Promise((resolve) => this.held.push(() => resolve(answer)));
  }

  recoveryRemoveUnreadable(): Promise<Purged> {
    return Promise.resolve({ removed: 0, left: [] });
  }

  /** Answers the oldest held call, then lets the page run. */
  async release(): Promise<void> {
    this.held.shift()?.();
    for (let i = 0; i < 5; i++) await Promise.resolve();
  }

  get waiting(): number {
    return this.held.length;
  }
}

async function loaded(store = new HeldStore()) {
  const drafts = new DeviceDrafts(store);
  await drafts.load();
  return { store, drafts };
}

describe("DeviceDrafts", () => {
  it("reads what the store kept, and its epoch numbers every write", async () => {
    const store = new HeldStore();
    store.loadWith = {
      epoch: 9,
      records: [
        {
          key: "comment/c1",
          generation: { epoch: 3, seq: 4 },
          body: { text: "kept" },
        },
      ],
      unreadable: [],
    };
    const { drafts } = await loaded(store);
    expect(drafts.read("comment/c1")).toEqual({ text: "kept" });
    expect(drafts.state("comment/c1")).toEqual({
      kind: "kept",
      generation: { epoch: 3, seq: 4 },
    });
    drafts.update("comment/c1", () => ({ text: "new" }));
    expect(store.writes[0].generation).toEqual({ epoch: 9, seq: 1 });
  });

  it("is kept only once the store answers that the words are on disk", async () => {
    const { store, drafts } = await loaded();
    drafts.update("comment/c1", () => ({ text: "a" }));
    expect(drafts.state("comment/c1").kind).toBe("saving");
    await store.release();
    expect(drafts.state("comment/c1")).toEqual({
      kind: "kept",
      generation: { epoch: 7, seq: 1 },
    });
  });

  it("keeps one write on its way per box, and sends only the newest after it", async () => {
    const { store, drafts } = await loaded();
    drafts.update("comment/c1", () => ({ text: "a" }));
    drafts.update("comment/c1", () => ({ text: "ab" }));
    drafts.update("comment/c1", () => ({ text: "abc" }));
    expect(store.writes.map((w) => w.body.text)).toEqual(["a"]);
    await store.release();
    expect(store.writes.map((w) => w.body.text)).toEqual(["a", "abc"]);
    // The first answer says nothing about words typed after it.
    expect(drafts.state("comment/c1").kind).toBe("saving");
    await store.release();
    expect(drafts.state("comment/c1")).toEqual({
      kind: "kept",
      generation: { epoch: 7, seq: 3 },
    });
  });

  it("writes a joined edit as one record, never half of it", async () => {
    const { store, drafts } = await loaded();
    drafts.update("comment/c1", () => ({ text: "see", links: [] }));
    await store.release();
    drafts.update("comment/c1", (was) => ({
      ...was,
      text: "see [Card](./ref/r1)",
      links: [{ key: "r1" }],
    }));
    await store.release();
    const last = store.writes[store.writes.length - 1];
    expect(last?.body).toEqual({
      text: "see [Card](./ref/r1)",
      links: [{ key: "r1" }],
    });
    // No write ever held the link's words without the link.
    for (const w of store.writes) {
      const text = String(w.body.text);
      const links = w.body.links as unknown[];
      expect(text.includes("./ref/r1")).toBe(links.length === 1);
    }
  });

  it("flush waits for every write on its way, then names what is not on disk", async () => {
    const { store, drafts } = await loaded();
    store.answer = { kind: "written" };
    drafts.update("comment/a", () => ({ text: "a" }));
    store.answer = { kind: "stale", kept: { epoch: 8, seq: 1 } };
    drafts.update("comment/b", () => ({ text: "b" }));
    let done: string[] | null = null;
    const flushing = drafts.flush().then((left) => {
      done = left;
    });
    await Promise.resolve();
    expect(done).toBeNull();
    await store.release();
    await store.release();
    await flushing;
    expect(done).toEqual(["comment/b"]);
    expect(drafts.state("comment/b").kind).toBe("not-kept");
  });

  it("a store failure leaves the words in the page and says so", async () => {
    const store = new HeldStore();
    const drafts = new DeviceDrafts(store);
    await drafts.load();
    store.recoveryWrite = () => Promise.reject(new Error("disk full"));
    drafts.update("comment/c1", () => ({ text: "kept here" }));
    await drafts.flush();
    expect(drafts.read("comment/c1")).toEqual({ text: "kept here" });
    expect(drafts.state("comment/c1")).toEqual({
      kind: "not-kept",
      why: "disk full",
    });
  });

  it("pauses every box until the load answers, and lists nothing as kept meanwhile", async () => {
    const store = new HeldStore();
    store.holdLoad = true;
    const drafts = new DeviceDrafts(store);
    const seen: string[] = [];
    drafts.subscribe("comment/c1", () =>
      seen.push(drafts.state("comment/c1").kind),
    );
    const loading = drafts.load();
    expect(drafts.state("comment/c1").kind).toBe("loading");
    expect(drafts.under("answer/c1/")).toBeNull();
    expect(() => drafts.update("comment/c1", () => ({ text: "x" }))).toThrow(
      /still opening/,
    );
    expect(store.writes).toEqual([]);
    store.finishLoad();
    await loading;
    // A box mounted during the load is told when it ends.
    expect(seen).toEqual(["empty"]);
    expect(drafts.under("answer/c1/")).toEqual([]);
  });

  it("pauses only the box whose record cannot be read", async () => {
    const store = new HeldStore();
    store.loadWith = {
      epoch: 2,
      records: [
        {
          key: "comment/ok",
          generation: { epoch: 1, seq: 1 },
          body: { text: "ok" },
        },
      ],
      unreadable: [{ file: "ab.json", key: "comment/bad", why: "damaged" }],
    };
    const { drafts } = await loaded(store);
    expect(drafts.state("comment/bad")).toEqual({
      kind: "unreadable",
      why: "damaged",
    });
    expect(() => drafts.update("comment/bad", () => ({ text: "x" }))).toThrow(
      /damaged/,
    );
    expect(() =>
      drafts.update("comment/ok", () => ({ text: "fine" })),
    ).not.toThrow();
    expect(drafts.under("comment/")).toBeNull();
  });

  it("a load that fails pauses every box with its reason, until a retry loads", async () => {
    const store = new HeldStore();
    store.loadWith = new Error("folder unreadable");
    const drafts = new DeviceDrafts(store);
    await drafts.load();
    expect(drafts.state("comment/c1")).toEqual({
      kind: "unreadable",
      why: "your saved drafts could not be opened: folder unreadable",
    });
    store.loadWith = { epoch: 4, records: [], unreadable: [] };
    await drafts.retry();
    expect(drafts.state("comment/c1").kind).toBe("empty");
  });

  it("a send clears the box only if nothing was typed since", async () => {
    const { store, drafts } = await loaded();
    drafts.update("comment/c1", () => ({ text: "sent words" }));
    await store.release();
    const sent = drafts.generationOf("comment/c1") as Generation;
    drafts.update("comment/c1", () => ({ text: "typed since" }));
    await store.release();
    expect(drafts.sent("comment/c1", sent)).toBe(false);
    expect(drafts.read("comment/c1")).toEqual({ text: "typed since" });
    expect(store.deletes).toEqual([]);

    const now = drafts.generationOf("comment/c1") as Generation;
    expect(drafts.sent("comment/c1", now)).toBe(true);
    expect(drafts.read("comment/c1")).toBeUndefined();
    // The delete names the words the store holds, which it removes only if
    // they are still what it holds.
    expect(store.deletes).toEqual([
      { key: "comment/c1", sent: { epoch: 7, seq: 2 } },
    ]);
    await store.release();
    expect(drafts.state("comment/c1").kind).toBe("empty");
  });

  it("lists the boxes under a prefix, each with what it holds", async () => {
    const store = new HeldStore();
    store.loadWith = {
      epoch: 2,
      records: [
        {
          key: "answer/c1/q1",
          generation: { epoch: 1, seq: 1 },
          body: { text: "one" },
        },
        {
          key: "answer/c1/q2",
          generation: { epoch: 1, seq: 2 },
          body: { text: "two" },
        },
        {
          key: "answer/c2/q1",
          generation: { epoch: 1, seq: 3 },
          body: { text: "other" },
        },
      ],
      unreadable: [],
    };
    const { drafts } = await loaded(store);
    expect(
      drafts
        .under("answer/c1/")
        ?.map((b) => b.key)
        .sort(),
    ).toEqual(["answer/c1/q1", "answer/c1/q2"]);
  });
});
