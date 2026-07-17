// xfile ts fixture: import cycle half A (A imports B).
import { beta } from "./cycle_b";

export function alpha(): number {
  return beta() + 1;
}
