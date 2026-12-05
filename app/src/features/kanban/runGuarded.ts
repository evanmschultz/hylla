/**
 * Runs `work`; when it throws, `failed` with what it threw; then `always`,
 * whatever happened. A rejection of `failed` is passed on, after `always`.
 * The `try` lives here, apart from the components that need one: the React
 * Compiler compiles no `finally`, nor a condition inside a `try`, and skips
 * the whole component that holds one.
 */
export async function runGuarded(
  work: () => Promise<void>,
  failed: (thrown: unknown) => Promise<void> | void,
  always: () => void,
): Promise<void> {
  try {
    await work();
  } catch (thrown) {
    await failed(thrown);
  } finally {
    always();
  }
}
