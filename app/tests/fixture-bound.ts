import { errors } from "@playwright/test";
import protocol from "./fixture-bound-protocol.json" with { type: "json" };

export const FIXTURE_BOUND_PROTOCOL: Readonly<typeof protocol> =
  Object.freeze(protocol);

/** Only owned deadlines can declare a fixture expiry. Text is never evidence. */
export class FixtureBoundExpired extends Error {
  constructor(detail: string, options?: ErrorOptions) {
    super(`${FIXTURE_BOUND_PROTOCOL.timeout}: ${diagnostic(detail)}`, options);
    this.name = "Error";
  }
}

export function isFixtureBoundExpiry(error: unknown): boolean {
  const active = new Set<unknown>();
  function visit(value: unknown): boolean {
    if (active.has(value)) return false;
    if (value instanceof FixtureBoundExpired) return true;
    if (!(value instanceof AggregateError) || value.errors.length === 0)
      return false;
    active.add(value);
    const expiry = value.errors.every(visit);
    active.delete(value);
    return expiry;
  }
  return visit(error);
}

/** Diagnostic copies cannot impersonate the leading wire declaration. */
function diagnostic(text: string): string {
  return text.replaceAll(
    FIXTURE_BOUND_PROTOCOL.timeout,
    "fixture bound expiry",
  );
}

export function fixtureErrorDetail(error: unknown): string {
  const active = new Set<unknown>();
  function visit(value: unknown): string {
    if (active.has(value)) return "[cyclic error]";
    const detail = diagnostic(
      value instanceof Error ? value.message : String(value),
    );
    if (!(value instanceof Error)) return detail;
    active.add(value);
    const nested =
      value instanceof AggregateError
        ? value.errors
        : value.cause === undefined
          ? []
          : [value.cause];
    const rendered = [detail, ...nested.map(visit)].join("\n");
    active.delete(value);
    return rendered;
  }
  return visit(error);
}

export function fixtureFailure(
  context: string,
  failure: unknown,
  options?: { cleanup: boolean },
): Error {
  // The nightly summary keeps only the first line. A ready entry is evidence,
  // not the reason why its cleanup failed.
  const cause = fixtureErrorDetail(failure);
  const detail = options?.cleanup
    ? `cleanup failed: ${cause}\n${diagnostic(context)}`
    : `${diagnostic(context)}\n${cause}`;
  return isFixtureBoundExpiry(failure)
    ? new FixtureBoundExpired(detail, { cause: failure })
    : new Error(detail, { cause: failure });
}

export async function joinFixtureStops(
  context: string,
  stops: readonly Promise<unknown>[],
): Promise<void> {
  const results = await Promise.allSettled(stops);
  const failures = results.flatMap((result) =>
    result.status === "rejected" ? [result.reason] : [],
  );
  if (failures.length)
    throw fixtureFailure(context, new AggregateError(failures, context));
}

/** Call only where the fixture owns the Playwright operation and its timeout. */
export function ownedPlaywrightFailure(error: unknown, label: string): unknown {
  return error instanceof errors.TimeoutError
    ? new FixtureBoundExpired(`${label}: ${error.message}`, { cause: error })
    : error;
}
