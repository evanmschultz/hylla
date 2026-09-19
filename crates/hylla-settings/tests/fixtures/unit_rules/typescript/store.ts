import * as fs from "node:fs";
import { EventEmitter } from "node:events";

export * as events from "node:events";

export const SHARD_LIMIT = 1024;

export type Key = string;

export enum StoreErrorKind {
  Missing = "missing",
  Invalid = "invalid",
}

export interface Backend {
  load(key: Key): Promise<Uint8Array>;
  readonly name: string;
  new (seed: number): Backend;
}

declare module "legacy-store" {
  export function open(path: string): void;
}

export namespace Shards {
  export function pick(key: Key): number {
    return key.length % 4;
  }
}

declare const BUILD_ID: string;

export abstract class BaseStore implements Backend {
  abstract load(key: Key): Promise<Uint8Array>;
  abstract get name(): string;
}

export class Store extends BaseStore {
  static instances = 0;
  private entries = new Map<Key, Uint8Array>();

  static {
    Store.instances = 0;
  }

  get name(): string {
    return "memory";
  }

  async load(key: Key): Promise<Uint8Array> {
    const value = this.entries.get(key);
    if (value === undefined) {
      throw new Error(`missing ${key}`);
    }
    return value;
  }
}

export function openLog(path: string): string;
export function openLog(path: string, encoding?: BufferEncoding): string {
  const fd = fs.openSync(path, "r");
  try {
    return fs.readFileSync(fd, encoding ?? "utf8");
  } finally {
    fs.closeSync(fd);
  }
}

export function* keys(store: Map<Key, Uint8Array>): Generator<Key> {
  yield* store.keys();
}

export const checksum = (data: Uint8Array): number => {
  let total = 0;
  for (const byte of data) {
    total = (total + byte) % 65521;
  }
  return total;
};

const Anonymous = class {
  run = function () {
    return new EventEmitter();
  };
  gen = function* () {
    yield 1;
  };
};

var legacy = Anonymous;
