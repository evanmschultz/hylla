import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { decodePng } from "./png";
import { WebDriver } from "./webdriver";

const endpoint = process.env.HYLLA_REALAPP_WEBDRIVER;
const shots = process.env.HYLLA_REALAPP_SHOTS;

// The lane pairing flow must leave a disconnected phone owning a numbered
// history. Refuse a missing precondition instead of fabricating ownership.
describe.skipIf(endpoint === undefined)(
  "paired terminal history on the real app",
  () => {
    let wd: WebDriver;
    beforeAll(async () => {
      wd = await WebDriver.open(endpoint as string);
    });
    afterAll(async () => {
      await wd?.close();
    });

    it("scrolls beneath a disconnected owner cover without taking control", async () => {
      if (!shots)
        throw new Error("HYLLA_REALAPP_SHOTS must name the evidence folder");
      const before = await wd.run<{
        x: number;
        y: number;
        left: number;
        top: number;
        height: number;
        dpr: number;
        words: string;
      }>(`
      const cover = document.querySelector('[data-testid="terminal-owner-blur"]');
      if (!cover || !cover.textContent.includes('not connected')) throw Error('pair a lane phone, take control, then disconnect it first');
      const screen = document.querySelector('.xterm-screen');
      const r = screen.getBoundingClientRect();
      const x = Math.round(r.x + r.width / 2), y = Math.round(r.y + r.height / 2);
      if (!cover.contains(document.elementFromPoint(x, y))) throw Error('wheel does not hit the owner cover');
      return { x, y, left:r.left, top:r.top, height:r.height, dpr:devicePixelRatio, words:cover.textContent };
    `);
      mkdirSync(shots, { recursive: true });
      const first = await wd.screenshot();
      writeFileSync(path.join(shots, "terminal-scroll-before.png"), first);
      const pixels = decodePng(first);
      const strip = (rgba: Uint8Array, width: number) => {
        const values: number[] = [];
        const left = Math.round((before.left + 4) * before.dpr);
        const top = Math.round((before.top + 4) * before.dpr);
        const bottom = Math.round(
          (before.top + before.height - 4) * before.dpr,
        );
        for (let y = top; y < bottom; y++) {
          for (let x = left; x < left + Math.round(65 * before.dpr); x++) {
            const at = (y * width + x) * 4;
            values.push(rgba[at], rgba[at + 1], rgba[at + 2]);
          }
        }
        return values;
      };
      const original = strip(pixels.rgba, pixels.width);
      await wd.wheel(before.x, before.y, -600);
      await wd.until("numbered history pixels move", async () => {
        const file = await wd.screenshot();
        const now = decodePng(file);
        const changed = strip(now.rgba, now.width).some(
          (v, i) => v !== original[i],
        );
        if (!changed) return null;
        writeFileSync(path.join(shots, "terminal-scroll-after.png"), file);
        return true;
      });
      expect(
        await wd.run(
          `return document.querySelector('[data-testid="terminal-owner-blur"]')?.textContent;`,
        ),
      ).toBe(before.words);
    });
  },
);
