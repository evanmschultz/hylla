import { squareArea } from "./geometry";

export function report(side: number): string {
  return `area=${squareArea(side)}`;
}
