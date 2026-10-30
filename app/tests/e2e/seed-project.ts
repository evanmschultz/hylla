import type { TestInfo } from "@playwright/test";

/**
 * The name `fixtures/e2e-seed-board.json` gives this project's own cards.
 *
 * The seed holds one card per viewport size, named for that size, because a
 * spec that writes its card must not share it with a run at the same time.
 * Only WebKit runs the specs that read these cards, so each WebKit project
 * maps to its size's cards, and any other project fails here by name: a
 * second engine at one size would write the same card at once.
 */
const SEEDED: Readonly<Record<string, string>> = {
  "webkit-375x667": "mobile-375x667",
  "webkit-768x1024": "tablet-768x1024",
  "webkit-1280x800": "desktop-1280x800",
};

export function seedProject(info: TestInfo): string {
  const seeded = SEEDED[info.project.name];
  if (seeded === undefined) {
    throw new Error(
      `project ${info.project.name} has no seeded board cards; the seed holds one per ` +
        `size, read by the WebKit projects ${Object.keys(SEEDED).join(", ")}`,
    );
  }
  return seeded;
}
