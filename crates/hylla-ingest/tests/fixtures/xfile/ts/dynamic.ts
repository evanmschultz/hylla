// xfile ts fixture: dynamic import with a runtime specifier — the target module
// is not statically knowable (expected-AMBIGUOUS: dynamic_dispatch).
export async function load(name: string): Promise<unknown> {
  return await import(name);
}
