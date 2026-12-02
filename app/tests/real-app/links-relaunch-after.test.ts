import { readFileSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import {
  BOX,
  declaredFor,
  FORM,
  keptLinks,
  type Made,
  openComment,
  openDriver,
  pickCard,
  RELAUNCH_FILE,
  shot,
  shownLinks,
} from "./links-relaunch";
import type { WebDriver } from "./webdriver";

// The second half of the relaunch proof; `links-relaunch.ts` says how both run.
describe.skipIf(!declaredFor("after"))(
  "a picked link in a draft, after an app relaunch",
  () => {
    let wd: WebDriver;

    beforeAll(async () => {
      wd = await openDriver();
    }, 60_000);

    afterAll(async () => {
      await wd?.close();
    });

    it("the relaunched app has the draft and its link, and a new pick takes a new key", async () => {
      const made = JSON.parse(
        readFileSync(RELAUNCH_FILE as string, "utf8"),
      ) as Made;
      await openComment(wd, made.host);
      const kept = await wd.until(
        "the draft, back",
        () =>
          wd.run<string | null>(
            `const b = document.querySelector(arguments[0]);
             return b && b.value !== "" ? b.value : null;`,
            BOX,
          ),
        30_000,
      );
      // The box shows the kept link as its words, marked, as before the quit.
      expect(kept).toBe(`Kept: Kept through a relaunch ${made.stamp}`);
      expect(await shownLinks(wd)).toEqual([
        `Kept through a relaunch ${made.stamp}`,
      ]);
      expect(await keptLinks(wd, made.host)).toEqual([["r1", made.first]]);
      await shot(wd, "1-draft-back");
      await wd.type((await wd.find(BOX)) as string, " and ");
      await pickCard(wd, `Picked after a relaunch ${made.stamp}`);
      const both = await wd.run<string>(
        "return document.querySelector(arguments[0]).value;",
        BOX,
      );
      expect(both).toBe(
        `Kept: Kept through a relaunch ${made.stamp} and Picked after a relaunch ${made.stamp}`,
      );
      expect(await shownLinks(wd)).toEqual([
        `Kept through a relaunch ${made.stamp}`,
        `Picked after a relaunch ${made.stamp}`,
      ]);
      await shot(wd, "2-new-key");
      await wd.click(
        await wd
          .until("Send comment", () =>
            wd.run<boolean | null>(
              `for (const m of document.querySelectorAll("[data-realapp-send]")) m.removeAttribute("data-realapp-send");
               const b = [...document.querySelectorAll(arguments[0] + ' button')].find((x) => x.textContent.trim() === "Send comment" || x.getAttribute("aria-label") === "Send comment");
               if (!b) return null;
               b.setAttribute("data-realapp-send", "");
               return true;`,
              FORM,
            ),
          )
          .then(() => wd.find("[data-realapp-send]") as Promise<string>),
      );
      const sent = await wd.until(
        "the comment, sent with both links",
        async () => {
          const read = await wd.invoke("hylla_kanban_card", {
            cardId: made.host,
          });
          if (!("ok" in read)) return null;
          const c = (
            read.ok as {
              free_card: {
                comments: {
                  body: string;
                  links?: {
                    key: string;
                    target: { kind: string; id?: string; title?: string };
                  }[];
                }[];
              };
            }
          ).free_card.comments.find((x) => x.body.startsWith("Kept: "));
          return c?.links ? { body: c.body, links: c.links } : null;
        },
        30_000,
      );
      // The text sent keeps both links the box showed as words.
      expect(sent.body).toBe(
        `Kept: [Kept through a relaunch ${made.stamp}](./ref/r1) and [Picked after a relaunch ${made.stamp}](./ref/r2)`,
      );
      // A card link reads back with the card's title as it is now.
      expect(sent.links).toEqual([
        {
          key: "r1",
          target: {
            kind: "card",
            id: made.first,
            title: `Kept through a relaunch ${made.stamp}`,
          },
        },
        {
          key: "r2",
          target: {
            kind: "card",
            id: made.second,
            title: `Picked after a relaunch ${made.stamp}`,
          },
        },
      ]);
      // Sent, the draft and its links are no longer kept.
      expect(await keptLinks(wd, made.host)).toEqual([]);
    }, 240_000);
  },
);
