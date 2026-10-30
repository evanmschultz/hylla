import { FixtureBoundExpired } from "../../fixture-bound";

/** Fails as `HYLLA_NESTED_PROBE` names: an owned bound's expiry, or a real failure. */
export default async function nestedFailureSetup(): Promise<void> {
  const probe = process.env.HYLLA_NESTED_PROBE;
  if (probe === "expiry")
    throw new FixtureBoundExpired(
      "nested probe: shell readiness exceeded 30000ms",
    );
  if (probe === "real")
    throw new Error("nested probe: the shell never rendered");
  throw new Error(`HYLLA_NESTED_PROBE must be expiry or real, not ${probe}`);
}
