import * as fs from "node:fs";

export * as path from "node:path";

export const SHARD_LIMIT = 1024;

export class Store {
  static instances = 0;
  #entries = new Map();

  static {
    Store.instances = 0;
  }

  get(key) {
    if (!key) {
      throw new Error("empty key");
    }
    return this.#entries.get(key);
  }

  *keys() {
    yield* this.#entries.keys();
  }
}

export function openLog(path) {
  const fd = fs.openSync(path, "r");
  try {
    return fs.readFileSync(fd, "utf8");
  } finally {
    fs.closeSync(fd);
  }
}

export function* ids(limit) {
  for (let i = 0; i < limit; i += 1) {
    yield i;
  }
}

export const checksum = (data) => {
  let total = 0;
  for (const byte of data) {
    total = (total + byte) % 65521;
  }
  return total;
};

const Anonymous = class {
  run = function () {
    return new Map();
  };
  gen = function* () {
    yield 1;
  };
};

var legacy = Anonymous;
