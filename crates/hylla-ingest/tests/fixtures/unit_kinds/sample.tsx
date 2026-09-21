// Declaration constructs a TSX module can carry.
import * as React from "react";

export const MAX_ITEMS = 16;

export enum Color {
  Red = 0,
  Green = 1,
}

export type Props = { name: string; side: number };

export interface Shape {
  area(): number;
}

export abstract class Base implements Shape {
  static registry = new Map<string, Base>();

  static {
    Base.registry.clear();
  }

  abstract area(): number;
}

export class Square extends Base {
  constructor(private side: number) {
    super();
  }

  area(): number {
    return this.side * this.side;
  }
}

export function Card({ name, side }: Props): React.ReactElement {
  const area = new Square(side).area();
  if (!name) {
    throw new Error("named");
  }
  return (
    <svg:rect data-name={name}>
      <title>{area}</title>
    </svg:rect>
  );
}

export const Inline = (props: Props): React.ReactElement => <Card {...props} />;

export const render = function (props: Props): React.ReactElement {
  return <Card {...props} />;
};

export function* keys(): Generator<string> {
  yield "a";
}

export function total(shapes: Shape[]): number {
  let sum = 0;
  for (const shape of shapes) {
    sum += shape.area();
  }
  return sum;
}

var legacy = MAX_ITEMS;
