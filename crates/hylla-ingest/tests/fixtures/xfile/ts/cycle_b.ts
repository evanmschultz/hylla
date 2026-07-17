// xfile ts fixture: import cycle half B (B imports A).
import { alpha } from "./cycle_a";

export function beta(): number {
  return 2;
}
