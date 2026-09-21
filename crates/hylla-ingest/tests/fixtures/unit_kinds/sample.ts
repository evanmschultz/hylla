// Declaration constructs a TypeScript module can carry.
import { readFileSync } from "node:fs";
export * as shapes from "./sample";

declare module "virtual:sample" {
  export const marker: string;
}

export const MAX_ITEMS = 16;

export enum Color {
  Red = 0,
  Green = 1,
}

export type Named = { name: string };

export interface Shape extends Named {
  area(): number;
  new (side: number): Shape;
}

export abstract class Base implements Shape {
  public readonly name: string;

  static registry = new Map<string, Base>();

  static {
    Base.registry.clear();
  }

  constructor(name: string) {
    this.name = name;
  }

  abstract area(): number;
}

export class Square extends Base {
  constructor(
    name: string,
    private side: number,
  ) {
    super(name);
  }

  area(): number {
    return this.side * this.side;
  }
}

export declare function declared(side: number): number;

export function total(shapes: Shape[]): number {
  let sum = 0;
  for (const shape of shapes) {
    sum += shape.area();
  }
  return sum;
}

export const scale = function (value: number): number {
  return value * 2;
};

export const double = (value: number): number => value * 2;

export function* counter(): Generator<number> {
  yield 1;
}

export namespace Utils {
  export function noop(): void {}
}

module Legacy {
  export const flag = true;
}

var legacy = Legacy.flag;

export function read(path: string): string {
  const handle = readFileSync(path, "utf8");
  if (!handle) {
    throw new Error("empty");
  }
  return handle;
}
