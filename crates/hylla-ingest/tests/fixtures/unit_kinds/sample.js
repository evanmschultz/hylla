// Declaration constructs a JavaScript module can carry.
import * as fs from "node:fs";
export * as sample from "./sample.js";

export const MAX_ITEMS = 16;

var legacy = MAX_ITEMS;

export class Base {
  static registry = new Map();

  static {
    Base.registry.clear();
  }

  constructor(name) {
    this.name = name;
  }

  area() {
    throw new Error("subclass owes area");
  }
}

export class Square extends Base {
  constructor(name, side) {
    super(name);
    this.side = side;
  }

  area() {
    return this.side * this.side;
  }
}

export const Anonymous = class {
  area() {
    return 0;
  }
};

export function total(shapes) {
  let sum = 0;
  for (const shape of shapes) {
    sum += shape.area();
  }
  return sum;
}

export const scale = function (value) {
  return value * 2;
};

export const double = (value) => value * 2;

export function* counter() {
  yield 1;
}

export const gen = function* () {
  yield 2;
};

export function read(path) {
  const handle = fs.createReadStream(path);
  if (!handle) {
    throw new Error("empty");
  }
  return handle;
}
