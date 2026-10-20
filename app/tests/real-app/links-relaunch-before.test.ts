import { writeFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import {
  BOX,
  declaredFor,
  keptLinks,
  type Made,
  ORCH,
  openComment,
  openDriver,
  pickCard,
  RELAUNCH_FILE,
  shot,
  shownLinks,
} from "./links-relaunch";
import type { WebDriver } from "./webdriver";

// The first half of the relaunch proof; `links-relaunch.ts` says how both run.
describe.skipIf(!declaredFor("before"))(
  "a picked link in a draft, before an app relaunch",
  () => {
    let wd: WebDriver;

    beforeAll(async () => {
      wd = await openDriver();
    }, 60_000);

    it("picks a link into a comment's draft, then the app quits", async () => {
      const stamp = Date.now().toString(36);
      const first = workWrite("hylla_card_create", {
        card_id: `realapp-relaunch-first-${stamp}`,
        author: ORCH,
        column: "backlog",
        title: `Kept through a relaunch ${stamp}`,
        body: "Picked before the app quit.",
      }) as { node_id: string };
      const second = workWrite("hylla_card_create", {
        card_id: `realapp-relaunch-second-${stamp}`,
        author: ORCH,
        column: "backlog",
        title: `Picked after a relaunch ${stamp}`,
        body: "Picked once the app was back.",
      }) as { node_id: string };
      const host = workWrite("hylla_card_create", {
        card_id: `realapp-relaunch-host-${stamp}`,
        author: ORCH,
        column: "backlog",
        title: `Host of a kept draft ${stamp}`,
        body: "Its comment draft outlives the app.",
      }) as { node_id: string };
      await openComment(wd, host.node_id);
      await wd.type(await wd.until("the box", () => wd.find(BOX)), "Kept: ");
      await pickCard(wd, `Kept through a relaunch ${stamp}`);
      expect(
        await wd.run<string>(
          "return document.querySelector(arguments[0]).value;",
          BOX,
        ),
        // The box shows the link as its words; the draft keeps the link.
      ).toBe(`Kept: Kept through a relaunch ${stamp}`);
      expect(await shownLinks(wd)).toEqual([
        `Kept through a relaunch ${stamp}`,
      ]);
      await wd.until("the link kept on the device", async () =>
        (await keptLinks(wd, host.node_id)).some(
          ([k, id]) => k === "r1" && id === first.node_id,
        )
          ? true
          : null,
      );
      await shot(wd, "1-picked");
      const made: Made = {
        host: host.node_id,
        first: first.node_id,
        second: second.node_id,
        stamp,
      };
      writeFileSync(RELAUNCH_FILE as string, JSON.stringify(made));
      // Quit as a person's answered Quit does, so the web view keeps what it
      // stored; the page holds no process permission, so `app_quit` is its
      // one exit. The answer never comes: the app is gone.
      await wd
        .runAsync(
          `const done = arguments[arguments.length - 1];
           setTimeout(() => window.__TAURI_INTERNALS__.invoke("app_quit"), 300);
           done(true);`,
        )
        .catch(() => null);
    }, 240_000);
  },
);
