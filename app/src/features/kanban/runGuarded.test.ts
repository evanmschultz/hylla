import { expect, it } from "vitest";
import { runGuarded } from "./runGuarded";

const refused = new Error("refused");
// Each case: what the work does, and the steps seen, in order.
const cases: [string, () => Promise<void>, string[]][] = [
  ["work that resolved", async () => {}, ["work", "always"]],
  [
    "work that threw",
    async () => {
      throw refused;
    },
    ["work", "failed refused", "always"],
  ],
];

it("runs its failure step only after work that threw, and its last step always", async () => {
  for (const [what, work, seen] of cases) {
    const steps: string[] = [];
    await runGuarded(
      async () => {
        steps.push("work");
        await work();
      },
      (thrown) => {
        steps.push(`failed ${(thrown as Error).message}`);
      },
      () => steps.push("always"),
    );
    expect(steps, what).toEqual(seen);
  }
});

it("runs its last step after a failure step that threw, and throws what it threw", async () => {
  const steps: string[] = [];
  const lost = new Error("lost");
  await expect(
    runGuarded(
      async () => {
        throw refused;
      },
      async () => {
        throw lost;
      },
      () => steps.push("always"),
    ),
  ).rejects.toBe(lost);
  expect(steps).toEqual(["always"]);
});
