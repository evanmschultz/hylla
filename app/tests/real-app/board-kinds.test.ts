import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import { WebDriver } from "./webdriver";

const endpoint = process.env.HYLLA_REALAPP_WEBDRIVER;
const data = process.env.HYLLA_REALAPP_DATA_DIR;
const cli = process.env.HYLLA_REALAPP_CLI;
const shots = process.env.HYLLA_REALAPP_SHOTS;

describe.skipIf(
  endpoint === undefined || data === undefined || cli === undefined,
)("declared kinds on the real desktop", () => {
  let wd: WebDriver;
  const cards: { id: string; kind: string; label: string }[] = [];

  beforeAll(async () => {
    process.env.HYLLA_WORK_DB = path.join(data as string, "work.db");
    process.env.HYLLA_E2E_HYLLA_BIN = cli;
    wd = await WebDriver.open(endpoint as string);
    const stamp = Date.now().toString(36);
    for (const [kind, label] of [
      ["constitution", "Constitution"],
      ["skill", "Skill"],
    ]) {
      const key = `realapp-kind-${kind}-${stamp}`;
      const made = workWrite("hylla_card_create", {
        card_id: key,
        author: "realapp-orchestrator",
        column: "backlog",
        title: `${label} rules`,
        body: "Declared authority or task rules.",
      }) as { node_id: string };
      workWrite("hylla_card_style", {
        card_key: key,
        author: "realapp-orchestrator",
        kind,
      });
      cards.push({ id: made.node_id, kind, label });
    }
    await wd.click(await wd.hyllaTab("Board"));
    await wd.until("the real board", () => wd.find("[data-board-page]"));
  }, 120_000);

  afterAll(async () => {
    await wd?.close();
  });

  it("names both declared kinds on the actual card buttons", async () => {
    for (const card of cards) {
      const selector = `[data-board-card-id="${card.id}"]`;
      await wd.until(`${card.kind} card`, () => wd.find(selector));
      const shown = await wd.run<{ label: string; name: string }>(
        `const card = document.querySelector(arguments[0]);
           card.scrollIntoView({ block: 'center', inline: 'nearest' });
           return { label: card.querySelector('[data-card-kind-mark]')?.textContent?.trim(),
                    name: card.getAttribute('aria-label') };`,
        selector,
      );
      expect(shown.label).toBe(card.label);
      expect(shown.name).toContain(`kind ${card.label}`);
      if (shots !== undefined) {
        mkdirSync(shots, { recursive: true });
        writeFileSync(
          path.join(shots, `${card.kind}.png`),
          await wd.screenshot(),
        );
      }
    }
  }, 60_000);
});
