// xfile ts fixture: require target chosen at runtime by a condition — the bound
// module depends on control flow (expected-AMBIGUOUS: conditional_import).
declare function require(id: string): unknown;

export function pick(cond: boolean): unknown {
  return cond ? require("./cycle_a") : require("./cycle_b");
}
