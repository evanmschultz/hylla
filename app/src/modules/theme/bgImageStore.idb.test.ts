import { beforeEach, describe, expect, it, vi } from "vitest";
import { idb, installFakeIndexedDb } from "./indexedDb.test-support";

/**
 * The carry through the real `idbCarry` wiring, over a small IndexedDB fake
 * whose writes land only when their transaction commits. jsdom has no
 * IndexedDB, and the orchestration test drives a map, so without this the
 * "old database deleted only after the copy commits" rule has no guard on the
 * layer that can break it.
 */

async function freshModule() {
  vi.resetModules();
  return import("./bgImageStore");
}

beforeEach(() => {
  idb.dbs = new Map();
  idb.abortCommitOf = null;
  installFakeIndexedDb();
});

describe("background images carried through IndexedDB", () => {
  it("reach the current database, and the old one is gone", async () => {
    const old = new Blob(["old"]);
    idb.dbs.set("terax-bg-images", new Map([["a", old]]));
    const { getBgImage } = await freshModule();
    expect(await getBgImage("a")).toBe(old);
    expect(idb.dbs.has("terax-bg-images")).toBe(false);
  });

  it("stay in the old database when the copy's commit aborts", async () => {
    const old = new Blob(["old"]);
    idb.dbs.set("terax-bg-images", new Map([["a", old]]));
    idb.abortCommitOf = "hylla-bg-images";
    const { getBgImage } = await freshModule();
    await expect(getBgImage("a")).rejects.toBeDefined();
    expect(idb.dbs.get("terax-bg-images")?.get("a")).toBe(old);
  });
});
