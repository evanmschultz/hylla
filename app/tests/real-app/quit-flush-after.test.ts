import { readFileSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { BOX, openComment, openDriver, shownLinks } from "./links-relaunch";
import {
  boardDraft,
  declaredFor,
  deviceDraft,
  deviceDraftBody,
  FILE,
  type Made,
  quitShot,
  WAIT_MS,
} from "./quit-flush";
import type { WebDriver } from "./webdriver";

// The second half of the quit proof; `quit-flush.ts` says how both run.
describe.skipIf(!declaredFor("after"))("after the app relaunched", () => {
  let wd: WebDriver;

  beforeAll(async () => {
    wd = await openDriver();
  }, 60_000);

  afterAll(async () => {
    await wd?.close();
  });

  it("what was written before the quit is there", async () => {
    const made = JSON.parse(readFileSync(FILE as string, "utf8")) as Made;
    if (made.mode === "storage") {
      const value = await wd.run<string | null>(
        "return localStorage.getItem(arguments[0]);",
        made.key,
      );
      console.log(
        `QUIT_FLUSH_RESULT mode=storage wait_ms=${WAIT_MS} key=${made.key} kept=${JSON.stringify(value)}`,
      );
      expect(value).toBe(made.value);
      return;
    }
    if (made.mode === "burst") {
      const kept = await wd.run<{ found: number; last: number[] }>(
        `const [prefix, count] = arguments;
         let found = 0; const last = [];
         for (let i = 0; i < count; i++) {
           const v = localStorage.getItem(prefix + i);
           if (v === null) continue;
           found++;
           last.push(Number(v.slice(prefix.length).split(":")[1]));
         }
         return { found, last: [...new Set(last)] };`,
        made.prefix,
        made.count,
      );
      console.log(
        `QUIT_FLUSH_RESULT mode=burst wait_ms=${WAIT_MS} count=${made.count} found=${kept.found} rounds_kept=${JSON.stringify(kept.last)}`,
      );
      // Every key, each as its last write left it.
      expect(kept).toEqual({ found: made.count, last: [2] });
      return;
    }
    if (made.mode === "device") {
      // Read from the store before the box opens: the board holds these
      // words too, and an open box would show the board's.
      const device = await deviceDraft(wd, made.host);
      console.log(
        `QUIT_FLUSH_RESULT mode=device device=${JSON.stringify(device)} last=${JSON.stringify(made.last)} middle=${JSON.stringify(made.middle)}`,
      );
      expect(device).toBe(made.last);
      await openComment(wd, made.host);
      const shown = await wd.until(
        "the box shows its kept words",
        async () => {
          const text = await wd.run<string>(
            "return document.querySelector(arguments[0])?.value ?? '';",
            BOX,
          );
          return text === "" ? null : text;
        },
        30_000,
      );
      await quitShot(wd, "reopened");
      expect(shown).toBe(made.last);
      return;
    }
    if ("boxes" in made) {
      // The board never took these words, so only this device's copy can
      // bring them back: checked before any box opens and saves its own.
      for (const box of made.boxes) {
        expect(await boardDraft(wd, box.host)).toBeNull();
        const body = await deviceDraftBody(wd, box.host);
        expect(body.text).toBe(box.storedText);
        expect(typeof body.links).toBe("string");
        expect(JSON.parse(body.links as string)).toEqual([
          { key: box.link.key, target: box.link.target },
        ]);
      }
      // How much of the page's own burst came back, read before any box opens:
      // a loss there with every box whole says where the loss falls.
      const busy =
        made.busy === undefined
          ? null
          : await wd.run<{ found: number; last: number[] }>(
              `const [prefix, count] = arguments;
               let found = 0; const last = [];
               for (let i = 0; i < count; i++) {
                 const v = localStorage.getItem(prefix + i);
                 if (v === null) continue;
                 found++;
                 last.push(Number(v.slice(prefix.length).split(":")[1]));
               }
               return { found, last: [...new Set(last)] };`,
              made.busy.prefix,
              made.busy.count,
            );
      console.log(
        `QUIT_FLUSH_BUSY mode=${made.mode} count=${made.busy?.count ?? 0} found=${busy?.found ?? "-"} rounds_kept=${JSON.stringify(busy?.last ?? null)}`,
      );
      const found: { text: string; links: string[] }[] = [];
      for (const box of made.boxes) {
        await openComment(wd, box.host);
        // A box with no words kept opens empty: given a moment, never more.
        await new Promise((r) => setTimeout(r, 1000));
        found.push({
          text: await wd.run<string>(
            "return document.querySelector(arguments[0])?.value ?? '';",
            BOX,
          ),
          links: await shownLinks(wd),
        });
      }
      const whole = made.boxes.filter(
        (b, i) =>
          found[i].text === b.shownText &&
          found[i].links.length === 1 &&
          found[i].links[0] === b.link.title,
      ).length;
      console.log(
        `QUIT_FLUSH_RESULT mode=${made.mode} boxes=${made.boxes.length} whole=${whole} waited_for_kept=${made.waitedForKept} found=${JSON.stringify(found)}`,
      );
      await quitShot(wd, "reopened");
      expect(found).toEqual(
        made.boxes.map((b) => ({ text: b.shownText, links: [b.link.title] })),
      );
      return;
    }
    if (made.mode === "readonly") expect(made.restoredDrain).toBe(true);
    // Read before the box opens: an open box saves its own copy to the board.
    const board = await boardDraft(wd, made.host);
    const device = await deviceDraft(wd, made.host);
    console.log(
      `QUIT_FLUSH_RESULT mode=${made.mode} wait_ms=${WAIT_MS} board=${JSON.stringify(board?.text ?? null)} board_at=${board?.at ?? null} quit_at=${new Date(made.quitAt).toISOString()} device=${JSON.stringify(device)}`,
    );
    // The device keeps every word typed; the board holds the last ones only
    // where it could take them, and another device's words where they came
    // first.
    expect({ board: board?.text ?? null, device }).toEqual({
      board: {
        board: made.last,
        // The board took the save; only its answer never came back.
        lost: made.last,
        offline: made.first,
        readonly: made.last,
        newer: made.other,
      }[made.mode],
      device: made.last,
    });
    if (made.mode === "board") {
      // Saved before the quit, never by the relaunched page.
      expect(Date.parse(board?.at as string)).toBeLessThanOrEqual(
        made.quitAt + 1000,
      );
      return;
    }
    // The box opened again holds this device's words, and says a clash
    // only where another device's words are there instead.
    await openComment(wd, made.host);
    const shown = await wd.until(
      "the box settled",
      async () => {
        const read = await wd.run<{ text: string; clash: string | null }>(
          `return { text: document.querySelector(arguments[0])?.value ?? "",
                    clash: document.querySelector('[data-testid="draft-clash"]')?.textContent ?? null };`,
          BOX,
        );
        if (made.mode === "newer" ? read.clash === null : read.text === "") {
          return null;
        }
        return read;
      },
      30_000,
    );
    // Its own save, landed unanswered, is never taken for another device's.
    await new Promise((r) => setTimeout(r, 2000));
    const settled = await wd.run<string | null>(
      `return document.querySelector('[data-testid="draft-clash"]')?.textContent ?? null;`,
    );
    await quitShot(wd, "reopened");
    expect(shown.text).toBe(made.last);
    if (made.mode === "newer") {
      expect(settled).toContain(made.other as string);
    } else {
      expect(settled).toBeNull();
      // The box sends what the board missed once it can.
      await wd.until(
        "the last words on the board",
        async () =>
          (await boardDraft(wd, made.host))?.text === made.last ? true : null,
        30_000,
      );
    }
  }, 240_000);
});
